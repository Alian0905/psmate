//! 识别服务类型并归类（定稿 R-1 入列表、R-2 分类、R-4 名字）。
//!
//! 一张类型表加一张排除表：先查排除表，再查类型表，都没有时看
//! 「监听端口 + 在带开发清单文件的项目里」这条兜底。项目文件一律通过
//! ProjectFs 注入，本模块不做系统调用；`.git` 的存在性判断沿用
//! key::project_root（Task 4 定下的 core 里唯一的真文件系统例外）。

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use psmate_proto::{Category, Runtime};

use crate::key::project_root;
use crate::model::{ProcInfo, ProcTable};

/// 识别结果：服务名、运行时、分类和给界面看的 label。
pub struct Identified {
    pub name: String,
    pub runtime: Runtime,
    pub category: Category,
    pub runtime_label: String,
}

/// 项目文件读取接口，由调用方注入；core 不碰文件系统。
pub trait ProjectFs: Send + Sync {
    fn read(&self, path: &Path) -> Option<String>;
    fn exists(&self, path: &Path) -> bool;

    /// 列一个目录里的条目名（不存在/不可读返回空）。给 `*.csproj` 这类
    /// 通配清单用；默认实现返回空（内存假实现按需覆盖）。
    fn read_dir_names(&self, path: &Path) -> Vec<String> {
        let _ = path;
        Vec::new()
    }
}

/// 文件读取缓存。ProjectFs 拿不到修改时间，先按路径缓存（含 None）；
/// Task 11 接真实现时再按（路径, mtime）失效。
#[derive(Default)]
pub struct IdentifyCache {
    files: HashMap<PathBuf, Option<String>>,
}

impl IdentifyCache {
    pub fn new() -> IdentifyCache {
        IdentifyCache::default()
    }

    /// 读文件，命中缓存就不再问 fs。
    fn file(&mut self, fs: &dyn ProjectFs, path: &Path) -> Option<String> {
        if !self.files.contains_key(path) {
            let content = fs.read(path);
            self.files.insert(path.to_path_buf(), content);
        }
        self.files.get(path).cloned().flatten()
    }
}

/// 编辑器和 AI 工具的辅助进程：命令行命中任何一段就不入列表（定稿 R-1）。
const EXCLUDED_ARGS: &[&str] = &[
    "eslint",
    "tsserver",
    "prettier",
    "pylance",
    "jedi",
    "language-server",
    "language_server",
    "mcp",
    "vscode",
    "copilot",
    "vue-tsc",
];

/// 开发清单文件：兜底判定时项目根里要有其中之一。
/// `*.csproj` 是通配，走 [`ProjectFs::read_dir_names`] 单独判。
const MANIFEST_FILES: &[&str] = &[
    "package.json",
    "pom.xml",
    "go.mod",
    "Cargo.toml",
    "pyproject.toml",
    "requirements.txt",
];

/// label 的生成方式。
enum LabelSpec {
    /// 固定文字（如 PostgreSQL、内网穿透）。
    Fixed(&'static str),
    /// 「Java <版本>, Spring Boot」，版本从可执行路径抓，抓不到只写 Java。
    JavaSpring,
    /// 「<框架>, Vite」，框架看 cwd 的 package.json，没有就单独 Vite。
    Vite,
    /// Node 风格：「Node.js」或「Node.js, <框架>」。
    Node(&'static str),
    /// Python 风格：「Python[ <版本>][, <框架>]」，版本从可执行路径抓。
    Python(&'static str),
}

/// 名字的取法（定稿 R-4）。
enum Naming {
    /// 直接用 exe 名（常驻、内网穿透、Go、.NET、兜底）。
    Exe,
    /// Java：-jar 的 jar 名去版本号，或 spring-boot:run 的 -pl 模块名。
    Java,
    /// Node：cwd 的 package.json name，否则入口脚本名。
    Node,
    /// Python：脚本名，-m 取末段，cwd 的 pyproject.toml name，exe 名。
    Python,
}

/// 类型表的一条：可执行文件、关键字、运行时、分类、label 和名字的取法。
struct Signature {
    /// exe 名或完整可执行路径（args[0]）小写包含任一片段即算；空 = 不看 exe。
    exe: &'static [&'static str],
    /// exe 名（不带路径）小写精确等于任一项即算；空 = 不看。
    /// 给名字短、包含匹配会误伤的运行时用（go：goland、gopls 不算 Go 服务）。
    exe_exact: &'static [&'static str],
    /// 命令行里命中任一关键字即算（带边界判断）；空 = 不看关键字。
    args: &'static [&'static str],
    /// 需要监听端口才算命中（普通 node / python 脚本兜底用，避免一次性脚本全入列表）。
    needs_ports: bool,
    runtime: Runtime,
    category: Category,
    label: LabelSpec,
    naming: Naming,
}

