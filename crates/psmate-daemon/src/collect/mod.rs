//! 采集器（Task 11）：进程表、监听端口、Docker 容器、Homebrew 服务，
//! 供 Task 12 组装快照（`RawSample` 是 11 定义、12 使用的接口）。
//!
//! 采集方式按 ADR-0002：进程表 sysinfo 全量一次刷新（带 args/cwd/env，实测
//! 9–13 ms）、端口 lsof、容器 docker ps、服务 brew services list。外部命令
//! 统一走 [`CmdRunner`]，四路并行、独立进程组、超时杀整组；单个来源失败或
//! 超时只记 `Unavailable(原因)`，不拖垮整轮。候选进程（有端口或命中预筛词）
//! 另做贵的逐个探测（输出目标）。
//!
//! 实测补充（2026-12-23，已回记 ADR-0002 决策一）：sysinfo 显式
//! `with_cmd/with_cwd/with_environ` 后 args/cwd/env 在全量表里直接可取
//! （env 只对第三方进程可读，Apple 系统二进制被 SIP 保护），pgid 用
//! `proc_pidinfo` 补，都不需要额外的外部命令。

mod brew;
mod cmd;
mod docker;
mod output;
mod ports;
mod procs;

pub use brew::{parse_brew_services, BREW_TIMEOUT};
pub use cmd::{CmdError, CmdRunner, RealCmdRunner};
pub use docker::{parse_docker_ps, DOCKER_TIMEOUT};
pub use ports::{parse_lsof_fd, parse_lsof_ports, LSOF_TIMEOUT};

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use psmate_core::model::{OutputTarget, ProcTable};
use psmate_proto::SourceStatus;

/// 一条容器快照（docker ps 的一行）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Container {
    pub id: String,
    pub name: String,
    pub image: String,
    /// 宿主机端口（映射 -> 左边），排序去重。
    pub ports: Vec<u16>,
    /// 人类可读状态，如 "Up 2 days"。
    pub status: String,
}

/// 一条 Homebrew 服务快照。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrewService {
    pub name: String,
    pub running: bool,
    pub pid: Option<i32>,
}

/// 一轮采样的原始结果，Task 12 的 `Engine::ingest` 的输入。
pub struct RawSample {
    pub table: ProcTable,
    pub containers: Vec<Container>,
    pub brew: Vec<BrewService>,
    /// 各外部来源这一轮的状态，键如 "lsof"、"docker"、"brew"。
    pub sources: BTreeMap<String, SourceStatus>,
    /// 整轮耗时（毫秒）。
    pub took_ms: u64,
}

/// 采集器。`sample()` 一轮全量采样；实现内部只持有可跨轮复用的缓存。
pub trait Collector: Send + Sync {
    fn sample(&self) -> RawSample;
}

/// 候选进程的每轮上限：超过就只处理端口命中的（防异常机器拖垮采样）。
const MAX_CANDIDATES: usize = 40;

/// sources 里的键名。
const SOURCE_LSOF: &str = "lsof";
const SOURCE_DOCKER: &str = "docker";
const SOURCE_BREW: &str = "brew";

/// 真采集器：sysinfo + 真 runner spawn 外部命令。
pub struct SysCollector {
    runner: Arc<dyn CmdRunner>,
    /// 候选进程输出目标的跨轮缓存，键 (pid, start_secs)——pid 会被复用，
    /// 要连启动时刻一起才算同一个进程。
    output_cache: Mutex<HashMap<(i32, u64), OutputTarget>>,
}

impl SysCollector {
    /// 注入自定义 runner（测试用假 runner）。
    pub fn with_runner(runner: Arc<dyn CmdRunner>) -> SysCollector {
        SysCollector {
            runner,
            output_cache: Mutex::new(HashMap::new()),
        }
    }
}

impl Default for SysCollector {
    fn default() -> Self {
        Self::with_runner(Arc::new(RealCmdRunner))
    }
}

