//! Task 13 托管子进程的测试：起的全是真实子进程（sleep、sh、true/false），
//! 子进程环境带 `PSMATE_TEST_ID=psmate-test-…` 标记；结束核对没有残留
//! （common::assert_no_leftovers，Supervisor 自己的 Drop 也会对登记的
//! 进程组 SIGKILL 并收尸，两道保险）。

mod common;

use std::collections::BTreeMap;
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::TestEnv;
use psmate_core::key::service_key;
use psmate_daemon::logs::LogStore;
use psmate_daemon::supervisor::{spec_name, OutputSink, RunSpec, Supervisor};
use psmate_proto::types::{ErrorCode, Stream};
use tokio::sync::mpsc;

/// mpsc 通道 sink：收端被 drop 之后 send 失败被静默忽略，
/// 正好模拟「客户端断开不影响子进程」。
struct ChannelSink {
    tx: mpsc::UnboundedSender<(String, Stream, String)>,
}

impl OutputSink for ChannelSink {
    fn line(&self, key: &str, stream: Stream, text: &str) {
        let _ = self.tx.send((key.to_string(), stream, text.to_string()));
    }
}

/// sink + 收端的一对。收端默认不 drop，需要模拟断开的测试自己 drop 它。
/// sink 侧是 `Arc<dyn OutputSink>`，收端是 `(服务键, 流, 行文本)` 的通道。
type SinkPair = (
    Arc<dyn OutputSink>,
    mpsc::UnboundedReceiver<(String, Stream, String)>,
);

fn sink_pair() -> SinkPair {
    let (tx, rx) = mpsc::unbounded_channel();
    (Arc::new(ChannelSink { tx }), rx)
}

/// Supervisor + 1 MiB 环形 / 5 MiB 文件 / 200 MiB 总量的 LogStore，
/// 日志目录放临时环境里。
fn make_supervisor(env: &TestEnv) -> Supervisor {
    let store = Arc::new(LogStore::new(
        env.root().join("logs"),
        5 << 20,
        200 << 20,
        1 << 20,
    ));
    Supervisor::new(store)
}

/// 组装 RunSpec：子进程环境 = PATH（true/false/sh 靠它解析）+ 测试标记。
fn make_spec(env: &TestEnv, case: &str, argv: &[&str]) -> RunSpec {
    let mut child_env = BTreeMap::new();
    if let Some(path) = std::env::var_os("PATH") {
        child_env.insert("PATH".to_string(), path.to_string_lossy().into_owned());
    }
    child_env.insert("PSMATE_TEST_ID".to_string(), format!("psmate-test-{case}"));
    RunSpec {
        argv: argv.iter().map(|s| s.to_string()).collect(),
        cwd: env.root().to_path_buf(),
        env: child_env,
        name: None,
        launcher: None,
    }
}

