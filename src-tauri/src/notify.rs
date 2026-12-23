//! 系统通知的决策逻辑（纯计算，单测覆盖）+ 发送（bridge 里调用插件）。
//! 规则（定稿 P-1/F-11）：连接后第一份快照只登记不通知；之后出现带
//! `is_new` 的新键、且设置里 notify_new 开着，才通知。

use std::collections::HashSet;

use psmate_proto::types::{Service, ServiceState, Settings, Snapshot};

/// 本轮该弹通知的服务。
pub fn decisions(
    seen: &mut HashSet<String>,
    snap: &Snapshot,
    settings: &Settings,
    first_snapshot: bool,
) -> Vec<Service> {
    // 首份快照：只登记已有服务，一个都不通知（不然每次启动都轰炸一遍）。
    let fresh: Vec<Service> = snap
        .services
        .iter()
        .filter(|s| s.is_new && matches!(s.state, ServiceState::Starting | ServiceState::Running))
        .filter(|s| !seen.contains(&s.id))
        .cloned()
        .collect();
    for s in &fresh {
        seen.insert(s.id.clone());
    }
    if first_snapshot {
        return Vec::new();
    }
    if !settings.notify_new {
        return Vec::new();
    }
    fresh
}

#[cfg(test)]
mod tests {
    use super::*;
    use psmate_proto::types::ServiceState;

    fn snap(ids: &[&str]) -> Snapshot {
        Snapshot {
            proto_version: psmate_proto::PROTO_VERSION,
            seq: 1,
            sampled_at_ms: 0,
            services: ids
                .iter()
                .map(|id| Service {
                    id: id.to_string(),
                    name: id.to_string(),
                    project: None,
                    project_dir: None,
                    category: psmate_proto::types::Category::Other,
                    category_manual: None,
                    group_id: None,
                    state: ServiceState::Running,
                    runtime: psmate_proto::types::Runtime::Other,
                    runtime_label: String::new(),
                    launcher: psmate_proto::types::Launcher::Unknown,
                    via: None,
                    started_at_ms: 0,
                    stopped_at_ms: None,
                    pid: None,
                    port: None,
                    mem_bytes: 0,
                    managed: false,
                    restartable: false,
                    log_source: psmate_proto::types::LogSource::Unavailable {
                        reason: String::new(),
                    },
                    warnings: Vec::new(),
                    is_new: true,
                    cmd: None,
                })
                .collect(),
            groups: Vec::new(),
            sources: Default::default(),
        }
    }

    fn settings(notify: bool) -> Settings {
        Settings {
            notify_new: notify,
            ..Settings::default()
        }
    }

    #[test]
    fn first_snapshot_marks_no_notify() {
        let mut seen = HashSet::new();
        let out = decisions(&mut seen, &snap(&["a", "b"]), &settings(true), true);
        assert!(out.is_empty(), "首份快照不应通知");
        assert_eq!(seen.len(), 2, "首份快照应把已有服务登记进 seen");
    }

    #[test]
    fn is_new_service_notifies() {
        let mut seen = HashSet::new();
        let _ = decisions(&mut seen, &snap(&["a"]), &settings(true), true);
        // 上一轮只有 a；这一轮出现 b ⇒ 通知 b。
        let out = decisions(&mut seen, &snap(&["a", "b"]), &settings(true), false);
        assert_eq!(out.iter().map(|s| s.id.clone()).collect::<Vec<_>>(), ["b"]);
    }

    #[test]
    fn disabled_setting_no_notify() {
        let mut seen = HashSet::new();
        let _ = decisions(&mut seen, &snap(&["a"]), &settings(true), true);
        let out = decisions(&mut seen, &snap(&["a", "b"]), &settings(false), false);
        assert!(out.is_empty(), "notify_new 关闭时不该通知");
        assert!(seen.contains("b"), "登记照常（下次开关打开也不重复通知）");
    }
}
