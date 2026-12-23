//! Task 16 的故障集成测试：并发同规格、端口冲突、守护进程崩溃/重启、
//! 服务发现时延、日志洪水下的列表时延、空闲退出；外加 Task 15 台账四条
//! Deferred 里三条的修复测试（setsid、写泵封顶、-2 后缀停止——第四条
//! 同键粒度是注释性已知限制，没有测试）。
//!
//! 全部走真守护进程 + 真 psmate 二进制 + socket 全链路。安全线同全局约束：
//! 独立临时 PSMATE_HOME、所有进程带 `PSMATE_TEST_ID` 标记、结束
//! `assert_no_leftovers` 核对无残留。测试只对自己 spawn 的带标记进程发
//! 信号，采样看到的系统服务一律只读观察。

mod common;

use std::io::{ErrorKind, Read, Write};
use std::net::TcpListener;
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

use common::{pgid_of, pid_alive, wait_pid_gone, TestEnv, WAIT_LIMIT};
use psmate_core::key::service_key;
use serde_json::Value;

/// 坏客户端等待被断开的上限：正常路径秒级，超时大多意味着还没封顶。
const DISCONNECT_LIMIT: Duration = Duration::from_secs(12);

/// 造一个项目目录，返回规范化路径（键按它算，和 daemon 侧同口径）。
fn make_dir(env: &TestEnv, name: &str) -> PathBuf {
    let path = env.root().join(name);
    std::fs::create_dir_all(&path).expect("创建项目目录失败");
    path.canonicalize().expect("规范化路径失败")
}

/// 挑一个当前空闲的 TCP 端口（bind(0) 后立刻放手；拿到的端口在测试窗口
/// 内被别人抢走的概率可以忽略）。
fn free_port() -> u16 {
    let listener = TcpListener::bind(("127.0.0.1", 0)).expect("绑 0 端口失败");
    listener.local_addr().expect("取端口失败").port()
}

/// 从一行 JSON 里取 warnings 数组中某个告警的参数（externally tagged：
/// 告警形如 {"duplicate":{"count":2}}）。
fn warning_param(row: &Value, warning: &str, field: &str) -> Option<u64> {
    row["warnings"]
        .as_array()?
        .iter()
        .find_map(|w| w[warning][field].as_u64())
}

/// 行是否在跑（启动中/运行中）。
fn is_live(row: &Value) -> bool {
    matches!(row["state"].as_str(), Some("running") | Some("starting"))
}

/// 数一段文本里子串出现的次数（好客户端收快照计数用）。
fn count_substring(haystack: &[u8], needle: &str) -> usize {
    let needle = needle.as_bytes();
    if needle.is_empty() || haystack.len() < needle.len() {
        return 0;
    }
    haystack
        .windows(needle.len())
        .filter(|window| window == &needle)
        .count()
}

/// 同键两个托管实例的最_common 断言：快照里两行、裸键 + `-2` 后缀、
/// 都挂着 Duplicate{2}。返回两行的 pid（先裸键后 -2）。
fn wait_two_instances(env: &mut TestEnv, key: &str) -> (i32, i32) {
    let key = key.to_string();
    let (bare, suffixed) =
        env.wait_ls_until("同键两行出现在列表里", WAIT_LIMIT, false, |rows| {
            let bare = rows.iter().find(|row| row["id"] == key.as_str())?;
            let suffixed = rows
                .iter()
                .find(|row| row["id"] == format!("{key}-2"))?
                .clone();
            Some((bare.clone(), suffixed))
        });
    for (tag, row) in [("裸键行", &bare), ("-2 行", &suffixed)] {
        assert_eq!(row["managed"], true, "{tag} 应是托管行：{row}");
        assert!(is_live(row), "{tag} 应在跑：{row}");
        assert_eq!(
            warning_param(row, "duplicate", "count"),
            Some(2),
            "{tag} 应挂 Duplicate{{2}}：{row}"
        );
    }
    let pid_bare = bare["pid"].as_i64().expect("裸键行应有 pid") as i32;
    let pid_suffixed = suffixed["pid"].as_i64().expect("-2 行应有 pid") as i32;
    assert_ne!(pid_bare, pid_suffixed, "两行应是两个不同的进程");
    (pid_bare, pid_suffixed)
}