const fn sig(
    exe: &'static [&'static str],
    args: &'static [&'static str],
    needs_ports: bool,
    runtime: Runtime,
    category: Category,
    label: LabelSpec,
    naming: Naming,
) -> Signature {
    Signature {
        exe,
        exe_exact: &[],
        args,
        needs_ports,
        runtime,
        category,
        label,
        naming,
    }
}

/// 类型表：顺序就是匹配顺序，先具体后宽泛。
/// vitepress 排在 vite 前面、常驻排在 go 前面（mongod 的 exe 名里有 go），
/// 都是包含匹配撞车时让更具体的条目先走。
const SIGNATURES: &[Signature] = &[
    // Java / Spring Boot：exe 是 java（路径含 java 或 jdk），跑 jar 或 maven 的 spring-boot:run
    sig(
        &["java", "jdk"],
        &["-jar"],
        false,
        Runtime::Java,
        Category::Backend,
        LabelSpec::JavaSpring,
        Naming::Java,
    ),
    sig(
        &[],
        &["spring-boot:run"],
        false,
        Runtime::Java,
        Category::Backend,
        LabelSpec::JavaSpring,
        Naming::Java,
    ),
    // Node 前端（定稿 R-2 的清单）
    sig(
        &[],
        &["vitepress"],
        false,
        Runtime::Node,
        Category::Frontend,
        LabelSpec::Fixed("VitePress"),
        Naming::Node,
    ),
    sig(
        &[],
        &["vite"],
        false,
        Runtime::Node,
        Category::Frontend,
        LabelSpec::Vite,
        Naming::Node,
    ),
    sig(
        &[],
        &["webpack"],
        false,
        Runtime::Node,
        Category::Frontend,
        LabelSpec::Fixed("Webpack"),
        Naming::Node,
    ),
    sig(
        &[],
        &["next"],
        false,
        Runtime::Node,
        Category::Frontend,
        LabelSpec::Fixed("Next"),
        Naming::Node,
    ),
    sig(
        &[],
        &["nuxt"],
        false,
        Runtime::Node,
        Category::Frontend,
        LabelSpec::Fixed("Nuxt"),
        Naming::Node,
    ),
    sig(
        &[],
        &["astro"],
        false,
        Runtime::Node,
        Category::Frontend,
        LabelSpec::Fixed("Astro"),
        Naming::Node,
    ),
    sig(
        &[],
        &["vue-cli"],
        false,
        Runtime::Node,
        Category::Frontend,
        LabelSpec::Fixed("Vue CLI"),
        Naming::Node,
    ),
    sig(
        &[],
        &["serve"],
        false,
        Runtime::Node,
        Category::Frontend,
        LabelSpec::Fixed("Serve"),
        Naming::Node,
    ),
    sig(
        &[],
        &["docusaurus"],
        false,
        Runtime::Node,
        Category::Frontend,
        LabelSpec::Fixed("Docusaurus"),
        Naming::Node,
    ),
    sig(
        &[],
        &["umi", "umijs"],
        false,
        Runtime::Node,
        Category::Frontend,
        LabelSpec::Fixed("Umi"),
        Naming::Node,
    ),
    // Node 后端框架，加普通 node 服务脚本兜底
    sig(
        &[],
        &["express"],
        false,
        Runtime::Node,
        Category::Backend,
        LabelSpec::Node("Express"),
        Naming::Node,
    ),
    sig(
        &[],
        &["koa"],
        false,
        Runtime::Node,
        Category::Backend,
        LabelSpec::Node("Koa"),
        Naming::Node,
    ),
    sig(
        &[],
        &["nestjs", "nest"],
        false,
        Runtime::Node,
        Category::Backend,
        LabelSpec::Node("Nest"),
        Naming::Node,
    ),
    sig(
        &[],
        &["fastify"],
        false,
        Runtime::Node,
        Category::Backend,
        LabelSpec::Node("Fastify"),
        Naming::Node,
    ),
    sig(
        &["node"],
        &[],
        true,
        Runtime::Node,
        Category::Backend,
        LabelSpec::Node(""),
        Naming::Node,
    ),
    // Python 后端框架，加普通脚本兜底。exe 提示带上框架自身：
    // 虚拟环境里直接跑 ~/.venv/bin/uvicorn 这类裸框架进程，exe 里没有 python 字样
    sig(
        &["python", "uvicorn"],
        &["uvicorn"],
        false,
        Runtime::Python,
        Category::Backend,
        LabelSpec::Python("Uvicorn"),
        Naming::Python,
    ),
    sig(
        &["python", "gunicorn"],
        &["gunicorn"],
        false,
        Runtime::Python,
        Category::Backend,
        LabelSpec::Python("Gunicorn"),
        Naming::Python,
    ),
    sig(
        &["python", "fastapi"],
        &["fastapi"],
        false,
        Runtime::Python,
        Category::Backend,
        LabelSpec::Python("FastAPI"),
        Naming::Python,
    ),
    sig(
        &["python", "flask"],
        &["flask"],
        false,
        Runtime::Python,
        Category::Backend,
        LabelSpec::Python("Flask"),
        Naming::Python,
    ),
    sig(
        &["python", "django"],
        &["django"],
        false,
        Runtime::Python,
        Category::Backend,
        LabelSpec::Python("Django"),
        Naming::Python,
    ),
    sig(
        &["python"],
        &[],
        true,
        Runtime::Python,
        Category::Backend,
        LabelSpec::Python(""),
        Naming::Python,
    ),
    // Docker（容器归属在 Task 11/12 处理，这里只认出运行时）
    sig(
        &["docker"],
        &[],
        false,
        Runtime::Docker,
        Category::Resident,
        LabelSpec::Fixed("Docker"),
        Naming::Exe,
    ),
    // 数据库和中间件（版本号要等 Task 11 的来源数据，这里不带）
    sig(
        &["postgres"],
        &[],
        false,
        Runtime::Resident,
        Category::Resident,
        LabelSpec::Fixed("PostgreSQL"),
        Naming::Exe,
    ),
    sig(
        &["mysql"],
        &[],
        false,
        Runtime::Resident,
        Category::Resident,
        LabelSpec::Fixed("MySQL"),
        Naming::Exe,
    ),
    sig(
        &["redis"],
        &[],
        false,
        Runtime::Resident,
        Category::Resident,
        LabelSpec::Fixed("Redis"),
        Naming::Exe,
    ),
    sig(
        &["mongo"],
        &[],
        false,
        Runtime::Resident,
        Category::Resident,
        LabelSpec::Fixed("MongoDB"),
        Naming::Exe,
    ),
    sig(
        &["nginx"],
        &[],
        false,
        Runtime::Resident,
        Category::Resident,
        LabelSpec::Fixed("nginx"),
        Naming::Exe,
    ),
    sig(
        &["ollama"],
        &[],
        false,
        Runtime::Resident,
        Category::Resident,
        LabelSpec::Fixed("Ollama"),
        Naming::Exe,
    ),
    // Go、.NET：编译型，只认常见的运行时痕迹。go 的 exe 匹配收紧成精确等于：
    // go 工具链长期挂着的进程，和 go run 的编译产物（临时目录里的 main）；
    // goland、gopls 这类名字带 go 的不算，~/go/bin 下的工具也不走包含匹配误判
    Signature {
        exe: &[],
        exe_exact: &["go", "main"],
        args: &[],
        needs_ports: false,
        runtime: Runtime::Go,
        category: Category::Backend,
        label: LabelSpec::Fixed("Go"),
        naming: Naming::Exe,
    },
    sig(
        &[],
        &["go run"],
        false,
        Runtime::Go,
        Category::Backend,
        LabelSpec::Fixed("Go"),
        Naming::Exe,
    ),
    sig(
        &["dotnet"],
        &[],
        false,
        Runtime::Dotnet,
        Category::Backend,
        LabelSpec::Fixed(".NET"),
        Naming::Exe,
    ),
    // 内网穿透
    sig(
        &["frpc", "ngrok", "cloudflared"],
        &[],
        false,
        Runtime::Tunnel,
        Category::Other,
        LabelSpec::Fixed("内网穿透"),
        Naming::Exe,
    ),
];

