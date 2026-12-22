//! psmate-proto：守护进程协议与传输层。
//!
//! 职责（对照 AGENTS.md 目录说明）：协议数据类型、错误码、JSON 行编解码、
//! Unix socket 客户端、拉起守护进程、PSMATE_HOME 目录约定。
//! 只做协议和传输，不依赖其他自有 crate。

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// 协议版本号。客户端和守护进程用它核对是否兼容。
pub const PROTO_VERSION: u32 = 1;

/// 服务的运行时类型，识别阶段按类型表命中。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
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
/// Task 9 收进 types.rs。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Launcher {
    Codex,
    ZCode,
    ClaudeCode,
    Idea,
    VsCode,
    Terminal,
    Docker,
    System,
    Unknown,
}

/// 告警（定稿 R-9）：端口被占、重复实例、孤儿进程、非 0 退出。
/// Task 9 收进 types.rs。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Warning {
    PortInUse { port: u16 },
    Duplicate { count: u32 },
    Orphan,
    Exited { code: i32 },
}

/// 日志行级别：错误、警告、普通（判定规则在 psmate-core 的 level_of）。
/// Task 9 收进 types.rs。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    Error,
    Warn,
    Info,
}

/// 界面语言：跟随系统 locale，以 zh 开头是中文，否则英文。
/// Task 9 收进 types.rs。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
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

#[cfg(test)]
mod tests {
    #[test]
    fn proto_version_is_one() {
        assert_eq!(super::PROTO_VERSION, 1);
    }
}
