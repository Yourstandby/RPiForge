//! 前端能调的命令。一层很薄的皮：转成内核帧、拿回结果、把错误压成一句人话。
//!
//! 一切能力判定都问 ready 帧，不问源码、不猜版本（`docs/decisions/0001-zero-patch-core.md`）。

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use rpiforge_core_rpc::{LaunchOptions, RpcSession};
use rpiforge_session_store::{SessionJournal, SessionMeta, Source, Transcript};
use serde::Serialize;
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager, State};

use crate::state::{AppState, LiveSession};

/// 壳发事件给前端的通道名。载荷是 `{ sessionId, seq, event }`。
const EVENT_CHANNEL: &str = "agent:event";

type JournalHandle = Arc<std::sync::Mutex<SessionJournal>>;

/// 这些事件是「已确认的轮次」，必须立刻落盘；其余（增量帧）只进页缓存。
fn is_durable(event_type: &str) -> bool {
    matches!(
        event_type,
        "message_end" | "agent_settled" | "agent_end" | "turn_end" | "session_entry_committed"
    )
}

fn append_to(journal: &Option<JournalHandle>, source: Source, payload: Value) -> Option<u64> {
    let durable = payload
        .get("type")
        .and_then(Value::as_str)
        .map(is_durable)
        .unwrap_or(true);
    append_to_with(journal, source, payload, durable)
}

fn append_to_with(
    journal: &Option<JournalHandle>,
    source: Source,
    payload: Value,
    durable: bool,
) -> Option<u64> {
    let journal = journal.as_ref()?;
    let mut guard = journal.lock().expect("日志锁中毒");
    match guard.append_with(source, payload, durable) {
        Ok(seq) => Some(seq),
        Err(error) => {
            // 日志写失败不该打死会话：界面照样走，落盘能力降级。
            eprintln!("warning: 写会话日志失败：{error}");
            None
        }
    }
}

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

#[derive(Debug, Serialize)]
pub struct SessionSummary {
    pub session_id: String,
    pub cwd: String,
    pub session_dir: String,
}

/// API 面的返回：status + 已序列化的 body。PiForge 的 fetch 垫片据此合成 Response。
#[derive(Debug, Serialize)]
pub struct ApiResponse {
    pub status: u16,
    pub body: Value,
}

/// 给 api.rs 用：模型目录探针要 spawn 同一个内核二进制。
pub(crate) fn core_binary_path() -> PathBuf {
    core_binary()
}

/// 内核可执行文件的定位（按优先级，命中就缓存）。
///
/// 踩过的坑：这里以前只认环境变量，找不到就返回裸名字 "rpi.exe" —— 那要靠 PATH，
/// 于是「双击启动 / cargo run」新建会话永远失败（报 program not found），
/// 而内核其实好好躺在 core/pi-rust/target/release 或包里的壳旁边。
///
/// 顺序：
/// 1. PI_RPI_BINARY / RPI_BINARY_PATH（显式指定，脚本与冒烟用）
/// 2. 与壳同目录的 rpi.exe（打包布局）与 rpi/rpi.exe
/// 3. 从当前目录往上找 core/pi-rust/target/release/rpi.exe（开发布局，
///    cargo run 的 cwd 是 shell/src-tauri，得往上走三层）
/// 4. 裸名字（PATH 里）
fn core_binary() -> PathBuf {
    static CACHED: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    CACHED
        .get_or_init(|| {
            let name = if cfg!(windows) { "rpi.exe" } else { "rpi" };
            for key in ["PI_RPI_BINARY", "RPI_BINARY_PATH"] {
                if let Ok(value) = std::env::var(key) {
                    let trimmed = value.trim();
                    if !trimmed.is_empty() {
                        return PathBuf::from(trimmed);
                    }
                }
            }
            if let Ok(exe) = std::env::current_exe() {
                if let Some(dir) = exe.parent() {
                    for candidate in [dir.join(name), dir.join("rpi").join(name)] {
                        if candidate.is_file() {
                            return candidate;
                        }
                    }
                }
            }
            let mut dir = std::env::current_dir().ok();
            for _ in 0..6 {
                let Some(current) = dir else { break };
                let candidate = current.join("core").join("pi-rust").join("target").join("release").join(name);
                if candidate.is_file() {
                    return candidate;
                }
                dir = current.parent().map(std::path::Path::to_path_buf);
            }
            PathBuf::from(name)
        })
        .clone()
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

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|value| value.as_millis() as i64)
        .unwrap_or(0)
}

