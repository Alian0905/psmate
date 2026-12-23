//! PSMATE_HOME 目录约定（定稿第 5 节）。
//!
//! 默认布局：
//! - `<root>/state.json`：设置、分组、每个键的元数据、托管启动信息；
//! - `<root>/run/`：单实例锁和 socket，目录 0700、socket 0600；
//! - 日志：没设 `PSMATE_HOME` 时在 `~/Library/Logs/PSMate`，设了在 `<root>/logs`。
//!
//! `PSMATE_HOME` 换掉 `<root>`，测试和自定安装用它。

use std::path::{Path, PathBuf};

/// PSMate 的数据根目录。用 [`PsmateHome::from_env`] 构造，不直接造。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PsmateHome(PathBuf);

impl PsmateHome {
    /// 从环境取根目录：`PSMATE_HOME` 优先，否则 `~/Library/Application Support/PSMate`。
    /// 两个变量都没有时直接 panic——没有可用的数据目录没法继续。
    pub fn from_env() -> PsmateHome {
        if let Some(value) = std::env::var_os("PSMATE_HOME") {
            if !value.is_empty() {
                return PsmateHome(PathBuf::from(value));
            }
        }
        PsmateHome(
            home_dir()
                .join("Library")
                .join("Application Support")
                .join("PSMate"),
        )
    }

    /// 根目录本身。
    pub fn root(&self) -> &Path {
        &self.0
    }

    /// state.json：设置、分组、元数据、托管启动信息。
    pub fn state_file(&self) -> PathBuf {
        self.0.join("state.json")
    }

    /// run 目录：单实例锁和 socket，权限 0700。
    pub fn run_dir(&self) -> PathBuf {
        self.0.join("run")
    }

    /// 单实例锁文件。
    pub fn lock_file(&self) -> PathBuf {
        self.run_dir().join("lock")
    }

    /// 守护进程的 socket。
    pub fn socket_path(&self) -> PathBuf {
        self.run_dir().join("ps.sock")
    }

    /// 日志目录。双语义是刻意的：
    /// - 没设 `PSMATE_HOME`（生产）：按 macOS 惯例放 `~/Library/Logs/PSMate`，
    ///   定稿第 5 节写死了这个位置；
    /// - 设了 `PSMATE_HOME`（测试、自定安装）：放 `<root>/logs`，这样测试
    ///   写日志也只落在临时目录里，不碰真实的 `~/Library/Logs`。
    ///
    /// 所以这里看的是"环境变量设没设"，不是"根目录是不是默认值"。
    pub fn logs_dir(&self) -> PathBuf {
        if psmate_home_set() {
            self.0.join("logs")
        } else {
            home_dir().join("Library").join("Logs").join("PSMate")
        }
    }
}

/// `PSMATE_HOME` 是否设了非空值。
fn psmate_home_set() -> bool {
    match std::env::var_os("PSMATE_HOME") {
        Some(value) => !value.is_empty(),
        None => false,
    }
}

/// 用户主目录。HOME 没设时 panic：macOS 正常环境都有，缺了说明环境坏了。
fn home_dir() -> PathBuf {
    match std::env::var_os("HOME") {
        Some(home) if !home.is_empty() => PathBuf::from(home),
        _ => panic!("HOME 没设，也没有 PSMATE_HOME，定不了数据目录；请在正常的环境里运行。"),
    }
}
