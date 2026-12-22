//! 拉起守护进程的测试。不起真的守护进程：二进制一律指向不存在的文件，
//! 靠"显式指定的路径缺失时不回退"这一点保证不误拉别的进程、不留残留。

mod common;

use std::sync::Mutex;
use std::time::{Duration, Instant};

use common::{EnvGuard, TempDir};
use psmate_proto::daemon_launch::ensure_daemon;
use psmate_proto::paths::PsmateHome;
use psmate_proto::ErrorCode;

/// 环境变量是进程全局的，本文件里的测试串行执行，避免互相踩。
static ENV_LOCK: Mutex<()> = Mutex::new(());

#[test]
fn launch_returns_unavailable_when_daemon_missing() {
    let _lock = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = TempDir::new("launch-missing");
    let missing = tmp.path().join("没有这个 psmate-daemon");
    let _guard = EnvGuard::set(&[
        ("PSMATE_HOME", tmp.path().as_os_str()),
        ("PSMATE_DAEMON_PATH", missing.as_os_str()),
    ]);

    let home = PsmateHome::from_env();
    let started = Instant::now();
    let err = ensure_daemon(&home).expect_err("二进制不存在应报错");
    assert!(
        started.elapsed() < Duration::from_secs(4),
        "应尽快报错，实际耗时 {:?}",
        started.elapsed()
    );
    assert_eq!(err.code, ErrorCode::DaemonUnavailable);
    assert!(
        err.message.contains("找不到守护进程二进制"),
        "message 应区分找不到二进制：{}",
        err.message
    );
    // 报错路径不该留下 socket 文件。
    assert!(
        !home.socket_path().exists(),
        "测试不该留下 socket：{:?}",
        home.socket_path()
    );
}

#[test]
fn launch_uses_env_override() {
    let _lock = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = TempDir::new("launch-override");
    let missing = tmp.path().join("没有这个 psmate-daemon");
    let _guard = EnvGuard::set(&[
        ("PSMATE_HOME", tmp.path().as_os_str()),
        ("PSMATE_DAEMON_PATH", missing.as_os_str()),
    ]);

    // PSMATE_HOME 生效后，所有目录都落在临时目录里；logs 也跟着走，不写真实的 ~/Library/Logs。
    let home = PsmateHome::from_env();
    assert_eq!(home.root(), tmp.path());
    assert_eq!(home.socket_path(), tmp.path().join("run").join("ps.sock"));
    assert_eq!(home.state_file(), tmp.path().join("state.json"));
    assert_eq!(home.run_dir(), tmp.path().join("run"));
    assert_eq!(home.lock_file(), tmp.path().join("run").join("lock"));
    assert_eq!(home.logs_dir(), tmp.path().join("logs"));

    // 没有守护进程、也找不到二进制 ⇒ 报 daemon_unavailable，说明差什么。
    let err = ensure_daemon(&home).expect_err("找不到二进制应报错");
    assert_eq!(err.code, ErrorCode::DaemonUnavailable);
    assert!(
        err.message.contains("找不到守护进程二进制"),
        "message 应区分找不到二进制：{}",
        err.message
    );
    assert!(
        !home.socket_path().exists(),
        "测试不该留下 socket：{:?}",
        home.socket_path()
    );
}
