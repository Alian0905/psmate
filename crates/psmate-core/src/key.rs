//! 项目根目录定位和服务键。
//!
//! project_root 是 psmate-core 里唯一允许的文件系统操作：只判断 `.git`
//! 条目是否存在，不读任何内容；service_key 是纯计算。

use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

/// 从 cwd 逐级向上找项目根：哪一层有名为 `.git` 的条目（目录或文件都算，
/// worktree 的 .git 是文件）就返回那一层目录；到文件系统根都没有则 None。
/// 只判断存在，不读 .git 内容。
pub fn project_root(cwd: &Path) -> Option<PathBuf> {
    let mut cur = cwd;
    loop {
        if cur.join(".git").exists() {
            return Some(cur.to_path_buf());
        }
        cur = cur.parent()?;
    }
}

/// 服务键：sha256(路径字节 \0 名字) 的前 4 字节写成 16 位小写十六进制。
/// 同根同名得到同一个键，pid 之外给服务一个稳定标识。
/// root_or_cwd 由调用方传规范化的绝对路径（project_root 的返回值或
/// 规范化后的 cwd），本函数不做任何文件访问。
pub fn service_key(root_or_cwd: &Path, name: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(root_or_cwd.as_os_str().as_bytes());
    hasher.update([0u8]);
    hasher.update(name.as_bytes());
    let digest = hasher.finalize();
    let mut key = String::with_capacity(16);
    for byte in digest.iter().take(4) {
        key.push_str(&format!("{byte:02x}"));
    }
    key
}
