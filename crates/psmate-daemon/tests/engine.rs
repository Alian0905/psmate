//! Task 12 组装快照的集成测试：Engine 把进程、容器、brew 三路采样加上
//! 托管运行信息和状态文件数据组装成快照。
//!
//! 场景原型取 design/prototype/data.js：两个 ruoyi-admin 分属不同项目、
//! tts 孤儿、emotion 退出码 137、portal-web 端口被占、hotline-admin 两个
//! 实例、docs-preview 停止。全部用内存假数据；只有 `.git` 的存在性判断
//! 用临时目录（key::project_root 是 core 定下的真文件系统例外），
//! package.json 一类可读文件由注入的内存 FakeFs 提供。
//!
//! 安全线：不 spawn 任何真实进程，不碰真实服务。

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use psmate_core::classify::ProjectFs;
use psmate_core::key::service_key;
use psmate_core::model::{OutputTarget, ProcInfo, ProcTable};
use psmate_core::state::{ManagedSpec, ServiceMeta, State};
use psmate_daemon::collect::{BrewService, Container, RawSample};
use psmate_daemon::engine::{Engine, ManagedRun};
use psmate_proto::{Category, Launcher, LogSource, ServiceState, Snapshot, SourceStatus, Warning};

// ---------- 夹具 ----------

/// 一次性临时目录：测试结束自动删掉（测试安全线只允许临时目录）。
struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> TempDir {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("系统时间早于 Unix 纪元")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "psmate-test-engine-{}-{tag}-{}",
            std::process::id(),
            nanos
        ));
        std::fs::create_dir_all(&dir).expect("创建临时目录失败");
        TempDir(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// 建一个带 `.git` 的项目目录（key::project_root 的判定入口），返回路径。
fn git_project(tmp: &TempDir, name: &str) -> PathBuf {
    let dir = tmp.path().join(name);
    std::fs::create_dir_all(dir.join(".git")).expect("建项目目录失败");
    dir
}

/// 内存假文件系统：Engine 的 ProjectFs 注入点，identify 读 package.json 等。
struct FakeFs {
    files: HashMap<PathBuf, String>,
    exists: HashSet<PathBuf>,
}

impl FakeFs {
    fn new() -> FakeFs {
        FakeFs {
            files: HashMap::new(),
            exists: HashSet::new(),
        }
    }

    /// 放一个能读到的文件。
    fn with_file(mut self, path: &Path, content: &str) -> FakeFs {
        self.files.insert(path.to_path_buf(), content.to_string());
        self.exists.insert(path.to_path_buf());
        self
    }
}

impl ProjectFs for FakeFs {
    fn read(&self, path: &Path) -> Option<String> {
        self.files.get(path).cloned()
    }

    fn exists(&self, path: &Path) -> bool {
        self.exists.contains(path) || self.files.contains_key(path)
    }
}

/// 造一条假进程：start_secs 直接取 pid，其余给无害固定值。
fn proc(
    pid: i32,
    ppid: i32,
    exe: &str,
    args: &[&str],
    cwd: Option<&Path>,
    ports: &[u16],
) -> ProcInfo {
    ProcInfo {
        pid,
        ppid,
        pgid: pid,
        start_secs: pid as u64,
        rss_bytes: 0,
        exe: exe.to_string(),
        args: args.iter().map(|arg| arg.to_string()).collect(),
        cwd: cwd.map(|path| path.to_path_buf()),
        env: Default::default(),
        ports: ports.to_vec(),
        output: OutputTarget::Tty,
    }
}

/// 造一个托管的运行记录：launcher 未知（None）、无日志尾巴。
fn managed_run(key: &str, pid: i32, started_at_ms: i64) -> ManagedRun {
    ManagedRun {
        key: key.to_string(),
        pid,
        start_secs: pid as u64,
        pgid: pid,
        started_at_ms,
        launcher: None,
        log_tail: Vec::new(),
    }
}

/// 托管服务的启动信息（state.services[].managed）。
fn spec(
    argv: &[&str],
    last_exit: Option<i32>,
    last_start_secs: u64,
    stopped_at_ms: i64,
) -> ManagedSpec {
    ManagedSpec {
        argv: argv.iter().map(|arg| arg.to_string()).collect(),
        cwd: PathBuf::from("/tmp/psmate-spec-cwd"),
        env: BTreeMap::new(),
        last_pid: None,
        last_start_secs: Some(last_start_secs),
        last_exit,
        last_stopped_at_ms: Some(stopped_at_ms),
    }
}

/// 空的服务元数据。
fn meta() -> ServiceMeta {
    ServiceMeta {
        name: None,
        category: None,
        group_id: None,
        ignored: false,
        managed: None,
    }
}

/// 跑一轮 ingest：进程表按给定进程造，来源状态全空。
fn snap_of(
    engine: &mut Engine,
    now_ms: i64,
    procs: Vec<ProcInfo>,
    containers: Vec<Container>,
    brew: Vec<BrewService>,
    state: &State,
    managed: &BTreeMap<String, ManagedRun>,
) -> Snapshot {
    let sample = RawSample {
        table: ProcTable {
            procs,
            sampled_at_ms: now_ms,
        },
        containers,
        brew,
        sources: BTreeMap::<String, SourceStatus>::new(),
        took_ms: 0,
    };
    engine.ingest(&sample, state, managed, now_ms)
}

/// 空 state 和空托管表的便捷入口（大多数场景用不到 state 托管信息）。
fn plain_ingest(engine: &mut Engine, now_ms: i64, procs: Vec<ProcInfo>) -> Snapshot {
    snap_of(
        engine,
        now_ms,
        procs,
        Vec::new(),
        Vec::new(),
        &State::default(),
        &BTreeMap::new(),
    )
}

/// 按服务键找行。
fn row<'a>(snap: &'a Snapshot, id: &str) -> &'a psmate_proto::Service {
    snap.services
        .iter()
        .find(|service| service.id == id)
        .unwrap_or_else(|| {
            panic!(
                "快照里没有键为 {id} 的行，实际：{:?}",
                snap.services
                    .iter()
                    .map(|service| &service.id)
                    .collect::<Vec<_>>()
            )
        })
}

