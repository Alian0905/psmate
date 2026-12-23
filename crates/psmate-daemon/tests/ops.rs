//! Task 14 控制操作、元数据、设置的测试。
//!
//! 集成测试起真的 psmate-daemon（真 backend：采样循环 + Supervisor +
//! StateStore），用 proto 的 UdsClient 走全链路；停止身份核对和孤儿回收
//! 这两条走单元级（构造进程表 + 假 Signal，任务书允许）。起的全是带
//! `PSMATE_TEST_ID` 标记的一次性进程；结束核对没有残留。

mod common;

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use common::TestEnv;
use psmate_core::model::{OutputTarget, ProcInfo, ProcTable};
use psmate_daemon::logs::LogStore;
use psmate_daemon::ops::{cleanup_orphans, stop_observed, Signal, Stopped};
use psmate_daemon::supervisor::{process_start_secs, OutputSink, RunSpec, Supervisor};
use psmate_proto::client::UdsClient;
use psmate_proto::types::{
    ApiError, Category, ErrorCode, LogLine, Runtime, Service, ServiceState, Snapshot, Stream,
    Warning,
};
use psmate_proto::wire::{Request, ResponseData};

/// 单元级测试用的 Supervisor（日志放临时目录）。
fn make_supervisor(env: &TestEnv) -> Supervisor {
    let store = Arc::new(LogStore::new(
        env.root().join("logs"),
        5 << 20,
        200 << 20,
        1 << 20,
    ));
    Supervisor::new(store)
}

/// 单元级测试的空 sink（不关心输出行）。
struct NullSink;

impl OutputSink for NullSink {
    fn line(&self, _key: &str, _stream: Stream, _text: &str) {}
}

/// 记录信号的假 Signal：每次调用记下（信号值, pgid），供断言「谁被发过信号」。
#[derive(Default)]
struct FakeSignal {
    calls: Mutex<Vec<(i32, i32)>>,
}

impl FakeSignal {
    fn new() -> FakeSignal {
        FakeSignal::default()
    }

    fn calls(&self) -> Vec<(i32, i32)> {
        self.calls.lock().expect("锁没被毒化").clone()
    }
}

impl Signal for FakeSignal {
    fn term(&self, pgid: i32) -> std::io::Result<()> {
        self.calls
            .lock()
            .expect("锁没被毒化")
            .push((libc::SIGTERM, pgid));
        Ok(())
    }

    fn kill(&self, pgid: i32) -> std::io::Result<()> {
        self.calls
            .lock()
            .expect("锁没被毒化")
            .push((libc::SIGKILL, pgid));
        Ok(())
    }
}

/// 起 sleep 进程，返回 pid（子进程句柄交给调用方，结束时必须回收）。
fn spawn_sleep(env: &TestEnv, secs: u32) -> std::process::Child {
    Command::new("/bin/sleep")
        .arg(secs.to_string())
        .env("PSMATE_TEST_ID", format!("psmate-test-{}", env.case_name()))
        .process_group(0)
        .spawn()
        .expect("sleep 启动失败")
}

/// 按真实身份给一个进程造进程表条目（pgid = pid，start_secs 用 proc_pidinfo 读）。
fn real_proc_entry(pid: i32) -> ProcInfo {
    ProcInfo {
        pid,
        ppid: 1,
        pgid: pid,
        start_secs: process_start_secs(pid).unwrap_or_else(|| {
            panic!("proc_pidinfo 应能读到 pid {pid} 的启动时刻（进程刚起，未退出）")
        }),
        rss_bytes: 0,
        exe: "sleep".to_string(),
        args: vec!["/bin/sleep".to_string(), "30".to_string()],
        cwd: None,
        env: BTreeMap::new(),
        ports: Vec::new(),
        output: OutputTarget::Unknown,
    }
}

