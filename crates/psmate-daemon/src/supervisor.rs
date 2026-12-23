//! 托管子进程（Task 13）：`psmate run` 的落地。每个托管命令一个独立进程组
//! （`process_group(0)`，孙进程一起管，教训见 ADR-0002 决策三），标准输入
//! 接空，stdout/stderr 各一条按行读取任务：每行先 `level_of` 判级别、进
//! [`LogStore`]，再发给 [`OutputSink`]（Task 14 的连接层广播给 Watch 客户端，
//! sink 失败不影响存储）。停止按 R-10：SIGTERM 整组，5 秒没退 SIGKILL 整组。
//!
//! **同步 daemon 怎么和 tokio 共存**（Task 10 的 accept 循环保持同步不动，
//! Task 14 一并接线）：
//! - Supervisor 内部持有一个独立的多线程 tokio Runtime（worker 2 个），只
//!   用来跑读取任务这类后台工作；spawn/terminate/wait_exit 是 async fn，
//!   在测试里直接 await，同步世界用 `supervisor.runtime().block_on` 驱动。
//! - 状态表是一把同步 [`Mutex`]：锁内只有指针操作和 Map 增删，`get`/`all`
//!   这样的只读查询不进 runtime，同步代码随便调。
//! - 子进程身份（pid、启动秒数）用 `proc_pidinfo` 读真实值，和采集侧
//!   （sysinfo）同一时钟域，Task 14 停止前重新核对身份用的就是它。
//! - Drop 对登记的全部进程组 SIGKILL 并 `waitpid` 收尸，不依赖 runtime。

use std::collections::{BTreeMap, HashMap};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use psmate_core::classify::strip_version_suffix;
use psmate_core::hints::level_of;
use psmate_core::key::service_key;
use psmate_core::launcher::Attribution;
use psmate_proto::types::{ApiError, ErrorCode, LogLine, Stream};
use psmate_proto::wire::MAX_LINE_BYTES;
use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};
use tokio::process::Child;
use tokio::sync::Mutex as AsyncMutex;

use crate::engine::ManagedRun;
use crate::logs::LogStore;

/// R-10 的宽限：SIGTERM 之后等 5 秒，没退再 SIGKILL。
const TERMINATE_GRACE: Duration = Duration::from_secs(5);

/// SIGKILL 之后等进程消失的上限（收尸轮询用，正常远快于这个值）。
const KILL_REAP_WAIT: Duration = Duration::from_secs(3);

/// terminate 之后等退出感知（watch_exit）完成收尾的上限：进程死后它的
/// Child::wait 立刻返回，正常毫秒级；2 秒是防卡兜底。
const EXIT_REAP_WAIT: Duration = Duration::from_secs(2);

/// terminate 轮询（进程消失、退出感知收尾）的间隔。
const EXIT_REAP_POLL: Duration = Duration::from_millis(50);

/// 托管启动的规格：完整命令行、工作目录、子进程环境（`env_clear` 之后只注入
/// 这些）和服务名（None 时按 [`spec_name`] 从命令行推）。
///
/// `launcher` 是归属（谁让 psmate 起的它），Task 14 的 Run 请求用连接方
/// pid 做 `attribute` 填进来；Start/Restart 没有这个信息，给 None。
/// Attribution 没有 Clone/Debug，所以本结构不派生（照抄 [`ManagedRun`]
/// 的处理）。
pub struct RunSpec {
    /// 完整命令行，argv[0] 是程序。
    pub argv: Vec<String>,
    /// 工作目录。
    pub cwd: PathBuf,
    /// 子进程的全部环境变量（来源过滤是调用方的责任）。
    pub env: BTreeMap<String, String>,
    /// 服务名；None 时从命令行推。
    pub name: Option<String>,
    /// 托管服务自己的归属；None 时 Engine 用进程归属兜底。
    pub launcher: Option<Attribution>,
}

/// 托管子进程输出行的出口。Task 14 的连接层实现它把行包成 `Event::Output`
/// 广播给 Watch 客户端；测试用通道收。实现必须容忍高频调用且不能阻塞
/// （发送失败静默忽略）。
pub trait OutputSink: Send + Sync {
    fn line(&self, key: &str, stream: Stream, text: &str);
}

