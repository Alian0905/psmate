//! 托盘：标题/图标的纯计算（单测覆盖）+ 真实托盘的组装。
//! 标题按设置给「数量 · 内存」「只数量」「只内存」；任意服务带告警，
//! 图标切到告警态（定稿 P-1）。

use psmate_proto::types::{MenuBarMode, ServiceState, Snapshot};
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TrayIconKind {
    Normal,
    Warning,
}

/// 由快照算托盘标题和图标状态。在跑 = Starting/Running；内存合计交给
/// core 的 fmt_mb（486 MB / 1.8 GB 口径，与列表一致）。
pub fn tray_view(snap: &Snapshot, mode: MenuBarMode) -> (TrayIconKind, String) {
    let running: Vec<&psmate_proto::types::Service> = snap
        .services
        .iter()
        .filter(|s| matches!(s.state, ServiceState::Starting | ServiceState::Running))
        .collect();
    let n = running.len();
    let mem = psmate_core::format::fmt_mb(running.iter().map(|s| s.mem_bytes).sum());
    let title = match mode {
        MenuBarMode::Both => format!("{n} · {mem}"),
        MenuBarMode::Count => n.to_string(),
        MenuBarMode::Mem => mem,
    };
    let warn = snap.services.iter().any(|s| !s.warnings.is_empty());
    let kind = if warn {
        TrayIconKind::Warning
    } else {
        TrayIconKind::Normal
    };
    (kind, title)
}

// ---- 运行时组装（以下不在纯计算测试覆盖内，走原生冒烟）----

/// 组装菜单栏托盘：模板圆点图标、左键开合弹窗、右键菜单（显示主窗口 /
/// 退出）。标题和告警态由 bridge 的快照推送刷新（[`update_from_snapshot`]）。
pub fn create(app: &tauri::AppHandle) -> tauri::Result<()> {
    use tauri::menu::{Menu, MenuItem};
    use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

    let show = MenuItem::with_id(app, "show", "显示主窗口", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "退出 PSMate", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show, &quit])?;
    let tray_img = tauri::image::Image::from_bytes(include_bytes!("../icons/tray.png"))
        .expect("内置托盘图标应是合法 PNG");
    let _tray = TrayIconBuilder::with_id("main-tray")
        .icon_templated(tray_img)
        .tooltip("PSMate")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "show" => crate::show_main_window(app),
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            // 只认左键抬起：弹窗开合交给 lib.rs 的 toggle_popover。
            if let TrayIconEvent::Click {
                id: _,
                position: _,
                rect,
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
            } = event
            {
                // tray 事件的 position/size 是 Physical/Logical 的枚举，
                // macOS 托盘事件报的是物理像素。
                let (pos, size) = match (rect.position, rect.size) {
                    (tauri::Position::Physical(p), tauri::Size::Physical(s)) => {
                        ((p.x as f64, p.y as f64), (s.width as f64, s.height as f64))
                    }
                    (tauri::Position::Logical(p), tauri::Size::Logical(s)) => {
                        ((p.x, p.y), (s.width, s.height))
                    }
                    _ => ((0.0, 0.0), (0.0, 0.0)),
                };
                let tray_rect = crate::window::Rect {
                    x: pos.0,
                    y: pos.1,
                    width: size.0,
                    height: size.1,
                };
                crate::toggle_popover(tray.app_handle(), tray_rect);
            }
        })
        .build(app)?;
    Ok(())
}

/// 快照到达后刷新托盘标题和告警态（bridge 线程调用）。
pub fn update_from_snapshot(app: &tauri::AppHandle, snap: &Snapshot, mode: MenuBarMode) {
    let Some(tray) = app.tray_by_id("main-tray") else {
        return;
    };
    let (kind, title) = tray_view(snap, mode);
    let _ = tray.set_title(Some(title));
    // 告警态：换成非模板的实心色点（模板图在菜单栏里只能是单色）；
    // set_icon_templated 一次设置图标和模板标记。
    if kind == TrayIconKind::Warning {
        // 告警态：非模板的实心色点（模板图在菜单栏里只能是单色）。
        if let Ok(icon) = tauri::image::Image::from_bytes(include_bytes!("../icons/32x32.png")) {
            let _ = tray.set_icon(Some(icon));
            let _ = tray.set_icon_templated(None);
        }
    } else if let Ok(icon) = tauri::image::Image::from_bytes(include_bytes!("../icons/tray.png")) {
        let _ = tray.set_icon_templated(Some(icon));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use psmate_proto::types::{Service, ServiceState, Warning};

    fn sample_snapshot(services: Vec<Service>) -> Snapshot {
        Snapshot {
            proto_version: psmate_proto::PROTO_VERSION,
            seq: 1,
            sampled_at_ms: 0,
            services,
            groups: Vec::new(),
            sources: Default::default(),
        }
    }

    fn service(name: &str, state: ServiceState, mem: u64, warnings: Vec<Warning>) -> Service {
        Service {
            id: name.to_string(),
            name: name.to_string(),
            project: None,
            project_dir: None,
            category: psmate_proto::types::Category::Other,
            category_manual: None,
            group_id: None,
            state,
            runtime: psmate_proto::types::Runtime::Other,
            runtime_label: String::new(),
            launcher: psmate_proto::types::Launcher::Unknown,
            via: None,
            started_at_ms: 0,
            stopped_at_ms: None,
            pid: None,
            port: None,
            mem_bytes: mem,
            managed: false,
            restartable: false,
            log_source: psmate_proto::types::LogSource::Unavailable {
                reason: String::new(),
            },
            warnings,
            is_new: false,
            cmd: None,
        }
    }

    fn running(name: &str, mem: u64) -> Service {
        service(name, ServiceState::Running, mem, Vec::new())
    }

    #[test]
    fn tray_title_follows_mode() {
        let snapshot = sample_snapshot(vec![
            running("a", 486 * 1024 * 1024),
            running("b", 100 * 1024 * 1024),
            service("c", ServiceState::Stopped, 0, Vec::new()),
        ]);
        assert_eq!(tray_view(&snapshot, MenuBarMode::Both).1, "2 · 614 MB");
        assert_eq!(tray_view(&snapshot, MenuBarMode::Count).1, "2");
        assert_eq!(tray_view(&snapshot, MenuBarMode::Mem).1, "614 MB");

        // 全停：0 个在跑，内存 0 MB（定稿口径「0 · 0 MB」）。
        let empty = sample_snapshot(vec![service("x", ServiceState::Stopped, 0, Vec::new())]);
        assert_eq!(tray_view(&empty, MenuBarMode::Both).1, "0 · 0 MB");
    }

    #[test]
    fn tray_warns_on_any_warning() {
        let warn_row = service(
            "dup",
            ServiceState::Running,
            10 * 1024 * 1024,
            vec![Warning::Duplicate { count: 2 }],
        );
        let snapshot = sample_snapshot(vec![running("ok", 1), warn_row]);
        assert_eq!(
            tray_view(&snapshot, MenuBarMode::Count).0,
            TrayIconKind::Warning
        );

        let clean = sample_snapshot(vec![running("ok", 1)]);
        assert_eq!(
            tray_view(&clean, MenuBarMode::Count).0,
            TrayIconKind::Normal
        );
    }
}
