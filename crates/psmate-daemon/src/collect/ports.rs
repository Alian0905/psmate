//! lsof 的两个来源（ADR-0002 决策二、决策四）：监听端口一次全表
//! （`-nP -iTCP -sTCP:LISTEN -Fpn`），输出目标逐候选（`-a -p <pid> -d 1,2 -Fn`）。
//! 解析器按行处理，跳过 `#` 注释行和空行。

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

use psmate_core::model::OutputTarget;

/// lsof 的超时：3 秒（ADR-0002 决策三的实测修正值）。
pub const LSOF_TIMEOUT: Duration = Duration::from_secs(3);

/// 监听端口查询的参数（ADR-0002 决策二）。
pub(crate) const LSOF_PORTS_ARGS: &[&str] = &["-nP", "-iTCP", "-sTCP:LISTEN", "-Fpn"];

/// 输出目标查询的参数：fd 1/2，`-F` 机器可读。
pub(crate) fn lsof_fd_args(pid: i32) -> Vec<String> {
    vec![
        "-a".into(),
        "-p".into(),
        pid.to_string(),
        "-d".into(),
        "1,2".into(),
        "-Fn".into(),
    ]
}

/// 解析 `lsof -Fpn` 输出：`p<pid>` 行给当前 pid，`n<addr>` 行给监听地址。
/// 端口按 pid 聚合，排序去重。跳过 `#` 行和空行。
pub fn parse_lsof_ports(text: &str) -> BTreeMap<i32, Vec<u16>> {
    let mut map: BTreeMap<i32, Vec<u16>> = BTreeMap::new();
    let mut current_pid = 0i32;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(rest) = line.strip_prefix('p') {
            current_pid = rest.parse().unwrap_or(0);
        } else if let Some(addr) = line.strip_prefix('n') {
            if current_pid > 0 {
                if let Some(port) = listen_port(addr) {
                    let ports = map.entry(current_pid).or_default();
                    if !ports.contains(&port) {
                        ports.push(port);
                    }
                }
            }
        }
        // f 行只给 fd 号，聚合端口用不上，跳过。
    }
    for ports in map.values_mut() {
        ports.sort_unstable();
    }
    map
}

/// 监听地址里的端口：`*:7000`、`127.0.0.1:5432`、`[::1]:5432` 都取末段数字。
/// 不是「地址:数字」形状的行（异常数据）返回 None。
fn listen_port(addr: &str) -> Option<u16> {
    if let Some(close) = addr.rfind(']') {
        // IPv6：[::1]:5432
        return addr[close..].strip_prefix("]:")?.parse().ok();
    }
    addr.rsplit_once(':')?.1.parse().ok()
}

/// 解析 `lsof -a -p <pid> -d 1,2 -Fn` 输出为标准输出的去处。
/// fd 1（stdout）优先，fd 1 没有 n 行时退 fd 2，两者都没有 ⇒ Unknown。
pub fn parse_lsof_fd(text: &str) -> OutputTarget {
    let mut fd_targets: BTreeMap<i32, OutputTarget> = BTreeMap::new();
    let mut current_fd: Option<i32> = None;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(rest) = line.strip_prefix('f') {
            current_fd = rest.parse().ok();
        } else if let Some(value) = line.strip_prefix('n') {
            if let Some(fd) = current_fd {
                fd_targets.insert(fd, fd_target(value));
            }
        }
        // p 行（pid）对单目标解析没用，跳过。
    }
    fd_targets
        .get(&1)
        .or_else(|| fd_targets.get(&2))
        .cloned()
        .unwrap_or(OutputTarget::Unknown)
}

/// n 行的值到目标类型：`->0x…`（pipe/socket 指针）⇒ 管道；`/dev/ttys*` ⇒
/// 终端；其余路径（含 /dev/null）⇒ 文件；空值 ⇒ 拿不到（对端已关的管道
/// lsof 给不出名字，不能当空路径文件——Task 16 的守护进程崩溃测试里，
/// 孤儿服务的输出管道正是这种）。
fn fd_target(value: &str) -> OutputTarget {
    if value.starts_with("->") {
        OutputTarget::Pipe
    } else if value.starts_with("/dev/ttys") {
        OutputTarget::Tty
    } else if value.is_empty() {
        OutputTarget::Unknown
    } else {
        OutputTarget::File(PathBuf::from(value))
    }
}