/// 行的警告里有没有某个告警。
fn has_warning(service: &psmate_proto::Service, wanted: &Warning) -> bool {
    service.warnings.iter().any(|warning| warning == wanted)
}

/// 带内存 fs 的引擎。
fn engine_with_fs(fs: FakeFs) -> Engine {
    Engine::with_fs(1_000_000, Arc::new(fs))
}

// ---------- 测试 ----------

/// 原型：两个 ruoyi-admin 分属不同项目，名字相同、键和项目不同。
#[test]
fn two_same_named_jars_get_different_keys_and_projects() {
    let tmp = TempDir::new("two-jars");
    let park = git_project(&tmp, "xh-park-platform");
    let xh = git_project(&tmp, "xh-integrated-platform");
    let mut engine = Engine::new(1_000_000);

    let procs = vec![
        proc(
            100,
            1,
            "java",
            &[
                "/jdk/bin/java",
                "-jar",
                "ruoyi-admin-1.0.0.jar",
                "--spring.profiles.active=dev",
            ],
            Some(&park),
            &[9201],
        ),
        proc(
            200,
            1,
            "java",
            &["/jdk/bin/java", "-jar", "ruoyi-admin-1.0.0.jar"],
            Some(&xh),
            &[8080],
        ),
    ];
    let snap = plain_ingest(&mut engine, 1_000_000, procs);
    assert_eq!(snap.services.len(), 2);

    let park_key = service_key(&park, "ruoyi-admin");
    let xh_key = service_key(&xh, "ruoyi-admin");
    assert_ne!(park_key, xh_key, "不同项目的同名服务必须拿到不同的键");

    let park_row = row(&snap, &park_key);
    assert_eq!(park_row.name, "ruoyi-admin");
    assert_eq!(park_row.project.as_deref(), Some("xh-park-platform"));
    assert_eq!(park_row.pid, Some(100));
    assert_eq!(park_row.port, Some(9201));
    assert_eq!(park_row.state, ServiceState::Running);
    // ppid=1：父进程是 launchd，归属记系统（R-6 收尾规则）。
    assert_eq!(park_row.launcher, Launcher::System);

    let xh_row = row(&snap, &xh_key);
    assert_eq!(xh_row.name, "ruoyi-admin");
    assert_eq!(xh_row.project.as_deref(), Some("xh-integrated-platform"));
    // 键是 8 位十六进制（service_key 的输出），id 一律用键。
    assert_eq!(park_key.len(), 8);
    assert!(park_key.chars().all(|c| c.is_ascii_hexdigit()));
}

