//! 窗口布局：弹窗（Popover，贴托盘下方 360×520）和主窗口（820×640）。
//! 纯计算（尺寸、落点）和真实窗口操作都在这里，纯计算部分单测覆盖。

use serde::{Deserialize, Serialize};

/// 窗口的两种形态：托盘弹窗和主窗口（定稿第 3 节 P-1/P-3）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Layout {
    Popover,
    Window,
}

/// 弹窗 360×520、主窗口 820×640（与设计稿一致，逻辑像素）。
pub fn layout_size(layout: Layout) -> (f64, f64) {
    match layout {
        Layout::Popover => (360.0, 520.0),
        Layout::Window => (820.0, 640.0),
    }
}

/// 一块屏幕区域（物理像素）。托盘图标、弹窗、屏幕都用它描述。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// 弹窗落点：顶 = 托盘图标底缘 + 6px；水平先对托盘居中，再夹回屏幕内
/// （左右各留 8px）。全部物理像素，调用方保证单位一致。
pub fn popover_position(tray: Rect, popover: (f64, f64), screen: Rect) -> (f64, f64) {
    let min_x = screen.x + 8.0;
    let max_x = screen.x + screen.width - 8.0 - popover.0;
    let x = (tray.x + tray.width / 2.0 - popover.0 / 2.0).clamp(min_x.min(max_x), max_x.max(min_x));
    let y = tray.y + tray.height + 6.0;
    (x, y)
}

#[cfg(test)]
mod tests {
    use super::*;

    // 逻辑尺寸表。
    #[test]
    fn layout_size_popover_360x520_window_820x640() {
        assert_eq!(layout_size(Layout::Popover), (360.0, 520.0));
        assert_eq!(layout_size(Layout::Window), (820.0, 640.0));
    }

    // 托盘在屏幕中部：弹窗水平对托盘居中，顶 = 托盘底 + 6。
    #[test]
    fn popover_stays_centered_under_tray() {
        let tray = Rect {
            x: 900.0,
            y: 0.0,
            width: 40.0,
            height: 30.0,
        };
        let screen = Rect {
            x: 0.0,
            y: 0.0,
            width: 1512.0,
            height: 982.0,
        };
        let (x, y) = popover_position(tray, (360.0, 520.0), screen);
        assert_eq!(y, tray.y + tray.height + 6.0);
        assert!((x - (900.0 + 20.0 - 180.0)).abs() < 1e-9);
    }

    // 托盘贴屏幕右缘：弹窗左移到贴屏幕右缘（留 8px），不出屏。
    #[test]
    fn popover_stays_on_screen() {
        let tray = Rect {
            x: 1480.0,
            y: 0.0,
            width: 30.0,
            height: 30.0,
        };
        let screen = Rect {
            x: 0.0,
            y: 0.0,
            width: 1512.0,
            height: 982.0,
        };
        let (x, _) = popover_position(tray, (360.0, 520.0), screen);
        assert!((x - (1512.0 - 8.0 - 360.0)).abs() < 1e-9, "实际 x = {x}");
        assert!(x + 360.0 <= screen.width);
    }
}
