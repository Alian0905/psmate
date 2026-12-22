//! 单实例锁、socket 文件准备和 `--detach` 的 fork/pipe 机制。
//!
//! 单实例靠 `flock(run/lock, LOCK_EX | LOCK_NB)`：锁不上说明已有实例在跑，
//! 调用方立刻以非 0 退出。socket 文件在 bind 前先试连一次——连得上说明那边
//! 有活着的监听者，绝不能删；连不上（常见于上次崩溃留下的残骸）才 unlink。
//! fork 出来的子进程 `setsid` 后自成会话，标准流接 /dev/null，bind 成功后
//! 往管道写一个字节给父进程当"就绪"信号。

use std::fs::{File, OpenOptions, Permissions};
use std::io;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::io::AsRawFd;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::Duration;

use psmate_proto::paths::PsmateHome;

use crate::DaemonError;

/// 子进程就绪后写给父进程的字节。
const READY_BYTE: u8 = b'R';
/// detach 父进程等就绪信号的上限。
pub const DETACH_WAIT: Duration = Duration::from_secs(5);

/// 单实例锁的持有者：锁文件保持打开，flock 就一直有效；进程退出时内核释放。
pub struct InstanceGuard {
    _lock_file: File,
}

/// 拿单实例锁：run 目录建好并收紧到 0700，锁文件 0600，`flock` 独占非阻塞。
/// 锁不上返回 [`DaemonError::AlreadyRunning`]（已有实例在跑）。
pub fn acquire_lock(home: &PsmateHome) -> Result<InstanceGuard, DaemonError> {
    let run_dir = home.run_dir();
    std::fs::create_dir_all(&run_dir).map_err(|source| DaemonError::RunDir {
        path: run_dir.clone(),
        source,
    })?;
    std::fs::set_permissions(&run_dir, Permissions::from_mode(0o700)).map_err(|source| {
        DaemonError::RunDir {
            path: run_dir.clone(),
            source,
        }
    })?;

    let lock_path = home.lock_file();
    let lock_file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        // 只当锁文件用，内容不关心，绝不截断（别的实例可能也开着它）。
        .truncate(false)
        .mode(0o600)
        .open(&lock_path)
        .map_err(|source| DaemonError::Lock {
            path: lock_path.clone(),
            source,
        })?;
    let rc = unsafe { libc::flock(lock_file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if rc != 0 {
        let err = io::Error::last_os_error();
        return Err(match err.kind() {
            // EWOULDBLOCK（EAGAIN）：别的进程持有锁。
            io::ErrorKind::WouldBlock => DaemonError::AlreadyRunning,
            _ => DaemonError::Lock {
                path: lock_path,
                source: err,
            },
        });
    }
    tracing::debug!(lock = %lock_path.display(), "单实例锁已持有");
    Ok(InstanceGuard {
        _lock_file: lock_file,
    })
}

/// 准备监听 socket：先试连旧 socket 文件，连得上说明有活着的监听者（拒绝
/// 覆盖，绝不误删）；连不上才 unlink 残骸，然后 bind、chmod 0600。
pub fn bind_socket(home: &PsmateHome) -> Result<std::os::unix::net::UnixListener, DaemonError> {
    let path = home.socket_path();
    if path.exists() {
        match UnixStream::connect(&path) {
            Ok(_probe) => {
                // 有活着的监听者：锁和 socket 状态矛盾，宁可不起来也不删它的 socket。
                return Err(DaemonError::SocketLive { path });
            }
            Err(_) => {
                // 崩溃或被 kill 留下的残骸，可以删。
                std::fs::remove_file(&path).map_err(|source| DaemonError::Socket {
                    path: path.clone(),
                    source,
                })?;
            }
        }
    }
    let listener =
        std::os::unix::net::UnixListener::bind(&path).map_err(|source| DaemonError::Socket {
            path: path.clone(),
            source,
        })?;
    // bind 的默认权限受 umask 影响，按定稿收紧到 0600。
    std::fs::set_permissions(&path, Permissions::from_mode(0o600)).map_err(|source| {
        DaemonError::Socket {
            path: path.clone(),
            source,
        }
    })?;
    tracing::debug!(socket = %path.display(), "socket 已就绪（0600）");
    Ok(listener)
}

/// fork 的结果。子进程已在这一步完成 setsid 和标准流接 /dev/null。
pub enum DetachRole {
    /// 父进程侧：等子进程从 [`READY_BYTE`] 管道发来就绪信号。
    Parent {
        child_pid: libc::pid_t,
        ready_fd: libc::c_int,
    },
    /// 子进程侧：继续启动守护进程，bind 成功后用 [`signal_ready`] 发信号。
    Child { ready_fd: libc::c_int },
}

/// 建管道并 fork。子进程：setsid、stdin/stdout/stderr 接 /dev/null、留管道
/// 写端；父进程：留管道读端等就绪信号。fork 失败时把两个管道口都关掉再报错。
pub fn fork_with_ready_pipe() -> Result<DetachRole, io::Error> {
    let mut fds = [0 as libc::c_int; 2];
    if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let (read_fd, write_fd) = (fds[0], fds[1]);
    match unsafe { libc::fork() } {
        -1 => {
            let err = io::Error::last_os_error();
            unsafe {
                libc::close(read_fd);
                libc::close(write_fd);
            }
            Err(err)
        }
        0 => {
            // 子进程：自成会话（脱离调用方的进程组和控制终端），标准流接空。
            unsafe {
                libc::close(read_fd);
                if libc::setsid() < 0 {
                    // setsid 失败极少见；写不出诊断了（stderr 还没接空），
                    // 直接退，父进程等不到信号自然会报失败。
                    libc::close(write_fd);
                    libc::_exit(127);
                }
                let null_fd = libc::open(c"/dev/null".as_ptr(), libc::O_RDWR);
                if null_fd >= 0 {
                    libc::dup2(null_fd, libc::STDIN_FILENO);
                    libc::dup2(null_fd, libc::STDOUT_FILENO);
                    libc::dup2(null_fd, libc::STDERR_FILENO);
                    if null_fd > libc::STDERR_FILENO {
                        libc::close(null_fd);
                    }
                }
            }
            Ok(DetachRole::Child { ready_fd: write_fd })
        }
        child_pid => {
            unsafe { libc::close(write_fd) };
            Ok(DetachRole::Parent {
                child_pid,
                ready_fd: read_fd,
            })
        }
    }
}

/// bind 成功后写给父进程的就绪字节，然后关掉写端。
pub fn signal_ready(ready_fd: Option<libc::c_int>) {
    if let Some(fd) = ready_fd {
        unsafe {
            libc::write(fd, [READY_BYTE].as_ptr() as *const libc::c_void, 1);
            libc::close(fd);
        }
    }
}

/// 等子进程的就绪字节。超时、对端关闭（子进程提前死了）或字节不对都算失败。
/// 无论结果如何都关掉读端。
pub fn wait_ready(ready_fd: libc::c_int, timeout: Duration) -> bool {
    let mut fds = [libc::pollfd {
        fd: ready_fd,
        events: libc::POLLIN,
        revents: 0,
    }];
    let rc = unsafe { libc::poll(fds.as_mut_ptr(), 1, timeout.as_millis() as libc::c_int) };
    let mut ready = false;
    if rc > 0 && fds[0].revents & libc::POLLIN != 0 {
        let mut byte = [0u8; 1];
        let n = unsafe { libc::read(ready_fd, byte.as_mut_ptr() as *mut libc::c_void, 1) };
        ready = n == 1 && byte[0] == READY_BYTE;
    }
    unsafe { libc::close(ready_fd) };
    ready
}

/// 供调用方在 detach 失败时提示日志位置。
pub fn daemon_log_path(home: &PsmateHome) -> PathBuf {
    home.logs_dir().join("daemon.log")
}
