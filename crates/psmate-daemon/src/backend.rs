//! 控制操作的落地（Task 14）：每个 [`Request`] 变体接上真实的实现——
//! 采样快照（List/Watch）、托管启停（Run/Stop/Start/Restart，Task 13 的
//! Supervisor）、日志（Logs，Task 13 的 LogStore）、孤儿回收（Task 14 的
//! ops）、元数据和设置（StateStore）、停机与空闲退出。
//!
//! 同步世界的接线约定（Task 10 的 accept 循环保持同步）：async 的操作
//! （spawn/terminate/stop_observed）用 Supervisor 内部 runtime `block_on`
//! 驱动；采样循环在独立线程跑，快照和进程表落在 [`Shared`] 槽里供各请求读。
//!
//! 隐私红线（全局约束）：Run 请求的完整环境变量只在内存里用于子进程，
//! 写进 state 的 `ManagedSpec.env` 必须先过白名单（[`filter_env`]；core
//! parse 时还有一道，双保险）。测试 `run_env_whitelist_persisted` 钉死。

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use psmate_core::model::ProcTable;
use psmate_core::state::ManagedSpec;
use psmate_proto::paths::PsmateHome;
use psmate_proto::types::{
    ApiError, ErrorCode, Group, Launcher, Level, LogLine, Service, Settings, Snapshot, Stream,
};
use psmate_proto::wire::{Event, GroupAction, Request, ResponseData};

use crate::collect::SysCollector;
use crate::engine::Engine;
use crate::logs::LogStore;
use crate::ops::{self, Signal, Stopped};
use crate::sampling::SamplingLoop;
use crate::server;
use crate::state_store::StateStore;
use crate::supervisor::{OutputSink, RunSpec, Supervisor};
use crate::{Backend, ConnCtx, EventSink};

/// 有 Watch（界面）连着时的采样间隔（定稿第 7 节）。
pub const WATCH_INTERVAL: Duration = Duration::from_secs(2);
/// 没有 Watch 时的采样间隔。
pub const IDLE_INTERVAL: Duration = Duration::from_secs(10);
/// 停止的宽限：SIGTERM 之后等 5 秒再 SIGKILL（定稿 R-10）。
pub const STOP_GRACE: Duration = Duration::from_secs(5);
/// 空闲退出的默认门槛：无 Watch/订阅连接、无托管进程、距最后一次请求满
/// 60 秒（定稿第 5 节守护进程生死；Task 16 的 daemon_exits_after_idle）。
/// 测试用 `PSMATE_IDLE_EXIT_SECONDS` 缩短，见 [`idle_exit_after`]。
pub const IDLE_EXIT_AFTER: Duration = Duration::from_secs(60);

/// 空闲退出的门槛。默认 60 秒（定稿第 7 节）；环境变量
/// `PSMATE_IDLE_EXIT_SECONDS` 可以覆盖——Task 16 的空闲退出测试等不起
/// 真 60 秒。值不是正整数就回默认。
pub fn idle_exit_after() -> Duration {
    match std::env::var("PSMATE_IDLE_EXIT_SECONDS")
        .ok()
        .and_then(|raw| raw.trim().parse::<u64>().ok())
        .filter(|secs| *secs > 0)
    {
        Some(secs) => Duration::from_secs(secs),
        None => IDLE_EXIT_AFTER,
    }
}

/// 保留清理巡检的默认间隔：按 `settings.log_retention_days` 清过期的
/// 托管日志（定稿第 7 节「日志保留」；终审 Important #2——设置存了但
/// 没有任何东西按它清理）。测试用 `PSMATE_RETENTION_SWEEP_SECONDS`
/// 缩短。
const RETENTION_SWEEP_INTERVAL: Duration = Duration::from_secs(3600);

/// 保留清理巡检的间隔。默认 1 小时；环境变量
/// `PSMATE_RETENTION_SWEEP_SECONDS` 可以覆盖（非正整数回默认）。
fn retention_sweep_interval() -> Duration {
    match std::env::var("PSMATE_RETENTION_SWEEP_SECONDS")
        .ok()
        .and_then(|raw| raw.trim().parse::<u64>().ok())
        .filter(|secs| *secs > 0)
    {
        Some(secs) => Duration::from_secs(secs),
        None => RETENTION_SWEEP_INTERVAL,
    }
}
/// 空闲检查的巡检间隔。
const IDLE_CHECK: Duration = Duration::from_secs(5);
/// Shutdown 应答写出去之后留的退出缓冲。
const SHUTDOWN_EXIT_DELAY: Duration = Duration::from_millis(200);
/// 托管行日志尾巴的行数（Engine 拿它跑端口被占提示）。
const LOG_TAIL_ROWS: usize = 50;
/// 首轮未完成时 List/Watch/Stop 等请求等它的上限：稳态一轮不到 1 秒，
/// 外部命令超时的最坏组合也在 3 秒内。
const FIRST_SAMPLE_WAIT: Duration = Duration::from_secs(3);

