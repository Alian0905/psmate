//! 协议数据类型：快照里的服务行、日志、来源状态，加上错误码。
//!
//! 从原 lib.rs 收编的九个类型（Runtime、Category、Launcher、Warning、Level、
//! Lang、MenuBarMode、Settings、Group）序列化行为保持不变，core 不用改。

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// 服务的运行时类型，识别阶段按类型表命中。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Runtime {
    Java,
    Node,
    Python,
    Go,
    Dotnet,
    Docker,
    Resident,
    Tunnel,
    Other,
}

/// 服务分类：前端、后端、常驻、其他（定稿 R-2）。
/// JsonSchema 供 psmate-core 的 state.json schema 使用。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    Frontend,
    Backend,
    Resident,
    Other,
}

/// 谁拉起的服务（定稿 R-6），判定规则见 ADR-0002 决策五的 `LAUNCHER_RULES`。
/// 会话类（Codex 到 Terminal）的锚点进程没了就是孤儿（定稿 R-7）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Launcher {
    Codex,
    /// 派生的 snake_case 是 z_code，协议里显式用 zcode。
    #[serde(rename = "zcode")]
    ZCode,
    ClaudeCode,
    Idea,
    /// 派生的 snake_case 是 vs_code，协议里显式用 vscode。
    #[serde(rename = "vscode")]
    VsCode,
    Terminal,
    Docker,
    System,
    Unknown,
}

/// 告警（定稿 R-9）：端口被占、重复实例、孤儿进程、非 0 退出。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Warning {
    PortInUse { port: u16 },
    Duplicate { count: u32 },
    Orphan,
    Exited { code: i32 },
}

/// 日志行级别：错误、警告、普通（判定规则在 psmate-core 的 level_of）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    Error,
    Warn,
    Info,
}

/// 界面语言：跟随系统 locale，以 zh 开头是中文，否则英文。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Lang {
    Zh,
    En,
}

impl Lang {
    /// 从 locale 字符串判断语言：以 "zh" 开头（不分大小写）⇒ 中文，
    /// 其余包括空串都按英文。
    pub fn from_locale(s: &str) -> Lang {
        if s.len() >= 2 && s.as_bytes()[..2].eq_ignore_ascii_case(b"zh") {
            Lang::Zh
        } else {
            Lang::En
        }
    }
}

/// 菜单栏显示模式（定稿第 7 节）：两者都显示、只显示计数、只显示内存。
/// 默认两者都显示。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MenuBarMode {
    #[default]
    Both,
    Count,
    Mem,
}

/// 应用设置。Default 是定稿第 7 节的默认值：登录启动、新服务通知开、
/// 菜单栏两者都显示、日志保留 7 天；也是 state.json 里缺字段时的取值来源。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Settings {
    /// 登录时自动启动 PSMate。
    pub login_item: bool,
    /// 有新服务出现时发通知。
    pub notify_new: bool,
    /// 菜单栏显示模式。
    pub menubar_mode: MenuBarMode,
    /// 日志保留天数，取值限定 3、7、14、30（校验在 psmate-core 的 state::parse）。
    pub log_retention_days: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            login_item: true,
            notify_new: true,
            menubar_mode: MenuBarMode::Both,
            log_retention_days: 7,
        }
    }
}

/// 服务分组：id 是稳定标识，name 是显示名。分组只用于筛选，不影响服务本身。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Group {
    /// 分组的稳定标识。
    pub id: String,
    /// 分组的显示名。
    pub name: String,
}

