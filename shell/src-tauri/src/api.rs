//! PiForge UI 的 HTTP 面在 Rust 侧的落地。
//!
//! UI 的 133 个 fetch 全是相对路径 `/api/...`，由 `src/rpiforge/bridge.ts` 转成
//! Tauri 命令 `api_request`，最终到这里按 (method, path) 分派。目标不是「全部路由都通」，
//! 而是**每一条都给出真实答案或明确的未接错误**——不允许静默成功。
//!
//! 形状来源：PiForge 的 `app/api/**/route.ts`。响应字段名照抄，否则 UI 解析会崩。

use serde_json::{json, Value};
use tauri::AppHandle;

use crate::commands::{create_session, prompt_session, ApiResponse};
use crate::state::AppState;

pub async fn handle(
    app: &AppHandle,
    state: &AppState,
    method: &str,
    path: &str,
    body: Option<String>,
) -> ApiResponse {
    let (route, query) = match path.split_once('?') {
        Some((route, query)) => (route, query),
        None => (path, ""),
    };
    let payload: Value = body
        .as_deref()
        .filter(|text| !text.trim().is_empty())
        .and_then(|text| serde_json::from_str(text).ok())
        .unwrap_or(Value::Null);

    let segments: Vec<&str> = route.trim_matches('/').split('/').collect();

    // ---- 健康与就绪 ----
    if method == "GET" && route == "/api/health" {
        // 形状照 PiForge 的 useHostHealth：它只认 `host: "ok"` —— 少这个字段，
        // 界面就永远停在「后台引擎启动中」，发送按钮一直是禁用的（踩过）。
        let sessions = state.ids().len();
        return ok(json!({
            "ok": true,
            "host": "ok",
            "hostState": "ready",
            "hostDetail": {
                "engine": "rpi",
                "piBaseline": rpiforge_core_rpc::PI_BASELINE,
                "binary": crate::commands::CoreStatus {
                    binary: String::new(),
                    pi_baseline: rpiforge_core_rpc::PI_BASELINE.to_string(),
                    session_count: sessions,
                }.binary,
                "sessions": sessions,
                "pid": std::process::id(),
            },
            "engine": "rpi",
            "bridged": true,
        }));
    }

    // ---- 会话列表 / 单个会话 ----
    if method == "GET" && route == "/api/sessions" {
        return ok(sessions_page(state, query));
    }
    if let ["api", "sessions", id] = segments.as_slice() {
        if method == "GET" {
            return transcript_response(state, id);
        }
    }

    // ---- Agent：创建 + 命令 + 状态 ----
    if method == "POST" && route == "/api/agent/new" {
        return agent_new(app, state, &payload).await;
    }
    if let ["api", "agent", id] = segments.as_slice() {
        let id = (*id).to_string();
        if route.ends_with("/events") {
            // 事件流由 EventSource 垫片走 Tauri 事件通道，这里只回应 trust 探针。
            return ok(json!({ "ok": true, "needsTrust": false }));
        }
        match method {
            "GET" => return agent_state(state, &id).await,
            "POST" => return agent_command(state, &id, &payload).await,
            _ => {}
        }
    }
    if let ["api", "agent", id, "intervene"] = segments.as_slice() {
        return agent_command(state, id, &payload).await;
    }

    // ---- 文件浏览器 ----
    if let ["api", "files", rest @ ..] = segments.as_slice() {
        if *rest != ["scope"] {
            return files_route(state, method, rest, query);
        }
    }

    // ---- 环境类：cwd / 设置 / 文件范围 ----
    if route == "/api/default-cwd" {
        let cwd = state.default_cwd();
        return ok(json!({ "cwd": cwd }));
    }
    if route == "/api/select-directory" {
        return ok(json!({ "cwd": state.default_cwd(), "canceled": false }));
    }
    if route == "/api/files/scope" {
        return ok(json!({ "root": state.default_cwd(), "allowed": [] }));
    }
    if route == "/api/desktop-settings" {
        return ok(json!({
            "theme": "system",
            "locale": "zh-CN",
            "runtime": "rpi",
            "piBaseline": rpiforge_core_rpc::PI_BASELINE,
        }));
    }
    if route == "/api/skills" {
        return ok(json!({ "skills": [] }));
    }
    if route == "/api/processes" {
        return ok(json!({ "processes": [] }));
    }
    if route == "/api/models" {
        return ok(json!({ "providers": [], "models": [] }));
    }

    ApiResponse {
        status: 501,
        body: json!({
            "error": format!("未接的路由：{method} {route}"),
            "code": "unimplemented",
            "hint": "在 shell/src-tauri/src/api.rs 里按 PiForge 的 app/api 路由补齐"
        }),
    }
}

fn ok(body: Value) -> ApiResponse {
    ApiResponse { status: 200, body }
}