/// 状态表里的一条运行。key 是内部运行 id（`服务键#序号`），服务键本身在
/// `run.key` 里——同键多实例（定稿 R-9「2 个实例」）各占一条，`get`/`all`
/// 返回其中最新的。
struct RunEntry {
    seq: u64,
    run: ManagedRun,
    child: Arc<AsyncMutex<Child>>,
}

struct SupInner {
    /// 状态表：运行 id → 条目。
    runs: BTreeMap<String, RunEntry>,
    /// 运行 id 序号，递增。
    next_seq: u64,
    /// 最近的退出记录：服务键 → (归一化退出码, 退出时刻 ms)。显式停止和
    /// 自然退出（退出感知）都会写，消费方是 [`Supervisor::last_exit`] 和
    /// Task 14 写回 state 的路径。
    exits: HashMap<String, (i32, i64)>,
}

/// 自然退出的回调：key 是服务键，code 是归一化退出码。退出感知的后台
/// wait 任务在删完活行、写完 exits 之后调用；Task 14 用它把退出写回
/// state 的 ManagedSpec 并推 Done 事件。回调在 tokio 后台线程上跑，
/// 实现里不许阻塞、不许 panic。
type ExitHook = Arc<dyn Fn(&str, i32) + Send + Sync>;

/// 托管子进程的监督者。
pub struct Supervisor {
    /// 内部多线程 runtime：跑输出读取任务和退出等待。Option 是为了 Drop 里
    /// 能拿走它做 `shutdown_background`——直接 drop Runtime 在 async 上下文
    /// 里会 panic（tokio 禁止在不能阻塞的地方等 worker 收摊）。
    rt: Option<tokio::runtime::Runtime>,
    /// 输出落盘（每个键一份有界日志）。
    logs: Arc<LogStore>,
    /// 状态表。Arc 是给退出感知的后台 wait 任务用的：它比 `&self` 活得长
    /// （runtime 的任务），需要能独立访问状态表。
    inner: Arc<Mutex<SupInner>>,
    /// 自然退出回调（Task 14 注册；None 时不通知，但 exits/删行照做）。
    hook: Mutex<Option<ExitHook>>,
}

impl Supervisor {
    /// 建监督者：内部多线程 runtime（worker 2 个足够——每托管进程两条读取
    /// 任务，大多数时间阻塞在管道上不占 CPU）。
    pub fn new(logs: Arc<LogStore>) -> Supervisor {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("tokio runtime 建不起来");
        Supervisor {
            rt: Some(rt),
            logs,
            inner: Arc::new(Mutex::new(SupInner {
                runs: BTreeMap::new(),
                next_seq: 0,
                exits: HashMap::new(),
            })),
            hook: Mutex::new(None),
        }
    }

    /// 注册自然退出回调（在 spawn 之前调用）。见 [`ExitHook`]。
    pub fn set_exit_hook(&self, hook: ExitHook) {
        *self
            .hook
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(hook);
    }

    /// 内部 runtime 的句柄：同步世界（Task 14 的 daemon）用它 block_on
    /// 驱动 async 接口。
    pub fn runtime(&self) -> &tokio::runtime::Runtime {
        self.rt.as_ref().expect("runtime 只在 Drop 里才被取走")
    }

