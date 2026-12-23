//! `psmate run`：托管启动，实时转发输出，命令退出时用它的退出码退出。
//!
//! 连接布局（三条各司其职，本地 UDS 很便宜）：
//! - 控制连接 [`Conn`]：发 Run，收 Done 之后问 ExitStatus（Done 事件本身
//!   不带退出码，proto 的 ExitStatus 请求是 Task 15 的最小协议扩展）；
//! - 事件连接：**Run 之前**先订阅 Watch（保证第一批 Output 不丢），Run
//!   之后订阅 Logs follow（Done 快路径）。Watch 收 Output，LogsFollow 收
//!   Done——daemon 的订阅就是这两种分工，两条订阅挂在同一条连接上凑齐；
//! - 信号线程：SIGINT/SIGTERM/SIGHUP 到达时另起连接发 Stop，然后按
//!   130/143 退出。事件循环阻塞在收事件上，信号必须能立刻打断，所以放
//!   独立线程（signal-hook 的 Signals 迭代器）。
//!
//! Done 快路径之外还有轮询兜底：主循环每 [`EXIT_POLL`] 收不到事件就问一次
//! ExitStatus——Done 可能因订阅注册与子进程秒退竞态而漏掉，此时靠退出记录
//! 兜住，不会挂死。

use std::collections::BTreeMap;
use std::io::Write;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use psmate_proto::paths::PsmateHome;
use psmate_proto::types::{Lang, Stream};
use psmate_proto::wire::{Event, FromServer, Request, ResponseData};
use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};
use signal_hook::iterator::Signals;

use crate::{
    api_exit_code, print_api_error, print_timeout, tr, Call, Conn, EXIT_DAEMON, EXIT_FAILED,
    EXIT_TIMEOUT, EXIT_USAGE,
};

/// Done 漏掉时的轮询兜底间隔。
const EXIT_POLL: Duration = Duration::from_millis(200);
/// 退出前等残余 Output 的静默窗口：进程死后管道里的最后几行毫秒级到达，
/// 200 毫秒没有新事件就算干净了。
const DRAIN_QUIET: Duration = Duration::from_millis(200);
/// drain 的硬上限，防止极端情况下无限等。
const DRAIN_CAP: Duration = Duration::from_secs(2);

/// 读线程发到主循环的消息：一条服务端消息，或连接关闭。
enum EvMsg {
    Msg(FromServer),
    Closed,
}

