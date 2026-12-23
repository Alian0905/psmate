//! `psmate stop`：停止一个或多个服务。先解析目标（键优先，名字次之，
//! 同名多个拒绝并列出「键 项目」对照表），再逐个发 Stop。观察到的行也
//! 允许停——daemon 侧对托管和观察两条路都接了。

use psmate_proto::paths::PsmateHome;
use psmate_proto::types::Lang;
use psmate_proto::wire::{Request, ResponseData};

use crate::{
    api_exit_code, fetch_snapshot, print_api_error, print_timeout, resolve_or_report, tr, Call,
    Conn, EXIT_DAEMON, EXIT_TIMEOUT,
};

pub fn stop(targets: Vec<String>, lang: Lang) -> i32 {
    let home = PsmateHome::from_env();
    let mut conn = match Conn::ensure(home) {
        Ok(conn) => conn,
        Err(err) => {
            print_api_error(&err);
            return EXIT_DAEMON;
        }
    };
    // 目标解析用同一份快照：先解析完全部目标再逐个停，同名对照表一次给全。
    let snap = match fetch_snapshot(&mut conn, lang) {
        Ok(snap) => snap,
        Err(code) => return code,
    };

    let mut worst = 0;
    let mut to_stop: Vec<(String, String)> = Vec::new(); // (原始输入, 行 id)
    for query in &targets {
        match resolve_or_report(&snap, query, lang) {
            Ok(id) => to_stop.push((query.clone(), id)),
            Err(code) => worst = worst.max(code),
        }
    }
    for (query, id) in to_stop {
        match conn.call(Request::Stop { id }) {
            Call::Ok(ResponseData::Done) => {
                println!(
                    "{}",
                    tr(
                        lang,
                        &format!("已停止 {query}"),
                        &format!("stopped {query}"),
                    )
                );
            }
            Call::Ok(_) => {}
            Call::Api(err) => {
                print_api_error(&err);
                worst = worst.max(api_exit_code(&err));
            }
            Call::TimedOut => {
                print_timeout(lang);
                worst = worst.max(EXIT_TIMEOUT);
            }
        }
    }
    // 全部成功是 0；有失败取最差的退出码（NotFound/Ambiguous 是 4）。
    worst
}
