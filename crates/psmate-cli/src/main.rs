//! psmate-cli：`psmate` 命令行，人和 AI 用的入口。
//!
//! 职责（对照 AGENTS.md 目录说明）：不直接杀进程，只向守护进程发请求；
//! 停、启、重启都由 daemon 执行。数据只走标准输出，诊断只走标准错误。
//!
//! 超时（Task 13 台账 Deferred ①）：`UdsClient::call` 本身无超时，守护进程
//! 卡死不回包时 CLI 会一直等。这里在 CLI 层包了一层——把 client 移进临时
//! 线程发请求，主线程 `recv_timeout`，超时就废弃那条连接（连接状态已不可
//! 知，不能复用），退出码 [`EXIT_TIMEOUT`]。logs -f 和 run 的事件流是刻意
//! 的长等待，不走这个包装。

mod cmd;
mod resolve;
mod table;

use std::path::PathBuf;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use clap::{Parser, Subcommand};
use psmate_proto::client::UdsClient;
use psmate_proto::daemon_launch::ensure_daemon;
use psmate_proto::paths::PsmateHome;
use psmate_proto::types::{ApiError, ErrorCode, Lang, Service, ServiceState, Snapshot};
use psmate_proto::wire::{Request, ResponseData};

/// 参数不对（clap 参数错误也走 2）。
pub const EXIT_USAGE: i32 = 2;
/// 守护进程连不上。
pub const EXIT_DAEMON: i32 = 3;
/// 找不到（名字或键）。
pub const EXIT_NOT_FOUND: i32 = 4;
/// 操作失败（NotManaged、InvalidArgument、退出码没拿到等）。
pub const EXIT_FAILED: i32 = 5;
/// 等待超时或结果不明。
pub const EXIT_TIMEOUT: i32 = 6;
/// 命令没能启动（POSIX 惯例：127 = 找不到要执行的程序）。
pub const EXIT_SPAWN_FAILED: i32 = 127;

/// 单次请求的等待上限（logs -f、run 的事件流除外）。
const CALL_TIMEOUT: Duration = Duration::from_secs(10);

/// 一次 call 的结果：成功数据、守护进程回的错误、或者等超了。
#[derive(Debug)]
pub enum Call {
    Ok(ResponseData),
    Api(ApiError),
    TimedOut,
}

/// [`UdsClient::call`] 的超时包装：client 移进临时线程，主线程限时收结果。
/// 超时返回 `None`——连接卡在一次未完成的 call 上，状态不可知，只能废弃
/// （进程很快退出，线程随进程结束）。正常路径把 client 原样还给调用方。
pub fn call_with_timeout(
    client: UdsClient,
    req: Request,
    limit: Duration,
) -> (Option<UdsClient>, Call) {
    let (tx, rx) = mpsc::channel();
    let spawned = thread::Builder::new()
        .name("psmate-call".to_string())
        .spawn(move || {
            let mut client = client;
            let out = client.call(req);
            let _ = tx.send((client, out));
        });
    if spawned.is_err() {
        // 线程起不来：连接没法安全使用（请求可能已发出），按超时处理。
        return (None, Call::TimedOut);
    }
    match rx.recv_timeout(limit) {
        Ok((client, out)) => (
            Some(client),
            match out {
                Ok(data) => Call::Ok(data),
                Err(err) => Call::Api(err),
            },
        ),
        // Timeout 和 Disconnected（线程没了）都按「没等到结果」算。
        Err(_) => (None, Call::TimedOut),
    }
}

/// 一条到守护进程的连接，带 [`call_with_timeout`] 的默认时限。
pub struct Conn {
    client: Option<UdsClient>,
    home: PsmateHome,
}

impl Conn {
    /// 连上守护进程，没在跑就拉起。失败返回 ApiError（daemon_unavailable），
    /// 调用方打印后退 [`EXIT_DAEMON`]。
    pub fn ensure(home: PsmateHome) -> Result<Conn, ApiError> {
        let client = ensure_daemon(&home)?;
        Ok(Conn {
            client: Some(client),
            home,
        })
    }

    /// 只连接、不拉起（daemon status / daemon stop 用）。没在跑返回 None。
    pub fn connect_existing(home: PsmateHome) -> Option<Conn> {
        let client = UdsClient::connect(&home.socket_path()).ok()?;
        Some(Conn {
            client: Some(client),
            home,
        })
    }