/// 识别一条进程：None 表示不入列表。
pub fn identify(
    procs: &ProcTable,
    p: &ProcInfo,
    fs: &dyn ProjectFs,
    cache: &mut IdentifyCache,
) -> Option<Identified> {
    // 编辑器和 AI 工具的辅助进程一律不入列表。
    if is_excluded(&p.args) {
        return None;
    }
    // 已识别出的服务的子进程不再单列（如 vite 拉起的 esbuild），跟着根进程走。
    let has_service_ancestor = procs
        .ancestors(p.pid)
        .into_iter()
        .any(|a| SIGNATURES.iter().any(|s| matches_row(s, a)));
    if has_service_ancestor {
        return None;
    }
    // 类型表命中。
    for s in SIGNATURES {
        if !matches_row(s, p) {
            continue;
        }
        let name = match s.naming {
            Naming::Exe => p.exe.clone(),
            Naming::Java => java_name(p),
            Naming::Node => node_name(p, fs, cache),
            Naming::Python => python_name(p, fs, cache),
        };
        let runtime_label = match &s.label {
            LabelSpec::Fixed(text) => (*text).to_string(),
            LabelSpec::JavaSpring => java_spring_label(&p.args),
            LabelSpec::Vite => vite_label(p, fs, cache),
            LabelSpec::Node(framework) => framework_label("Node.js", framework, None),
            LabelSpec::Python(framework) => {
                let version = p.args.first().and_then(|path| python_version(path));
                framework_label("Python", framework, version.as_deref())
            }
        };
        return Some(Identified {
            name,
            runtime: s.runtime,
            category: s.category,
            runtime_label,
        });
    }
    // 兜底：在监听端口，且工作目录在一个带开发清单文件的项目里。
    if !p.ports.is_empty() {
        if let Some(root) = p.cwd.as_deref().and_then(project_root) {
            let has_manifest = MANIFEST_FILES.iter().any(|m| fs.exists(&root.join(m)))
                || fs
                    .read_dir_names(&root)
                    .iter()
                    .any(|name| name.ends_with(".csproj"));
            if has_manifest {
                return Some(Identified {
                    name: p.exe.clone(),
                    runtime: Runtime::Other,
                    category: Category::Other,
                    runtime_label: String::new(),
                });
            }
        }
    }
    None
}

