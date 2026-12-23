//! 组装快照（Task 12）：把一轮采样（进程表、容器、brew 服务）加上托管的
//! 运行信息和状态文件里的用户数据，组装成一份对外快照（`Snapshot`）。
//!
//! 一轮 `ingest` 的顺序（开发计划 Task 12 Step 3）：
//! 合并进程、容器、brew 三路 → 对进程判根、排除、`identify`（core 内部做）
//! → 算项目根、键 → `attribute`、`is_orphan` → 叠加 `state.services` 的
//! 改名、分类、分组、忽略 → 托管的用 `ManagedRun` 的信息并补日志提示
//! → 没了进程的托管服务按 `ManagedSpec` 生成停止或异常行 → 同键多实例的
//! id 编号和 Duplicate 计数 → Seen 标新发现 → 排序。
//!
//! 本模块是纯组装：不 spawn 进程、不发外部命令；唯一的文件访问是
//! identify 经 [`ProjectFs`] 读 package.json 一类清单文件（真实实现
//! [`RealFs`]，测试可注入内存实现）。
//!
//! **同键多实例的 id 规则。** 观察到的行键 = `service_key(项目根或工作目录,
//! 服务名)`；托管的键 = spawn 时算好的 key。同一个键出现多行时（同名服务
//! 起了两份，或托管的停止行撞上手动起的活行），id 必须仍然可寻址：按
//! 「活行在前、启动早的在前」排序编号，第 1 行用裸键，第 2 行起是
//! `<键>-2`、`<键>-3`……主线（无后缀）因此是启动最早的那个实例。同键的
//! 活行（运行中/启动中）每行都挂 `Duplicate{count}`，count 是该键活着
//! 的实例数（R-9 数的是「在跑的」）；停止行不参与计数，但参与 id 编号，
//! 保证任何两行的 id 都不冲突。

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::Arc;

use psmate_core::classify::{identify, IdentifyCache, ProjectFs};
use psmate_core::hints::{exit_warning, port_hint};
use psmate_core::key::{project_root, service_key};
use psmate_core::launcher::{attribute, Attribution};
use psmate_core::model::{OutputTarget, ProcInfo, ProcTable};
use psmate_core::orphan::is_orphan;
use psmate_core::state::{ManagedSpec, ServiceMeta, State};
use psmate_proto::PROTO_VERSION;
use psmate_proto::{
    Category, Launcher, LogSource, Runtime, Service, ServiceState, Snapshot, Warning,
};

use crate::collect::{BrewService, Container, RawSample};
use crate::seen::Seen;
use crate::supervisor::spec_name;

/// 「启动中」的时间窗：活着、还没监听端口、启动不到 60 秒（定稿 R-11）。
const STARTING_WINDOW_MS: i64 = 60_000;

/// 托管服务的一次运行（Task 13 的 `Supervisor` 产出，Task 14 维护）。
/// Engine 拿它核对托管进程还活着没有，并用它的启动时刻、启动者和日志尾巴
/// 补全托管行。
pub struct ManagedRun {
    /// 服务键（spawn 时算好），也是托管行的 id。
    pub key: String,
    /// 子进程 pid。
    pub pid: i32,
    /// 子进程启动时刻（秒），和进程表对身份用。
    pub start_secs: u64,
    /// 进程组 id（停止时对整组发信号）。
    pub pgid: i32,
    /// 本次启动的时刻（毫秒），托管行的启动时间。
    pub started_at_ms: i64,
    /// 托管服务自己的归属：谁让 psmate 起的它（Task 14 填）；未知为 None，
    /// 此时用进程归属兜底。
    pub launcher: Option<Attribution>,
    /// 最近若干行日志（Task 13 填），Engine 从中跑端口被占提示。
    pub log_tail: Vec<String>,
}

