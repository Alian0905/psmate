//! 采样循环：每个周期跑一轮 `Collector::sample` → `Engine::ingest`，
//! 快照推给所有连着的客户端。
//!
//! 间隔规则（定稿第 7 节）：有 Watch（界面）连着 2 秒一轮，否则 10 秒。
//! 这个策略由 Task 14 的守护进程主循环决定，这里只留一个间隔供给口：
//! [`SamplingLoop::run`] 每轮向 `interval_provider` 要间隔。现在给同步的
//! 简单实现（采样一轮是纯 CPU + 秒级超时的外部命令，同步线程足够），
//! Task 13/14 引入 tokio 后如需异步化，tick 和供给接口不变。

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use psmate_core::model::ProcTable;
use psmate_core::state::State;
use psmate_proto::Snapshot;

use crate::collect::Collector;
use crate::engine::{Engine, ManagedRun};

/// 状态文件来源：每轮取一份当前状态（Task 14 的 StateStore 提供）。
pub trait StateProvider {
    fn state(&self) -> State;
}

impl<F> StateProvider for F
where
    F: Fn() -> State,
{
    fn state(&self) -> State {
        self()
    }
}

/// 托管运行表来源：每轮取一份当前的托管运行（Task 13 的 Supervisor 提供）。
pub trait ManagedProvider {
    fn managed(&self) -> BTreeMap<String, ManagedRun>;
}

impl<F> ManagedProvider for F
where
    F: Fn() -> BTreeMap<String, ManagedRun>,
{
    fn managed(&self) -> BTreeMap<String, ManagedRun> {
        self()
    }
}

/// 采样循环。泛型参数是采集器和两个供给源，测试里都可以换成假的。
/// `table_slot` 是最近一轮进程表的共享槽（Task 14 的停止身份核对、Run
/// 归属判定读），每轮 tick 由本结构填。
pub struct SamplingLoop<C: Collector, S: StateProvider, M: ManagedProvider> {
    collector: C,
    engine: Engine,
    state_provider: S,
    managed_provider: M,
    table_slot: Arc<Mutex<Option<ProcTable>>>,
}

impl<C: Collector, S: StateProvider, M: ManagedProvider> SamplingLoop<C, S, M> {
    /// 组装：采集器、组装器、两个供给源和进程表槽位。
    pub fn new(
        collector: C,
        engine: Engine,
        state_provider: S,
        managed_provider: M,
        table_slot: Arc<Mutex<Option<ProcTable>>>,
    ) -> Self {
        SamplingLoop {
            collector,
            engine,
            state_provider,
            managed_provider,
            table_slot,
        }
    }

    /// 跑一轮：采集 → 组装，返回这一轮的快照。进程表在组装前先落槽。
    pub fn tick(&mut self, now_ms: i64) -> Snapshot {
        let sample = self.collector.sample();
        *self
            .table_slot
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(sample.table.clone());
        let state = self.state_provider.state();
        let managed = self.managed_provider.managed();
        self.engine.ingest(&sample, &state, &managed, now_ms)
    }

    /// 循环骨架：每轮向 `interval_provider` 要间隔（Task 14 传「有 Watch
    /// 连着 2 秒否则 10 秒」的策略），采样后把快照交给 `on_snapshot` 推送。
    /// 睡眠分段进行，段间重查目标间隔——Watch 中途连上时，10 秒的长睡
    /// 立刻缩到 2 秒，界面不用等完旧间隔。阻塞当前线程直到调用方杀掉
    /// 线程，供守护进程主循环使用。
    pub fn run<G, N>(&mut self, mut interval_provider: G, mut on_snapshot: N)
    where
        G: FnMut() -> Duration,
        N: FnMut(&Snapshot),
    {
        loop {
            let snapshot = self.tick(now_ms());
            on_snapshot(&snapshot);
            let mut target = interval_provider();
            let mut waited = Duration::ZERO;
            while waited < target {
                std::thread::sleep(SLEEP_STEP);
                waited += SLEEP_STEP;
                target = target.min(interval_provider());
            }
        }
    }
}

/// 睡眠分段长度：间隔感知的粒度。
const SLEEP_STEP: Duration = Duration::from_millis(500);

/// 当前时刻的 Unix 毫秒。
fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or_default()
}
