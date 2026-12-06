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
    #[cfg(debug_assertions)]
    eprintln!("api {method} {route}");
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
        match method {
            "GET" => return transcript_response(state, id),
            "DELETE" => return delete_session(state, id),
            _ => {}
        }
    }

    // ---- Agent：创建 + 命令 + 状态 ----
    if method == "POST" && route == "/api/agent/new" {
        return agent_new(app, state, &payload).await;
    }
    // 注意：这是 4 段路由。以前它被塞进下面 3 段的 if let 里（判 route.ends_with("/events")），
    // 那个分支永远匹配不到 —— /api/agent/:id/events 的 trust 探针一直落到末尾 501。
    if let ["api", "agent", _id, "events"] = segments.as_slice() {
        // 事件流由 EventSource 垫片走 Tauri 事件通道，这里只回应 trust 探针。
        return ok(json!({ "ok": true, "needsTrust": false }));
    }
    if let ["api", "agent", id] = segments.as_slice() {
        let id = (*id).to_string();
        match method {
            "GET" => return agent_state(state, &id).await,
            "POST" => return agent_command(state, &id, &payload).await,
            _ => {}
        }
    }
    // ---- 内核命令的显式路由：队列 / 停止 / 统计 / 模型档位 ----
    //
    // POST /api/agent/:id 本来就能透传任何内核命令，但那要求调用方自己知道协议。
    // 这四条把「界面需要的语义」固定下来（GET 队列、DELETE 取消、POST 停止、GET 统计），
    // 前端不必再拼内核帧。
    if let ["api", "agent", id, action] = segments.as_slice() {
        let id = (*id).to_string();
        let Some(rpc) = state.rpc(&id) else {
            return fail(404, format!("没有这条会话：{id}"));
        };
        let unsupported = |command: &str| {
            fail(
                400,
                format!("内核自报不支持 {command}（支持：{}）", rpc.handshake().supported_commands.join(", ")),
            )
        };
        return match *action {
            "queue" => match method {
                "GET" => {
                    if !rpc.supports_command("get_queue") {
                        return unsupported("get_queue");
                    }
                    match rpc.call(json!({ "type": "get_queue" })).await {
                        Ok(value) => ok(queue_view(&value)),
                        Err(error) => fail(502, error.to_string()),
                    }
                }
                "POST" | "PUT" => {
                    if !rpc.supports_command("queue_message") {
                        return unsupported("queue_message");
                    }
                    let text = payload
                        .get("text")
                        .or_else(|| payload.get("message"))
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim()
                        .to_string();
                    if text.is_empty() {
                        return fail(400, "text 不能为空".to_string());
                    }
                    let command = json!({
                        "type": "queue_message",
                        "message": text,
                        "deliverAs": "nextTurn",
                    });
                    match rpc.call(command).await {
                        Ok(value) => ok(json!({ "queued": text, "result": value })),
                        Err(error) => fail(502, error.to_string()),
                    }
                }
                "DELETE" => match query_value(query, "id").filter(|value| !value.is_empty()) {
                    Some(entry_id) => {
                        if !rpc.supports_command("cancel_queued") {
                            return unsupported("cancel_queued");
                        }
                        let command = json!({ "type": "cancel_queued", "entryId": entry_id });
                        match rpc.call(command).await {
                            Ok(_) => ok(json!({ "cancelled": entry_id })),
                            Err(error) => fail(502, error.to_string()),
                        }
                    }
                    None => {
                        if !rpc.supports_command("clear_queue") {
                            return unsupported("clear_queue");
                        }
                        match rpc.call(json!({ "type": "clear_queue" })).await {
                            Ok(_) => ok(json!({ "cleared": true })),
                            Err(error) => fail(502, error.to_string()),
                        }
                    }
                },
                _ => fail(405, format!("未接的方法：{method} /api/agent/:id/queue")),
            },
            "stop" => {
                // 两档语义要分开：中断这一轮 vs 停掉整条 run（内核两个命令）
                let mode = payload.get("mode").and_then(Value::as_str).unwrap_or("run");
                let command = stop_command(mode);
                if !rpc.supports_command(command) {
                    return unsupported(command);
                }
                match rpc.call(json!({ "type": command })).await {
                    Ok(value) => ok(json!({ "stopped": command, "result": value })),
                    Err(error) => fail(502, error.to_string()),
                }
            }
            "stats" => {
                if !rpc.supports_command("get_stats") {
                    return unsupported("get_stats");
                }
                match rpc.call(json!({ "type": "get_stats" })).await {
                    Ok(value) => ok(value),
                    Err(error) => fail(502, error.to_string()),
                }
            }
            "models" => {
                if !rpc.supports_command("get_available_models") {
                    return unsupported("get_available_models");
                }
                match rpc.call(json!({ "type": "get_available_models" })).await {
                    Ok(value) => ok(value),
                    Err(error) => fail(502, error.to_string()),
                }
            }
            "thinking-levels" => {
                if !rpc.supports_command("get_available_thinking_levels") {
                    return unsupported("get_available_thinking_levels");
                }
                match rpc.call(json!({ "type": "get_available_thinking_levels" })).await {
                    Ok(value) => ok(value),
                    Err(error) => fail(502, error.to_string()),
                }
            }
            // 下面这条老路由（人工介入）走同一通道：它的语义就是「转发一条内核命令」
            "intervene" => agent_command(state, &id, &payload).await,
            _ => fail(404, format!("没有这条 agent 子路由：{action}")),
        };
    }

    if let ["api", "agent", id, "intervene"] = segments.as_slice() {
        return agent_command(state, id, &payload).await;
    }

    // ---- 文件浏览器 ----
    if method == "POST" && route == "/api/files/apply" {
        return apply_code_route(state, &payload);
    }
    if let ["api", "files", rest @ ..] = segments.as_slice() {
        if *rest != ["scope"] {
            return match method {
                "GET" => files_route(state, method, rest, query),
                "PUT" | "POST" | "PATCH" => file_write(method, rest, body.as_deref()),
                _ => ApiResponse {
                    status: 405,
                    body: json!({ "error": format!("未接的方法：{method} /api/files") }),
                },
            };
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
        // PiForge 用 POST 声明「这个项目的可访问范围」。壳把默认 cwd 当唯一允许根，
        // 与「项目隔离」语义一致（当前还未强制，但形状先对）。
        return ok(json!({ "root": state.default_cwd(), "allowed": [state.default_cwd()] }));
    }
    if route == "/api/providers" {
        return providers_route();
    }
    if route == "/api/auth/providers" {
        return oauth_providers_route();
    }
    if route == "/api/auth/all-providers" {
        return all_providers_route(state);
    }
    if route == "/api/project-settings" {
        return project_settings_route(state, method, &payload, query);
    }
    if route == "/api/extensions" {
        return match method {
            "GET" => extensions_route(state),
            _ => ApiResponse {
                status: 501,
                body: json!({
                    "error": "扩展的安装/启用/停用尚未实现（需要动内核的扩展加载逻辑）",
                    "code": "unimplemented",
                }),
            },
        };
    }
    if route == "/api/models/auxiliary" {
        return aux_models_route(app);
    }
    if route == "/api/upstream/versions" {
        return upstream_versions_route();
    }
    if route == "/api/upstream" {
        return upstream_route();
    }
    if route == "/api/plugins" {
        return ok(json!({ "plugins": [] }));
    }
    if route == "/api/scene" {
        let Some(dir) = data_dir(app) else {
            return ok(json!({}));
        };
        let settings = crate::agentdir::read_json(&dir.join("desktop-settings.json"));
        return ok(settings.get("scene").cloned().unwrap_or_else(|| json!({})));
    }
    if route == "/api/environment" {
        return ok(json!({ "items": [], "tools": [] }));
    }
    if route == "/api/models-config" {
        return models_config_route(state, method, &payload);
    }
    if route == "/api/skills" {
        return skills_route(state);
    }

    if route == "/api/models-config/test" && method == "POST" {
        return models_config_test_route(&payload).await;
    }
    if route == "/api/skills/search" && method == "POST" {
        return skills_search_route(&payload).await;
    }
    // ---- MCP 宿主：test / resources / read ----
    if route == "/api/mcp/test" && method == "POST" {
        return mcp_test_route(state, &payload).await;
    }
    if route == "/api/mcp/resources" {
        return mcp_resources_route(state, query).await;
    }
    if route == "/api/mcp/resources/read" && method == "POST" {
        return mcp_resource_read_route(state, &payload).await;
    }
    if route == "/api/mcp/auth" {
        // OAuth 流程要开浏览器、接回跳、存 token；壳侧没有这套（内核也没有 OAuth server 元数据）
        return ApiResponse {
            status: 501,
            body: json!({
                "error": "MCP OAuth 未接：需要浏览器回跳与 token 存储，当前只能用无鉴权或静态 header 的 server",
                "code": "unimplemented",
            }),
        };
    }
    // ---- 凭据写入：转发内核的 set_api_key（壳不自己造一份 auth store）----
    if let ["api", "auth", "api-key", provider] = segments.as_slice() {
        return api_key_route(state, method, provider, &payload).await;
    }

    if route == "/api/mcp" {
        if method != "GET" {
            return mcp_write_route(state, method, &payload);
        }
        return mcp_route(state);
    }
    if route == "/api/mcp/toggle" && method == "POST" {
        return mcp_toggle_route(state, &payload);
    }
    if route == "/api/projects/create" && method == "POST" {
        return project_create_route(&payload);
    }
    if route == "/api/tool-outputs" && method == "POST" {
        return tool_outputs_route(state, &payload);
    }
    if route == "/api/trust" && method == "POST" {
        return trust_route(app, &payload);
    }
    if route == "/api/settings" {
        return settings_route(app, method, &payload);
    }
    if route == "/api/git/status" {
        return git_status_route(state, query);
    }
    if route == "/api/git/diff" {
        return git_diff_route(state, query);
    }
    if route == "/api/git/commit" && method == "POST" {
        return git_commit_route(state, &payload);
    }
    if let Some(response) = empty_route(route) {
        return response;
    }
    if let Some(response) = unimplemented_route(route, method) {
        return response;
    }
    if route == "/api/desktop-settings" {
        return ok(json!({
            "theme": "system",
            "locale": "zh-CN",
            "runtime": "rpi",
            "piBaseline": rpiforge_core_rpc::PI_BASELINE,
        }));
    }
    if route == "/api/models" {
        return models_route(state);
    }
    if route == "/api/desktop-settings" {
        return desktop_settings_route(app, method, &payload);
    }
    if route == "/api/file-index" {
        return file_index_route(state, query);
    }
    if route == "/api/processes" {
        return processes_route(state, method, query, &payload);
    }
    if route == "/api/bg-tasks" {
        return bg_tasks_route(state, query);
    }
    if route == "/api/search/sessions" && method == "POST" {
        return session_search_route(state, &payload);
    }
    if route == "/api/__wired" {
        return ok(json!({ "routes": wired_routes() }));
    }

    #[cfg(debug_assertions)]
    eprintln!("UNIMPLEMENTED {method} {route}");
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

    let metas = state.list_meta_cached();
    let total = metas.len();
    let mut sessions = Vec::new();
    for meta in metas.into_iter().skip(offset).take(limit) {
        // 派生统计由写入侧在提交点算好，列表页直接读 meta：O(1)/会话，
        // 不再为了两个字段把整份 events.jsonl 解析一遍。
        let message_count = meta.message_count;
        let first_message = meta.first_message.clone();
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
    match state.transcript_cached(session_id) {
        Some(transcript) => ok(json!({
            "sessionId": session_id,
            "turns": transcript.turns,
            "lastSeq": transcript.last_seq,
        })),
        None => fail(404, format!("没有这条会话的转录：{session_id}")),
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

/// GET /api/__wired：列出已接路由。排障时先看这个，别靠猜。
fn wired_routes() -> Vec<&'static str> {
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


// ---------------------------------------------------------------------------
// 模型目录 / 桌面设置 / 文件写入 / 会话删除
// ---------------------------------------------------------------------------

/// 模型目录的来源只有一处：内核自己的 models.json（`RPI_CODING_AGENT_DIR`）。
/// 壳不复制一份 provider 表 —— 复制就会与内核漂移。
fn read_models_config() -> Value {
    let Some(path) = agent_file("models.json") else {
        return json!({});
    };
    crate::agentdir::read_json(&path)
}

/// GET /api/models → { modelList: [{provider,id,name}], autoRouting }
fn models_route(state: &AppState) -> ApiResponse {
    let mut seen: std::collections::HashSet<(String, String)> = std::collections::HashSet::new();
    let config = read_models_config();
    let mut model_list = Vec::new();
    if let Some(providers) = config.get("providers").and_then(Value::as_object) {
        for (provider_id, provider) in providers {
            let declared = provider.get("models").and_then(Value::as_array).cloned().unwrap_or_default();
            for model in declared {
                let id = model
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                if id.is_empty() {
                    continue;
                }
                let name = model
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or(&id)
                    .to_string();
                model_list.push(json!({ "provider": provider_id, "id": id, "name": name }));
            }
        }
    }
    for (provider, id) in state.kernel_models_cached() {
        if seen.insert((provider.clone(), id.clone())) {
            model_list.push(json!({ "provider": provider, "id": id, "name": id }));
        }
    }

    // 开发态兜底：模型选择器至少要有一项可选，否则界面看起来像坏了。
    if model_list.is_empty() {
        if let (Ok(provider), Ok(model)) = (
            std::env::var("RPI_FORGE_DEV_PROVIDER"),
            std::env::var("RPI_FORGE_DEV_MODEL"),
        ) {
            model_list.push(json!({ "provider": provider, "id": model, "name": model }));
        }
    }
    #[cfg(debug_assertions)]
    eprintln!("models: {} 项（内核内置 + models.json 合并）", model_list.len());
    ok(json!({
        "modelList": model_list,
        "autoRouting": { "fast": Value::Null, "strong": Value::Null },
    }))
}

fn data_dir(app: &AppHandle) -> Option<std::path::PathBuf> {
    use tauri::Manager;
    app.path().app_data_dir().ok()
}

/// GET|POST /api/desktop-settings：存在壳自己的 app_data 里（原子写）。
fn desktop_settings_route(app: &AppHandle, method: &str, payload: &Value) -> ApiResponse {
    let Some(dir) = data_dir(app) else {
        return fail(500, "取应用数据目录失败".to_string());
    };
    let path = dir.join("desktop-settings.json");
    let mut current = std::fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .unwrap_or_else(|| json!({}));

    if method == "POST" || method == "PATCH" || method == "PUT" {
        merge_settings(&mut current, payload);
        let _ = std::fs::create_dir_all(&dir);
        let tmp = dir.join("desktop-settings.json.tmp");
        let body = serde_json::to_vec_pretty(&current).unwrap_or_else(|_| b"{}".to_vec());
        if std::fs::write(&tmp, &body).is_err() || std::fs::rename(&tmp, &path).is_err() {
            return fail(500, "写 desktop-settings.json 失败".to_string());
        }
    }
    ok(current)
}

/// 设置是「按 key 覆盖」语义：PiForge 的 POST 只发改动的字段。
fn merge_settings(current: &mut Value, patch: &Value) {
    if let (Some(store), Value::Object(patch)) = (current.as_object_mut(), patch) {
        for (key, value) in patch {
            store.insert(key.clone(), value.clone());
        }
    }
}

/// PUT|POST /api/files/<path>：保存文件。body 支持 {content} 或裸文本。
fn file_write(method: &str, rest: &[&str], body: Option<&str>) -> ApiResponse {
    if method != "PUT" && method != "POST" && method != "PATCH" {
        return ApiResponse {
            status: 405,
            body: json!({ "error": format!("不支持的方法：{method}") }),
        };
    }
    let decoded = percent_decode(&rest.join("/"));
    let normalized = decoded.replace('\\', "/");
    let path = if cfg!(windows) {
        std::path::PathBuf::from(normalized.trim_start_matches('/'))
    } else {
        std::path::PathBuf::from(&normalized)
    };
    let text = body.unwrap_or("");
    let content = serde_json::from_str::<Value>(text)
        .ok()
        .and_then(|value| value.get("content").and_then(Value::as_str).map(str::to_string))
        .unwrap_or_else(|| text.to_string());
    match std::fs::write(&path, content.as_bytes()) {
        Ok(()) => ok(json!({ "path": path.display().to_string(), "bytes": content.len() })),
        Err(error) => fail(500, format!("写文件失败：{error}")),
    }
}

/// DELETE /api/sessions/<id>：删壳自己的日志；内核会话文件只删路径明确的那个。
fn delete_session(state: &AppState, session_id: &str) -> ApiResponse {
    let store = state.store();
    let meta = store.read_meta(session_id).ok();
    if let Some(meta) = meta {
        if let Some(file) = meta.kernel_session_file.as_deref() {
            let path = std::path::PathBuf::from(file);
            if path.starts_with(store.root().parent().unwrap_or(store.root())) {
                let _ = std::fs::remove_file(&path);
            }
        }
    }
    let dir = store.root().join(session_id);
    match std::fs::remove_dir_all(&dir) {
        Ok(()) => ok(json!({ "deleted": session_id })),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            ok(json!({ "deleted": session_id, "missing": true }))
        }
        Err(error) => fail(500, format!("删会话失败：{error}")),
    }
}


#[cfg(test)]
pub mod test_support {
    /// 环境变量与进程 cwd 是全局状态：所有会改它们的测试都必须先拿这把锁。
    pub static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 状态解析认得出未跟踪与重命名() {
        // "?? a.txt" + "R  new.rs" + 原路径 "old.rs"
        let raw = "?? a.txt\0R  new.rs\0old.rs\0";
        let files = super::parse_porcelain(raw);
        assert_eq!(files.len(), 2, "重命名的原路径不能算成一条：{:?}", files);
        assert_eq!(files[0].path, "a.txt");
        assert_eq!(files[0].status, "??");
        assert_eq!(files[1].path, "new.rs");
        assert_eq!(files[1].status, "R");
    }

    #[test]
    fn 未跟踪文件造得出一份统一_diff() {
        let diff = super::untracked_diff("src/a.txt", "one\ntwo\n");
        assert!(diff.starts_with("diff --git a/src/a.txt b/src/a.txt"), "{diff}");
        assert!(diff.contains("--- /dev/null"), "{diff}");
        assert!(diff.contains("@@ -0,0 +1,2 @@"), "{diff}");
        assert!(diff.contains("+one\n+two"), "{diff}");
    }

    #[test]
    fn 查询串取值会解码() {
        let query = "cwd=D%3A/Pi/RPiForge&path=src%2Fapi.rs";
        assert_eq!(super::query_value(query, "cwd").as_deref(), Some("D:/Pi/RPiForge"));
        assert_eq!(super::query_value(query, "path").as_deref(), Some("src/api.rs"));
        assert_eq!(super::query_value(query, "missing"), None);
    }

    #[test]
    fn 补全先给根目录再按名字命中() {
        let files = vec![
            "README.md".to_string(),
            "shell/ui/src/Composer.tsx".to_string(),
            "shell/ui/src/components/Composer.tsx".to_string(),
            "tools/golden/Composer.txt".to_string(),
        ];
        let root = super::file_matches(&files, "", 10);
        assert!(root.iter().any(|(path, is_dir)| path == "README.md" && !*is_dir), "根目录里的文件：{:?}", root);
        assert!(root.iter().any(|(path, is_dir)| path == "shell" && *is_dir), "根目录里的目录：{:?}", root);
        // 文件名命中优先（两个 Composer.tsx 都在前面），再补路径命中
        let hits = super::file_matches(&files, "composer", 10);
        assert_eq!(hits.len(), 3, "{:?}", hits);
        assert!(hits[0].0.ends_with("Composer.tsx"));
        assert!(super::file_matches(&files, "composer", 1).len() == 1, "cap 生效");
        assert!(super::file_matches(&files, "没有这个", 10).is_empty());
    }

    #[test]
    fn 队列视图三种形状都认得() {
        let flat = serde_json::json!({ "entries": [
            { "entryId": "a1", "status": "queued", "text": "第一条" },
            { "entryId": "a2", "status": "delivering", "text": "正在发" }
        ]});
        let view = super::queue_view(&flat);
        assert_eq!(view["count"], 1, "只留 status=queued：{view}");
        assert_eq!(view["items"][0]["id"], "a1");
        assert_eq!(view["items"][0]["text"], "第一条");
        // 直接数组 + message 字段
        let array = serde_json::json!([{ "id": "b1", "message": "第二条" }]);
        let view = super::queue_view(&array);
        assert_eq!(view["count"], 1);
        assert_eq!(view["items"][0]["text"], "第二条");
        // 认不出来的形状：整条塞进 text，别装作空队列
        let weird = serde_json::json!({ "entryId": "c1", "payload": { "x": 1 } });
        let view = super::queue_view(&weird);
        assert_eq!(view["count"], 1);
        assert!(view["items"][0]["text"].as_str().unwrap().contains("payload"), "{view}");
        assert_eq!(super::queue_view(&serde_json::json!(null))["count"], 0);
    }

    #[test]
    fn 停止有中断一轮与停整条两档() {
        assert_eq!(super::stop_command("turn"), "abort");
        assert_eq!(super::stop_command("run"), "stop_run");
        assert_eq!(super::stop_command(""), "stop_run", "默认停整条 run");
    }

    #[test]
    fn 空答复与未接分得开() {
        // 没有后端的读接口：200 + 空 + note
        let processes = super::empty_route("/api/processes").expect("要有空答复");
        assert_eq!(processes.status, 200);
        assert_eq!(processes.body["processes"].as_array().unwrap().len(), 0);
        assert!(processes.body["note"].as_str().unwrap().contains("没有这个子系统"));
        let memory = super::empty_route("/api/memory/recall").expect("memory 前缀也要认");
        assert_eq!(memory.body["hits"].as_array().unwrap().len(), 0);
        // 真未接：501 + 原因
        let install = super::unimplemented_route("/api/skills/install", "POST").expect("要 501");
        assert_eq!(install.status, 501);
        assert!(install.body["error"].as_str().unwrap().contains("未接"));
        assert!(super::unimplemented_route("/api/health", "GET").is_none());
    }

    #[test]
    fn 探测模型优先非推理() {
        let entry = serde_json::json!({
            "models": [
                { "id": "thinker", "reasoning": true },
                { "id": "fast", "reasoning": false }
            ]
        });
        assert_eq!(super::probe_model(&entry).as_deref(), Some("fast"));
        let only_reasoning = serde_json::json!({ "models": [{ "id": "only", "reasoning": true }] });
        assert_eq!(super::probe_model(&only_reasoning).as_deref(), Some("only"), "没有非推理的就退而取第一个");
        assert!(super::probe_model(&serde_json::json!({})).is_none());
    }

    #[test]
    fn 安装量按前端口径格式化() {
        assert_eq!(super::format_installs(Some(1)), "1 install");
        assert_eq!(super::format_installs(Some(999)), "999 installs");
        assert_eq!(super::format_installs(Some(1_200)), "1.2K installs");
        assert_eq!(super::format_installs(Some(3_000_000)), "3M installs");
        assert_eq!(super::format_installs(None), "");
        assert_eq!(super::format_installs(Some(0)), "");
    }

    #[test]
    fn 项目名与分页的边界() {
        assert!(super::valid_project_name("my-project"));
        assert!(!super::valid_project_name(".."), "不能是 ..");
        assert!(!super::valid_project_name("a/b"), "不能带分隔符");
        assert!(!super::valid_project_name("C:x"), "不能带盘符");
        assert!(!super::valid_project_name("   "));
        let text = "1\n2\n3\n4\n5";
        let (page, total, more) = super::page_lines(text, 0, 2);
        assert_eq!((page.as_str(), total, more), ("1\n2", 5, true));
        let (page, total, more) = super::page_lines(text, 4, 10);
        assert_eq!((page.as_str(), total, more), ("5", 5, false));
        let (page, _, more) = super::page_lines(text, 99, 10);
        assert!(page.is_empty() && !more, "越过末尾给空页");
    }

    #[test]
    fn mcp_配置的增删改() {
        let mut doc = serde_json::json!({ "mcpServers": { "a": { "command": "x" } } });
        super::mcp_upsert(&mut doc, "b", serde_json::json!({ "url": "http://127.0.0.1:9/mcp" }));
        assert_eq!(doc["mcpServers"]["b"]["url"], "http://127.0.0.1:9/mcp");
        assert_eq!(doc["mcpServers"]["a"]["command"], "x", "覆盖不碰别的 server");
        assert!(super::mcp_remove(&mut doc, "a"));
        assert!(!super::mcp_remove(&mut doc, "a"), "删两次第二次是 false");
        assert!(doc["mcpServers"].get("a").is_none());
        // 空文档也能写进去（内核可能给一份没有 mcpServers 的 json）
        let mut empty = serde_json::json!({});
        super::mcp_upsert(&mut empty, "c", serde_json::json!({}));
        assert!(empty["mcpServers"]["c"].is_object());
    }

    #[test]
    fn 日志只取尾部若干行() {
        let text = "1\n2\n3\n4\n5\n";
        assert_eq!(super::tail_lines(text, 2), "4\n5");
        assert_eq!(super::tail_lines(text, 99), "1\n2\n3\n4\n5", "行数不够就整份");
    }

    #[test]
    fn 抠不出正文时退回整行() {
        // 这条事件没有 text/delta，只有一个路径：退回整行（前端据此仍能定位到关键词）
        let line = r#"{"type":"tool_result","payload":{"path":"D:/Pi/RPiForge/build/smoke-work/smoke.txt"}}"#;
        let (_, body) = super::event_role_and_text(line);
        assert!(body.contains("smoke.txt"), "退回整行才找得到关键词：{body}");
    }

    #[test]
    fn 事件正文按形状优先级取() {
        // 真实形状 1：message.content[] 的文本块
        let line = r#"{"type":"message_end","message":{"role":"assistant","content":[{"type":"text","text":"窗口按钮画好了"}]}}"#;
        assert_eq!(super::event_role_and_text(line), ("assistant".to_string(), "窗口按钮画好了".to_string()));
        // 真实形状 2：message_end 之前的增量
        let line = r#"{"type":"message_update","delta":"半句"}"#;
        assert_eq!(super::event_role_and_text(line).1, "半句");
        // 真实形状 3：壳自己的 journal 事件（payload.text）
        let line = r#"{"seq":1,"source":"shell","payload":{"type":"prompt","text":"帮我接上搜索"}}"#;
        assert_eq!(super::event_role_and_text(line).1, "帮我接上搜索");
        // 解不开就退回整行，不返回空串装作「没命中」
        let line = "不是 JSON 的一行";
        assert_eq!(super::event_role_and_text(line).1, "不是 JSON 的一行");
    }

    #[test]
    fn 任务_id_不接受穿越() {
        assert!(super::valid_task_id("3"));
        assert!(super::valid_task_id("bg_9-a"));
        assert!(!super::valid_task_id("../etc/passwd"));
        assert!(!super::valid_task_id("a/b"));
        assert!(!super::valid_task_id(""));
    }

    #[test]
    fn percent_decode_roundtrip() {
        assert_eq!(percent_decode("D%3A/Pi/RPi%20Forge"), "D:/Pi/RPi Forge");
        assert_eq!(percent_decode("plain"), "plain");
        assert_eq!(percent_decode("%zz"), "%zz");
    }

    #[test]
    fn merge_settings_overwrites_only_given_keys() {
        let mut current = json!({ "theme": "light", "locale": "en" });
        merge_settings(&mut current, &json!({ "theme": "dark" }));
        assert_eq!(current["theme"], "dark");
        assert_eq!(current["locale"], "en");
    }

    #[test]
    fn file_write_accepts_json_and_raw_body() {
        let dir = std::env::temp_dir().join(format!("rpiforge-write-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("a.txt");
        let rest = vec![target.to_string_lossy().replace('\\', "/")];
        let rest: Vec<&str> = rest[0].split('/').filter(|p| !p.is_empty()).collect();

        let response = file_write("PUT", &rest, Some(r#"{"content":"来自 JSON"}"#));
        assert_eq!(response.status, 200, "{:?}", response.body);
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "来自 JSON");

        let response = file_write("PUT", &rest, Some("裸文本"));
        assert_eq!(response.status, 200);
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "裸文本");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn models_route_flattens_models_json() {
        let _guard = crate::api::test_support::ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("rpiforge-models-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("models.json"),
            r#"{"providers":{"mock":{"api":"openai-completions","models":[{"id":"smoke-model","name":"Smoke"}]}}}"#,
        )
        .unwrap();
        // 环境变量是进程级的：这一个测试独占它（同文件里没有别的测试读它）。
        std::env::set_var("RPI_CODING_AGENT_DIR", &dir);
        let journal_dir = dir.join("journal");
        let store = std::sync::Arc::new(
            rpiforge_session_store::SessionStore::new(&journal_dir).unwrap(),
        );
        let state = crate::state::AppState::new(store);
        let response = models_route(&state);
        std::env::remove_var("RPI_CODING_AGENT_DIR");
        assert_eq!(response.status, 200);
        let list = response.body.get("modelList").and_then(Value::as_array).unwrap();
        // 内核内置目录可能也有内容（取决于 PI_RPI_BINARY 是否存在），所以这里断言
        // 「自定义 provider 一定在」而不是「只有一条」。
        let mock = list
            .iter()
            .find(|entry| entry["provider"] == "mock")
            .expect("自定义 provider 必须在列表里");
        assert_eq!(mock["id"], "smoke-model");
        assert_eq!(mock["name"], "Smoke");
        let _ = std::fs::remove_dir_all(&dir);
    }
}


/// 首屏会调、但没有真实数据源的路由。全部给「空但形状合理」的答复：
/// 界面据此渲染空状态，而不是弹错误。等真正做那块功能时逐条替换。
fn empty_route(route: &str) -> Option<ApiResponse> {
    // 「空答复」和「未接」是两种东西：
    // * 空答复 = 这个面板确实没东西可显示（壳没有那个子系统），给形状合法的空值 + note 说明，
    //   界面渲染空状态而不是红条。
    // * 未接 = 501，界面上必须看得见，不许用空值糊过去。
    let no_service = "壳没有这个子系统（PiForge 这项由它的宿主服务提供）；数据源不存在，不是读取失败";
    let body = match route {
        "/api/watchdog" => json!({ "enabled": false, "sessions": [], "alerts": [] }),
        // git status 走真实实现，见 git_status_route。
        "/api/model-pricing" => json!({ "pricing": {} }),
        "/api/fx" => json!({ "rates": {} }),
        "/api/usage/upstream" => json!({ "usage": {}, "available": false }),
        "/api/fleet/events" | "/api/fabric/events" | "/api/subagents/events" => {
            json!({ "events": [] })
        }
        // 下面这批是「面板能开，但没有后端服务」：给空 + note。
        // 进程/终端的事件流不走这里（EventSource 垫片只映射 agent 流，见 docs/contract/gap-tauri.md）
        // /api/processes 走真实实现（读 .pi-tasks），见 processes_route
        "/api/herdr" => json!({ "agents": [], "note": no_service }),
        "/api/fleet" => json!({ "workers": [], "note": no_service }),
        "/api/fabric" => json!({ "projects": [], "note": no_service }),
        "/api/subagents" => json!({ "agents": [], "note": no_service }),
        "/api/orchestrator" => json!({ "workers": [], "worktrees": [], "note": no_service }),
        _ => {
            if route.starts_with("/api/memory") {
                return Some(ok(json!({ "hits": [], "memories": [], "note": no_service })));
            }
            return None;
        }
    };
    Some(ok(body))
}

/// 明确未接的路由：501 + 原因，别让界面以为「就是空的」
fn unimplemented_route(route: &str, method: &str) -> Option<ApiResponse> {
    let reason = match route {
        "/api/skills/install" => {
            "skills.sh 的包下载格式没有公开规范（要拉某个 slug 的文件树并落到 skills/ 下）；             目前只能手装：把技能目录放进 ~/.agents/skills 或项目的 .agents/skills"
        }
        "/api/auth/login" | "/api/auth/logout" | "/api/v1/auth" => {
            "OAuth 登录要开浏览器、接回跳、把 token 写进内核的 auth store；壳目前只支持用 /api/auth/api-key 写静态 key"
        }
        _ => return None,
    };
    Some(ApiResponse {
        status: 501,
        body: json!({ "error": format!("未接：{method} {route}（{reason}）"), "code": "unimplemented", "route": route }),
    })
}

/// GET|POST /api/settings：Pi 的 settings.json（与 desktop-settings 分开存，跟 PiForge 一致）。
fn settings_route(app: &AppHandle, method: &str, payload: &Value) -> ApiResponse {
    let Some(dir) = data_dir(app) else {
        return fail(500, "取应用数据目录失败".to_string());
    };
    let path = dir.join("settings.json");
    let mut current = std::fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .unwrap_or_else(|| json!({}));
    if method == "POST" || method == "PATCH" || method == "PUT" {
        merge_settings(&mut current, payload);
        let tmp = dir.join("settings.json.tmp");
        let body = serde_json::to_vec_pretty(&current).unwrap_or_else(|_| b"{}".to_vec());
        if std::fs::write(&tmp, &body).is_err() || std::fs::rename(&tmp, &path).is_err() {
            return fail(500, "写 settings.json 失败".to_string());
        }
    }
    ok(current)
}


/// GET /api/git/status：Diff 面板的数据源。
///
/// 直接问 git（`status --porcelain=v1 -z` + `diff --numstat`），不自己实现仓库扫描：
/// git 已经在做增量索引了，绕过它只会更慢更错。

/// 停止的两种语义：turn = 中断当前这一轮，run = 停整条 run。
pub(crate) fn stop_command(mode: &str) -> &'static str {
    if mode == "turn" {
        "abort"
    } else {
        "stop_run"
    }
}

/// 内核 get_queue 的答复 → 界面用的队列视图。
/// 内核可能给 {entries:[...]}、{queue:[...]} 或直接一个数组，三种都认；每条取
/// entryId/id 与 text/message，取不到就把整条塞进 text（宁可显示原始内容，也不装作空队列）。
pub(crate) fn queue_view(value: &Value) -> Value {
    let raw = value
        .get("entries")
        .or_else(|| value.get("queue"))
        .or_else(|| value.get("items"))
        .unwrap_or(value);
    let list: Vec<&Value> = match raw {
        Value::Array(items) => items.iter().collect(),
        Value::Null => Vec::new(),
        other => vec![other],
    };
    let items: Vec<Value> = list
        .into_iter()
        .filter(|item| item.get("status").and_then(Value::as_str).map(|s| s == "queued").unwrap_or(true))
        .map(|item| {
            let id = item
                .get("entryId")
                .or_else(|| item.get("id"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let text = item
                .get("text")
                .or_else(|| item.get("message"))
                .or_else(|| item.get("prompt"))
                .and_then(Value::as_str)
                .map(str::to_string)
                .or_else(|| item.get("content").and_then(Value::as_str).map(str::to_string))
                .unwrap_or_else(|| item.to_string());
            json!({ "id": id, "text": text })
        })
        .collect();
    json!({ "items": items, "count": items.len(), "raw": value })
}

/// 一条 git 状态：路径 + 两位状态码（porcelain v1 的 X/Y）
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GitFile {
    pub path: String,
    /// 去空白的两位码（"M" / "??" / "R" …）；前端按首字母上色
    pub status: String,
    pub index: String,
    pub worktree: String,
}

/// git status --porcelain=v1 -z 的解析。
///
/// 两个坑都踩过：
/// 1. -z 模式下条目用 NUL 分隔，末尾还有一个空段 —— 不能按行切。
/// 2. 重命名 / 复制条目后面紧跟一段「原路径」，它不是新条目；不跳过的话，
///    文件名会被当成状态码解析出来，列表里凭空多一行垃圾。
pub(crate) fn parse_porcelain(raw: &str) -> Vec<GitFile> {
    let parts: Vec<&str> = raw.split('\0').collect();
    let mut out = Vec::new();
    let mut index = 0;
    while index < parts.len() {
        let entry = parts[index];
        index += 1;
        if entry.len() < 4 {
            continue;
        }
        let x = entry.get(0..1).unwrap_or(" ").to_string();
        let y = entry.get(1..2).unwrap_or(" ").to_string();
        let path = entry.get(3..).unwrap_or("").to_string();
        if x == "R" || x == "C" || y == "R" || y == "C" {
            index += 1;
        }
        let status = format!("{x}{y}").trim().to_string();
        out.push(GitFile { path, status, index: x, worktree: y });
    }
    out
}

/// 未跟踪文件没有 git diff 可看：按统一 diff 的形状造一份（-/dev/null → + 全文件）。
/// 前端 diff-lines.ts 只认 @@ 头与 +/- 行，所以这里照它的口径造。
pub(crate) fn untracked_diff(path: &str, content: &str) -> String {
    let lines: Vec<&str> = content.lines().collect();
    let count = lines.len();
    let mut out = format!(
        "diff --git a/{path} b/{path}\nnew file mode 100644\n--- /dev/null\n+++ b/{path}\n@@ -0,0 +1,{count} @@\n"
    );
    for line in lines {
        out.push('+');
        out.push_str(line);
        out.push('\n');
    }
    out
}

/// 查询串里取一个参数（已 percent 解码）
fn query_value(query: &str, key: &str) -> Option<String> {
    query.split('&').find_map(|pair| {
        let (name, value) = pair.split_once('=')?;
        if name == key {
            Some(percent_decode(value))
        } else {
            None
        }
    })
}

/// 只允许在默认工作目录里跑 git：前端会带 cwd，但壳不信它。
/// 不一致时**回落到默认 cwd**而不是报错——路径大小写/分隔符差异不该让整个 Diff 面板变红。
fn resolve_git_cwd(state: &AppState, requested: Option<&str>) -> Option<std::path::PathBuf> {
    let default = state.default_cwd()?;
    let root = std::path::PathBuf::from(&default);
    let Some(requested) = requested.map(str::trim).filter(|value| !value.is_empty()) else {
        return Some(root);
    };
    let wanted = std::path::PathBuf::from(requested);
    let same = match (wanted.canonicalize(), root.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    };
    Some(if same { wanted } else { root })
}

fn run_git(cwd: &std::path::Path, args: &[&str]) -> Result<String, String> {
    let output = std::process::Command::new("git")
        .args(args)
        .current_dir(cwd)
        .output()
        .map_err(|error| format!("跑不了 git：{error}"))?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
    }
    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}


/// 启动预热：把第一次会慢的东西提前跑掉。
///
/// 实测冷启动时 @ 引用补全的第一次 git ls-files 要 400ms 级，Diff 面板第一次 git status
/// 要 600ms 级 —— 预热后这些降到毫秒级（见 docs/dev/perf-tauri.md）。
pub(crate) fn prewarm(cwd: &std::path::Path) {
    let _ = list_repo_files(cwd);
    let _ = git_repo_root(cwd);
    let _ = run_git(cwd, &["status", "--porcelain=v1", "-z", "--branch"]);
}

/// git status 的缓存。
///
/// 为什么必须有：这台机器上起一次 git 进程就是 100–200ms（rev-parse 都要 400ms 级），
/// 而 /api/git/status 要跑 3 次 git → 实测 p50 584ms，是全表唯一超过 100ms 的接口。
///
/// 缓存键不是纯时间，而是「仓库版本指纹」：.git/index 与 .git/HEAD 的 mtime。
/// 纯 TTL 会在「刚 git add 完」时给旧值；指纹只在这两个文件变了才失效，
/// 再加 1.5s TTL 兜住 checkout / commit 之后的各种边角。
static GIT_STATUS_CACHE: std::sync::Mutex<Option<GitCacheEntry>> = std::sync::Mutex::new(None);
/// repoRoot 基本不变：单独缓存 60s，省掉一次 git rev-parse
static GIT_ROOT_CACHE: std::sync::Mutex<Option<(String, std::time::Instant, Option<String>)>> =
    std::sync::Mutex::new(None);

struct GitCacheEntry {
    fingerprint: (String, u128, u128),
    at: std::time::Instant,
    body: Value,
}

/// 仓库指纹：工作目录 + .git/index 的 mtime + .git/HEAD 的 mtime
fn git_fingerprint(cwd: &std::path::Path) -> (String, u128, u128) {
    let stamp = |path: std::path::PathBuf| {
        std::fs::metadata(path)
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|elapsed| elapsed.as_millis())
            .unwrap_or(0)
    };
    let git = cwd.join(".git");
    (cwd.display().to_string(), stamp(git.join("index")), stamp(git.join("HEAD")))
}

fn git_repo_root(cwd: &std::path::Path) -> Option<String> {
    let key = cwd.display().to_string();
    if let Ok(cache) = GIT_ROOT_CACHE.lock() {
        if let Some((cached_key, at, value)) = cache.as_ref() {
            if *cached_key == key && at.elapsed() < std::time::Duration::from_secs(60) {
                return value.clone();
            }
        }
    }
    let value = run_git(cwd, &["rev-parse", "--show-toplevel"])
        .ok()
        .map(|text| text.trim().replace('\\', "/"))
        .filter(|text| !text.is_empty());
    if let Ok(mut cache) = GIT_ROOT_CACHE.lock() {
        *cache = Some((key, std::time::Instant::now(), value.clone()));
    }
    value
}

/// GET /api/git/status?cwd=：Diff 面板的数据源。
///
/// 形状按前端 StatusBody（files / repoRoot / branch / notGitRepo）——之前这里返回的是
/// changes，字段名对不上，面板因此永远是空的（前端读 body.files ?? []）。
fn git_status_route(state: &AppState, query: &str) -> ApiResponse {
    let Some(cwd) = resolve_git_cwd(state, query_value(query, "cwd").as_deref()) else {
        return fail(500, "拿不到工作目录".to_string());
    };
    let cwd_text = cwd.display().to_string();
    let fingerprint = git_fingerprint(&cwd);
    // cache=no 强制穿透（面板手动刷新、排障用）
    let bypass = query_value(query, "cache").map(|value| value == "no").unwrap_or(false);
    if !bypass {
        if let Ok(cache) = GIT_STATUS_CACHE.lock() {
            if let Some(entry) = cache.as_ref() {
                if entry.fingerprint == fingerprint
                    && entry.at.elapsed() < std::time::Duration::from_millis(1500)
                {
                    return ok(entry.body.clone());
                }
            }
        }
    }
    let Ok(status) = run_git(&cwd, &["status", "--porcelain=v1", "-z", "--branch"]) else {
        return ok(json!({
            "files": [],
            "repoRoot": null,
            "branch": null,
            "notGitRepo": true,
            "cwd": cwd_text,
        }));
    };
    // --branch 的头一行形如 "## main...origin/main"：一次 spawn 同时拿到分支，
    // 省掉的 rev-parse 在这台机器上值 100ms+。
    let branch = status
        .split('\0')
        .next()
        .and_then(|line| line.strip_prefix("## "))
        .map(|line| line.split("...").next().unwrap_or(line).trim().to_string())
        .filter(|text| !text.is_empty() && text != "HEAD (no branch)");
    let files: Vec<Value> = parse_porcelain(&status)
        .into_iter()
        .map(|file| {
            json!({
                "path": file.path,
                "status": file.status,
                "index": file.index,
                "worktree": file.worktree,
            })
        })
        .collect();
    let body = json!({
        "files": files,
        "repoRoot": git_repo_root(&cwd),
        "branch": branch,
        "notGitRepo": false,
        "cwd": cwd_text,
    });
    if let Ok(mut cache) = GIT_STATUS_CACHE.lock() {
        *cache = Some(GitCacheEntry { fingerprint, at: std::time::Instant::now(), body: body.clone() });
    }
    ok(body)
}

/// GET /api/git/diff?cwd=&path=：单个文件的统一 diff。
///
/// 顺序：工作区 diff → 暂存区 diff → 未跟踪文件现造一份。
/// 前两条都空且文件读得到时（= 未跟踪），才造 diff；已跟踪但没改动就是真的空串。
fn git_diff_route(state: &AppState, query: &str) -> ApiResponse {
    let Some(cwd) = resolve_git_cwd(state, query_value(query, "cwd").as_deref()) else {
        return fail(500, "拿不到工作目录".to_string());
    };
    let Some(path) = query_value(query, "path").filter(|value| !value.trim().is_empty()) else {
        return fail(400, "path 是必需的".to_string());
    };
    // 只接受仓库内相对路径：绝对路径与 .. 一律拒绝（这个接口会把文件内容读出来）
    if path.starts_with('/') || path.contains("..") || path.contains(':') {
        return fail(400, format!("path 必须是仓库内的相对路径：{path}"));
    }
    if let Ok(diff) = run_git(&cwd, &["diff", "--no-color", "--", &path]) {
        if !diff.trim().is_empty() {
            return ok(json!({ "diff": diff, "path": path }));
        }
    }
    if let Ok(diff) = run_git(&cwd, &["diff", "--cached", "--no-color", "--", &path]) {
        if !diff.trim().is_empty() {
            return ok(json!({ "diff": diff, "path": path }));
        }
    }
    // 前两条都空时有两种可能：已跟踪但干净，或压根没被跟踪。
    // 必须问 git 才知道是哪种——不能拿「读得到文件」当未跟踪的判断，那样会给每个
    // 没改过的文件画一份「全新文件」的假 diff（踩过：package.json 被显示成新增）。
    let untracked = run_git(&cwd, &["ls-files", "--others", "--exclude-standard", "--", &path])
        .map(|text| !text.trim().is_empty())
        .unwrap_or(false);
    if !untracked {
        return ok(json!({ "diff": "", "path": path, "untracked": false }));
    }
    match std::fs::read_to_string(cwd.join(&path)) {
        Ok(content) => ok(json!({ "diff": untracked_diff(&path, &content), "path": path, "untracked": true })),
        Err(_) => ok(json!({ "diff": "", "path": path, "untracked": true })),
    }
}

/// POST /api/git/commit {cwd, message}：git add -A + git commit -m。
///
/// 这是**写操作**：失败时把 git 自己的 stderr 原样带回（前端会显示最后两行），
/// 不吞掉「没有配置 user.email」这类关键信息。
fn git_commit_route(state: &AppState, payload: &Value) -> ApiResponse {
    let Some(cwd) = resolve_git_cwd(state, payload.get("cwd").and_then(Value::as_str)) else {
        return fail(500, "拿不到工作目录".to_string());
    };
    let message = payload.get("message").and_then(Value::as_str).unwrap_or("").trim().to_string();
    if message.is_empty() {
        return fail(400, "message 不能为空".to_string());
    }
    if let Err(error) = run_git(&cwd, &["add", "-A"]) {
        return ApiResponse {
            status: 500,
            body: json!({ "error": format!("git add 失败：{error}"), "output": error }),
        };
    }
    let mut output = String::new();
    match run_git(&cwd, &["commit", "-m", &message]) {
        Ok(text) => output.push_str(&text),
        Err(error) => {
            return ApiResponse {
                status: 500,
                body: json!({ "error": "git commit 失败", "output": error }),
            };
        }
    }
    let hash = run_git(&cwd, &["rev-parse", "--short", "HEAD"])
        .map(|text| text.trim().to_string())
        .ok()
        .filter(|text| !text.is_empty());
    ok(json!({ "hash": hash, "output": output }))
}



/// git ls-files 的结果缓存：@ 补全每敲一个字符就问一次，仓库大的时候 100ms 级。
/// 5 秒 TTL 足够（新文件要马上出现在补全里是少见需求，切 cwd 会换 key 重取）。
static FILE_INDEX_CACHE: std::sync::Mutex<Option<(String, u128, std::time::Instant, Vec<String>)>> =
    std::sync::Mutex::new(None);

/// 仓库文件清单：git ls-files（已跟踪 + 未跟踪但没被 ignore）。
/// 不是 git 仓库时只列一层目录项 —— 不递归遍历，node_modules 会把它拖死。
fn list_repo_files(cwd: &std::path::Path) -> Vec<String> {
    let key = cwd.display().to_string();
    // 缓存键 = 工作目录 + .git/index 的 mtime：git add / commit / checkout 会改它，
    // 单纯改文件不会（那种情况有文件内容变化，但补全列表本身没变）。
    // 30s TTL 是兜底：`git status` 之类不改 index 的操作不该让一次 500ms 的
    // ls-files 反复重跑（实测冷启动 503ms）。新文件出现在补全里最多晚 30s，
    // 也可以带 cache=no 立刻重取。
    let fingerprint = git_fingerprint(cwd).1;
    if let Ok(cache) = FILE_INDEX_CACHE.lock() {
        if let Some((cached_key, cached_fingerprint, at, list)) = cache.as_ref() {
            if *cached_key == key
                && *cached_fingerprint == fingerprint
                && at.elapsed() < std::time::Duration::from_secs(30)
            {
                return list.clone();
            }
        }
    }
    let mut files: Vec<String> = Vec::new();
    if let Ok(text) = run_git(cwd, &["ls-files", "-z", "--cached", "--others", "--exclude-standard"]) {
        files.extend(text.split('\0').filter(|entry| !entry.trim().is_empty()).map(str::to_string));
    }
    if files.is_empty() {
        if let Ok(entries) = std::fs::read_dir(cwd) {
            for entry in entries.flatten() {
                if let Some(name) = entry.file_name().to_str() {
                    files.push(name.to_string());
                }
            }
        }
    }
    files.sort();
    if let Ok(mut cache) = FILE_INDEX_CACHE.lock() {
        *cache = Some((key, fingerprint, std::time::Instant::now(), files.clone()));
    }
    files
}

/// 补全候选：空查询给根目录一栏（目录优先），否则先按文件名命中、再按路径命中。
/// 上限 cap 条 —— 补全列表是给人挑的，不是给搜索用。
pub(crate) fn file_matches(files: &[String], query: &str, cap: usize) -> Vec<(String, bool)> {
    let q = query.trim().to_lowercase();
    let mut out: Vec<(String, bool)> = Vec::new();
    if q.is_empty() {
        let mut seen: Vec<String> = Vec::new();
        for path in files {
            match path.split_once('/') {
                Some((dir, _)) => {
                    if !seen.iter().any(|name| name == dir) {
                        seen.push(dir.to_string());
                        out.push((dir.to_string(), true));
                    }
                }
                None => out.push((path.clone(), false)),
            }
            if out.len() >= cap {
                break;
            }
        }
        return out;
    }
    let mut name_hits: Vec<&String> = files
        .iter()
        .filter(|path| {
            path.rsplit('/')
                .next()
                .map(|name| name.to_lowercase().contains(&q))
                .unwrap_or(false)
        })
        .collect();
    name_hits.sort();
    for path in name_hits.into_iter().take(cap) {
        out.push((path.clone(), false));
    }
    if out.len() < cap {
        for path in files.iter().filter(|path| path.to_lowercase().contains(&q)) {
            if out.len() >= cap {
                break;
            }
            if !out.iter().any(|(existing, _)| existing == path) {
                out.push((path.clone(), false));
            }
        }
    }
    out
}

/// 取文件尾部 N 行（日志可能很大：超过 2MB 就只读最后 2MB）
pub(crate) fn tail_lines(text: &str, lines: usize) -> String {
    let all: Vec<&str> = text.lines().collect();
    let start = all.len().saturating_sub(lines);
    all[start..].join("\n")
}


/// 从一条 events.jsonl 里抠出「能给人看的那段文字」与角色。
/// 事件形状不统一（message / delta / payload.text / session_entry_committed …），
/// 这里按优先级取：message.content[] 的文本块 → delta → text → payload.* → 整行兜底。
pub(crate) fn event_role_and_text(line: &str) -> (String, String) {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
        return (String::new(), line.chars().take(400).collect());
    };
    let role = value
        .get("message")
        .and_then(|message| message.get("role"))
        .or_else(|| value.get("role"))
        .and_then(|role| role.as_str())
        .unwrap_or("")
        .to_string();
    let mut text = String::new();
    if let Some(blocks) = value
        .get("message")
        .and_then(|message| message.get("content"))
        .and_then(|content| content.as_array())
    {
        for block in blocks {
            let kind = block.get("type").and_then(|kind| kind.as_str()).unwrap_or("");
            if kind == "text" || kind == "thinking" {
                if let Some(piece) = block.get("text").or_else(|| block.get("thinking")).and_then(|v| v.as_str()) {
                    if !text.is_empty() {
                        text.push(' ');
                    }
                    text.push_str(piece);
                }
            }
        }
    }
    if text.is_empty() {
        for key in ["delta", "text", "body"] {
            if let Some(piece) = value.get(key).and_then(|v| v.as_str()) {
                text.push_str(piece);
                break;
            }
        }
    }
    if text.is_empty() {
        if let Some(payload) = value.get("payload") {
            for key in ["text", "delta", "message", "prompt"] {
                if let Some(piece) = payload.get(key).and_then(|v| v.as_str()) {
                    text.push_str(piece);
                    break;
                }
            }
        }
    }
    if text.is_empty() {
        text = line.chars().take(400).collect();
    }
    (role, text)
}

/// 任务 id 白名单（防目录穿越）：和数据契约里的 ID_RE 一致
pub(crate) fn valid_task_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 32 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// GET /api/file-index?cwd=&q= —— @ 引用的补全数据源（形状：{matches:[{path,isDir}]}）
fn file_index_route(state: &AppState, query: &str) -> ApiResponse {
    let Some(cwd) = resolve_git_cwd(state, query_value(query, "cwd").as_deref()) else {
        return fail(500, "拿不到工作目录".to_string());
    };
    let q = query_value(query, "q").unwrap_or_default();
    let files = list_repo_files(&cwd);
    let matches: Vec<Value> = file_matches(&files, &q, 50)
        .into_iter()
        .map(|(path, is_dir)| json!({ "path": path, "isDir": is_dir }))
        .collect();
    ok(json!({ "matches": matches, "total": files.len(), "q": q }))
}


/// 把 .pi-tasks 的任务映射成 ManagedProcessView（前端 contract/domains/processes.ts 的形状）。
///
/// 边界：run_bg 的进程生命周期归扩展的 runner，壳只是**只读视图** —— 所以
/// pid / endpoint / 清理策略一律 null，actions 会回明确的「壳不能停它」。
/// 状态映射：queued→starting、running→running、done→exited、
/// failed/timeout/conflict→crashed、cancelled→stopped。
pub(crate) fn processes_payload(cwd: &std::path::Path) -> Value {
    let dir = cwd.join(".pi-tasks");
    let mut rows: Vec<(i64, Value)> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            let Some(id) = name.strip_suffix(".meta.json") else { continue };
            if !valid_task_id(id) {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(entry.path()) else { continue };
            let Ok(meta) = serde_json::from_str::<Value>(&text) else { continue };
            let started_at = entry
                .metadata()
                .ok()
                .and_then(|stat| stat.modified().ok())
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|elapsed| elapsed.as_millis() as i64)
                .unwrap_or(0);
            let state = meta.get("state").and_then(Value::as_str).unwrap_or("queued");
            let (status, exit_reason) = match state {
                "running" => ("running", Value::Null),
                "queued" => ("starting", Value::Null),
                "done" => ("exited", json!("natural")),
                "cancelled" => ("stopped", json!("stopped")),
                _ => ("crashed", json!("crashed")),
            };
            let exit_code = meta.get("exit").and_then(Value::as_i64);
            let log_path = dir.join(format!("{id}.log"));
            let log_text = std::fs::read_to_string(&log_path).unwrap_or_default();
            let log_line_count = log_text.lines().count();
            let logs: Vec<String> = log_text
                .lines()
                .rev()
                .take(40)
                .map(str::to_string)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            let attempts = meta.get("attempts").and_then(Value::as_u64).unwrap_or(1);
            rows.push((
                started_at,
                json!({
                    "id": id,
                    "name": meta.get("label").and_then(Value::as_str).unwrap_or(id),
                    "command": meta.get("cmd").and_then(Value::as_str).unwrap_or(""),
                    "cwd": cwd.display().to_string(),
                    "shell": "cmd",
                    "owner": "agent",
                    "status": status,
                    "readiness": if status == "running" { "ready" } else { "pending" },
                    "exitReason": exit_reason,
                    "ready": status == "running",
                    "endpoint": Value::Null,
                    "url": Value::Null,
                    // 壳看不到 runner 的 pid：不编造
                    "pid": Value::Null,
                    "startedAt": started_at,
                    "endedAt": Value::Null,
                    "durationMs": meta.get("ms").and_then(Value::as_u64).unwrap_or(0),
                    "exitCode": exit_code,
                    "signal": Value::Null,
                    "restartCount": attempts.saturating_sub(1),
                    "logs": logs,
                    "logLineCount": log_line_count,
                    "cleanup": Value::Null,
                }),
            ));
        }
    }
    rows.sort_by(|a, b| b.0.cmp(&a.0));
    json!({
        "processes": rows.into_iter().map(|(_, value)| value).collect::<Vec<_>>(),
        "note": "只读视图：run_bg 的进程由扩展 runner 托管，壳不持 pid、不能停/重启",
    })
}

/// GET /api/processes · POST /api/processes（动作）
fn processes_route(state: &AppState, method: &str, query: &str, payload: &Value) -> ApiResponse {
    // 面板的 cwd 可能是任意项目（不只是默认工作目录）：只读 .pi-tasks，
    // 所以按「这个目录存在」放行，不做 resolve_git_cwd 的回落。
    if let Some(raw) = query_value(query, "cwd") {
        if let Ok(mut watch) = state.process_watch.lock() {
            if !watch.iter().any(|item| item == &raw) {
                watch.insert(0, raw.clone());
                watch.truncate(8);
            }
        }
    }
    let requested = query_value(query, "cwd").map(std::path::PathBuf::from);
    let cwd = match requested {
        Some(dir) if dir.is_dir() => dir,
        _ => match resolve_git_cwd(state, None) {
            Some(dir) => dir,
            None => return ok(json!({ "processes": [] })),
        },
    };
    if method == "GET" {
        return ok(processes_payload(&cwd));
    }
    // 写动作：不假装能做到
    let action = payload.get("action").and_then(Value::as_str).unwrap_or("");
    let id = payload.get("id").and_then(Value::as_str).unwrap_or("");
    ApiResponse {
        status: 501,
        body: json!({
            "ok": false,
            "error": format!("壳不能对 {id} 执行 {action}：run_bg 的进程生命周期归扩展 runner，壳只有只读视图"),
            "code": "unimplemented",
        }),
    }
}

/// GET /api/bg-tasks?cwd=[&id=&tail=60] —— bg_task 的只读视图。
///
/// 数据就在工作目录的 .pi-tasks/ 下（<id>.meta.json + <id>.log），任务生命周期由
/// 扩展自己的 runner 管，壳只「3 秒看一眼磁盘」，不引第二条 RPC。
fn bg_tasks_route(state: &AppState, query: &str) -> ApiResponse {
    let Some(cwd) = resolve_git_cwd(state, query_value(query, "cwd").as_deref()) else {
        return fail(500, "拿不到工作目录".to_string());
    };
    let dir = cwd.join(".pi-tasks");
    if let Some(id) = query_value(query, "id").filter(|value| !value.is_empty()) {
        if !valid_task_id(&id) {
            return fail(400, format!("非法的任务 id：{id}"));
        }
        let rel = format!(".pi-tasks/{id}.log");
        let path = cwd.join(&rel);
        let tail_wanted = query_value(query, "tail")
            .and_then(|value| value.parse::<usize>().ok())
            .unwrap_or(60)
            .clamp(1, 400);
        let text = std::fs::read(&path)
            .map(|bytes| {
                let slice = if bytes.len() > 2 * 1024 * 1024 { &bytes[bytes.len() - 2 * 1024 * 1024..] } else { &bytes[..] };
                String::from_utf8_lossy(slice).to_string()
            })
            .unwrap_or_default();
        let total_lines = text.lines().count();
        let tail = tail_lines(&text, tail_wanted);
        return ok(json!({
            "tail": {
                "id": id,
                "logRel": rel,
                "text": tail,
                "truncated": total_lines > tail_wanted,
            }
        }));
    }

    let mut tasks: Vec<(i64, Value)> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            let Some(id) = name.strip_suffix(".meta.json") else { continue };
            if !valid_task_id(id) {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(entry.path()) else { continue };
            let Ok(meta) = serde_json::from_str::<Value>(&text) else { continue };
            let started_at = entry
                .metadata()
                .ok()
                .and_then(|stat| stat.modified().ok())
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|elapsed| elapsed.as_millis() as i64);
            let log_rel = format!(".pi-tasks/{id}.log");
            let value = json!({
                "id": id,
                "label": meta.get("label").and_then(Value::as_str).unwrap_or(id),
                "cmd": meta.get("cmd").and_then(Value::as_str).unwrap_or(""),
                "mode": meta.get("mode").and_then(Value::as_str).unwrap_or("ro"),
                "state": meta.get("state").and_then(Value::as_str).unwrap_or("queued"),
                "exit": meta.get("exit"),
                "ms": meta.get("ms"),
                "attempts": meta.get("attempts").and_then(Value::as_u64).unwrap_or(1),
                "timeoutS": meta.get("timeoutS"),
                "logPath": dir.join(format!("{id}.log")).display().to_string(),
                "logRel": log_rel,
                "branch": meta.get("branch"),
                "note": meta.get("note").or_else(|| meta.get("error")),
                "startedAt": started_at,
            });
            tasks.push((started_at.unwrap_or(0), value));
        }
    }
    // 新的在前；上限 100 条（和数据契约一致）
    tasks.sort_by(|a, b| b.0.cmp(&a.0));
    let list: Vec<Value> = tasks.into_iter().take(100).map(|(_, value)| value).collect();
    ok(json!({ "tasks": list, "dir": dir.display().to_string() }))
}

