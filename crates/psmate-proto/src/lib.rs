//! psmate-proto：守护进程协议与传输层。
//!
//! 职责（对照 AGENTS.md 目录说明）：协议数据类型、错误码、JSON 行编解码、
//! Unix socket 客户端、拉起守护进程、PSMATE_HOME 目录约定。
//! 只做协议和传输，不依赖其他自有 crate。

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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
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

#[cfg(test)]
mod tests {
    #[test]
    fn proto_version_is_one() {
        assert_eq!(super::PROTO_VERSION, 1);
    }
}
