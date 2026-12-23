//! psmate-daemon：守护进程。
//!
//! 职责（对照 AGENTS.md 目录说明）：单实例、socket 服务、采集、组装快照、
//! 托管子进程、日志、控制操作。独立于界面运行，界面和命令行都只是它的客户端。
//!
//! Task 10 只做骨架：单实例锁、socket 服务、进程身份核对、accept 循环。
//! Task 11 采集、Task 12 组装快照、Task 13 托管子进程（supervisor）和有界
//! 日志（logs）已落地；控制操作在 Task 14 接线，tokio 的 accept 循环也在
//! Task 14 一并改造。

pub mod backend;
pub mod collect;
pub mod engine;
pub mod instance;
pub mod logs;
pub mod ops;
pub mod peer;
pub mod sampling;
pub mod seen;
pub mod server;
pub mod state_store;
pub mod supervisor;

use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

use psmate_proto::paths::PsmateHome;
use psmate_proto::types::ApiError;
use psmate_proto::wire::{Event, Request, ResponseData};
use thiserror::Error;

/// 守护进程启动选项：命令行只有 `--detach` 和 `--verbose` 两个开关。
/// `detach` 由 main 读（决定走不走 fork）；`verbose` 由 [`run`] 读（决定
/// 诊断日志要不要同时打 stderr）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DaemonOpts {
    /// 后台运行：fork 出独立会话的子进程，父进程等就绪信号后退出。
    pub detach: bool,
    /// 诊断日志同时输出到 stderr。
    pub verbose: bool,
}

/// 一条客户端连接的上下文。peer_pid 来自 LOCAL_PEERPID，拿不到就是 None；
/// `events` 是这条连接的主动推送出口（Task 14 的 Watch/日志跟随订阅用）：
/// server.rs 每条连接配一个有界写泵（[`server::OutPump`]），应答和事件
/// 同队保序，队列满时按策略丢可丢事件并计数，慢客户端丢到阈值主动断开。
#[derive(Debug, Clone)]
pub struct ConnCtx {
    pub peer_pid: Option<i32>,
    pub events: Option<Arc<server::OutPump>>,
}

/// 连接内的主动推送出口：把 [`Event`] 编码成一行写到同一条 socket。
/// Backend 在处理请求的过程中用它推 Watch 快照、日志批量等事件。
pub trait EventSink: Send {
    fn emit(&mut self, ev: Event) -> std::io::Result<()>;
}

/// 守护进程的业务入口。骨架阶段 main.rs 用 StubBackend（一律回 Done），
/// Task 14 换成真实现。
pub trait Backend: Send + Sync + 'static {
    fn handle(
        &self,
        req: Request,
        ctx: ConnCtx,
        out: &mut dyn EventSink,
    ) -> Result<ResponseData, ApiError>;

    /// 连接结束（对端关闭、读错误或写泵断开标记）时调用一次，让 Backend
    /// 注销这条连接名下的订阅（Watch / 日志跟随）。空闲服务的日志跟随
    /// 永远等不到推送失败，不显式注销就泄漏（Task 17 重连场景实测）。
    fn connection_closed(&self, _ctx: ConnCtx) {}
}

