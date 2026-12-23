//! `psmate start`：启动以前托管过的。NotManaged 是常见失败（IDE 或终端
//! 直接启动的拿不到完整启动环境），daemon 的 message 已带原因和下一步。

use psmate_proto::paths::PsmateHome;
use psmate_proto::types::Lang;
use psmate_proto::wire::{Request, ResponseData};

use crate::{
    api_exit_code, fetch_snapshot, print_api_error, print_timeout, resolve_or_report, tr, Call,
    Conn, EXIT_DAEMON, EXIT_TIMEOUT,
};

pub fn start(target: &str, lang: Lang) -> i32 {
    let home = PsmateHome::from_env();
    let mut conn = match Conn::ensure(home) {
        Ok(conn) => conn,
        Err(err) => {
            print_api_error(&err);
            return EXIT_DAEMON;
        }
    };
    let snap = match fetch_snapshot(&mut conn, lang) {
        Ok(snap) => snap,
        Err(code) => return code,
    };
    let id = match resolve_or_report(&snap, target, lang) {
        Ok(id) => id,
        Err(code) => return code,
    };
    match conn.call(Request::Start { id }) {
        Call::Ok(ResponseData::Done) => {
            println!(
                "{}",
                tr(
                    lang,
                    &format!("已启动 {target}"),
                    &format!("started {target}"),
                )
            );
            0
        }
        Call::Ok(_) => {
            eprintln!(
                "{}",
                tr(
                    lang,
                    "Start 的应答内容不对（internal）。确认 psmate 和守护进程版本一致后重试。",
                    "Unexpected reply to Start (internal). Make sure psmate and the daemon versions match, then retry.",
                )
            );
            crate::EXIT_FAILED
        }
        Call::Api(err) => {
            print_api_error(&err);
            api_exit_code(&err)
        }
        Call::TimedOut => {
            print_timeout(lang);
            EXIT_TIMEOUT
        }
    }
}