/// 最近一轮快照的槽位类型：采样线程写，各请求读。
type SnapshotSlot = Arc<Mutex<Option<Snapshot>>>;
/// 最近一轮进程表的槽位类型：SamplingLoop 每轮 tick 填（见 sampling.rs），
/// 停止身份核对和 Run 的归属判定读。
type TableSlot = Arc<Mutex<Option<ProcTable>>>;

/// 一个推送订阅：一条连接的出口（写泵）加上它订的内容。推送失败时顺手
/// 剔除只对「有推送可依赖」的订阅有效；空闲服务的日志跟随没有推送，
/// 必须靠连接结束时的 [`WatchRegistry::drop_connection`] 显式注销
/// （Task 17 重连场景 RSS 爬升的根因）。
struct SubEntry {
    pump: Arc<server::OutPump>,
    kind: SubKind,
}

enum SubKind {
    /// Watch：收快照、托管输出、退出事件。
    Watch,
    /// 日志跟随：只收该键的 Log / Done。
    LogsFollow { id: String },
}

/// Watch / 日志跟随的订阅注册表。
pub struct WatchRegistry {
    next_id: AtomicU64,
    subs: Mutex<HashMap<u64, SubEntry>>,
}

impl WatchRegistry {
    fn new() -> WatchRegistry {
        WatchRegistry {
            next_id: AtomicU64::new(1),
            subs: Mutex::new(HashMap::new()),
        }
    }

    /// 注册一个 Watch 订阅，返回订阅号。
    fn add_watch(&self, pump: Arc<server::OutPump>) -> u64 {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        self.lock().insert(
            id,
            SubEntry {
                pump,
                kind: SubKind::Watch,
            },
        );
        id
    }

    /// 注册一个日志跟随订阅。注销走 [`WatchRegistry::drop_connection`]。
    fn add_logs_follow(&self, pump: Arc<server::OutPump>, id: String) -> u64 {
        let token = self.next_id.fetch_add(1, Ordering::Relaxed);
        self.lock().insert(
            token,
            SubEntry {
                pump,
                kind: SubKind::LogsFollow { id },
            },
        );
        token
    }

    /// 广播给所有 Watch 订阅。跨连接推送绝不能阻塞广播方（采样线程、
    /// Supervisor 的读任务）：队列满就丢——快照下一轮（≤2 秒）补上，
    /// 输出/日志丢弃并计数，连续丢超阈值的客户端由写泵主动断开。
    fn broadcast(&self, ev: &Event) {
        let line = match encode_line(ev) {
            Some(line) => line,
            None => return,
        };
        let droppable = !matches!(ev, Event::Snapshot(_));
        let mut subs = self.lock();
        subs.retain(|_, entry| match entry.kind {
            SubKind::Watch => {
                entry.pump.push_broadcast(line.clone(), droppable);
                !entry.pump.is_disconnected()
            }
            SubKind::LogsFollow { .. } => true,
        });
    }

    /// 推一批日志给跟随该键的订阅。
    fn push_log_lines(&self, key: &str, lines: &[LogLine]) {
        if lines.is_empty() {
            return;
        }
        self.push_filtered(
            key,
            &Event::Log {
                id: key.to_string(),
                lines: lines.to_vec(),
            },
        );
    }

    /// 通知跟随该键的订阅：流程结束（托管进程退出）。
    ///
    /// **已知限制（同键多实例按键粒度）**：Done 事件、退出码记录和这里
    /// 的通知都按服务键，不区分实例。同键两个实例 A、B 都有 CLI run 在等
    /// 时，A 先退场会触发键级的 Done（B 的 CLI 也收得到）和 exits 写入；
    /// B 的 CLI 靠 200 毫秒的 ExitStatus 轮询兜底分辨「自己这轮还没退」，
    /// 最终仍按 B 的真实退出码退出，但期间会收到一次早到的 Done。按实例
    /// 区分事件要改协议（事件带实例序号），本版不改行为，仅在此记录。
    fn push_done(&self, key: &str) {
        self.push_filtered(
            key,
            &Event::Done {
                id: key.to_string(),
            },
        );
    }

    /// 把事件推给跟随该键的订阅，队列已断的顺手剔除。
    fn push_filtered(&self, key: &str, ev: &Event) {
        let line = match encode_line(ev) {
            Some(line) => line,
            None => return,
        };
        let mut subs = self.lock();
        subs.retain(|_, entry| match &entry.kind {
            SubKind::LogsFollow { id } if id == key => {
                entry.pump.push_broadcast(line.clone(), true);
                !entry.pump.is_disconnected()
            }
            _ => true,
        });
    }

    /// 当前订阅数（Watch + 日志跟随），空闲退出判断用。
    fn subscriber_count(&self) -> usize {
        self.lock().len()
    }