/// 守护进程启动期的错误。已经在跑的实例走 [`DaemonError::AlreadyRunning`]，
/// stderr 只打一行「已有守护进程在跑」。
#[derive(Debug, Error)]
pub enum DaemonError {
    /// 已有实例持有单实例锁。显示成一行中文，退出码非 0。
    #[error("已有守护进程在跑")]
    AlreadyRunning,
    #[error("run 目录准备失败（{path}）：{source}")]
    RunDir {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("锁文件不可用（{path}）：{source}")]
    Lock {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("socket 准备失败（{path}）：{source}")]
    Socket {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("socket 被别的进程占用（{path}）：那个文件还连得上，不删活着的监听者。确认是不是另有实例在跑。")]
    SocketLive { path: PathBuf },
    #[error("{0}")]
    Server(#[from] server::ServerError),
}

/// 守护进程主入口：拿单实例锁、准备 socket、进入 accept 循环，正常情况下
/// 不返回（停机走 Shutdown 请求和空闲退出，都在 backend 里）。
/// `opts.detach` 在这里被忽略——fork 编排在 [`detach_and_run`] 里，main 按
/// `--detach` 决定调用哪个。
pub fn run(
    home: PsmateHome,
    opts: DaemonOpts,
    backend: Arc<dyn Backend>,
) -> Result<(), DaemonError> {
    run_inner(home, opts, backend, None)
}

/// 启动的公共路径。`ready_fd` 是 detach 子进程手里的管道写端：bind 成功后
/// 往里写一个字节，父进程收到才退 0。
fn run_inner(
    home: PsmateHome,
    opts: DaemonOpts,
    backend: Arc<dyn Backend>,
    ready_fd: Option<libc::c_int>,
) -> Result<(), DaemonError> {
    init_tracing(&home, opts.verbose);
    tracing::info!(home = %home.root().display(), "守护进程启动");
    let _lock = instance::acquire_lock(&home)?;
    let listener = instance::bind_socket(&home)?;
    instance::signal_ready(ready_fd);
    tracing::info!(socket = %home.socket_path().display(), "开始接受连接");
    let result = server::serve(listener, backend);
    if let Err(ref err) = result {
        tracing::error!("服务循环异常退出：{err}");
    }
    result.map_err(DaemonError::from)
}

/// `--detach` 的启动路径：fork 出独立会话的子进程跑守护进程；父进程等
/// 就绪字节（上限 [`instance::DETACH_WAIT`]）后按结果返回退出码——收到退 0，
/// 超时或子进程提前死掉退 1 并提示看日志。子进程失败也走非 0（fork 后的
/// 进程里直接 exit，避免回到调用方的栈上继续执行）。
///
/// `build` 是业务后端的组装函数：**fork 之后才在子进程里调用**——fork 只
/// 复制调用线程，采样循环、落盘线程这些后台线程必须在 fork 后起来。
pub fn detach_and_run(
    home: PsmateHome,
    opts: DaemonOpts,
    build: impl Fn(&PsmateHome) -> Arc<dyn Backend>,
) -> i32 {
    match instance::fork_with_ready_pipe() {
        Err(err) => {
            eprintln!("守护进程 detach 失败（fork 出错）：{err}");
            1
        }
        Ok(instance::DetachRole::Child { ready_fd }) => {
            let backend = build(&home);
            let code = match run_inner(home, opts, backend, Some(ready_fd)) {
                Ok(()) => 0,
                Err(err) => {
                    // 子进程 stderr 已接 /dev/null，落一行进 daemon.log 供排查。
                    tracing::error!("detach 子进程启动失败：{err}");
                    1
                }
            };
            std::process::exit(code);
        }
        Ok(instance::DetachRole::Parent {
            child_pid: _,
            ready_fd,
        }) => {
            if instance::wait_ready(ready_fd, instance::DETACH_WAIT) {
                0
            } else {
                eprintln!(
                    "守护进程后台启动失败：{} 秒内没等到就绪信号。看 {} 确认原因。",
                    instance::DETACH_WAIT.as_secs(),
                    instance::daemon_log_path(&home).display()
                );
                1
            }
        }
    }
}

/// 诊断日志：tracing 写 `logs_dir()/daemon.log`，1 MiB 轮转保留 1 个旧文件
/// （.1）。`verbose` 时再叠一层 stderr。日志是尽力而为：写不进去不影响服务。
fn init_tracing(home: &PsmateHome, verbose: bool) {
    use tracing_subscriber::prelude::*;

    let logs_dir = home.logs_dir();
    if let Err(err) = std::fs::create_dir_all(&logs_dir) {
        // 日志目录建不出来（比如只读卷）：诊断日志没有就先没有，别挡启动。
        eprintln!("诊断日志目录建不出来（{}）：{err}", logs_dir.display());
        return;
    }
    let log = Arc::new(RotatingLog::new(
        logs_dir.join("daemon.log"),
        LOG_ROTATE_BYTES,
    ));
    let file_layer = tracing_subscriber::fmt::layer()
        .with_ansi(false)
        .with_writer(move || RotatingWriter(Arc::clone(&log)));
    let stderr_layer =
        verbose.then(|| tracing_subscriber::fmt::layer().with_writer(std::io::stderr));
    // 级别统一卡在 INFO：骨架阶段只需要生命周期和出错日志。
    // 同进程第二次 init 会报错（全局订阅者只能设一次），忽略即可。
    let _ = tracing_subscriber::registry()
        .with(tracing_subscriber::filter::LevelFilter::INFO)
        .with(file_layer)
        .with(stderr_layer)
        .try_init();
}

/// 诊断日志的单文件上限，超过就轮转。
const LOG_ROTATE_BYTES: u64 = 1 << 20;

/// 按大小轮转的日志文件：写前查大小，超限就把当前文件 rename 成 `.1`
/// （Unix 的 rename 直接覆盖旧备份）再开新文件。tracing-appender 没有
/// 按大小轮转，这里手写。
struct RotatingLog {
    path: PathBuf,
    limit: u64,
    file: Mutex<Option<std::fs::File>>,
}

impl RotatingLog {
    fn new(path: PathBuf, limit: u64) -> RotatingLog {
        RotatingLog {
            path,
            limit,
            file: Mutex::new(None),
        }
    }

    fn rotated_path(&self) -> PathBuf {
        let mut name = self.path.clone().into_os_string();
        name.push(".1");
        PathBuf::from(name)
    }

    fn writer_slot(&self) -> MutexGuard<'_, Option<std::fs::File>> {
        match self.file.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }

    /// 拿到可写的文件；需要时先轮转、再打开。失败返回 None（日志尽力而为）。
    fn writable_file(&self, incoming: usize) -> Option<std::fs::File> {
        let mut slot = self.writer_slot();
        if slot.is_some() {
            let current = std::fs::metadata(&self.path)
                .map(|meta| meta.len())
                .unwrap_or(0);
            if current + incoming as u64 > self.limit {
                // 关旧句柄、备份、让下面的分支开新文件。
                *slot = None;
                let _ = std::fs::rename(&self.path, self.rotated_path());
            }
        }
        if slot.is_none() {
            let opened = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .mode(0o600)
                .open(&self.path);
            match opened {
                Ok(file) => *slot = Some(file),
                Err(_) => return None,
            }
        }
        // try_clone 出独立句柄再交出去，锁里的句柄保住下一次复用。
        slot.as_mut().and_then(|file| file.try_clone().ok())
    }
}

/// 每次 tracing 事件拿到的写入器，包一层把轮转逻辑藏起来。
struct RotatingWriter(Arc<RotatingLog>);

impl Write for RotatingWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self.0.writable_file(buf.len()) {
            Some(mut file) => match file.write_all(buf) {
                Ok(()) => Ok(buf.len()),
                // 写坏了（盘满、目录被删）当作没写成：日志尽力而为，
                // 不让诊断日志的问题放大成服务故障。
                Err(_) => Ok(buf.len()),
            },
            None => Ok(buf.len()),
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
