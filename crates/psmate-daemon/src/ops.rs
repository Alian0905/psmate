//! 控制操作（Task 14）：停止观察到的进程、回收孤儿。
//!
//! 停止的铁律是 R-10：**发信号前重新核对身份**。pid 会被系统复用，请求里的
//! (pid, start_secs) 和当前进程表对不上就绝不动手（哪怕只差一秒）——测试
//! `stop_rechecks_identity` 钉死这条。信号对整个进程组发（组长是托管的子
//! 进程或观察到的服务进程本身，孙进程一起走）。
//!
//! 孤儿回收（定稿 R-7）按行的托管标记分两条路：托管的走
//! [`Supervisor::terminate`]（它自己有完整的 R-10 流程和状态表维护），
//! 观察到的走 [`stop_observed`]。`freed_bytes` 只算真正停掉的行。

use std::io;
use std::time::{Duration, Instant};

use psmate_core::model::ProcTable;
use psmate_proto::types::{ApiError, CleanupReport, ErrorCode, ServiceState, Warning};
use psmate_proto::Snapshot;

use crate::supervisor::{process_is_gone, Supervisor};

/// SIGKILL 之后等进程消失的上限（SIGKILL 必死，正常远快于这个值）。
const KILL_REAP_WAIT: Duration = Duration::from_secs(3);

/// 等进程退出时的轮询间隔。
const POLL_INTERVAL: Duration = Duration::from_millis(100);

/// 对进程组发信号的方式。生产用 [`RealSignal`]（`kill(-pgid)`），
/// 测试注入假件记录调用。
pub trait Signal: Send + Sync {
    /// 对进程组发 SIGTERM。
    fn term(&self, pgid: i32) -> io::Result<()>;
    /// 对进程组发 SIGKILL。
    fn kill(&self, pgid: i32) -> io::Result<()>;
}

/// 真实信号：`kill(-pgid, sig)`（负 pid 对整组）。组长死了组员还在时信号
/// 依然送达；组不存在（ESRCH）忽略——那正是我们要的结果。
pub struct RealSignal;

impl Signal for RealSignal {
    fn term(&self, pgid: i32) -> io::Result<()> {
        send_group_signal(pgid, libc::SIGTERM);
        Ok(())
    }

    fn kill(&self, pgid: i32) -> io::Result<()> {
        send_group_signal(pgid, libc::SIGKILL);
        Ok(())
    }
}

/// 停止观察到的进程的结果。`NotFound` 表示身份核对没过或表里找不到——
/// 绝不是「停失败了」，是不该动手。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stopped {
    /// SIGTERM 之后在宽限期内退出。
    Terminated,
    /// 宽限期没退，SIGKILL 收场。
    Killed,
    /// 进程表里找不到这个 (pid, start_secs)，没发任何信号。
    NotFound,
}

/// 停一个观察到的进程（R-10）：
///
/// 1. 重核身份：`table` 里 pid 存在且 `start_secs` 相等，不等（含 pid 已被
///    复用给别的进程）⇒ [`Stopped::NotFound`]，**绝不发信号**；
/// 2. TERM 整组，`grace` 内轮询真实身份等退出；
/// 3. 没退 ⇒ KILL 整组，再等 ⇒ [`Stopped::Killed`]。
pub async fn stop_observed(
    table: &ProcTable,
    pid: i32,
    start_secs: u64,
    sig: &dyn Signal,
    grace: Duration,
) -> Result<Stopped, ApiError> {
    // 一、重核身份（R-10）。请求里的 start_secs 来自快照行，表里是最近一轮
    // 采样的真实值；两次采样之间进程退了、pid 复用，这里就对不上。
    let pgid = match table.get(pid) {
        Some(proc_) if proc_.start_secs == start_secs => proc_.pgid,
        _ => {
            tracing::info!(pid, start_secs, "停止前身份核对未通过，不动手");
            return Ok(Stopped::NotFound);
        }
    };

    // 二、TERM 整组。
    sig.term(pgid)
        .map_err(|err| internal(format!("发 SIGTERM 失败：{err}")))?;
    tracing::info!(pid, pgid, "已向观察到的进程组发送 SIGTERM");

    // 三、grace 内轮询：start_secs 变了说明 pid 被复用（原进程已退），
    // 读不到说明进程没了——两种都算退出。
    if wait_gone(pid, start_secs, grace).await {
        return Ok(Stopped::Terminated);
    }

    // 四、升级 KILL。
    tracing::warn!(pid, pgid, "宽限期满未退，升级 SIGKILL 整组");
    sig.kill(pgid)
        .map_err(|err| internal(format!("发 SIGKILL 失败：{err}")))?;
    if wait_gone(pid, start_secs, KILL_REAP_WAIT).await {
        return Ok(Stopped::Killed);
    }
    Err(internal(
        "SIGKILL 之后进程仍未退出（internal）。稍后重试或反馈给维护者。".to_string(),
    ))
}