/// 手动实现：Attribution（core 定义）没有 Clone，按字段复制。
impl Clone for ManagedRun {
    fn clone(&self) -> Self {
        ManagedRun {
            key: self.key.clone(),
            pid: self.pid,
            start_secs: self.start_secs,
            pgid: self.pgid,
            started_at_ms: self.started_at_ms,
            launcher: self.launcher.as_ref().map(clone_attr),
            log_tail: self.log_tail.clone(),
        }
    }
}

/// 手动实现：Attribution（core 定义）没有 Debug，launcher 只标有无。
impl std::fmt::Debug for ManagedRun {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ManagedRun")
            .field("key", &self.key)
            .field("pid", &self.pid)
            .field("start_secs", &self.start_secs)
            .field("pgid", &self.pgid)
            .field("started_at_ms", &self.started_at_ms)
            .field(
                "launcher",
                &self.launcher.as_ref().map(|_| "Attribution(..)"),
            )
            .field("log_tail", &self.log_tail)
            .finish()
    }
}

/// 真实文件系统适配：identify 读 package.json、pyproject.toml 等清单文件。
struct RealFs;

impl ProjectFs for RealFs {
    fn read(&self, path: &Path) -> Option<String> {
        std::fs::read_to_string(path).ok()
    }

    fn exists(&self, path: &Path) -> bool {
        path.exists()
    }

    fn read_dir_names(&self, path: &Path) -> Vec<String> {
        std::fs::read_dir(path)
            .into_iter()
            .flatten()
            .filter_map(|entry| entry.ok())
            .filter_map(|entry| entry.file_name().into_string().ok())
            .collect()
    }
}

/// 组装器。无系统调用，跨轮只记三样：新发现登记簿、每个进程最近一次的
/// 启动者判定、上一轮的输出行（给退出的托管服务造行用）。
pub struct Engine {
    /// 清单文件读取入口（真实文件系统，测试注入内存实现）。
    fs: Arc<dyn ProjectFs>,
    /// 引擎创建时刻：首轮采样见到的键以它登记为「早已存在」。
    start_ms: i64,
    /// 新发现登记簿。
    seen: Seen,
    /// 进程身份 (pid, start_secs) ⇒ 最近一次对它做的启动者判定。
    ///
    /// 判定要跨轮记住：启动者（如 Claude Code）退出后进程被收养、祖先链
    /// 变了，重算会把 Claude Code 判成系统或未知，孤儿判定随之失效。
    /// 键是进程身份而不是服务键：同键换新进程时按新进程重判。
    attrs: HashMap<(i32, u64), Attribution>,
    /// 上一轮的输出行，键是裸键（id 编号前）。托管服务的进程消失后，
    /// 从这里取上一轮的样子造「已停止/异常退出」行。
    last_rows: BTreeMap<String, Service>,
    /// 快照序号，每轮 ingest 加一，从 1 起。
    seq: u64,
    /// 是否已经跑过第一轮。
    started: bool,
}

impl Engine {
    /// 新引擎。`now_ms` 是引擎的诞生时刻：首轮采样见到的服务一律不标
    /// 「新发现」。
    pub fn new(now_ms: i64) -> Engine {
        Engine::with_fs(now_ms, Arc::new(RealFs))
    }

    /// 指定清单文件读取入口的引擎（测试注入内存实现）。
    pub fn with_fs(now_ms: i64, fs: Arc<dyn ProjectFs>) -> Engine {
        Engine {
            fs,
            start_ms: now_ms,
            seen: Seen::new(),
            attrs: HashMap::new(),
            last_rows: BTreeMap::new(),
            seq: 0,
            started: false,
        }
    }

