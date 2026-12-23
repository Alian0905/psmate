//! PSMate 壳入口：插件、托盘、桥接线程、前端命令。壳不直接碰进程，
//! 只把前端调用转成守护进程请求、把守护进程推送转成 Tauri 事件
//! （定稿第 5 节架构图）。

pub mod bridge;
pub mod notify;
pub mod shell;
pub mod tray;
pub mod window;

use std::sync::Mutex;

use psmate_proto::daemon_launch::ensure_daemon;
use psmate_proto::paths::PsmateHome;
use psmate_proto::types::{ApiError, Category, ErrorCode, Launcher, Settings};
use psmate_proto::wire::{GroupAction, Request as WireRequest, ResponseData};
use tauri::{Emitter, Manager};

use crate::window::Layout;

/// 前端 bindings.ts 的生成目标（相对本文件）。
#[allow(dead_code)] // 仅测试（bindings 生成）使用
const BINDINGS_TARGET: &str = "../src/lib/bindings.ts";
/// 单次守护进程请求的超时：超了就当连接断开处理。
const CALL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// 当前窗口形态（托盘点击切换，前端经事件同步）。
pub struct AppState {
    layout: Mutex<Layout>,
}

impl AppState {
    fn layout(&self) -> Layout {
        *self.layout.lock().expect("布局锁被毒化")
    }

    fn set_layout(&self, layout: Layout) {
        *self.layout.lock().expect("布局锁被毒化") = layout;
    }
}

/// 启动者显示名（定稿 F-07 的第二层）。
pub fn launcher_label(launcher: &Launcher) -> &'static str {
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

/// 发一个请求给守护进程并等应答（10 秒超时）。每次独立连接：壳不缓存
/// 长连接，事件推送由 bridge 的专用连接负责，两边互不干扰。
fn daemon_call(req: WireRequest) -> Result<ResponseData, ApiError> {
    let home = PsmateHome::from_env();
    let mut client = ensure_daemon(&home)?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(client.call(req));
    });
    rx.recv_timeout(CALL_TIMEOUT).map_err(|_| ApiError {
        code: ErrorCode::DaemonUnavailable,
        message: "守护进程 10 秒内没有回话（daemon_unavailable）。稍后重试，或用 psmate daemon status 看状态。"
            .to_string(),
    })?
}

// ---- 前端命令（capability 最小集，均转发守护进程）----

#[tauri::command]
fn list() -> Result<ResponseData, ApiError> {
    daemon_call(WireRequest::List)
}

#[tauri::command]
fn stop(id: String) -> Result<ResponseData, ApiError> {
    daemon_call(WireRequest::Stop { id })
}

#[tauri::command]
fn start(id: String) -> Result<ResponseData, ApiError> {
    daemon_call(WireRequest::Start { id })
}

#[tauri::command]
fn restart(id: String) -> Result<ResponseData, ApiError> {
    daemon_call(WireRequest::Restart { id })
}

#[tauri::command]
fn logs(id: String, tail: u32) -> Result<ResponseData, ApiError> {
    // follow 的实时推送由 bridge 的 Watch 连接承担（Event::Log），
    // 这条命令只取存量尾部。
    daemon_call(WireRequest::Logs {
        id,
        tail,
        follow: false,
    })
}

#[tauri::command]
fn cleanup_orphans() -> Result<ResponseData, ApiError> {
    daemon_call(WireRequest::CleanupOrphans)
}

#[tauri::command]
fn set_meta(
    id: String,
    name: Option<String>,
    category: Option<Category>,
    group_id: Option<String>,
) -> Result<ResponseData, ApiError> {
    daemon_call(WireRequest::SetMeta {
        id,
        name,
        category,
        group_id,
    })
}

#[tauri::command]
fn ignore(id: String, ignored: bool) -> Result<ResponseData, ApiError> {
    daemon_call(WireRequest::Ignore { id, ignored })
}

#[tauri::command]
fn group_create(name: String) -> Result<ResponseData, ApiError> {
    daemon_call(WireRequest::Groups {
        action: GroupAction::Create { name },
    })
}

#[tauri::command]
fn group_rename(id: String, name: String) -> Result<ResponseData, ApiError> {
    daemon_call(WireRequest::Groups {
        action: GroupAction::Rename { id, name },
    })
}

#[tauri::command]
fn group_delete(id: String) -> Result<ResponseData, ApiError> {
    daemon_call(WireRequest::Groups {
        action: GroupAction::Delete { id },
    })
}