    /// 托管启动。新进程组（组长即子进程），stdin 接空，stdout/stderr 各起
    /// 一个按行读取任务。起来失败（命令不存在、目录不存在）⇒
    /// `Err(SpawnFailed)`，状态表不留行。键冲突不拒绝：同键多实例共存
    /// （定稿 R-9「2 个实例」），`get` 返回最新。
    pub async fn spawn(
        &self,
        spec: RunSpec,
        sink: Arc<dyn OutputSink>,
    ) -> Result<ManagedRun, ApiError> {
        if spec.argv.is_empty() {
            return Err(ApiError {
                code: ErrorCode::SpawnFailed,
                message:
                    "命令为空（spawn_failed）。请给出要启动的命令，例如 psmate run -- npm run dev。"
                        .to_string(),
            });
        }
        let name = spec.name.clone().unwrap_or_else(|| spec_name(&spec.argv));
        // 键里的 cwd 用规范化路径（与采集侧对齐）；起进程仍用原样 cwd。
        let cwd_for_key = std::fs::canonicalize(&spec.cwd).unwrap_or_else(|_| spec.cwd.clone());
        let key = service_key(&cwd_for_key, &name);

        let mut cmd = tokio::process::Command::new(&spec.argv[0]);
        cmd.args(&spec.argv[1..]).current_dir(&spec.cwd).env_clear();
        for (name, value) in &spec.env {
            cmd.env(name, value);
        }
        cmd.stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .process_group(0);

        let mut child = match cmd.spawn() {
            Ok(child) => child,
            Err(err) => {
                tracing::warn!(command = %spec.argv[0], error = %err, "托管进程启动失败");
                return Err(ApiError {
                    code: ErrorCode::SpawnFailed,
                    message: format!(
                        "命令没能启动（spawn_failed）：{err}。检查命令是否存在、路径是否正确，再重试。"
                    ),
                });
            }
        };

        let pid = child.id().expect("刚 spawn 的子进程一定有 pid") as i32;
        // process_group(0)：子进程自己当组长，组 id 就是它的 pid。
        let pgid = pid;
        let start_secs = process_start_secs(pid).unwrap_or_else(now_secs);
        let started_at_ms = now_ms();

        let stdout = child.stdout.take().expect("stdout 已声明 piped");
        let stderr = child.stderr.take().expect("stderr 已声明 piped");
        let child = Arc::new(AsyncMutex::new(child));

        self.spawn_reader(&key, stdout, Stream::Stdout, Arc::clone(&sink));
        self.spawn_reader(&key, stderr, Stream::Stderr, sink);

        let run = ManagedRun {
            key: key.clone(),
            pid,
            start_secs,
            pgid,
            started_at_ms,
            // Task 14 的 Run 用连接方 pid 补归属。Attribution 没有 Clone，
            // 按字段复制（同 engine.rs 的 clone_attr）。
            launcher: spec.launcher.as_ref().map(|attr| Attribution {
                launcher: attr.launcher,
                anchor: attr.anchor,
            }),
            log_tail: Vec::new(), // Task 14 从 LogStore.tail 接线
        };

        let seq = {
            let mut inner = self.lock();
            inner.next_seq += 1;
            let seq = inner.next_seq;
            let run_id = format!("{key}#{seq}");
            inner.runs.insert(
                run_id.clone(),
                RunEntry {
                    seq,
                    run: run.clone(),
                    child: Arc::clone(&child),
                },
            );
            // 新实例一开始没有「上次退出」可查：清掉同键上一轮的退出记录。
            // 不清的话，Task 15 CLI run 的 ExitStatus 轮询兜底会在第一次
            // 轮询就拿到上一轮的码误判退出（同键复跑场景，审查端到端复现）。
            inner.exits.remove(&key);
            seq
        };
        let run_id = format!("{key}#{seq}");

        // 退出感知（Task 13 审查 Must-do）：装后台 wait。子进程自然退出
        // （客户端断开、命令自己跑完）也能写 exits、删活行、触发回调。
        // 收尾互斥靠 runs 表：后台任务和 terminate 的兜底路径都按「条件式
        // remove 成功」判定归自己收尾（写 exits + 调 hook），后到方 remove
        // 得 None 就什么都不做。terminate 本身不碰 child 锁（Task 14 复审
        // 修的死锁），wait_exit 排在后台 wait 之后是它的本义（等到退出）。
        self.watch_exit(run_id, key.clone(), child);

        tracing::info!(key = %key, pid, pgid, "托管进程已启动");
        Ok(run)
    }

    /// 服务键对应的最新活行。
    pub fn get(&self, key: &str) -> Option<ManagedRun> {
        let inner = self.lock();
        latest_by_key(&inner.runs, key).map(|(_, entry)| entry.run.clone())
    }

