//! psmate-daemon 的可执行入口，守护进程二进制名固定为 psmate-daemon。
//!
//! 解析 `--detach`、`--verbose` 两个开关（手写解析，clap 是 psmate-cli 的事）。
//! 业务后端是 [`psmate_daemon::backend`] 的 OpsBackend（Task 14）：采样循环、
//! 托管启停、日志、状态文件都在 `assemble` 里组装。detach 模式下组装在
//! fork 之后的子进程里进行（fork 只复制调用线程，后台线程必须 fork 后起）。

use std::process::ExitCode;
use std::sync::Arc;

use psmate_proto::paths::PsmateHome;

use psmate_daemon::{Backend, DaemonOpts};

/// 组装真后端：状态文件、日志、监督者、采样循环（首轮同步 + 后台线程）、
/// 空闲巡检。
fn build_backend(home: &PsmateHome) -> Arc<dyn Backend> {
    psmate_daemon::backend::assemble(home)
}

fn main() -> ExitCode {
    let mut opts = DaemonOpts::default();
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--detach" => opts.detach = true,
            "--verbose" => opts.verbose = true,
            other => {
                eprintln!("不认识的参数 {other}。用法：psmate-daemon [--detach] [--verbose]");
                return ExitCode::from(2);
            }
        }
    }

    let home = PsmateHome::from_env();
    if opts.detach {
        return ExitCode::from(psmate_daemon::detach_and_run(home, opts, build_backend) as u8);
    }
    let backend = build_backend(&home);
    match psmate_daemon::run(home, opts, backend) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("{err}");
            ExitCode::from(1)
        }
    }
}
