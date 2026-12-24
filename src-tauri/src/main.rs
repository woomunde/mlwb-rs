// Tauri 二进制入口（Windows：.exe；macOS/Linux：原生二进制）。
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    switcher_lib::run()
}