/// 原型 tts：启动它的 Claude Code 会话没了 ⇒ 孤儿，launcher 仍是 Claude Code。
#[test]
fn orphan_is_flagged_from_attribution() {
    let tmp = TempDir::new("orphan");
    let proj = git_project(&tmp, "hotline-aicc");
    let mut engine = Engine::new(1_000_000);

    let claude = proc(500, 1, "claude", &["/usr/local/bin/claude"], None, &[]);
    let tts = proc(
        300,
        500,
        "python",
        &[
            "/venv/bin/python",
            "-m",
            "uvicorn",
            "server:app",
            "--port",
            "8900",
        ],
        Some(&proj),
        &[8900],
    );

    // 第一轮：Claude Code 还活着，不算孤儿。
    let snap = plain_ingest(
        &mut engine,
        1_000_000,
        vec![claude.clone_for_fixture(), tts.clone_for_fixture()],
    );
    let key = service_key(&proj, "uvicorn");
    let service = row(&snap, &key);
    assert_eq!(service.launcher, Launcher::ClaudeCode);
    assert!(!has_warning(service, &Warning::Orphan));

    // 第二轮：Claude Code 进程没了，tts 还在 ⇒ 孤儿。
    let snap = plain_ingest(&mut engine, 1_001_000, vec![tts.clone_for_fixture()]);
    let service = row(&snap, &key);
    assert_eq!(service.launcher, Launcher::ClaudeCode);
    assert!(has_warning(service, &Warning::Orphan));
    assert_eq!(service.state, ServiceState::Running);
}

/// 原型 emotion：托管的进程没了、退出码 137 ⇒ 异常退出行带 Exited{137}。
#[test]
fn managed_exit_137_is_failed_with_code() {
    let tmp = TempDir::new("exit-137");
    let proj = git_project(&tmp, "hotline-aicc");
    let mut engine = Engine::new(1_000_000);

    let mut state = State::default();
    let mut emotion = meta();
    emotion.name = Some("emotion".to_string());
    emotion.managed = Some(spec(
        &[
            "venv/bin/python",
            "server.py",
            "--model",
            "emotion2vec+",
            "--port",
            "18081",
        ],
        Some(137),
        400,
        900,
    ));
    state.services.insert("em0".to_string(), emotion);

    let mut managed = BTreeMap::new();
    managed.insert("em0".to_string(), managed_run("em0", 400, 800));

    // 进程表里没有 pid 400：托管进程已经退出。
    let snap = snap_of(
        &mut engine,
        1_000_000,
        Vec::new(),
        Vec::new(),
        Vec::new(),
        &state,
        &managed,
    );
    assert_eq!(
        snap.services.len(),
        1,
        "退出后要保留一行：{}",
        snap.services.len()
    );
    let service = row(&snap, "em0");
    assert_eq!(service.state, ServiceState::Failed);
    assert!(has_warning(service, &Warning::Exited { code: 137 }));
    assert!(service.managed);
    assert!(service.restartable);
    assert_eq!(service.stopped_at_ms, Some(900));
    // last_start_secs 是秒（400），换算成毫秒。
    assert_eq!(service.started_at_ms, 400_000);
    assert_eq!(service.pid, None);
    assert!(service.log_source == psmate_proto::LogSource::Managed);
    assert_eq!(service.project.as_deref(), None);
    let _ = &proj;
}

/// 原型 docs-preview：托管退出码 0 ⇒ 已停止行，仍可启动。
#[test]
fn managed_exit_0_is_stopped_and_restartable() {
    let tmp = TempDir::new("exit-0");
    let _ = &tmp;
    let mut engine = Engine::new(1_000_000);

    let mut state = State::default();
    let mut docs = meta();
    docs.managed = Some(spec(&["npm", "run", "docs:preview"], Some(0), 50, 60_000));
    state.services.insert("st1".to_string(), docs);

    let mut managed = BTreeMap::new();
    managed.insert("st1".to_string(), managed_run("st1", 50, 50_000));

    let snap = snap_of(
        &mut engine,
        1_000_000,
        Vec::new(),
        Vec::new(),
        Vec::new(),
        &state,
        &managed,
    );
    let service = row(&snap, "st1");
    assert_eq!(service.state, ServiceState::Stopped);
    assert!(
        service.warnings.is_empty(),
        "0 退出没有告警：{:?}",
        service.warnings
    );
    assert!(service.managed);
    assert!(service.restartable);
    assert_eq!(service.stopped_at_ms, Some(60_000));
}