/// kill(pid, 0) 探测进程是否还活着。
fn pid_alive(pid: i32) -> bool {
    let rc = unsafe { libc::kill(pid, 0) };
    rc == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

/// 造一条最小可用的 Service 行。started_at_ms 要给真实的进程启动时刻
/// （start_secs * 1000）：cleanup_orphans 对观察行就是从它推 start_secs
/// 的（和 Engine 的 observed_row 同一约定）。
fn mk_row(id: &str, pid: Option<i32>, mem_bytes: u64, orphan: bool, started_at_ms: i64) -> Service {
    Service {
        id: id.to_string(),
        name: id.to_string(),
        project: None,
        category: Category::Other,
        category_manual: None,
        group_id: None,
        state: if pid.is_some() {
            ServiceState::Running
        } else {
            ServiceState::Stopped
        },
        runtime: Runtime::Other,
        runtime_label: "其他".to_string(),
        launcher: psmate_proto::Launcher::Unknown,
        via: None,
        started_at_ms,
        stopped_at_ms: None,
        pid,
        port: None,
        project_dir: None,
        mem_bytes,
        managed: false,
        restartable: false,
        log_source: psmate_proto::LogSource::Unavailable {
            reason: "测试行".to_string(),
        },
        warnings: if orphan {
            vec![Warning::Orphan]
        } else {
            Vec::new()
        },
        is_new: false,
        cmd: None,
    }
}

/// 造一份最小快照。
fn mk_snapshot(services: Vec<Service>) -> Snapshot {
    Snapshot {
        proto_version: psmate_proto::PROTO_VERSION,
        seq: 1,
        sampled_at_ms: 0,
        services,
        groups: Vec::new(),
        sources: BTreeMap::new(),
    }
}

/// 集成辅助：连 socket 的客户端。
fn connect(env: &TestEnv) -> UdsClient {
    UdsClient::connect(&env.socket_path()).expect("socket 应能连")
}

/// 集成辅助：List 并取回快照。
fn list(client: &mut UdsClient) -> Snapshot {
    match client.call(Request::List).expect("List 应成功") {
        ResponseData::Snapshot(snap) => *snap,
        other => panic!("List 应回快照，实际：{other:?}"),
    }
}

/// 集成辅助：注册 Watch（把采样间隔压到 2 秒），此后 List 轮询等满足
/// 谓词的行出现（比如必须带 pid 的活行——停止行 pid 是 None，不能撞上）。
/// Watch 的连接用完就关（drop），daemon 侧靠推送失败自动剔除订阅。
fn wait_service_where(
    client: &mut UdsClient,
    id: &str,
    timeout: Duration,
    pred: impl Fn(&Service) -> bool,
) -> Service {
    client.send(Request::Watch);
    let deadline = Instant::now() + timeout;
    loop {
        let snap = list(client);
        if let Some(row) = snap.services.iter().find(|row| row.id == id && pred(row)) {
            return row.clone();
        }
        if Instant::now() >= deadline {
            panic!(
                "{timeout:?} 内快照里没出现 id={id} 的行，最后一份：{:?}",
                snap.services
                    .iter()
                    .map(|r| (r.id.clone(), r.pid))
                    .collect::<Vec<_>>()
            );
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// 集成辅助：托管启动一个命令，返回服务键。
fn run_cmd(
    env: &TestEnv,
    client: &mut UdsClient,
    argv: &[&str],
    extra_env: &[(&str, &str)],
) -> String {
    let mut req_env = BTreeMap::new();
    if let Some(path) = std::env::var_os("PATH") {
        req_env.insert("PATH".to_string(), path.to_string_lossy().into_owned());
    }
    req_env.insert(
        "PSMATE_TEST_ID".to_string(),
        format!("psmate-test-{}", env.case_name()),
    );
    for (k, v) in extra_env {
        req_env.insert(k.to_string(), v.to_string());
    }
    match client
        .call(Request::Run {
            argv: argv.iter().map(|s| s.to_string()).collect(),
            cwd: env.root().to_path_buf(),
            env: req_env,
            name: None,
        })
        .expect("Run 应成功")
    {
        ResponseData::ManagedId { id } => id,
        other => panic!("Run 应回 ManagedId，实际：{other:?}"),
    }
}

/// 集成辅助：等某行的**活行**（带 pid）出现在快照里，取 pid 记入跟踪表
/// （结束时必杀）。采样循环最快 2 秒一轮（有 Watch），必须轮询等；谓词
/// 卡 pid 有值，避开托管进程退出瞬间生成的停止行（pid 是 None）。
fn track_row_pid(env: &mut TestEnv, client: &mut UdsClient, id: &str) -> (i32, i64) {
    let row = wait_service_where(client, id, Duration::from_secs(15), |row| row.pid.is_some());
    let pid = row.pid.expect("谓词已保证 Some");
    let started_at_ms = row.started_at_ms;
    env.track("托管的服务进程", pid);
    (pid, started_at_ms)
}

/// 读守护进程 state.json 全文。落盘是 mark-dirty + 500ms 合并写，轮询
/// 等文件出现（上限 2 秒），还没出现就是落盘链路断了。
fn state_json(env: &TestEnv) -> String {
    let path = env.root().join("state.json");
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        match std::fs::read_to_string(&path) {
            Ok(text) => return text,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                assert!(Instant::now() < deadline, "state.json 应在 2 秒内落盘");
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(err) => panic!("读 state.json 失败：{err}"),
        }
    }
}

// ---------------------------------------------------------------------------
// 计划测试 1：stop_rechecks_identity（单元级：假 Signal + 手工进程表）
// ---------------------------------------------------------------------------

#[tokio::test]
async fn stop_rechecks_identity() {
    let env = TestEnv::new("ops-recheck");
    let mut child = spawn_sleep(&env, 30);
    let pid = child.id() as i32;
    let real_start = process_start_secs(pid).expect("应能读到真实启动时刻");

    let sig = FakeSignal::new();

    // 表里的 start_secs 和请求声称的对不上（模拟两次采样之间 pid 被复用）
    // ⇒ NotFound，且绝不能发出任何信号。
    let mut entry = real_proc_entry(pid);
    entry.start_secs = real_start + 1_000;
    let table = ProcTable {
        procs: vec![entry],
        sampled_at_ms: 0,
    };
    let stopped = stop_observed(&table, pid, real_start, &sig, Duration::from_secs(1))
        .await
        .expect("stop_observed 不应报错");
    assert_eq!(stopped, Stopped::NotFound, "身份对不上应回 NotFound");
    assert!(sig.calls().is_empty(), "身份不符时不应发出任何信号");
    assert!(pid_alive(pid), "进程应毫发无损");

    // 表里的身份对得上 ⇒ 真的 TERM 发给进程组，进程退出（用 RealSignal
    // 验证终止效果；「信号按组发」的事实由 cleanup 测试的 keeper 佐证）。
    let table = ProcTable {
        procs: vec![real_proc_entry(pid)],
        sampled_at_ms: 0,
    };
    let stopped = stop_observed(
        &table,
        pid,
        real_start,
        &psmate_daemon::ops::RealSignal,
        Duration::from_secs(2),
    )
    .await
    .expect("stop_observed 不应报错");
    assert_eq!(stopped, Stopped::Terminated);

    let _ = child.wait();
    assert!(!pid_alive(pid), "进程应已退出");
}

// ---------------------------------------------------------------------------
// 计划测试 2：stop_escalates_to_kill_after_grace（单元级：忽略 TERM 的进程）
// ---------------------------------------------------------------------------

#[tokio::test]
async fn stop_escalates_to_kill_after_grace() {
    let mut env = TestEnv::new("ops-escalate");
    // 忽略 SIGTERM 的进程：TERM 杀不死，宽限过后必须升级 KILL。sh 的
    // `trap "" TERM` 把 SIGTERM 设为忽略，随后 exec sleep——exec 保留被
    // 忽略的信号配置，sleep 本身就是忽略 TERM 的（不用 python shim，它
    // 会 fork 出真解释器换 pid）。
    let mut child = Command::new("/bin/sh")
        .arg("-c")
        .arg("trap \"\" TERM; sleep 60")
        .env("PSMATE_TEST_ID", "psmate-test-ops-escalate")
        .process_group(0)
        .spawn()
        .expect("sh 启动失败");
    let pid = child.id() as i32;
    env.track("忽略 TERM 的 sh(sleep)", pid);

    // 等进程真正起来（proc_pidinfo 读得到身份）。
    let deadline = Instant::now() + Duration::from_secs(5);
    while process_start_secs(pid).is_none() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    let real_start = process_start_secs(pid).expect("sh(sleep) 应已起来");
    // 等 trap 执行完：spawn 后立刻 TERM 会命中 trap 前的默认动作，进程
    // 直接死掉，测不到「忽略 TERM 升级 KILL」的路径。500ms 足够 sh 完成解析。
    std::thread::sleep(Duration::from_millis(500));
    assert!(process_start_secs(pid).is_some(), "TERM 前 sh 应还活着");

    let table = ProcTable {
        procs: vec![real_proc_entry(pid)],
        sampled_at_ms: 0,
    };
    let started = Instant::now();
    let stopped = stop_observed(
        &table,
        pid,
        real_start,
        &psmate_daemon::ops::RealSignal,
        Duration::from_secs(5),
    )
    .await
    .expect("stop_observed 不应报错");
    let elapsed = started.elapsed();
    assert_eq!(stopped, Stopped::Killed, "TERM 被忽略应升级 KILL");
    assert!(
        elapsed >= Duration::from_secs(5),
        "应等满 5 秒宽限才升级，实际 {elapsed:?}"
    );
    assert!(elapsed < Duration::from_secs(10), "升级不该拖到 10 秒之外");

    let _ = child.wait();
    assert!(!pid_alive(pid), "KILL 之后进程应退出");
}

// ---------------------------------------------------------------------------
// 计划测试 3：restart_requires_managed（集成：观察到的 id ⇒ NotManaged）
// ---------------------------------------------------------------------------

#[test]
fn restart_requires_managed() {
    let mut env = TestEnv::new("ops-restart-nm");
    env.spawn_foreground();
    let mut client = connect(&env);

    // 随便一个键：state 里没有 ManagedSpec，无论快照里有没有这行都应拒绝。
    let err = client
        .call(Request::Restart {
            id: "no-such-key-psmate-test".to_string(),
        })
        .expect_err("Restart 观察到的 id 应被拒绝");
    assert_eq!(err.code, ErrorCode::NotManaged, "实际：{err:?}");
    assert!(
        err.message.contains("IDE") || err.message.contains("终端"),
        "提示应说明为什么拒绝（IDE 或终端直接启动的拿不到启动环境）：{err:?}"
    );

    // Start 同理。
    let err = client
        .call(Request::Start {
            id: "no-such-key-psmate-test".to_string(),
        })
        .expect_err("Start 观察到的 id 应被拒绝");
    assert_eq!(err.code, ErrorCode::NotManaged);

    client
        .call(Request::Shutdown {
            stop_services: false,
        })
        .ok();
    env.assert_no_leftovers();
}

// ---------------------------------------------------------------------------
// 计划测试 4：restart_runs_same_spec（集成：同键起新实例，日志第一行）
// ---------------------------------------------------------------------------

#[test]
fn restart_runs_same_spec() {
    let mut env = TestEnv::new("ops-restart-run");
    env.spawn_foreground();
    let mut client = connect(&env);
    client.send(Request::Watch);

    let key = run_cmd(&env, &mut client, &["sleep", "30"], &[]);
    let (_old_pid, old_started_ms) = track_row_pid(&mut env, &mut client, &key);

    // 停掉旧实例，再 Restart。
    client
        .call(Request::Stop { id: key.clone() })
        .expect("Stop 托管的应成功");
    client
        .call(Request::Restart { id: key.clone() })
        .expect("Restart 有 ManagedSpec 的应成功");

    // 必须等到「新实例」的活行：pid 有值且启动时刻晚于旧实例——快照刷新
    // 前的旧活行也满足 pid 有值，不能撞上它。
    let row = wait_service_where(&mut client, &key, Duration::from_secs(10), |row| {
        row.pid.is_some() && row.started_at_ms > old_started_ms
    });
    let new_pid = row.pid.expect("刚判过 Some");
    env.track("Restart 起的进程", new_pid);
    assert!(row.managed, "重启后的行应标记托管");
    assert!(row.restartable, "托管行应可再重启");
    assert!(
        row.started_at_ms > old_started_ms,
        "Restart 应起新实例（启动时刻要更新）：新 {} <= 旧 {}",
        row.started_at_ms,
        old_started_ms
    ); // 谓词已保证，这里再断一次作为意图钉子
       // pid 可能被系统立刻复用（BSD 分配器），「新实例」看启动标记：日志里
       // 应有两行 "$ psmate run --"（Run 一次、Restart 一次）。
    match client
        .call(Request::Logs {
            id: key.clone(),
            tail: 50,
            follow: false,
        })
        .expect("Logs 应成功")
    {
        ResponseData::LogLines { lines } => {
            let marks = lines
                .iter()
                .filter(|line| line.text.starts_with("$ psmate run -- sleep"))
                .count();
            assert!(marks >= 2, "Run + Restart 应有两行启动标记，实际 {marks}");
        }
        other => panic!("Logs 应回 LogLines，实际：{other:?}"),
    }

    // 日志第一行是 "$ psmate run -- …"。
    match client
        .call(Request::Logs {
            id: key.clone(),
            tail: 50,
            follow: false,
        })
        .expect("Logs 应成功")
    {
        ResponseData::LogLines { lines } => {
            let first = lines.first().expect("重启后日志至少应有启动标记一行");
            assert!(
                first.text.starts_with("$ psmate run -- sleep"),
                "日志第一行应是启动标记，实际：{:?}",
                first.text
            );
        }
        other => panic!("Logs 应回 LogLines，实际：{other:?}"),
    }

    // 收尾：让守护进程停掉全部托管再退出。
    client
        .call(Request::Shutdown {
            stop_services: true,
        })
        .expect("Shutdown 应成功");
    env.assert_no_leftovers();
}

// ---------------------------------------------------------------------------
// 计划测试 5：set_meta_persists_across_restart（集成：守护进程重启后元数据还在）
// ---------------------------------------------------------------------------

#[test]
fn set_meta_persists_across_restart() {
    let mut env = TestEnv::new("ops-setmeta");
    env.spawn_foreground();
    let mut client = connect(&env);

    client
        .call(Request::SetMeta {
            id: "meta-key-psmate-test".to_string(),
            name: Some("我的一号服务".to_string()),
            category: Some(Category::Backend),
            group_id: None,
        })
        .expect("SetMeta 应成功");

    // 重启守护进程（同一 PSMATE_HOME）。
    client
        .call(Request::Shutdown {
            stop_services: false,
        })
        .ok();
    std::thread::sleep(Duration::from_millis(500)); // 等 daemon 退出释放锁
    env.spawn_foreground();
    let mut client = connect(&env);

    let deadline = Instant::now() + Duration::from_secs(2);
    let text = loop {
        let text = state_json(&env);
        if text.contains("我的一号服务") {
            break text;
        }
        assert!(
            Instant::now() < deadline,
            "重启后 state.json 应还带改名：{text}"
        );
        std::thread::sleep(Duration::from_millis(100));
    };
    assert!(
        text.contains("\"backend\""),
        "重启后 state.json 应还带手动分类：{text}"
    );

    client
        .call(Request::Shutdown {
            stop_services: false,
        })
        .ok();
    env.assert_no_leftovers();
}

// ---------------------------------------------------------------------------
// 计划测试 6：daemon_readonly_when_state_unsupported（集成：只读模式）
// ---------------------------------------------------------------------------

#[test]
fn daemon_readonly_when_state_unsupported() {
    let mut env = TestEnv::new("ops-readonly");
    // 预置一个版本过新的 state.json。
    let state_path = env.root().join("state.json");
    std::fs::write(
        &state_path,
        "{\"schema_version\":2,\"settings\":{},\"groups\":[],\"services\":{}}",
    )
    .expect("预写 state.json 失败");
    let before = std::fs::read(&state_path).expect("读原文件失败");

    env.spawn_foreground();
    let mut client = connect(&env);

    // List 正常：只读模式不挡查询。
    let snap = list(&mut client);
    assert_eq!(snap.proto_version, psmate_proto::PROTO_VERSION);

    // SetMeta ⇒ UnsupportedStateVersion。
    let err: ApiError = client
        .call(Request::SetMeta {
            id: "any-key".to_string(),
            name: Some("不该生效".to_string()),
            category: None,
            group_id: None,
        })
        .expect_err("只读模式下 SetMeta 应被拒绝");
    assert_eq!(err.code, ErrorCode::UnsupportedStateVersion);

    // SetSettings 同样被拒。
    let settings = psmate_proto::Settings {
        log_retention_days: 30,
        ..Default::default()
    };
    let err = client
        .call(Request::SetSettings { settings })
        .expect_err("只读模式下 SetSettings 应被拒绝");
    assert_eq!(err.code, ErrorCode::UnsupportedStateVersion);

    // 文件一个字节没动。
    let after = std::fs::read(&state_path).expect("读文件失败");
    assert_eq!(before, after, "只读模式下 state.json 不应被改动");

    client
        .call(Request::Shutdown {
            stop_services: false,
        })
        .ok();
    env.assert_no_leftovers();
}

// ---------------------------------------------------------------------------
// 计划测试 7：delete_group_clears_it_on_services（集成）
// ---------------------------------------------------------------------------

#[test]
fn delete_group_clears_it_on_services() {
    let mut env = TestEnv::new("ops-group");
    env.spawn_foreground();
    let mut client = connect(&env);

    // 建组。
    let groups = match client
        .call(Request::Groups {
            action: psmate_proto::wire::GroupAction::Create {
                name: "测试组".to_string(),
            },
        })
        .expect("Create 组应成功")
    {
        ResponseData::Groups { groups } => groups,
        other => panic!("Create 应回分组列表，实际：{other:?}"),
    };
    assert_eq!(groups.len(), 1, "应有一个新组：{groups:?}");
    let gid = groups[0].id.clone();

    // 服务挂上组。
    client
        .call(Request::SetMeta {
            id: "grouped-key-psmate-test".to_string(),
            name: None,
            category: None,
            group_id: Some(gid.clone()),
        })
        .expect("SetMeta 应成功");
    // 落盘是 500ms 合并写，轮询等内容更新。
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        let text = state_json(&env);
        if text.contains(&gid) {
            break;
        }
        assert!(Instant::now() < deadline, "挂组后 state.json 应带组 id");
        std::thread::sleep(Duration::from_millis(100));
    }

    // 删组 ⇒ 服务里的引用被清掉。
    client
        .call(Request::Groups {
            action: psmate_proto::wire::GroupAction::Delete { id: gid.clone() },
        })
        .expect("Delete 组应成功");
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        let text = state_json(&env);
        if !text.contains(&gid) && !text.contains("测试组") {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "删组后 state.json 不应再出现组 id {gid} 或组名：{}",
            state_json(&env)
        );
        std::thread::sleep(Duration::from_millis(100));
    }

    client
        .call(Request::Shutdown {
            stop_services: false,
        })
        .ok();
    env.assert_no_leftovers();
}

// ---------------------------------------------------------------------------
// 计划测试 8：set_settings_rejects_bad_retention（集成）
// ---------------------------------------------------------------------------

#[test]
fn set_settings_rejects_bad_retention() {
    let mut env = TestEnv::new("ops-settings");
    env.spawn_foreground();
    let mut client = connect(&env);

    let bad = psmate_proto::Settings {
        log_retention_days: 5,
        ..Default::default()
    };
    let err = client
        .call(Request::SetSettings { settings: bad })
        .expect_err("retention=5 应被拒绝");
    assert_eq!(err.code, ErrorCode::InvalidArgument, "实际：{err:?}");

    // 合法值应能落进去。
    let good = psmate_proto::Settings {
        log_retention_days: 14,
        ..Default::default()
    };
    client
        .call(Request::SetSettings {
            settings: good.clone(),
        })
        .expect("retention=14 应被接受");
    match client
        .call(Request::GetSettings)
        .expect("GetSettings 应成功")
    {
        ResponseData::Settings(got) => assert_eq!(got, good, "设置应已落盘"),
        other => panic!("GetSettings 应回 Settings，实际：{other:?}"),
    }

    client
        .call(Request::Shutdown {
            stop_services: false,
        })
        .ok();
    env.assert_no_leftovers();
}

// ---------------------------------------------------------------------------
// 计划测试 9：cleanup_stops_only_orphans（单元级：假 Signal + 手工快照）
// ---------------------------------------------------------------------------

#[tokio::test]
async fn cleanup_stops_only_orphans() {
    let mut env = TestEnv::new("ops-cleanup");
    let sup = make_supervisor(&env);
    let _sink = Arc::new(NullSink);

    let mut orphan1 = spawn_sleep(&env, 60);
    let mut orphan2 = spawn_sleep(&env, 60);
    let mut keeper = spawn_sleep(&env, 60);
    let (p1, p2, p3) = (orphan1.id() as i32, orphan2.id() as i32, keeper.id() as i32);
    env.track("孤儿 1", p1);
    env.track("孤儿 2", p2);
    env.track("非孤儿", p3);

    let snapshot = mk_snapshot(vec![
        mk_row(
            "orphan-1",
            Some(p1),
            1_000,
            true,
            process_start_secs(p1).expect("孤儿 1 应有启动时刻") as i64 * 1000,
        ),
        mk_row(
            "orphan-2",
            Some(p2),
            2_000,
            true,
            process_start_secs(p2).expect("孤儿 2 应有启动时刻") as i64 * 1000,
        ),
        mk_row(
            "keeper",
            Some(p3),
            9_999,
            false,
            process_start_secs(p3).expect("非孤儿应有启动时刻") as i64 * 1000,
        ),
    ]);
    let table = ProcTable {
        procs: vec![
            real_proc_entry(p1),
            real_proc_entry(p2),
            real_proc_entry(p3),
        ],
        sampled_at_ms: 0,
    };
    // 用真实信号：孤儿要真的被停掉（stopped/freed 是结果数）。非孤儿
    // 没被碰由 keeper 存活证明。
    let report = cleanup_orphans(
        &snapshot,
        &table,
        &sup,
        &psmate_daemon::ops::RealSignal,
        Duration::from_secs(3),
    )
    .await
    .expect("cleanup_orphans 不应报错");
    assert_eq!(report.stopped, 2, "只应停掉两个孤儿");
    assert_eq!(report.freed_bytes, 3_000, "freed_bytes 只算停掉的行的 rss");

    let _ = orphan1.wait();
    let _ = orphan2.wait();
    assert!(!pid_alive(p1) && !pid_alive(p2), "两个孤儿都应退出");
    assert!(pid_alive(p3), "非孤儿不应被碰");

    let _ = keeper.kill();
    let _ = keeper.wait();
    assert!(!pid_alive(p3));
}

// ---------------------------------------------------------------------------
// 补充测试：cleanup_stops_suffixed_managed_orphans（终审 Important #1：
// 同键多实例的托管孤儿，`-2` 后缀行必须停到对的实例，不能停最新代替）
// ---------------------------------------------------------------------------

/// 造一条托管孤儿行（managed=true + Orphan 告警）。
fn mk_managed_orphan_row(id: &str, pid: i32, mem_bytes: u64, started_at_ms: i64) -> Service {
    let mut row = mk_row(id, Some(pid), mem_bytes, true, started_at_ms);
    row.managed = true;
    row.restartable = true;
    row
}

#[tokio::test]
async fn cleanup_stops_suffixed_managed_orphans() {
    let mut env = TestEnv::new("ops-cleanup-suffix");
    let sup = make_supervisor(&env);
    let cwd = env.root().join("dup");
    std::fs::create_dir_all(&cwd).expect("建目录失败");
    let spec = || RunSpec {
        argv: vec!["/bin/sleep".to_string(), "60".to_string()],
        cwd: cwd.clone(),
        env: BTreeMap::new(),
        name: Some("dup".to_string()),
        launcher: None,
    };
    // 同规格两次 spawn：同键、显示 id 分别是裸键和 `键-2`。
    let run1 = sup
        .spawn(spec(), Arc::new(NullSink))
        .await
        .expect("实例 1 应启动");
    let run2 = sup
        .spawn(spec(), Arc::new(NullSink))
        .await
        .expect("实例 2 应启动");
    assert_eq!(run1.key, run2.key, "同规格应同键");
    env.track("托管实例 1", run1.pid);
    env.track("托管实例 2", run2.pid);

    // 两个实例都是孤儿（快照行手工标注 Orphan），id 分别为裸键和 `-2` 后缀。
    let key = run1.key.clone();
    let bare_row = mk_managed_orphan_row(
        &key,
        run1.pid,
        1_000,
        process_start_secs(run1.pid).expect("实例 1 应有启动时刻") as i64 * 1000,
    );
    let suffix_row = mk_managed_orphan_row(
        &format!("{key}-2"),
        run2.pid,
        2_000,
        process_start_secs(run2.pid).expect("实例 2 应有启动时刻") as i64 * 1000,
    );
    let snapshot = mk_snapshot(vec![bare_row, suffix_row]);
    let table = ProcTable {
        procs: vec![real_proc_entry(run1.pid), real_proc_entry(run2.pid)],
        sampled_at_ms: 0,
    };

    let report = cleanup_orphans(
        &snapshot,
        &table,
        &sup,
        &psmate_daemon::ops::RealSignal,
        Duration::from_secs(3),
    )
    .await
    .expect("cleanup_orphans 不应报错");
    assert_eq!(
        report.stopped, 2,
        "两个托管孤儿都应被停掉（旧实现只会停到最新的那个）"
    );

    // 进程组收尾有毫秒级延迟，给一次短宽限。
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!pid_alive(run1.pid), "裸键实例（较老）应被停");
    assert!(!pid_alive(run2.pid), "`-2` 后缀实例（较新）应被停");
    assert!(sup.get(&run1.key).is_none(), "两个实例都该从运行表移除");

    env.assert_no_leftovers();
}