/// POST /api/search/sessions {pattern, maxResults} —— 在壳自己的会话日志里搜正文。
///
/// 扫的是 <store>/<session-id>/events.jsonl：这个文件是壳每次拼进内核的转录原文，
/// 比去问内核的 get_history 更直接（也不需要那条约会）。返回列偏移供前端高亮。
fn session_search_route(state: &AppState, payload: &Value) -> ApiResponse {
    let pattern = payload.get("pattern").and_then(Value::as_str).unwrap_or("").trim().to_string();
    if pattern.is_empty() {
        return fail(400, "pattern 不能为空".to_string());
    }
    let max = payload
        .get("maxResults")
        .and_then(Value::as_u64)
        .unwrap_or(20)
        .clamp(1, 200) as usize;
    let needle = pattern.to_lowercase();
    let mut matches: Vec<Value> = Vec::new();
    let mut scanned = 0usize;
    let root = state.store().root().to_path_buf();
    if let Ok(entries) = std::fs::read_dir(&root) {
        for entry in entries.flatten() {
            if matches.len() >= max {
                break;
            }
            if !entry.path().is_dir() {
                continue;
            }
            let session_id = entry.file_name().to_string_lossy().to_string();
            let events = entry.path().join("events.jsonl");
            // 只读尾部 4MB：会话日志可以几百 MB，全量读进来只为搜索会把这条路由拖到百毫秒级
            let Ok(bytes) = std::fs::read(&events) else { continue };
            let slice = if bytes.len() > 4 * 1024 * 1024 { &bytes[bytes.len() - 4 * 1024 * 1024..] } else { &bytes[..] };
            let text = String::from_utf8_lossy(slice).to_string();
            let text = match text.find('\n') {
                // 从中间切开的第一行可能是半截 JSON：丢掉，免得解出垃圾命中
                Some(index) if bytes.len() > 4 * 1024 * 1024 => text[index + 1..].to_string(),
                _ => text,
            };
            scanned += 1;
            let cwd = std::fs::read_to_string(entry.path().join("meta.json"))
                .ok()
                .and_then(|meta| serde_json::from_str::<Value>(&meta).ok())
                .and_then(|meta| meta.get("cwd").and_then(Value::as_str).map(str::to_string));
            for line in text.lines() {
                if matches.len() >= max {
                    break;
                }
                if !line.to_lowercase().contains(&needle) {
                    continue;
                }
                // 事件行是 JSON：能解就取 role 与正文，解不开退回整行（不假装解析成功）
                let (role, mut body) = event_role_and_text(line);
                // 命中的是整行、但抠出来的正文里没有关键词（例如路径类事件）：
                // 这时退回整行，别拿着不相关的正文报 column 0 骗前端高亮。
                let mut body_column = body.to_lowercase().find(&needle).unwrap_or(usize::MAX);
                if body_column == usize::MAX {
                    body = line.chars().take(400).collect();
                    body_column = body.to_lowercase().find(&needle).unwrap_or(0);
                }
                matches.push(json!({
                    "sessionId": session_id,
                    "cwd": cwd,
                    "role": role,
                    "text": body,
                    "column": body_column,
                    "path": null,
                    "timestamp": null,
                }));
            }
        }
    }
    let truncated = matches.len() >= max;
    ok(json!({ "matches": matches, "sessionsScanned": scanned, "truncated": truncated }))
}