/// 原型 portal-web：托管日志尾巴里有 "Port 5173 is in use" ⇒ PortInUse{5173}。
#[test]
fn port_in_use_comes_from_log_tail() {
    let tmp = TempDir::new("port-in-use");
    let proj = git_project(&tmp, "portal-backend");
    std::fs::write(
        proj.join("package.json"),
        r#"{"name": "portal-web", "dependencies": {"vue": "^3.4.0"}}"#,
    )
    .expect("写 package.json 失败");
    let fs = FakeFs::new().with_file(
        &proj.join("package.json"),
        r#"{"name": "portal-web", "dependencies": {"vue": "^3.4.0"}}"#,
    );
    let mut engine = engine_with_fs(fs);

    let vite = proc(
        22930,
        1,
        "node",
        &["/node/bin/node", "/x/portal-backend/node_modules/.bin/vite"],
        Some(&proj),
        &[5174],
    );
    let mut managed = BTreeMap::new();
    let mut run = managed_run("pw", 22930, 22_930_000);
    run.log_tail = vec![
        "Port 5173 is in use, trying another one...".to_string(),
        "VITE v5.4.11  ready in 312 ms".to_string(),
    ];
    managed.insert("pw".to_string(), run);

    let state = State::default();
    let snap = snap_of(
        &mut engine,
        23_000_000,
        vec![vite],
        Vec::new(),
        Vec::new(),
        &state,
        &managed,
    );
    let service = row(&snap, "pw");
    assert!(has_warning(service, &Warning::PortInUse { port: 5173 }));
    assert_eq!(service.name, "portal-web");
    assert_eq!(service.runtime_label, "Vue, Vite");
    assert!(service.managed);
    assert!(service.restartable);
    assert_eq!(service.state, ServiceState::Running);
    assert_eq!(service.port, Some(5174));
    assert_eq!(service.log_source, LogSource::Managed);
    assert_eq!(service.started_at_ms, 22_930_000);
}

/// 原型 hotline-admin：同项目两个实例 ⇒ 同键，主线无后缀、第二行 -2，
/// 每行都挂 Duplicate{2}。
#[test]
fn same_key_twice_is_duplicate() {
    let tmp = TempDir::new("dup");
    let proj = git_project(&tmp, "hotline-aicc");
    let mut engine = Engine::new(1_000_000);

    let procs = vec![
        proc(
            100,
            1,
            "java",
            &["/jdk/bin/java", "-jar", "hotline-admin-1.0.0.jar"],
            Some(&proj),
            &[8088],
        ),
        proc(
            101,
            1,
            "java",
            &["/jdk/bin/java", "-jar", "hotline-admin-1.0.0.jar"],
            Some(&proj),
            &[],
        ),
    ];
    let snap = plain_ingest(&mut engine, 1_000_000, procs);
    assert_eq!(snap.services.len(), 2, "同键两个实例各成一行");
    let key = service_key(&proj, "hotline-admin");

    // 主线：启动最早的（pid 100），id 不带后缀。
    let first = row(&snap, &key);
    assert_eq!(first.pid, Some(100));
    assert!(has_warning(first, &Warning::Duplicate { count: 2 }));

    // 第二个实例：id 带 -2 后缀，仍然可寻址。
    let second = row(&snap, &format!("{key}-2"));
    assert_eq!(second.pid, Some(101));
    assert!(has_warning(second, &Warning::Duplicate { count: 2 }));
}

/// 观察到的进程退出后直接消失，不留"已停止"行。
#[test]
fn observed_process_disappears_after_exit() {
    let tmp = TempDir::new("observed-gone");
    let proj = git_project(&tmp, "irs-tools");
    let mut engine = Engine::new(1_000_000);

    let java = proc(
        700,
        1,
        "java",
        &["/jdk/bin/java", "-jar", "search.jar"],
        Some(&proj),
        &[],
    );
    let snap = plain_ingest(&mut engine, 1_000_000, vec![java]);
    assert_eq!(snap.services.len(), 1);

    // 第二轮：进程没了 ⇒ 不留行。
    let snap = plain_ingest(&mut engine, 1_001_000, Vec::new());
    assert!(
        snap.services.is_empty(),
        "观察到的进程退出后不应留行：{:?}",
        snap.services
    );
}

