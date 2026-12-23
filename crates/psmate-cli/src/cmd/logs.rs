//! `psmate logs`：看日志。默认打最后 200 行；-f 先打存量再持续跟随新行
//! （Event::Log 追加），Ctrl-C 直接退出——跟随是刻意的长等待，不走 10 秒
//! 超时包装。

use std::io::Write;

use psmate_proto::paths::PsmateHome;
use psmate_proto::types::{Lang, Level, LogLine};
use psmate_proto::wire::{Event, FromServer, Request, ResponseData};

use crate::{
    api_exit_code, fetch_snapshot, print_api_error, print_timeout, resolve_or_report, tr, Call,
    Conn, EXIT_DAEMON, EXIT_FAILED, EXIT_TIMEOUT,
};

pub fn logs(target: &str, tail: u32, follow: bool, lang: Lang) -> i32 {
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
    let client = match conn.take_client() {
        Some(client) => client,
        None => {
            eprintln!(
                "{}",
                tr(
                    lang,
                    "连接不可用（internal）。重试一次；还出现就反馈给维护者。",
                    "Connection unavailable (internal). Retry once; if it persists, report it.",
                )
            );
            return EXIT_FAILED;
        }
    };
    // 初始存量走超时包装（守护进程卡死时不能挂死 CLI）；超时后连接废弃。
    let (back, outcome) = crate::call_with_timeout(
        client,
        Request::Logs {
            id: id.clone(),
            tail,
            follow,
        },
        std::time::Duration::from_secs(10),
    );
    let Some(mut client) = back else {
        print_timeout(lang);
        return EXIT_TIMEOUT;
    };
    let lines = match outcome {
        Call::Ok(ResponseData::LogLines { lines }) => lines,
        Call::Ok(_) => {
            eprintln!(
                "{}",
                tr(
                    lang,
                    "Logs 的应答内容不对（internal）。确认 psmate 和守护进程版本一致后重试。",
                    "Unexpected reply to Logs (internal). Make sure psmate and the daemon versions match, then retry.",
                )
            );
            return EXIT_FAILED;
        }
        Call::Api(err) => {
            print_api_error(&err);
            return api_exit_code(&err);
        }
        // 超时在上面的 back 分支已经处理，这里是穷尽性兜底。
        Call::TimedOut => {
            print_timeout(lang);
            return EXIT_TIMEOUT;
        }
    };
    let mut out = std::io::stdout().lock();
    for line in &lines {
        let _ = writeln!(out, "{}", format_line(line));
    }
    let _ = out.flush();

    if !follow {
        return 0;
    }
    // 跟随：阻塞收事件（长等待，不设超时）。Log 事件按 id 追加；Done 表示
    // 服务退出、跟随结束；连接断开按守护进程不可用处理。
    loop {
        match client.next() {
            Ok(FromServer::Event(Event::Log { id: eid, lines })) => {
                if eid != id {
                    continue;
                }
                for line in &lines {
                    let _ = writeln!(out, "{}", format_line(line));
                }
                let _ = out.flush();
            }
            Ok(FromServer::Event(Event::Done { id: eid })) if eid == id => return 0,
            Ok(_) => {}
            Err(err) => {
                eprintln!(
                    "{}",
                    tr(
                        lang,
                        &format!("跟随日志时连接断了（daemon_unavailable）：{err}。重跑 psmate logs -f 继续跟随。"),
                        &format!("Connection lost while following logs (daemon_unavailable): {err}. Rerun psmate logs -f to resume."),
                    )
                );
                return EXIT_DAEMON;
            }
        }
    }
}

/// 一行日志的文本形式：`HH:MM:SS.mmm LEVEL 文本`。级别令牌两边通用
/// （ERROR/WARN/INFO，和界面一致）；时刻按本机时区。
fn format_line(line: &LogLine) -> String {
    let secs = line.t_ms.div_euclid(1000);
    let millis = line.t_ms.rem_euclid(1000);
    let tm = unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        let secs = secs as libc::time_t;
        libc::localtime_r(&secs, &mut tm);
        tm
    };
    let level = match line.level {
        Level::Error => "ERROR",
        Level::Warn => "WARN",
        Level::Info => "INFO",
    };
    format!(
        "{:02}:{:02}:{:02}.{:03} {} {}",
        tm.tm_hour, tm.tm_min, tm.tm_sec, millis, level, line.text
    )
}
