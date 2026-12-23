//! 桥接线程：壳和守护进程之间唯一的长连接。启动时把守护进程拉起来，
//! 发 Watch 订阅，把快照/日志事件转成 Tauri 事件推给前端；断线按
//! 1/2/5 秒退避重连（定稿 AC-09）。系统通知的决策在 notify.rs，
//! 发送在这里（插件要求 AppHandle）。

use std::collections::HashSet;

use psmate_proto::daemon_launch::ensure_daemon;
use psmate_proto::paths::PsmateHome;
use psmate_proto::types::{Settings, Snapshot};
use psmate_proto::wire::{Event, FromServer, Request, Response, ResponseData};
use tauri::Emitter;

/// 事件名，前端 `listen` 用。
pub const EV_SNAPSHOT: &str = "psmate://snapshot";
pub const EV_LOG: &str = "psmate://log";
pub const EV_CONNECTION: &str = "psmate://connection";

/// 断线重连的退避序列（秒），走完停在 5 秒。
const RECONNECT_BACKOFF: &[u64] = &[1, 2, 5];

pub fn spawn(app: tauri::AppHandle, home: PsmateHome) {
    let spawned = std::thread::Builder::new()
        .name("psmate-bridge".to_string())
        .spawn(move || run(app, home));
    if let Err(err) = spawned {
        tracing::error!("桥接线程起不来（{err}），界面将一直显示连接断开");
    }
}

fn run(app: tauri::AppHandle, home: PsmateHome) {
    let mut attempt = 0usize;
    loop {
        match connect_and_pump(&app, &home) {
            Ok(()) => {
                // run_connected 只有 Shutdown/进程退出才会正常返回。
                return;
            }
            Err(err) => {
                tracing::warn!("桥接断开（{err}），准备重连");
                let _ = app.emit(EV_CONNECTION, "offline");
            }
        }
        let wait = RECONNECT_BACKOFF[attempt.min(RECONNECT_BACKOFF.len() - 1)];
        attempt += 1;
        std::thread::sleep(std::time::Duration::from_secs(wait));
    }
}

/// 连上之后的长驻循环：发 Watch + GetSettings，收事件转发给前端。
/// 返回 Err 表示连接断了（调用方重连）；Ok 表示应该停机。
fn connect_and_pump(app: &tauri::AppHandle, home: &PsmateHome) -> Result<(), String> {
    let mut client = ensure_daemon(home).map_err(|err| format!("拉起守护进程失败：{err}"))?;
    let _ = app.emit(EV_CONNECTION, "online");

    client.send(Request::Watch);
    // send 没有返回值（错误延迟到下次读暴露），这里无可清理。
    client.send(Request::GetSettings);

    let mut seen: HashSet<String> = HashSet::new();
    let mut first_snapshot = true;
    let mut settings = Settings::default();

    loop {
        let from_server = client
            .next()
            .map_err(|err| format!("读守护进程消息失败：{err}"))?;
        match from_server {
            FromServer::Event(Event::Snapshot(snap)) => {
                let snap: Snapshot = *snap;
                announce_new_services(app, &mut seen, &snap, &settings, first_snapshot);
                first_snapshot = false;
                let _ = app.emit(EV_SNAPSHOT, &snap);
            }
            FromServer::Event(Event::Log { id, lines }) => {
                let _ = app.emit(EV_LOG, serde_json::json!({ "id": id, "lines": lines }));
            }
            FromServer::Event(_) => {}
            FromServer::Response(Response::Ok {
                data: ResponseData::Settings(s),
                ..
            }) => {
                settings = s;
            }
            FromServer::Response(_) => {}
        }
    }
}

/// 快照里的新服务 → 系统通知（规则在 notify.rs::decisions，发送走插件）。
fn announce_new_services(
    app: &tauri::AppHandle,
    seen: &mut HashSet<String>,
    snap: &Snapshot,
    settings: &Settings,
    first_snapshot: bool,
) {
    use tauri_plugin_notification::NotificationExt;
    for svc in crate::notify::decisions(seen, snap, settings, first_snapshot) {
        let body = format!(
            "{} 启动了 {}{}，端口 {}",
            crate::launcher_label(&svc.launcher),
            svc.name,
            svc.project
                .as_deref()
                .map(|p| format!("（{p}）"))
                .unwrap_or_default(),
            svc.port
                .map(|p| p.to_string())
                .unwrap_or_else(|| "无".into()),
        );
        if let Err(err) = app
            .notification()
            .builder()
            .title("PSMate")
            .body(body)
            .show()
        {
            tracing::debug!("系统通知发送失败（未签名包常见）：{err}");
        }
    }
}
