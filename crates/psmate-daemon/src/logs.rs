//! 有界日志存储（Task 13）：每个服务键一个内存环形缓冲（默认 1 MiB）加一个
//! 按大小轮转的文件（默认 5 MiB，保留 1 个旧文件 `.log.1`），全目录总量封顶
//! （默认 200 MiB，超了删最旧的 `.log.1`）。定稿第 7 节的日志预算按这里的
//! 三个参数生效。写盘失败只记录 [`PushOutcome::write_error`]，不 panic、
//! 不阻塞；单次 push 全程在锁内，只有一次 stat 加一次 write，远低于毫秒。
//!
//! 「自己的文件」的判定：日志目录里形如 `<16 位小写十六进制>.log` 或
//! `<16 位小写十六进制>.log.1` 的文件——托管服务键恰好是 16 位十六进制。
//! daemon 自己的 `daemon.log` 和目录里的其他文件都不匹配这个形状，总量
//! 清理和按天清理只会碰这一类文件。

use std::collections::{BTreeMap, VecDeque};
use std::ffi::OsStr;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::UNIX_EPOCH;

use psmate_proto::types::LogLine;

/// 一次 push 的结果：是否轮转、环形缓冲挤掉了几行、写盘失败的原因。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PushOutcome {
    /// 本次写入触发了轮转（当前文件换成了新文件）。
    pub rotated: bool,
    /// 为腾空间从环形缓冲挤掉的最老行数。
    pub dropped_from_ring: usize,
    /// 写盘失败的原因（盘满、目录只读等）。存储是尽力而为，
    /// 失败不影响内存环形缓冲，也不阻塞调用方。
    pub write_error: Option<String>,
}

/// 一个服务键的落盘与缓冲状态。
#[derive(Default)]
struct KeyState {
    /// 当前打开的 `.log` 句柄；None 表示下次 push 时重新打开。
    file: Option<File>,
    /// 当前文件已写的字节数（重开文件时用真实大小校正）。
    file_len: u64,
    /// 内存环形缓冲，队头最老。
    ring: VecDeque<LogLine>,
    /// 环形缓冲当前的字节数（按行的文本长度计）。
    ring_bytes: usize,
    /// 这个键累计从环形缓冲挤掉的行数（观测洪水用）。
    dropped_total: usize,
}

struct StoreInner {
    keys: BTreeMap<String, KeyState>,
    /// 目录里「自己的文件」的当前总字节数（增量维护，轮转后重扫校正）。
    total_bytes: u64,
}

/// 有界日志存储。锁内只有指针操作和一次顺序写，push 在毫秒以下。
pub struct LogStore {
    /// 日志目录（托管日志 `<键>.log` 都在这里）。
    dir: PathBuf,
    /// 单文件上限，超过就轮转。
    per_file: u64,
    /// 目录总量上限，超过删最旧的 `.log.1`。
    total_cap: u64,
    /// 每键环形缓冲的字节数上限。
    ring_cap: usize,
    inner: Mutex<StoreInner>,
}

impl LogStore {
    /// 建存储。目录尽力创建（只读卷上建不出来不挡构造，push 时逐次报
    /// write_error）；总量初值按目录里已有的自己的文件统计。
    pub fn new(dir: PathBuf, per_file: u64, total_cap: u64, ring: u64) -> LogStore {
        let _ = std::fs::create_dir_all(&dir);
        let total_bytes = dir_our_bytes(&dir);
        LogStore {
            dir,
            per_file,
            total_cap,
            ring_cap: ring as usize,
            inner: Mutex::new(StoreInner {
                keys: BTreeMap::new(),
                total_bytes,
            }),
        }
    }

    /// 收一行：先进环形缓冲（超预算丢最老），再落盘（超单文件上限轮转）。
    /// 全程同步、在锁内，失败只反映在返回值里。
    pub fn push(&self, key: &str, line: LogLine) -> PushOutcome {
        let mut inner = self.lock();
        let mut payload = line.text.clone().into_bytes();

        // 一、环形缓冲：先入队，超预算从头挤（至少保留最新一条——单独一条
        // 超长行允许临时超出预算，最长已被 Supervisor 截到 MAX_LINE_BYTES）。
        let mut dropped = 0usize;
        {
            let state = inner.keys.entry(key.to_string()).or_default();
            state.ring_bytes += line.text.len();
            state.ring.push_back(line);
            while state.ring_bytes > self.ring_cap && state.ring.len() > 1 {
                if let Some(old) = state.ring.pop_front() {
                    state.ring_bytes -= old.text.len();
                    dropped += 1;
                }
            }
            state.dropped_total += dropped;
        }

        // 二、落盘。payload 末尾补换行，一次 write 写完。
        payload.push(b'\n');
        let (rotated, write_error) = append_line(
            &mut inner,
            &self.dir,
            self.per_file,
            self.total_cap,
            key,
            &payload,
        );
        PushOutcome {
            rotated,
            dropped_from_ring: dropped,
            write_error,
        }
    }

    /// 内存环形缓冲里的最后 n 行，按时间正序（老在前）。
    pub fn tail(&self, key: &str, n: usize) -> Vec<LogLine> {
        let inner = self.lock();
        match inner.keys.get(key) {
            Some(state) => {
                let start = state.ring.len().saturating_sub(n);
                state.ring.iter().skip(start).cloned().collect()
            }
            None => Vec::new(),
        }
    }

    /// 这个键累计从环形缓冲挤掉的行数（洪水测试观测用）。
    pub fn drop_count(&self, key: &str) -> usize {
        self.lock()
            .keys
            .get(key)
            .map(|s| s.dropped_total)
            .unwrap_or(0)
    }