    /// 当前全部活行：每个运行实例一条（同键多实例各占一条，不折叠——
    /// Task 16 起快照要能同时列出同键的两个实例并挂 Duplicate），同键按
    /// 启动时间升序、不同键按服务键排序。
    pub fn all(&self) -> Vec<ManagedRun> {
        let inner = self.lock();
        let mut runs: Vec<&RunEntry> = inner.runs.values().collect();
        runs.sort_by_key(|entry| (entry.run.key.clone(), entry.run.started_at_ms, entry.seq));
        runs.into_iter().map(|entry| entry.run.clone()).collect()
    }

    /// 全部活行连同运行 id（`键#序号`）：managed_provider 组 map 用，
    /// map 键必须是运行 id——按服务键做键会把同键多实例折叠掉。
    pub fn all_runs(&self) -> Vec<(String, ManagedRun)> {
        let inner = self.lock();
        inner
            .runs
            .iter()
            .map(|(run_id, entry)| (run_id.clone(), entry.run.clone()))
            .collect()
    }

    /// 把对外的显示 id 解析成运行表条目 id（`键#序号`）。裸键 ⇒ 最新实例
    /// （原行为）；`键-N`（N≥2）⇒ 活行里启动第 N 早的那个实例（engine 的
    /// 编号规则：活行在前、启动早在前，第 N 行是 `<键>-N`）。解析不到
    ///（没有活实例、后缀越界）返回 None，调用方走观察路径。
    ///
    /// 注意 engine 的编号把停止行也算进位次，这里只看活行：同键既有停止行
    /// 又有多个活行时显示位次会和这里的序位差一——这类组合以 `psmate ls`
    /// 的实际 id 为准，不做兜底。
    pub fn resolve_display(&self, display_id: &str) -> Option<String> {
        let inner = self.lock();
        if let Some((base, suffix)) = display_id.rsplit_once('-') {
            if let Ok(n) = suffix.parse::<usize>() {
                if n >= 2 && !base.is_empty() {
                    let mut runs: Vec<(&String, &RunEntry)> = inner
                        .runs
                        .iter()
                        .filter(|(_, entry)| entry.run.key == base)
                        .collect();
                    runs.sort_by_key(|(_, entry)| (entry.run.started_at_ms, entry.seq));
                    let index = n.checked_sub(1)?;
                    return runs
                        .into_iter()
                        .nth(index)
                        .map(|(run_id, _)| run_id.clone());
                }
            }
        }
        latest_by_key(&inner.runs, display_id).map(|(run_id, _)| run_id.clone())
    }

    /// 按子进程 pid 找它对应的运行 id（`键#序号`）。孤儿回收按 pid 精确
    /// 定位实例——显示 id 会被 engine 的编号规则影响，pid 是唯一不歧义
    /// 的锚（终审 Important #1）。
    pub fn run_id_by_pid(&self, pid: i32) -> Option<String> {
        let inner = self.lock();
        inner
            .runs
            .iter()
            .find(|(_, entry)| entry.run.pid == pid)
            .map(|(run_id, _)| run_id.clone())
    }

    /// 停止（R-10）：SIGTERM 整组（含孙进程），5 秒没退 SIGKILL 整组；返回前
    /// 等到进程退出并把它从状态表移除。找不到键 ⇒ `NotFound`。
    ///
    /// **不碰 child 的锁**：退出感知的后台任务（[`Self::watch_exit`])在
    /// child 的 tokio Mutex 锁内 `wait()`，占着整段进程生命周期；tokio 的
    /// Mutex 公平排队，terminate 若去 `lock().await` 会排到它后面——子进程
    /// 不理睬 SIGTERM 时那个 wait 永不返回，宽限根本开始不了。所以这里用
    /// 和 stop_observed 同款的轮询语义：发信号 → 轮询进程消失 → 升级
    /// KILL → 有限等待 watch_exit 收尾（写 exits、删行、hook），等不到再
    /// 兜底自己收尾。
    pub async fn terminate(&self, key: &str) -> Result<(), ApiError> {
        let run_id = {
            let inner = self.lock();
            latest_by_key(&inner.runs, key).map(|(run_id, _)| run_id.clone())
        };
        let Some(run_id) = run_id else {
            return Err(ApiError::new(ErrorCode::NotFound));
        };
        self.terminate_run_id(&run_id).await
    }

