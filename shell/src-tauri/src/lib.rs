//! RPiForge 桌面壳的后端。
//!
//! 职责边界：壳管会话注册表、会话日志、事件转发、UI 命令；agent 逻辑一行都不在这里 ——
//! 它在 `core/pi-rust` 里，作为一个子进程跑，壳只跟它交换 JSONL 帧。
//! 理由见 `docs/decisions/0002-tauri-shell.md` 与 `0003-no-compromise-gates.md`。

mod agentdir;
mod api;
mod clock;
mod commands;
mod mcp;
mod state;

use std::sync::Arc;

use rpiforge_session_store::SessionStore;
use tauri::Manager;

pub fn run() {
    let boot = std::time::Instant::now();
    tauri::Builder::default()
        .setup(move |app| {
            // 会话落盘目录由壳自己给：内核缺省会写进用户的被操作项目，那是污染。
            let sessions = app.path().app_data_dir()?.join("sessions");
            std::fs::create_dir_all(&sessions)?;
            // 壳自己的事件日志放在另一个根：内核的 v4 会话文件归内核，壳不抢。
            let journal_root = app.path().app_data_dir()?.join("journal");
            let store = Arc::new(SessionStore::new(journal_root)?);
            app.manage(state::AppState::new(store));
            // 启动耗时基线：从进程进入到后端就绪。前端首帧由 UI 侧另记一条，
            // 两边都进 rpiforge-debug.log，冷启动回归能直接对比。
            crate::commands::debug_log(
                app.handle().clone(),
                format!("perf backend_ready {:.1}ms", boot.elapsed().as_secs_f64() * 1000.0),
            );

            // 配置热加载：models.json / mcp.json / settings.json 一变就广播 config:changed，
            // 前端 /api/config/events 的 EventSource 垫片把它还原成一条消息（PiForge 同语义）。
            // 为什么要轮询而不是文件系统通知：要额外依赖 notify crate，1s 一次 stat 足够便宜，
            // 而配置改动的体感容忍度就是「一两秒内生效」。
            {
                let handle = app.handle().clone();
                let agent_dir = crate::agentdir::agent_dir();
                let data_dir = app.path().app_data_dir().ok();
                std::thread::spawn(move || {
                    use tauri::Emitter;
                    let fingerprint = |dir: &Option<std::path::PathBuf>| -> Vec<(String, u128)> {
                        let mut out = Vec::new();
                        if let Some(dir) = dir {
                            for name in ["models.json", "mcp.json", "settings.json", "desktop-settings.json", "auth.json"] {
                                let path = dir.join(name);
                                let stamp = std::fs::metadata(&path)
                                    .and_then(|meta| meta.modified())
                                    .ok()
                                    .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                                    .map(|elapsed| elapsed.as_millis())
                                    .unwrap_or(0);
                                out.push((path.display().to_string(), stamp));
                            }
                        }
                        out
                    };
                    let mut previous = (fingerprint(&agent_dir), fingerprint(&data_dir));
                    loop {
                        std::thread::sleep(std::time::Duration::from_secs(1));
                        let current = (fingerprint(&agent_dir), fingerprint(&data_dir));
                        if current != previous {
                            previous = current;
                            let _ = handle.emit("config:changed", serde_json::json!({ "type": "config_changed" }));
                        }
                    }
                });
            }

            // 受管进程面板的事件流：.pi-tasks 一变就广播 processes:changed（1s 轮询，和配置监听同一套）。
            {
                let handle = app.handle().clone();
                std::thread::spawn(move || {
                    use tauri::{Emitter, Manager};
                    let stamp = |dir: &std::path::Path| -> u128 {
                        std::fs::metadata(dir)
                            .and_then(|meta| meta.modified())
                            .ok()
                            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                            .map(|elapsed| elapsed.as_millis())
                            .unwrap_or(0)
                    };
                    // previous 记「每个被订阅 cwd 的上次 mtime」：面板可能同时看多个项目
                    let mut previous: std::collections::HashMap<String, u128> = std::collections::HashMap::new();
                    loop {
                        std::thread::sleep(std::time::Duration::from_secs(1));
                        let Some(state) = handle.try_state::<state::AppState>() else { continue };
                        let mut watched: Vec<String> = state
                            .process_watch
                            .lock()
                            .map(|list| list.clone())
                            .unwrap_or_default();
                        if let Some(cwd) = state.default_cwd() {
                            watched.push(cwd);
                        }
                        for cwd in watched {
                            let root = std::path::PathBuf::from(&cwd);
                            let dir = root.join(".pi-tasks");
                            let current = stamp(&dir);
                            let entry = previous.entry(cwd).or_insert(u128::MAX);
                            if *entry == current {
                                continue;
                            }
                            *entry = current;
                            let mut payload = api::processes_payload(&root);
                            payload["type"] = serde_json::json!("processes");
                            let _ = handle.emit("processes:changed", payload);
                        }
                    }
                });
            }

            // 预热一条内核进程（约 0.6s）：用户点「新建会话」时直接接管，不用等内核启动。
            commands::prewarm_kernel(app.handle().clone());

            // 后台预热：@ 补全与 Diff 面板要跑的 git 命令先跑一遍，用户点开时不用等进程启动。
            {
                let warm = app.state::<state::AppState>().default_cwd();
                if let Some(cwd) = warm {
                    std::thread::spawn(move || api::prewarm(std::path::Path::new(&cwd)));
                }
            }

            // 自动化验证用：设了 RPI_FORGE_AUTO_SETTINGS=1，就在启动 3 秒后把设置面板叫出来。
            // WebView2 不暴露 DOM ref，坐标点击不可靠——只能让应用自己开门。
            if std::env::var_os("RPI_FORGE_AUTO_SETTINGS").is_some() {
                let handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
                    use tauri::Emitter;
                    let _ = handle.emit("dev:open-settings", ());
                });
            }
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
            commands::list_history,
            commands::api_request,
            commands::electron_call,
            commands::debug_log,
            commands::load_transcript,
        ])
        .run(tauri::generate_context!())
        .expect("启动 RPiForge 壳失败");
}