    /// 连接结束：注销这条连接（按写泵身份判定）名下的全部订阅。空闲服务
    /// 的日志跟随没有推送失败可依赖，漏了就泄漏。
    fn drop_connection(&self, pump: &Arc<server::OutPump>) {
        let mut subs = self.lock();
        let before = subs.len();
        subs.retain(|_, entry| !Arc::ptr_eq(&entry.pump, pump));
        let removed = before - subs.len();
        if removed > 0 {
            tracing::debug!(removed, "连接已断开，注销其名下订阅");
        }
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<u64, SubEntry>> {
        match self.subs.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }
}

/// 事件编码成一行；失败（协议类型的 bug）记日志返回 None。
fn encode_line(ev: &Event) -> Option<String> {
    match psmate_proto::wire::encode(ev) {
        Ok(line) => Some(line),
        Err(err) => {
            tracing::error!("事件编码失败（协议类型 bug）：{err}");
            None
        }
    }
}

/// 托管输出行的出口：Supervisor 每读一行回调一次。Watch 连接收
/// `Event::Output`，日志跟随的连接收 `Event::Log`（存储在 Supervisor 里
/// 已经做完，这里只管推送）。
struct ManagedSink {
    registry: Arc<WatchRegistry>,
}

impl OutputSink for ManagedSink {
    fn line(&self, key: &str, stream: Stream, text: &str) {
        self.registry.broadcast(&Event::Output {
            id: key.to_string(),
            stream,
            text: text.to_string(),
        });
        let line = LogLine {
            t_ms: now_ms(),
            level: psmate_core::hints::level_of(text),
            text: text.to_string(),
        };
        self.registry.push_log_lines(key, &[line]);
    }
}

/// 控制操作的后端：组装见 [`assemble`]。
pub struct OpsBackend {
    sup: Arc<Supervisor>,
    logs: Arc<LogStore>,
    store: Arc<StateStore>,
    snapshot_slot: SnapshotSlot,
    table_slot: TableSlot,
    registry: Arc<WatchRegistry>,
    last_request: Mutex<Instant>,
    sig: Arc<dyn Signal>,
}

impl OpsBackend {
    /// 空闲退出巡检线程：无订阅连接、无托管进程、距最后一次请求满
    /// [`IDLE_EXIT_AFTER`] ⇒ flush + 退出。
    fn spawn_idle_watcher(self: &Arc<Self>) {
        let backend = Arc::clone(self);
        let spawned = std::thread::Builder::new()
            .name("psmate-idle".to_string())
            .spawn(move || loop {
                std::thread::sleep(IDLE_CHECK);
                let idle_after = idle_exit_after();
                let idle = backend.registry.subscriber_count() == 0
                    && backend.sup.all().is_empty()
                    && backend.lock_last_request().elapsed() > idle_after;
                if idle {
                    tracing::info!(
                        "无客户端连接、无托管进程，空闲满 {} 秒，守护进程退出",
                        idle_after.as_secs()
                    );
                    let _ = backend.store.flush();
                    std::process::exit(0);
                }
            });
        if let Err(err) = spawned {
            tracing::warn!("空闲巡检线程起不来（{err}），守护进程不会自动退出");
        }
    }

    /// 保留清理巡检线程：按 `settings.log_retention_days` 清过期的托管
    /// 日志（定稿第 7 节「日志保留 7 天」的落地；终审 Important #2——
    /// 此前设置存了但没有任何东西按它清理）。清理只碰 LogStore 自己
    /// 命名的文件，外部日志不动。
    fn spawn_retention_sweeper(self: &Arc<Self>) {
        let backend = Arc::clone(self);
        let spawned = std::thread::Builder::new()
            .name("psmate-retention".to_string())
            .spawn(move || loop {
                std::thread::sleep(retention_sweep_interval());
                let days = backend.store.get().settings.log_retention_days;
                let now_ms = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_millis() as i64)
                    .unwrap_or_default();
                let removed = backend.logs.purge_older_than(days, now_ms);
                if removed > 0 {
                    tracing::info!(removed, days, "已按保留天数清理过期托管日志");
                }
            });
        if let Err(err) = spawned {
            tracing::warn!("保留清理巡检线程起不来（{err}），过期日志只能等总量上限触发清理");
        }
    }

