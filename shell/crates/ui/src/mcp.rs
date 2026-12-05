//! MCP（Model Context Protocol）宿主：壳自己起 MCP server，把它们的工具桥给内核。
//!
//! 为什么在壳里做：内核 v0.36.0 没有 MCP 命令，而壳已经是"外部工具宿主"
//! （configure_external_tools + external_tool_request）。所以不碰内核也能真接：
//!   mcp_servers  列出已配置的 server 与它们声明的工具
//!   mcp_call     { server, tool, arguments } → 转发 tools/call，把内容折成文本回给内核
//!
//! 传输只做 stdio（按行 JSON-RPC，MCP 官方 stdio 传输）：每个调用起一次进程、
//! 握手、调用、退出——无长连接、无状态残留。慢一点（每次约几百毫秒），但不会
//! 留下孤儿进程，也不需要维护生命周期。
//!
//! 配置：<session_dir>/mcp.json
//!   { "servers": {
//!       "fs": { "command": "npx", "args": ["-y", "@mcp/server-fs"], "env": {"K":"V"} },
//!       "remote": { "url": "http://127.0.0.1:7801/mcp" }
//!   } }
//!
//! 两种传输都支持：stdio（起子进程）与 streamable HTTP（POST JSON-RPC，回包可以是 JSON 或 SSE）。

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

/// 我们声明给内核的两个外部工具名
pub const TOOL_SERVERS: &str = "mcp_servers";
pub const TOOL_CALL: &str = "mcp_call";

/// 单次请求的超时（起进程 + 握手 + 调用都在里面）
const TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerConfig {
    pub name: String,
    /// stdio 传输：起这个命令
    pub command: String,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    /// http 传输（streamable HTTP）：直接给端点，此时 command 为空
    pub url: String,
}

pub fn config_path(session_dir: &Path) -> PathBuf {
    session_dir.join("mcp.json")
}

/// 读 mcp.json。形状不对就返回空表（不 panic，也不编数据）。
pub fn load_config(session_dir: &Path) -> Vec<ServerConfig> {
    let Ok(text) = std::fs::read_to_string(config_path(session_dir)) else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_str::<Value>(&text) else {
        return Vec::new();
    };
    parse_config(&value)
}