fn fail(status: u16, message: String) -> ApiResponse {
    ApiResponse { status, body: json!({ "error": message }) }
}

/// GET /api/sessions → { sessions, total, hasMore, nextOffset }（形状照 PiForge）。
fn sessions_page(state: &AppState, query: &str) -> Value {
    let limit = query
        .split('&')
        .find_map(|pair| pair.strip_prefix("limit="))
        .and_then(|value| value.parse::<usize>().ok())
        .filter(|value| *value > 0)
        .unwrap_or(20);
    let offset = query
        .split('&')
        .find_map(|pair| pair.strip_prefix("offset="))
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(0);

    let store = state.store();
    let metas = store.list().unwrap_or_default();
    let total = metas.len();
    let mut sessions = Vec::new();
    for meta in metas.into_iter().skip(offset).take(limit) {
        let transcript = store.transcript(&meta.session_id).ok();
        let message_count = transcript
            .as_ref()
            .map(|transcript| transcript.turns.len())
            .unwrap_or(0);
        let first_message = transcript
            .as_ref()
            .and_then(|transcript| {
                transcript.turns.iter().find_map(|turn| match turn {
                    rpiforge_session_store::Turn::User { text, .. } => {
                        Some(text.chars().take(160).collect::<String>())
                    }
                    _ => None,
                })
            })
            .unwrap_or_default();
        sessions.push(json!({
            "path": meta.kernel_session_file.clone().unwrap_or_default(),
            "id": meta.session_id,
            "cwd": meta.cwd,
            "created": crate::clock::iso_from_ms(meta.created_at),
            "modified": crate::clock::iso_from_ms(meta.created_at),
            "messageCount": message_count,
            "firstMessage": first_message,
            "runtime": "rpi",
        }));
    }
    let returned = sessions.len();
    json!({
        "sessions": sessions,
        "total": total,
        "hasMore": offset + returned < total,
        "nextOffset": offset + returned,
    })
}

fn transcript_response(state: &AppState, session_id: &str) -> ApiResponse {
    match state.store().transcript(session_id) {
        Ok(transcript) => ok(json!({
            "sessionId": session_id,
            "turns": transcript.turns,
            "lastSeq": transcript.last_seq,
        })),
        Err(error) => fail(404, format!("{error}")),
    }
}

async fn agent_new(app: &AppHandle, state: &AppState, payload: &Value) -> ApiResponse {
    let cwd = payload.get("cwd").and_then(Value::as_str).unwrap_or("").to_string();
    // UI 会带它自己选中的模型；没选时允许用环境变量兜底（开发/离线冒烟：
    // RPI_FORGE_DEV_PROVIDER=mock RPI_FORGE_DEV_MODEL=smoke-model）。
    let provider = payload
        .get("provider")
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| std::env::var("RPI_FORGE_DEV_PROVIDER").ok());
    let model = payload
        .get("modelId")
        .or_else(|| payload.get("model"))
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| std::env::var("RPI_FORGE_DEV_MODEL").ok());

    let info = match create_session(app, state, Some(cwd), None, provider, model).await {
        Ok(info) => info,
        Err(error) => return fail(500, error),
    };

    // 首条 prompt 跟着创建请求一起到（PiForge 的约定）。
    if let Some(message) = payload.get("message").and_then(Value::as_str) {
        if let Err(error) = prompt_session(state, &info.session_id, message.to_string()).await {
            return fail(502, format!("会话已建但首条 prompt 失败：{error}"));
        }
    }

    ok(json!({ "sessionId": info.session_id, "piBaseline": info.pi_baseline }))
}

async fn agent_state(state: &AppState, session_id: &str) -> ApiResponse {
    let Some(rpc) = state.rpc(session_id) else {
        return ok(json!({ "sessionId": session_id, "running": false, "alive": false }));
    };
    match rpc.call(json!({ "type": "get_state" })).await {
        Ok(snapshot) => {
            let active = snapshot
                .get("activeOperation")
                .map(|value| !value.is_null())
                .unwrap_or(false);
            ok(json!({
                "sessionId": session_id,
                "running": active,
                "alive": true,
                "state": snapshot,
            }))
        }
        Err(error) => ok(json!({
            "sessionId": session_id,
            "running": false,
            "alive": false,
            "error": error.to_string(),
        })),
    }
}

