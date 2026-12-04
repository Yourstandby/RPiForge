//! RPiForge 桌面壳的后端。
//!
//! 职责边界：壳管会话注册表、事件转发、UI 命令；agent 逻辑一行都不在这里 ——
//! 它在 `core/pi-rust` 里，作为一个子进程跑，壳只跟它交换 JSONL 帧。
//! 理由见 `docs/decisions/0002-tauri-shell.md`。

mod commands;
mod state;

use tauri::Manager;

pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
            // 会话落盘目录由壳自己给：内核缺省会写进用户的被操作项目，那是污染。
            let dir = app.path().app_data_dir()?.join("sessions");
            std::fs::create_dir_all(&dir)?;
            app.manage(state::AppState::default());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::core_status,
            commands::start_session,
            commands::list_sessions,
            commands::close_session,
            commands::send_prompt,
            commands::abort,
            commands::get_state,
            commands::set_model,
            commands::rpc_call,
        ])
        .run(tauri::generate_context!())
        .expect("启动 RPiForge 壳失败");
}