/// kill(pid, 0) 探测进程是否还活着。
fn pid_alive(pid: i32) -> bool {
    let rc = unsafe { libc::kill(pid, 0) };
    rc == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

/// 落在指定进程组里的进程数（`ps -ax -o pid=,pgid=`）。
fn group_members(pgid: i32) -> usize {
    let output = Command::new("ps")
        .arg("-ax")
        .arg("-o")
        .arg("pid=,pgid=")
        .env("PSMATE_TEST_ID", "psmate-test-group-scan")
        .output()
        .expect("ps 执行失败");
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter(|line| {
            let mut parts = line.split_whitespace();
            let _pid = parts.next();
            parts.next().map(|g| g.parse::<i32>().ok()) == Some(Some(pgid))
        })
        .count()
}

/// G-02 / Task 13：客户端（sink 收端）断开后，托管的子进程必须还活着；
/// terminate 之后整组退出。
#[tokio::test]
async fn child_outlives_client_disconnect() {
    let mut env = TestEnv::new("sup-outlives");
    let sup = make_supervisor(&env);
    let (sink, rx) = sink_pair();

    let run = sup
        .spawn(make_spec(&env, "sup-outlives", &["sleep", "30"]), sink)
        .await
        .expect("spawn 应成功");
    env.track("托管的 sleep", run.pid);
    assert_eq!(run.pgid, run.pid, "process_group(0) 应让子进程自己当组长");
    assert!(run.launcher.is_none(), "本任务不填 launcher，留给 Task 14");

    // 客户端断开：收端丢弃。sink 还在读任务手里，发送失败被忽略。
    drop(rx);

    assert!(pid_alive(run.pid), "客户端断开后子进程应当还活着");

    sup.terminate(&run.key).await.expect("terminate 应成功");
    let deadline = Instant::now() + Duration::from_secs(2);
    while pid_alive(run.pid) && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(!pid_alive(run.pid), "terminate 之后整组应退出");
    assert!(sup.get(&run.key).is_none(), "terminate 之后活行应被移除");

    env.assert_no_leftovers();
}

/// R-10：停止对整个进程组发信号。`sh -c 'sleep 300 & wait'` 的 sleep 孙进程
/// 和 sh 同组，TERM 整组后两个都得没。
#[tokio::test]
async fn terminate_kills_whole_tree() {
    let mut env = TestEnv::new("sup-tree");
    let sup = make_supervisor(&env);
    let (sink, _rx) = sink_pair();

    let run = sup
        .spawn(
            make_spec(&env, "sup-tree", &["/bin/sh", "-c", "sleep 300 & wait"]),
            sink,
        )
        .await
        .expect("spawn 应成功");
    env.track("sh（含 sleep 孙进程）", run.pid);

    // 等 sleep 孙进程起来。
    tokio::time::sleep(Duration::from_millis(300)).await;
    let before = group_members(run.pgid);
    assert!(
        before >= 2,
        "终止前组里应有 sh 和 sleep 至少两个进程，实际 {before}"
    );

    sup.terminate(&run.key).await.expect("terminate 应成功");

    let after = group_members(run.pgid);
    assert_eq!(after, 0, "终止后组里不应再有任何进程，实际 {after}");
    assert!(!pid_alive(run.pid), "sh 进程应已退出");

    env.assert_no_leftovers();
}

/// terminate 对 TERM 免疫的托管子进程：`trap "" TERM` 的 sh 收 SIGTERM 不
/// 死，terminate 必须在宽限 5 秒耗尽后升级 KILL 并返回 Ok（不能被退出感知
/// 的 child 锁卡死——后台任务锁内 wait 整段生命周期，terminate 排队等它
/// 就永远拿不到锁）。断言用区间不用精确值：宽限 + KILL 轮询 + 收尾约
/// 5–8 秒。exits 里被 KILL 的归一化退出码是 137。
#[tokio::test]
async fn terminate_escalates_to_kill_when_term_ignored() {
    let mut env = TestEnv::new("sup-term-immune");
    let sup = make_supervisor(&env);
    let (sink, _rx) = sink_pair();

    let run = sup
        .spawn(
            RunSpec {
                argv: vec![
                    "/bin/sh".to_string(),
                    "-c".to_string(),
                    "trap \"\" TERM; sleep 30".to_string(),
                ],
                cwd: env.root().to_path_buf(),
                env: {
                    let mut child_env = BTreeMap::new();
                    if let Some(path) = std::env::var_os("PATH") {
                        child_env.insert("PATH".to_string(), path.to_string_lossy().into_owned());
                    }
                    child_env.insert(
                        "PSMATE_TEST_ID".to_string(),
                        "psmate-test-sup-term-immune".to_string(),
                    );
                    child_env
                },
                name: None,
                launcher: None,
            },
            sink,
        )
        .await
        .expect("spawn 应成功");
    env.track("TERM 免疫的 sh", run.pid);

    // 等 trap 执行完：立刻 TERM 会命中 trap 前的默认动作，进程直接死掉，
    // 测不到免疫路径。500ms 足够 sh 完成解析。
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(pid_alive(run.pid), "TERM 之前 sh 应活着");

    let started = Instant::now();
    sup.terminate(&run.key)
        .await
        .expect("TERM 免疫的进程也应在 KILL 升级后 terminate 成功");
    let elapsed = started.elapsed();
    assert!(
        elapsed >= Duration::from_secs(5),
        "应耗尽 5 秒宽限才升级 KILL，实际 {elapsed:?}"
    );
    assert!(
        elapsed < Duration::from_secs(10),
        "terminate 应在宽限 + KILL 的时限内返回，实际 {elapsed:?}"
    );
    assert_eq!(group_members(run.pgid), 0, "组里进程应清零");

    let (code, _) = sup
        .last_exit(&run.key)
        .expect("exits 应有退出记录（watch_exit 收尾或兜底）");
    assert_eq!(code, 137, "被 KILL 的归一化退出码是 137，实际 {code}");

    env.assert_no_leftovers();
}

/// 退出码 0 / 1 / 137 都拿得到（G-02），被信号杀的按 128 + 信号号。
#[tokio::test]
async fn exit_codes_0_1_137() {
    let mut env = TestEnv::new("sup-exit");
    let sup = make_supervisor(&env);
    let (sink, _rx) = sink_pair();

    let code_true = exit_code_of(&sup, &env, &sink, &["true"]).await;
    let code_false = exit_code_of(&sup, &env, &sink, &["false"]).await;
    let code_kill = exit_code_of(&sup, &env, &sink, &["/bin/sh", "-c", "kill -9 $$"]).await;
    assert_eq!(
        (code_true, code_false, code_kill),
        (0, 1, 137),
        "true→0、false→1、kill -9 →137"
    );

    env.assert_no_leftovers();
}

/// 起一个命令并等它退出，返回归一化退出码。
async fn exit_code_of(
    sup: &Supervisor,
    env: &TestEnv,
    sink: &Arc<dyn OutputSink>,
    argv: &[&str],
) -> i32 {
    let run = sup
        .spawn(make_spec(env, "sup-exit", argv), Arc::clone(sink))
        .await
        .expect("spawn 应成功");
    sup.wait_exit(&run.key).await
}

/// 起不来（命令不存在）⇒ Err(SpawnFailed)，状态表里一行都不留。
#[tokio::test]
async fn spawn_failed_leaves_no_row() {
    let mut env = TestEnv::new("sup-spawnfail");
    let sup = make_supervisor(&env);
    let (sink, _rx) = sink_pair();

    let argv = ["/nonexistent-psmate-test-spawnfail"];
    let err = sup
        .spawn(make_spec(&env, "sup-spawnfail", &argv), sink)
        .await
        .expect_err("spawn 应失败");
    assert_eq!(err.code, ErrorCode::SpawnFailed, "错误码应是 spawn_failed");

    // 键生成规则与 spawn 相同：规范化 cwd + spec_name(argv)。
    let cwd = std::fs::canonicalize(env.root()).unwrap_or_else(|_| env.root().to_path_buf());
    let argv_owned: Vec<String> = argv.iter().map(|s| s.to_string()).collect();
    let key = service_key(&cwd, &spec_name(&argv_owned));
    assert!(sup.get(&key).is_none(), "失败的 spawn 不应留行");
    assert!(sup.all().is_empty(), "失败的 spawn 不应留下任何活行");

    env.assert_no_leftovers();
}
