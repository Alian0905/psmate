//! Task 13 日志存储的测试：5 MiB 轮转保留 1 个旧文件、1 MiB 内存环形缓冲、
//! 200 MiB 总量封顶、只读目录不阻塞不 panic、按天数只清 psmate 自己的旧文件。
//! 洪水测试走真子进程（python3 往 stdout 写约 100 MiB），带测试标记。

mod common;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use common::TestEnv;
use psmate_daemon::logs::LogStore;
use psmate_daemon::supervisor::{OutputSink, RunSpec, Supervisor};
use psmate_proto::types::{Level, LogLine, Stream};
use psmate_proto::wire::MAX_LINE_BYTES;

/// 吞掉所有行的空 sink：洪水测试只关心 LogStore 的行为。
struct NoopSink;

impl OutputSink for NoopSink {
    fn line(&self, _key: &str, _stream: Stream, _text: &str) {}
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or_default()
}

fn line(text: &str) -> LogLine {
    LogLine {
        t_ms: now_ms(),
        level: Level::Info,
        text: text.to_string(),
    }
}

/// 子进程环境 = PATH + 测试标记。
fn path_env(case: &str) -> std::collections::BTreeMap<String, String> {
    let mut child_env = std::collections::BTreeMap::new();
    if let Some(path) = std::env::var_os("PATH") {
        child_env.insert("PATH".to_string(), path.to_string_lossy().into_owned());
    }
    child_env.insert("PSMATE_TEST_ID".to_string(), format!("psmate-test-{case}"));
    child_env
}

/// 等托管进程的日志文件尺寸连续两轮不变（读任务把管道尾巴写完了），
/// 返回（.log, .log.1）尺寸。
fn wait_files_stable(dir: &Path, key: &str) -> (u64, u64) {
    let log = dir.join(format!("{key}.log"));
    let log1 = dir.join(format!("{key}.log.1"));
    let size = |p: &Path| fs::metadata(p).ok().map(|m| m.len());
    let mut prev = (size(&log), size(&log1));
    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(200));
        let cur = (size(&log), size(&log1));
        if cur == prev {
            if let (Some(a), Some(b)) = cur {
                return (a, b);
            }
        }
        prev = cur;
    }
    (size(&log).unwrap_or(0), size(&log1).unwrap_or(0))
}

/// 定稿第 7 节：文件 5 MiB 轮转保留 1 个旧的、内存 1 MiB。往 stdout 写
/// 约 100 MiB，.log 和 .log.1 都不得超 5 MiB，环形缓冲不得超 1 MiB，
/// 溢出要报告 dropped，tail(200) 正常返回。
#[tokio::test]
async fn flood_keeps_files_capped_and_reports_drops() {
    let mut env = TestEnv::new("log-flood");
    let logs_dir = env.root().join("logs");
    let store = Arc::new(LogStore::new(logs_dir.clone(), 5 << 20, 200 << 20, 1 << 20));
    let sup = Supervisor::new(Arc::clone(&store));

    // python3 分 100 次写 1 MiB（每行 1024 字节，共约 102 MiB / 102400 行）。
    let script = "\
import sys
chunk = ('x' * 1023 + chr(10)) * 1024
for _ in range(100):
    sys.stdout.buffer.write(chunk.encode())
    sys.stdout.buffer.flush()
";
    let spec = RunSpec {
        argv: vec!["python3".to_string(), "-c".to_string(), script.to_string()],
        cwd: env.root().to_path_buf(),
        env: path_env("log-flood"),
        name: Some("flood".to_string()),
        launcher: None,
    };
    let run = sup
        .spawn(spec, Arc::new(NoopSink))
        .await
        .expect("spawn 应成功");
    env.track("python3 洪水进程", run.pid);

    let code = sup.wait_exit(&run.key).await;
    assert_eq!(code, 0, "python3 应正常退出");

    let (log_len, log1_len) = wait_files_stable(&logs_dir, &run.key);

    let log_path = logs_dir.join(format!("{}.log", run.key));
    let log1_path = logs_dir.join(format!("{}.log.1", run.key));
    assert!(log_path.exists(), "当前日志文件应存在");
    assert!(log1_path.exists(), "轮转出的旧文件应存在");
    assert!(log_len <= 5 << 20, ".log 应 ≤ 5 MiB，实际 {log_len} 字节");
    assert!(
        log1_len <= 5 << 20,
        ".log.1 应 ≤ 5 MiB，实际 {log1_len} 字节"
    );

    assert!(
        store.drop_count(&run.key) > 0,
        "环形缓冲溢出应累计 dropped>0"
    );

    // 环形缓冲全部内容不超过 1 MiB（允许一条在途的超长行：截断上限 1 MiB）。
    let all = store.tail(&run.key, usize::MAX);
    assert!(!all.is_empty(), "环形缓冲不应为空");
    let ring_bytes: usize = all.iter().map(|l| l.text.len()).sum();
    assert!(
        ring_bytes <= (1 << 20) + MAX_LINE_BYTES,
        "环形缓冲应 ≤ 1 MiB，实际 {ring_bytes} 字节"
    );
    assert_eq!(
        store.tail(&run.key, 200).len(),
        200,
        "tail(200) 应返回 200 行"
    );

    env.assert_no_leftovers();
}