/// Task 16-1：同 HOME 同 cwd 同命令连跑两次 run（不等第一个结束），
/// 快照里两行同键、第二行 `-2`、都挂 Duplicate{2}。
#[test]
fn concurrent_same_spec_yields_two_instances_flagged_duplicate() {
    let mut env = TestEnv::new("f-dup");
    let cwd = make_dir(&env, "proj");
    let cwd_s = cwd.display().to_string();
    let args = ["run", "--cwd", cwd_s.as_str(), "--", "sleep", "60"];
    env.spawn_psmate(&args);
    env.spawn_psmate(&args);

    let key = service_key(&cwd, "sleep");
    let (pid_bare, pid_suffixed) = wait_two_instances(&mut env, &key);
    env.track("同键实例A(sleep)", pid_bare);
    env.track("同键实例B(sleep)", pid_suffixed);
    env.track_daemon_pid().expect("守护进程应在跑");

    env.assert_no_leftovers();
}

/// Task 16-2：两个 python3 -m http.server 绑同一端口，第一个成功，
/// 第二个子进程退出码 1、daemon 侧 Failed/Exited{1}。
#[test]
fn same_port_second_one_fails_with_exit_1() {
    let mut env = TestEnv::new("f-port");
    let cwd = make_dir(&env, "proj");
    let port = free_port();
    let port_s = port.to_string();
    env.spawn_psmate(&[
        "run",
        "--cwd",
        cwd.display().to_string().as_str(),
        "--",
        "python3",
        "-m",
        "http.server",
        &port_s,
    ]);

    // 等第一个实例真的把端口听上（行在跑且端口已识别），再起第二个。
    let port_u64 = port as u64;
    let first = env.wait_ls_until(
        "第一个 http.server 监听端口",
        WAIT_LIMIT,
        false,
        |rows| {
            rows.iter()
                .find(|row| row["port"].as_u64() == Some(port_u64) && is_live(row))
                .cloned()
        },
    );
    let pid_first = first["pid"].as_i64().expect("第一行应有 pid") as i32;
    env.track("第一个 http.server", pid_first);

    // 第二个：子进程绑不上端口，退出码 1 从 ExitStatus 传回 CLI run。
    let second = env.run_psmate(&[
        "run",
        "--cwd",
        cwd.display().to_string().as_str(),
        "--",
        "python3",
        "-m",
        "http.server",
        &port_s,
    ]);
    assert_eq!(
        second.status.code(),
        Some(1),
        "第二个同端口实例应按子进程的退出码 1 退出，stderr：{}",
        String::from_utf8_lossy(&second.stderr)
    );

    // daemon 侧：同键第二行是失败行，挂 Exited{1}。
    let key = service_key(&cwd, "python3");
    let failed = env.wait_ls_until(
        "失败行（键-2）出现在列表里",
        WAIT_LIMIT,
        true,
        |rows| {
            rows.iter()
                .find(|row| row["id"] == format!("{key}-2"))
                .cloned()
        },
    );
    assert_eq!(failed["state"], "failed", "第二行应是异常退出：{failed}");
    assert_eq!(
        warning_param(&failed, "exited", "code"),
        Some(1),
        "失败行应挂 Exited{{1}}：{failed}"
    );

    // 第一个实例不受影响，还活着。
    assert!(pid_alive(pid_first), "第一个实例应还活着");
    env.track_daemon_pid().expect("守护进程应在跑");
    env.assert_no_leftovers();
}