    /// 组装一份快照。`now_ms` 是本轮的采样时刻（采集方统一传，保证快照里
    /// 的时刻和进程表对得上）。
    pub fn ingest(
        &mut self,
        sample: &RawSample,
        state: &State,
        managed: &BTreeMap<String, ManagedRun>,
        now_ms: i64,
    ) -> Snapshot {
        let first = !self.started;
        self.started = true;
        self.seq += 1;
        let seq = self.seq;
        let round = Round {
            now_ms,
            first,
            seed_ms: self.start_ms,
        };
        // 字段分开借：循环里同时用 fs（只读）、seen/attrs（读写）。
        let Engine {
            fs,
            seen,
            attrs,
            last_rows,
            ..
        } = self;
        let table = &sample.table;
        let mut cache = IdentifyCache::new();
        let mut rows: Vec<Service> = Vec::new();

        // 一、进程：判根、排除、identify 都在 core 里做；这里接上根、键、归属、孤儿。
        for p in &table.procs {
            let Some(identified) = identify(table, p, fs.as_ref(), &mut cache) else {
                continue;
            };
            let root = p.cwd.as_deref().and_then(project_root);
            // 键用项目根，不在仓库里就用工作目录（R-3）。
            let Some(base) = root.as_deref().or(p.cwd.as_deref()) else {
                continue;
            };
            let key = service_key(base, &identified.name);
            let project = root
                .as_deref()
                .and_then(|root| root.file_name())
                .and_then(|name| name.to_str())
                .map(str::to_string);
            let attr = attr_of(attrs, table, p);
            let orphan = is_orphan(table, &attr);
            let project_dir = root.as_deref().map(|root| root.display().to_string());
            rows.push(observed_row(
                p,
                &identified,
                key,
                project,
                project_dir,
                &attr,
                orphan,
                &round,
                seen,
            ));
        }

        // 二、容器。
        for container in &sample.containers {
            rows.push(container_row(container));
        }

        // 三、brew：started 的服务；pid 撞上已识别的行就把它升级成 brew 行
        // （识别出的运行时描述保留），认不出的造兜底行。
        for brew in sample.brew.iter().filter(|brew| brew.running) {
            let key = service_key(Path::new("brew"), &brew.name);
            let matched = brew
                .pid
                .and_then(|pid| rows.iter_mut().find(|row| row.pid == Some(pid)));
            if let Some(row) = matched {
                row.id = key;
                row.name = brew.name.clone();
                row.category = Category::Resident;
                row.via = Some("Homebrew".to_string());
                row.is_new = false;
            } else {
                let proc_ = brew.pid.and_then(|pid| table.get(pid));
                rows.push(brew_fallback_row(brew, key, proc_));
            }
        }

        // 四、托管：活着且身份对得上的用 ManagedRun 补全；identify 认不出的
        // 托管进程（自定义脚本之类）也要有行。进程没了的收集起来下一步造行。
        let mut exited: Vec<&ManagedRun> = Vec::new();
        for run in managed.values() {
            let alive = table
                .get(run.pid)
                .is_some_and(|p| p.start_secs == run.start_secs);
            if !alive {
                exited.push(run);
                continue;
            }
            match rows.iter_mut().find(|row| row.pid == Some(run.pid)) {
                Some(row) => promote_managed(row, run, table, &round, seen),
                None => {
                    let proc_ = table.get(run.pid).expect("刚判定活着");
                    let (orphan, fallback) = match &run.launcher {
                        Some(attr) => (is_orphan(table, attr), None),
                        None => {
                            let attr = attr_of(attrs, table, proc_);
                            (is_orphan(table, &attr), Some(attr))
                        }
                    };
                    rows.push(managed_row_from_proc(
                        proc_,
                        run,
                        orphan,
                        fallback.as_ref(),
                        &round,
                        seen,
                    ));
                }
            }
        }

        // 五、没了进程的托管服务：按 state 里的 ManagedSpec 生成停止或异常行。
        for run in exited {
            let Some(spec) = state
                .services
                .get(&run.key)
                .and_then(|meta| meta.managed.as_ref())
            else {
                // 还没落进 state 的托管运行（刚 spawn、尚未持久化）：没有
                // 退出信息可依据，跳过。
                continue;
            };
            rows.push(stopped_row(&run.key, spec, last_rows.get(&run.key)));
        }
        // Supervisor 里已经没有条目、但 state 托管过的键也要有停止行：
        // 自然退出时退出感知会立刻删掉活行（上面 exited 拿不到），守护进程
        // 重启后更没有 ManagedRun 可言——state 里托管过、这一轮又没有行的
        // 键，统一从 ManagedSpec 恢复（AC-10：重启后在"已停止"里，能一键
        // 启动）。本轮已有行（活行、exited 行）的键跳过，避免重复。
        //
        // 「有行」的判定按实例对：state 记的 last_pid 是最后一轮 spawn 的
        // 实例，快照里同键还有**别的**实例活着时（同键连跑两次、第二个
        // 退出，Task 16 的同端口冲突测试），退出的那个也要有自己的失败行
        // （编号成 `键-2`）。行上的 pid 对不上 last_pid 就不算覆盖；
        // 已停止/失败的行（上面 exited 造的）也算覆盖，防止造重。last_pid
        // 没记的旧状态按老语义：键上有行就算覆盖。
        for (key, meta) in &state.services {
            let Some(spec) = meta.managed.as_ref() else {
                continue;
            };
            let covered = match spec.last_pid {
                Some(last_pid) => rows
                    .iter()
                    .any(|row| row.id == *key && (row.pid == Some(last_pid) || is_settled(row))),
                None => rows.iter().any(|row| row.id == *key),
            };
            if covered {
                continue;
            }
            rows.push(stopped_row(key, spec, last_rows.get(key)));
        }

        // 六、state 叠加：改名、分类、分组；忽略的直接不输出。
        let mut kept: Vec<Service> = Vec::with_capacity(rows.len());
        for mut row in rows {
            let meta = state.services.get(&row.id);
            if meta.is_some_and(|meta| meta.ignored) {
                continue;
            }
            if let Some(meta) = meta {
                apply_meta(&mut row, meta);
                // 守护进程崩溃或 --force 停机后重新拉起：进程还活着、本轮
                // 没有监督条目，观察行的 id 和 state 里托管过的键对上号
                // ⇒ 仍然可重启/启动（R-8「托管过的」：ManagedSpec 里的
                // argv/cwd/env 足够重新拉起）。Task 16 的 daemon 崩溃/
                // 重启测试钉住。
                if meta.managed.is_some() && !row.managed {
                    row.restartable = true;
                }
            }
            kept.push(row);
        }

        // 记住本轮的行（裸键），下一轮造退出行用。
        *last_rows = kept
            .iter()
            .map(|row| (row.id.clone(), row.clone()))
            .collect();

        // 七、同键多实例：id 编号 + Duplicate 计数。
        assign_ids_and_duplicates(&mut kept);

        // 八、空 label 兜底：识别不出的保证界面不出现空白。
        for row in &mut kept {
            if row.runtime_label.is_empty() {
                row.runtime_label = category_label(row.category).to_string();
            }
        }

        // 九、排序：启动时间从新到旧，停止/失败的沉底（R-12）。
        kept.sort_by(|a, b| {
            let (a_done, b_done) = (is_settled(a), is_settled(b));
            match (a_done, b_done) {
                (true, false) => std::cmp::Ordering::Greater,
                (false, true) => std::cmp::Ordering::Less,
                _ => b.started_at_ms.cmp(&a.started_at_ms),
            }
        });

        // 清理判定记忆：进程不在了条目也没用了，别跟着进程表无限涨。
        attrs.retain(|(pid, start_secs), _| {
            table.get(*pid).is_some_and(|p| p.start_secs == *start_secs)
        });

        Snapshot {
            proto_version: PROTO_VERSION,
            seq,
            sampled_at_ms: now_ms,
            services: kept,
            groups: state.groups.clone(),
            sources: sample.sources.clone(),
        }
    }
}