/// POST /api/files/apply —— 把一段代码写进项目文件（PiForge 的「应用改动」）。
///
/// 契约来自 app/api/files/apply/route.ts：body 是 {path, content, mode}，
/// mode 只允许 overwrite / append。安全边界：只允许写默认工作目录之下的路径，
/// 别的项目一律 403 —— 这条比 PiForge 的 writable-path 策略更严，宁严不宽。
fn apply_code_route(state: &AppState, payload: &Value) -> ApiResponse {
    let Some(raw_path) = payload.get("path").and_then(Value::as_str).map(str::trim) else {
        return fail(400, "path is required".to_string());
    };
    if raw_path.is_empty() {
        return fail(400, "path is required".to_string());
    }
    let Some(content) = payload.get("content").and_then(Value::as_str) else {
        return fail(400, "content must be a string".to_string());
    };
    let mode = payload.get("mode").and_then(Value::as_str).unwrap_or("overwrite");
    if mode != "overwrite" && mode != "append" {
        return fail(400, "mode must be 'overwrite' or 'append'".to_string());
    }

    let path = std::path::PathBuf::from(raw_path);
    if let Some(root) = state.default_cwd() {
        let root = std::path::PathBuf::from(root);
        // 没有 canonicalize（目标文件可能还不存在）：用「父目录 canonical + 文件名」比对，
        // 这样 ../ 穿越会在解析后落到根之外而被拦下。
        let parent = path.parent().unwrap_or(&path);
        let resolved_parent = parent.canonicalize().unwrap_or_else(|_| parent.to_path_buf());
        if !resolved_parent.starts_with(&root) && !path.starts_with(&root) {
            return fail(
                403,
                format!(
                    "拒绝写默认工作目录之外的路径：{}（根：{}）",
                    path.display(),
                    root.display()
                ),
            );
        }
    }

    let existed = path.exists();
    let outcome = if mode == "append" {
        use std::io::Write;
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .and_then(|mut file| file.write_all(content.as_bytes()))
    } else {
        std::fs::write(&path, content.as_bytes())
    };

    match outcome {
        Ok(()) => ok(json!({
            "path": path.display().to_string(),
            "mode": mode,
            "bytes": content.len(),
            "created": !existed,
        })),
        Err(error) => fail(500, format!("写文件失败：{error}")),
    }
}

    #[test]
    fn apply_route_writes_inside_cwd_and_refuses_outside() {
        let _guard = crate::api::test_support::ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // 用临时目录当「默认工作目录」：AppState 没有会话时 default_cwd 回落到进程 cwd，
        // 所以这里直接把进程 cwd 切到临时目录再测，测完切回来。
        let original = std::env::current_dir().unwrap();
        let work = std::env::temp_dir().join(format!("rpiforge-apply-{}", std::process::id()));
        std::fs::create_dir_all(&work).unwrap();
        std::env::set_current_dir(&work).unwrap();

        let store_dir = work.join("journal");
        let store = std::sync::Arc::new(rpiforge_session_store::SessionStore::new(&store_dir).unwrap());
        let state = crate::state::AppState::new(store);

        let inside = work.join("out.txt");
        let response = apply_code_route(
            &state,
            &json!({ "path": inside.to_string_lossy(), "content": "hello", "mode": "overwrite" }),
        );
        assert_eq!(response.status, 200, "{:?}", response.body);
        assert_eq!(std::fs::read_to_string(&inside).unwrap(), "hello");

        // append 模式
        let response = apply_code_route(
            &state,
            &json!({ "path": inside.to_string_lossy(), "content": " world", "mode": "append" }),
        );
        assert_eq!(response.status, 200);
        assert_eq!(std::fs::read_to_string(&inside).unwrap(), "hello world");

        // 参数校验
        let response = apply_code_route(&state, &json!({ "path": inside.to_string_lossy() }));
        assert_eq!(response.status, 400);
        let response = apply_code_route(
            &state,
            &json!({ "path": inside.to_string_lossy(), "content": "x", "mode": "replace" }),
        );
        assert_eq!(response.status, 400);

        // 越界：绝对路径在根之外
        let outside = if cfg!(windows) { "C:/Windows/Temp/rpiforge-should-not-write.txt" } else { "/tmp/rpiforge-should-not-write.txt" };
        let response = apply_code_route(&state, &json!({ "path": outside, "content": "x", "mode": "overwrite" }));
        assert_eq!(response.status, 403, "{:?}", response.body);

        std::env::set_current_dir(original).unwrap();
        let _ = std::fs::remove_dir_all(&work);
    }


