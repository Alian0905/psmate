//! `psmate ls`：列表。默认只放在跑的（启动中/运行中），--all 全部；
//! --json 的键恒为英文并带 schema_version。

use psmate_proto::paths::PsmateHome;
use psmate_proto::types::{Lang, Service};

use crate::{fetch_snapshot, is_live, now_ms, table, tr, Conn, EXIT_DAEMON, EXIT_FAILED};

pub fn ls(json: bool, all: bool, lang: Lang) -> i32 {
    let home = PsmateHome::from_env();
    let mut conn = match Conn::ensure(home) {
        Ok(conn) => conn,
        Err(err) => {
            crate::print_api_error(&err);
            return EXIT_DAEMON;
        }
    };
    let snap = match fetch_snapshot(&mut conn, lang) {
        Ok(snap) => snap,
        Err(code) => return code,
    };
    let rows: Vec<&Service> = snap
        .services
        .iter()
        .filter(|row| all || is_live(row))
        .collect();
    if json {
        let value = serde_json::json!({
            "schema_version": 1,
            "services": rows,
        });
        match serde_json::to_string_pretty(&value) {
            Ok(text) => println!("{text}"),
            Err(err) => {
                eprintln!(
                    "{}",
                    tr(
                        lang,
                        &format!("JSON 序列化失败（internal）：{err}。"),
                        &format!("JSON serialization failed (internal): {err}."),
                    )
                );
                return EXIT_FAILED;
            }
        }
    } else {
        println!("{}", table::render_table(&snap, all, now_ms(), lang));
    }
    0
}