impl Collector for SysCollector {
    fn sample(&self) -> RawSample {
        let started = Instant::now();
        let runner = &self.runner;

        // 四路并行（ADR-0002 决策三）：sysinfo 在本线程，三条外部命令各一个
        // 线程；谁超时谁 Unavailable，不等也不拖。
        let (ports_result, docker_result, brew_result, mut table) = std::thread::scope(|scope| {
            let t_ports =
                scope.spawn(|| runner.run("lsof", ports::LSOF_PORTS_ARGS, ports::LSOF_TIMEOUT));
            let t_docker =
                scope.spawn(|| runner.run("docker", docker::DOCKER_ARGS, docker::DOCKER_TIMEOUT));
            let t_brew = scope.spawn(|| match brew::brew_path() {
                Some(path) => runner.run(&path, brew::BREW_ARGS, brew::BREW_TIMEOUT),
                None => Err(CmdError::Io("brew 不在常见路径".into())),
            });
            let table = procs::refresh_table();
            (
                t_ports
                    .join()
                    .unwrap_or_else(|_| Err(CmdError::Io("lsof 线程崩溃".into()))),
                t_docker
                    .join()
                    .unwrap_or_else(|_| Err(CmdError::Io("docker 线程崩溃".into()))),
                t_brew
                    .join()
                    .unwrap_or_else(|_| Err(CmdError::Io("brew 线程崩溃".into()))),
                table,
            )
        });

        let mut sources: BTreeMap<String, SourceStatus> = BTreeMap::new();

        // 端口：解析成功就填进进程表。
        let mut port_map = BTreeMap::new();
        match ports_result {
            Ok(text) => {
                port_map = ports::parse_lsof_ports(&text);
                sources.insert(SOURCE_LSOF.into(), SourceStatus::Ok);
            }
            Err(err) => {
                sources.insert(SOURCE_LSOF.into(), unavailable(&err));
            }
        }
        for proc_ in &mut table.procs {
            if let Some(ports) = port_map.get(&proc_.pid) {
                proc_.ports = ports.clone();
            }
        }

        // 容器和 brew 服务。
        let containers = match docker_result {
            Ok(text) => {
                sources.insert(SOURCE_DOCKER.into(), SourceStatus::Ok);
                docker::parse_docker_ps(&text)
            }
            Err(err) => {
                sources.insert(SOURCE_DOCKER.into(), unavailable(&err));
                Vec::new()
            }
        };
        let services = match brew_result {
            Ok(text) => {
                sources.insert(SOURCE_BREW.into(), SourceStatus::Ok);
                brew::parse_brew_services(&text)
            }
            Err(err) => {
                sources.insert(SOURCE_BREW.into(), unavailable(&err));
                Vec::new()
            }
        };

        // 候选 = 有端口的 ∪ 词表命中的；总数超过上限只留端口命中的。
        let mut port_candidates: Vec<(i32, u64)> = Vec::new();
        let mut word_candidates: Vec<(i32, u64)> = Vec::new();
        for proc_ in &table.procs {
            if !proc_.ports.is_empty() {
                port_candidates.push((proc_.pid, proc_.start_secs));
            } else if procs::hits_candidate_words(proc_) {
                word_candidates.push((proc_.pid, proc_.start_secs));
            }
        }
        let candidates = if port_candidates.len() + word_candidates.len() > MAX_CANDIDATES {
            tracing::warn!(
                "候选进程 {} 个（端口 {} + 词表 {}）超过上限 {MAX_CANDIDATES}，本轮只探测端口命中的",
                port_candidates.len() + word_candidates.len(),
                port_candidates.len(),
                word_candidates.len()
            );
            port_candidates
        } else {
            port_candidates.extend(word_candidates);
            port_candidates
        };

        // 逐候选探测输出目标（缓存 + 并发上限）。
        output::fill_outputs(runner, &mut table, &candidates, &self.output_cache);

        RawSample {
            table,
            containers,
            brew: services,
            sources,
            took_ms: started.elapsed().as_millis() as u64,
        }
    }
}

/// CmdError 到来源状态的映射：Unavailable 带一句中文原因。
fn unavailable(err: &CmdError) -> SourceStatus {
    SourceStatus::Unavailable(err.to_string())
}