    /// 按天清理：只删「自己的」（16 位十六进制键命名）、修改时间早于
    /// `now_ms - days` 天的文件，返回删除数。删到某个键的当前 `.log`
    /// 时顺带清掉它的缓存句柄，下次 push 重新开文件。
    pub fn purge_older_than(&self, days: u32, now_ms: i64) -> usize {
        let mut inner = self.lock();
        let cutoff_ms = now_ms - i64::from(days) * 86_400_000;
        let mut victims: Vec<(PathBuf, String, u64)> = Vec::new();
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return 0;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(key) = path.file_name().and_then(our_file_key).map(str::to_string) else {
                continue;
            };
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            let mtime_ms = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as i64);
            if mtime_ms.is_none_or(|t| t >= cutoff_ms) {
                continue;
            }
            victims.push((path, key, meta.len()));
        }
        let mut removed = 0usize;
        for (path, key, len) in victims {
            if std::fs::remove_file(&path).is_err() {
                continue;
            }
            removed += 1;
            inner.total_bytes = inner.total_bytes.saturating_sub(len);
            // 删的是某个键的当前文件：清掉缓存句柄，下次 push 重建。
            if path.extension().and_then(OsStr::to_str) == Some("log") {
                if let Some(state) = inner.keys.get_mut(&key) {
                    state.file = None;
                    state.file_len = 0;
                }
            }
        }
        removed
    }

    /// 锁被毒化时（push 里不会 panic，防御性处理）直接取回内部数据。
    fn lock(&self) -> MutexGuard<'_, StoreInner> {
        match self.inner.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }
}

/// 落盘一行：确保句柄 → 需要时轮转 → 一次顺序写 → 总量封顶检查。
/// 返回（是否轮转，写失败原因）。
fn append_line(
    inner: &mut StoreInner,
    dir: &Path,
    per_file: u64,
    total_cap: u64,
    key: &str,
    payload: &[u8],
) -> (bool, Option<String>) {
    let log_path = dir.join(format!("{key}.log"));
    let need = payload.len() as u64;

    let state = inner.keys.entry(key.to_string()).or_default();

    // 一、确保句柄。重开的是已有文件时按真实大小校正计数。
    if state.file.is_none() {
        match open_log(&log_path) {
            Ok(file) => {
                state.file_len = std::fs::metadata(&log_path).map(|m| m.len()).unwrap_or(0);
                state.file = Some(file);
            }
            Err(err) => return (false, Some(format!("日志文件打不开：{err}"))),
        }
    }

    // 二、写不下就轮转：当前 .log rename 成 .log.1（覆盖上一个旧文件），
    // 再开新的 .log。rename 失败（比如旧文件没了）也不挡新文件。
    let mut rotated = false;
    if state.file_len + need > per_file {
        state.file = None;
        let rotated_path = dir.join(format!("{key}.log.1"));
        let _ = std::fs::rename(&log_path, &rotated_path);
        match open_log(&log_path) {
            Ok(file) => {
                state.file_len = 0;
                state.file = Some(file);
                rotated = true;
                // rename 和新文件都会改变目录构成，总量重扫校正一次。
                inner.total_bytes = dir_our_bytes(dir);
            }
            Err(err) => return (false, Some(format!("日志文件打不开：{err}"))),
        }
    }

    // 三、顺序写。失败丢句柄，下次 push 重试开文件；不更新计数。
    let file = state.file.as_mut().expect("上面刚确保句柄存在");
    match file.write_all(payload) {
        Ok(()) => {
            state.file_len += need;
            inner.total_bytes += need;
        }
        Err(err) => {
            state.file = None;
            state.file_len = 0;
            return (rotated, Some(format!("日志写入失败：{err}")));
        }
    }

    // 四、总量封顶：超了删最旧的 .log.1（只删自己的文件）。
    if inner.total_bytes > total_cap {
        enforce_total_cap(inner, dir, total_cap);
    }

    (rotated, None)
}

/// 总量超限时从最旧的 `.log.1` 删起，直到回到上限以内或没有可删的备份。
/// 只删「自己的文件」；当前打开的 `.log` 永不删。
fn enforce_total_cap(inner: &mut StoreInner, dir: &Path, total_cap: u64) {
    let mut backups: Vec<(PathBuf, i64, u64)> = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let is_backup = path.file_name().and_then(our_file_key).is_some()
            && path.extension().and_then(OsStr::to_str) == Some("1");
        if !is_backup {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let mtime_ms = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        backups.push((path, mtime_ms, meta.len()));
    }
    backups.sort_by_key(|(_, mtime, _)| *mtime);
    for (path, _, len) in backups {
        if inner.total_bytes <= total_cap {
            break;
        }
        if std::fs::remove_file(&path).is_ok() {
            inner.total_bytes = inner.total_bytes.saturating_sub(len);
        }
    }
}

/// 以追加模式打开日志文件（不存在则创建，0600）。
fn open_log(path: &Path) -> std::io::Result<File> {
    OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(path)
}

/// 文件名是不是 psmate 托管日志（`<16 位小写十六进制>.log` / `.log.1`），
/// 是则返回键本身。daemon.log、别的文件都不匹配。
fn our_file_key(name: &OsStr) -> Option<&str> {
    let name = name.to_str()?;
    let stem = name
        .strip_suffix(".log.1")
        .or_else(|| name.strip_suffix(".log"))?;
    if stem.len() == 16 && stem.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        Some(stem)
    } else {
        None
    }
}

/// 目录里「自己的文件」的总字节数。
fn dir_our_bytes(dir: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .filter(|entry| entry.path().file_name().and_then(our_file_key).is_some())
        .filter_map(|entry| entry.metadata().ok())
        .map(|meta| meta.len())
        .sum()
}