/// 命令行（含可执行路径）拼成一行小写，关键字和排除表都在这一行上匹配。
/// 空格连接既覆盖「逐段包含」，也让 `go run` 这类跨段关键字能命中。
fn command_line(args: &[String]) -> String {
    args.join(" ").to_lowercase()
}

/// 排除表命中：纯包含，宁可错杀编辑器的辅助进程。
fn is_excluded(args: &[String]) -> bool {
    let line = command_line(args);
    EXCLUDED_ARGS.iter().any(|kw| line.contains(kw))
}

/// 关键字命中：行里包含关键字，且关键字两侧不是字母数字。
/// 这样 server 不会撞上 serve、vitest 不会撞上 vite；vue-cli-service 撞 vue-cli、
/// @nestjs/cli 撞 nestjs 这类仍算命中，因为 - @ / 不是字母数字。
fn keyword_hit(line: &str, keyword: &str) -> bool {
    let mut from = 0;
    while let Some(offset) = line[from..].find(keyword) {
        let start = from + offset;
        let end = start + keyword.len();
        let before_free = line[..start]
            .chars()
            .next_back()
            .is_none_or(|c| !c.is_ascii_alphanumeric());
        let after_free = line[end..]
            .chars()
            .next()
            .is_none_or(|c| !c.is_ascii_alphanumeric());
        if before_free && after_free {
            return true;
        }
        // 这个位置两侧被字母数字挡住了，从下一个字节再找
        from = start + 1;
    }
    false
}

/// 类型表的一条是否命中这条进程。
fn matches_row(s: &Signature, p: &ProcInfo) -> bool {
    if s.needs_ports && p.ports.is_empty() {
        return false;
    }
    if !s.exe_exact.is_empty() {
        let exe_low = p.exe.to_lowercase();
        if !s.exe_exact.iter().any(|name| exe_low == *name) {
            return false;
        }
    }
    if !s.exe.is_empty() {
        let exe_low = p.exe.to_lowercase();
        let path_low = p
            .args
            .first()
            .map(|arg| arg.to_lowercase())
            .unwrap_or_default();
        let exe_hit = s
            .exe
            .iter()
            .any(|hint| exe_low.contains(hint) || path_low.contains(hint));
        if !exe_hit {
            return false;
        }
    }
    if s.args.is_empty() {
        return true;
    }
    let line = command_line(&p.args);
    s.args.iter().any(|kw| keyword_hit(&line, kw))
}

