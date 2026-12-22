//! psmate-daemon 的可执行入口，守护进程二进制名固定为 psmate-daemon。
//!
//! 解析 `--detach`、`--verbose` 两个开关（手写解析，clap 是 psmate-cli 的事）。
//! 骨架阶段的业务后端是 StubBackend：每个请求一律回 Done，让 socket 服务
//! 能先跑通；Task 14 接上真的 backend。

use std::process::ExitCode;
use std::sync::Arc;

use psmate_proto::paths::PsmateHome;
use psmate_proto::types::ApiError;
use psmate_proto::wire::{Request, ResponseData};

use psmate_daemon::{Backend, ConnCtx, DaemonOpts, EventSink};

/// 临时后端：所有请求一律回 Done。Task 14 换成真实现。
struct StubBackend;

impl Backend for StubBackend {
    fn handle(
        &self,
        _req: Request,
        _ctx: ConnCtx,
        _out: &mut dyn EventSink,
    ) -> Result<ResponseData, ApiError> {
        Ok(ResponseData::Done)
    }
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
    let backend: Arc<dyn Backend> = Arc::new(StubBackend);
    if opts.detach {
        return ExitCode::from(psmate_daemon::detach_and_run(home, opts, backend) as u8);
    }
    match psmate_daemon::run(home, opts, backend) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("{err}");
            ExitCode::from(1)
        }
    }
}