/// 孤儿回收（定稿 R-7）：把快照里挂着孤儿告警的活行逐个停掉。
/// 托管的走 [`Supervisor::terminate`]（同键多实例停的是最新实例），
/// 其余走 [`stop_observed`]（停止前重核身份）。`freed_bytes` 只算停掉的。
pub async fn cleanup_orphans(
    snapshot: &Snapshot,
    table: &ProcTable,
    sup: &Supervisor,
    sig: &dyn Signal,
    grace: Duration,
) -> Result<CleanupReport, ApiError> {
    let mut stopped = 0usize;
    let mut freed_bytes = 0u64;
    for row in &snapshot.services {
        // 孤儿告警是回收的唯一依据；停止行（已停/异常退出）没有活进程可停。
        if !row.warnings.iter().any(|w| matches!(w, Warning::Orphan)) {
            continue;
        }
        if matches!(row.state, ServiceState::Stopped | ServiceState::Failed) {
            continue;
        }
        let Some(pid) = row.pid else {
            continue; // 容器行等没有 pid 的孤儿无从谈起
        };
        if row.managed {
            // 托管的孤儿：Supervisor 自带 R-10（只停自己 spawn 的）。行 id
            // 可能带 `-2` 后缀（同键多实例），先按 pid 定位到具体运行实例
            // 再停——直接按键 terminate 只会停到最新的那个，较老的实例
            // 收不回（终审 Important #1）。定位不到运行条目（如 daemon
            // 重启后未重挂）再退回按键/观察路径。
            let run_id = sup
                .run_id_by_pid(pid)
                .or_else(|| sup.resolve_display(&row.id));
            let outcome = match run_id {
                Some(run_id) => sup.terminate_run_id(&run_id).await.map(|_| ()),
                None => sup.terminate(&row.id).await,
            };
            match outcome {
                Ok(()) => {
                    stopped += 1;
                    freed_bytes += row.mem_bytes;
                }
                Err(err) => {
                    // 快照滞后（行还在但 Supervisor 表里没了）时是 NotFound，
                    // 跳过即可；其余错误继续回收下一家，不一刀切中断。
                    tracing::warn!(id = %row.id, error = %err, "回收托管的孤儿失败，跳过");
                }
            }
        } else {
            // 观察到的孤儿：started_at_ms 就是 start_secs * 1000（观察行）。
            let start_secs = (row.started_at_ms.max(0) as u64) / 1000;
            match stop_observed(table, pid, start_secs, sig, grace).await? {
                Stopped::NotFound => {} // 已经不在了，不算停掉
                Stopped::Terminated | Stopped::Killed => {
                    stopped += 1;
                    freed_bytes += row.mem_bytes;
                }
            }
        }
    }
    Ok(CleanupReport {
        stopped,
        freed_bytes,
    })
}

/// 轮询等进程退出：[`process_is_gone`]（身份对不上 / 已退 / 僵尸）连续
/// 三次都成立才算退——exec 或内核态的瞬间 proc_pidinfo 可能一次读空，
/// 只看一次会把还活着的进程误判成已停。
async fn wait_gone(pid: i32, start_secs: u64, limit: Duration) -> bool {
    let deadline = Instant::now() + limit;
    let mut miss_streak = 0u32;
    loop {
        if process_is_gone(pid, start_secs) {
            miss_streak += 1;
            if miss_streak >= 3 {
                return true;
            }
        } else {
            miss_streak = 0;
        }
        if Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(POLL_INTERVAL).await;
    }
}

/// 对进程组发信号（负 pid）。组长退了组 id 依然有效（组员还在就送得到）；
/// 组不存在（ESRCH）忽略。绝不按正 pid 兜底单杀：组长死后 pid 可能被系统
/// 复用，发给陌生人就是误伤。
fn send_group_signal(pgid: i32, sig: i32) {
    unsafe {
        let _ = libc::kill(-pgid, sig);
    }
}

/// 构造 Internal 错误。
fn internal(message: String) -> ApiError {
    ApiError {
        code: ErrorCode::Internal,
        message,
    }
}