    /// 按运行 id（`键#序号`，[`Self::resolve_display`] 的产物）停一个具体
    /// 实例。语义同 [`Self::terminate`]：SIGTERM 整组 → 宽限 → SIGKILL，
    /// 等退出感知收尾。找不到这个运行 id ⇒ `NotFound`。
    pub async fn terminate_run_id(&self, run_id: &str) -> Result<(), ApiError> {
        let target = {
            let inner = self.lock();
            inner.runs.get(run_id).map(|entry| {
                (
                    entry.run.key.clone(),
                    entry.run.pgid,
                    entry.run.pid,
                    entry.run.start_secs,
                )
            })
        };
        let Some((key, pgid, pid, start_secs)) = target else {
            return Err(ApiError::new(ErrorCode::NotFound));
        };

        send_group_signal(pgid, libc::SIGTERM);
        tracing::info!(key, pid, pgid, "已向进程组发送 SIGTERM");

        let mut killed = false;
        if !wait_process_gone(pid, start_secs, TERMINATE_GRACE).await {
            tracing::warn!(
                key,
                pid,
                pgid,
                "宽限 {} 秒未退，SIGKILL 整组",
                TERMINATE_GRACE.as_secs()
            );
            killed = true;
            send_group_signal(pgid, libc::SIGKILL);
            // SIGKILL 必死；给个宽裕上限防住理论上的卡死。
            if !wait_process_gone(pid, start_secs, KILL_REAP_WAIT).await {
                return Err(ApiError {
                    code: ErrorCode::Internal,
                    message: "SIGKILL 之后进程仍未退出（internal）。稍后重试或反馈给维护者。"
                        .to_string(),
                });
            }
        }

        // 收尾优先让给 watch_exit：它拿着 child 锁做 Child::wait，进程死后
        // 立刻返回（毫秒级），exits、删行、hook 一条龙走既有路径，退出码
        // 是 wait 拿到的真实值。有限轮询 runs 表等它；等不到才兜底。
        let deadline = Instant::now() + EXIT_REAP_WAIT;
        loop {
            if !self.lock().runs.contains_key(run_id) {
                return Ok(());
            }
            if Instant::now() >= deadline {
                break;
            }
            tokio::time::sleep(EXIT_REAP_POLL).await;
        }
        // 兜底：watch_exit 没能在时限内收尾（罕见）。自己删行、记归一化
        // 退出码（拿不到 Child::wait 的真实值，按死于哪个信号记）、调 hook
        //（若 watch_exit 随后才到，它的 remove 会是 None，不会重复记）。
        let code = if killed {
            128 + libc::SIGKILL
        } else {
            128 + libc::SIGTERM
        };
        tracing::warn!(
            key,
            run_id,
            code,
            "退出感知 {} 秒内没完成收尾，terminate 兜底",
            EXIT_REAP_WAIT.as_secs()
        );
        let handled = {
            let mut inner = self.lock();
            if inner.runs.remove(run_id).is_some() {
                inner.exits.insert(key.clone(), (code, now_ms()));
                true
            } else {
                false
            }
        };
        if handled {
            let hook = self
                .hook
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clone();
            if let Some(hook) = hook {
                hook(&key, code);
            }
        }
        Ok(())
    }

    /// 等进程退出，返回归一化退出码（被信号杀的记 128 + 信号号）。同时把
    /// 活行从状态表移除、记入 exits。键没有活行时返回最近的退出记录，
    /// 从来没见过返回 -1（不是 normalize_exit 的可能值）。
    pub async fn wait_exit(&self, key: &str) -> i32 {
        let target = {
            let inner = self.lock();
            latest_by_key(&inner.runs, key)
                .map(|(run_id, entry)| (run_id.clone(), Arc::clone(&entry.child)))
        };
        let Some((run_id, child)) = target else {
            return self.recorded_exit(key);
        };

        let mut guard = child.lock().await;
        let status = match guard.wait().await {
            Ok(status) => status,
            Err(err) => {
                tracing::error!(key, error = %err, "等待托管进程退出失败");
                return self.recorded_exit(key);
            }
        };
        drop(guard);

        let code = normalize_exit(&status);
        {
            let mut inner = self.lock();
            inner.runs.remove(&run_id);
            inner.exits.insert(key.to_string(), (code, now_ms()));
        }
        code
    }