#[tauri::command]
fn settings_get() -> Result<ResponseData, ApiError> {
    daemon_call(WireRequest::GetSettings)
}

#[tauri::command]
fn settings_set(settings: Settings) -> Result<ResponseData, ApiError> {
    daemon_call(WireRequest::SetSettings { settings })
}

#[tauri::command]
fn open_url(url: String) -> Result<(), String> {
    // 只放行 http/https，别的 scheme 一律拒绝（安全约束）。
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err(format!("只支持 http/https 地址，收到：{url}"));
    }
    std::process::Command::new("open")
        .arg(&url)
        .spawn()
        .map(|_| ())
        .map_err(|err| format!("打开浏览器失败：{err}"))
}

#[tauri::command]
fn reveal_project(path: String) -> Result<(), String> {
    std::process::Command::new("open")
        .args(["-R", &path])
        .spawn()
        .map(|_| ())
        .map_err(|err| format!("在 Finder 中显示失败：{err}"))
}

#[tauri::command]
fn tail_in_terminal(path: String) -> Result<(), String> {
    let script =
        shell::apple_script_for_tail(std::path::Path::new(&path)).map_err(|err| err.to_string())?;
    std::process::Command::new("osascript")
        .args(["-e", &script])
        .spawn()
        .map(|_| ())
        .map_err(|err| format!("打开终端失败：{err}"))
}

#[tauri::command]
fn hide_popover(window: tauri::Window) {
    let _ = window.hide();
}

/// 托盘左键点击：在弹窗形态间切换（显示⇄隐藏），落点按托盘图标算。
fn toggle_popover(app: &tauri::AppHandle, tray_rect: window::Rect) {
    let Some(window) = app.get_webview_window("main") else {
        tracing::warn!("主窗口不存在");
        return;
    };
    let showing =
        window.is_visible().unwrap_or(false) && app.state::<AppState>().layout() == Layout::Popover;
    if showing {
        let _ = window.hide();
        return;
    }
    let scale = window
        .current_monitor()
        .ok()
        .flatten()
        .map(|m| m.scale_factor())
        .unwrap_or(2.0);
    let (logical_w, logical_h) = window::layout_size(Layout::Popover);
    let popover = (logical_w * scale, logical_h * scale);
    let screen = window
        .current_monitor()
        .ok()
        .flatten()
        .map(|m| window::Rect {
            x: m.position().x as f64,
            y: m.position().y as f64,
            width: m.size().width as f64,
            height: m.size().height as f64,
        })
        .unwrap_or(window::Rect {
            x: 0.0,
            y: 0.0,
            width: tray_rect.x + tray_rect.width + 400.0,
            height: tray_rect.y + tray_rect.height + 600.0,
        });
    let (x, y) = window::popover_position(tray_rect, popover, screen);
    let _ = window.set_decorations(false);
    let _ = window.set_size(tauri::PhysicalSize::new(popover.0 as u32, popover.1 as u32));
    let _ = window.set_position(tauri::PhysicalPosition::new(x as i32, y as i32));
    let _ = window.set_always_on_top(true);
    let _ = window.set_skip_taskbar(true);
    let _ = window.show();
    let _ = window.set_focus();
    app.state::<AppState>().set_layout(Layout::Popover);
    let _ = app.emit("psmate://layout", "popover");
}

/// 托盘菜单「显示主窗口」：主窗口形态，上次位置。
fn show_main_window(app: &tauri::AppHandle) {
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    let _ = window.set_decorations(true);
    let _ = window.set_always_on_top(false);
    let _ = window.set_skip_taskbar(false);
    let (w, h) = window::layout_size(Layout::Window);
    let _ = window.set_size(tauri::LogicalSize::new(w, h));
    let _ = window.show();
    let _ = window.set_focus();
    app.state::<AppState>().set_layout(Layout::Window);
    let _ = app.emit("psmate://layout", "window");
}

/// 前端 bindings.ts 由此生成：命令清单与 generate_handler 保持一致由测试钉住。
/// 返回的 `&'static str` 成立：清单来自 include_str 的程序自身源码，生命周期静态。
#[allow(dead_code)] // 仅 bindings 生成测试使用
fn command_names() -> Vec<&'static str> {
    let source = include_str!("lib.rs");
    // 锚点带 tauri:: 前缀：跳过本函数自身源码里的同名字符串字面量，
    // 否则提取出来的是垃圾（实测）。
    let anchor = "tauri::generate_handler![";
    // rfind：跳过本函数源码里的同名字面量（它在文件前部，真调用在后部）。
    let start = source.rfind(anchor).expect("找不到 generate_handler! 清单");
    let end = source[start..]
        .find(']')
        .expect("generate_handler! 清单没有闭合")
        + start;
    source[start + anchor.len()..end]
        .split(',')
        .map(|piece| piece.trim())
        .filter(|piece| !piece.is_empty())
        .collect()
}