// ---------------------------------------------------------------------------
// 模型配置 / 技能 / MCP —— 全部读内核自己的 agent 目录（~/.rpi/agent）
// ---------------------------------------------------------------------------

fn agent_file(name: &str) -> Option<std::path::PathBuf> {
    Some(crate::agentdir::agent_dir()?.join(name))
}

/// GET|PUT /api/models-config：直接读写内核的 models.json。
///
/// 壳不维护第二份 provider 表：界面改的就是内核要读的那份文件，
/// 否则「界面里配好了、内核说没凭据」这种错配迟早出现。
fn models_config_route(state: &AppState, method: &str, payload: &Value) -> ApiResponse {
    let Some(path) = agent_file("models.json") else {
        return fail(500, "取不到 agent 目录（RPI_CODING_AGENT_DIR / $HOME）".to_string());
    };
    if method == "PUT" || method == "POST" {
        if crate::agentdir::write_json_atomic(&path, payload).is_err() {
            return fail(500, format!("写 models.json 失败：{}", path.display()));
        }
        state.invalidate_models();
        return ok(json!({ "success": true, "path": path.display().to_string() }));
    }
    let mut value = crate::agentdir::read_json(&path);
    if value.get("providers").is_none() {
        value["providers"] = json!({});
    }
    ok(value)
}