    /// 这个键最近一次退出的记录：(归一化退出码, 退出时刻 ms)。显式停止和
    /// 自然退出（退出感知）都写这里；从来没有过返回 None。
    pub fn last_exit(&self, key: &str) -> Option<(i32, i64)> {
        self.lock().exits.get(key).copied()
    }

    /// 退出感知：起后台任务 wait 子进程（Task 13 审查 Must-do）。持有
    /// child 锁等退出（wait_exit 排在后面是它的本义；terminate 不走这条
    /// 锁，见其函数注释）；wait 到之后按「条件式 remove 成功」收尾
    /// （写 exits、删活行、触发回调），remove 得 None 说明显式路径已处理。
    fn watch_exit(&self, run_id: String, key: String, child: Arc<AsyncMutex<Child>>) {
        let inner = Arc::clone(&self.inner);
        let hook = self
            .hook
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        self.runtime().handle().spawn(async move {
            let mut guard = child.lock().await;
            let status = match guard.wait().await {
                Ok(status) => status,
                Err(err) => {
                    tracing::warn!(key, error = %err, "退出感知等待托管进程失败（显式路径可兜底）");
                    return;
                }
            };
            drop(guard);
            let code = normalize_exit(&status);
            let handled = {
                let mut inner = lock_inner(&inner);
                if inner.runs.remove(&run_id).is_some() {
                    inner.exits.insert(key.clone(), (code, now_ms()));
                    true
                } else {
                    false // 显式 terminate/wait_exit 已收尾，这里不再重复
                }
            };
            if handled {
                tracing::info!(key, code, "托管进程自然退出（退出感知）");
                if let Some(hook) = hook {
                    hook(&key, code);
                }
            }
        });
    }

    /// exits 表里这个键最近的退出码；没有则 -1。
    fn recorded_exit(&self, key: &str) -> i32 {
        self.lock()
            .exits
            .get(key)
            .map(|(code, _)| *code)
            .unwrap_or(-1)
    }

    /// 起一条按行读取任务（内部 runtime）：每行 level_of 判级别 →
    /// LogStore.push（先存）→ sink.line（后发，失败不影响存储）。
    fn spawn_reader<R: AsyncRead + Unpin + Send + 'static>(
        &self,
        key: &str,
        pipe: R,
        stream: Stream,
        sink: Arc<dyn OutputSink>,
    ) {
        let store = Arc::clone(&self.logs);
        let key = key.to_string();
        self.runtime().handle().spawn(async move {
            let mut reader = BufReader::with_capacity(64 * 1024, pipe);
            while let Some(text) = read_line_capped(&mut reader, MAX_LINE_BYTES).await {
                let line = LogLine {
                    t_ms: now_ms(),
                    level: level_of(&text),
                    text: text.clone(),
                };
                // 先存后发：sink 出问题不影响存储。
                let _ = store.push(&key, line);
                sink.line(&key, stream, &text);
            }
        });
    }

    /// 锁被毒化时（锁内不 panic，防御性处理）直接取回内部数据。
    fn lock(&self) -> MutexGuard<'_, SupInner> {
        lock_inner(&self.inner)
    }
}

/// 锁 SupInner 的公共路径（Supervisor::lock 和退出感知任务都用）。
fn lock_inner(inner: &Mutex<SupInner>) -> MutexGuard<'_, SupInner> {
    match inner.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

