//! 找到并拉起守护进程，然后连上它。
//!
//! 拉起的一方只负责 spawn（带 `--detach`），成不成独立会话由守护进程
//! 自己完成——fork + `setsid` + 标准流接空是 psmate-daemon（Task 10）
//! 的职责。带 `--detach` 是必须的：不带的话 daemon 会留在调用方的前台
//! 进程组里，终端 Ctrl-C 会被一起带走（Task 16 修的缺陷）。

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

use crate::client::UdsClient;
use crate::paths::PsmateHome;
use crate::types::{ApiError, ErrorCode};

/// 重连守护进程的总时长：spawn 之后每 100 毫秒试一次，最多等 3 秒。
const WAIT_TOTAL: Duration = Duration::from_secs(3);
const WAIT_STEP: Duration = Duration::from_millis(100);

/// 连上守护进程；没在跑就拉起一个再连（定稿第 5 节）。
///
/// 顺序：先试 [`PsmateHome::socket_path`]；连不上就找 psmate-daemon
/// （`$PSMATE_DAEMON_PATH` → 和自己同目录 → /Applications/PSMate.app），
/// 带上 `PSMATE_HOME` 启动，然后每 [`WAIT_STEP`] 重连一次，最多等 [`WAIT_TOTAL`]。
/// 二进制找不到、启动失败、超时，都报 [`ErrorCode::DaemonUnavailable`]。
///
/// 拉起时带 `--detach`（Task 16 修的缺陷）：daemon 自己 fork + setsid
/// 自立门户，不在调用方的前台进程组里——终端里 Ctrl-C `psmate run` 时
/// SIGINT 发给整个前台进程组，没有这一步 daemon 会被一起带走，服务的
/// 停止请求根本送不到。daemon 不在就绪前失败也不影响本函数：重连超时
/// 按原路报 daemon_unavailable。
pub fn ensure_daemon(home: &PsmateHome) -> Result<UdsClient, ApiError> {
    if let Ok(client) = UdsClient::connect(&home.socket_path()) {
        return Ok(client);
    }
    let bin = daemon_binary_path()?;
    let spawned = Command::new(&bin)
        .arg("--detach")
        .env("PSMATE_HOME", home.root().as_os_str())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    match spawned {
        Ok(child) => drop(child),
        Err(err) => {
            return Err(ApiError {
                code: ErrorCode::DaemonUnavailable,
                message: format!(
                    "守护进程启动失败（daemon_unavailable）：{}。确认 {} 可执行；不行就用 PSMATE_DAEMON_PATH 换一个。",
                    err,
                    bin.display()
                ),
            });
        }
    }
    let deadline = Instant::now() + WAIT_TOTAL;
    loop {
        if let Ok(client) = UdsClient::connect(&home.socket_path()) {
            return Ok(client);
        }
        if Instant::now() >= deadline {
            return Err(ApiError {
                code: ErrorCode::DaemonUnavailable,
                message: "守护进程拉起了，但 3 秒内没能连上（daemon_unavailable）。看日志目录里 daemon.log 的启动报错，或稍后重试一次。".to_string(),
            });
        }
        sleep(WAIT_STEP);
    }
}

/// 找守护进程二进制。`PSMATE_DAEMON_PATH` 设了就只用它：指定的路径缺失
/// 不回退别的候选，直接报"找不到二进制"（测试靠这一点保证不误拉进程）。
fn daemon_binary_path() -> Result<PathBuf, ApiError> {
    if let Some(value) = std::env::var_os("PSMATE_DAEMON_PATH") {
        let path = PathBuf::from(value);
        if !path.is_file() {
            return Err(missing_binary_error(Some(&path)));
        }
        return Ok(path);
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let candidate = dir.join("psmate-daemon");
            if candidate.is_file() {
                return Ok(candidate);
            }
        }
    }
    let in_app = PathBuf::from("/Applications/PSMate.app/Contents/MacOS/psmate-daemon");
    if in_app.is_file() {
        return Ok(in_app);
    }
    Err(missing_binary_error(None))
}

/// "找不到守护进程二进制"的错误。具体路径知道就写出来，方便对照。
fn missing_binary_error(explicit: Option<&std::path::Path>) -> ApiError {
    let detail = match explicit {
        Some(path) => format!(
            "找不到守护进程二进制（daemon_unavailable）：{} 不存在。把 PSMATE_DAEMON_PATH 改指到可用的 psmate-daemon，或重新安装 PSMate。",
            path.display()
        ),
        None => "找不到守护进程二进制（daemon_unavailable）。没装 PSMate.app 时，用 PSMATE_DAEMON_PATH 指到 psmate-daemon 的位置。".to_string(),
    };
    ApiError {
        code: ErrorCode::DaemonUnavailable,
        message: detail,
    }
}
