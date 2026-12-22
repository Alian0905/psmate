//! 进程表：sysinfo 一次全量刷新拿 pid/ppid/start/RSS/exe/args/cwd/env，
//! macOS 再用 `proc_pidinfo` 补 pgid。
//!
//! 实测结论（2026-12-23，macOS 14.5 arm64，已回记 ADR-0002 决策一）：
//! - 默认刷新（spike 同款 `refresh_processes(All, true)`）不返回 cmd/cwd/environ，
//!   要显式 `with_cmd/with_cwd/with_environ`；带上之后全量刷新 9–13 ms，依然便宜，
//!   所以 args/cwd/env 直接在全量表里拿，不必对候选逐个补。
//! - environ 只有第三方进程能读到（126/537）：Apple 系统二进制带 hardened
//!   runtime，envp 被 SIP 保护；`ps -E` 需要 root，`KERN_PROCARGS2` 只回 argv。
//!   第三方进程正是 PSMate 的目标，环境变量按白名单键过滤后留在内存。
//! - sysinfo 的 `group_id()` 在 macOS 返回的是真实组（rgid）不是进程组 pgid，
//!   pgid 改用 libc 的 `proc_pidinfo(PROC_PIDTBSDINFO)`（全量 <1 ms，内核态
//!   进程读不到就记 0）。

use std::collections::BTreeMap;
use std::path::PathBuf;

use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

use psmate_core::model::{OutputTarget, ProcInfo, ProcTable};

/// 候选预筛词表：exe/args 命中其一（小写包含），或有监听端口的进程才做贵的
/// 逐个探测（output fd）。
pub(crate) const CANDIDATE_WORDS: &[&str] = &[
    "java",
    "node",
    "npm",
    "python",
    "pipenv",
    "uvicorn",
    "gunicorn",
    "docker",
    "vite",
    "frpc",
    "ngrok",
    "cloudflared",
    "postgres",
    "mysql",
    "redis",
    "mongod",
    "nginx",
    "ollama",
    "brew",
];

/// 环境变量白名单：LAUNCHER_RULES（ADR-0002 决策五）用到的键。前缀类只看
/// 名字，`TERM_PROGRAM`、`__CFBundleIdentifier` 的值在守护进程内存里使用。
const ENV_PREFIXES: &[&str] = &["ZCODE_", "CLAUDE_", "CODEX_", "IDEA_", "DOCKER_"];
const ENV_EXACT: &[&str] = &["TERM_PROGRAM", "__CFBundleIdentifier"];

/// 一次全量进程表刷新。只读系统调用，不碰外部命令。
pub(crate) fn refresh_table() -> ProcTable {
    let mut sys = System::new();
    let kind = ProcessRefreshKind::nothing()
        .with_cmd(UpdateKind::Always)
        .with_cwd(UpdateKind::Always)
        .with_environ(UpdateKind::Always);
    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, kind);
    let sampled_at_ms = now_ms();

    let mut procs = Vec::with_capacity(sys.processes().len());
    for (pid, proc_) in sys.processes() {
        procs.push(ProcInfo {
            pid: pid.as_u32() as i32,
            ppid: proc_
                .parent()
                .map(|p| p.as_u32() as i32)
                .unwrap_or_default(),
            pgid: pgid_of(pid.as_u32() as i32),
            start_secs: proc_.start_time(),
            rss_bytes: proc_.memory(),
            exe: proc_
                .exe()
                .and_then(|e| e.file_name())
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| proc_.name().to_string_lossy().into_owned()),
            args: proc_
                .cmd()
                .iter()
                .map(|s| s.to_string_lossy().into_owned())
                .collect(),
            cwd: proc_.cwd().map(PathBuf::from),
            env: proc_
                .environ()
                .iter()
                .filter_map(|entry| {
                    let entry = entry.to_string_lossy();
                    let (name, value) = entry.split_once('=')?;
                    let keep = ENV_PREFIXES.iter().any(|pre| name.starts_with(pre))
                        || ENV_EXACT.contains(&name);
                    keep.then(|| (name.to_string(), value.to_string()))
                })
                .collect::<BTreeMap<_, _>>(),
            ports: Vec::new(),
            output: OutputTarget::Unknown,
        });
    }
    ProcTable {
        procs,
        sampled_at_ms,
    }
}

/// 除「有端口」之外的候选判定：exe/args（小写包含）命中预筛词表。
pub(crate) fn hits_candidate_words(p: &ProcInfo) -> bool {
    let hay = format!("{} {}", p.exe, p.args.join(" ")).to_lowercase();
    CANDIDATE_WORDS.iter().any(|word| hay.contains(word))
}

/// 进程组 id。macOS 用 proc_pidinfo（sysinfo 的 group_id 是 rgid，不是 pgid）；
/// 读不到（内核态进程）记 0。
#[cfg(target_os = "macos")]
fn pgid_of(pid: i32) -> i32 {
    unsafe {
        let mut info: libc::proc_bsdinfo = std::mem::zeroed();
        let got = libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTBSDINFO,
            0,
            &mut info as *mut _ as *mut libc::c_void,
            std::mem::size_of::<libc::proc_bsdinfo>() as i32,
        );
        if got as usize == std::mem::size_of::<libc::proc_bsdinfo>() {
            info.pbi_pgid as i32
        } else {
            0
        }
    }
}

/// 非 macOS（Linux 编译测试用）：sysinfo 的 group_id 在 Linux 就是 pgid。
#[cfg(not(target_os = "macos"))]
fn pgid_of(_pid: i32) -> i32 {
    0
}

/// 当前时刻的 Unix 毫秒。
fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or_default()
}