/// 渲染前端 bindings.ts（invoke 包装，类型在 Task 2 消费时补严）。
#[allow(dead_code)] // 仅 bindings 生成测试使用
fn render_bindings(names: &[&str]) -> String {
    let mut out = String::from(
        "// 本文件由 src-tauri 的测试自动生成（cargo test -p psmate-app），\n// 手改会被覆盖。命令清单以 lib.rs 的 generate_handler! 为准。\nimport { invoke } from \"@tauri-apps/api/core\";\n\n",
    );
    for name in names {
        let snake = name;
        let camel = to_camel_case(snake);
        out.push_str(&format!(
            "export function {camel}(...args: Parameters<typeof invoke<typeof {snake}>>): ReturnType<typeof invoke<typeof {snake}>> {{\n  return invoke(\"{snake}\", ...args);\n}}\n\n"
        ));
    }
    out
}

#[allow(dead_code)] // 仅 bindings 生成测试使用
fn to_camel_case(snake: &str) -> String {
    let mut out = String::new();
    for (index, part) in snake.split('_').enumerate() {
        // 后续段首字母大写；字符迭代只在大写时才前进，否则整个 part 原样
        // 追加——不然首字符会被吞掉（实测 "cleanup" ⇒ "leanup"）。
        if index > 0 {
            let mut chars = part.chars();
            if let Some(first) = chars.next() {
                out.extend(first.to_uppercase());
                out.push_str(chars.as_str()); // 推剩余部分，别把首字母重复推
                continue;
            }
        }
        out.push_str(part);
    }
    out
}

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
            // 第二次启动：把已存在的窗口调到前台。
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.show();
                let _ = window.set_focus();
            }
        }))
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .manage(AppState {
            layout: Mutex::new(Layout::Window),
        })
        .on_window_event(|window, event| {
            // 弹窗失焦自动收起（定稿 P-2）；主窗口不收。
            if let tauri::WindowEvent::Focused(false) = event {
                if window.is_visible().unwrap_or(false) {
                    let layout = window.app_handle().state::<AppState>().layout();
                    if layout == Layout::Popover {
                        let _ = window.hide();
                    }
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            list,
            stop,
            start,
            restart,
            logs,
            cleanup_orphans,
            set_meta,
            ignore,
            group_create,
            group_rename,
            group_delete,
            settings_get,
            settings_set,
            open_url,
            reveal_project,
            tail_in_terminal,
            hide_popover
        ])
        .setup(|app| {
            let handle = app.handle().clone();
            let home = PsmateHome::from_env();
            bridge::spawn(handle.clone(), home);
            tray::create(&handle)?;
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("PSMate 起不来");
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 命令清单变化时自动重写 src/lib/bindings.ts；内容不一致则失败，
    /// 提醒重新生成并检查前端调用点。
    #[test]
    fn generated_bindings_are_up_to_date() {
        let names = command_names();
        assert!(!names.is_empty(), "generate_handler! 清单不该为空");
        let expected = render_bindings(&names);
        let path = std::path::Path::new(BINDINGS_TARGET);
        if !path.exists() {
            std::fs::write(path, &expected).expect("写入 bindings.ts 失败");
            panic!("src/lib/bindings.ts 首次生成，请过目后提交");
        }
        let actual = std::fs::read_to_string(path).expect("读取 bindings.ts 失败");
        assert_eq!(actual, expected, "src/lib/bindings.ts 与命令清单不同步：重跑 cargo test -p psmate-app 重新生成，并检查前端调用点");
    }

    #[test]
    fn command_list_matches_plan() {
        let names = command_names();
        for expected in [
            "list",
            "stop",
            "start",
            "restart",
            "logs",
            "cleanup_orphans",
            "set_meta",
            "ignore",
            "group_create",
            "group_rename",
            "group_delete",
            "settings_get",
            "settings_set",
            "open_url",
            "reveal_project",
            "tail_in_terminal",
        ] {
            assert!(names.contains(&expected), "缺命令 {expected}");
        }
    }

    #[test]
    fn camel_case_converts() {
        assert_eq!(to_camel_case("cleanup_orphans"), "cleanupOrphans");
        assert_eq!(to_camel_case("list"), "list");
    }
}
