//! 孤儿判定（定稿 R-7）：会话类启动者的锚点进程不在了，服务就是孤儿。

use crate::launcher::{Attribution, SESSION_LAUNCHERS};
use crate::model::ProcTable;

/// 判断一个判定结果是不是孤儿：启动者属于会话类（Codex、ZCode、ClaudeCode、
/// Idea、VsCode、Terminal），并且锚点进程已经不在——pid 没了，或 pid 还在但
/// 启动时间对不上（pid 被复用）。System、Docker、Unknown 永不是孤儿；
/// 锚点缺失（None）的也不是：没有可核对的进程就不动它。
pub fn is_orphan(procs: &ProcTable, attr: &Attribution) -> bool {
    if !SESSION_LAUNCHERS.contains(&attr.launcher) {
        return false;
    }
    let Some((pid, start_secs)) = attr.anchor else {
        return false;
    };
    match procs.get(pid) {
        // 锚点 pid 没了。
        None => true,
        // pid 还在但启动时间变了：原来的进程已退出，pid 被复用。
        Some(current) => current.start_secs != start_secs,
    }
}