/// 引擎启动后的第一轮采样不标"新发现"。
#[test]
fn first_sample_after_start_marks_nothing_new() {
    let tmp = TempDir::new("first-sample");
    let proj = git_project(&tmp, "xh-park-platform");
    let mut engine = Engine::new(1_000_000);

    let java = proc(
        100,
        1,
        "java",
        &["/jdk/bin/java", "-jar", "ruoyi-admin.jar"],
        Some(&proj),
        &[9201],
    );
    let snap = plain_ingest(&mut engine, 1_000_100, vec![java]);
    let key = service_key(&proj, "ruoyi-admin");
    assert!(!row(&snap, &key).is_new, "第一轮采样见到的服务不算新发现");
}

/// 新键在首次出现后 9 秒内标"新发现"，之后消失。
#[test]
fn new_key_is_new_for_nine_seconds() {
    let tmp = TempDir::new("nine-seconds");
    let proj = git_project(&tmp, "xh-park-platform");
    let mut engine = Engine::new(1_000_000);

    // 首轮空表：引擎已经跑起来，但还没服务。
    let snap = plain_ingest(&mut engine, 1_000_000, Vec::new());
    assert!(snap.services.is_empty());

    let make = || {
        proc(
            100,
            1,
            "java",
            &["/jdk/bin/java", "-jar", "ruoyi-admin.jar"],
            Some(&proj),
            &[9201],
        )
    };
    let key = service_key(&proj, "ruoyi-admin");

    // 1 秒后出现：新发现。
    let snap = plain_ingest(&mut engine, 1_001_000, vec![make()]);
    assert!(row(&snap, &key).is_new);

    // 8 秒后仍在 9 秒窗内。
    let snap = plain_ingest(&mut engine, 1_009_000, vec![make()]);
    assert!(row(&snap, &key).is_new);

    // 10.5 秒后：超出窗口。
    let snap = plain_ingest(&mut engine, 1_010_500, vec![make()]);
    assert!(!row(&snap, &key).is_new);
}

/// state.services[key].ignored = true ⇒ 不出现在快照里。
#[test]
fn ignored_key_is_hidden() {
    let tmp = TempDir::new("ignored");
    let proj = git_project(&tmp, "xh-park-platform");
    let mut engine = Engine::new(1_000_000);

    let mut state = State::default();
    let mut hidden = meta();
    hidden.ignored = true;
    let key = service_key(&proj, "ruoyi-admin");
    state.services.insert(key.clone(), hidden);

    let java = proc(
        100,
        1,
        "java",
        &["/jdk/bin/java", "-jar", "ruoyi-admin.jar"],
        Some(&proj),
        &[9201],
    );
    let snap = snap_of(
        &mut engine,
        1_000_000,
        vec![java],
        Vec::new(),
        Vec::new(),
        &state,
        &BTreeMap::new(),
    );
    assert!(
        !snap.services.iter().any(|service| service.id == key),
        "被忽略的服务不应出现在快照里"
    );
}

