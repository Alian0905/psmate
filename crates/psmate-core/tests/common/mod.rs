//! 集成测试的公共辅助：全部用假数据造进程，不碰真实进程。
//!
//! 每个测试二进制各自把本模块编译进去，某个二进制用不到的辅助函数
//! 允许留在这里不删，所以关闭 dead_code / unused_macros 告警。
#![allow(dead_code)]
#![allow(unused_macros)]

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use psmate_core::model::{OutputTarget, ProcInfo};

/// 造一条假的进程信息：start_secs 直接取 pid 的值，其余字段给无害的固定值。
pub fn make_proc(pid: i32, ppid: i32) -> ProcInfo {
    ProcInfo {
        pid,
        ppid,
        pgid: pid,
        start_secs: pid as u64,
        rss_bytes: 0,
        exe: format!("proc-{pid}"),
        args: vec![format!("proc-{pid}")],
        cwd: None,
        env: Default::default(),
        ports: Vec::new(),
        output: OutputTarget::Tty,
    }
}

/// 造一条可定制的假进程：exe、args、cwd、ports 由测试给定，
/// 其余字段给无害的固定值（start_secs 直接取 pid 的值）。
pub fn proc(
    pid: i32,
    ppid: i32,
    exe: &str,
    args: &[&str],
    cwd: Option<&Path>,
    ports: &[u16],
) -> ProcInfo {
    ProcInfo {
        pid,
        ppid,
        pgid: pid,
        start_secs: pid as u64,
        rss_bytes: 0,
        exe: exe.to_string(),
        args: args.iter().map(|arg| arg.to_string()).collect(),
        cwd: cwd.map(|path| path.to_path_buf()),
        env: Default::default(),
        ports: ports.to_vec(),
        output: OutputTarget::Tty,
    }
}

/// 按 `(pid, ppid)` 列表造一张表，sampled_at_ms 固定为 0。
macro_rules! table {
    ($(($pid:expr, $ppid:expr)),+ $(,)?) => {{
        let mut procs = Vec::new();
        $(procs.push(common::make_proc($pid, $ppid));)+
        ProcTable { procs, sampled_at_ms: 0 }
    }};
}
// 只有 table.rs 的测试二进制引用这个宏，key.rs 那份副本里它是闲置的。
#[allow(unused_imports)]
pub(crate) use table;

/// 取一批进程快照的 pid，方便对祖先链断言。
pub fn pids(procs: &[&ProcInfo]) -> Vec<i32> {
    procs.iter().map(|p| p.pid).collect()
}

/// 一次性临时目录：测试结束自动删掉，不留残留（测试安全线只允许临时目录）。
pub struct TempDir(PathBuf);

impl TempDir {
    /// 在系统临时目录下按标签新建一个独一目录。
    pub fn new(tag: &str) -> TempDir {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("系统时间早于 Unix 纪元")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "psmate-test-core-{}-{tag}-{}",
            std::process::id(),
            nanos
        ));
        std::fs::create_dir_all(&dir).expect("创建临时目录失败");
        TempDir(dir)
    }

    /// 临时目录的路径。
    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