/// 托管启动。返回值就是进程退出码。
pub fn run(name: Option<String>, cwd: Option<PathBuf>, command: Vec<String>, lang: Lang) -> i32 {
    if command.is_empty() {
        eprintln!(
            "{}",
            tr(
                lang,
                "缺少要启动的命令（invalid_argument）。用法：psmate run [--name 名字] [--cwd 目录] -- 命令 参数…",
                "Missing a command to run (invalid_argument). Usage: psmate run [--name NAME] [--cwd DIR] -- COMMAND [ARGS…]",
            )
        );
        return EXIT_USAGE;
    }
    let home = PsmateHome::from_env();
    let mut conn = match Conn::ensure(home.clone()) {
        Ok(conn) => conn,
        Err(err) => {
            print_api_error(&err);
            return EXIT_DAEMON;
        }
    };
    // 事件连接：守护进程已在跑（上一行保证了），直接连，不拉起。
    let mut evt = match Conn::connect_existing(home.clone()) {
        Some(conn) => conn,
        None => {
            eprintln!(
                "{}",
                tr(
                    lang,
                    "连不上守护进程（daemon_unavailable）。跑 psmate daemon status 看状态。",
                    "Cannot connect to the daemon (daemon_unavailable). Run psmate daemon status to check.",
                )
            );
            return EXIT_DAEMON;
        }
    };
    // Watch 要在 Run 之前注册，不然头几行输出没有订阅者，直接丢。
    if let Call::Api(err) = evt.call(Request::Watch) {
        print_api_error(&err);
        return EXIT_DAEMON;
    }

    // 当前目录和完整环境发给守护进程；完整环境只在守护进程内存里用，
    // 落盘白名单是 daemon 侧的事（全局约束）。
    let env: BTreeMap<String, String> = std::env::vars().collect();
    let cwd = cwd.unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));

    let id = match conn.call(Request::Run {
        argv: command,
        cwd,
        env,
        name,
    }) {
        Call::Ok(ResponseData::ManagedId { id }) => id,
        Call::Ok(_) => {
            eprintln!(
                "{}",
                tr(
                    lang,
                    "Run 的应答内容不对（internal）。确认 psmate 和守护进程版本一致后重试。",
                    "Unexpected reply to Run (internal). Make sure psmate and the daemon versions match, then retry.",
                )
            );
            return EXIT_FAILED;
        }
        Call::Api(err) => {
            print_api_error(&err);
            return api_exit_code(&err);
        }
        Call::TimedOut => {
            print_timeout(lang);
            return EXIT_TIMEOUT;
        }
    };

    // Logs follow 订阅：Done 事件的快路径。失败不致命，轮询兜底还在。
    let _ = evt.call(Request::Logs {
        id: id.clone(),
        tail: 0,
        follow: true,
    });

    // 装信号处理：独立线程，另起连接发 Stop（不动主循环的连接）。
    install_signal_forwarder(evt.socket(), id.clone(), lang);

    // 事件读线程：阻塞收消息，进通道给主循环。
    let (tx, rx) = mpsc::channel();
    let Some(evt_client) = evt.take_client() else {
        eprintln!(
            "{}",
            tr(
                lang,
                "事件连接不可用（internal）。重试一次；还出现就反馈给维护者。",
                "Event connection unavailable (internal). Retry once; if it persists, report it.",
            )
        );
        return EXIT_FAILED;
    };
    let reader = thread::Builder::new()
        .name("psmate-run-ev".to_string())
        .spawn(move || {
            let mut evt = evt_client;
            loop {
                match evt.next() {
                    Ok(msg) => {
                        if tx.send(EvMsg::Msg(msg)).is_err() {
                            break;
                        }
                    }
                    Err(_) => {
                        let _ = tx.send(EvMsg::Closed);
                        break;
                    }
                }
            }
        });

    // 主循环：转发输出；Done → 拿退出码退出；收不到事件时轮询兜底。
    let result: i32 = loop {
        match rx.recv_timeout(EXIT_POLL) {
            Ok(EvMsg::Msg(FromServer::Event(Event::Output {
                id: eid,
                stream,
                text,
            }))) => {
                if eid == id {
                    forward(stream, &text);
                }
            }
            Ok(EvMsg::Msg(FromServer::Event(Event::Done { id: eid }))) if eid == id => {
                break finish_exit_code(&mut conn, &id, &rx, lang);
            }
            Ok(EvMsg::Msg(FromServer::Event(Event::Done { .. })))
            | Ok(EvMsg::Msg(FromServer::Response(_)))
            | Ok(EvMsg::Msg(FromServer::Event(_))) => {}
            Ok(EvMsg::Closed) | Err(RecvTimeoutError::Disconnected) => {
                // 事件连接断了（守护进程退出/崩溃）。问一次退出码，
                // 问不到就按守护进程不可用退。
                match conn.call(Request::ExitStatus { id: id.clone() }) {
                    Call::Ok(ResponseData::ExitCode { code }) if code >= 0 => {
                        break clamp_exit(code);
                    }
                    _ => {
                        eprintln!(
                            "{}",
                            tr(
                                lang,
                                "与守护进程的连接断了（daemon_unavailable）。直接重跑一次命令会自动拉起新的守护进程。",
                                "Lost connection to the daemon (daemon_unavailable). Rerunning the command will start a new daemon.",
                            )
                        );
                        return EXIT_DAEMON;
                    }
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                // Done 没送达的兜底：直接问退出记录。
                match conn.call(Request::ExitStatus { id: id.clone() }) {
                    Call::Ok(ResponseData::ExitCode { code }) if code >= 0 => {
                        drain(&rx, &id);
                        break clamp_exit(code);
                    }
                    Call::Ok(_) => {}  // 还没有退出记录：进程在跑，继续等
                    Call::Api(_) => {} // 单次查询失败：等下一轮，连接断了走 Closed 分支
                    Call::TimedOut => {
                        print_timeout(lang);
                        return EXIT_TIMEOUT;
                    }
                }
            }
        }
    };
    drop(reader);
    result
}