    pub fn home(&self) -> &PsmateHome {
        &self.home
    }

    pub fn socket(&self) -> PathBuf {
        self.home.socket_path()
    }

    /// 发请求并限时等应答。超时后连接已废弃，之后再 call 恒返回超时
    /// （调用方应当在超时后立即退出）。
    pub fn call(&mut self, req: Request) -> Call {
        let Some(client) = self.client.take() else {
            return Call::TimedOut;
        };
        let (back, out) = call_with_timeout(client, req, CALL_TIMEOUT);
        self.client = back;
        out
    }

    /// 拿走底层连接做流式读（run 的事件循环、logs -f 的跟随）。超时废弃过
    /// 的连接拿不出来，返回 None。
    pub fn take_client(self) -> Option<UdsClient> {
        self.client
    }
}

/// ApiError → 退出码（集中一处）。
pub fn api_exit_code(err: &ApiError) -> i32 {
    match err.code {
        ErrorCode::NotFound | ErrorCode::Ambiguous => EXIT_NOT_FOUND,
        ErrorCode::DaemonUnavailable => EXIT_DAEMON,
        ErrorCode::SpawnFailed => EXIT_SPAWN_FAILED,
        _ => EXIT_FAILED,
    }
}

/// 中英文二选一。
pub fn tr<'a>(lang: Lang, zh: &'a str, en: &'a str) -> &'a str {
    match lang {
        Lang::Zh => zh,
        Lang::En => en,
    }
}

/// 等待超时的统一提示：说清发生了什么，给下一步。
pub fn print_timeout(lang: Lang) {
    eprintln!(
        "{}",
        tr(
            lang,
            "守护进程没在时限内回话（timeout）。先跑 psmate daemon status 看状态；还不行就 psmate daemon stop --force 停掉后重跑一次命令。",
            "The daemon did not reply within the time limit (timeout). Run psmate daemon status first; if it stays stuck, run psmate daemon stop --force and retry the command.",
        )
    );
}

/// 打印守护进程回的错误并给出退出码。daemon 的 message 已带错误码和
/// 下一步；为空时 Display 会退回错误码的标准提示。
pub fn print_api_error(err: &ApiError) {
    eprintln!("{err}");
}

/// 取当前快照；失败打印诊断并返回退出码。
pub fn fetch_snapshot(conn: &mut Conn, lang: Lang) -> Result<Snapshot, i32> {
    match conn.call(Request::List) {
        Call::Ok(ResponseData::Snapshot(snap)) => Ok(*snap),
        Call::Ok(_) => {
            eprintln!(
                "{}",
                tr(
                    lang,
                    "List 的应答内容不对（internal）。确认 psmate 和守护进程版本一致后重试。",
                    "Unexpected reply to List (internal). Make sure psmate and the daemon versions match, then retry.",
                )
            );
            Err(EXIT_FAILED)
        }
        Call::Api(err) => {
            print_api_error(&err);
            Err(api_exit_code(&err))
        }
        Call::TimedOut => {
            print_timeout(lang);
            Err(EXIT_TIMEOUT)
        }
    }
}

/// 名字或键 → 行 id；解析失败打印诊断并返回退出码。
pub fn resolve_or_report(snap: &Snapshot, query: &str, lang: Lang) -> Result<String, i32> {
    match resolve::resolve_target(snap, query) {
        Ok(id) => Ok(id),
        Err(resolve::ResolveError::NotFound(_)) => {
            eprintln!(
                "{}",
                tr(
                    lang,
                    &format!("没有找到「{query}」（not_found）。先跑 psmate ls 确认名字或键，再重试。"),
                    &format!(
                        "No service matches \"{query}\" (not_found). Run psmate ls to check names and keys, then retry."
                    ),
                )
            );
            Err(EXIT_NOT_FOUND)
        }
        Err(resolve::ResolveError::Ambiguous(pairs)) => {
            eprintln!(
                "{}",
                tr(
                    lang,
                    &format!(
                        "「{query}」对上 {} 个服务（ambiguous），用键来指定要操作哪一个：",
                        pairs.len()
                    ),
                    &format!(
                        "\"{query}\" matches {} services (ambiguous); pick one by its key:",
                        pairs.len()
                    ),
                )
            );
            for (id, project) in &pairs {
                eprintln!(
                    "  {}  {}",
                    id,
                    project.clone().unwrap_or_else(|| "-".into())
                );
            }
            eprintln!(
                "{}",
                tr(
                    lang,
                    "键是 psmate ls 里的 8 位十六进制 id，例如 psmate stop a1b2c3d4。",
                    "Keys are the 8-hex-char ids from psmate ls, e.g. psmate stop a1b2c3d4.",
                )
            );
            Err(EXIT_NOT_FOUND)
        }
    }
}

