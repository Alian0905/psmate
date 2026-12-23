//! Homebrew 服务来源：`brew services list --json`（纯 JSON 数组，ADR-0002
//! 决策四）。超时 1.5 秒。brew 不在非交互 shell 的 PATH 里，按
//! `$PSMATE_BREW` → `/opt/homebrew/bin/brew` → `/usr/local/bin/brew` 找。

use std::path::Path;
use std::time::Duration;

use crate::collect::BrewService;

/// brew 的超时：1.5 秒（ADR-0002 决策三的实测修正值）。
pub const BREW_TIMEOUT: Duration = Duration::from_millis(1500);

/// `brew services list --json` 的参数。
pub(crate) const BREW_ARGS: &[&str] = &["services", "list", "--json"];

/// brew 的可执行路径：按约定顺序找第一个存在的；都不存在返回 None
/// （调用方记 Unavailable("brew 不在常见路径")）。
pub(crate) fn brew_path() -> Option<String> {
    let mut candidates: Vec<String> = Vec::new();
    if let Ok(from_env) = std::env::var("PSMATE_BREW") {
        if !from_env.is_empty() {
            candidates.push(from_env);
        }
    }
    candidates.push("/opt/homebrew/bin/brew".into());
    candidates.push("/usr/local/bin/brew".into());
    candidates.into_iter().find(|p| Path::new(p).exists())
}

/// 解析 `brew services list --json`（纯 JSON 数组，没有注释行）。解析失败
/// 返回空列表。
pub fn parse_brew_services(json: &str) -> Vec<BrewService> {
    let Ok(items) = serde_json::from_str::<Vec<serde_json::Value>>(json) else {
        return Vec::new();
    };
    items
        .into_iter()
        .map(|value| BrewService {
            name: crate::collect::docker::str_field(&value, "name"),
            running: value
                .get("status")
                .and_then(|s| s.as_str())
                .is_some_and(|s| s == "started"),
            pid: value.get("pid").and_then(|p| p.as_i64()).map(|p| p as i32),
        })
        .collect()
}
