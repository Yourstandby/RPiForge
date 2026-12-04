//! 前端能调的命令。一层很薄的皮：转成内核帧、拿回结果、把错误压成一句人话。
//!
//! 一切能力判定都问 ready 帧，不问源码、不猜版本（`docs/decisions/0001-zero-patch-core.md`）。

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use rpiforge_core_rpc::{LaunchOptions, RpcSession};
use serde::Serialize;
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager, State};

use crate::state::{AppState, LiveSession};

/// 壳发事件给前端的通道名。载荷是 `{ sessionId, event }`。
const EVENT_CHANNEL: &str = "rpi:event";

#[derive(Debug, Serialize)]
pub struct CoreStatus {
    pub binary: String,
    pub pi_baseline: String,
    pub session_count: usize,
}

#[derive(Debug, Serialize)]
pub struct SessionInfo {
    pub session_id: String,
    pub cwd: String,
    pub session_dir: String,
    pub pi_baseline: String,
    pub supported_commands: Vec<String>,
    pub supported_events: Vec<String>,
}

/// 内核二进制优先级：环境变量 → PATH 里的 `rpi`。
/// 开发态指 `core/pi-rust/target/release/rpi`；发布态由打包器放进资源目录。
fn core_binary() -> PathBuf {
    for key in ["PI_RPI_BINARY", "RPI_BINARY_PATH"] {
        if let Ok(value) = std::env::var(key) {
            if !value.trim().is_empty() {
                return PathBuf::from(value);
            }
        }
    }
    PathBuf::from(if cfg!(windows) { "rpi.exe" } else { "rpi" })
}

fn default_session_dir(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|error| format!("取应用数据目录失败：{error}"))?
        .join("sessions");
    std::fs::create_dir_all(&dir).map_err(|error| format!("建会话目录失败：{error}"))?;
    Ok(dir)
}

fn new_session_id() -> String {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|value| value.as_millis())
        .unwrap_or(0);
    format!("s{stamp}")
}

fn rpc_of(state: &AppState, session_id: &str) -> Result<Arc<RpcSession>, String> {
    state
        .rpc(session_id)
        .ok_or_else(|| format!("没有这条会话：{session_id}"))
}

fn require(rpc: &RpcSession, command: &str) -> Result<(), String> {
    if rpc.supports_command(command) {
        return Ok(());
    }
    Err(format!(
        "这台内核自报不支持 {command}（支持的是：{}）。升级内核或改壳，不要静默降级。",
        rpc.handshake().supported_commands.join(", ")
    ))
}

#[tauri::command]
pub fn core_status(state: State<'_, AppState>) -> CoreStatus {
    CoreStatus {
        binary: core_binary().display().to_string(),
        pi_baseline: rpiforge_core_rpc::PI_BASELINE.to_string(),
        session_count: state.ids().len(),
    }
}

#[tauri::command]
pub async fn start_session(
    app: AppHandle,
    state: State<'_, AppState>,
    cwd: String,
    session_id: Option<String>,
) -> Result<SessionInfo, String> {
    let session_dir = default_session_dir(&app)?;
    let id = session_id.unwrap_or_else(new_session_id);
    let options = LaunchOptions::new(&session_dir, &cwd).with_session_id(&id);

    let rpc = RpcSession::spawn(&core_binary(), &options)
        .await
        .map_err(|error| format!("起内核失败：{error}"))?;
    let rpc = Arc::new(rpc);

    let handshake = rpc.handshake().clone();
    let info = SessionInfo {
        session_id: id.clone(),
        cwd: cwd.clone(),
        session_dir: session_dir.display().to_string(),
        pi_baseline: handshake.pi_baseline.clone(),
        supported_commands: handshake.supported_commands.clone(),
        supported_events: handshake.supported_events.clone(),
    };

    state.insert(
        id.clone(),
        LiveSession {
            rpc: Arc::clone(&rpc),
            cwd,
            session_dir: session_dir.display().to_string(),
        },
    );

    // 一条会话一个转发任务：内核事件原样送到前端，壳不改写字段。
    let mut events = rpc.subscribe();
    let app_handle = app.clone();
    let forward_id = id.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            match events.recv().await {
                Ok(event) => {
                    let _ = app_handle.emit(
                        EVENT_CHANNEL,
                        json!({ "sessionId": forward_id, "event": event }),
                    );
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(skipped)) => {
                    let _ = app_handle.emit(
                        EVENT_CHANNEL,
                        json!({
                            "sessionId": forward_id,
                            "event": { "type": "shell_lagged", "skipped": skipped }
                        }),
                    );
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });

    Ok(info)
}

#[derive(Debug, Serialize)]
pub struct SessionSummary {
    pub session_id: String,
    pub cwd: String,
    pub session_dir: String,
}

#[tauri::command]
pub fn list_sessions(state: State<'_, AppState>) -> Vec<SessionSummary> {
    state
        .ids()
        .into_iter()
        .filter_map(|id| {
            let entry = state.snapshot(&id)?;
            Some(SessionSummary {
                session_id: id,
                cwd: entry.0,
                session_dir: entry.1,
            })
        })
        .collect()
}

#[tauri::command]
pub fn close_session(state: State<'_, AppState>, session_id: String) -> bool {
    // 句柄从表里摘掉后，最后一个 Arc 放下时子进程随之被 kill_on_drop 收走。
    state.remove(&session_id)
}

#[tauri::command]
pub async fn send_prompt(
    state: State<'_, AppState>,
    session_id: String,
    text: String,
) -> Result<Value, String> {
    let rpc = rpc_of(&state, &session_id)?;
    require(&rpc, "prompt")?;
    // 上游 PromptPayload 认 message / content / prompt 三个字符串键，用 message。
    rpc.call(json!({ "type": "prompt", "message": text }))
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn abort(state: State<'_, AppState>, session_id: String) -> Result<Value, String> {
    let rpc = rpc_of(&state, &session_id)?;
    require(&rpc, "abort")?;
    rpc.call(json!({ "type": "abort" }))
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn get_state(state: State<'_, AppState>, session_id: String) -> Result<Value, String> {
    let rpc = rpc_of(&state, &session_id)?;
    require(&rpc, "get_state")?;
    rpc.call(json!({ "type": "get_state" }))
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn set_model(
    state: State<'_, AppState>,
    session_id: String,
    provider: Option<String>,
    model_id: String,
) -> Result<Value, String> {
    let rpc = rpc_of(&state, &session_id)?;
    require(&rpc, "set_model")?;
    let mut command = json!({ "type": "set_model", "modelId": model_id });
    if let (Some(provider), Value::Object(object)) = (provider, &mut command) {
        object.insert("provider".to_string(), Value::String(provider));
    }
    rpc.call(command).await.map_err(|error| error.to_string())
}

/// 兜底：内核有 40 多条命令，壳不打算一条条包成类型化命令。
/// 前端要用的冷门命令走这里，能力判定仍然以 ready 帧为准。
#[tauri::command]
pub async fn rpc_call(
    state: State<'_, AppState>,
    session_id: String,
    command: Value,
) -> Result<Value, String> {
    let rpc = rpc_of(&state, &session_id)?;
    let name = command
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    if name.is_empty() {
        return Err("命令缺 type".to_string());
    }
    require(&rpc, &name)?;
    rpc.call(command).await.map_err(|error| error.to_string())
}


