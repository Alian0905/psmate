//! 识别和归类的测试：全部用假进程和内存假文件系统，不碰真实进程；
//! 只有 unknown_listener_inside_git_project_is_other 用临时目录放一个 `.git`，
//! 因为 key::project_root 对 `.git` 的存在性判断是 core 里定下的真文件系统例外。

mod common;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use common::{proc, TempDir};
use psmate_core::classify::{identify, Identified, IdentifyCache, ProjectFs};
use psmate_core::model::{ProcInfo, ProcTable};
use psmate_proto::{Category, Runtime};

/// 内存假文件系统：files 是能读到的内容，exists 是存在性标记。
struct FakeFs {
    files: HashMap<PathBuf, String>,
    exists: HashSet<PathBuf>,
    /// read_dir_names 的假数据：目录 → 条目名。
    dirs: HashMap<PathBuf, Vec<String>>,
}

impl FakeFs {
    fn new() -> FakeFs {
        FakeFs {
            files: HashMap::new(),
            exists: HashSet::new(),
            dirs: HashMap::new(),
        }
    }

    /// 放一个能读到的文件。
    fn with_file(mut self, path: &Path, content: &str) -> FakeFs {
        self.files.insert(path.to_path_buf(), content.to_string());
        self.exists.insert(path.to_path_buf());
        self
    }

    /// 只标记存在、读不到内容（对应 only exists 的用途）。
    fn mark_exists(mut self, path: &Path) -> FakeFs {
        self.exists.insert(path.to_path_buf());
        self
    }