/// GET /api/skills：扫内核的技能目录（全局 + 项目），解析 SKILL.md 的 frontmatter。
///
/// 只做「发现 + 读名字描述」这一层：技能怎么执行归内核，壳不复制运行逻辑。
fn skills_route(state: &AppState) -> ApiResponse {
    let mut skills: Vec<Value> = Vec::new();
    let mut roots: Vec<(String, std::path::PathBuf)> = Vec::new();
    if let Some(dir) = crate::agentdir::agent_dir() {
        roots.push(("global".to_string(), dir.join("skills")));
    }
    if let Some(cwd) = state.default_cwd() {
        roots.push(("project".to_string(), std::path::PathBuf::from(cwd).join(".rpi").join("skills")));
    }

    for (scope, root) in roots {
        let Ok(entries) = std::fs::read_dir(&root) else { continue };
        for entry in entries.flatten() {
            let dir = entry.path();
            let manifest = dir.join("SKILL.md");
            let Ok(text) = std::fs::read_to_string(&manifest) else { continue };
            let (name, description) = parse_skill_frontmatter(&text, &dir);
            skills.push(json!({
                "name": name,
                "description": description,
                "path": manifest.display().to_string(),
                "baseDir": dir.display().to_string(),
                "scope": scope,
                "source": scope,
                "disableModelInvocation": false,
            }));
        }
    }
    ok(json!({ "skills": skills, "dismissed": [] }))
}