/// brew 服务：常驻分类、via 是 Homebrew；进程能认出的用识别结果，
/// 多余项用名字兜底；都不标"新发现"。
#[test]
fn brew_service_is_resident_with_via() {
    let tmp = TempDir::new("brew");
    let home = tmp.path().join("homebrew");
    std::fs::create_dir_all(&home).expect("建目录失败");
    let mut engine = Engine::new(1_000_000);

    // redis-server 在进程表里能被认出（exe 含 redis ⇒ Redis）。
    let redis = proc(
        4790,
        1,
        "redis-server",
        &["/opt/homebrew/bin/redis-server", "*:6379"],
        Some(&home),
        &[6379],
    );
    let brew = vec![
        BrewService {
            name: "redis".to_string(),
            running: true,
            pid: Some(4790),
        },
        BrewService {
            name: "postgresql@17".to_string(),
            running: true,
            pid: None,
        },
    ];
    let snap = snap_of(
        &mut engine,
        1_000_000,
        vec![redis],
        Vec::new(),
        brew,
        &State::default(),
        &BTreeMap::new(),
    );
    assert_eq!(
        snap.services.len(),
        2,
        "brew 两项都该有行：{:?}",
        snap.services
    );

    let redis_row = row(&snap, &service_key(Path::new("brew"), "redis"));
    assert_eq!(redis_row.category, Category::Resident);
    assert_eq!(redis_row.via.as_deref(), Some("Homebrew"));
    assert_eq!(redis_row.name, "redis");
    // 进程表里认得出的用识别结果的 label。
    assert_eq!(redis_row.runtime_label, "Redis");
    assert_eq!(redis_row.port, Some(6379));
    assert_eq!(redis_row.pid, Some(4790));
    assert!(!redis_row.is_new, "brew 服务不标新发现");
    assert!(!redis_row.restartable);

    // 进程表没匹配上的多余项：名字兜底。
    let pg_row = row(&snap, &service_key(Path::new("brew"), "postgresql@17"));
    assert_eq!(pg_row.category, Category::Resident);
    assert_eq!(pg_row.via.as_deref(), Some("Homebrew"));
    assert_eq!(pg_row.runtime_label, "postgresql@17");
    assert_eq!(pg_row.pid, None);
    assert!(!pg_row.is_new);
}

/// 原型 server-SNAPSHOT：托管命令带版本段 jar 时，活行（core 识别）和
/// 停行恢复（spec_name 兜底）必须得到同一个名字——去版本段规则只有 core
/// 一份，两条路共用。
#[test]
fn restored_row_name_matches_live_row_for_snapshot_jar() {
    let tmp = TempDir::new("snapshot-jar");
    let proj = git_project(&tmp, "hotline-aicc");
    let argv = ["/jdk/bin/java", "-jar", "server-SNAPSHOT.jar"];

    // 活行：进程活着，名字走 core 的 Java 识别（-jar jar 名去版本段）。
    let mut state = State::default();
    let mut live = meta();
    live.managed = Some(spec(&argv, Some(0), 300, 400_000));
    state.services.insert("sv".to_string(), live);
    let mut managed = BTreeMap::new();
    managed.insert("sv".to_string(), managed_run("sv", 300, 300_000));

    let mut engine = Engine::new(1_000_000);
    let java = proc(300, 1, "java", &argv, Some(&proj), &[]);
    let snap = snap_of(
        &mut engine,
        1_000_000,
        vec![java],
        Vec::new(),
        Vec::new(),
        &state,
        &managed,
    );
    assert_eq!(snap.services.len(), 1, "活行路径：{}", snap.services.len());
    let live_row = row(&snap, "sv");
    assert_eq!(live_row.state, ServiceState::Running);
    assert_eq!(live_row.name, "server");

    // 恢复行：换一个引擎（模拟守护进程重启后从 state 恢复），进程表为空，
    // 名字只能从启动命令兜底推——同样必须去掉 SNAPSHOT 段。
    let mut fresh_engine = Engine::new(2_000_000);
    let snap = snap_of(
        &mut fresh_engine,
        2_000_000,
        Vec::new(),
        Vec::new(),
        Vec::new(),
        &state,
        &managed,
    );
    let restored = row(&snap, "sv");
    assert_eq!(restored.state, ServiceState::Stopped);
    assert_eq!(restored.name, live_row.name, "恢复行和活行的名字必须一致");
    assert_eq!(restored.name, "server");
}

/// 容器：常驻分类、launcher 和 via 都是 Docker、端口取宿主机端口、不可重启。
#[test]
fn container_is_resident_launched_by_docker() {
    let mut engine = Engine::new(1_000_000);

    let containers = vec![Container {
        id: "c0ffee123456".to_string(),
        name: "funasr".to_string(),
        image: "funasr/runtime:latest".to_string(),
        ports: vec![10095],
        status: "Up 2 days".to_string(),
    }];
    let snap = snap_of(
        &mut engine,
        1_000_000,
        Vec::new(),
        containers,
        Vec::new(),
        &State::default(),
        &BTreeMap::new(),
    );
    assert_eq!(snap.services.len(), 1);
    let service = &snap.services[0];
    assert_eq!(service.name, "funasr");
    assert_eq!(service.category, Category::Resident);
    assert_eq!(service.launcher, Launcher::Docker);
    assert_eq!(service.via.as_deref(), Some("Docker"));
    assert_eq!(service.port, Some(10095));
    assert_eq!(service.pid, None);
    assert_eq!(service.project, None);
    assert!(!service.managed);
    assert!(!service.restartable);
    assert_eq!(service.log_source, LogSource::Docker);
    assert!(!service.is_new, "容器不标新发现");
    assert_eq!(service.state, ServiceState::Running);
}