/// 「<运行时>[ <版本>][, <框架>]」风格的 label。
fn framework_label(base: &str, framework: &str, version: Option<&str>) -> String {
    let mut label = String::from(base);
    if let Some(v) = version {
        label.push(' ');
        label.push_str(v);
    }
    if !framework.is_empty() {
        label.push_str(", ");
        label.push_str(framework);
    }
    label
}

/// Java 大版本从可执行路径抓：ms-21.0.9 ⇒ 21、temurin-17 ⇒ 17、
/// jdk-17.0.9.jdk ⇒ 17、jdk1.8.0_291 / 1.8 ⇒ 8。抓不到返回 None。
fn java_major(exe_path: &str) -> Option<u32> {
    let low = exe_path.to_lowercase();
    for mark in ["ms-", "temurin-", "jdk-"] {
        if let Some(pos) = low.find(mark) {
            return major_after(&low[pos + mark.len()..]);
        }
    }
    if let Some(pos) = low.find("jdk") {
        return major_after(&low[pos + "jdk".len()..]);
    }
    // 老目录直接叫 1.8 的写法
    low.find("1.8").map(|_| 8)
}

/// 从字符串开头解析主版本号：21.0.9 ⇒ 21；1.8 这类老版本取点后那段 ⇒ 8。
fn major_after(text: &str) -> Option<u32> {
    let digits: String = text.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        return None;
    }
    let first: u32 = digits.parse().ok()?;
    if first != 1 {
        return Some(first);
    }
    let rest = text[digits.len()..].strip_prefix('.')?;
    let second: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    if second.is_empty() {
        return Some(first);
    }
    second.parse().ok()
}

/// 「Java <版本>, Spring Boot」，抓不到版本只写 Java。
fn java_spring_label(args: &[String]) -> String {
    let version = args.first().and_then(|path| java_major(path));
    match version {
        Some(v) => format!("Java {v}, Spring Boot"),
        None => "Java, Spring Boot".to_string(),
    }
}

/// Python 版本从可执行路径抓：python3.11 ⇒ 3.11。python3 这种只有主版本号的
/// 不算（如 miniconda3 下的 python3），返回 None 就只写 Python。
fn python_version(exe_path: &str) -> Option<String> {
    let low = exe_path.to_lowercase();
    let pos = low.find("python")?;
    let after = &low[pos + "python".len()..];
    let major: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
    if major.is_empty() {
        return None;
    }
    let rest = after[major.len()..].strip_prefix('.')?;
    let minor: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    if minor.is_empty() {
        return None;
    }
    Some(format!("{major}.{minor}"))
}

/// 「<框架>, Vite」，框架看 cwd 的 package.json 依赖；认不出就单独 Vite。
fn vite_label(p: &ProcInfo, fs: &dyn ProjectFs, cache: &mut IdentifyCache) -> String {
    let framework = p
        .cwd
        .as_deref()
        .and_then(|cwd| cache.file(fs, &cwd.join("package.json")))
        .and_then(|text| package_json_framework(&text));
    match framework {
        Some(fw) => format!("{fw}, Vite"),
        None => "Vite".to_string(),
    }
}

/// 从 package.json 的 dependencies / devDependencies 里认前端框架。
fn package_json_framework(text: &str) -> Option<&'static str> {
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    for section in ["dependencies", "devDependencies"] {
        let Some(obj) = value.get(section).and_then(|v| v.as_object()) else {
            continue;
        };
        if obj.contains_key("vue") {
            return Some("Vue");
        }
        if obj.contains_key("react") {
            return Some("React");
        }
    }
    None
}

/// 从 JSON 文本里取一个顶层字符串字段（package.json 的 name）。
fn json_string_field(text: &str, field: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    value.get(field)?.as_str().map(str::to_string)
}

/// Java 的服务名：-jar 取 jar 名去版本号，spring-boot:run 取 -pl 的模块名
/// （逗号分隔取第一个），都不行就 exe 名。
fn java_name(p: &ProcInfo) -> String {
    if let Some(idx) = p.args.iter().position(|arg| arg == "-jar") {
        if let Some(jar) = p.args.get(idx + 1) {
            if let Some(stem) = Path::new(jar).file_stem().and_then(|s| s.to_str()) {
                let stripped = strip_version_suffix(stem);
                if !stripped.is_empty() {
                    return stripped.to_string();
                }
            }
        }
    }
    if p.args.iter().any(|arg| arg.contains("spring-boot:run")) {
        if let Some(idx) = p
            .args
            .iter()
            .position(|arg| arg == "-pl" || arg == "--projects")
        {
            if let Some(value) = p.args.get(idx + 1) {
                let first = value.split(',').next().unwrap_or(value);
                if !first.is_empty() {
                    return first.to_string();
                }
            }
        }
    }
    p.exe.clone()
}