/// 极简 frontmatter 解析：只取 name / description 两个字段。
/// 不引 YAML 库——技能清单只需要这两个值，别的字段壳不参与。
fn parse_skill_frontmatter(text: &str, dir: &std::path::Path) -> (String, String) {
    let fallback_name = dir
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| "skill".to_string());
    if !text.starts_with("---") {
        return (fallback_name, String::new());
    }
    let mut name = None;
    let mut description = String::new();
    for line in text.lines().skip(1) {
        if line.trim() == "---" {
            break;
        }
        if let Some(rest) = line.strip_prefix("name:") {
            name = Some(rest.trim().trim_matches('"').to_string());
        } else if let Some(rest) = line.strip_prefix("description:") {
            description = rest.trim().trim_matches('"').to_string();
        }
    }
    (name.filter(|value| !value.is_empty()).unwrap_or(fallback_name), description)
}


/// 项目名：只允许一层目录名（建项目 = 在 parentDir 下建一个目录）
pub(crate) fn valid_project_name(name: &str) -> bool {
    let trimmed = name.trim();
    !trimmed.is_empty()
        && trimmed.len() <= 80
        && trimmed != "."
        && trimmed != ".."
        && !trimmed.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
}

/// 分页取行：返回 (本页文本, 总行数, 还有下一页)
pub(crate) fn page_lines(text: &str, offset: usize, limit: usize) -> (String, usize, bool) {
    let lines: Vec<&str> = text.lines().collect();
    let total = lines.len();
    let start = offset.min(total);
    let end = (start + limit.max(1)).min(total);
    (lines[start..end].join("\n"), total, end < total)
}


/// provider 的探测客户端：本机/内网地址必须绕代理（否则「服务没开」会被系统代理误报成网络故障）
pub(crate) fn is_local_url(base_url: &str) -> bool {
    base_url.contains("127.0.0.1")
        || base_url.contains("localhost")
        || base_url.contains("192.168.")
        || base_url.contains("10.")
        || base_url.contains("172.16.")
}

fn provider_client(base_url: &str, timeout: std::time::Duration) -> Result<reqwest::blocking::Client, String> {
    let local = base_url.contains("127.0.0.1")
        || base_url.contains("localhost")
        || base_url.contains("192.168.")
        || base_url.contains("10.")
        || base_url.contains("172.16.");
    let builder = reqwest::blocking::Client::builder().timeout(timeout);
    let builder = if local { builder.no_proxy() } else { builder };
    builder.build().map_err(|error| format!("建 HTTP 客户端失败：{error}"))
}

/// 从 models.json 取一个 provider 条目（baseUrl / apiKey / models）
pub(crate) fn provider_entry(doc: &Value, name: &str) -> Option<Value> {
    doc.get("providers")
        .and_then(|map| map.get(name))
        .filter(|entry| entry.is_object())
        .cloned()
}

/// 探测用哪个模型：优先「第一个非 reasoning 的」（探测要快、要便宜），否则取第一个
pub(crate) fn probe_model(entry: &Value) -> Option<String> {
    let models = entry.get("models").and_then(|value| value.as_array())?;
    let is_reasoning = |model: &&Value| model.get("reasoning").and_then(Value::as_bool).unwrap_or(false);
    let pick = models.iter().find(|model| !is_reasoning(model)).or_else(|| models.first());
    pick.and_then(|model| {
        model
            .get("id")
            .or_else(|| model.get("name"))
            .and_then(Value::as_str)
            .map(str::to_string)
    })
}

/// POST /api/models-config/test {providerName[, modelId]}
///
/// 真发一次请求：有模型就探 /chat/completions（max_tokens=1，能证明确实能用），
/// 没有模型就探 GET baseUrl/models。凭据：models.json 的 apiKey → 环境变量兜底。
async fn models_config_test_route(payload: &Value) -> ApiResponse {
    let Some(provider_name) = payload
        .get("providerName")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
    else {
        return fail(400, "providerName 是必需的".to_string());
    };
    let Some(dir) = crate::agentdir::agent_dir() else {
        return fail(500, "定位不到内核 agent 目录".to_string());
    };
    let doc = crate::agentdir::read_json(&dir.join("models.json"));
    let Some(entry) = provider_entry(&doc, &provider_name) else {
        return ok(json!({ "ok": false, "error": format!("models.json 里没有这个 provider：{provider_name}") }));
    };
    let base_url = entry
        .get("baseUrl")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim_end_matches('/')
        .to_string();
    if base_url.is_empty() {
        return ok(json!({ "ok": false, "error": format!("provider {provider_name} 没有 baseUrl") }));
    }
    let stored_key = entry.get("apiKey").and_then(Value::as_str).unwrap_or("").trim().to_string();
    let api_key = if !stored_key.is_empty() {
        stored_key
    } else {
        let upper = provider_name.to_uppercase().replace('-', "_");
        let candidates = ["OPENAI_API_KEY", "ANTHROPIC_API_KEY", upper.as_str()];
        candidates
            .iter()
            .filter_map(|key| std::env::var(key).ok())
            .find(|value| !value.trim().is_empty())
            .unwrap_or_default()
    };
    if api_key.is_empty() {
        return ok(json!({
            "ok": false,
            "error": format!("provider {provider_name} 没有可用凭据（models.json 没有 apiKey，环境变量也没有）"),
        }));
    }
    let model = payload
        .get("modelId")
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| probe_model(&entry));
    let outcome = blocking(move || {
        let client = provider_client(&base_url, std::time::Duration::from_secs(20))?;
        let started = std::time::Instant::now();
        let response = match model {
            Some(model) => client
                .post(format!("{base_url}/chat/completions"))
                .bearer_auth(&api_key)
                .json(&json!({
                    "model": model,
                    "messages": [{ "role": "user", "content": "ping" }],
                    "max_tokens": 1,
                    "stream": false,
                }))
                .send()
                .map_err(|error| format!("请求 {base_url}/chat/completions 失败：{error}"))?,
            None => client
                .get(format!("{base_url}/models"))
                .bearer_auth(&api_key)
                .send()
                .map_err(|error| format!("请求 {base_url}/models 失败：{error}"))?,
        };
        let status = response.status().as_u16();
        let text = response.text().unwrap_or_default();
        Ok((status, started.elapsed().as_millis() as u64, text))
    })
    .await;
    match outcome {
        Ok((status, latency, text)) => {
            let ok_status = (200..400).contains(&status);
            ok(json!({
                "ok": ok_status,
                "status": status,
                "latencyMs": latency,
                "responseText": text.chars().take(300).collect::<String>(),
                "error": if ok_status { Value::Null } else { json!(format!("HTTP {status}")) },
            }))
        }
        Err(error) => ok(json!({ "ok": false, "error": error })),
    }
}

/// POST /api/skills/search {query, limit} —— 代理 skills.sh 的检索接口。
///
/// 参考实现是 PiForge 的 app/api/skills/search/route.ts：先打 https://skills.sh/api/search，
/// 失败再退回 npx skills find。壳只做前一半（npx 那条要装 skills CLI，属外部依赖），
/// 失败时把 HTTP 状态与原因原样带回，不返回空列表装作「没搜到」。
async fn skills_search_route(payload: &Value) -> ApiResponse {
    let query = payload.get("query").and_then(Value::as_str).unwrap_or("").trim().to_string();
    if query.is_empty() {
        return fail(400, "query 是必需的".to_string());
    }
    let limit = payload
        .get("limit")
        .and_then(|value| value.as_u64().or_else(|| value.as_str().and_then(|text| text.parse().ok())))
        .unwrap_or(50)
        .clamp(1, 50);
    let base = std::env::var("SKILLS_API_URL")
        .ok()
        .map(|value| value.trim().trim_end_matches('/').to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "https://skills.sh".to_string());
    let outcome = blocking(move || {
        // 本地/内网地址必须绕系统代理：本机 mock 或自建 registry 走代理会变成「拒绝连接」
        let client = provider_client(&base, std::time::Duration::from_secs(20))?;
        let url = format!("{base}/api/search");
        let response = client
            .get(&url)
            .query(&[("q", query.as_str()), ("limit", &limit.to_string())])
            .send()
            .map_err(|error| format!("请求 {url} 失败：{error}"))?;
        let status = response.status().as_u16();
        let text = response.text().unwrap_or_default();
        if !(200..300).contains(&status) {
            return Err(format!("skills.sh 返回 HTTP {status}：{}", text.chars().take(200).collect::<String>()));
        }
        Ok((base, text))
    })
    .await;
    match outcome {
        Ok((base, text)) => {
            let parsed = serde_json::from_str::<Value>(&text).unwrap_or_else(|_| json!({}));
            let results: Vec<Value> = parsed
                .get("skills")
                .and_then(Value::as_array)
                .map(|skills| {
                    skills
                        .iter()
                        .filter_map(|skill| {
                            let name = skill.get("name").and_then(Value::as_str)?.trim().to_string();
                            let source = skill
                                .get("source")
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .filter(|value| !value.is_empty())
                                .map(str::to_string);
                            let slug = skill.get("id").and_then(Value::as_str).unwrap_or("").to_string();
                            if name.is_empty() || (source.is_none() && slug.is_empty()) {
                                return None;
                            }
                            let package = match &source {
                                Some(source) => format!("{source}@{name}"),
                                None => format!("{slug}@{name}"),
                            };
                            let installs = format_installs(skill.get("installs").and_then(Value::as_u64));
                            let url = if slug.is_empty() { String::new() } else { format!("{base}/{slug}") };
                            Some(json!({ "package": package, "installs": installs, "url": url }))
                        })
                        .collect()
                })
                .unwrap_or_default();
            ok(json!({ "results": results, "source": "skills.sh" }))
        }
        Err(error) => fail(502, error),
    }
}

/// 安装量的展示口径与前端一致（1.2K / 3M / 12 installs）
pub(crate) fn format_installs(count: Option<u64>) -> String {
    let Some(count) = count.filter(|value| *value > 0) else { return String::new() };
    let trim = |value: f64| {
        let text = format!("{value:.1}");
        text.trim_end_matches(".0").to_string()
    };
    if count >= 1_000_000 {
        format!("{}M installs", trim(count as f64 / 1_000_000.0))
    } else if count >= 1_000 {
        format!("{}K installs", trim(count as f64 / 1_000.0))
    } else if count == 1 {
        "1 install".to_string()
    } else {
        format!("{count} installs")
    }
}

/// 从 mcp.json 取一条 server 的连接参数（scope: project 落项目 .rpi/，其余落内核 agent 目录）
fn stored_mcp_connection(
    state: &AppState,
    scope: &str,
    cwd: Option<&std::path::Path>,
    id: &str,
) -> Result<crate::mcp::Connection, String> {
    let path = mcp_config_path(scope, cwd).ok_or_else(|| "定位不到 mcp.json".to_string())?;
    let doc = crate::agentdir::read_json(&path);
    let entry = doc
        .get("mcpServers")
        .and_then(|map| map.get(id))
        .ok_or_else(|| format!("mcp.json 里没有这个 server：{id}（{}）", path.display()))?;
    if entry.get("disabled").and_then(Value::as_bool).unwrap_or(false) {
        return Err(format!("server 已停用：{id}"));
    }
    crate::mcp::Connection::from_json(entry)
}