    fn lock_last_request(&self) -> MutexGuard<'_, Instant> {
        match self.last_request.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }

    fn handle_inner(
        &self,
        req: Request,
        ctx: ConnCtx,
        out: &mut dyn EventSink,
    ) -> Result<ResponseData, ApiError> {
        match req {
            Request::List => self.list(),
            Request::Watch => self.watch(ctx, out),
            Request::Stop { id } => self.stop(&id),
            Request::Start { id } => self.start(&id),
            Request::Restart { id } => self.restart(&id),
            Request::Run {
                argv,
                cwd,
                env,
                name,
            } => self.run(argv, cwd, env, name, ctx.peer_pid),
            Request::Logs { id, tail, follow } => self.logs_req(&id, tail, follow, ctx),
            Request::ExitStatus { id } => self.exit_status(&id),
            Request::CleanupOrphans => self.cleanup_orphans(),
            Request::SetMeta {
                id,
                name,
                category,
                group_id,
            } => self.set_meta(&id, name, category, group_id),
            Request::Ignore { id, ignored } => self.ignore(&id, ignored),
            Request::Groups { action } => self.groups(action),
            Request::GetSettings => Ok(ResponseData::Settings(self.store.get().settings)),
            Request::SetSettings { settings } => self.set_settings(settings),
            Request::Shutdown { stop_services } => self.shutdown(stop_services),
        }
    }

    fn list(&self) -> Result<ResponseData, ApiError> {
        match self.wait_snapshot(FIRST_SAMPLE_WAIT) {
            Some(snap) => Ok(ResponseData::Snapshot(Box::new(snap))),
            None => Err(internal(
                "首轮采样迟迟未完成（internal），稍后再试".to_string(),
            )),
        }
    }

    /// Watch：先把当前快照推出去（不然界面要等下一轮），再注册后续推送。
    fn watch(&self, ctx: ConnCtx, out: &mut dyn EventSink) -> Result<ResponseData, ApiError> {
        if let Some(snap) = self.wait_snapshot(FIRST_SAMPLE_WAIT) {
            out.emit(Event::Snapshot(Box::new(snap)))
                .map_err(|err| internal(format!("推送快照失败：{err}")))?;
        }
        if let Some(pump) = ctx.events {
            self.registry.add_watch(pump);
        }
        Ok(ResponseData::Done)
    }

    /// 等当前快照（首轮在采样线程里跑；稳态一轮不到 1 秒，3 秒上限兜住
    /// 外部命令超时的最坏情况）。
    fn wait_snapshot(&self, limit: Duration) -> Option<Snapshot> {
        let deadline = Instant::now() + limit;
        loop {
            if let Some(snap) = self.snapshot() {
                return Some(snap);
            }
            if Instant::now() >= deadline {
                return None;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn wait_table(&self, limit: Duration) -> Option<ProcTable> {
        let deadline = Instant::now() + limit;
        loop {
            if let Some(table) = self.table_snapshot() {
                return Some(table);
            }
            if Instant::now() >= deadline {
                return None;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn stop(&self, id: &str) -> Result<ResponseData, ApiError> {
        // 托管的走 Supervisor（R-10 全套：只停自己 spawn 的那棵进程树）。
        // 裸键停最新实例；`键-2` 这类多实例后缀 id 先在 Supervisor 的运行
        // 表里按 engine 的编号规则定位对应实例——不能走观察路径：那边的
        // start_secs 是从快照毫秒推的，秒边界上会错位误 NotFound（Task 15
        // 台账 Deferred ④）。解析不到（不是托管或实例已退）再走观察路径。
        if let Some(run_id) = self.sup.resolve_display(id) {
            return self
                .sup
                .runtime()
                .block_on(self.sup.terminate_run_id(&run_id))
                .map(|_| ResponseData::Done);
        }
        // 观察到的：从快照行拿身份，stop_observed 停止前再重核一次。
        let row = self.row_by_id(id)?;
        // Docker 容器的停止是计划③ Task 5 的事（docker stop + 容器身份
        // 核对），本任务先按 NotManaged 拒绝。
        if row.launcher == Launcher::Docker {
            return Err(ApiError {
                code: ErrorCode::NotManaged,
                message: "Docker 容器暂不能从这里停止（not_managed）。先用 docker stop 停它，PSMate 的容器接管在后续版本提供。".to_string(),
            });
        }
        let pid = row.pid.ok_or_else(|| ApiError::new(ErrorCode::NotFound))?;
        let start_secs = (row.started_at_ms.max(0) as u64) / 1000;
        let table = self
            .wait_table(FIRST_SAMPLE_WAIT)
            .ok_or_else(|| internal("进程表迟迟未就绪（internal），稍后再试".to_string()))?;
        match self.sup.runtime().block_on(ops::stop_observed(
            &table,
            pid,
            start_secs,
            self.sig.as_ref(),
            STOP_GRACE,
        ))? {
            Stopped::NotFound => Err(ApiError::new(ErrorCode::NotFound)),
            Stopped::Terminated | Stopped::Killed => Ok(ResponseData::Done),
        }
    }

    fn start(&self, id: &str) -> Result<ResponseData, ApiError> {
        let spec = self.managed_spec(id)?;
        if self.sup.get(id).is_some() {
            return Err(ApiError {
                code: ErrorCode::InvalidArgument,
                message: format!(
                    "这个服务已经在跑（invalid_argument）。要重启请用 psmate restart {id}。"
                ),
            });
        }
        self.launch(spec, None)?;
        Ok(ResponseData::Done)
    }

    fn restart(&self, id: &str) -> Result<ResponseData, ApiError> {
        // 先查 ManagedSpec 再动进程：NotManaged 的绝不能先停人家的进程。
        let spec = self.managed_spec(id)?;
        // 先确认不在跑：在跑就停掉旧实例（重启语义），停完再按原规格起。
        if self.sup.get(id).is_some() {
            self.sup.runtime().block_on(self.sup.terminate(id))?;
        }
        self.launch(spec, None)?;
        Ok(ResponseData::Done)
    }

    /// 托管的启动规格；state 里没有 ⇒ NotManaged（IDE 或终端直接启动的，
    /// 拿不到完整启动环境，重启出来的不是原来那个服务）。
    fn managed_spec(&self, id: &str) -> Result<ManagedSpec, ApiError> {
        self.store
            .get()
            .services
            .get(id)
            .and_then(|meta| meta.managed.clone())
            .ok_or_else(|| ApiError {
                code: ErrorCode::NotManaged,
                message: "这个服务不是 psmate 启动的（not_managed）。IDE 或终端直接启动的，拿不到完整启动环境，重启只对 psmate run 启动过的服务开放。".to_string(),
            })
    }

    /// 按 ManagedSpec 托管启动（Start/Restart）。ManagedSpec.env 只有白名单
    /// 键——这正是重启必须托管过的原因：完整环境只存在当初 Run 的那一次。
    /// 服务键由 spawn 按 argv/cwd 重算（name 走 spec_name 推导），托管过的
    /// 同规格服务得到同一个键。
    ///
    /// **已知限制（Run(name=Some) 的重启键漂移）**：ManagedSpec 是 core 接口、
    /// 没有 name 字段，Start/Restart 只能按 argv/cwd 重推服务名。因此
    /// `psmate run --name foo -- sleep 30`（键按 foo 算）重启时会得到按
    /// sleep 算的**另一个键**，影响面有三：
    /// 1. 列表里旧 foo 键的条目（改名、分组等元数据挂在旧键上）不再对应
    ///    新实例，按旧键看不到新进程；
    /// 2. state.services 里旧键的 ManagedSpec 残留（last_pid 等过期），
    ///    新键下另起一份；
    /// 3. 连续 Restart 的第二个请求按旧键查活行——新实例在新键下，旧键
    ///    已无活行可停，会**直接再 spawn 一份**，同键实例累积（R-9 场景）。
    ///
    /// name=None（CLI 默认）不受影响：argv 决定键，同规格同键。
    fn launch(&self, spec: ManagedSpec, name: Option<String>) -> Result<(), ApiError> {
        let run_spec = RunSpec {
            argv: spec.argv.clone(),
            cwd: spec.cwd.clone(),
            env: spec.env.clone(),
            name,
            launcher: None,
        };
        let sink = Arc::new(ManagedSink {
            registry: Arc::clone(&self.registry),
        });
        let run = self
            .sup
            .runtime()
            .block_on(self.sup.spawn(run_spec, sink))?;
        // ManagedSpec.env 本来就只有白名单键，再过一道是幂等的。
        let env_for_state = filter_env(&spec.env);
        self.record_spawn(&run, spec.argv, spec.cwd, env_for_state, None);
        Ok(())
    }

    /// 托管启动（Run）。完整环境只在内存里用于子进程；落盘前过白名单。
    /// 归属用连接方 pid 判定：谁让 psmate 起的它。
    fn run(
        &self,
        argv: Vec<String>,
        cwd: std::path::PathBuf,
        env: BTreeMap<String, String>,
        name: Option<String>,
        peer_pid: Option<i32>,
    ) -> Result<ResponseData, ApiError> {
        // 归属拿不到就 None（首轮未完成、连接方进程不在表里），显示兜底。
        let launcher = peer_pid.and_then(|pid| {
            let table = self.table_snapshot()?;
            let proc_ = table.get(pid)?;
            Some(psmate_core::launcher::attribute(&table, proc_))
        });
        // 隐私红线：喂给子进程的是完整环境（内存里用），落盘的先过白名单。
        let env_for_state = filter_env(&env);
        let run_spec = RunSpec {
            argv: argv.clone(),
            cwd: cwd.clone(),
            env,
            name: name.clone(),
            launcher,
        };
        let sink = Arc::new(ManagedSink {
            registry: Arc::clone(&self.registry),
        });
        let run = self
            .sup
            .runtime()
            .block_on(self.sup.spawn(run_spec, sink))?;
        self.record_spawn(&run, argv, cwd, env_for_state, name);
        Ok(ResponseData::ManagedId { id: run.key })
    }

    /// spawn 成功后的共同收尾：ManagedSpec 写进 state（last_exit 清零——
    /// 新启动让旧的退出记录过期）+ `--name` 写进 meta.name（R-4：托管行的
    /// 名字用 `--name` 指定的那个，下一轮 ingest 的 apply_meta 生效；没有
    /// 这个，快照行显示的是进程推导名，和 run 命令里给的名字对不上）+
    /// 日志第一行启动标记。进程已经起来了，state 写不进去（只读模式）只
    /// 记日志不回滚。
    fn record_spawn(
        &self,
        run: &crate::engine::ManagedRun,
        argv: Vec<String>,
        cwd: std::path::PathBuf,
        env: BTreeMap<String, String>,
        name: Option<String>,
    ) {
        if let Err(err) = self.store.update(|state| {
            let meta = state.services.entry(run.key.clone()).or_default();
            meta.managed = Some(ManagedSpec {
                argv: argv.clone(),
                cwd,
                env,
                last_pid: Some(run.pid),
                last_start_secs: Some(run.start_secs),
                last_exit: None,
                last_stopped_at_ms: None,
            });
            if let Some(name) = name {
                meta.name = Some(name);
            }
            Ok(())
        }) {
            tracing::warn!(key = %run.key, error = %err, "ManagedSpec 写不进状态文件（进程已在跑）");
        }
        let line = LogLine {
            t_ms: now_ms(),
            level: Level::Info,
            text: format!("$ psmate run -- {}", argv.join(" ")),
        };
        let _ = self.logs.push(&run.key, line.clone());
        self.registry.push_log_lines(&run.key, &[line]);
    }

    fn logs_req(
        &self,
        id: &str,
        tail: u32,
        follow: bool,
        ctx: ConnCtx,
    ) -> Result<ResponseData, ApiError> {
        let lines = self.logs.tail(id, tail as usize);
        if follow {
            if let Some(pump) = ctx.events {
                self.registry.add_logs_follow(pump, id.to_string());
            }
        }
        Ok(ResponseData::LogLines { lines })
    }

    /// 托管服务的退出码（ExitStatus，Task 15 的 CLI run 用）：读 Supervisor
    /// 的退出记录；还没有记录（进程没退、键没见过）回 -1，即 wait_exit 的
    ///「从来没见过」语义，CLI 侧映射成操作失败。
    ///
    /// **已知限制（同键多实例按键粒度）**：exits 表和 Done 事件都按服务键，
    /// 不分实例。同键 A、B 都有 CLI run 在等时，A 先退场会写 exits[key] 并
    /// 广播键级的 Done——B 的 CLI 收到的 Done 的 id 相同，会当成自己的结束，
    /// 问 ExitStatus 拿到的是 A 的退出码，按 A 的码提前退出。要按实例区分
    /// 得改协议（Done/ExitStatus 带实例序号、exits 按运行 id 记），本版
    /// 不改行为，仅在此记录（Task 15 台账 Deferred ②）。
    fn exit_status(&self, id: &str) -> Result<ResponseData, ApiError> {
        let code = self.sup.last_exit(id).map(|(code, _)| code).unwrap_or(-1);
        Ok(ResponseData::ExitCode { code })
    }

    fn cleanup_orphans(&self) -> Result<ResponseData, ApiError> {
        let snapshot = self
            .wait_snapshot(FIRST_SAMPLE_WAIT)
            .ok_or_else(|| internal("首轮采样迟迟未完成（internal），稍后再试".to_string()))?;
        let table = self
            .wait_table(FIRST_SAMPLE_WAIT)
            .ok_or_else(|| internal("进程表迟迟未就绪（internal），稍后再试".to_string()))?;
        let report = self.sup.runtime().block_on(ops::cleanup_orphans(
            &snapshot,
            &table,
            &self.sup,
            self.sig.as_ref(),
            STOP_GRACE,
        ))?;
        Ok(ResponseData::Cleanup(report))
    }

    fn set_meta(
        &self,
        id: &str,
        name: Option<String>,
        category: Option<psmate_proto::Category>,
        group_id: Option<String>,
    ) -> Result<ResponseData, ApiError> {
        self.store.update(|state| {
            let meta = state.services.entry(id.to_string()).or_default();
            if name.is_some() {
                meta.name = name;
            }
            if category.is_some() {
                meta.category = category;
            }
            if group_id.is_some() {
                meta.group_id = group_id;
            }
            Ok(())
        })?;
        Ok(ResponseData::Done)
    }

    fn ignore(&self, id: &str, ignored: bool) -> Result<ResponseData, ApiError> {
        self.store.update(|state| {
            state.services.entry(id.to_string()).or_default().ignored = ignored;
            Ok(())
        })?;
        Ok(ResponseData::Done)
    }

    fn groups(&self, action: GroupAction) -> Result<ResponseData, ApiError> {
        self.store.update(|state| match action {
            GroupAction::Create { name } => {
                let id = new_group_id();
                state.groups.push(Group { id, name });
                Ok(())
            }
            GroupAction::Rename { id, name } => {
                match state.groups.iter_mut().find(|g| g.id == id) {
                    Some(group) => {
                        group.name = name;
                        Ok(())
                    }
                    None => Err(ApiError::new(ErrorCode::NotFound)),
                }
            }
            GroupAction::Delete { id } => {
                let before = state.groups.len();
                state.groups.retain(|g| g.id != id);
                if state.groups.len() == before {
                    return Err(ApiError::new(ErrorCode::NotFound));
                }
                // 服务里的引用一起清掉（测试 delete_group_clears_it_on_services）。
                for meta in state.services.values_mut() {
                    if meta.group_id.as_deref() == Some(id.as_str()) {
                        meta.group_id = None;
                    }
                }
                Ok(())
            }
        })?;
        let groups = self.store.get().groups;
        Ok(ResponseData::Groups { groups })
    }

    fn set_settings(&self, settings: Settings) -> Result<ResponseData, ApiError> {
        // 双保险：core 的 parse 在 load 时也拦（3/7/14/30），写入前先拦一次，
        // 错误码按协议给 InvalidArgument（core 报的是 StateError::Invalid）。
        const ALLOWED: [u32; 4] = [3, 7, 14, 30];
        if !ALLOWED.contains(&settings.log_retention_days) {
            return Err(ApiError {
                code: ErrorCode::InvalidArgument,
                message: format!(
                    "日志保留天数只能是 3、7、14、30（invalid_argument），现在是 {}。",
                    settings.log_retention_days
                ),
            });
        }
        self.store.update(|state| {
            state.settings = settings;
            Ok(())
        })?;
        Ok(ResponseData::Done)
    }

    fn shutdown(&self, stop_services: bool) -> Result<ResponseData, ApiError> {
        if stop_services {
            let keys: Vec<String> = self.sup.all().iter().map(|r| r.key.clone()).collect();
            for key in keys {
                if let Err(err) = self.sup.runtime().block_on(self.sup.terminate(&key)) {
                    tracing::warn!(key, error = %err, "停机时停止托管服务失败");
                }
            }
        }
        let _ = self.store.flush();
        // 优雅退出（socket 清理、线程收摊、Signal 处理）Task 16 打磨；这里
        // 延迟一点退出，让 Shutdown 的应答先写出去。
        std::thread::spawn(|| {
            std::thread::sleep(SHUTDOWN_EXIT_DELAY);
            tracing::info!("收到 Shutdown，守护进程退出");
            std::process::exit(0);
        });
        Ok(ResponseData::Done)
    }

    // ---- 共用的小工具 ----

    fn snapshot(&self) -> Option<Snapshot> {
        self.snapshot_slot
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    fn table_snapshot(&self) -> Option<ProcTable> {
        self.table_slot
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    /// 快照里 id 对应的行（id 已含多实例编号，直接等值匹配）。
    fn row_by_id(&self, id: &str) -> Result<Service, ApiError> {
        self.wait_snapshot(FIRST_SAMPLE_WAIT)
            .ok_or_else(|| internal("首轮采样迟迟未完成（internal），稍后再试".to_string()))?
            .services
            .into_iter()
            .find(|row| row.id == id)
            .ok_or_else(|| ApiError::new(ErrorCode::NotFound))
    }
}

impl Backend for OpsBackend {
    fn handle(
        &self,
        req: Request,
        ctx: ConnCtx,
        out: &mut dyn EventSink,
    ) -> Result<ResponseData, ApiError> {
        *self.lock_last_request() = Instant::now();
        self.handle_inner(req, ctx, out)
    }

    fn connection_closed(&self, ctx: ConnCtx) {
        if let Some(pump) = ctx.events {
            self.registry.drop_connection(&pump);
        }
    }
}

/// env 白名单过滤（隐私红线）：落盘的 `ManagedSpec.env` 只保留全局约束
/// 白名单里的键。core 的 parse 在 load 时还有一道，这里是写入口的第一道。
fn filter_env(env: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    env.iter()
        .filter(|(key, _)| psmate_core::state::ENV_WHITELIST.contains(&key.as_str()))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

/// 新分组的 id：时间纳秒的十六进制，进程内不重复。
fn new_group_id() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    format!("g{nanos:x}")
}

/// 构造 Internal 错误。
fn internal(message: String) -> ApiError {
    ApiError {
        code: ErrorCode::Internal,
        message,
    }
}

/// 当前时刻的 Unix 毫秒。
fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or_default()
}

/// 组装真后端（main.rs 的 build_backend 调用）：状态、日志、监督者、采样
/// 循环（首轮同步跑完再起后台线程）、退出感知 hook、空闲巡检。detach 模式
/// 下本函数在 fork 之后才被调（fork 只复制调用线程，线程必须在 fork 后起）。
pub fn assemble(home: &PsmateHome) -> Arc<OpsBackend> {
    let (store, mode) = StateStore::open(home.state_file());
    if let crate::state_store::StoreMode::ReadOnly(reason) = &mode {
        tracing::warn!("状态文件只读：{reason}");
    }
    let store = Arc::new(store);
    let logs = Arc::new(LogStore::new(
        home.logs_dir(),
        5 << 20,   // 日志单文件 5 MiB（定稿第 7 节）
        200 << 20, // 日志总量 200 MiB
        1 << 20,   // 每服务内存环形 1 MiB
    ));
    let sup = Arc::new(Supervisor::new(Arc::clone(&logs)));
    let snapshot_slot: SnapshotSlot = Arc::new(Mutex::new(None));
    let table_slot: TableSlot = Arc::new(Mutex::new(None));
    let registry = Arc::new(WatchRegistry::new());
    let backend = Arc::new(OpsBackend {
        sup: Arc::clone(&sup),
        logs: Arc::clone(&logs),
        store: Arc::clone(&store),
        snapshot_slot: Arc::clone(&snapshot_slot),
        table_slot: Arc::clone(&table_slot),
        registry: Arc::clone(&registry),
        last_request: Mutex::new(Instant::now()),
        sig: Arc::new(ops::RealSignal),
    });

    // 退出感知（Task 13 审查 Must-do）：托管进程自然退出时把退出码和时刻
    // 写回 ManagedSpec、通知日志跟随的连接。停止/异常行不用专门通知
    // Engine——活行已删、state 已更新，下一轮 ingest 自然走 stopped_row。
    sup.set_exit_hook({
        let registry = Arc::clone(&registry);
        let store = Arc::clone(&store);
        Arc::new(move |key: &str, code: i32| {
            let _ = store.update(|state| {
                if let Some(spec) = state
                    .services
                    .get_mut(key)
                    .and_then(|meta| meta.managed.as_mut())
                {
                    spec.last_exit = Some(code);
                    spec.last_stopped_at_ms = Some(now_ms());
                }
                Ok(())
            });
            registry.push_done(key);
        })
    });

    // 采样循环：首轮同步跑（serve 开始前快照和进程表就绪），再起后台线程。
    // 间隔策略：「有 Watch 连着 2 秒，否则 10 秒」（定稿第 7 节）。
    let engine = Engine::new(now_ms());
    let state_provider = {
        let store = Arc::clone(&store);
        move || store.get()
    };
    let managed_provider = {
        let sup = Arc::clone(&sup);
        let logs = Arc::clone(&logs);
        move || {
            // map 键用运行 id（键#序号），不能用服务键——按服务键做键会把
            // 同键多实例折叠成一条，快照里第二行（键-2）就没了（Task 16
            // 的 concurrent_same_spec 测试钉住）。
            sup.all_runs()
                .into_iter()
                .map(|(run_id, mut run)| {
                    run.log_tail = logs
                        .tail(&run.key, LOG_TAIL_ROWS)
                        .iter()
                        .map(|line| line.text.clone())
                        .collect();
                    (run_id, run)
                })
                .collect::<BTreeMap<String, _>>()
        }
    };
    let mut sampling = SamplingLoop::new(
        SysCollector::default(),
        engine,
        state_provider,
        managed_provider,
        Arc::clone(&table_slot),
    );

    let on_snapshot = {
        let snapshot_slot = Arc::clone(&snapshot_slot);
        let registry = Arc::clone(&registry);
        move |snap: &Snapshot| {
            *snapshot_slot
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(snap.clone());
            registry.broadcast(&Event::Snapshot(Box::new(snap.clone())));
        }
    };
    let interval = {
        let registry = Arc::clone(&registry);
        move || {
            if registry.subscriber_count() > 0 {
                WATCH_INTERVAL
            } else {
                IDLE_INTERVAL
            }
        }
    };
    let spawned = std::thread::Builder::new()
        .name("psmate-sampling".to_string())
        .spawn(move || sampling.run(interval, on_snapshot));
    match spawned {
        Ok(_) => {}
        Err(err) => {
            // 采样线程起不来：永远没有快照，请求按首轮超时返回错误。
            // 日志记清楚。
            tracing::error!("采样线程起不起来（{err}），快照不再更新");
        }
    }

    backend.spawn_idle_watcher();
    backend.spawn_retention_sweeper();
    tracing::info!("控制操作后端已组装");
    backend
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Task 17 重连场景的回归：连接结束必须把该连接名下的订阅注销。
    /// 空闲服务的日志跟随没有推送失败可依赖，不显式清就泄漏（实测
    /// RSS 46→48→61 MiB 爬升）。
    #[test]
    fn drop_connection_removes_only_that_pump_subscriptions() {
        let registry = WatchRegistry::new();
        let (tx_a, _rx_a) = std::sync::mpsc::sync_channel::<crate::server::OutLine>(4);
        let (tx_b, _rx_b) = std::sync::mpsc::sync_channel::<crate::server::OutLine>(4);
        let pump_a = server::OutPump::new(tx_a);
        let pump_b = server::OutPump::new(tx_b);

        registry.add_watch(Arc::clone(&pump_a));
        registry.add_logs_follow(Arc::clone(&pump_a), "svc".to_string());
        registry.add_logs_follow(Arc::clone(&pump_b), "svc".to_string());
        assert_eq!(registry.subscriber_count(), 3);

        // 连接 A 结束：它名下两条订阅都没了，连接 B 的不受影响。
        registry.drop_connection(&pump_a);
        assert_eq!(registry.subscriber_count(), 1);

        registry.drop_connection(&pump_b);
        assert_eq!(registry.subscriber_count(), 0);
    }
}
