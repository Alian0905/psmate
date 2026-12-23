// 防止 Windows release 构建弹出控制台；macOS 无副作用。
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    psmate_app_lib::run()
}
