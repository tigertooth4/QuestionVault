// QuestionVault 集题 — 本地优先的大学课程题库应用
// 应用 MIT 开源；题库数据完全属于用户（Markdown 文件夹 + 派生 SQLite 索引）。

// Prevents an extra console window on Windows in release.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

// v0.45.0：入口逻辑全部移入 lib 目标（lib.rs run()，挂 tauri::mobile_entry_point）。
// Tauri iOS 的 Xcode 工程链接静态库，bin 目标不参与 iOS 构建；桌面入口照旧走这里。
fn main() {
    questionvault::run();
}