/// Done 之后的收尾：先等残余输出落地，再问退出码。-1（退出码没拿到，
/// Task 13 台账 Deferred ②）映射 [`EXIT_FAILED`]。
fn finish_exit_code(conn: &mut Conn, id: &str, rx: &Receiver<EvMsg>, lang: Lang) -> i32 {
    drain(rx, id);
    match conn.call(Request::ExitStatus { id: id.to_string() }) {
        Call::Ok(ResponseData::ExitCode { code }) if code >= 0 => clamp_exit(code),
        Call::Ok(_) => {
            eprintln!(
                "{}",
                tr(
                    lang,
                    "退出码没拿到（daemon 返回 -1），按操作失败处理（failed）。看 psmate ls --all 里这行的状态确认它怎么退的。",
                    "Exit status unavailable (daemon returned -1); treating as failure. Check the row in psmate ls --all to see how it exited.",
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

/// 收掉进程退出前后还在路上的 Output 事件：200 毫秒没新事件就算干净，
/// 总时长封顶 2 秒。
fn drain(rx: &Receiver<EvMsg>, id: &str) {
    let deadline = Instant::now() + DRAIN_CAP;
    while Instant::now() < deadline {
        match rx.recv_timeout(DRAIN_QUIET) {
            Ok(EvMsg::Msg(FromServer::Event(Event::Output {
                id: eid,
                stream,
                text,
            }))) => {
                if eid == id {
                    forward(stream, &text);
                }
            }
            Ok(_) => continue,
            Err(_) => return,
        }
    }
}

/// 输出原样转发：收多少写多少，不跨事件拼接。daemon 侧按行读、行尾换行
/// 不在 text 里，补一个换行保持行结构；不补会把相邻两行粘在一起。
fn forward(stream: Stream, text: &str) {
    match stream {
        Stream::Stdout => {
            let mut out = std::io::stdout().lock();
            let _ = out.write_all(text.as_bytes());
            if !text.ends_with('\n') {
                let _ = out.write_all(b"\n");
            }
            let _ = out.flush();
        }
        Stream::Stderr => {
            let mut out = std::io::stderr().lock();
            let _ = out.write_all(text.as_bytes());
            if !text.ends_with('\n') {
                let _ = out.write_all(b"\n");
            }
            let _ = out.flush();
        }
    }
}

/// SIGINT → 130，SIGTERM/SIGHUP → 143。
fn signal_exit_code(sig: i32) -> i32 {
    if sig == SIGINT {
        130
    } else {
        143
    }
}

/// 装信号转发线程：signal-hook 的 Signals 在独立线程上阻塞等信号，到达后
/// 另起一条连接发 Stop（尽力而为，连不上就直接退），然后按约定退出码退出。
/// 事件循环阻塞在收事件上，信号必须能立刻打断，所以不放主循环里轮询。
fn install_signal_forwarder(sock: PathBuf, id: String, lang: Lang) {
    let setup = Signals::new([SIGINT, SIGTERM, SIGHUP]).map(|mut signals| {
        thread::Builder::new()
            .name("psmate-run-sig".to_string())
            .spawn(move || {
                // 等第一个信号就够了：收到就停服务、退出，不会回到这里。
                let sig = signals
                    .forever()
                    .next()
                    .expect("signal-hook 等待信号失败，不该发生");
                if let Ok(mut client) = psmate_proto::client::UdsClient::connect(&sock) {
                    let _ = client.call(Request::Stop { id });
                }
                std::process::exit(signal_exit_code(sig));
            })
    });
    match setup {
        Ok(Ok(_)) => {}
        Err(err) | Ok(Err(err)) => {
            eprintln!(
                "{}",
                tr(
                    lang,
                    &format!("装不上信号处理（{err}），Ctrl-C 会直接终止本命令而不停服务。"),
                    &format!("Cannot install signal handling ({err}); Ctrl-C will kill this command without stopping the service."),
                )
            );
        }
    }
}

/// 退出码收进 Unix 的 0..=255。
fn clamp_exit(code: i32) -> i32 {
    code.clamp(0, 255)
}
