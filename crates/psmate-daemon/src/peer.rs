//! 对端身份核对：同一 uid 才让连，顺便取对方 pid 填进连接上下文。
//!
//! macOS 专用选项：`getpeereid` 核对 uid（不同 uid 直接关连接，不回话），
//! `getsockopt(SOL_LOCAL, LOCAL_PEERPID)` 取对方 pid。

use std::io;
use std::os::unix::io::AsRawFd;
use std::os::unix::net::UnixStream;

use crate::ConnCtx;

/// 核对对端 uid 并取对方 pid。uid 和本进程不一致返回 `PermissionDenied`，
/// 调用方直接关连接、不回任何话（不给陌生 uid 的进程探测机会）。
pub fn authorize(stream: &UnixStream) -> Result<ConnCtx, io::Error> {
    let fd = stream.as_raw_fd();
    let mut uid: libc::uid_t = 0;
    let mut gid: libc::gid_t = 0;
    if unsafe { libc::getpeereid(fd, &mut uid, &mut gid) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let euid = unsafe { libc::geteuid() };
    if uid != euid {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("对端 uid {uid} 和本进程 euid {euid} 不同"),
        ));
    }
    let peer_pid = peer_pid(fd).ok();
    Ok(ConnCtx {
        peer_pid,
        events: None,
    })
}

/// 从 socket 连接上取对端进程的 pid。拿不到（选项失败或值无效）返回 None：
/// pid 只是附带的上下文，缺了不影响服务。
fn peer_pid(fd: libc::c_int) -> Result<i32, io::Error> {
    let mut pid: i32 = -1;
    let mut len = std::mem::size_of::<i32>() as libc::socklen_t;
    let rc = unsafe {
        libc::getsockopt(
            fd,
            libc::SOL_LOCAL,
            libc::LOCAL_PEERPID,
            &mut pid as *mut i32 as *mut libc::c_void,
            &mut len,
        )
    };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    if pid <= 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("LOCAL_PEERPID 返回了无效 pid：{pid}"),
        ));
    }
    Ok(pid)
}