/// 列表里的一行服务（定稿 F-02、F-07、F-09 需要的字段）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Service {
    /// 稳定键：sha256(项目根目录或工作目录 + 服务名) 前 8 位十六进制（定稿 R-3）。
    pub id: String,
    /// 服务名（定稿 R-4）。
    pub name: String,
    /// 项目名：git 仓库根目录名，找不到就没有。
    pub project: Option<String>,
    /// 项目根目录的真实路径（Finder 显示/终端 tail 用）；常驻和容器没有。
    pub project_dir: Option<String>,
    /// 当前生效的分类（手动改过就是手动值，否则是自动识别值）。
    pub category: Category,
    /// 用户手动改过的分类；None 表示按自动识别算。
    pub category_manual: Option<Category>,
    /// 所在分组的 id；没分组就是 None。
    pub group_id: Option<String>,
    /// 当前状态（定稿 R-11）。
    pub state: ServiceState,
    /// 运行时类型。
    pub runtime: Runtime,
    /// 给人看的运行时描述，如 "Java 21, Spring Boot"。
    pub runtime_label: String,
    /// 谁拉起的（定稿 R-6）。
    pub launcher: Launcher,
    /// 谁起的/来源。所有行都填：brew 为 Homebrew、容器为 Docker、其余为启动者显示名。
    pub via: Option<String>,
    /// 启动时刻，毫秒。停过的行保留最后一次的值。
    pub started_at_ms: i64,
    /// 停止时刻，毫秒；还在跑就是 None。
    pub stopped_at_ms: Option<i64>,
    /// 进程号；容器、brew 服务或已退出的行可能是 None。
    pub pid: Option<i32>,
    /// 监听中的 TCP 端口；还没监听就是 None。
    pub port: Option<u16>,
    /// 内存占用（字节），RSS 近似值。
    pub mem_bytes: u64,
    /// 是否 psmate 托管。
    pub managed: bool,
    /// 能否重启、启动：只有托管过的才是 true（定稿 R-8）。
    pub restartable: bool,
    /// 日志来源和拿不到时的原因（定稿 R-8）。
    pub log_source: LogSource,
    /// 行上告警（定稿 R-9）。
    pub warnings: Vec<Warning>,
    /// 刚发现的新服务，9 秒后消失（定稿 F-01）。
    pub is_new: bool,
    /// 完整命令行；容器、brew 服务可能拿不到。
    pub cmd: Option<String>,
}

/// 服务状态（定稿 R-11）：启动中、运行中、已停止、异常退出。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ServiceState {
    Starting,
    Running,
    Stopped,
    Failed,
}

/// 日志来源，从高到低（定稿 R-8）：托管、重定向到的文件、docker logs、拿不到。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LogSource {
    /// psmate 托管：内存留一份，同时写文件。
    Managed,
    /// 标准输出或标准错误被重定向到的文件。
    File { path: String },
    /// 用 `docker logs` 取。
    Docker,
    /// 拿不到。任务书里这个变体叫 None，为避免和 Option::None 混淆改名
    /// Unavailable，序列化值保持 "unavailable" 不变。按启动者给原因：
    /// IDEA 的是"输出留在 IDEA 的控制台里"，终端的是"输出在原来那个终端窗口里"。
    Unavailable { reason: String },
}

/// 一份快照：某一轮采样看到的全量状态。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Snapshot {
    /// 生成这份快照时的协议版本。
    pub proto_version: u32,
    /// 快照序号，守护进程每轮采样加一，客户端用来判断新旧。
    pub seq: u64,
    /// 采样时刻，毫秒。
    pub sampled_at_ms: i64,
    /// 按启动时间从新到旧（定稿 R-12）。
    pub services: Vec<Service>,
    /// 全部分组。
    pub groups: Vec<Group>,
    /// 各外部来源的状态，键如 "docker"、"brew"（定稿 G-04）。
    pub sources: BTreeMap<String, SourceStatus>,
}

/// 一行日志。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LogLine {
    /// 到达时刻，毫秒。
    pub t_ms: i64,
    /// 级别。
    pub level: Level,
    /// 原文一行，不带换行。
    pub text: String,
}

/// 子进程的输出流。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Stream {
    Stdout,
    Stderr,
}

