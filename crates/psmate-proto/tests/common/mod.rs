//! 集成测试的公共辅助：临时目录和环境变量开关。
//!
//! 每个测试二进制各自把本模块编译进去，某个二进制用不到的辅助函数
//! 允许留在这里不删，所以关闭 dead_code 告警。
#![allow(dead_code)]

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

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
            "psmate-test-proto-{}-{tag}-{}",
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

/// 环境变量开关：set 改掉的变量在 Drop 时恢复原值（包括恢复成"没设过"）。
/// 环境变量是进程全局的，改之前必须拿住同文件里的 ENV_LOCK。
pub struct EnvGuard {
    saved: Vec<(String, Option<std::ffi::OsString>)>,
}

impl EnvGuard {
    /// 记下当前值并设置新值。
    pub fn set(vars: &[(&str, &OsStr)]) -> EnvGuard {
        let mut saved = Vec::new();
        for (key, value) in vars {
            saved.push(((*key).to_string(), std::env::var_os(key)));
            std::env::set_var(key, value);
        }
        EnvGuard { saved }
    }

    /// 记下"原来没设"并删掉这个变量。
    pub fn remove(&mut self, key: &str) {
        self.saved.push((key.to_string(), None));
        std::env::remove_var(key);
    }
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        for (key, value) in &self.saved {
            match value {
                Some(v) => std::env::set_var(key, v),
                None => std::env::remove_var(key),
            }
        }
    }
}