/// 当前时刻的 Unix 毫秒。
pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or_default()
}

/// 快照行是否还在跑（运行中/启动中）。ls 默认过滤、daemon stop 的拒绝
/// 检查、daemon status 的计数都用它。
pub fn is_live(row: &Service) -> bool {
    matches!(row.state, ServiceState::Starting | ServiceState::Running)
}

#[derive(Parser)]
#[command(
    name = "psmate",
    version = env!("CARGO_PKG_VERSION"),
    about = "本地开发服务的管理台：发现、托管、启停、日志。数据走 stdout，诊断走 stderr。"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// 托管启动一个命令：实时转发输出，命令退出时用它的退出码退出
    Run {
        /// 服务名（缺省时按命令推导）
        #[arg(long)]
        name: Option<String>,
        /// 工作目录（缺省是当前目录）
        #[arg(long)]
        cwd: Option<PathBuf>,
        /// 要启动的命令，写在 -- 后面
        #[arg(last = true, required = true)]
        command: Vec<String>,
    },
    /// 列出服务，默认只放在跑的
    Ls {
        /// 输出 JSON（键名恒为英文，不受系统语言影响）
        #[arg(long)]
        json: bool,
        /// 包含已停止的行
        #[arg(long)]
        all: bool,
    },
    /// 停止一个或多个服务；同名多个会拒绝并提示用键
    Stop {
        /// 名字或键，可一次给多个
        #[arg(required = true)]
        targets: Vec<String>,
    },
    /// 启动以前托管过的服务
    Start {
        /// 名字或键
        target: String,
    },
    /// 重启托管的服务
    Restart {
        /// 名字或键
        target: String,
    },
    /// 看服务的日志
    Logs {
        /// 名字或键
        target: String,
        /// 从末尾取多少行
        #[arg(long, default_value_t = 200)]
        tail: u32,
        /// 持续跟随新日志，Ctrl-C 退出
        #[arg(short = 'f', long)]
        follow: bool,
    },
    /// 回收孤儿进程（启动它的会话或终端已经没了的）
    Cleanup {
        /// 输出 JSON
        #[arg(long)]
        json: bool,
    },
    /// 管理守护进程
    Daemon {
        #[command(subcommand)]
        action: DaemonCommand,
    },
}

#[derive(Subcommand)]
enum DaemonCommand {
    /// 确保守护进程在跑（没跑就拉起）
    Start,
    /// 停掉守护进程；有托管服务在跑时默认拒绝
    Stop {
        /// 连托管服务一起停
        #[arg(long)]
        services: bool,
        /// 无视在跑的服务强制停守护进程（服务转成可重启的已停止行）
        #[arg(long, conflicts_with = "services")]
        force: bool,
    },
    /// 查询守护进程在不在跑
    Status,
}

/// 界面语言：LC_ALL → LC_MESSAGES → LANG 依次取，以 zh 开头用中文。
/// 只影响人类输出；--json 的键恒为英文。
fn lang_from_env() -> Lang {
    for key in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(value) = std::env::var(key) {
            if !value.is_empty() {
                return Lang::from_locale(&value);
            }
        }
    }
    Lang::En
}

fn main() -> std::process::ExitCode {
    let lang = lang_from_env();
    let cli = Cli::parse();
    let code = match cli.command {
        Command::Run { name, cwd, command } => cmd::run::run(name, cwd, command, lang),
        Command::Ls { json, all } => cmd::ls::ls(json, all, lang),
        Command::Stop { targets } => cmd::stop::stop(targets, lang),
        Command::Start { target } => cmd::start::start(&target, lang),
        Command::Restart { target } => cmd::restart::restart(&target, lang),
        Command::Logs {
            target,
            tail,
            follow,
        } => cmd::logs::logs(&target, tail, follow, lang),
        Command::Cleanup { json } => cmd::cleanup::cleanup(json, lang),
        Command::Daemon { action } => cmd::daemon::daemon(action, lang),
    };
    // Unix 退出码只有低 8 位有效，这里与之一致。
    std::process::ExitCode::from(code as u8)
}