impl Drop for Supervisor {
    /// 必杀：对登记的全部进程组 SIGKILL 并 waitpid 收尸。直接子进程必须
    /// wait 掉，不然测试进程里留僵尸，kill(pid,0) 会把僵尸当活进程。
    fn drop(&mut self) {
        // runtime 关闭挪到后台线程：shutdown_background 不阻塞当前线程，
        // async 上下文（#[tokio::test]）里 drop Supervisor 也不 panic。
        // 读取任务大多阻塞在管道上，进程组已杀，直接丢弃即可。
        // 这步必须在任何提前 return 之前——没有活进程时跳过它，Runtime
        // 会在 async 上下文里被同步 drop，直接 panic。
        if let Some(rt) = self.rt.take() {
            rt.shutdown_background();
        }
        let entries: Vec<(i32, i32)> = {
            let mut inner = self.lock();
            // BTreeMap 没有 drain，整表取走（Supervisor 释放后状态表为空）。
            std::mem::take(&mut inner.runs)
                .into_values()
                .map(|entry| (entry.run.pid, entry.run.pgid))
                .collect()
        };
        if entries.is_empty() {
            return;
        }
        tracing::info!(
            count = entries.len(),
            "Supervisor 释放：SIGKILL 全部托管进程组"
        );
        for (pid, pgid) in entries {
            send_group_signal(pgid, libc::SIGKILL);
            reap(pid);
        }
    }
}

/// 找服务键对应的最新条目。返回的 String 是 **BTreeMap 的键**（`键#序号`），
/// 调用方 terminate / wait_exit 用它做 `runs.remove`——别和服务键混了。
fn latest_by_key<'a>(
    runs: &'a BTreeMap<String, RunEntry>,
    key: &str,
) -> Option<(&'a String, &'a RunEntry)> {
    runs.iter()
        .filter(|(_, entry)| entry.run.key == key)
        .max_by_key(|(_, entry)| (entry.run.started_at_ms, entry.seq))
}

/// 轮询等主进程消失（含僵尸、pid 复用判定，与 ops::stop_observed 的
/// wait_gone 同口径）：`process_is_gone` 连续 3 次成立才算——exec 或内核
/// 态的瞬间 proc_pidinfo 可能一次读空，只看一次会把活进程误判成已退。
async fn wait_process_gone(pid: i32, start_secs: u64, limit: Duration) -> bool {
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
        tokio::time::sleep(EXIT_REAP_POLL).await;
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

/// 轮询 waitpid 收尸直接子进程；已经收过（ECHILD）直接返回。
fn reap(pid: i32) {
    let deadline = Instant::now() + KILL_REAP_WAIT;
    loop {
        let mut status: libc::c_int = 0;
        let rc = unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG) };
        if rc == pid {
            return;
        }
        if rc == -1 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ECHILD) {
            return;
        }
        if Instant::now() >= deadline {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// tokio 的 ExitStatus → 归一化退出码：被信号杀的记 128 + 信号号。
fn normalize_exit(status: &std::process::ExitStatus) -> i32 {
    psmate_core::hints::normalize_exit(status.code(), status.signal())
}

/// 子进程的真实启动时刻（秒），和采集侧 sysinfo 同一时钟域。macOS 用
/// proc_pidinfo；读不到（进程已退、刚 fork、内核态等）返回 None。
/// 退出感知的轮询和 Task 14 停止身份核对都用它。
#[cfg(target_os = "macos")]
pub fn process_start_secs(pid: i32) -> Option<u64> {
    unsafe {
        let mut info: libc::proc_bsdinfo = std::mem::zeroed();
        let got = libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTBSDINFO,
            0,
            &mut info as *mut _ as *mut libc::c_void,
            std::mem::size_of::<libc::proc_bsdinfo>() as i32,
        );
        if got as usize == std::mem::size_of::<libc::proc_bsdinfo>() && info.pbi_start_tvsec > 0 {
            Some(info.pbi_start_tvsec)
        } else {
            None
        }
    }
}

/// 非 macOS：没有 proc_pidinfo，读不到身份。
#[cfg(not(target_os = "macos"))]
pub fn process_start_secs(_pid: i32) -> Option<u64> {
    None
}

