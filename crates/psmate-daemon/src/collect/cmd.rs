//! 外部命令的统一执行口：独立进程组、超时杀整组（ADR-0002 决策三）。
//!
//! 实测教训（Task 3 spike）：只 kill 直接子进程时，它 fork 的孙进程继承管道
//! 写端，读线程等不到 EOF，整轮卡满超时。所以 spawn 一律 `process_group(0)`，
//! 超时 `kill(-pid, SIGKILL)` 杀整组，再收读线程。

use std::io::Read;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// 一条外部命令的执行结果：stdout 文本，或按原因分类的错误。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CmdError {
    /// 命令不存在（没安装、不在 PATH）。
    NotFound,
    /// 超时被杀。secs 是超时上限的秒数（向上取整，1.5 秒记 2）。
    Timeout { secs: u64 },
    /// 命令跑完但退出码非 0。
    Failed { code: i32, stderr: String },
    /// 其他执行失败（spawn 出错等）。
    Io(String),
}

impl std::fmt::Display for CmdError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CmdError::NotFound => write!(f, "命令找不到"),
            CmdError::Timeout { secs } => write!(f, "超时({secs}s)"),
            CmdError::Failed { code, stderr } => {
                let first = stderr.lines().next().unwrap_or("无错误输出");
                write!(f, "退出码 {code}: {first}")
            }
            CmdError::Io(msg) => write!(f, "执行失败: {msg}"),
        }
    }
}

/// 外部命令执行口。真实现 spawn 子进程；测试注入假实现。
pub trait CmdRunner: Send + Sync {
    fn run(&self, program: &str, args: &[&str], timeout: Duration) -> Result<String, CmdError>;
}

/// 真 runner：spawn 独立进程组，管道收 stdout/stderr，超时杀整组。
pub struct RealCmdRunner;

impl CmdRunner for RealCmdRunner {
    fn run(&self, program: &str, args: &[&str], timeout: Duration) -> Result<String, CmdError> {
        let spawned = Command::new(program)
            .args(args)
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn();
        let mut child = match spawned {
            Ok(child) => child,
            Err(err) => {
                return Err(match err.kind() {
                    std::io::ErrorKind::NotFound => CmdError::NotFound,
                    _ => CmdError::Io(err.to_string()),
                });
            }
        };
        // stdout/stderr 各一个读线程：不收尾管道，卡死的子进程写满管道会自己堵死。
        let mut out_pipe = child.stdout.take().expect("stdout 已接管");
        let mut err_pipe = child.stderr.take().expect("stderr 已接管");
        let t_out = std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = out_pipe.read_to_end(&mut buf);
            String::from_utf8_lossy(&buf).into_owned()
        });
        let t_err = std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = err_pipe.read_to_end(&mut buf);
            String::from_utf8_lossy(&buf).into_owned()
        });

        let deadline = Instant::now() + timeout;
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    // 兜底杀整组：子进程退出后可能留下继承管道写端的孙进程
                    // （如 `sh -c 'echo ok; sleep 88 &'`，sh 秒退、sleep 存活），
                    // 不杀的话读线程等不到 EOF，join 会卡到孙进程自己退出。
                    // 组里没人了（无孙进程）kill 返回 ESRCH，忽略即可。
                    // 与超时路径同一语义：拿结果前先清组。
                    unsafe { libc::kill(-(child.id() as i32), libc::SIGKILL) };
                    let stdout = t_out.join().unwrap_or_default();
                    let stderr = t_err.join().unwrap_or_default();
                    if status.success() {
                        return Ok(stdout);
                    }
                    return Err(CmdError::Failed {
                        code: status.code().unwrap_or(-1),
                        stderr,
                    });
                }
                Ok(None) => {
                    if Instant::now() >= deadline {
                        // 独立进程组：负 pid 杀整组，孙进程一起带走，读线程才有 EOF。
                        unsafe { libc::kill(-(child.id() as i32), libc::SIGKILL) };
                        let _ = child.wait();
                        let _ = t_out.join();
                        let _ = t_err.join();
                        return Err(CmdError::Timeout {
                            secs: ceil_secs(timeout),
                        });
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(err) => {
                    let _ = t_out.join();
                    let _ = t_err.join();
                    return Err(CmdError::Io(err.to_string()));
                }
            }
        }
    }
}

/// 超时时长折算成秒数，向上取整（1.5 秒记 2）。
fn ceil_secs(timeout: Duration) -> u64 {
    timeout.as_millis().div_ceil(1000) as u64
}