/// 一轮 ingest 的公共参数。
struct Round {
    /// 本轮采样时刻。
    now_ms: i64,
    /// 是否首轮（首轮见到的键一律不标新）。
    first: bool,
    /// 引擎诞生时刻：首轮登记「早已存在」用的时刻。
    seed_ms: i64,
}

/// 拿一个进程的启动者判定：记过就用记的（锚点进程没了也判定有效），
/// 没记过就现算并记住。
fn attr_of(
    attrs: &mut HashMap<(i32, u64), Attribution>,
    table: &ProcTable,
    p: &ProcInfo,
) -> Attribution {
    let identity = (p.pid, p.start_secs);
    let attr = match attrs.get(&identity) {
        Some(saved) => clone_attr(saved),
        None => attribute(table, p),
    };
    attrs.insert(identity, clone_attr(&attr));
    attr
}

/// Attribution 没有 Clone（core 里没派生），按字段复制。
fn clone_attr(attr: &Attribution) -> Attribution {
    Attribution {
        launcher: attr.launcher,
        anchor: attr.anchor,
    }
}

/// 本轮要不要给这个键标「新发现」：首轮登记为早已存在，之后走正常判定。
fn mark_new(seen: &mut Seen, key: &str, round: &Round) -> bool {
    if round.first {
        seen.seed_key(key, round.seed_ms);
        false
    } else {
        seen.observe(key, round.now_ms)
    }
}