/// 把阻塞的 MCP 连接搬到线程池：spawn 子进程 / 等 HTTP 响应都不能占着 async 线程
async fn blocking<T, F>(work: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
{
    match tauri::async_runtime::spawn_blocking(work).await {
        Ok(result) => result,
        Err(error) => Err(format!("后台线程失败：{error}")),
    }
}

/// POST /api/mcp/test —— 真连一次 server，报工具数（探针即「能不能用」）
async fn mcp_test_route(state: &AppState, payload: &Value) -> ApiResponse {
    let cwd = resolve_git_cwd(state, payload.get("cwd").and_then(Value::as_str));
    let connection = match payload.get("connection") {
        Some(value) => crate::mcp::Connection::from_json(value),
        None => {
            let id = payload.get("serverId").or_else(|| payload.get("id")).and_then(Value::as_str).unwrap_or("");
            let scope = payload.get("scope").and_then(Value::as_str).unwrap_or("global");
            if id.is_empty() {
                return fail(400, "需要 connection 或 serverId".to_string());
            }
            stored_mcp_connection(state, scope, cwd.as_deref(), id)
        }
    };
    let connection = match connection {
        Ok(connection) => connection,
        Err(error) => {
            return ok(json!({ "success": false, "message": error, "toolsCount": 0, "authRequired": false }))
        }
    };
    let wanted = connection.clone();
    let outcome = blocking(move || {
        let mut session = crate::mcp::Session::connect(&wanted)?;
        let tools = session.list_tools()?;
        Ok((session.server_info.clone(), tools))
    })
    .await;
    match outcome {
        Ok((server, tools)) => ok(json!({
            "success": true,
            "message": if server.is_empty() { format!("已连接，{} 个工具", tools.len()) } else { format!("已连接 {server}，{} 个工具", tools.len()) },
            "toolsCount": tools.len(),
            "tools": tools,
            "authRequired": false,
            "transport": connection.transport,
        })),
        Err(error) => ok(json!({ "success": false, "message": error, "toolsCount": 0, "authRequired": false })),
    }
}

/// GET /api/mcp/resources?id=&scope=&cwd= —— resources/list + resources/templates/list
async fn mcp_resources_route(state: &AppState, query: &str) -> ApiResponse {
    let cwd = resolve_git_cwd(state, query_value(query, "cwd").as_deref());
    let Some(id) = query_value(query, "id").filter(|value| !value.trim().is_empty()) else {
        return fail(400, "id 是必需的".to_string());
    };
    let scope = query_value(query, "scope").unwrap_or_else(|| "global".to_string());
    let connection = match stored_mcp_connection(state, &scope, cwd.as_deref(), &id) {
        Ok(connection) => connection,
        Err(error) => return fail(400, error),
    };
    let outcome = blocking(move || {
        let mut session = crate::mcp::Session::connect(&connection)?;
        session.list_resources()
    })
    .await;
    match outcome {
        Ok(value) => ok(json!({ "id": id, "resources": value["resources"], "resourceTemplates": value["resourceTemplates"] })),
        Err(error) => fail(502, error),
    }
}

/// POST /api/mcp/resources/read {id, scope, cwd, uri}
async fn mcp_resource_read_route(state: &AppState, payload: &Value) -> ApiResponse {
    let cwd = resolve_git_cwd(state, payload.get("cwd").and_then(Value::as_str));
    let uri = payload.get("uri").and_then(Value::as_str).unwrap_or("").trim().to_string();
    if uri.is_empty() {
        return fail(400, "uri 是必需的".to_string());
    }
    let Some(id) = payload.get("id").and_then(Value::as_str).filter(|value| !value.trim().is_empty()) else {
        return fail(400, "id 是必需的".to_string());
    };
    let scope = payload.get("scope").and_then(Value::as_str).unwrap_or("global").to_string();
    let connection = match stored_mcp_connection(state, &scope, cwd.as_deref(), id) {
        Ok(connection) => connection,
        Err(error) => return fail(400, error),
    };
    let outcome = blocking(move || {
        let mut session = crate::mcp::Session::connect(&connection)?;
        session.read_resource(&uri)
    })
    .await;
    match outcome {
        Ok(value) => ok(value),
        Err(error) => fail(502, error),
    }
}

/// POST /api/auth/api-key/:provider —— 写凭据走内核的 set_api_key。
///
/// 为什么不由壳直接写文件：内核的 auth store 有自己的格式与锁（config.rs::upsert_credential），
/// 壳再实现一份就是第二次「读了另一份配置」的老坑（当年 %APPDATA% 那次）。
/// 代价：需要一条活着的内核进程；没有就明确 503，不假装写好了。
async fn api_key_route(state: &AppState, method: &str, provider: &str, payload: &Value) -> ApiResponse {
    let provider = percent_decode(provider);
    if method == "DELETE" {
        return ApiResponse {
            status: 501,
            body: json!({
                "error": "内核没有「只删 key」的命令：delete_provider_config 会删掉整个 provider 配置，壳不自作主张",
                "code": "unimplemented",
            }),
        };
    }
    if method != "POST" && method != "PUT" {
        return fail(405, format!("未接的方法：{method} /api/auth/api-key/:provider"));
    }
    let api_key = payload.get("apiKey").and_then(Value::as_str).unwrap_or("").trim().to_string();
    if api_key.is_empty() {
        return fail(400, "apiKey 不能为空".to_string());
    }
    let Some(id) = state.ids().into_iter().next() else {
        return fail(503, "没有活着的内核进程：凭据由内核写（开一个会话后再试）".to_string());
    };
    let Some(rpc) = state.rpc(&id) else {
        return fail(503, "内核句柄不可用".to_string());
    };
    if !rpc.supports_command("set_api_key") {
        return fail(400, "内核自报不支持 set_api_key".to_string());
    }
    let command = json!({ "type": "set_api_key", "provider": provider, "apiKey": api_key });
    match rpc.call(command).await {
        Ok(_) => ok(json!({ "success": true, "provider": provider })),
        Err(error) => fail(502, format!("内核写凭据失败：{error}")),
    }
}

/// mcp.json 里写入 / 覆盖一个 server（保留其它键）
pub(crate) fn mcp_upsert(doc: &mut Value, name: &str, config: Value) {
    if !doc.is_object() {
        *doc = json!({ "mcpServers": {} });
    }
    if !doc.get("mcpServers").map(Value::is_object).unwrap_or(false) {
        doc["mcpServers"] = json!({});
    }
    doc["mcpServers"][name] = config;
}

/// 从 mcp.json 里删掉一个 server，返回是否真的删了
pub(crate) fn mcp_remove(doc: &mut Value, name: &str) -> bool {
    doc.get_mut("mcpServers")
        .and_then(Value::as_object_mut)
        .and_then(|map| map.remove(name))
        .is_some()
}

/// 写 JSON 配置：先写 .tmp 再 rename，避免半截文件被内核读到
pub(crate) fn write_json_atomic(path: &std::path::Path, value: &Value) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| format!("建目录失败：{error}"))?;
    }
    let tmp = path.with_extension("json.tmp");
    let body = serde_json::to_vec_pretty(value).map_err(|error| format!("序列化失败：{error}"))?;
    std::fs::write(&tmp, body).map_err(|error| format!("写临时文件失败：{error}"))?;
    std::fs::rename(&tmp, path).map_err(|error| format!("替换配置失败：{error}"))
}

/// mcp.json 的位置：project scope 落项目 .rpi/，其余落内核 agent 目录
fn mcp_config_path(scope: &str, cwd: Option<&std::path::Path>) -> Option<std::path::PathBuf> {
    if scope == "project" {
        return cwd.map(|dir| dir.join(".rpi").join("mcp.json"));
    }
    crate::agentdir::agent_dir().map(|dir| dir.join("mcp.json"))
}

/// POST /api/projects/create {parentDir, name}：在工作目录下建一个新项目目录
fn project_create_route(payload: &Value) -> ApiResponse {
    let parent = payload.get("parentDir").and_then(Value::as_str).unwrap_or("").trim().to_string();
    let name = payload.get("name").and_then(Value::as_str).unwrap_or("").trim().to_string();
    if !valid_project_name(&name) {
        return fail(400, format!("非法的项目名：{name}"));
    }
    if parent.is_empty() {
        return fail(400, "parentDir 不能为空".to_string());
    }
    let root = std::path::PathBuf::from(&parent);
    if !root.is_dir() {
        return fail(400, format!("父目录不存在：{parent}"));
    }
    let target = root.join(&name);
    if target.exists() {
        return fail(409, format!("目录已存在：{}", target.display()));
    }
    match std::fs::create_dir_all(&target) {
        Ok(()) => ok(json!({ "path": target.display().to_string(), "created": true })),
        Err(error) => fail(500, format!("建目录失败：{error}")),
    }
}

/// POST /api/tool-outputs {file, offset, limit}：工具日志的分页读取。
///
/// 安全：只允许读默认工作目录 / 会话日志目录之下的文件（这是壳自己写出来的产物），
/// 别的地方一律 403 —— 这条路由等于「按行读任意文件」，必须收口。
fn tool_outputs_route(state: &AppState, payload: &Value) -> ApiResponse {
    let Some(file) = payload.get("file").and_then(Value::as_str).map(str::trim).filter(|v| !v.is_empty()) else {
        return fail(400, "file 是必需的".to_string());
    };
    let offset = payload.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;
    let limit = payload.get("limit").and_then(Value::as_u64).unwrap_or(80).clamp(1, 2000) as usize;
    let path = std::path::PathBuf::from(file);
    let resolved = path.canonicalize().unwrap_or_else(|_| path.clone());
    let mut allowed = false;
    if let Some(cwd) = state.default_cwd() {
        if let Ok(root) = std::path::PathBuf::from(&cwd).canonicalize() {
            allowed = resolved.starts_with(&root);
        }
    }
    if !allowed {
        if let Ok(root) = state.store().root().canonicalize() {
            allowed = resolved.starts_with(&root);
        }
    }
    if !allowed {
        return fail(403, format!("拒绝读取工作目录/会话目录之外的文件：{file}"));
    }
    match std::fs::read_to_string(&resolved) {
        Ok(text) => {
            let (page, total, has_more) = page_lines(&text, offset, limit);
            ok(json!({
                "text": page,
                "offset": offset,
                "limit": limit,
                "totalLines": total,
                "hasMore": has_more,
            }))
        }
        Err(error) => fail(404, format!("读不到这个文件：{error}")),
    }
}

/// POST /api/trust {cwd, optionId}：落一次信任决策。
///
/// 壳目前不在任何路由上返回 409 needsTrust（会话启动由用户显式点「新建会话」触发），
/// 所以这张卡片平时不出现；接口仍然真实落盘，等哪天加了「首次打开目录要授权」才有意义。
fn trust_route(app: &AppHandle, payload: &Value) -> ApiResponse {
    let cwd = payload.get("cwd").and_then(Value::as_str).unwrap_or("").trim().to_string();
    let option = payload.get("optionId").and_then(Value::as_str).unwrap_or("").trim().to_string();
    if cwd.is_empty() || option.is_empty() {
        return fail(400, "cwd 与 optionId 都不能为空".to_string());
    }
    let Some(dir) = data_dir(app) else {
        return fail(500, "取应用数据目录失败".to_string());
    };
    let path = dir.join("trust.json");
    let mut doc = std::fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .unwrap_or_else(|| json!({ "decisions": {} }));
    if !doc.get("decisions").map(Value::is_object).unwrap_or(false) {
        doc["decisions"] = json!({});
    }
    doc["decisions"][&cwd] = json!(option);
    match write_json_atomic(&path, &doc) {
        Ok(()) => ok(json!({ "cwd": cwd, "optionId": option, "stored": true })),
        Err(error) => fail(500, error),
    }
}

