//! 状态文件的内存层（Task 14）：启动时 load 进内存，更新只改内存并标
//! dirty，后台线程每 [`FLUSH_INTERVAL`] 合并落盘一次；Shutdown 和空闲退出
//! 前由调用方显式 [`StateStore::flush`]（线程节流之外的双保险）。
//!
//! 只读模式：load 失败（版本过新、内容非法、读不出来）⇒ 文件一个字节不动，
//! 内存用默认 State 兜底查询，所有 update 返回
//! `UnsupportedStateVersion` 并带原因（测试
//! `daemon_readonly_when_state_unsupported` 钉死「文件字节没变」）。
//!
//! 写路径全程复用 core 的 `save`（临时文件 + rename 原子替换，0600）。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use psmate_core::state::{self, State, StateError};
use psmate_proto::types::{ApiError, ErrorCode};

/// 合并落盘的间隔：期间多次 update 攒一次写。
pub const FLUSH_INTERVAL: Duration = Duration::from_millis(500);

/// 打开状态文件的模式。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreMode {
    /// 正常读写。
    ReadWrite,
    /// 只读。带原因（版本过新、内容非法、读不出来），只读模式下所有
    /// update 被拒绝，文件一个字节不动。
    ReadOnly(String),
}

/// 锁里保护的内层。
struct Inner {
    state: State,
    /// 有没落盘的改动。
    dirty: bool,
    /// 只读原因；Some 即只读模式。
    readonly: Option<String>,
}

/// 状态存储。所有方法锁内只有指针操作，`flush` 在锁内做一次原子写
/// （毫秒级），量级无碍。
pub struct StateStore {
    path: PathBuf,
    inner: Arc<Mutex<Inner>>,
    /// 落盘线程的停止标志（Drop 置位，线程下一轮退出）。
    stop: Arc<AtomicBool>,
}

impl StateStore {
    /// 打开状态文件。load 失败不挡启动：State 用默认值、进只读模式，
    /// 原因随 [`StoreMode::ReadOnly`] 返回。
    pub fn open(path: PathBuf) -> (StateStore, StoreMode) {
        let (state, readonly) = match state::load(&path) {
            Ok(state) => (state, None),
            Err(err) => {
                tracing::warn!(error = %err, "state.json 打不开，进入只读模式");
                (State::default(), Some(err.to_string()))
            }
        };
        let store = StateStore {
            path: path.clone(),
            inner: Arc::new(Mutex::new(Inner {
                state,
                dirty: false,
                readonly: readonly.clone(),
            })),
            stop: Arc::new(AtomicBool::new(false)),
        };
        store.spawn_flusher();
        let mode = match readonly {
            Some(reason) => StoreMode::ReadOnly(reason),
            None => StoreMode::ReadWrite,
        };
        (store, mode)
    }

    /// 只读原因；正常读写模式返回 None。
    pub fn readonly_reason(&self) -> Option<String> {
        self.lock().readonly.clone()
    }

    /// 当前状态的快照（克隆）。
    pub fn get(&self) -> State {
        self.lock().state.clone()
    }

    /// 更新状态。只读模式返回 `UnsupportedStateVersion`（带原因）；
    /// 业务闭包报错原样转发且不标 dirty（调用方保证闭包不做半截修改）。
    pub fn update<R>(
        &self,
        f: impl FnOnce(&mut State) -> Result<R, ApiError>,
    ) -> Result<R, ApiError> {
        let mut guard = self.lock();
        if let Some(reason) = &guard.readonly {
            return Err(ApiError {
                code: ErrorCode::UnsupportedStateVersion,
                message: format!(
                    "state.json 处于只读模式（{reason}），这条改动没有生效。升级 PSMate 后再试；程序不会改动这个文件。"
                ),
            });
        }
        let result = f(&mut guard.state)?;
        guard.dirty = true;
        Ok(result)
    }

    /// 立即落盘（有 dirty 才写）。只读模式是 no-op。
    pub fn flush(&self) -> Result<(), StateError> {
        flush_inner(&self.path, &self.inner)
    }

    /// 起后台落盘线程：每 [`FLUSH_INTERVAL`] 检查一次 dirty，攒着的改动
    /// 合并写一次。Drop 置停止标志。
    fn spawn_flusher(&self) {
        let path = self.path.clone();
        let inner = Arc::clone(&self.inner);
        let stop = Arc::clone(&self.stop);
        let spawned = std::thread::Builder::new()
            .name("psmate-state-flush".to_string())
            .spawn(move || loop {
                std::thread::sleep(FLUSH_INTERVAL);
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                // 落盘失败（盘满、目录被删）：记日志，下轮重试；不影响内存状态。
                if let Err(err) = flush_inner(&path, &inner) {
                    tracing::warn!(error = %err, "state.json 落盘失败，{} 后重试", FLUSH_INTERVAL.as_millis());
                }
            });
        if let Err(err) = spawned {
            // 线程起不来（极端环境）：丢的只是合并落盘，Shutdown/空闲退出
            // 前的显式 flush 还在，别挡启动。
            tracing::warn!("状态落盘线程起不起来（{err}），改动只在 Shutdown/空闲退出时落盘");
        }
    }

    /// 锁被毒化时（锁内不 panic，防御性处理）直接取回内部数据。
    fn lock(&self) -> MutexGuard<'_, Inner> {
        match self.inner.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }
}

impl Drop for StateStore {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // 尽力把没落盘的写掉；只读模式 flush 是 no-op。
        let _ = flush_inner(&self.path, &self.inner);
    }
}

/// 落盘的核心（StateStore 和落盘线程共用）：锁内检查 → 原子写 → 清 dirty。
fn flush_inner(path: &Path, inner: &Mutex<Inner>) -> Result<(), StateError> {
    let mut guard = match inner.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };
    if guard.readonly.is_some() {
        return Ok(()); // 只读模式：文件一个字节不动
    }
    if !guard.dirty {
        return Ok(());
    }
    state::save(path, &guard.state)?;
    guard.dirty = false;
    Ok(())
}