/// Task 16-3：kill -9 守护进程 ⇒ 托管的子进程还活着；守护进程重新拉起后
/// 能认出它（在跑、可重启、日志来源缺失带原因）。
#[test]
fn daemon_crash_leaves_children_alive() {
    let mut env = TestEnv::new("f-crash");
    let cwd = make_dir(&env, "proj");
    let port = free_port();
    let port_s = port.to_string();
    let cwd_s = cwd.display().to_string();
    // 名字用 --name server：观察侧对 python -m http.server 推的名字就是
    // "server"（-m 的模块名按 rsplit('.') 取末段），重启后观察行的键和
    // run 键一致，daemon 才认得出。
    env.spawn_psmate(&[
        "run",
        "--name",
        "server",
        "--cwd",
        cwd_s.as_str(),
        "--",
        "python3",
        "-m",
        "http.server",
        &port_s,
    ]);
    let key = service_key(&cwd, "server");
    let row = env.wait_ls_until("托管行出现在在跑列表", WAIT_LIMIT, false, |rows| {
        rows.iter()
            .find(|row| row["id"] == key.as_str() && is_live(row))
            .cloned()
    });
    let svc_pid = row["pid"].as_i64().expect("托管行应有 pid") as i32;
    env.track("托管的 http.server", svc_pid);
    let daemon_pid = env.track_daemon_pid().expect("守护进程应在跑");

    // kill -9 守护进程。
    unsafe {
        libc::kill(daemon_pid, libc::SIGKILL);
    }
    assert!(
        wait_pid_gone(daemon_pid, Duration::from_secs(5)),
        "守护进程应被 kill -9 杀掉"
    );
    thread::sleep(Duration::from_millis(300));
    assert!(pid_alive(svc_pid), "守护进程被杀后托管的子进程应还活着");

    // 守护进程重新拉起（psmate 自动 ensure），能认出它。
    let out = env.run_psmate(&["ls"]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "重启后的 ls 应成功，stderr：{}",
        String::from_utf8_lossy(&out.stderr)
    );
    // 新拉起的守护进程也要进跟踪表，结束核对才不会漏。
    env.track_daemon_pid().expect("重启后的守护进程应在跑");
    let row2 = env.wait_ls_until(
        "重启后认出同一个键且在跑",
        WAIT_LIMIT,
        false,
        |rows| {
            rows.iter()
                .find(|row| row["id"] == key.as_str() && is_live(row))
                .cloned()
        },
    );
    assert_eq!(
        row2["pid"].as_i64(),
        Some(svc_pid as i64),
        "应是同一个进程：{row2}"
    );
    assert_eq!(
        row2["restartable"], true,
        "托管过的键重新拉起后应标记可重启：{row2}"
    );
    let source = &row2["log_source"];
    let reason = source["unavailable"]["reason"].as_str();
    assert!(
        reason.is_some_and(|text| !text.is_empty()),
        "监督者没了，日志来源应缺失并带原因：{row2}"
    );

    // 收尾：新守护进程按观察路径停掉它，再优雅停机。
    let out = env.run_psmate(&["stop", key.as_str()]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "重启后的守护进程应能停掉它，stderr：{}",
        String::from_utf8_lossy(&out.stderr)
    );
    env.wait_service_gone(&key);
    env.run_psmate(&["daemon", "stop"]);
    env.assert_no_leftovers();
}