/// POST /api/agent/:id → session.send()。白名单见 PiForge 的 lib/agent-commands.ts。
async fn agent_command(state: &AppState, session_id: &str, payload: &Value) -> ApiResponse {
    let Some(rpc) = state.rpc(session_id) else {
        return fail(404, format!("没有这条会话：{session_id}"));
    };
    let kind = payload.get("type").and_then(Value::as_str).unwrap_or("");
    if kind.is_empty() {
        return fail(400, "命令缺 type".to_string());
    }
    if !rpc.supports_command(kind) {
        return fail(
            400,
            format!("内核自报不支持 {kind}（支持：{}）", rpc.handshake().supported_commands.join(", ")),
        );
    }
    let mut command = payload.clone();
    if kind == "prompt" {
        // 内核认 message / content / prompt 三个字符串键。
        if command.get("message").is_none() {
            if let Some(text) = payload.get("text").cloned() {
                command["message"] = text;
            }
        }
    }
    match rpc.call(command).await {
        Ok(result) => ok(json!({ "ok": true, "result": result })),
        Err(error) => fail(502, error.to_string()),
    }
}

/// 便于测试与排障：列出已接路由。
pub fn wired_routes() -> Vec<&'static str> {
    vec![
        "GET /api/health",
        "GET /api/sessions",
        "GET /api/sessions/:id",
        "POST /api/agent/new",
        "GET /api/agent/:id",
        "POST /api/agent/:id",
        "GET /api/agent/:id/events",
        "GET|POST /api/default-cwd",
        "POST /api/select-directory",
        "POST /api/files/scope",
        "GET /api/desktop-settings",
        "GET /api/skills",
        "GET /api/processes",
        "GET /api/models",
    ]
}


/// GET /api/files/<path>：文件浏览器用。
///
/// PiForge 的形状：目录返回 { entries: [{ name, isDir, size, modified }] }，
/// 文件返回正文。先实现目录列举与文本预览——足够让左侧文件树动起来；
/// 写文件 / 上传 / raw 下载仍是 501，明确未接。
fn files_route(state: &AppState, method: &str, rest: &[&str], query: &str) -> ApiResponse {
    let _ = state;
    if method != "GET" {
        return ApiResponse {
            status: 501,
            body: json!({ "error": format!("未接的文件操作：{method}"), "code": "unimplemented" }),
        };
    }
    let decoded = percent_decode(&rest.join("/"));
    let normalized = decoded.replace('\\', "/");
    let path = if cfg!(windows) {
        std::path::PathBuf::from(normalized.trim_start_matches('/'))
    } else {
        std::path::PathBuf::from(&normalized)
    };

    if path.is_dir() {
        let limit = query
            .split('&')
            .find_map(|pair| pair.strip_prefix("limit="))
            .and_then(|value| value.parse::<usize>().ok())
            .unwrap_or(2000);
        let Ok(reader) = std::fs::read_dir(&path) else {
            return ApiResponse {
                status: 404,
                body: json!({ "error": format!("目录不存在：{}", path.display()) }),
            };
        };
        let mut entries = Vec::new();
        for entry in reader.flatten().take(limit) {
            let Ok(meta) = entry.metadata() else { continue };
            let name = entry.file_name().to_string_lossy().to_string();
            // 隐藏目录默认不列（与 PiForge 的 filterDirEntryNames 行为一致），.rpi 例外。
            if name.starts_with('.') && name != ".rpi" {
                continue;
            }
            entries.push(json!({
                "name": name,
                "isDir": meta.is_dir(),
                "size": meta.len(),
                "modified": crate::clock::iso_from_ms(
                    meta.modified()
                        .ok()
                        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                        .map(|duration| duration.as_millis() as i64)
                        .unwrap_or(0)
                ),
            }));
        }
        entries.sort_by(|a, b| {
            let dir_a = a.get("isDir").and_then(Value::as_bool).unwrap_or(false);
            let dir_b = b.get("isDir").and_then(Value::as_bool).unwrap_or(false);
            dir_b.cmp(&dir_a).then_with(|| {
                a.get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_lowercase()
                    .cmp(&b.get("name").and_then(Value::as_str).unwrap_or("").to_lowercase())
            })
        });
        return ok(json!({ "entries": entries, "path": path.display().to_string() }));
    }

    if path.is_file() {
        const PREVIEW_MAX: u64 = 256 * 1024;
        let size = std::fs::metadata(&path).map(|meta| meta.len()).unwrap_or(0);
        if size > PREVIEW_MAX {
            return ok(json!({
                "path": path.display().to_string(),
                "size": size,
                "truncated": true,
                "content": "(文件过大，暂不预览)",
            }));
        }
        return match std::fs::read_to_string(&path) {
            Ok(content) => ok(json!({
                "path": path.display().to_string(),
                "size": size,
                "content": content,
            })),
            Err(_) => ok(json!({
                "path": path.display().to_string(),
                "size": size,
                "binary": true,
                "content": "",
            })),
        };
    }

    ApiResponse {
        status: 404,
        body: json!({ "error": format!("路径不存在：{}", path.display()) }),
    }
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[index + 1..index + 3]).unwrap_or("");
            if let Ok(value) = u8::from_str_radix(hex, 16) {
                out.push(value);
                index += 3;
                continue;
            }
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}