/// 观察到的进程行。
#[allow(clippy::too_many_arguments)]
fn observed_row(
    p: &ProcInfo,
    identified: &psmate_core::classify::Identified,
    key: String,
    project: Option<String>,
    project_dir: Option<String>,
    attr: &Attribution,
    orphan: bool,
    round: &Round,
    seen: &mut Seen,
) -> Service {
    let started_at_ms = p.start_secs as i64 * 1000;
    let port = p.ports.first().copied();
    Service {
        id: key.clone(),
        name: identified.name.clone(),
        project,
        project_dir,
        category: identified.category,
        category_manual: None,
        group_id: None,
        state: running_state(port.is_some(), round.now_ms - started_at_ms),
        runtime: identified.runtime,
        runtime_label: identified.runtime_label.clone(),
        launcher: attr.launcher,
        via: Some(launcher_label(attr.launcher).to_string()),
        started_at_ms,
        stopped_at_ms: None,
        pid: Some(p.pid),
        port,
        mem_bytes: p.rss_bytes,
        managed: false,
        restartable: false,
        log_source: observed_log_source(&p.output, attr.launcher),
        warnings: orphan.then_some(Warning::Orphan).into_iter().collect(),
        is_new: mark_new(seen, &key, round),
        cmd: Some(p.args.join(" ")),
    }
}

/// 容器行。docker ps 只给人类可读的运行时长（"Up 2 days"），没有精确的
/// 启动时刻，记 0——排序时落在活行里最旧的一端，如实反映「拿不到」。
fn container_row(container: &Container) -> Service {
    // 容器没有项目根和工作目录，键用容器 id：一个容器的生命周期内稳定，
    // 同名容器也不冲突；容器重建（id 变）后键跟着变，第一版接受。
    let key = service_key(Path::new(&container.id), &container.name);
    Service {
        id: key,
        name: container.name.clone(),
        project: None,
        project_dir: None,
        category: Category::Resident,
        category_manual: None,
        group_id: None,
        state: ServiceState::Running,
        runtime: Runtime::Docker,
        runtime_label: "Docker".to_string(),
        launcher: Launcher::Docker,
        via: Some("Docker".to_string()),
        started_at_ms: 0,
        stopped_at_ms: None,
        pid: None,
        port: container.ports.first().copied(),
        mem_bytes: 0,
        managed: false,
        restartable: false,
        log_source: LogSource::Docker,
        warnings: Vec::new(),
        is_new: false,
        cmd: None,
    }
}

