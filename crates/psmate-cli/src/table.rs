//! 列表表格的文本渲染（定稿 F-02 的命令行版）：名字、项目、端口、状态、
//! 启动者、内存六列，列宽按内容自适应，对齐即可，不搞复杂表格。

use psmate_core::format::fmt_mb;
use psmate_proto::types::{Lang, Launcher, Service, ServiceState, Snapshot};

/// 中英文二选一。
fn tr(lang: Lang, zh: &'static str, en: &'static str) -> &'static str {
    match lang {
        Lang::Zh => zh,
        Lang::En => en,
    }
}

/// 渲染列表。`all` 为 false 时只放在跑的（启动中/运行中），和界面 P-2 的
/// 「列表只放在跑的」一致。`_now_ms` 预留给启动时间列（本版六列里没有）。
pub fn render_table(snap: &Snapshot, all: bool, _now_ms: i64, lang: Lang) -> String {
    let rows: Vec<&Service> = snap
        .services
        .iter()
        .filter(|row| all || crate::is_live(row))
        .collect();
    if rows.is_empty() {
        return tr(
            lang,
            "没有在跑的服务。psmate ls --all 看全部。",
            "No running services. Run psmate ls --all to see everything.",
        )
        .to_string();
    }
    let headers = [
        tr(lang, "名字", "NAME"),
        tr(lang, "项目", "PROJECT"),
        tr(lang, "端口", "PORT"),
        tr(lang, "状态", "STATE"),
        tr(lang, "启动者", "LAUNCHER"),
        tr(lang, "内存", "MEM"),
    ];
    let cells: Vec<[String; 6]> = rows
        .iter()
        .map(|row| {
            [
                row.name.clone(),
                row.project.clone().unwrap_or_else(|| "-".into()),
                row.port
                    .map(|p| p.to_string())
                    .unwrap_or_else(|| "-".into()),
                state_label(row.state, lang).to_string(),
                launcher_display(row, lang),
                fmt_mb(row.mem_bytes),
            ]
        })
        .collect();
    // 列宽 = 表头和单元格里较宽的那个，按字符数算（中英混排不是等宽字体
    // 的理想场景，做到大致对齐即可，不引宽度表）。
    let mut widths = headers.map(|h| h.chars().count());
    for row in &cells {
        for (i, cell) in row.iter().enumerate() {
            widths[i] = widths[i].max(cell.chars().count());
        }
    }
    let mut out = String::new();
    push_row(&mut out, &headers.map(String::from), &widths);
    for row in &cells {
        push_row(&mut out, row, &widths);
    }
    out
}

/// 追加一行：单元格左对齐补空格，两格之间隔两格宽。
fn push_row(out: &mut String, cells: &[String; 6], widths: &[usize; 6]) {
    for (i, cell) in cells.iter().enumerate() {
        if i > 0 {
            out.push_str("  ");
        }
        out.push_str(cell);
        let pad = widths[i].saturating_sub(cell.chars().count());
        for _ in 0..pad {
            out.push(' ');
        }
    }
    out.push('\n');
}

/// 状态列的中英文（定稿 R-11 的四个状态）。
fn state_label(state: ServiceState, lang: Lang) -> &'static str {
    let (zh, en) = match state {
        ServiceState::Starting => ("启动中", "starting"),
        ServiceState::Running => ("运行中", "running"),
        ServiceState::Stopped => ("已停止", "stopped"),
        ServiceState::Failed => ("异常退出", "failed"),
    };
    tr(lang, zh, en)
}

/// 启动者列：快照的 via 所有行都填（Task 12 的决定），直接用；英文环境把
/// 守护进程给的中文通用名翻译成英文（Codex、IDEA 这类专名两边通用）。
fn launcher_display(row: &Service, lang: Lang) -> String {
    let Some(via) = &row.via else {
        return launcher_label(row.launcher, lang).to_string();
    };
    match lang {
        Lang::Zh => via.clone(),
        Lang::En => match via.as_str() {
            "终端" => "Terminal".to_string(),
            "系统" => "System".to_string(),
            "未知" => "Unknown".to_string(),
            _ => via.clone(),
        },
    }
}

fn launcher_label(launcher: Launcher, lang: Lang) -> &'static str {
    let (zh, en) = match launcher {
        Launcher::Codex => ("Codex", "Codex"),
        Launcher::ZCode => ("ZCode", "ZCode"),
        Launcher::ClaudeCode => ("Claude Code", "Claude Code"),
        Launcher::Idea => ("IDEA", "IDEA"),
        Launcher::VsCode => ("VS Code", "VS Code"),
        Launcher::Terminal => ("终端", "Terminal"),
        Launcher::Docker => ("Docker", "Docker"),
        Launcher::System => ("系统", "System"),
        Launcher::Unknown => ("未知", "Unknown"),
    };
    tr(lang, zh, en)
}
