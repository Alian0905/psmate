//! `psmate restart`：重启托管的服务。在跑的先停再起，daemon 侧保证按原
//! 规格启动；NotManaged 的拒绝原因由 daemon 的 message 带出。

use psmate_proto::paths::PsmateHome;
use psmate_proto::types::Lang;
use psmate_proto::wire::{Request, ResponseData};

use crate::{
    api_exit_code, fetch_snapshot, print_api_error, print_timeout, resolve_or_report, tr, Call,
    Conn, EXIT_DAEMON, EXIT_FAILED, EXIT_TIMEOUT,
};

pub fn restart(target: &str, lang: Lang) -> i32 {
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
    match conn.call(Request::Restart { id }) {
        Call::Ok(ResponseData::Done) => {
            println!(
                "{}",
                tr(
                    lang,
                    &format!("已重启 {target}"),
                    &format!("restarted {target}"),
                )
            );
            0
        }
        Call::Ok(_) => {
            eprintln!(
                "{}",
                tr(
                    lang,
                    "Restart 的应答内容不对（internal）。确认 psmate 和守护进程版本一致后重试。",
                    "Unexpected reply to Restart (internal). Make sure psmate and the daemon versions match, then retry.",
                )
            );
            EXIT_FAILED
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