/// 进程表认不出的 brew 服务兜底行：pid 在表里就带上它的端口、内存和输出
/// 去处，认不出也拿不到就按「拿不到」给原因。
fn brew_fallback_row(brew: &BrewService, key: String, proc_: Option<&ProcInfo>) -> Service {
    let started_at_ms = proc_.map(|p| p.start_secs as i64 * 1000).unwrap_or(0);
    let log_source = proc_
        .map(|p| observed_log_source(&p.output, Launcher::System))
        .unwrap_or_else(unavailable_log_source);
    Service {
        id: key,
        name: brew.name.clone(),
        project: None,
        project_dir: None,
        category: Category::Resident,
        category_manual: None,
        group_id: None,
        state: ServiceState::Running,
        runtime: Runtime::Resident,
        runtime_label: brew.name.clone(),
        launcher: Launcher::System,
        via: Some("Homebrew".to_string()),
        started_at_ms,
        stopped_at_ms: None,
        pid: brew.pid,
        port: proc_.and_then(|p| p.ports.first().copied()),
        mem_bytes: proc_.map(|p| p.rss_bytes).unwrap_or(0),
        managed: false,
        restartable: false,
        log_source,
        warnings: Vec::new(),
        is_new: false,
        cmd: proc_.map(|p| p.args.join(" ")),
    }
}

/// 把一条已识别的进程行升级成托管行：换键、换启动时间、标记托管能力，
/// 警告按托管的口径重建（孤儿用托管记录的启动者判定，端口提示来自日志尾巴）。
fn promote_managed(
    row: &mut Service,
    run: &ManagedRun,
    table: &ProcTable,
    round: &Round,
    seen: &mut Seen,
) {
    let inherited_orphan = row
        .warnings
        .iter()
        .any(|warning| matches!(warning, Warning::Orphan));
    let orphan = match &run.launcher {
        Some(attr) => is_orphan(table, attr),
        None => inherited_orphan,
    };
    if let Some(attr) = &run.launcher {
        row.launcher = attr.launcher;
    }
    row.id = run.key.clone();
    row.managed = true;
    row.restartable = true;
    row.log_source = LogSource::Managed;
    row.via = Some(launcher_label(row.launcher).to_string());
    row.started_at_ms = run.started_at_ms;
    row.warnings = Vec::new();
    if orphan {
        row.warnings.push(Warning::Orphan);
    }
    let tail: Vec<&str> = run.log_tail.iter().map(String::as_str).collect();
    if let Some(port) = port_hint(&tail) {
        row.warnings.push(Warning::PortInUse { port });
    }
    row.state = running_state(row.port.is_some(), round.now_ms - row.started_at_ms);
    row.is_new = mark_new(seen, &row.id, round);
}

/// identify 认不出的托管进程的行（自定义脚本之类）：托管的必须显示（R-1
/// 第一条），名字只能落到 exe 上，类型给「其他」。
#[allow(clippy::too_many_arguments)]
fn managed_row_from_proc(
    p: &ProcInfo,
    run: &ManagedRun,
    orphan: bool,
    fallback_attr: Option<&Attribution>,
    round: &Round,
    seen: &mut Seen,
) -> Service {
    let root = p.cwd.as_deref().and_then(project_root);
    let project = root
        .as_deref()
        .and_then(|root| root.file_name())
        .and_then(|name| name.to_str())
        .map(str::to_string);
    let port = p.ports.first().copied();
    let launcher = fallback_attr
        .map(|attr| attr.launcher)
        .unwrap_or(Launcher::Unknown);
    let key = run.key.clone();
    Service {
        id: key.clone(),
        name: p.exe.clone(),
        project,
        project_dir: root.as_deref().map(|root| root.display().to_string()),
        category: Category::Other,
        category_manual: None,
        group_id: None,
        state: running_state(port.is_some(), round.now_ms - run.started_at_ms),
        runtime: Runtime::Other,
        runtime_label: String::new(),
        launcher,
        via: Some(launcher_label(launcher).to_string()),
        started_at_ms: run.started_at_ms,
        stopped_at_ms: None,
        pid: Some(p.pid),
        port,
        mem_bytes: p.rss_bytes,
        managed: true,
        restartable: true,
        log_source: LogSource::Managed,
        warnings: orphan.then_some(Warning::Orphan).into_iter().collect(),
        is_new: mark_new(seen, &key, round),
        cmd: Some(p.args.join(" ")),
    }
}