/// POST /api/mcp（新增/覆盖 server）· DELETE /api/mcp（删一个）
fn mcp_write_route(state: &AppState, method: &str, payload: &Value) -> ApiResponse {
    let scope = payload.get("scope").and_then(Value::as_str).unwrap_or("global");
    let cwd = resolve_git_cwd(state, payload.get("cwd").and_then(Value::as_str));
    let Some(path) = mcp_config_path(scope, cwd.as_deref()) else {
        return fail(500, "定位不到 mcp.json".to_string());
    };
    let mut doc = std::fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .unwrap_or_else(|| json!({ "mcpServers": {} }));
    match method {
        "POST" | "PUT" | "PATCH" => {
            let Some(server) = payload.get("server") else {
                return fail(400, "server 是必需的".to_string());
            };
            let name = server
                .get("id")
                .or_else(|| server.get("name"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            if name.is_empty() {
                return fail(400, "server.id 是必需的".to_string());
            }
            let mut config = server.clone();
            if let Some(map) = config.as_object_mut() {
                map.remove("id");
            }
            mcp_upsert(&mut doc, &name, config);
            match write_json_atomic(&path, &doc) {
                Ok(()) => ok(json!({ "saved": name, "path": path.display().to_string() })),
                Err(error) => fail(500, error),
            }
        }
        "DELETE" => {
            let name = payload.get("id").and_then(Value::as_str).unwrap_or("").trim().to_string();
            if name.is_empty() {
                return fail(400, "id 是必需的".to_string());
            }
            if !mcp_remove(&mut doc, &name) {
                return fail(404, format!("没有这个 server：{name}"));
            }
            match write_json_atomic(&path, &doc) {
                Ok(()) => ok(json!({ "deleted": name })),
                Err(error) => fail(500, error),
            }
        }
        other => fail(405, format!("未接的方法：{other} /api/mcp")),
    }
}

/// POST /api/mcp/toggle {id, scope, disabled, cwd}：改 server 的 disabled 标记
fn mcp_toggle_route(state: &AppState, payload: &Value) -> ApiResponse {
    let scope = payload.get("scope").and_then(Value::as_str).unwrap_or("global");
    let cwd = resolve_git_cwd(state, payload.get("cwd").and_then(Value::as_str));
    let Some(path) = mcp_config_path(scope, cwd.as_deref()) else {
        return fail(500, "定位不到 mcp.json".to_string());
    };
    let id = payload.get("id").and_then(Value::as_str).unwrap_or("").trim().to_string();
    if id.is_empty() {
        return fail(400, "id 是必需的".to_string());
    }
    let disabled = payload.get("disabled").and_then(Value::as_bool).unwrap_or(false);
    let mut doc = std::fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .unwrap_or_else(|| json!({ "mcpServers": {} }));
    let Some(entry) = doc.get_mut("mcpServers").and_then(|map| map.get_mut(&id)) else {
        return fail(404, format!("没有这个 server：{id}"));
    };
    if !entry.is_object() {
        *entry = json!({});
    }
    entry["disabled"] = json!(disabled);
    match write_json_atomic(&path, &doc) {
        Ok(()) => ok(json!({ "id": id, "disabled": disabled })),
        Err(error) => fail(500, error),
    }
}

/// GET /api/mcp：读内核的 mcp.json，拍平成 { servers }。
fn mcp_route(state: &AppState) -> ApiResponse {
    let mut servers: Vec<Value> = Vec::new();
    let mut candidates = Vec::new();
    if let Some(dir) = crate::agentdir::agent_dir() {
        candidates.push(dir.join("mcp.json"));
    }
    if let Some(cwd) = state.default_cwd() {
        candidates.push(std::path::PathBuf::from(cwd).join(".rpi").join("mcp.json"));
    }
    for path in candidates {
        let value = crate::agentdir::read_json(&path);
        let Some(map) = value.get("mcpServers").and_then(Value::as_object) else { continue };
        for (name, config) in map {
            servers.push(json!({
                "name": name,
                "config": config,
            }));
        }
    }
    ok(json!({ "servers": servers }))
}


// ---------------------------------------------------------------------------
// 内核内置模型目录（rpi --list-models）
// ---------------------------------------------------------------------------

/// 解析 rpi --list-models 的表格输出（六列：provider / model / context / max-out /
/// thinking / images，首行是表头）。只取前两列：界面要的是可选项。
pub fn parse_list_models(output: &str) -> Vec<(String, String)> {
    let mut models = Vec::new();
    for line in output.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty()
            || trimmed.starts_with("provider ")
            || trimmed.starts_with("provider\t")
            || trimmed.starts_with("warning:")
            || trimmed.starts_with("error:")
        {
            continue;
        }
        let mut columns = trimmed.split_whitespace();
        let (Some(provider), Some(model)) = (columns.next(), columns.next()) else {
            continue;
        };
        if provider == "provider" {
            continue;
        }
        models.push((provider.to_string(), model.to_string()));
    }
    models
}

/// 问内核要内置模型目录。
///
/// 内核没凭据时会直接退出，所以补占位环境变量（只为把目录打印出来，不发任何请求）。
/// 结果由 AppState 缓存：spawn 一次约 40ms，不能每个请求都来一次。
pub fn kernel_models_for_cache() -> Vec<(String, String)> {
    let binary = crate::commands::core_binary_path();
    let mut command = std::process::Command::new(&binary);
    command.arg("--list-models");
    for key in ["OPENAI_API_KEY", "ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN"] {
        if std::env::var_os(key).is_none() {
            command.env(key, "sk-rpiforge-catalog-probe");
        }
    }
    match command.output() {
        Ok(output) if output.status.success() => {
            parse_list_models(&String::from_utf8_lossy(&output.stdout))
        }
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod model_tests {
    use super::parse_list_models;

    #[test]
    fn parses_kernel_catalog_table() {
        let sample = "provider   model              context  max-out  thinking  images\nanthropic  claude-opus-4-8    200K     32K      yes       yes   \nopenai     gpt-6-astra        1M       128K     yes       no    \nwarning: extension: something\n";
        let models = parse_list_models(sample);
        assert_eq!(models.len(), 2);
        assert_eq!(models[0].0, "anthropic");
        assert_eq!(models[0].1, "claude-opus-4-8");
        assert_eq!(models[1], ("openai".to_string(), "gpt-6-astra".to_string()));
    }

    #[test]
    fn kernel_catalog_probe_reads_release_binary() {
        // 需要真内核二进制：没有就跳过（CI 上不一定构建过内核）。
        if std::env::var("PI_RPI_BINARY").is_err() {
            return;
        }
        let models = super::kernel_models_for_cache();
        assert!(
            !models.is_empty(),
            "内核 --list-models 没解析出任何模型：探针路径或输出格式变了"
        );
        assert!(models.iter().any(|(provider, _)| provider == "anthropic" || provider == "openai"));
    }
}


// ---------------------------------------------------------------------------
// 设置面板背后的路由
// ---------------------------------------------------------------------------

/// GET /api/providers：自定义 provider 清单（models.json 的 providers 键）。
fn providers_route() -> ApiResponse {
    let config = read_models_config();
    let providers = config
        .get("providers")
        .and_then(Value::as_object)
        .map(|map| {
            map.iter()
                .map(|(id, entry)| {
                    json!({
                        "id": id,
                        "api": entry.get("api").cloned().unwrap_or(Value::Null),
                        "baseUrl": entry.get("baseUrl").cloned().unwrap_or(Value::Null),
                        "modelCount": entry
                            .get("models")
                            .and_then(Value::as_array)
                            .map(|models| models.len())
                            .unwrap_or(0),
                        // 只报告「有没有配」，绝不把 key 送到前端。
                        "hasApiKey": entry
                            .get("apiKey")
                            .and_then(Value::as_str)
                            .map(|key| !key.is_empty())
                            .unwrap_or(false),
                    })
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    ok(json!({ "providers": providers }))
}

/// GET /api/auth/all-providers：每个 provider 的凭据状态。
///
/// 判断依据只有两处：models.json 里的 apiKey，或进程环境里的 provider key 环境变量。
/// 壳不去猜内核内部状态——内核自己会因为没凭据直接退出，壳照抄同一套判据即可。
fn all_providers_route(state: &AppState) -> ApiResponse {
    const ENV_VARS: &[(&str, &str)] = &[
        ("anthropic", "ANTHROPIC_API_KEY"),
        ("openai", "OPENAI_API_KEY"),
        ("google", "GEMINI_API_KEY"),
        ("deepseek", "DEEPSEEK_API_KEY"),
        ("xcrawl", "XCRAWL_API_KEY"),
    ];

    let config = read_models_config();
    let custom = config
        .get("providers")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();

    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut providers: Vec<Value> = Vec::new();

    let mut push = |id: &str, display: &str, configured: bool, source: Option<&str>, models: usize, env: &str| {
        if !seen.insert(id.to_string()) {
            return;
        }
        let env_set = std::env::var_os(env).is_some();
        providers.push(json!({
            "id": id,
            "displayName": display,
            "configured": configured || env_set,
            "source": if configured { source } else if env_set { Some("env") } else { None },
            "modelCount": models,
            "envVars": [env],
            "envVarSet": if env_set { Some(env) } else { None },
        }));
    };

    // 内核内置目录里出现过的 provider
    let mut counts: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for (provider, _) in state.kernel_models_cached() {
        *counts.entry(provider).or_insert(0) += 1;
    }
    for (id, count) in counts {
        let env = ENV_VARS
            .iter()
            .find(|(name, _)| *name == id)
            .map(|(_, env)| *env)
            .unwrap_or("");
        let configured = custom
            .get(&id)
            .and_then(|entry| entry.get("apiKey"))
            .and_then(Value::as_str)
            .map(|key| !key.is_empty())
            .unwrap_or(false);
        push(&id, &id, configured, Some("models.json"), count, env);
    }

    // models.json 里的自定义 provider
    for (id, entry) in &custom {
        let count = entry
            .get("models")
            .and_then(Value::as_array)
            .map(|models| models.len())
            .unwrap_or(0);
        let configured = entry
            .get("apiKey")
            .and_then(Value::as_str)
            .map(|key| !key.is_empty())
            .unwrap_or(false);
        let env = entry
            .get("apiKeyEnv")
            .and_then(Value::as_str)
            .unwrap_or("");
        push(id, id, configured, Some("models.json"), count, env);
    }

    ok(json!({ "providers": providers }))
}

/// GET /api/auth/providers：OAuth 登录类 provider。内核侧走 CLI 登录（rpi auth login），
/// 壳不实现 OAuth 流程，因此列表为空——界面会显示「没有需要登录的 provider」。
fn oauth_providers_route() -> ApiResponse {
    ok(json!({ "providers": [] }))
}

/// GET|POST /api/project-settings：按项目存开关。
///
/// 真身是内核 agent 目录下的 project-settings.json，结构 { projects: { <项目键>: {...} } }；
/// 项目键是解析后的路径（Windows 上统一小写），同一目录换软链/大小写不该变成两份配置。
/// 传 ?cwd= 时只回该项目那一条，否则回整张表。
fn project_settings_route(state: &AppState, method: &str, payload: &Value, query: &str) -> ApiResponse {
    let Some(agent) = crate::agentdir::agent_dir() else {
        return fail(500, "取不到 agent 目录".to_string());
    };
    let path = agent.join("project-settings.json");
    let mut root = crate::agentdir::read_json(&path);
    if root.get("projects").is_none() {
        root["projects"] = json!({});
    }

    let mut written_key: Option<String> = None;
    if method == "PUT" || method == "POST" || method == "PATCH" {
        let target = payload
            .get("cwd")
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| state.default_cwd());
        let Some(target) = target else {
            return fail(400, "cwd is required".to_string());
        };
        let key = project_key(&target);
        written_key = Some(key.clone());
        let entry = root["projects"]
            .as_object_mut()
            .map(|projects| projects.entry(key.clone()).or_insert_with(|| json!({})));
        if let Some(entry) = entry {
            if let Value::Object(patch) = payload {
                for (field, value) in patch {
                    if field == "cwd" {
                        continue;
                    }
                    entry[field] = value.clone();
                }
            }
        }
        if crate::agentdir::write_json_atomic(&path, &root).is_err() {
            return fail(500, format!("写项目设置失败：{}", path.display()));
        }
    }

    // 回读顺序：?cwd= → 本次写入的项目 → 当前默认项目。
    // 写操作必须回它自己写的那一条，不能回「当前会话的 cwd」（测试与真实界面都会踩）。
    let wanted = query
        .split('&')
        .find_map(|pair| pair.strip_prefix("cwd="))
        .map(|raw| project_key(&percent_decode(raw)))
        .or(written_key)
        .or_else(|| state.default_cwd().map(|cwd| project_key(&cwd)));
    match wanted {
        Some(key) => ok(root["projects"].get(&key).cloned().unwrap_or_else(|| json!({}))),
        None => ok(root),
    }
}

/// 与 PiForge 的 projectSettingsKey 对齐：解析后小写（Windows 大小写不敏感）。
fn project_key(cwd: &str) -> String {
    let path = std::path::PathBuf::from(cwd);
    let resolved = path.canonicalize().unwrap_or(path);
    let text = resolved.display().to_string().replace('\\', "/");
    if cfg!(windows) {
        text.to_lowercase()
    } else {
        text
    }
}

/// GET /api/extensions：列出内核扩展目录里的条目（全局 + 项目）。
/// 只做「看得见」：安装/切换扩展要动内核的加载逻辑，未接（POST 明确 501）。
fn extensions_route(state: &AppState) -> ApiResponse {
    let mut extensions: Vec<Value> = Vec::new();
    let mut roots: Vec<(String, std::path::PathBuf)> = Vec::new();
    if let Some(dir) = crate::agentdir::agent_dir() {
        roots.push(("global".to_string(), dir.join("extensions")));
    }
    if let Some(cwd) = state.default_cwd() {
        roots.push(("project".to_string(), std::path::PathBuf::from(cwd).join(".rpi").join("extensions")));
    }
    for (scope, root) in roots {
        let Ok(entries) = std::fs::read_dir(&root) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            let enabled = !name.ends_with(".disabled");
            extensions.push(json!({
                "name": name.trim_end_matches(".disabled"),
                "path": path.display().to_string(),
                "scope": scope,
                "enabled": enabled,
                "kind": if path.is_dir() { "directory" } else { "file" },
            }));
        }
    }
    ok(json!({ "extensions": extensions, "skills": [], "diagnostics": [] }))
}

/// GET /api/models/auxiliary：辅助模型选择（图像生成 / 分类器），存在 desktop-settings。
fn aux_models_route(app: &AppHandle) -> ApiResponse {
    let Some(dir) = data_dir(app) else {
        return ok(json!({}));
    };
    let settings = crate::agentdir::read_json(&dir.join("desktop-settings.json"));
    ok(json!({
        "imageModel": settings.get("imageModel").cloned().unwrap_or(Value::Null),
        "decisionModel": settings.get("decisionModel").cloned().unwrap_or(Value::Null),
    }))
}

/// GET /api/upstream：内核版本信息。当前版本来自编译进二进制的常量，
/// 「最新版」需要访问网络，壳不做后台检查（那是独立的更新器职责）。
fn upstream_route() -> ApiResponse {
    ok(json!({
        "current": rpiforge_core_rpc::PI_BASELINE,
        "latest": Value::Null,
        "hasUpdate": false,
        "channel": "stable",
    }))


}

#[cfg(test)]
mod settings_tests {
    use super::*;

    #[test]
    fn project_settings_are_keyed_by_resolved_cwd() {
        let _guard = crate::api::test_support::ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let agent = std::env::temp_dir().join(format!("rpiforge-projset-{}", std::process::id()));
        std::fs::create_dir_all(&agent).unwrap();
        std::env::set_var("RPI_CODING_AGENT_DIR", &agent);

        let work = agent.join("work");
        std::fs::create_dir_all(&work).unwrap();
        let store = std::sync::Arc::new(
            rpiforge_session_store::SessionStore::new(agent.join("journal")).unwrap(),
        );
        let state = crate::state::AppState::new(store);
        let cwd = work.display().to_string();

        // PUT：按 cwd 写开关
        let response = project_settings_route(
            &state,
            "PUT",
            &json!({ "cwd": cwd, "contextFiles": false }),
            "",
        );
        assert_eq!(response.status, 200, "{:?}", response.body);
        assert_eq!(response.body["contextFiles"], false);

        // 另一个项目不受影响
        let other = agent.join("other");
        std::fs::create_dir_all(&other).unwrap();
        let other_cwd = other.display().to_string();
        let response = project_settings_route(&state, "GET", &Value::Null, &format!("cwd={other_cwd}"));
        assert_eq!(response.body, json!({}));

        // 落盘结构是 { projects: { <key>: {...} } }
        let raw = std::fs::read_to_string(agent.join("project-settings.json")).unwrap();
        let parsed: Value = serde_json::from_str(&raw).unwrap();
        assert!(parsed.get("projects").is_some(), "应存在 projects 映射：{raw}");

        std::env::remove_var("RPI_CODING_AGENT_DIR");
        let _ = std::fs::remove_dir_all(&agent);
    }

    #[test]
    fn providers_route_never_leaks_api_keys() {
        let _guard = crate::api::test_support::ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("rpiforge-providers-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("models.json"),
            r#"{"providers":{"gw":{"api":"openai-completions","apiKey":"sk-super-secret","models":[{"id":"m1"}]}}}"#,
        )
        .unwrap();
        std::env::set_var("RPI_CODING_AGENT_DIR", &dir);
        let response = providers_route();
        std::env::remove_var("RPI_CODING_AGENT_DIR");

        assert_eq!(response.status, 200);
        let body = response.body.to_string();
        assert!(!body.contains("sk-super-secret"), "provider 列表把 key 发给了前端：{body}");
        let providers = response.body.get("providers").and_then(Value::as_array).unwrap();
        let gw = providers.iter().find(|entry| entry["id"] == "gw").expect("gw 必须在");
        assert_eq!(gw["hasApiKey"], true);
        assert_eq!(gw["modelCount"], 1);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn all_providers_marks_configured_from_models_json() {
        let _guard = crate::api::test_support::ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("rpiforge-auth-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("models.json"),
            r#"{"providers":{"gw":{"api":"openai-completions","apiKey":"k","models":[{"id":"m1"}]}}}"#,
        )
        .unwrap();
        std::env::set_var("RPI_CODING_AGENT_DIR", &dir);
        let store = std::sync::Arc::new(
            rpiforge_session_store::SessionStore::new(dir.join("journal")).unwrap(),
        );
        let state = crate::state::AppState::new(store);
        let response = all_providers_route(&state);
        std::env::remove_var("RPI_CODING_AGENT_DIR");

        let providers = response.body.get("providers").and_then(Value::as_array).unwrap();
        let gw = providers.iter().find(|entry| entry["id"] == "gw").expect("gw 必须在");
        assert_eq!(gw["configured"], true);
        assert_eq!(gw["modelCount"], 1);

        let _ = std::fs::remove_dir_all(&dir);
    }
}


/// GET /api/upstream/versions：版本选择器要的数据。
///
/// 内核版本由 submodule 指针决定（见 scripts/check-core.sh），壳不做「从 registry
/// 拉版本列表再下载切换」那套——那是更新器的职责，且会引入网络依赖。所以这里
/// 如实回答：本地版本是什么、没有可切换列表、已是最新。
fn upstream_versions_route() -> ApiResponse {
    ok(json!({
        "local": env!("CARGO_PKG_VERSION"),
        "latest": Value::Null,
        "versions": [],
        "upToDate": true,
        "checkedAt": crate::clock::iso_from_ms(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|value| value.as_millis() as i64)
                .unwrap_or(0)
        ),
        "engine": format!("rpi {}", rpiforge_core_rpc::PI_BASELINE),
    }))
}
