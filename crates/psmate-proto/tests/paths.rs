//! 目录约定的测试。只读环境变量、拼路径，不建目录不碰文件。

mod common;

use std::sync::Mutex;

use common::{EnvGuard, TempDir};
use psmate_proto::paths::PsmateHome;

/// 环境变量是进程全局的，本文件里的测试串行执行，避免互相踩。
static ENV_LOCK: Mutex<()> = Mutex::new(());

#[test]
fn home_defaults_to_application_support() {
    let _lock = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = TempDir::new("paths-default");
    let mut guard = EnvGuard::set(&[("HOME", tmp.path().as_os_str())]);
    guard.remove("PSMATE_HOME");

    // 默认落在 ~/Library/Application Support/PSMate（定稿第 5 节）。
    let home = PsmateHome::from_env();
    assert_eq!(
        home.root(),
        tmp.path()
            .join("Library")
            .join("Application Support")
            .join("PSMate")
    );
    assert_eq!(home.state_file(), home.root().join("state.json"));
    assert_eq!(home.run_dir(), home.root().join("run"));
    assert_eq!(home.lock_file(), home.run_dir().join("lock"));
    assert_eq!(home.socket_path(), home.run_dir().join("ps.sock"));
    // 没设 PSMATE_HOME 时日志按 macOS 惯例放 ~/Library/Logs/PSMate。
    assert_eq!(
        home.logs_dir(),
        tmp.path().join("Library").join("Logs").join("PSMate")
    );
}