/// Task 16-4：正常停守护进程（--force，不停服务）再起 ⇒ 状态对、能停能重启。
///
/// 不带 --name：run 键按 argv 推（python3），start 重新拉起时也是按 argv
/// 重推的（ManagedSpec 没有 name 字段，见 backend::launch 的已知限制），
/// 两者一致，start 落回同一个键。观察侧对 python -m http.server 推的名字
/// 是 "server"（-m 取末段），所以重启后的孤儿进程挂在另一个键上——
/// 「认得出」断言的是原键的 AC-10 停止行（可重启）+ 孤儿行还在跑。
#[test]
fn daemon_restart_reattaches_managed() {
    let mut env = TestEnv::new("f-restart");
    let cwd = make_dir(&env, "proj");
    let port = free_port();
    let port_s = port.to_string();
    let cwd_s = cwd.display().to_string();
    env.spawn_psmate(&[
        "run",
        "--cwd",
        cwd_s.as_str(),
        "--",
        "python3",
        "-m",
        "http.server",
        &port_s,
    ]);
    let key = service_key(&cwd, "python3");
    let row = env.wait_ls_until("托管行出现在在跑列表", WAIT_LIMIT, false, |rows| {
        rows.iter()
            .find(|row| row["id"] == key.as_str() && is_live(row))
            .cloned()
    });
    let svc_pid = row["pid"].as_i64().expect("托管行应有 pid") as i32;
    env.track("原来的 http.server", svc_pid);
    let daemon_pid = env.track_daemon_pid().expect("守护进程应在跑");

    // --force 只停守护进程：服务转成可重启的行，进程还活着。
    let out = env.run_psmate(&["daemon", "stop", "--force"]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "daemon stop --force 应成功，stderr：{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        wait_pid_gone(daemon_pid, Duration::from_secs(5)),
        "守护进程应已退出"
    );
    assert!(pid_alive(svc_pid), "--force 不停服务，进程应还活着");

    // 守护进程重新拉起，状态对：
    // - 原键从 state 恢复出「已停止、可重启」的行（AC-10）；
    // - 孤儿进程还在跑，观察行认得出它（同一个 pid）。
    let out = env.run_psmate(&["ls"]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "重启后的 ls 应成功，stderr：{}",
        String::from_utf8_lossy(&out.stderr)
    );
    // 新拉起的守护进程也要进跟踪表，结束核对才不会漏。
    env.track_daemon_pid().expect("重启后的守护进程应在跑");
    let (restored, orphan) = env.wait_ls_until(
        "重启后恢复行和孤儿行都出现",
        WAIT_LIMIT,
        true,
        |rows| {
            let restored = rows.iter().find(|row| row["id"] == key.as_str())?;
            let orphan = rows
                .iter()
                .find(|row| row["pid"].as_i64() == Some(svc_pid as i64))?;
            Some((restored.clone(), orphan.clone()))
        },
    );
    assert_eq!(
        restored["restartable"], true,
        "托管过的键重起后应恢复成可重启的行（AC-10）：{restored}"
    );
    assert_ne!(
        orphan["id"],
        key.as_str(),
        "孤儿进程按观察名（server）另立键，不该和恢复行混在一个键里：{orphan}"
    );

    // 能停：孤儿行按观察路径停（(pid, 启动时刻) 重核身份）。
    let orphan_key = orphan["id"].as_str().expect("孤儿行 id").to_string();
    let out = env.run_psmate(&["stop", orphan_key.as_str()]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "stop 应停掉孤儿，stderr：{}",
        String::from_utf8_lossy(&out.stderr)
    );
    env.wait_service_gone(&orphan_key);
    assert!(!pid_alive(svc_pid), "stop 返回后进程应已退出");

    // 能重启：start 按 state 里的 ManagedSpec 起新实例，落回原键
    //（ManagedSpec 不带 name，重推的服务名和当初 run 的缺省名一致）。
    let out = env.run_psmate(&["start", key.as_str()]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "start 应能重新拉起，stderr：{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let row3 = env.wait_ls_until(
        "start 后托管的新实例落回原键在跑",
        WAIT_LIMIT,
        false,
        |rows| {
            rows.iter()
                .find(|row| row["id"] == key.as_str() && row["managed"] == true && is_live(row))
                .cloned()
        },
    );
    let new_pid = row3["pid"].as_i64().expect("新实例应有 pid") as i32;
    assert_ne!(new_pid, svc_pid, "重启出来的应是新进程，不是原来的孤儿");
    env.track("start 起的新实例", new_pid);

    env.run_psmate(&["daemon", "stop", "--services"]);
    env.assert_no_leftovers();
}

/// Task 16-5（AC-01）：临时 git 仓库里直连起一个 http.server，
/// 5 秒内出现在 ls --json 里。
#[test]
fn discovered_service_shows_up_within_five_seconds() {
    let mut env = TestEnv::new("f-disc");
    env.spawn_foreground();
    // 有 Watch 连着时采样 2 秒一轮（真实使用里界面就挂着 Watch）。
    let _watch = env.hold_watch();

    // 临时 git 仓库。
    let repo = env.root().join("repo-disc");
    std::fs::create_dir_all(&repo).expect("建仓库目录失败");
    let init = Command::new("git")
        .arg("init")
        .current_dir(&repo)
        .env("PSMATE_TEST_ID", format!("psmate-test-{}", env.case_name()))
        .output()
        .expect("git init 执行失败");
    assert!(
        init.status.success(),
        "git init 应成功：{}",
        String::from_utf8_lossy(&init.stderr)
    );

    // 直连起服务，开始计时。它是测试进程的直接子进程：句柄留在手里，
    // 收尾用 try_wait 收尸——丢掉句柄的话 SIGTERM 后的僵尸会让
    // kill(pid,0) 探测把它永远当活进程。
    let port = free_port();
    let mut http = {
        let mut cmd = Command::new("python3");
        cmd.args(["-m", "http.server", &port.to_string()])
            .current_dir(&repo)
            .env("PSMATE_TEST_ID", format!("psmate-test-{}", env.case_name()))
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .process_group(0);
        cmd.spawn().expect("python3 http.server 启动失败")
    };
    let pid = http.id() as i32;
    env.track("直连的 http.server", pid);
    let started = Instant::now();
    let pid_i64 = pid as i64;
    let project = repo
        .file_name()
        .and_then(|name| name.to_str())
        .expect("目录名");
    let row = env.wait_ls_until(
        "http.server 出现在 ls --json",
        Duration::from_secs(5),
        false,
        |rows| {
            rows.iter()
                .find(|row| row["pid"].as_i64() == Some(pid_i64))
                .cloned()
        },
    );
    let elapsed = started.elapsed();
    assert!(
        elapsed < Duration::from_secs(5),
        "AC-01：服务应在 5 秒内被发现，实际 {elapsed:?}"
    );
    assert_eq!(row["project"], project, "项目名应是 git 仓库目录名：{row}");
    assert_eq!(row["managed"], false, "直连的服务不是托管行：{row}");

    // 收尾：SIGTERM 停直连的服务。它是测试进程的直接子进程，退出后是
    // 僵尸——kill(pid,0) 探测会把僵尸当活进程，必须用句柄 try_wait 收尸。
    unsafe {
        libc::kill(-pid, libc::SIGTERM);
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match http.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(50));
            }
            _ => panic!("直连服务应被 SIGTERM 停掉"),
        }
    }
    env.run_psmate(&["daemon", "stop"]);
    env.assert_no_leftovers();
}