/// 外部来源这一轮采到的状态：正常，或不可用加原因。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SourceStatus {
    Ok,
    Unavailable(String),
}

/// 回收孤儿的结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CleanupReport {
    /// 停掉了几个。
    pub stopped: usize,
    /// 释放的内存合计（字节）。
    pub freed_bytes: u64,
}

/// 错误码（定稿第 6 节），固定一组，序列化是 snake_case。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Error)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    NotFound,
    NotManaged,
    Ambiguous,
    DaemonUnavailable,
    LogUnavailable,
    InvalidArgument,
    UnsupportedStateVersion,
    SpawnFailed,
    Internal,
}

impl ErrorCode {
    /// 错误码的 snake_case 写法，和序列化值一致，供命令行打印。
    pub fn as_str(&self) -> &'static str {
        match self {
            ErrorCode::NotFound => "not_found",
            ErrorCode::NotManaged => "not_managed",
            ErrorCode::Ambiguous => "ambiguous",
            ErrorCode::DaemonUnavailable => "daemon_unavailable",
            ErrorCode::LogUnavailable => "log_unavailable",
            ErrorCode::InvalidArgument => "invalid_argument",
            ErrorCode::UnsupportedStateVersion => "unsupported_state_version",
            ErrorCode::SpawnFailed => "spawn_failed",
            ErrorCode::Internal => "internal",
        }
    }

    /// 每个错误码的标准中文提示：一句话说清出了什么事，再给下一步怎么办。
    /// 具体的 ApiError 可以带更细的 message，但下一步指引以这里为准。
    pub fn guidance(&self) -> &'static str {
        match self {
            ErrorCode::NotFound => {
                "找不到这个服务（not_found）。先跑 psmate ls 确认还在不在，照列表里的键或名字重试。"
            }
            ErrorCode::NotManaged => {
                "这个服务不是 psmate 启动的（not_managed）。重启、启动只对托管服务开放，请在原来的 IDE 或终端里操作。"
            }
            ErrorCode::Ambiguous => {
                "有多个同名服务（ambiguous）。跑 psmate ls 看各自的键，改用键来操作。"
            }
            ErrorCode::DaemonUnavailable => {
                "连不上守护进程（daemon_unavailable）。先跑 psmate daemon start，或直接用 psmate 命令会自动拉起。"
            }
            ErrorCode::LogUnavailable => {
                "拿不到这个服务的日志（log_unavailable）。托管的用 psmate logs <键>；IDEA 启动的输出在 IDEA 控制台里，终端启动的在原来那个终端窗口里。"
            }
            ErrorCode::InvalidArgument => {
                "参数不对（invalid_argument）。用 psmate --help 查看各命令的参数写法。"
            }
            ErrorCode::UnsupportedStateVersion => {
                "state.json 的版本比当前程序新（unsupported_state_version）。升级 PSMate 后再试；程序不会改动这个文件。"
            }
            ErrorCode::SpawnFailed => {
                "命令没能启动（spawn_failed）。检查命令是否存在、路径是否正确，再重试。"
            }
            ErrorCode::Internal => {
                "内部错误（internal）。带上完整输出反馈给维护者，或稍后重试。"
            }
        }
    }
}

impl std::fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// 协议层的操作错误：错误码加一句给人看的话。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Error)]
pub struct ApiError {
    /// 错误码，客户端按它决定退出码和后续动作。
    pub code: ErrorCode,
    /// 给人看的说明，写清下一步怎么办；为空时按 code 用标准提示。
    pub message: String,
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.message.is_empty() {
            write!(f, "{}", self.code.guidance())
        } else {
            write!(f, "{}", self.message)
        }
    }
}

impl ApiError {
    /// 用错误码的标准提示构造，提示里写明下一步怎么办。
    pub fn new(code: ErrorCode) -> ApiError {
        ApiError {
            code,
            message: code.guidance().to_string(),
        }
    }
}
