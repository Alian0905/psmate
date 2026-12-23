//! `psmate cleanup`：回收孤儿（启动它的会话或终端已经没了的）。

use psmate_proto::paths::PsmateHome;
use psmate_proto::types::Lang;
use psmate_proto::wire::{Request, ResponseData};

use crate::{
    api_exit_code, print_api_error, print_timeout, tr, Call, Conn, EXIT_DAEMON, EXIT_FAILED,
    EXIT_TIMEOUT,
};

pub fn cleanup(json: bool, lang: Lang) -> i32 {
    let home = PsmateHome::from_env();
    let mut conn = match Conn::ensure(home) {
        Ok(conn) => conn,
        Err(err) => {
            print_api_error(&err);
            return EXIT_DAEMON;
        }
    };
    match conn.call(Request::CleanupOrphans) {
        Call::Ok(ResponseData::Cleanup(report)) => {
            if json {
                let value = serde_json::json!({
                    "schema_version": 1,
                    "stopped": report.stopped,
                    "freed_bytes": report.freed_bytes,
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
                println!(
                    "{}",
                    tr(
                        lang,
                        &format!(
                            "已回收 {} 个孤儿进程，释放 {}。",
                            report.stopped,
                            psmate_core::format::fmt_mb(report.freed_bytes)
                        ),
                        &format!(
                            "Reclaimed {} orphan processes, freed {}.",
                            report.stopped,
                            psmate_core::format::fmt_mb(report.freed_bytes)
                        ),
                    )
                );
            }
            0
        }
        Call::Ok(_) => {
            eprintln!(
                "{}",
                tr(
                    lang,
                    "CleanupOrphans 的应答内容不对（internal）。确认 psmate 和守护进程版本一致后重试。",
                    "Unexpected reply to CleanupOrphans (internal). Make sure psmate and the daemon versions match, then retry.",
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