/// Task 16-6：一个 psmate run 往 stdout 洪水输出，期间并发反复 psmate ls，
/// 单次耗时 < 200 毫秒。
#[test]
fn list_stays_fast_under_log_flood() {
    let mut env = TestEnv::new("f-flood-ls");
    let cwd = make_dir(&env, "proj");
    let cwd_s = cwd.display().to_string();
    env.spawn_psmate(&[
        "run",
        "--name",
        "flood",
        "--cwd",
        cwd_s.as_str(),
        "--",
        "sh",
        "-c",
        "while true; do echo spam; done",
    ]);
    env.wait_service("flood");
    env.track_daemon_pid().expect("守护进程应在跑");

    // 洪水进行中反复 ls，单次都要快。
    let mut worst = Duration::ZERO;
    for attempt in 1..=5 {
        let started = Instant::now();
        let out = env.run_psmate(&["ls"]);
        let elapsed = started.elapsed();
        assert_eq!(
            out.status.code(),
            Some(0),
            "洪水期间第 {attempt} 次 ls 应成功，stderr：{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            elapsed < Duration::from_millis(200),
            "洪水期间 ls 应在 200 毫秒内返回，第 {attempt} 次实际 {elapsed:?}"
        );
        worst = worst.max(elapsed);
    }
    eprintln!("洪水期间 5 次 ls 最慢耗时 {worst:?}");

    env.run_psmate(&["daemon", "stop", "--services"]);
    env.assert_no_leftovers();
}

/// Task 16-7：无连接无托管 60 秒 ⇒ 守护进程自己退出。空闲阈值用
/// PSMATE_IDLE_EXIT_SECONDS 缩短（默认 60 秒不变，测试等不起真 60 秒）。
#[test]
fn daemon_exits_after_idle_without_clients_or_children() {
    let mut env = TestEnv::new("f-idle");
    let out = env.run_psmate_env(&["ls"], &[("PSMATE_IDLE_EXIT_SECONDS", Some("2"))]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "ls 应拉起守护进程并成功，stderr：{}",
        String::from_utf8_lossy(&out.stderr)
    );
    // ls 的连接已经断了：无订阅、无托管、距最后一次请求满阈值 ⇒ 自己退。
    // 巡检 5 秒一轮，阈值 2 秒，15 秒上限足够宽。探测 socket 而不是 pid：
    // 并行负载下 pid 复用会骗过 pid_alive（终审修复轮实测）。
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut daemon_gone = false;
    while Instant::now() < deadline {
        match std::os::unix::net::UnixStream::connect(env.socket_path()) {
            Err(_) => {
                daemon_gone = true;
                break;
            }
            Ok(stream) => drop(stream),
        }
        thread::sleep(Duration::from_millis(200));
    }
    assert!(
        daemon_gone,
        "空闲后守护进程应自己退出（15 秒内 socket 仍可连）"
    );
    env.assert_no_leftovers();
}

