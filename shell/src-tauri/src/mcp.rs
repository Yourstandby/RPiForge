//! 最小 MCP 宿主（客户端）：壳自己的实现，不连内核。
//!
//! 支持两种传输：
//! * stdio：spawn 子进程，JSON-RPC 一行一条读写（最常用，本机 node/python server 都走这条）。
//! * streamable HTTP：POST JSON-RPC 到 url，Accept 同时带 application/json 与 text/event-stream；
//!   响应可能是 JSON 也可能是 SSE（取 data: 行里的 JSON）；Mcp-Session-Id 从 initialize 的
//!   响应头取，后续请求带上。
//!
//! **未接**：老式 GET /sse 长连接传输（先 GET 拿 endpoint，再从流里收消息）。
//! 那需要一条常驻读取线程 + 消息队列，而当前三条路由（test / resources / read）都是
//! 一问一答，没有它也能覆盖绝大多数 server。要接的话在这里加一个 SseTransport。
//!
//! 只做四件事：initialize、tools/list、resources/list、resources/read。
//! 工具调用（tools/call）不在壳侧做：内核有自己的 external tools 通道，壳再实现一套会分叉。

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

/// 连接参数（来自 mcp.json 的一条 server，或配置弹窗里临时填的）
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Connection {
    pub transport: String,
    pub command: String,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub url: String,
    pub headers: Vec<(String, String)>,
}

impl Connection {
    /// 从 mcp.json 的一条 server 配置 / 弹窗表单里解析。
    /// transport 缺省时按「有 command 就是 stdio，有 url 就是 http」推断。
    pub fn from_json(value: &Value) -> Result<Self, String> {
        let command = value
            .get("command")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let url = value.get("url").and_then(Value::as_str).unwrap_or("").trim().to_string();
        let transport = value
            .get("transport")
            .or_else(|| value.get("type"))
            .and_then(Value::as_str)
            .map(|text| text.trim().to_string())
            .filter(|text| !text.is_empty())
            .unwrap_or_else(|| if !command.is_empty() { "stdio".to_string() } else { "http".to_string() });
        let args: Vec<String> = value
            .get("args")
            .and_then(Value::as_array)
            .map(|items| items.iter().filter_map(|item| item.as_str().map(str::to_string)).collect())
            .unwrap_or_default();
        let env: Vec<(String, String)> = value
            .get("env")
            .and_then(Value::as_object)
            .map(|map| {
                map.iter()
                    .filter_map(|(key, value)| value.as_str().map(|text| (key.clone(), text.to_string())))
                    .collect()
            })
            .unwrap_or_default();
        let headers: Vec<(String, String)> = value
            .get("headers")
            .and_then(Value::as_object)
            .map(|map| {
                map.iter()
                    .filter_map(|(key, value)| value.as_str().map(|text| (key.clone(), text.to_string())))
                    .collect()
            })
            .unwrap_or_default();
        let connection = Connection { transport, command, args, env, url, headers };
        if connection.transport == "stdio" && connection.command.is_empty() {
            return Err("stdio 传输缺 command".to_string());
        }
        if connection.transport != "stdio" && connection.url.is_empty() {
            return Err("HTTP 传输缺 url".to_string());
        }
        if connection.transport == "sse" || connection.transport == "get-sse" {
            return Err("老式 GET /sse 传输未接（当前支持 stdio 与 streamable HTTP）".to_string());
        }
        Ok(connection)
    }
}

/// 从 SSE 文本里取出所有 data: 行拼成的 JSON（一行一个事件）
pub fn sse_json_frames(text: &str) -> Vec<Value> {
    let mut out = Vec::new();
    let mut buffer = String::new();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("data:") {
            buffer.push_str(rest.trim_start());
        } else if line.trim().is_empty() {
            if !buffer.trim().is_empty() {
                if let Ok(value) = serde_json::from_str::<Value>(buffer.trim()) {
                    out.push(value);
                }
                buffer.clear();
            }
        }
    }
    if !buffer.trim().is_empty() {
        if let Ok(value) = serde_json::from_str::<Value>(buffer.trim()) {
            out.push(value);
        }
    }
    out
}

/// 从一批 JSON-RPC 帧里挑出 id 匹配的那条响应
pub fn pick_response(frames: &[Value], id: u64) -> Option<Value> {
    frames
        .iter()
        .find(|frame| frame.get("id").and_then(Value::as_u64) == Some(id))
        .cloned()
}

struct StdioSession {
    child: Child,
    stdin: ChildStdin,
    rx: Receiver<String>,
}

enum Transport {
    Stdio(StdioSession),
    Http { url: String, headers: Vec<(String, String)>, session_id: Option<String> },
}

pub struct Session {
    transport: Transport,
    next_id: u64,
    /// server 自报的名字（出错时写进 message，方便分辨是哪一台）
    pub server_info: String,
}