/// 进程是不是已经「不在了」：读不到身份（已退）、身份变了（pid 复用）
/// 或已成僵尸（父进程还没收尸，身份信息还在但进程已死）。Task 14 停止
/// 等待用——僵尸不判死的话，父进程收尸慢的进程会白等满宽限再升级 KILL，
/// 测试里更是一直等不到（测试进程自己不收尸）。
#[cfg(target_os = "macos")]
pub fn process_is_gone(pid: i32, start_secs: u64) -> bool {
    unsafe {
        let mut info: libc::proc_bsdinfo = std::mem::zeroed();
        let got = libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTBSDINFO,
            0,
            &mut info as *mut _ as *mut libc::c_void,
            std::mem::size_of::<libc::proc_bsdinfo>() as i32,
        );
        if got as usize != std::mem::size_of::<libc::proc_bsdinfo>() {
            return true; // 读不到：进程已退
        }
        if info.pbi_start_tvsec == 0 || info.pbi_start_tvsec != start_secs {
            return true; // 身份变了：pid 已复用
        }
        info.pbi_status == libc::SZOMB
    }
}

/// 非 macOS：没有 proc_pidinfo，判定不了，一律按「还在」处理。
#[cfg(not(target_os = "macos"))]
pub fn process_is_gone(_pid: i32, _start_secs: u64) -> bool {
    false
}

/// 当前时刻的 Unix 秒。
fn now_secs() -> u64 {
    u64::try_from(now_ms() / 1000).unwrap_or(0)
}

/// 当前时刻的 Unix 毫秒。
fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or_default()
}

/// 按行读，单行超过 `max` 字节就截断（丢弃超出部分），EOF 前的最后一行
/// （无换行）也返回，流关闭返回 None。不用 `lines()`：那遇到非 UTF-8 字节
/// 会报错终止整个读取；这里 lossy 转换，坏字节只影响那几行。
async fn read_line_capped<R: AsyncRead + Unpin>(
    reader: &mut BufReader<R>,
    max: usize,
) -> Option<String> {
    let mut buf: Vec<u8> = Vec::new();
    loop {
        let (consume, line_done) = {
            let chunk = match reader.fill_buf().await {
                Ok(chunk) => chunk,
                Err(_) => {
                    return finish_line(buf, false);
                }
            };
            if chunk.is_empty() {
                return finish_line(buf, false);
            }
            match chunk.iter().position(|&b| b == b'\n') {
                Some(pos) => {
                    append_capped(&mut buf, &chunk[..pos], max);
                    (pos + 1, true)
                }
                None => {
                    append_capped(&mut buf, chunk, max);
                    (chunk.len(), false)
                }
            }
        };
        reader.consume(consume);
        if line_done {
            return finish_line(buf, true);
        }
    }
}

/// 读到 EOF 时的收尾：还剩字节就算最后一行，空的算流关闭。
fn finish_line(buf: Vec<u8>, has_newline: bool) -> Option<String> {
    if buf.is_empty() && !has_newline {
        return None;
    }
    Some(String::from_utf8_lossy(&buf).into_owned())
}

/// 追加字节，超过 `max` 的部分丢弃（截断超长行，防一条大行撑爆内存）。
fn append_capped(buf: &mut Vec<u8>, take: &[u8], max: usize) {
    let room = max.saturating_sub(buf.len());
    if room > 0 {
        let end = room.min(take.len());
        buf.extend_from_slice(&take[..end]);
    }
}

/// 从托管命令推服务名（spec.name 缺省时的兜底键成分，和 Task 12 组装停行
/// 用的是同一份规则）：`-jar` 取 jar 名去版本段（去段规则用 core 的
/// `strip_version_suffix`，`ruoyi-admin-1.0.0.jar` ⇒ `ruoyi-admin`），否则
/// 取 argv[0] 的文件名去扩展名。
pub fn spec_name(argv: &[String]) -> String {
    if let Some(idx) = argv.iter().position(|arg| arg == "-jar") {
        if let Some(jar) = argv.get(idx + 1) {
            if let Some(stem) = Path::new(jar).file_stem().and_then(|name| name.to_str()) {
                let stripped = strip_version_suffix(stem);
                if !stripped.is_empty() {
                    return stripped.to_string();
                }
            }
        }
    }
    Path::new(argv.first().map(String::as_str).unwrap_or_default())
        .file_stem()
        .and_then(|name| name.to_str())
        .unwrap_or_default()
        .to_string()
}