/// 去掉名字末尾的版本段：纯数字点段（1.0.0）、数字开头带 SNAPSHOT/final/release
/// 的段、或单独的 SNAPSHOT/final/release 段，从末尾连续去掉，全去掉就不去。
/// 公开给 psmate-daemon 的托管命令兜底名（spec_name）共用：同一个服务
/// `server-SNAPSHOT.jar` 在活行识别和停行恢复两条路上必须得到同一个名字。
pub fn strip_version_suffix(name: &str) -> &str {
    let mut cur = name;
    while let Some(idx) = cur.rfind('-') {
        if !version_like(&cur[idx + 1..]) {
            break;
        }
        cur = &cur[..idx];
        if cur.is_empty() {
            return name;
        }
    }
    cur
}

/// 一段算不算版本号。
fn version_like(seg: &str) -> bool {
    if seg.is_empty() {
        return false;
    }
    // 纯数字和点：1.0.0、17
    if seg.chars().all(|c| c.is_ascii_digit() || c == '.') {
        return true;
    }
    let low = seg.to_lowercase();
    if low == "snapshot" || low == "final" || low == "release" {
        return true;
    }
    // 数字开头带后缀：2.5.0-SNAPSHOT 写成一段的
    seg.chars().next().is_some_and(|c| c.is_ascii_digit())
        && ["snapshot", "final", "release"]
            .iter()
            .any(|kw| low.contains(kw))
}

/// Node 的服务名：cwd 的 package.json 的 name，读不到用入口脚本名去扩展名，
/// 再不行就 exe 名。
fn node_name(p: &ProcInfo, fs: &dyn ProjectFs, cache: &mut IdentifyCache) -> String {
    if let Some(cwd) = p.cwd.as_deref() {
        if let Some(text) = cache.file(fs, &cwd.join("package.json")) {
            if let Some(name) = json_string_field(&text, "name") {
                if !name.is_empty() {
                    return name;
                }
            }
        }
    }
    if let Some(script) = p.args.iter().skip(1).find(|arg| !arg.starts_with('-')) {
        if let Some(stem) = Path::new(script.as_str())
            .file_stem()
            .and_then(|s| s.to_str())
        {
            if !stem.is_empty() {
                return stem.to_string();
            }
        }
    }
    p.exe.clone()
}

/// Python 的服务名：脚本名去扩展名（第一个 .py 结尾的参数），-m 取模块名
/// 最后一段，cwd 有 pyproject.toml 取它的 name，都不行就 exe 名。
fn python_name(p: &ProcInfo, fs: &dyn ProjectFs, cache: &mut IdentifyCache) -> String {
    if let Some(script) = p.args.iter().skip(1).find(|arg| arg.ends_with(".py")) {
        if let Some(stem) = Path::new(script.as_str())
            .file_stem()
            .and_then(|s| s.to_str())
        {
            if !stem.is_empty() {
                return stem.to_string();
            }
        }
    }
    if let Some(idx) = p.args.iter().position(|arg| arg == "-m") {
        if let Some(module) = p.args.get(idx + 1) {
            if let Some(last) = module.rsplit('.').next() {
                if !last.is_empty() {
                    return last.to_string();
                }
            }
        }
    }
    if let Some(cwd) = p.cwd.as_deref() {
        if let Some(text) = cache.file(fs, &cwd.join("pyproject.toml")) {
            if let Some(name) = pyproject_name(&text) {
                return name;
            }
        }
    }
    p.exe.clone()
}

/// 从 pyproject.toml 里抓 [project] 段的 name，不做完整 TOML 解析。
fn pyproject_name(text: &str) -> Option<String> {
    let mut in_project = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_project = trimmed.starts_with("[project]");
            continue;
        }
        if !in_project {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("name") {
            if let Some(value) = rest.trim().strip_prefix('=') {
                let value = value.trim().trim_matches('"').trim_matches('\'');
                if !value.is_empty() {
                    return Some(value.to_string());
                }
            }
        }
    }
    None
}