/// Task 17 重连场景的回归：空闲服务的日志跟随订阅没有推送失败可依赖，
/// 连接结束时必须显式注销。泄漏的后果有两个：订阅连着写泵不释放（实测
/// RSS 46→48→61 MiB 爬升），以及空闲退出的 subscriber_count 永远不归零。
/// 本测试走第二条路端到端钉住：反复建断 `logs -f` 之后，daemon 必须能
/// 空闲退出（退不了就是订阅还挂着）。
#[test]
fn churned_logs_follows_allow_idle_exit() {
    let mut env = TestEnv::new("f-churn-idle");
    let cwd = make_dir(&env, "proj");

    // 后台托管一个常驻服务（日志跟着它订阅；服务本身安静，没有任何
    // 推送，正是泄漏场景）。run 是前台命令，后台起并跟踪。
    let mut run = env
        .psmate_command(&[
            "run",
            "--name",
            "churn",
            "--cwd",
            cwd.to_str().expect("cwd 可转字符串"),
            "--",
            "sleep",
            "300",
        ])
        .env("PSMATE_IDLE_EXIT_SECONDS", "2")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("psmate run 应能启动");
    let run_cli_pid = run.id() as i32;
    env.track("run 的 CLI", run_cli_pid);

    // 等 ls 里能看到这个服务（daemon 冷启动 + 采样入快照，手工实测约
    // 4 秒，给 15 秒余量）。
    let id_row = env.wait_ls_until(
        "churn 出现在 ls --json",
        Duration::from_secs(15),
        false,
        |rows| rows.iter().find(|row| row["name"] == "churn").cloned(),
    );
    let id = id_row["id"].as_str().expect("服务行应带 id").to_string();

    // 反复建断 logs -f：每次都是「订阅注册 → 客户端被杀 → 连接结束」。
    for _ in 0..12 {
        let mut logs = env
            .psmate_command(&["logs", &id, "-f"])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("psmate logs 应能启动");
        thread::sleep(Duration::from_millis(600));
        logs.kill().expect("杀掉 logs -f");
        let _ = logs.wait();
    }

    // 停掉托管服务：此后 daemon 进入空闲（无订阅、无托管）。
    let stop = env.run_psmate(&["stop", "churn"]);
    assert_eq!(
        stop.status.code(),
        Some(0),
        "停止 churn 应成功：{}",
        String::from_utf8_lossy(&stop.stderr)
    );
    let _ = run.wait();

    // 订阅若还挂着，subscriber_count 永远不归零，daemon 退不了。
    // 探测 socket 不可连而不是 pid——并行测试大量产生进程，daemon 退出
    // 后 pid 可能被复用，pid_alive 会被骗（终审修复轮实测 60 秒假阴性）。
    let deadline = Instant::now() + Duration::from_secs(120);
    let mut daemon_gone = false;
    while Instant::now() < deadline {
        match std::os::unix::net::UnixStream::connect(env.socket_path()) {
            Err(_) => {
                daemon_gone = true;
                break;
            }
            Ok(stream) => drop(stream),
        }
        thread::sleep(Duration::from_millis(300));
    }
    assert!(
        daemon_gone,
        "churn 后守护进程应空闲退出（120 秒内 socket 仍可连，说明日志跟随订阅泄漏）"
    );
    env.assert_no_leftovers();
}