pub fn parse_config(value: &Value) -> Vec<ServerConfig> {
    let Some(map) = value.get("servers").and_then(|v| v.as_object()) else {
        return Vec::new();
    };
    let mut out: Vec<ServerConfig> = map
        .iter()
        .filter_map(|(name, entry)| {
            let command = entry.get("command").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let url = entry.get("url").and_then(|v| v.as_str()).unwrap_or("").to_string();
            if command.trim().is_empty() && url.trim().is_empty() {
                return None;
            }
            let args = entry
                .get("args")
                .and_then(|v| v.as_array())
                .map(|list| {
                    list.iter().filter_map(|item| item.as_str().map(str::to_string)).collect::<Vec<_>>()
                })
                .unwrap_or_default();
            let env = entry
                .get("env")
                .and_then(|v| v.as_object())
                .map(|map| {
                    map.iter()
                        .filter_map(|(key, value)| {
                            value.as_str().map(|value| (key.clone(), value.to_string()))
                        })
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            Some(ServerConfig { name: name.clone(), command, args, env, url })
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// 写给内核的工具定义（并进 desktop 的那份）
pub fn definitions() -> Value {
    json!([
        {
            "name": TOOL_SERVERS,
            "description": "列出本机配置的 MCP server 以及它们提供的工具（名称与说明）。调用 MCP 工具前先用它查。",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
        },
        {
            "name": TOOL_CALL,
            "description": "调用某个 MCP server 的工具。server/tool 名字来自 mcp_servers 的结果。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "server": { "type": "string", "description": "MCP server 名（mcp.json 里的键）" },
                    "tool": { "type": "string", "description": "工具名" },
                    "arguments": { "type": "object", "description": "工具参数，按该工具的 inputSchema" }
                },
                "required": ["server", "tool"],
                "additionalProperties": false
            }
        }
    ])
}

pub fn handles(name: &str) -> bool {
    name == TOOL_SERVERS || name == TOOL_CALL
}

/// 执行一次外部工具请求（阻塞；调用方负责放到后台线程里）。
pub fn execute(name: &str, arguments: &Value, session_dir: &Path) -> Result<String, String> {
    match name {
        TOOL_SERVERS => list_tools(session_dir),
        TOOL_CALL => {
            let server = arguments.get("server").and_then(|v| v.as_str()).unwrap_or_default();
            let tool = arguments.get("tool").and_then(|v| v.as_str()).unwrap_or_default();
            if server.is_empty() || tool.is_empty() {
                return Err("mcp_call 需要 server 与 tool".to_string());
            }
            let args = arguments.get("arguments").cloned().unwrap_or_else(|| json!({}));
            call_tool(session_dir, server, tool, &args)
        }
        other => Err(format!("不认识的 MCP 工具：{other}")),
    }
}

/// 按内核要求的形状包一条 external_tool_response
pub fn reply_for(request: &Value) -> Value {
    let request_id = request
        .get("requestId")
        .or_else(|| request.get("id"))
        .cloned()
        .unwrap_or(Value::Null);
    let name = request.get("name").and_then(|v| v.as_str()).unwrap_or("");
    let arguments = request.get("arguments").cloned().unwrap_or_else(|| json!({}));
    let session_dir = request
        .get("__session_dir")
        .and_then(|v| v.as_str())
        .map(PathBuf::from);
    let result = match session_dir {
        Some(dir) => execute(name, &arguments, &dir),
        None => Err("缺少会话目录".to_string()),
    };
    match result {
        Ok(text) => json!({
            "type": "external_tool_response",
            "requestId": request_id,
            "result": { "content": [{ "type": "text", "text": text }] }
        }),
        Err(error) => json!({
            "type": "external_tool_response",
            "requestId": request_id,
            "error": error
        }),
    }
}

/// 列出所有 server 的工具（每个 server 现起一次进程）
pub fn list_tools(session_dir: &Path) -> Result<String, String> {
    let servers = load_config(session_dir);
    if servers.is_empty() {
        return Ok(format!(
            "没有配置 MCP server。在 {} 里加 servers 条目即可。",
            config_path(session_dir).display()
        ));
    }
    let mut lines = Vec::new();
    for server in &servers {
        match tools_of(server) {
            Ok(tools) => {
                lines.push(format!("{}：{} 个工具", server.name, tools.len()));
                for tool in tools {
                    let description: String = tool
                        .get("description")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .chars()
                        .take(120)
                        .collect();
                    let name = tool.get("name").and_then(|v| v.as_str()).unwrap_or("?");
                    lines.push(format!("  - {name}：{description}"));
                }
            }
            Err(error) => lines.push(format!("{}：连不上（{error}）", server.name)),
        }
    }
    Ok(lines.join("\n"))
}


/// streamable HTTP 传输的客户端：POST JSON-RPC，响应可能是 JSON，也可能是 SSE 事件流。
struct HttpClient {
    url: String,
    session: Option<String>,
    next_id: u64,
    client: reqwest::blocking::Client,
}

impl HttpClient {
    fn connect(server: &ServerConfig) -> Result<Self, String> {
        let client = reqwest::blocking::Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .timeout(TIMEOUT)
            .no_proxy()
            .build()
            .map_err(|error| error.to_string())?;
        let mut http = Self { url: server.url.clone(), session: None, next_id: 1, client };
        http.request(
            "initialize",
            json!({
                "protocolVersion": "2024-11-05",
                "capabilities": {},
                "clientInfo": { "name": "rpiforge-shell", "version": "0.1.0" }
            }),
        )?;
        http.notify("notifications/initialized", json!({}))?;
        Ok(http)
    }

    fn post(&mut self, frame: &Value) -> Result<(String, Option<String>), String> {
        let mut request = self
            .client
            .post(&self.url)
            .header("Content-Type", "application/json")
            .header("Accept", "application/json, text/event-stream")
            .body(frame.to_string());
        if let Some(session) = &self.session {
            request = request.header("Mcp-Session-Id", session);
        }
        let response = request.send().map_err(|error| crate::auxmodel::friendly(&error))?;
        if !response.status().is_success() {
            return Err(format!("HTTP {}", response.status().as_u16()));
        }
        let session = response
            .headers()
            .get("mcp-session-id")
            .and_then(|value| value.to_str().ok())
            .map(str::to_string);
        let body = response.text().map_err(|error| crate::auxmodel::friendly(&error))?;
        Ok((body, session))
    }

    fn notify(&mut self, method: &str, params: Value) -> Result<(), String> {
        let frame = json!({ "jsonrpc": "2.0", "method": method, "params": params });
        self.post(&frame).map(|_| ())
    }

    fn request(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next_id;
        self.next_id += 1;
        let frame = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        let (body, session) = self.post(&frame)?;
        if session.is_some() {
            self.session = session;
        }
        let value = parse_http_body(&body, id)?;
        if let Some(error) = value.get("error") {
            let message = error.get("message").and_then(|v| v.as_str()).unwrap_or("MCP error");
            return Err(format!("{method} failed: {message}"));
        }
        Ok(value.get("result").cloned().unwrap_or(Value::Null))
    }
}

/// 响应体要么是一整个 JSON，要么是 SSE（每行 data: {json}）：挑 id 对上的那条
pub fn parse_http_body(body: &str, id: u64) -> Result<Value, String> {
    let trimmed = body.trim_start();
    if trimmed.starts_with('{') {
        return serde_json::from_str(trimmed).map_err(|error| format!("bad response: {error}"));
    }
    for line in body.lines() {
        let Some(data) = line.trim().strip_prefix("data:") else {
            continue;
        };
        let Ok(value) = serde_json::from_str::<Value>(data.trim()) else {
            continue;
        };
        if value.get("id").and_then(|v| v.as_u64()) == Some(id) {
            return Ok(value);
        }
    }
    Err("no matching response in the SSE stream".to_string())
}

fn tools_of(server: &ServerConfig) -> Result<Vec<Value>, String> {
    let response = if !server.url.trim().is_empty() {
        HttpClient::connect(server)?.request("tools/list", json!({}))?
    } else {
        Client::start(server)?.request("tools/list", json!({}))?
    };
    let tools = response
        .get("tools")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    Ok(tools)
}

/// 调一个工具，把 result.content 折成文本
pub fn call_tool(session_dir: &Path, server: &str, tool: &str, arguments: &Value) -> Result<String, String> {
    let servers = load_config(session_dir);
    let config = servers
        .iter()
        .find(|item| item.name == server)
        .ok_or_else(|| format!("mcp.json 里没有 server：{server}"))?;
    let response = if !config.url.trim().is_empty() {
        HttpClient::connect(config)?
            .request("tools/call", json!({ "name": tool, "arguments": arguments }))?
    } else {
        Client::start(config)?
            .request("tools/call", json!({ "name": tool, "arguments": arguments }))?
    };
    if response.get("isError").and_then(|v| v.as_bool()) == Some(true) {
        return Err(content_text(&response).unwrap_or_else(|| "工具报错（没有说明）".to_string()));
    }
    Ok(content_text(&response).unwrap_or_else(|| "（工具没有返回内容）".to_string()))
}

/// 把 MCP 的 content 数组折成纯文本
pub fn content_text(response: &Value) -> Option<String> {
    let items = response.get("content")?.as_array()?;
    let mut parts = Vec::new();
    for item in items {
        match item.get("type").and_then(|v| v.as_str()) {
            Some("text") => parts.push(item.get("text").and_then(|v| v.as_str()).unwrap_or("").to_string()),
            Some(other) => parts.push(format!("[{other} 内容]")),
            None => {}
        }
    }
    Some(parts.join("\n"))
}


// ---- 设置面板用：工具清单的后台缓存（起进程要几百毫秒，不能在绘制线程等） ----

static TOOLS_TEXT: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
static TOOLS_BUSY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn cached_tools() -> Option<String> {
    TOOLS_TEXT.lock().ok()?.clone()
}

/// 后台跑一次「连所有 server 列工具」，结果写进缓存
pub fn refresh_tools_async(session_dir: PathBuf) {
    use std::sync::atomic::Ordering;
    if TOOLS_BUSY.swap(true, Ordering::SeqCst) {
        return;
    }
    if let Ok(mut slot) = TOOLS_TEXT.lock() {
        *slot = None;
    }
    let spawned = std::thread::Builder::new().name("rpiforge-mcp-tools".into()).spawn(move || {
        let text = match list_tools(&session_dir) {
            Ok(text) => text,
            Err(error) => format!("列工具失败：{error}"),
        };
        if let Ok(mut slot) = TOOLS_TEXT.lock() {
            *slot = Some(text);
        }
        TOOLS_BUSY.store(false, Ordering::SeqCst);
    });
    if spawned.is_err() {
        TOOLS_BUSY.store(false, Ordering::SeqCst);
    }
}

/// 一行 JSON-RPC 的 stdio 客户端。每次调用独立进程，用完就退。
///
/// 读端由一条常驻读线程喂进 channel（child 一被杀，read_line 返回 0，线程自己退出），
/// 这样「等一下条响应」永远能带超时，不会把调用方挂死。
struct Client {
    child: Child,
    lines: mpsc::Receiver<String>,
    next_id: u64,
}

impl Client {
    fn start(server: &ServerConfig) -> Result<Self, String> {
        let mut command = Command::new(&server.command);
        command
            .args(&server.args)
            .envs(server.env.iter().map(|(key, value)| (key.clone(), value.clone())))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000);
        }
        let mut child = command.spawn().map_err(|error| format!("起不来 {}：{error}", server.command))?;
        let stdout = child.stdout.take().ok_or_else(|| "拿不到 stdout".to_string())?;
        let (tx, lines) = mpsc::channel::<String>();
        std::thread::Builder::new()
            .name("rpiforge-mcp-reader".into())
            .spawn(move || {
                let mut reader = BufReader::new(stdout);
                let mut buffer = String::new();
                loop {
                    buffer.clear();
                    match reader.read_line(&mut buffer) {
                        Ok(0) | Err(_) => return,
                        Ok(_) => {
                            if tx.send(buffer.clone()).is_err() {
                                return;
                            }
                        }
                    }
                }
            })
            .map_err(|error| format!("读线程起不来：{error}"))?;
        let mut client = Client { child, lines, next_id: 1 };
        client.request(
            "initialize",
            json!({
                "protocolVersion": "2024-11-05",
                "capabilities": {},
                "clientInfo": { "name": "rpiforge-shell", "version": "0.1.0" }
            }),
        )?;
        client.notify("notifications/initialized", json!({}))?;
        Ok(client)
    }

    fn write_line(&mut self, frame: &Value) -> Result<(), String> {
        let stdin = self.child.stdin.as_mut().ok_or_else(|| "拿不到 stdin".to_string())?;
        let mut line = serde_json::to_string(frame).map_err(|error| error.to_string())?;
        line.push('\n');
        stdin.write_all(line.as_bytes()).map_err(|error| format!("写给 server 失败：{error}"))?;
        stdin.flush().map_err(|error| error.to_string())
    }

    fn notify(&mut self, method: &str, params: Value) -> Result<(), String> {
        self.write_line(&json!({ "jsonrpc": "2.0", "method": method, "params": params }))
    }

    fn request(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next_id;
        self.next_id += 1;
        self.write_line(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }))?;
        let deadline = std::time::Instant::now() + TIMEOUT;
        loop {
            let wait = deadline.saturating_duration_since(std::time::Instant::now());
            if wait.is_zero() {
                return Err(format!("{method} 超时（{TIMEOUT:?}）"));
            }
            let Ok(line) = self.lines.recv_timeout(wait) else {
                return Err(format!("{method} 超时（{TIMEOUT:?}）"));
            };
            let Ok(value) = serde_json::from_str::<Value>(line.trim()) else {
                continue;
            };
            // 只认自己这个 id 的响应；通知（没有 id）跳过
            if value.get("id").and_then(|v| v.as_u64()) != Some(id) {
                continue;
            }
            if let Some(error) = value.get("error") {
                let message = error.get("message").and_then(|v| v.as_str()).unwrap_or("MCP 报错");
                return Err(format!("{method} 失败：{message}"));
            }
            return value
                .get("result")
                .cloned()
                .ok_or_else(|| format!("{method} 没有 result"));
        }
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 解析配置容忍缺字段() {
        let value = json!({
            "servers": {
                "fs": { "command": "npx", "args": ["-y", "@mcp/server-fs"], "env": { "ROOT": "/tmp" } },
                "bad": { "command": "  " },
                "nocommand": { "args": [] }
            }
        });
        let list = parse_config(&value);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].name, "fs");
        assert_eq!(list[0].args.len(), 2);
        assert_eq!(list[0].env, vec![("ROOT".to_string(), "/tmp".to_string())]);
        assert!(parse_config(&json!({})).is_empty());
    }

    #[test]
    fn 配置支持_http_端点() {
        let value = json!({ "servers": { "remote": { "url": "http://127.0.0.1:7801/mcp" } } });
        let list = parse_config(&value);
        assert_eq!(list.len(), 1);
        assert!(list[0].url.ends_with("/mcp"));
        assert!(list[0].command.is_empty());
    }

    #[test]
    fn http_回包支持_json_与_sse() {
        let plain = "{\"jsonrpc\":\"2.0\",\"id\":7,\"result\":{\"tools\":[{\"name\":\"a\"}]}}";
        let value = parse_http_body(plain, 7).unwrap();
        assert_eq!(value["result"]["tools"][0]["name"], "a");
        let sse = "event: message\ndata: {\"jsonrpc\":\"2.0\",\"id\":8,\"result\":{\"ok\":true}}\n\n";
        let value = parse_http_body(sse, 8).unwrap();
        assert_eq!(value["result"]["ok"], true);
        assert!(parse_http_body(sse, 9).is_err());
    }

    #[test]
    fn content_折成文本() {
        let response = json!({ "content": [{ "type": "text", "text": "第一行" }, { "type": "text", "text": "第二行" }] });
        assert_eq!(content_text(&response).as_deref(), Some("第一行\n第二行"));
        let image = json!({ "content": [{ "type": "image", "data": "..." }] });
        assert_eq!(content_text(&image).as_deref(), Some("[image 内容]"));
        assert!(content_text(&json!({})).is_none());
    }

    #[test]
    fn 工具名能认出来() {
        assert!(handles(TOOL_SERVERS) && handles(TOOL_CALL));
        assert!(!handles("desktop_notify"));
    }

    #[test]
    fn 没有配置时说明去哪配() {
        let dir = std::env::temp_dir().join(format!("rpiforge-mcp-empty-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let text = list_tools(&dir).unwrap();
        assert!(text.contains("mcp.json"), "{text}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 真起一个_stdio_server_列工具并调用() {
        // 用 python 写一个最小 MCP server（按行 JSON-RPC），验证 握手 → tools/list → tools/call
        let dir = std::env::temp_dir().join(format!("rpiforge-mcp-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("server.py");
        let body = r#"import json, sys
for line in sys.stdin:
    line = line.strip()
    if not line:
        continue
    msg = json.loads(line)
    method = msg.get("method")
    mid = msg.get("id")
    if method == "initialize":
        print(json.dumps({"jsonrpc":"2.0","id":mid,"result":{"protocolVersion":"2024-11-05","capabilities":{"tools":{}},"serverInfo":{"name":"fake","version":"1"}}}), flush=True)
    elif method == "notifications/initialized":
        continue
    elif method == "tools/list":
        print(json.dumps({"jsonrpc":"2.0","id":mid,"result":{"tools":[{"name":"echo","description":"回显","inputSchema":{"type":"object"}}]}}), flush=True)
    elif method == "tools/call":
        text = msg.get("params",{}).get("arguments",{}).get("text","")
        print(json.dumps({"jsonrpc":"2.0","id":mid,"result":{"content":[{"type":"text","text":"echo:"+text}]}}), flush=True)
    else:
        print(json.dumps({"jsonrpc":"2.0","id":mid,"error":{"code":-32601,"message":"nope"}}), flush=True)
"#;
        std::fs::write(&script, body).unwrap();
        let config = json!({ "servers": { "fake": { "command": "python", "args": [script.display().to_string()] } } });
        std::fs::write(config_path(&dir), config.to_string()).unwrap();

        let listed = list_tools(&dir).unwrap();
        assert!(listed.contains("echo"), "{listed}");
        let text = call_tool(&dir, "fake", "echo", &json!({ "text": "hi" })).unwrap();
        assert_eq!(text, "echo:hi");
        let missing = call_tool(&dir, "nope", "echo", &json!({})).unwrap_err();
        assert!(missing.contains("mcp.json"), "{missing}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