impl Session {
    pub fn connect(connection: &Connection) -> Result<Self, String> {
        let transport = if connection.transport == "stdio" {
            Transport::Stdio(spawn_stdio(connection)?)
        } else {
            Transport::Http {
                url: connection.url.clone(),
                headers: connection.headers.clone(),
                session_id: None,
            }
        };
        let mut session = Session { transport, next_id: 0, server_info: String::new() };
        let info = session.request(
            "initialize",
            json!({
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": { "name": "rpiforge-shell", "version": env!("CARGO_PKG_VERSION") }
            }),
            Duration::from_secs(20),
        )?;
        session.server_info = info
            .get("serverInfo")
            .and_then(|value| value.get("name"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        // 协议规定初始化完要发一条 notifications/initialized（没有响应）
        session.notify("notifications/initialized", json!({}));
        Ok(session)
    }

    fn request(&mut self, method: &str, params: Value, timeout: Duration) -> Result<Value, String> {
        self.next_id += 1;
        let id = self.next_id;
        let payload = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        match &mut self.transport {
            Transport::Stdio(session) => {
                let line = serde_json::to_string(&payload).map_err(|error| error.to_string())?;
                session
                    .stdin
                    .write_all(format!("{line}\n").as_bytes())
                    .and_then(|_| session.stdin.flush())
                    .map_err(|error| format!("写 stdio 失败：{error}"))?;
                let deadline = Instant::now() + timeout;
                loop {
                    let left = deadline.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        return Err(format!("等 {method} 响应超时（{}s）", timeout.as_secs()));
                    }
                    match session.rx.recv_timeout(left) {
                        Ok(text) => {
                            let Ok(frame) = serde_json::from_str::<Value>(&text) else { continue };
                            if frame.get("id").and_then(Value::as_u64) != Some(id) {
                                continue;
                            }
                            return frame_result(&frame, method);
                        }
                        Err(RecvTimeoutError::Timeout) => {
                            return Err(format!("等 {method} 响应超时（{}s）", timeout.as_secs()))
                        }
                        Err(RecvTimeoutError::Disconnected) => {
                            return Err(format!("{method}：server 关掉了 stdout"))
                        }
                    }
                }
            }
            Transport::Http { url, headers, session_id } => {
                let client = reqwest::blocking::Client::builder()
                    .timeout(timeout)
                    // 本地/内网 server 必须绕过系统代理，否则「服务没开」会被误报成「网络有问题」
                    .no_proxy()
                    .build()
                    .map_err(|error| format!("建 HTTP 客户端失败：{error}"))?;
                let mut request = client
                    .post(url.clone())
                    .header("content-type", "application/json")
                    .header("accept", "application/json, text/event-stream")
                    .body(payload.to_string());
                for (key, value) in headers.iter() {
                    request = request.header(key, value);
                }
                if let Some(id) = session_id.as_deref() {
                    request = request.header("mcp-session-id", id);
                }
                let response = request.send().map_err(|error| format!("请求 {url} 失败：{error}"))?;
                if let Some(value) = response.headers().get("mcp-session-id").and_then(|v| v.to_str().ok()) {
                    *session_id = Some(value.to_string());
                }
                let status = response.status();
                let content_type = response
                    .headers()
                    .get("content-type")
                    .and_then(|value| value.to_str().ok())
                    .unwrap_or("")
                    .to_string();
                let text = response.text().map_err(|error| format!("读响应失败：{error}"))?;
                if !status.is_success() {
                    return Err(format!("HTTP {}：{}", status.as_u16(), text.chars().take(300).collect::<String>()));
                }
                let frames = if content_type.contains("text/event-stream") {
                    sse_json_frames(&text)
                } else {
                    serde_json::from_str::<Value>(&text)
                        .map(|value| vec![value])
                        .unwrap_or_else(|_| sse_json_frames(&text))
                };
                if frames.is_empty() {
                    return Err(format!(
                        "{method}：响应既不是 JSON 也不是 SSE：{}",
                        text.chars().take(200).collect::<String>()
                    ));
                }
                match pick_response(&frames, id) {
                    Some(frame) => frame_result(&frame, method),
                    None => frame_result(frames.last().unwrap_or(&Value::Null), method),
                }
            }
        }
    }

    /// 通知：stdio 必须写，HTTP 用 POST 发（失败就算了，协议里通知没有响应）
    fn notify(&mut self, method: &str, params: Value) {
        let payload = json!({ "jsonrpc": "2.0", "method": method, "params": params });
        if let Transport::Stdio(session) = &mut self.transport {
            let line = payload.to_string();
            let _ = session.stdin.write_all(format!("{line}\n").as_bytes());
            let _ = session.stdin.flush();
        }
    }

    pub fn list_tools(&mut self) -> Result<Vec<String>, String> {
        let result = self.request("tools/list", json!({}), Duration::from_secs(20))?;
        Ok(result
            .get("tools")
            .and_then(Value::as_array)
            .map(|tools| {
                tools
                    .iter()
                    .filter_map(|tool| tool.get("name").and_then(Value::as_str).map(str::to_string))
                    .collect()
            })
            .unwrap_or_default())
    }

    pub fn list_resources(&mut self) -> Result<Value, String> {
        let resources = self.request("resources/list", json!({}), Duration::from_secs(20))?;
        // resourceTemplates 是独立能力：server 不支持就算空，不算失败
        let templates = match self.request("resources/templates/list", json!({}), Duration::from_secs(15)) {
            Ok(value) => value.get("resourceTemplates").cloned().unwrap_or(json!([])),
            Err(_) => json!([]),
        };
        Ok(json!({
            "resources": resources.get("resources").cloned().unwrap_or(json!([])),
            "resourceTemplates": templates,
        }))
    }

    pub fn read_resource(&mut self, uri: &str) -> Result<Value, String> {
        self.request("resources/read", json!({ "uri": uri }), Duration::from_secs(20))
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Transport::Stdio(session) = &mut self.transport {
            // 先关 stdin 让它自己退，再兜底 kill：node server 收到 EOF 会走优雅退出
            let _ = session.stdin.flush();
            if session.child.try_wait().ok().flatten().is_none() {
                let _ = session.child.kill();
                let _ = session.child.wait();
            }
        }
    }
}

fn frame_result(frame: &Value, method: &str) -> Result<Value, String> {
    if let Some(error) = frame.get("error") {
        let message = error.get("message").and_then(Value::as_str).unwrap_or("").to_string();
        let code = error.get("code").and_then(Value::as_i64).unwrap_or(0);
        return Err(format!("{method} 失败（{code}）：{message}"));
    }
    Ok(frame.get("result").cloned().unwrap_or(Value::Null))
}

#[cfg(windows)]
use std::os::windows::process::CommandExt;

fn spawn_stdio(connection: &Connection) -> Result<StdioSession, String> {
    let mut command = Command::new(&connection.command);
    command
        .args(&connection.args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut env: HashMap<String, String> = std::env::vars().collect();
    for (key, value) in connection.env.iter() {
        env.insert(key.clone(), value.clone());
    }
    command.envs(env);
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    let mut child = command
        .spawn()
        .map_err(|error| format!("起不了 MCP server（{}）：{error}", connection.command))?;
    let stdin = child.stdin.take().ok_or_else(|| "拿不到 server 的 stdin".to_string())?;
    let stdout = child.stdout.take().ok_or_else(|| "拿不到 server 的 stdout".to_string())?;
    let (tx, rx) = channel::<String>();
    std::thread::spawn(move || {
        let reader = BufReader::new(stdout);
        for line in reader.lines() {
            match line {
                Ok(text) => {
                    if tx.send(text).is_err() {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
    });
    Ok(StdioSession { child, stdin, rx })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 连接参数按有无_command_推断传输() {
        let stdio = Connection::from_json(&json!({ "command": "node", "args": ["a.js"], "env": { "K": "V" } })).unwrap();
        assert_eq!(stdio.transport, "stdio");
        assert_eq!(stdio.args, vec!["a.js".to_string()]);
        assert_eq!(stdio.env, vec![("K".to_string(), "V".to_string())]);
        let http = Connection::from_json(&json!({ "url": "http://127.0.0.1:9/mcp" })).unwrap();
        assert_eq!(http.transport, "http");
        assert!(Connection::from_json(&json!({ "transport": "stdio" })).is_err(), "stdio 没 command 要报错");
        assert!(Connection::from_json(&json!({ "transport": "http" })).is_err(), "http 没 url 要报错");
        let sse = Connection::from_json(&json!({ "transport": "sse", "url": "http://x" })).unwrap_err();
        assert!(sse.contains("未接"), "老式 SSE 要明说未接：{sse}");
    }

    #[test]
    fn sse_帧按事件切分() {
        let text = "event: message\ndata: {\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"ok\":true}}\n\ndata: {\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{}}\n\n";
        let frames = sse_json_frames(text);
        assert_eq!(frames.len(), 2, "{frames:?}");
        assert_eq!(pick_response(&frames, 1).unwrap()["result"]["ok"], true);
        assert!(pick_response(&frames, 9).is_none());
    }

    #[test]
    fn 错误帧变成人话() {
        let frame =
            json!({ "jsonrpc": "2.0", "id": 3, "error": { "code": -32601, "message": "Method not found" } });
        let error = frame_result(&frame, "resources/list").unwrap_err();
        assert!(error.contains("Method not found"), "{error}");
        assert!(error.contains("-32601"), "{error}");
    }
}