/// restartable 只有托管的才是 true：观察到的进程、容器都是 false。
#[test]
fn restartable_only_for_managed() {
    let tmp = TempDir::new("restartable");
    let proj = git_project(&tmp, "xh-park-platform");
    let mut engine = Engine::new(1_000_000);

    // 观察到的 java 进程。
    let observed = proc(
        700,
        1,
        "java",
        &["/jdk/bin/java", "-jar", "web.jar"],
        Some(&proj),
        &[8080],
    );
    // 托管且活着的进程。
    let alive = proc(
        701,
        1,
        "java",
        &["/jdk/bin/java", "-jar", "api.jar"],
        Some(&proj),
        &[8081],
    );
    let mut managed = BTreeMap::new();
    managed.insert("mk".to_string(), managed_run("mk", 701, 701_000));
    // 托管且已退出的。
    let mut state = State::default();
    let mut dead = meta();
    dead.managed = Some(spec(&["npm", "run", "dev"], Some(0), 10, 20_000));
    state.services.insert("dk".to_string(), dead);
    let mut dead_map = BTreeMap::new();
    dead_map.insert("dk".to_string(), managed_run("dk", 10, 10_000));

    let containers = vec![Container {
        id: "cafe".to_string(),
        name: "db".to_string(),
        image: "postgres:17".to_string(),
        ports: vec![5432],
        status: "Up 1 day".to_string(),
    }];

    let mut all_managed = managed;
    all_managed.extend(dead_map);
    let snap = snap_of(
        &mut engine,
        1_000_000,
        vec![observed, alive],
        containers,
        Vec::new(),
        &state,
        &all_managed,
    );

    let observed_key = service_key(&proj, "web");
    assert!(
        !row(&snap, &observed_key).restartable,
        "观察到的进程不可重启"
    );
    let container_key = service_key(Path::new("cafe"), "db");
    assert!(!row(&snap, &container_key).restartable, "容器不可重启");
    let alive_row = row(&snap, "mk");
    assert!(alive_row.restartable, "托管的活服务可重启");
    assert!(alive_row.managed);
    let dead_row = row(&snap, "dk");
    assert!(dead_row.restartable, "托管过、停了的也能再启动");
    assert!(dead_row.managed);
    assert_eq!(dead_row.state, ServiceState::Stopped);
}

/// R-11 状态机：活着没端口且不到 60 秒 ⇒ 启动中；有端口 ⇒ 运行中；
/// 没端口但超过 60 秒 ⇒ 运行中。
#[test]
fn state_follows_r11() {
    let tmp = TempDir::new("r11");
    let proj = git_project(&tmp, "xh-park-platform");
    let mut engine = Engine::new(1_000_000);

    // p1：started 10_000，now 40_000 时活了 30 秒，无端口 ⇒ Starting。
    // p2：started 20_000，有端口 ⇒ Running。
    // p3：started 30_000，now 120_000 时活了 90 秒，无端口 ⇒ Running。
    let p1 = proc(
        10,
        1,
        "java",
        &["/jdk/bin/java", "-jar", "app1.jar"],
        Some(&proj),
        &[],
    );
    let p2 = proc(
        20,
        1,
        "java",
        &["/jdk/bin/java", "-jar", "app2.jar"],
        Some(&proj),
        &[8080],
    );
    let p3 = proc(
        30,
        1,
        "java",
        &["/jdk/bin/java", "-jar", "app3.jar"],
        Some(&proj),
        &[],
    );

    let mut managed = BTreeMap::new();
    managed.insert("m1".to_string(), managed_run("m1", 10, 10_000));
    managed.insert("m2".to_string(), managed_run("m2", 20, 20_000));
    managed.insert("m3".to_string(), managed_run("m3", 30, 30_000));

    let state = State::default();
    let snap = snap_of(
        &mut engine,
        40_000,
        vec![p1, p2, p3],
        Vec::new(),
        Vec::new(),
        &state,
        &managed,
    );
    assert_eq!(
        row(&snap, "m1").state,
        ServiceState::Starting,
        "活着没端口且不到 60 秒 ⇒ 启动中"
    );
    assert_eq!(
        row(&snap, "m2").state,
        ServiceState::Running,
        "有端口 ⇒ 运行中"
    );

    let p1 = proc(
        10,
        1,
        "java",
        &["/jdk/bin/java", "-jar", "app1.jar"],
        Some(&proj),
        &[],
    );
    let p2 = proc(
        20,
        1,
        "java",
        &["/jdk/bin/java", "-jar", "app2.jar"],
        Some(&proj),
        &[8080],
    );
    let p3 = proc(
        30,
        1,
        "java",
        &["/jdk/bin/java", "-jar", "app3.jar"],
        Some(&proj),
        &[],
    );
    let snap = snap_of(
        &mut engine,
        120_000,
        vec![p1, p2, p3],
        Vec::new(),
        Vec::new(),
        &state,
        &managed,
    );
    assert_eq!(
        row(&snap, "m1").state,
        ServiceState::Running,
        "没端口但超过 60 秒 ⇒ 运行中"
    );
    assert_eq!(
        row(&snap, "m3").state,
        ServiceState::Running,
        "活着没端口 90 秒 ⇒ 运行中"
    );
}

