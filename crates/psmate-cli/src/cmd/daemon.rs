//! `psmate daemon start|stop|status`：管守护进程本身。
//!
//! stop 的拒绝检查（Task 15 任务书）：有托管的在跑服务时，直接停守护进程
//! 会被拒绝并列出这些服务，提示用 --services 连服务一起停或先逐个 stop；
//! --force 是明白风险后强制只停守护进程（服务转成可重启的已停止行）。

use psmate_proto::paths::PsmateHome;
use psmate_proto::types::{Lang, Service};
use psmate_proto::wire::{Request, ResponseData};

use crate::{
    api_exit_code, fetch_snapshot, is_live, print_api_error, print_timeout, tr, Call, Conn,
    DaemonCommand, EXIT_DAEMON, EXIT_FAILED, EXIT_TIMEOUT,
};

pub fn daemon(action: DaemonCommand, lang: Lang) -> i32 {
    let home = PsmateHome::from_env();
    match action {
        DaemonCommand::Start => {
            if Conn::connect_existing(home.clone()).is_some() {
                println!(
                    "{}",
                    tr(lang, "守护进程已经在跑。", "The daemon is already running.")
                );
                return 0;
            }
            match Conn::ensure(home) {
                Ok(_) => {
                    println!("{}", tr(lang, "守护进程已启动。", "Daemon started."));
                    0
                }
                Err(err) => {
                    print_api_error(&err);
                    EXIT_DAEMON
                }
            }
        }
        DaemonCommand::Stop { services, force } => daemon_stop(home, services, force, lang),
        DaemonCommand::Status => daemon_status(home, lang),
    }
}

/// `daemon stop`：没在跑就说一句直接退 0（幂等）；有托管的在跑服务且没有
/// --services/--force 时拒绝（列出来，给下一步）。
fn daemon_stop(home: PsmateHome, services: bool, force: bool, lang: Lang) -> i32 {
    let mut conn = match Conn::connect_existing(home.clone()) {
        Some(conn) => conn,
        None => {
            println!(
                "{}",
                tr(
                    lang,
                    "守护进程没在跑，无需停止。",
                    "The daemon is not running; nothing to stop."
                )
            );
            return 0;
        }
    };
    if !services && !force {
        let snap = match fetch_snapshot(&mut conn, lang) {
            Ok(snap) => snap,
            Err(code) => return code,
        };
        let managed_running: Vec<&Service> = snap
            .services
            .iter()
            .filter(|row| row.managed && is_live(row))
            .collect();
        if !managed_running.is_empty() {
            eprintln!(
                "{}",
                tr(
                    lang,
                    &format!(
                        "有 {} 个 psmate 托管的服务在跑，守护进程先不停（refused）：",
                        managed_running.len()
                    ),
                    &format!(
                        "{} managed services are still running; the daemon will not stop (refused):",
                        managed_running.len()
                    ),
                )
            );
            for row in &managed_running {
                eprintln!("  {}  {}", row.name, row.id);
            }
            eprintln!(
                "{}",
                tr(
                    lang,
                    "要连服务一起停加 --services；确认要留服务只停守护进程用 --force；或先逐个 psmate stop。",
                    "Use --services to stop the services too, --force to stop only the daemon and leave the services restartable, or stop each service with psmate stop first."
                )
            );
            return EXIT_FAILED;
        }
    }
    match conn.call(Request::Shutdown {
        stop_services: services,
    }) {
        Call::Ok(ResponseData::Done) => {
            println!(
                "{}",
                tr(
                    lang,
                    if services {
                        "守护进程和托管服务已停止。"
                    } else {
                        "守护进程已停止。"
                    },
                    if services {
                        "Daemon and managed services stopped."
                    } else {
                        "Daemon stopped."
                    },
                )
            );
            0
        }
        Call::Ok(_) => {
            eprintln!(
                "{}",
                tr(
                    lang,
                    "Shutdown 的应答内容不对（internal）。确认 psmate 和守护进程版本一致后重试。",
                    "Unexpected reply to Shutdown (internal). Make sure psmate and the daemon versions match, then retry.",
                )
            );
            EXIT_FAILED
        }
        Call::Api(err) => {
            print_api_error(&err);
            api_exit_code(&err)
        }
        Call::TimedOut => {
            // Shutdown 已送出，守护进程大概率在退；等一拍再说结果。
            print_timeout(lang);
            EXIT_TIMEOUT
        }
    }
}

/// `daemon status`：查在不在跑、有几个服务在跑。不在跑按守护进程连不上
/// 退 3，方便脚本判断。
fn daemon_status(home: PsmateHome, lang: Lang) -> i32 {
    let mut conn = match Conn::connect_existing(home) {
        Some(conn) => conn,
        None => {
            println!(
                "{}",
                tr(lang, "守护进程没在跑。", "The daemon is not running.")
            );
            return EXIT_DAEMON;
        }
    };
    let live = match fetch_snapshot(&mut conn, lang) {
        Ok(snap) => snap.services.iter().filter(|row| is_live(row)).count(),
        Err(code) => return code,
    };
    println!(
        "{}",
        tr(
            lang,
            &format!("守护进程在跑，{live} 个服务在跑。"),
            &format!("Daemon is running with {live} service(s) up."),
        )
    );
    0
}