/// Deferred ①：ensure_daemon 拉起的 daemon 必须 setsid——终端 Ctrl-C
/// （SIGINT 发给整个前台进程组）时 daemon 还活着、服务还能正常停。
/// 测试只对自己 spawn 的带标记进程组发信号。
#[test]
fn daemon_survives_sigint_to_cli_process_group() {
    let mut env = TestEnv::new("f-setsid");
    let cwd = make_dir(&env, "proj");
    let cwd_s = cwd.display().to_string();
    let cli_pid = env.spawn_psmate(&[
        "run",
        "--name",
        "sigsvc",
        "--cwd",
        cwd_s.as_str(),
        "--",
        "sleep",
        "60",
    ]);
    let row = env.wait_service("sigsvc");
    let key = row["id"].as_str().expect("行 id").to_string();
    let svc_pid = row["pid"].as_i64().expect("托管行应有 pid") as i32;
    env.track("sigsvc(sleep)", svc_pid);
    let daemon_pid = env.track_daemon_pid().expect("守护进程应在跑");

    // daemon 应已 setsid：不在 CLI 的前台进程组里（CLI 自己是组长）。
    let daemon_pg = pgid_of(daemon_pid).expect("取 daemon 进程组失败");
    assert_ne!(
        daemon_pg, cli_pid,
        "daemon 的进程组不应是 CLI 的前台组（应 setsid 自立）"
    );

    // 往 CLI 的进程组发 SIGINT（组 id 就是 CLI 自己的 pid）。
    unsafe {
        libc::kill(-cli_pid, libc::SIGINT);
    }
    assert_eq!(
        env.wait_child_exit(cli_pid, WAIT_LIMIT),
        130,
        "CLI 收到 SIGINT 应按 130 退出"
    );
    assert!(
        pid_alive(daemon_pid),
        "CLI 组收到 SIGINT 后 daemon 应还活着"
    );

    // 服务被 CLI 的信号转发停掉：daemon 活着才送得到。
    env.wait_service_gone(&key);
    assert!(!pid_alive(svc_pid), "服务应已被停止");

    // daemon 仍能正常工作：再托管一个、再停掉。
    let cli2 = env.spawn_psmate(&[
        "run",
        "--name",
        "sigsvc2",
        "--cwd",
        cwd_s.as_str(),
        "--",
        "sleep",
        "60",
    ]);
    // SIGINT 可能带走过一个 daemon、psmate 又拉起过新的：把当前的记进
    // 跟踪表（重复跟踪无害，结束核对会重复核对一次）。
    env.track_daemon_pid();
    let row2 = env.wait_service("sigsvc2");
    let key2 = row2["id"].as_str().expect("行 id").to_string();
    let pid2 = row2["pid"].as_i64().expect("pid") as i32;
    env.track("sigsvc2(sleep)", pid2);
    let out = env.run_psmate(&["stop", key2.as_str()]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "daemon 应还能执行 stop，stderr：{}",
        String::from_utf8_lossy(&out.stderr)
    );
    env.wait_service_gone(&key2);
    // run 的 CLI 还挂着：服务被 stop（SIGTERM）停掉，CLI 按子进程的
    // 归一化退出码 128+SIGTERM=143 退出。
    assert_eq!(
        env.wait_child_exit(cli2, WAIT_LIMIT),
        143,
        "服务被 stop 停掉后，挂着的 run 应按 143 退出"
    );

    env.run_psmate(&["daemon", "stop"]);
    env.assert_no_leftovers();
}