// ---------------------------------------------------------------------------
// 补充测试 A：spawn_natural_exit_is_recorded（退出感知，单元级）
// ---------------------------------------------------------------------------

#[tokio::test]
async fn spawn_natural_exit_is_recorded() {
    let env = TestEnv::new("ops-exit-aware");
    let sup = make_supervisor(&env);

    let run = sup
        .spawn(
            RunSpec {
                argv: vec!["sleep".to_string(), "1".to_string()],
                cwd: env.root().to_path_buf(),
                env: BTreeMap::new(),
                name: None,
                launcher: None,
            },
            Arc::new(NullSink),
        )
        .await
        .expect("spawn 应成功");
    sup.set_exit_hook(Arc::new(|_key: &str, _code: i32| {}));

    // sleep 1 自然退出。
    let deadline = Instant::now() + Duration::from_secs(5);
    while sup.get(&run.key).is_some() && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(sup.get(&run.key).is_none(), "自然退出后活行应被移除");
    let (code, _at_ms) = sup
        .last_exit(&run.key)
        .expect("自然退出应写进 exits（不能只靠显式 stop）");
    assert_eq!(code, 0, "sleep 1 的退出码是 0");
}

// ---------------------------------------------------------------------------
// 补充测试 B：run_env_whitelist_persisted（隐私红线，集成）
// ---------------------------------------------------------------------------