    /// 标记一次目录列表结果（read_dir_names 的假实现数据）。
    fn with_dir_listing(mut self, path: &Path, names: &[&str]) -> FakeFs {
        self.dirs.insert(
            path.to_path_buf(),
            names.iter().map(|n| n.to_string()).collect(),
        );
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

    fn read_dir_names(&self, path: &Path) -> Vec<String> {
        self.dirs.get(path).cloned().unwrap_or_default()
    }
}

/// 把假进程装进一张采样表，sampled_at_ms 固定为 0。
fn table_of(procs: Vec<ProcInfo>) -> ProcTable {
    ProcTable {
        procs,
        sampled_at_ms: 0,
    }
}

/// 每个测试各用一份缓存，识别一次。
fn identify_of(p: &ProcInfo, procs: &ProcTable, fs: &FakeFs) -> Option<Identified> {
    let mut cache = IdentifyCache::new();
    identify(procs, p, fs, &mut cache)
}

#[test]
fn spring_boot_jar_is_backend_with_stripped_name() {
    let p = proc(
        100,
        1,
        "java",
        &[
            "/Users/dev/.jdks/ms-21.0.9/Contents/Home/bin/java",
            "-jar",
            "target/ruoyi-admin-1.0.0.jar",
        ],
        None,
        &[8080],
    );
    let procs = table_of(vec![p]);
    let target = procs.get(100).expect("进程在表里");
    let got = identify_of(target, &procs, &FakeFs::new()).expect("java -jar 应识别为服务");
    assert_eq!(got.name, "ruoyi-admin", "jar 名要去掉版本号和扩展名");
    assert_eq!(got.runtime, Runtime::Java);
    assert_eq!(got.category, Category::Backend);
    assert_eq!(
        got.runtime_label, "Java 21, Spring Boot",
        "版本号从 exe 路径抓"
    );
}

#[test]
fn maven_module_run_takes_module_name() {
    let p = proc(
        101,
        1,
        "mvn",
        &[
            "/opt/homebrew/bin/mvn",
            "spring-boot:run",
            "-pl",
            "billing-api",
        ],
        None,
        &[],
    );
    let procs = table_of(vec![p]);
    let target = procs.get(101).expect("进程在表里");
    let got = identify_of(target, &procs, &FakeFs::new()).expect("spring-boot:run 应识别为服务");
    assert_eq!(got.name, "billing-api", "取 -pl 后面的模块名");
    assert_eq!(got.runtime, Runtime::Java);
    assert_eq!(got.category, Category::Backend);
    assert_eq!(
        got.runtime_label, "Java, Spring Boot",
        "抓不到版本号只写 Java"
    );
}

#[test]
fn vite_is_frontend_with_framework_from_package_json() {
    let root = Path::new("/tmp/psmate-test-classify-vite");
    let fs = FakeFs::new().with_file(
        &root.join("package.json"),
        r#"{"name":"shop-admin","dependencies":{"vue":"^3.4.0"}}"#,
    );
    let p = proc(
        102,
        1,
        "node",
        &[
            "/usr/local/bin/node",
            "/usr/local/lib/node_modules/.bin/vite",
        ],
        Some(root),
        &[5173],
    );
    let procs = table_of(vec![p]);
    let target = procs.get(102).expect("进程在表里");
    let got = identify_of(target, &procs, &fs).expect("vite 应识别为服务");
    assert_eq!(got.name, "shop-admin", "名字取 package.json 的 name");
    assert_eq!(got.runtime, Runtime::Node);
    assert_eq!(got.category, Category::Frontend);
    assert_eq!(got.runtime_label, "Vue, Vite", "框架看 package.json 的依赖");
}

#[test]
fn node_helper_processes_are_excluded() {
    for (i, keyword) in ["eslint", "tsserver", "prettier", "mcp"].iter().enumerate() {
        let script = format!("/usr/local/lib/node_modules/.bin/{keyword}");
        let p = proc(
            200 + i as i32,
            1,
            "node",
            &["/usr/local/bin/node", script.as_str()],
            None,
            &[],
        );
        let procs = table_of(vec![p]);
        let target = procs.get(200 + i as i32).expect("进程在表里");
        let got = identify_of(target, &procs, &FakeFs::new());
        assert!(got.is_none(), "{keyword} 是编辑器辅助进程，不入列表");
    }
}

#[test]
fn uvicorn_is_backend() {
    let p = proc(
        300,
        1,
        "python3.11",
        &[
            "/Users/dev/miniconda3/envs/web/bin/python3.11",
            "-m",
            "uvicorn",
            "main:app",
            "--port",
            "8000",
        ],
        None,
        &[8000],
    );
    let procs = table_of(vec![p]);
    let target = procs.get(300).expect("进程在表里");
    let got = identify_of(target, &procs, &FakeFs::new()).expect("uvicorn 应识别为服务");
    assert_eq!(got.name, "uvicorn", "-m 取模块名最后一段");
    assert_eq!(got.runtime, Runtime::Python);
    assert_eq!(got.category, Category::Backend);
    assert_eq!(
        got.runtime_label, "Python 3.11, Uvicorn",
        "版本号从 exe 路径抓"
    );
}

#[test]
fn python_helper_processes_are_excluded() {
    for (i, keyword) in ["pylance", "jedi"].iter().enumerate() {
        let script = format!("/usr/local/lib/{keyword}/index.js");
        let p = proc(
            310 + i as i32,
            1,
            "node",
            &["/usr/local/bin/node", script.as_str()],
            None,
            &[],
        );
        let procs = table_of(vec![p]);
        let target = procs.get(310 + i as i32).expect("进程在表里");
        let got = identify_of(target, &procs, &FakeFs::new());
        assert!(got.is_none(), "{keyword} 是编辑器辅助进程，不入列表");
    }
}

#[test]
fn postgres_under_homebrew_is_resident_with_via() {
    let p = proc(
        400,
        1,
        "postgres",
        &[
            "/opt/homebrew/opt/postgresql@16/bin/postgres",
            "-D",
            "/opt/homebrew/var/postgresql@16",
        ],
        None,
        &[5432],
    );
    let procs = table_of(vec![p]);
    let target = procs.get(400).expect("进程在表里");
    let got = identify_of(target, &procs, &FakeFs::new()).expect("postgres 应识别为服务");
    assert_eq!(got.runtime, Runtime::Resident);
    assert_eq!(got.category, Category::Resident);
    assert_eq!(
        got.runtime_label, "PostgreSQL",
        "label 用定稿示例风格，不带版本号"
    );
}

#[test]
fn frpc_is_other() {
    let p = proc(
        401,
        1,
        "frpc",
        &["/usr/local/bin/frpc", "-c", "/Users/dev/frpc.toml"],
        None,
        &[],
    );
    let procs = table_of(vec![p]);
    let target = procs.get(401).expect("进程在表里");
    let got = identify_of(target, &procs, &FakeFs::new()).expect("frpc 应识别为服务");
    assert_eq!(got.name, "frpc");
    assert_eq!(got.runtime, Runtime::Tunnel);
    assert_eq!(got.category, Category::Other);
    assert_eq!(got.runtime_label, "内网穿透");
}

#[test]
fn unknown_listener_inside_git_project_is_other() {
    let tmp = TempDir::new("classify-git");
    std::fs::create_dir_all(tmp.path().join(".git")).expect("创建临时目录失败");
    let fs = FakeFs::new().mark_exists(&tmp.path().join("package.json"));
    let p = proc(
        500,
        1,
        "myapp",
        &["/usr/local/bin/myapp", "--listen"],
        Some(tmp.path()),
        &[3000],
    );
    let procs = table_of(vec![p]);
    let target = procs.get(500).expect("进程在表里");
    let got =
        identify_of(target, &procs, &fs).expect("监听端口又在带开发清单的项目里，应兜底入列表");
    assert_eq!(got.name, "myapp");
    assert_eq!(got.runtime, Runtime::Other);
    assert_eq!(got.category, Category::Other);
}

/// 终审 Important #3：`*.csproj` 通配清单（.NET 项目，文件名不定）。
/// 兜底判定要能靠列目录发现它。
#[test]
fn unknown_listener_in_csproj_project_is_other() {
    let tmp = TempDir::new("classify-csproj");
    std::fs::create_dir_all(tmp.path().join(".git")).expect("创建临时目录失败");
    let fs = FakeFs::new().with_dir_listing(tmp.path(), &["App.csproj", "README.md"]);
    let p = proc(
        502,
        1,
        "dotapp",
        &["/usr/local/bin/dotapp", "--urls", "http://*:5010"],
        Some(tmp.path()),
        &[5010],
    );
    let procs = table_of(vec![p]);
    let target = procs.get(502).expect("进程在表里");
    let got = identify_of(target, &procs, &fs).expect("csproj 也是开发清单，应兜底入列表");
    assert_eq!(got.category, Category::Other);
}

#[test]
fn unknown_listener_outside_project_is_skipped() {
    let tmp = TempDir::new("classify-nogit");
    let p = proc(
        501,
        1,
        "myapp",
        &["/usr/local/bin/myapp"],
        Some(tmp.path()),
        &[3000],
    );
    let procs = table_of(vec![p]);
    let target = procs.get(501).expect("进程在表里");
    let got = identify_of(target, &procs, &FakeFs::new());
    assert!(got.is_none(), "不在项目里的监听进程不入列表");
}

#[test]
fn non_listener_outside_table_is_skipped() {
    let p = proc(
        502,
        1,
        "myapp",
        &["/usr/local/bin/myapp", "--once"],
        None,
        &[],
    );
    let procs = table_of(vec![p]);
    let target = procs.get(502).expect("进程在表里");
    let got = identify_of(target, &procs, &FakeFs::new());
    assert!(got.is_none(), "没端口又没命中类型表的进程不入列表");
}

#[test]
fn only_roots_are_listed() {
    let parent = proc(
        600,
        1,
        "node",
        &[
            "/usr/local/bin/node",
            "/usr/local/lib/node_modules/.bin/vite",
        ],
        None,
        &[5173],
    );
    // vite 拉起的服务进程：自己带端口，命中普通 node 兜底，但它是子进程，不该单列
    let child = proc(
        601,
        600,
        "node",
        &[
            "/usr/local/bin/node",
            "/usr/local/lib/node_modules/.bin/esbuild",
        ],
        None,
        &[5174],
    );
    let procs = table_of(vec![parent, child]);
    let parent = procs.get(600).expect("父进程在表里");
    let child = procs.get(601).expect("子进程在表里");
    assert!(
        identify_of(child, &procs, &FakeFs::new()).is_none(),
        "已识别服务的子进程不再单列"
    );
    assert!(
        identify_of(parent, &procs, &FakeFs::new()).is_some(),
        "根进程要入列表"
    );
}

#[test]
fn goland_and_gopls_are_not_go_services() {
    // goland 装在 /Applications 下，gopls 是 go install 装的工具（就在 ~/go/bin 下）；
    // go 条目只认 exe 名精确等于 go / main 和 go run 关键字，
    // 名字里带 go 的工具和 ~/go/bin 下的二进制都不算 Go 服务
    let cases = [
        (
            700,
            "goland",
            "/Applications/GoLand.app/Contents/MacOS/goland",
        ),
        (701, "gopls", "/Users/dev/go/bin/gopls"),
    ];
    for (pid, name, path) in cases {
        let p = proc(pid, 1, name, &[path], None, &[]);
        let procs = table_of(vec![p]);
        let target = procs.get(pid).expect("进程在表里");
        let got = identify_of(target, &procs, &FakeFs::new());
        assert!(got.is_none(), "{name} 不是 Go 服务，不入列表");
    }
}

#[test]
fn bare_uvicorn_without_python_in_exe_is_backend() {
    // 虚拟环境里直接跑裸 uvicorn：exe 名和路径都没有 python 字样，也要认出来
    let p = proc(
        702,
        1,
        "uvicorn",
        &["/tmp/x/.venv/bin/uvicorn", "main:app", "--port", "8000"],
        None,
        &[8000],
    );
    let procs = table_of(vec![p]);
    let target = procs.get(702).expect("进程在表里");
    let got = identify_of(target, &procs, &FakeFs::new()).expect("裸 uvicorn 应识别为服务");
    assert_eq!(got.runtime, Runtime::Python);
    assert_eq!(got.category, Category::Backend);
    assert_eq!(
        got.runtime_label, "Python, Uvicorn",
        "路径里抓不到版本就只写 Python"
    );
}

#[test]
fn vitest_does_not_hit_vite_frontend() {
    // vitest 含 vite 字样，但边界判断要求关键字两侧不是字母数字，不能撞进前端条目；
    // 无端口又没命中任何条目，不入列表
    let p = proc(
        703,
        1,
        "node",
        &[
            "/usr/local/bin/node",
            "/usr/local/lib/node_modules/.bin/vitest",
        ],
        None,
        &[],
    );
    let procs = table_of(vec![p]);
    let target = procs.get(703).expect("进程在表里");
    let got = identify_of(target, &procs, &FakeFs::new());
    assert!(got.is_none(), "vitest 不是前端服务");
}

#[test]
fn node_server_script_does_not_hit_serve() {
    // server.js 含 serve 字样，但不能撞进 serve 的前端条目；无端口不入列表
    let p = proc(
        704,
        1,
        "node",
        &["/usr/local/bin/node", "server.js"],
        None,
        &[],
    );
    let procs = table_of(vec![p]);
    let target = procs.get(704).expect("进程在表里");
    let got = identify_of(target, &procs, &FakeFs::new());
    assert!(got.is_none(), "普通 node 脚本不是前端服务");
}
