// QuestionVault 集题 — 本地优先的大学课程题库应用
// 应用 MIT 开源；题库数据完全属于用户（Markdown 文件夹 + 派生 SQLite 索引）。
//
// v0.45.0 iPad 版第 1 期：库/二进制拆分。Tauri iOS 要求入口在 lib 目标上并挂
// #[tauri::mobile_entry_point]（Xcode 工程链接的是静态库，bin 目标不参与），
// 桌面行为不变。invoke_handler 按平台分支：git 版本历史类命令不编译进 iOS，
// iOS 侧补 open_default_vault_cmd（应用容器内自动建/开默认题库）。

mod commands;
mod state;

use tauri::Manager;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // macOS 菜单栏：应用菜单（⌘Q 退出）/ 文件（⌘W 关闭窗口不退出）/ 编辑 / 帮助。
    // 「编辑」菜单让 WKWebView 的 Cmd+C/V/X 与右键编辑动作走 first responder 才可靠。
    // iOS 无菜单栏：.menu/.on_menu_event 仅编译进桌面 target。
    let builder = tauri::Builder::default();
    #[cfg(not(target_os = "ios"))]
    let builder = builder
        .menu(|app| {
            use tauri::menu::{Menu, MenuItemBuilder, PredefinedMenuItem, Submenu};

            // Cmd+Q：退出（PredefinedMenuItem 不能挂快捷键，用自定义项接管）
            let quit = MenuItemBuilder::with_id("app.quit", "退出 QuestionVault 集题")
                .accelerator("CmdOrControl+Q")
                .build(app)?;
            let app_menu = Submenu::with_items(
                app,
                "QuestionVault 集题",
                true,
                &[
                    &PredefinedMenuItem::about(app, None, None)?,
                    &PredefinedMenuItem::separator(app)?,
                    &PredefinedMenuItem::hide(app, None)?,
                    &PredefinedMenuItem::hide_others(app, None)?,
                    &PredefinedMenuItem::show_all(app, None)?,
                    &PredefinedMenuItem::separator(app)?,
                    &quit,
                ],
            )?;

            // Cmd+W：关闭窗口但保留进程（隐藏而非销毁：销毁后重建窗口会丢前端状态；
            // Dock 点击 / Reopen 时重新显示并聚焦）
            let close_window = MenuItemBuilder::with_id("file.close-window", "关闭窗口")
                .accelerator("CmdOrControl+W")
                .build(app)?;
            let file = Submenu::with_items(app, "文件", true, &[&close_window])?;

            let edit = Submenu::with_items(
                app,
                "编辑",
                true,
                &[
                    &PredefinedMenuItem::undo(app, None)?,
                    &PredefinedMenuItem::redo(app, None)?,
                    &PredefinedMenuItem::separator(app)?,
                    &PredefinedMenuItem::cut(app, None)?,
                    &PredefinedMenuItem::copy(app, None)?,
                    &PredefinedMenuItem::paste(app, None)?,
                    &PredefinedMenuItem::select_all(app, None)?,
                ],
            )?;

            let about = MenuItemBuilder::with_id("help.about", "关于 QuestionVault 集题").build(app)?;
            let shortcuts = MenuItemBuilder::with_id("help.shortcuts", "键盘快捷键").build(app)?;
            let help = Submenu::with_items(app, "帮助", true, &[&about, &shortcuts])?;

            Menu::with_items(app, &[&app_menu, &file, &edit, &help])
        })
        .on_menu_event(|app, event| {
            use tauri_plugin_dialog::DialogExt;
            match event.id().as_ref() {
                "app.quit" => {
                    app.exit(0);
                }
                "file.close-window" => {
                    if let Some(w) = app.get_webview_window("main") {
                        let _ = w.hide();
                    }
                }
                "help.about" => {
                    let version = env!("CARGO_PKG_VERSION");
                    app.dialog()
                        .message(format!(
                            "QuestionVault 集题 v{version}\n\n本地优先的大学课程题库应用。\nMarkdown 文件是真相源，AI 管线把扫描件自动转成结构化题目。"
                        ))
                        .title("关于 QuestionVault 集题")
                        .show(|_| {});
                }
                "help.shortcuts" => {
                    app.dialog()
                        .message(
                            "⌘Q　退出应用\n⌘W　关闭窗口（应用保持运行，Dock 点击可唤回）\n⌘C / ⌘V / ⌘X / ⌘A　复制 / 粘贴 / 剪切 / 全选\n\n待入库队列：勾选后可批量收入或删除。",
                        )
                        .title("键盘快捷键")
                        .show(|_| {});
                }
                _ => {}
            }
        });
    builder
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .manage(state::AppState::new())
        .invoke_handler({
            // 桌面 + iOS 共用的命令集（git 版本历史类桌面专属，见下方 iOS 分支）
            #[cfg(not(target_os = "ios"))]
            {
                tauri::generate_handler![
                    commands::list_vaults,
                    commands::unregister_vault,
                    commands::delete_vault,
                    commands::current_vault,
                    commands::create_vault,
                    commands::open_vault,
                    commands::close_vault,
                    commands::rescan,
                    commands::vault_stats,
                    commands::chapter_create,
                    commands::questions_set_chapter,
                    commands::chapter_rename,
                    commands::chapter_merge,
                    commands::chapter_delete,
                    commands::search_questions,
                    commands::search_questions_count,
                    commands::knowledge_tags,
                    commands::vault_source_categories,
                    commands::vault_source_category_add,
                    commands::get_question,
                    commands::question_images,
                    commands::read_question_asset,
                    commands::read_inbox_asset,
                    commands::question_create,
                    commands::update_question,
                    commands::batch_edit_questions,
                    commands::delete_question,
                    commands::import_cancel,
                    commands::import_pause,
                    commands::import_resume,
                    commands::import_start,
                    commands::import_paste,
                    commands::read_image_file,
                    commands::list_inbox,
                    commands::accept_inbox,
                    commands::discard_inbox,
                    commands::inbox_accept_batch,
                    commands::inbox_discard_batch,
                    commands::read_inbox_question,
                    commands::update_inbox_question,
                    commands::inbox_images,
                    commands::pdf_page_count,
                    commands::create_exam,
                    commands::exam_draw_scope,
                    commands::list_exams,
                    commands::delete_exam,
                    commands::update_exam_cmd,
                    commands::export_exam_cmd,
                    commands::template_list,
                    commands::template_wildcards,
                    commands::template_preview,
                    commands::export_tex_source,
                    commands::export_tex_save,
                    commands::export_pdf_pages,
                    commands::compile_tex_cmd,
                    commands::template_upload,
                    commands::template_delete,
                    commands::render_tikz_cmd,
                    commands::embed_start_cmd,
                    commands::embed_reset_cmd,
                    commands::generate_answers_start_cmd,
                    commands::sync_start_cmd,
                    commands::sync_cancel_cmd,
                    commands::sync_test_cmd,
                    commands::sync_status_cmd,
                    commands::sync_preview_cmd,
                    commands::app_settings_pull_cmd,
                    commands::app_settings_push_cmd,
                    commands::transcribe_answer_text_cmd,
                    commands::transcribe_answer_image_cmd,
                    commands::assistant_send_cmd,
                    commands::assistant_clear_cmd,
                    commands::assistant_cancel_cmd,
                    commands::assistant_approve_cmd,
                    commands::inbox_similarity_start_cmd,
                    commands::similar_questions_cmd,
                    commands::similarity_judge_cmd,
                    commands::inbox_similarity_judge_cmd,
                    commands::inbox_similar_list_cmd,
                    commands::git_history_cmd,
                    commands::git_commit_cmd,
                    commands::git_reset_cmd,
                    commands::git_fork_cmd,
                    commands::git_merge_cmd,
                    commands::get_settings,
                    commands::save_settings,
                    commands::test_llm,
                    commands::ocr_status,
                    commands::ocr_start,
                    commands::ocr_stop,
                    commands::ocr_test,
                    commands::list_dir_cmd,
                    commands::open_path_cmd,
                    commands::reveal_path_cmd,
                    commands::copy_file_cmd,
                ]
            }
            #[cfg(target_os = "ios")]
            {
                tauri::generate_handler![
                    commands::list_vaults,
                    commands::unregister_vault,
                    commands::delete_vault,
                    commands::current_vault,
                    commands::create_vault,
                    commands::open_vault,
                    commands::open_default_vault_cmd,
                    commands::create_vault_in_documents_cmd,
                    commands::open_last_vault_cmd,
                    commands::close_vault,
                    commands::rescan,
                    commands::vault_stats,
                    commands::chapter_create,
                    commands::questions_set_chapter,
                    commands::chapter_rename,
                    commands::chapter_merge,
                    commands::chapter_delete,
                    commands::search_questions,
                    commands::search_questions_count,
                    commands::knowledge_tags,
                    commands::vault_source_categories,
                    commands::vault_source_category_add,
                    commands::get_question,
                    commands::question_images,
                    commands::read_question_asset,
                    commands::read_inbox_asset,
                    commands::question_create,
                    commands::update_question,
                    commands::batch_edit_questions,
                    commands::delete_question,
                    commands::import_cancel,
                    commands::import_pause,
                    commands::import_resume,
                    commands::import_start,
                    commands::import_paste,
                    commands::read_image_file,
                    commands::list_inbox,
                    commands::accept_inbox,
                    commands::discard_inbox,
                    commands::inbox_accept_batch,
                    commands::inbox_discard_batch,
                    commands::read_inbox_question,
                    commands::update_inbox_question,
                    commands::inbox_images,
                    commands::pdf_page_count,
                    commands::create_exam,
                    commands::exam_draw_scope,
                    commands::list_exams,
                    commands::delete_exam,
                    commands::update_exam_cmd,
                    commands::export_exam_cmd,
                    commands::template_list,
                    commands::template_wildcards,
                    commands::template_preview,
                    commands::export_tex_source,
                    commands::export_tex_save,
                    commands::export_pdf_pages,
                    commands::compile_tex_cmd,
                    commands::template_upload,
                    commands::template_delete,
                    commands::render_tikz_cmd,
                    commands::embed_start_cmd,
                    commands::embed_reset_cmd,
                    commands::generate_answers_start_cmd,
                    commands::sync_start_cmd,
                    commands::sync_cancel_cmd,
                    commands::sync_test_cmd,
                    commands::sync_status_cmd,
                    commands::sync_preview_cmd,
                    commands::app_settings_pull_cmd,
                    commands::app_settings_push_cmd,
                    commands::transcribe_answer_text_cmd,
                    commands::transcribe_answer_image_cmd,
                    commands::assistant_send_cmd,
                    commands::assistant_clear_cmd,
                    commands::assistant_cancel_cmd,
                    commands::assistant_approve_cmd,
                    commands::inbox_similarity_start_cmd,
                    commands::similar_questions_cmd,
                    commands::similarity_judge_cmd,
                    commands::inbox_similarity_judge_cmd,
                    commands::inbox_similar_list_cmd,
                    commands::get_settings,
                    commands::save_settings,
                    commands::test_llm,
                    commands::ocr_status,
                    commands::ocr_start,
                    commands::ocr_stop,
                    commands::ocr_test,
                    commands::list_dir_cmd,
                    commands::open_path_cmd,
                    commands::reveal_path_cmd,
                    commands::copy_file_cmd,
                ]
            }
        })
        .build(tauri::generate_context!())
        .expect("error while building QuestionVault")
        .run(|app, event| {
            match event {
                // 应用退出时释放 vault 锁（Drop OpenVault → 删除 .qb/lock）
                tauri::RunEvent::Exit => {
                    if let Some(state) = app.try_state::<state::AppState>() {
                        if let Ok(mut guard) = state.current.lock() {
                            *guard = None;
                        }
                    }
                }
                // macOS：⌘W 隐藏窗口后，Dock 点击重新显示并聚焦
                #[cfg(target_os = "macos")]
                tauri::RunEvent::Reopen { .. } => {
                    if let Some(w) = app.get_webview_window("main") {
                        let _ = w.show();
                        let _ = w.unminimize();
                        let _ = w.set_focus();
                    }
                }
                _ => {}
            }
        });
}