/// 没了进程的托管服务行：上一轮的样子保留，状态按退出码改（R-11：
/// 非 0 是异常退出并挂 Exited 告警，其余是已停止）。上一轮没见过（比如
/// 守护进程重启后从 state 恢复）就从启动命令兜底推。
fn stopped_row(key: &str, spec: &ManagedSpec, last: Option<&Service>) -> Service {
    let exit = spec.last_exit.unwrap_or(0);
    let started_at_ms = last
        .map(|row| row.started_at_ms)
        .or(spec.last_start_secs.map(|secs| secs as i64 * 1000))
        .unwrap_or(0);
    Service {
        id: key.to_string(),
        name: last
            .map(|row| row.name.clone())
            .unwrap_or_else(|| spec_name(&spec.argv)),
        project: last.and_then(|row| row.project.clone()),
        project_dir: last
            .and_then(|row| row.project_dir.clone())
            .or_else(|| Some(spec.cwd.display().to_string())),
        category: last.map(|row| row.category).unwrap_or(Category::Other),
        category_manual: last.and_then(|row| row.category_manual),
        group_id: last.and_then(|row| row.group_id.clone()),
        state: if exit == 0 {
            ServiceState::Stopped
        } else {
            ServiceState::Failed
        },
        runtime: last.map(|row| row.runtime).unwrap_or(Runtime::Other),
        runtime_label: last
            .map(|row| row.runtime_label.clone())
            .unwrap_or_default(),
        launcher: last.map(|row| row.launcher).unwrap_or(Launcher::Unknown),
        via: last
            .and_then(|row| row.via.clone())
            .or_else(|| Some(launcher_label(Launcher::Unknown).to_string())),
        started_at_ms,
        stopped_at_ms: spec.last_stopped_at_ms,
        pid: None,
        port: None,
        mem_bytes: 0,
        managed: true,
        restartable: true,
        log_source: LogSource::Managed,
        warnings: exit_warning(exit).into_iter().collect(),
        is_new: false,
        cmd: last
            .and_then(|row| row.cmd.clone())
            .or_else(|| Some(spec.argv.join(" "))),
    }
}

/// state.services 的用户数据叠到行上：改名、手动分类、分组。
fn apply_meta(row: &mut Service, meta: &ServiceMeta) {
    if let Some(name) = &meta.name {
        row.name = name.clone();
    }
    if let Some(category) = meta.category {
        row.category = category;
        row.category_manual = Some(category);
    }
    row.group_id = meta.group_id.clone();
}