/// 排序：启动时间从新到旧；已停止的行沉底。
#[test]
fn sorted_newest_first() {
    let tmp = TempDir::new("sorted");
    let proj_a = git_project(&tmp, "proj-a");
    let proj_b = git_project(&tmp, "proj-b");
    let mut engine = Engine::new(1_000_000);

    // 托管已退出的行：started 50_000，stopped 60_000。
    let mut state = State::default();
    let mut stopped = meta();
    stopped.managed = Some(spec(&["npm", "run", "docs:preview"], Some(0), 50, 60_000));
    state.services.insert("st".to_string(), stopped);
    let mut managed = BTreeMap::new();
    managed.insert("st".to_string(), managed_run("st", 50, 50_000));

    // 两个活着的：started 800_000 和 900_000。
    let older = proc(
        800,
        1,
        "java",
        &["/jdk/bin/java", "-jar", "a.jar"],
        Some(&proj_a),
        &[8080],
    );
    let newer = proc(
        900,
        1,
        "java",
        &["/jdk/bin/java", "-jar", "b.jar"],
        Some(&proj_b),
        &[8081],
    );

    let snap = snap_of(
        &mut engine,
        1_000_000,
        vec![older, newer],
        Vec::new(),
        Vec::new(),
        &state,
        &managed,
    );
    assert_eq!(snap.services.len(), 3);
    assert_eq!(snap.services[0].pid, Some(900), "最新启动的排最前");
    assert_eq!(snap.services[1].pid, Some(800), "次新的第二个");
    assert_eq!(snap.services[2].id, "st", "已停止的沉底");
    assert_eq!(snap.services[2].state, ServiceState::Stopped);

    // 快照元数据：协议版本、序号递增、分组透传。
    assert_eq!(snap.seq, 1);
    let again = plain_ingest(&mut engine, 1_001_000, Vec::new());
    assert_eq!(again.seq, 2);
}

/// ProcInfo 没有 Clone（字段里有文件句柄语义的 OutputTarget 只是枚举，可以
/// 手动复制），这里给测试一个按字段重建的便捷方法。
trait CloneForFixture {
    fn clone_for_fixture(&self) -> ProcInfo;
}

impl CloneForFixture for ProcInfo {
    fn clone_for_fixture(&self) -> ProcInfo {
        ProcInfo {
            pid: self.pid,
            ppid: self.ppid,
            pgid: self.pgid,
            start_secs: self.start_secs,
            rss_bytes: self.rss_bytes,
            exe: self.exe.clone(),
            args: self.args.clone(),
            cwd: self.cwd.clone(),
            env: self.env.clone(),
            ports: self.ports.clone(),
            output: match &self.output {
                OutputTarget::Tty => OutputTarget::Tty,
                OutputTarget::Pipe => OutputTarget::Pipe,
                OutputTarget::File(path) => OutputTarget::File(path.clone()),
                OutputTarget::Unknown => OutputTarget::Unknown,
            },
        }
    }
}