/// 落盘失败（目录只读）只报告 write_error，不 panic、不阻塞：
/// 100 次 push 远快于 1 秒，内存环形缓冲照常工作。
#[tokio::test]
async fn failing_sink_does_not_block() {
    let mut env = TestEnv::new("log-readonly");
    let dir = env.root().join("readonly-logs");
    fs::create_dir_all(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o444)).unwrap();

    let store = LogStore::new(dir.clone(), 5 << 20, 200 << 20, 1 << 20);

    let started = Instant::now();
    for i in 0..100 {
        let outcome = store.push("deadbeefdeadbeef", line(&format!("第 {i} 行")));
        assert!(
            outcome.write_error.is_some(),
            "只读目录下每次 push 都应有 write_error"
        );
    }
    let elapsed = started.elapsed();
    assert!(
        elapsed < Duration::from_secs(1),
        "100 次 push 不应被写盘失败拖住，实际耗时 {elapsed:?}"
    );

    // 存储失败不影响内存环形缓冲。
    assert_eq!(store.tail("deadbeefdeadbeef", 200).len(), 100);

    // 恢复可写，让 TestEnv::drop 能删掉临时目录。
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
    env.assert_no_leftovers();
}

/// 按天清理只删「自己的、过期的」文件：托管日志是 16 位十六进制键命名的
/// .log；daemon.log 和别的文件不匹配这个形状，一个都不动。
#[test]
fn purge_removes_only_old_files_of_psmate() {
    let mut env = TestEnv::new("log-purge");
    let dir = env.root().join("logs");
    fs::create_dir_all(&dir).unwrap();

    let old_ours = dir.join("1111111111111111.log");
    let fresh_ours = dir.join("2222222222222222.log");
    let old_foreign = dir.join("daemon.log");
    let old_other = dir.join("notes.txt");
    for path in [&old_ours, &fresh_ours, &old_foreign, &old_other] {
        fs::write(path, "x".repeat(64)).unwrap();
    }
    // 10 天前：超过默认 7 天保留期。now_ms 是毫秒，用 from_millis；
    // 之前写成 from_secs 减 10*86400，实际把时间设到了遥远的未来。
    let ten_days_ago =
        SystemTime::UNIX_EPOCH + Duration::from_millis((now_ms() as u64) - 10 * 86_400_000);
    set_mtime(&old_ours, ten_days_ago);
    set_mtime(&old_foreign, ten_days_ago);
    set_mtime(&old_other, ten_days_ago);

    let store = LogStore::new(dir.clone(), 5 << 20, 200 << 20, 1 << 20);
    let removed = store.purge_older_than(7, now_ms());
    assert_eq!(removed, 1, "只应删掉 1 个过期文件");
    assert!(!old_ours.exists(), "过期且属于 psmate 的文件应被删");
    assert!(fresh_ours.exists(), "没过期的 psmate 文件不应动");
    assert!(old_foreign.exists(), "daemon.log 不是托管日志，不应动");
    assert!(old_other.exists(), "别的文件不应动");

    env.assert_no_leftovers();
}

/// 把文件的修改时间改到指定时刻。
fn set_mtime(path: &Path, at: SystemTime) {
    let file = fs::OpenOptions::new()
        .append(true)
        .open(path)
        .expect("打开文件以设置时间失败");
    file.set_times(std::fs::FileTimes::new().set_accessed(at).set_modified(at))
        .expect("设置文件时间失败");
}