#[test]
fn run_env_whitelist_persisted() {
    let mut env = TestEnv::new("ops-env-wl");
    env.spawn_foreground();
    let mut client = connect(&env);
    client.send(Request::Watch);

    // 子进程把密钥打进 stdout：验证完整 env 只在内存里用于子进程。
    let key = run_cmd(
        &env,
        &mut client,
        &[
            "/bin/sh",
            "-c",
            "echo SECRET=$PSMATE_SECRET_TOKEN; sleep 30",
        ],
        &[("PSMATE_SECRET_TOKEN", "super-secret-value-42")],
    );
    let (pid, _started) = track_row_pid(&mut env, &mut client, &key);

    // 内存路径：子进程确实拿到了完整环境（日志里能看到）。
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut saw_secret = false;
    while Instant::now() < deadline {
        if let Ok(ResponseData::LogLines { lines }) = client.call(Request::Logs {
            id: key.clone(),
            tail: 50,
            follow: false,
        }) {
            if lines
                .iter()
                .any(|line: &LogLine| line.text.contains("SECRET=super-secret-value-42"))
            {
                saw_secret = true;
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(saw_secret, "子进程应拿到完整环境变量（内存里可用）");

    // 落盘路径：state.json 的 ManagedSpec.env 只允许白名单键，密钥绝不出现。
    let deadline = Instant::now() + Duration::from_secs(2);
    let text = loop {
        let text = state_json(&env);
        if text.contains("\"PATH\"") {
            break text;
        }
        assert!(
            Instant::now() < deadline,
            "ManagedSpec 应落盘（含白名单 PATH）"
        );
        std::thread::sleep(Duration::from_millis(100));
    };
    assert!(
        !text.contains("super-secret-value-42"),
        "state.json 绝不能落密钥的值：{text}"
    );
    // env 对象里只允许白名单键（argv 的命令文本里出现变量名是另一回事，
    // 那不是落密钥）。
    let value: serde_json::Value = serde_json::from_str(&text).expect("state.json 应是合法 JSON");
    let env_obj = value["services"][&key]["managed"]["env"]
        .as_object()
        .expect("ManagedSpec.env 应是对象");
    assert!(
        !env_obj.contains_key("PSMATE_SECRET_TOKEN"),
        "env 对象里不该有非白名单键：{env_obj:?}"
    );
    assert!(
        env_obj.contains_key("PATH"),
        "白名单键 PATH 应落盘：{env_obj:?}"
    );

    client
        .call(Request::Shutdown {
            stop_services: true,
        })
        .expect("Shutdown 应成功");
    let _ = (pid, _started);
    env.assert_no_leftovers();
}

// ---------------------------------------------------------------------------
// 补充测试 C：server_rejects_oversized_line（服务端超长行，Task 10 遗留）
// ---------------------------------------------------------------------------

#[test]
fn server_rejects_oversized_line() {
    let mut env = TestEnv::new("ops-oversize");
    env.spawn_foreground();

    let stream = UnixStream::connect(env.socket_path()).expect("socket 应能连");
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("设读超时失败");
    let mut writer = stream.try_clone().expect("克隆写端失败");
    let mut reader = BufReader::new(stream);

    // 发一条超过 1 MiB 的单行请求。
    let mut line = b"{\"id\":11,\"cmd\":\"list\",\"args\":{\"pad\":\"".to_vec();
    line.resize(line.len() + (1 << 20), b'A');
    line.extend_from_slice(b"\"}}\n");
    writer.write_all(&line).expect("发送超长行失败");

    // 回 InvalidArgument，然后连接被关（再读就是 EOF）。
    let mut buf = Vec::new();
    reader.read_until(b'\n', &mut buf).expect("读应答失败");
    let text = String::from_utf8_lossy(&buf);
    assert!(
        text.contains("invalid_argument"),
        "超长行应回 invalid_argument：{text}"
    );
    let mut eof = Vec::new();
    reader.read_to_end(&mut eof).expect("读 EOF 失败");
    assert!(eof.is_empty(), "回完错误后连接应被关闭");

    // 守护进程没死：重新连上，合法请求照常应答。
    let mut client = connect(&env);
    let snap = list(&mut client);
    assert_eq!(snap.proto_version, psmate_proto::PROTO_VERSION);

    client
        .call(Request::Shutdown {
            stop_services: false,
        })
        .ok();
    env.assert_no_leftovers();
}

// ---------------------------------------------------------------------------
// 补充测试：retention_sweep_removes_expired_logs（终审 Important #2：
// 「日志保留 7 天」要真的有人按天数清理，不能只是存了个设置）
// ---------------------------------------------------------------------------

/// 把文件的修改时间改到指定时刻（replicate logs.rs 的同名帮手）。
fn ops_set_mtime(path: &Path, at: SystemTime) {
    let file = std::fs::OpenOptions::new()
        .append(true)
        .open(path)
        .expect("打开文件以设置时间失败");
    file.set_times(std::fs::FileTimes::new().set_accessed(at).set_modified(at))
        .expect("设置文件时间失败");
}

#[test]
fn retention_sweep_removes_expired_logs() {
    let mut env = TestEnv::new("ops-retention");
    // 保留清理巡检间隔缩到 1 秒（默认 1 小时），空闲退出不动（60 秒）。
    let out = env.run_psmate_env(&["ls"], &[("PSMATE_RETENTION_SWEEP_SECONDS", Some("1"))]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "ls 应拉起守护进程并成功，stderr：{}",
        String::from_utf8_lossy(&out.stderr)
    );

    // 托管日志的形状：16 位十六进制键 .log。一个 10 天前（过期），一个
    // 刚写（保留）；旁边一个 daemon.log 不是托管日志，永远不动。
    let logs_dir = env.root().join("logs");
    std::fs::create_dir_all(&logs_dir).expect("建日志目录失败");
    let old_ours = logs_dir.join("1111111111111111.log");
    let fresh_ours = logs_dir.join("2222222222222222.log");
    let foreign = logs_dir.join("daemon.log");
    for path in [&old_ours, &fresh_ours, &foreign] {
        std::fs::write(path, "x".repeat(64)).expect("写日志文件失败");
    }
    let ten_days_ago_ms = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .expect("系统时钟应正常")
        .as_millis() as i64
        - 10 * 86_400_000;
    let ten_days_ago = SystemTime::UNIX_EPOCH + Duration::from_millis(ten_days_ago_ms as u64);
    ops_set_mtime(&old_ours, ten_days_ago);
    ops_set_mtime(&foreign, ten_days_ago);

    // 巡检 1 秒一轮，8 秒足够（正常一轮就清）。
    let deadline = Instant::now() + Duration::from_secs(8);
    while old_ours.exists() {
        assert!(
            Instant::now() < deadline,
            "过期的托管日志应被保留清理巡检删掉（8 秒内没删）"
        );
        thread::sleep(Duration::from_millis(200));
    }
    assert!(fresh_ours.exists(), "没过期的托管日志不应动");
    assert!(foreign.exists(), "daemon.log 不是托管日志，不应动");

    // 收尾：停掉守护进程（无托管服务，直接 stop）。
    let stop = env.run_psmate(&["daemon", "stop"]);
    assert_eq!(
        stop.status.code(),
        Some(0),
        "daemon stop 应成功：{}",
        String::from_utf8_lossy(&stop.stderr)
    );
    env.assert_no_leftovers();
}