/// Deferred ③：写泵通道封顶。日志洪水 + 一个订阅后不读的客户端 ⇒
/// 连续丢弃超阈值后主动断开它（读到 EOF），丢弃计数落进 daemon.log；
/// 普通客户端（ls）和正常读的 Watch 客户端不受影响。
#[test]
fn slow_client_gets_disconnected_and_queue_stays_bounded() {
    let mut env = TestEnv::new("f-pump");
    let cwd = make_dir(&env, "proj");
    let cwd_s = cwd.display().to_string();
    env.spawn_psmate(&[
        "run",
        "--name",
        "flood",
        "--cwd",
        cwd_s.as_str(),
        "--",
        "sh",
        "-c",
        "while true; do echo spam; done",
    ]);
    env.wait_service("flood");
    env.track_daemon_pid().expect("守护进程应在跑");

    // 坏客户端：订阅 Watch 后一个字节都不读。
    let mut bad = UnixStream::connect(env.socket_path()).expect("坏客户端应能连上");
    bad.write_all(b"{\"id\":1,\"cmd\":\"watch\"}\n")
        .expect("坏客户端发 Watch 失败");
    // 好客户端：订阅 Watch 并持续读。
    let mut good = UnixStream::connect(env.socket_path()).expect("好客户端应能连上");
    good.write_all(b"{\"id\":1,\"cmd\":\"watch\"}\n")
        .expect("好客户端发 Watch 失败");

    // 洪水期间普通 ls 正常。
    for _ in 0..3 {
        let out = env.run_psmate(&["ls"]);
        assert_eq!(
            out.status.code(),
            Some(0),
            "洪水期间 ls 应正常，stderr：{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    // 好客户端持续收到快照（2 秒一轮；窗口放宽到 8 秒，全量并行跑时
    // 采样线程会被其他测试的负载饿一下，3 秒窗口实测偏紧）。
    good.set_read_timeout(Some(Duration::from_millis(500)))
        .expect("设读超时失败");
    let mut buf = [0u8; 64 * 1024];
    let mut snapshots = 0;
    let deadline = Instant::now() + Duration::from_secs(8);
    while Instant::now() < deadline {
        match good.read(&mut buf) {
            Ok(0) => panic!("好客户端不应被断开"),
            Ok(n) => snapshots += count_substring(&buf[..n], "\"event\":\"snapshot\""),
            Err(err)
                if err.kind() == ErrorKind::WouldBlock || err.kind() == ErrorKind::TimedOut => {}
            Err(err) => panic!("好客户端读取出错：{err}"),
        }
    }
    assert!(
        snapshots >= 2,
        "好客户端应持续收到快照，实际 {snapshots} 轮"
    );

    // 坏客户端应在丢弃超阈值后被主动断开（读到 EOF 或连接被拆）。
    bad.set_read_timeout(Some(Duration::from_secs(1)))
        .expect("设读超时失败");
    let deadline = Instant::now() + DISCONNECT_LIMIT;
    let mut disconnected = false;
    while Instant::now() < deadline {
        match bad.read(&mut buf) {
            Ok(0) => {
                disconnected = true;
                break;
            }
            Ok(_) => {} // 断开前积压的行，读掉就是
            Err(err)
                if err.kind() == ErrorKind::WouldBlock || err.kind() == ErrorKind::TimedOut => {}
            Err(_) => {
                // 连接被强拆（ECONNRESET 等）也算断开。
                disconnected = true;
                break;
            }
        }
    }
    assert!(
        disconnected,
        "不读的客户端应在丢弃超阈值后被断开（{DISCONNECT_LIMIT:?} 内没等到）"
    );

    // 丢弃累计可查：daemon.log 里要有丢弃记录。
    let log =
        std::fs::read_to_string(env.root().join("logs").join("daemon.log")).unwrap_or_default();
    assert!(
        log.contains("丢弃"),
        "daemon.log 应记录事件丢弃（丢弃累计可查）"
    );

    env.run_psmate(&["daemon", "stop", "--services"]);
    env.assert_no_leftovers();
}

/// Deferred ④：托管 `-2` 后缀行 stop 走 Supervisor 按 run 定位，
/// 停到对的实例；另一个实例不受影响。
#[test]
fn stop_with_suffix_id_hits_right_instance() {
    let mut env = TestEnv::new("f-suffix");
    let cwd = make_dir(&env, "proj");
    let cwd_s = cwd.display().to_string();
    let args = ["run", "--cwd", cwd_s.as_str(), "--", "sleep", "60"];
    env.spawn_psmate(&args);
    env.spawn_psmate(&args);

    let key = service_key(&cwd, "sleep");
    let (pid_bare, pid_suffixed) = wait_two_instances(&mut env, &key);
    env.track("同键实例A(sleep)", pid_bare);
    env.track("同键实例B(sleep)", pid_suffixed);
    env.track_daemon_pid().expect("守护进程应在跑");

    // 停 `-2` 那个实例。
    let out = env.run_psmate(&["stop", &format!("{key}-2")]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "停 -2 后缀实例应成功，stderr：{}",
        String::from_utf8_lossy(&out.stderr)
    );

    // -2 行从在跑列表消失，裸键行原地不动（同一个 pid）。
    let key_owned = key.clone();
    env.wait_ls_until(
        "-2 行消失、裸键行原地不动",
        WAIT_LIMIT,
        false,
        |rows| {
            if rows.iter().any(|row| row["id"] == format!("{key_owned}-2")) {
                return None;
            }
            let bare = rows.iter().find(|row| row["id"] == key_owned.as_str())?;
            if bare["pid"].as_i64() != Some(pid_bare as i64) {
                return None;
            }
            Some(bare.clone())
        },
    );
    assert!(pid_alive(pid_bare), "另一个实例应还活着");
    assert!(!pid_alive(pid_suffixed), "-2 实例应已停止");

    env.run_psmate(&["daemon", "stop", "--services"]);
    env.assert_no_leftovers();
}