/// 同键多实例的 id 编号和 Duplicate 计数，规则见模块 doc。
fn assign_ids_and_duplicates(rows: &mut [Service]) {
    // 此刻行的 id 还是裸键，按它分组。
    let mut groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (idx, row) in rows.iter().enumerate() {
        groups.entry(row.id.clone()).or_default().push(idx);
    }
    // Duplicate 数的是活着的实例（R-9「同一个键在跑的超过一个」）。
    // 键用 owned String：后面还要可变借 rows 改 id 和挂警告。
    let mut active: BTreeMap<String, u32> = BTreeMap::new();
    for row in rows.iter() {
        if !is_settled(row) {
            *active.entry(row.id.clone()).or_insert(0) += 1;
        }
    }
    for (key, mut idxs) in groups {
        if idxs.len() == 1 {
            let row = &mut rows[idxs[0]];
            push_duplicate(row, active.get(key.as_str()).copied());
            continue;
        }
        // 组内：活行在前，同组内启动早的在前（最早的当无后缀主线）。
        idxs.sort_by(|&a, &b| {
            let (ra, rb) = (&rows[a], &rows[b]);
            match (is_settled(ra), is_settled(rb)) {
                (true, false) => std::cmp::Ordering::Greater,
                (false, true) => std::cmp::Ordering::Less,
                _ => ra.started_at_ms.cmp(&rb.started_at_ms),
            }
        });
        for (rank, idx) in idxs.iter().enumerate() {
            let row = &mut rows[*idx];
            row.id = if rank == 0 {
                key.clone()
            } else {
                format!("{key}-{}", rank + 1)
            };
            push_duplicate(row, active.get(key.as_str()).copied());
        }
    }
}

/// 同键活行超过一个时给行挂 Duplicate 告警。
fn push_duplicate(row: &mut Service, active_count: Option<u32>) {
    if !is_settled(row) && active_count.is_some_and(|count| count > 1) {
        row.warnings.push(Warning::Duplicate {
            count: active_count.expect("刚判过 Some"),
        });
    }
}

/// 行是不是还在跑（运行中/启动中）。停止和失败的行在排序里沉底、
/// 不参与 Duplicate 计数。
fn is_settled(row: &Service) -> bool {
    matches!(row.state, ServiceState::Stopped | ServiceState::Failed)
}

/// R-11 活行状态：有端口，或者已经超过 60 秒，是运行中；否则启动中。
fn running_state(has_port: bool, age_ms: i64) -> ServiceState {
    if has_port || age_ms >= STARTING_WINDOW_MS {
        ServiceState::Running
    } else {
        ServiceState::Starting
    }
}

/// 观察到的进程的日志来源（R-8）：重定向到文件的认文件；直连终端的按
/// 启动者给原因；其余（管道、拿不到）直说拿不到。
fn observed_log_source(output: &OutputTarget, launcher: Launcher) -> LogSource {
    match output {
        OutputTarget::File(path) => LogSource::File {
            path: path.display().to_string(),
        },
        OutputTarget::Tty => LogSource::Unavailable {
            reason: tty_reason(launcher).to_string(),
        },
        OutputTarget::Pipe | OutputTarget::Unknown => unavailable_log_source(),
    }
}

/// 拿不到输出时的兜底原因。
fn unavailable_log_source() -> LogSource {
    LogSource::Unavailable {
        reason: "拿不到这个服务的输出".to_string(),
    }
}

/// 直连终端时按启动者给原因（定稿 R-8）。
fn tty_reason(launcher: Launcher) -> &'static str {
    match launcher {
        Launcher::Idea => "它是 IDEA 直接启动的，输出留在 IDEA 的控制台里",
        Launcher::Terminal => "它是终端里直接启动的，输出在原来那个终端窗口里",
        _ => "拿不到这个服务的输出",
    }
}

/// 启动者的中文显示名（via 字段用；brew/容器行的 via 单独给）。
pub fn launcher_label(launcher: Launcher) -> &'static str {
    match launcher {
        Launcher::Codex => "Codex",
        Launcher::ZCode => "ZCode",
        Launcher::ClaudeCode => "Claude Code",
        Launcher::Idea => "IDEA",
        Launcher::VsCode => "VS Code",
        Launcher::Terminal => "终端",
        Launcher::Docker => "Docker",
        Launcher::System => "系统",
        Launcher::Unknown => "未知",
    }
}

/// 分类的中文显示名：运行时描述拿不到时兜底，保证界面不出现空白。
fn category_label(category: Category) -> &'static str {
    match category {
        Category::Frontend => "前端",
        Category::Backend => "后端",
        Category::Resident => "常驻",
        Category::Other => "其他",
    }
}