fn new_session_id() -> String {
    format!("s{}", now_ms())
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

/// 起一条会话：开日志、写 meta、spawn 内核、挂事件转发。命令与 API 两条路共用。
pub(crate) async fn create_session(
    app: &AppHandle,
    state: &AppState,
    cwd: Option<String>,
    session_id: Option<String>,
    provider: Option<String>,
    model: Option<String>,
) -> Result<SessionInfo, String> {
    let session_dir = default_session_dir(app)?;
    let id = session_id.clone().unwrap_or_else(new_session_id);
    let cwd = cwd
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .or_else(|| state.default_cwd())
        .ok_or_else(|| "没有可用工作目录".to_string())?;

    let provider = provider.filter(|value| !value.trim().is_empty());
    let model = model.filter(|value| !value.trim().is_empty());
    // 只有「新建一条默认会话」才可能接管预热内核：带 provider/model 覆盖的会话
    // 和恢复老会话（指定 id）参数不同，不能复用。
    // 接管条件只看「是不是新会话」：provider/model 差异用一条 set_model 补上（1ms 级），
    // 因为界面的「新建会话」永远带着当前选中的模型。
    let mut takeover = if session_id.is_none() {
        state
            .warm_slot()
            .take()
            // 路径比较要归一化：前端传 "D:/x"，default_cwd 给 "D:\\x"，直接 == 会永远不相等
            .filter(|warm| {
                normalize_path(&warm.cwd) == normalize_path(&cwd)
                    && warm.at.elapsed() < std::time::Duration::from_secs(120)
            })
    } else {
        None
    };
    // 预热还在路上就等它（最多 900ms）：再起一个内核会和它抢 IO，实测反而要 1.6s
    if takeover.is_none() && state.warm_pending.load(std::sync::atomic::Ordering::Relaxed) {
        for _ in 0..30 {
            tokio::time::sleep(std::time::Duration::from_millis(30)).await;
            if state.warm_pending.load(std::sync::atomic::Ordering::Relaxed) {
                continue;
            }
            takeover = state.warm_slot().take();
            break;
        }
    }
    let (id, rpc) = match takeover {
        Some(warm) => (warm.id, warm.rpc),
        None => {
            let mut options = LaunchOptions::new(&session_dir, &cwd).with_session_id(&id);
            if let Some(provider) = provider.clone() {
                options = options.with_extra_args(["--provider".to_string(), provider]);
            }
            if let Some(model) = model.clone() {
                options = options.with_extra_args(["--model".to_string(), model]);
            }
            let rpc = RpcSession::spawn(&core_binary(), &options)
                .await
                .map_err(|error| format!("起内核失败：{error}"))?;
            (id, Arc::new(rpc))
        }
    };
    // 接管来的内核还没设过模型：把这次请求的 provider/model 补上去
    if let (Some(provider), Some(model)) = (provider.clone(), model.clone()) {
        let _ = rpc
            .call(json!({ "type": "set_model", "provider": provider, "modelId": model }))
            .await;
    }
    // 用掉之后补一条预热（后台起，不影响这次返回）
    prewarm_kernel(app.clone());
    let handshake = rpc.handshake().clone();

    let info = SessionInfo {
        session_id: id.clone(),
        cwd: cwd.clone(),
        session_dir: session_dir.display().to_string(),
        pi_baseline: handshake.pi_baseline.clone(),
        supported_commands: handshake.supported_commands.clone(),
        supported_events: handshake.supported_events.clone(),
    };

    // 会话日志：先落 meta 再落事件，冷启动时列表页与转录都只依赖这两个文件。
    let store = state.store();
    store
        .write_meta(&SessionMeta {
            session_id: id.clone(),
            cwd: cwd.clone(),
            session_dir: session_dir.display().to_string(),
            kernel_session_file: None,
            pi_baseline: info.pi_baseline.clone(),
            created_at: now_ms(),
            last_seq: 0,
            message_count: 0,
            first_message: String::new(),
        })
        .map_err(|error| format!("写会话元数据失败：{error}"))?;
    let journal: JournalHandle = Arc::new(std::sync::Mutex::new(
        store
            .open_journal(&id)
            .map_err(|error| format!("开会话日志失败：{error}"))?,
    ));
    state.attach_journal(id.clone(), Arc::clone(&journal));

    state.insert(
        id.clone(),
        LiveSession {
            rpc: Arc::clone(&rpc),
            cwd,
            session_dir: session_dir.display().to_string(),
        },
    );

    state.invalidate_meta();
    // 一条会话一个转发任务：先落盘（拿到 seq）再推前端。
    let mut events = rpc.subscribe();
    let app_handle = app.clone();
    let forward_id = id.clone();
    let forward_journal = Arc::clone(&journal);
    tauri::async_runtime::spawn(async move {
        loop {
            match events.recv().await {
                Ok(event) => {
                    // 只序列化一次：日志存原始 JSON，前端拿的也是同一份原始 JSON
                    // （EventSource 垫片直接把它当 e.data，省掉一次 stringify）。
                    let raw = serde_json::to_string(&event).unwrap_or_default();
                    let kind = event.get("type").and_then(Value::as_str).unwrap_or("");
                    let role = event
                        .get("message")
                        .and_then(|message| message.get("role"))
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let durable = is_durable(kind);
                    let is_turn = kind == "message_end" && (role == "assistant" || role == "toolResult");
                    let seq = {
                        let mut journal = forward_journal.lock().expect("日志锁中毒");
                        journal
                            .append_raw(
                                Source::Kernel,
                                &raw,
                                rpiforge_session_store::AppendMeta {
                                    durable,
                                    is_turn,
                                    prompt_text: None,
                                },
                            )
                            .unwrap_or(0)
                    };
                    if durable {
                        use tauri::Manager;
                        if let Some(state) = app_handle.try_state::<crate::state::AppState>() {
                            state.invalidate_meta();
                        }
                    }
                    let _ = app_handle.emit(
                        EVENT_CHANNEL,
                        json!({ "sessionId": forward_id, "seq": seq, "event": raw }),
                    );
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(skipped)) => {
                    let _ = app_handle.emit(
                        EVENT_CHANNEL,
                        json!({
                            "sessionId": forward_id,
                            "seq": 0,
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

/// 路径归一化（只用于比较：大小写 + 分隔符统一）
fn normalize_path(value: &str) -> String {
    value.trim().replace('\\', "/").trim_end_matches('/').to_lowercase()
}

/// 预热一条内核：起进程 + 握手约 520–830ms，提前做掉，用户点「新建会话」时直接接管。
///
/// 边界：只预热「默认参数」的会话（不覆盖 provider/model、不恢复老会话）。
/// 90 秒没用掉就丢掉——空闲内核占内存，再起一次的代价也就是 0.6s。
pub(crate) fn prewarm_kernel(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        use tauri::Manager;
        let Some(state) = app.try_state::<crate::state::AppState>() else { return };
        if state.warm_slot().is_some() {
            return;
        }
        let Some(cwd) = state.default_cwd() else { return };
        state.warm_pending.store(true, std::sync::atomic::Ordering::Relaxed);
        let Ok(session_dir) = default_session_dir(&app) else { return };
        let id = new_session_id();
        let options = LaunchOptions::new(&session_dir, &cwd).with_session_id(&id);
        let spawned = RpcSession::spawn(&core_binary(), &options).await;
        state.warm_pending.store(false, std::sync::atomic::Ordering::Relaxed);
        let Ok(rpc) = spawned else { return };
        {
            let mut slot = state.warm_slot();
            if slot.is_some() {
                return; // 已经被别的路径填上了
            }
            *slot = Some(crate::state::WarmKernel {
                id,
                cwd,
                rpc: Arc::new(rpc),
                at: std::time::Instant::now(),
            });
        }
        // 到期回收
        tokio::time::sleep(std::time::Duration::from_secs(90)).await;
        if let Some(state) = app.try_state::<crate::state::AppState>() {
            let mut slot = state.warm_slot();
            if slot.as_ref().map(|warm| warm.at.elapsed() > std::time::Duration::from_secs(85)).unwrap_or(false) {
                *slot = None;
            }
        }
    });
}

/// 发一条 prompt：把用户意图记进日志（内核不回显用户消息），再交给内核。
pub(crate) async fn prompt_session(
    state: &AppState,
    session_id: &str,
    text: String,
) -> Result<Value, String> {
    let rpc = rpc_of(state, session_id)?;
    require(&rpc, "prompt")?;
    append_to(
        &state.journal(session_id),
        Source::Shell,
        json!({ "type": "prompt", "text": text }),
    );
    rpc.call(json!({ "type": "prompt", "message": text }))
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn start_session(
    app: AppHandle,
    state: State<'_, AppState>,
    cwd: String,
    session_id: Option<String>,
    provider: Option<String>,
    model: Option<String>,
) -> Result<SessionInfo, String> {
    create_session(&app, &state, Some(cwd), session_id, provider, model).await
}

// async 命令必须返回 Result（Tauri 的宏限制），所以 API 面统一包一层 Ok。
#[tauri::command]
pub async fn api_request(
    app: AppHandle,
    state: State<'_, AppState>,
    method: String,
    path: String,
    body: Option<String>,
) -> Result<ApiResponse, String> {
    Ok(crate::api::handle(&app, &state, &method.to_uppercase(), &path, body).await)
}

/// 移植期的诊断出口：WebView 里没有控制台，UI 把关键状态写进文件，人再去读。
#[tauri::command]
pub fn debug_log(app: AppHandle, line: String) {
    let path = app
        .path()
        .app_data_dir()
        .map(|dir| dir.join("rpiforge-debug.log"))
        .unwrap_or_else(|_| PathBuf::from("rpiforge-debug.log"));
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    use std::io::Write;
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(file, "{line}");
    }
}

/// PiForge 的渲染进程通过 preload 暴露的 `window.electronAPI` 访问主进程。
/// UI 侧被 Proxy 接管后，所有方法名都会到这里。
#[tauri::command]
pub fn electron_call(method: String, args: Vec<Value>) -> Result<Value, String> {
    eprintln!("electron_call {method} args={args:?}");

    // 嵌套命名空间（PiForge 的 preload 有 piCore / updates 这类子对象）。
    // 前端垫片用点号拼路径，这里按前缀分派：不认识的子方法返回 null 让面板能渲染，
    // 但明确「不做什么」的（安装内核）要报错，不能假装成功。
    if let Some(rest) = method.strip_prefix("piCore.") {
        return match rest {
            // 版本切换归 submodule 指针（scripts/upgrade-core.sh），壳不做在线安装。
            "install" | "switch" | "download" | "rollback" => Err(format!(
                "electronAPI.{method}：内核版本由 submodule 指针决定，请用 scripts/upgrade-core.sh 升级"
            )),
            // 进度流：没有安装动作就没有进度，静默即可。
            "onProgress" | "onStatus" => Ok(Value::Null),
            // 其余查询：给 null，界面按「没有数据」渲染，而不是抛错清空整个弹窗。
            _ => Ok(Value::Null),
        };
    }
    if method.starts_with("updates.") || method.starts_with("update.") {
        return Ok(Value::Null);
    }

    match method.as_str() {
        "getHostState" | "hostState" => Ok(json!({
            "state": "ready",
            "label": format!("rpi {} · {}", rpiforge_core_rpc::PI_BASELINE, core_binary().display()),
            "blocking": false
        })),
        "browserGetState" => Ok(json!({
            "url": "", "title": "", "loading": false,
            "canGoBack": false, "canGoForward": false, "visible": false
        })),
        "appVersion" | "getAppVersion" => Ok(json!("0.1.0")),
        // 内置浏览器面板在 RPiForge 里没有对应物（Electron <webview> 的能力）。
        m if m.starts_with("browser") => Ok(json!({
            "url": "", "title": "", "loading": false,
            "canGoBack": false, "canGoForward": false, "visible": false
        })),
        // 纯「通知宿主」的方法：没有实现也不该让 UI 抛未捕获拒绝。
        // 列白名单而不是一律成功，未列出的仍报错，不掩盖真正的缺口。
        "setTheme" | "setStreamingThrottle" | "setUiZoom" | "setZoom" | "setNativeTheme"
        | "focusWindow" | "minimize" | "setTitle" | "setDockBadge" | "openExternal"
        | "onUpdateSnapshot" | "checkForUpdates" | "downloadUpdate" | "installUpdate" => {
            Ok(Value::Null)
        }
        _ => Err(format!(
            "electronAPI.{method} 尚未在 Rust 侧实现（Tauri 桥接中）。参数：{args:?}"
        )),
    }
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
pub fn list_sessions(state: State<'_, AppState>) -> Vec<SessionSummary> {
    state
        .ids()
        .into_iter()
        .filter_map(|id| {
            let (cwd, session_dir) = state.snapshot(&id)?;
            Some(SessionSummary {
                session_id: id,
                cwd,
                session_dir,
            })
        })
        .collect()
}

#[tauri::command]
pub fn close_session(state: State<'_, AppState>, session_id: String) -> bool {
    if let Some(journal) = state.journal(&session_id) {
        let guard = journal.lock().expect("日志锁中毒");
        let _ = state.store().touch_progress(
            &session_id,
            guard.last_seq(),
            guard.message_count(),
            Some(guard.first_message()),
        );
    }
    state.forget_session(&session_id);
    state.remove(&session_id)
}

#[tauri::command]
pub fn list_history(state: State<'_, AppState>) -> Result<Vec<SessionMeta>, String> {
    state
        .store()
        .list()
        .map_err(|error| format!("读会话列表失败：{error}"))
}

/// 从磁盘重建转录。**不碰内核**：内核没起、甚至二进制不在，历史照样能看。
#[tauri::command]
pub fn load_transcript(state: State<'_, AppState>, session_id: String) -> Result<Transcript, String> {
    state
        .store()
        .transcript(&session_id)
        .map_err(|error| format!("重建转录失败：{error}"))
}

#[tauri::command]
pub async fn send_prompt(
    state: State<'_, AppState>,
    session_id: String,
    text: String,
) -> Result<Value, String> {
    prompt_session(&state, &session_id, text).await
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

/// 兜底：内核有 50+ 条命令，壳不打算一条条包成类型化命令。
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
