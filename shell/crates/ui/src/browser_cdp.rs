//! 浏览器交互（壳侧，CDP）：起一个 headless Edge/Chrome，用 DevTools 协议点它。
//!
//! 为什么自己写：egui 里没有 webview，也没有浏览器驱动依赖；而 CDP 只需要
//! 「HTTP 拿 ws 地址 + WebSocket 帧 + JSON-RPC」这三样，全都能手写，不必引一整个自动化框架。
//!
//! 接口（给内核的外部工具）：
//!   browser_navigate { url }  打开/跳转当前页面，返回最终 url + 标题
//!   browser_eval    { expression }  在页面里执行 JS，返回结果（点击/输入/读 DOM 都靠它）
//!
//! 进程生命周期：第一次调用时拉起浏览器（独立临时 profile），之后复用；进程退出时浏览器一起收。
//! 只支持本机 http(s) 目标，不做多标签、不做下载——够「点一下看看」就停。

use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const TOOL_NAVIGATE: &str = "browser_navigate";
pub const TOOL_EVAL: &str = "browser_eval";
pub const TOOL_NEW_PAGE: &str = "browser_new_page";
pub const TOOL_PAGES: &str = "browser_pages";
pub const TOOL_USE_PAGE: &str = "browser_use_page";
pub const TOOL_UPLOAD: &str = "browser_upload";
pub const TOOL_DOWNLOADS: &str = "browser_downloads";

pub fn definitions() -> Value {
    json!([
        {
            "name": TOOL_NAVIGATE,
            "description": "在本机 headless 浏览器里打开或跳转到一个 http(s) 地址，返回最终 URL 与页面标题。",
            "inputSchema": {
                "type": "object",
                "properties": { "url": { "type": "string" } },
                "required": ["url"],
                "additionalProperties": false
            }
        },
        {
            "name": TOOL_NEW_PAGE,
            "description": "在本机 headless 浏览器里新开一个页面并切过去（多页面并行）。",
            "inputSchema": {
                "type": "object",
                "properties": { "url": { "type": "string" } },
                "required": ["url"],
                "additionalProperties": false
            }
        },
        {
            "name": TOOL_PAGES,
            "description": "列出当前打开的所有页面（序号 + URL + 标题），配合 browser_use_page 切换。",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
        },
        {
            "name": TOOL_USE_PAGE,
            "description": "切换到某个已打开的页面（序号来自 browser_pages）。",
            "inputSchema": {
                "type": "object",
                "properties": { "index": { "type": "integer" } },
                "required": ["index"],
                "additionalProperties": false
            }
        },
        {
            "name": TOOL_UPLOAD,
            "description": "给页面里的 file input 设置本地文件（真上传）。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "selector": { "type": "string", "description": "input[type=file] 的 CSS 选择器" },
                    "path": { "type": "string", "description": "本地文件绝对路径" }
                },
                "required": ["selector", "path"],
                "additionalProperties": false
            }
        },
        {
            "name": TOOL_DOWNLOADS,
            "description": "列出本会话里 headless 浏览器下载的文件（壳会把下载行为指到临时目录）。",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
        },
        {
            "name": TOOL_EVAL,
            "description": "在当前页面里执行一段 JavaScript 并返回结果（点击、填表单、读文本都靠它）。",
            "inputSchema": {
                "type": "object",
                "properties": { "expression": { "type": "string" } },
                "required": ["expression"],
                "additionalProperties": false
            }
        }
    ])
}

pub fn handles(name: &str) -> bool {
    matches!(
        name,
        TOOL_NAVIGATE
            | TOOL_EVAL
            | TOOL_NEW_PAGE
            | TOOL_PAGES
            | TOOL_USE_PAGE
            | TOOL_UPLOAD
            | TOOL_DOWNLOADS
    )
}

pub fn execute(name: &str, arguments: &Value) -> Result<String, String> {
    match name {
        TOOL_NAVIGATE => {
            let url = arguments.get("url").and_then(|v| v.as_str()).unwrap_or_default().trim();
            if !(url.starts_with("http://") || url.starts_with("https://")) {
                return Err("只支持 http(s) 链接".to_string());
            }
            navigate(url)
        }
        TOOL_EVAL => {
            let expression = arguments
                .get("expression")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .trim();
            if expression.is_empty() {
                return Err("browser_eval 需要 expression".to_string());
            }
            evaluate(expression)
        }
        TOOL_NEW_PAGE => {
            let url = arguments.get("url").and_then(|v| v.as_str()).unwrap_or_default().trim();
            if !(url.starts_with("http://") || url.starts_with("https://") || url == "about:blank") {
                return Err("只支持 http(s) 链接".to_string());
            }
            new_page(url)
        }
        TOOL_PAGES => list_pages(),
        TOOL_USE_PAGE => {
            let index = arguments.get("index").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
            use_page(index)
        }
        TOOL_UPLOAD => {
            let selector = arguments.get("selector").and_then(|v| v.as_str()).unwrap_or_default().trim();
            let path = arguments.get("path").and_then(|v| v.as_str()).unwrap_or_default().trim();
            if selector.is_empty() || path.is_empty() {
                return Err("browser_upload 需要 selector 与 path".to_string());
            }
            upload(selector, path)
        }
        TOOL_DOWNLOADS => list_downloads(),
        other => Err(format!("unrecognized browser tool: {other}")),
    }
}

pub fn reply_for(request: &Value) -> Value {
    let request_id = request
        .get("requestId")
        .or_else(|| request.get("id"))
        .cloned()
        .unwrap_or(Value::Null);
    let name = request.get("name").and_then(|v| v.as_str()).unwrap_or("");
    let arguments = request.get("arguments").cloned().unwrap_or_else(|| json!({}));
    match execute(name, &arguments) {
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

// ---- 浏览器进程 + CDP ----

static BROWSER: Mutex<Option<Cdp>> = Mutex::new(None);

/// 找一个本机浏览器（Edge 优先，Windows 自带）
pub fn find_browser() -> Option<std::path::PathBuf> {
    let mut candidates: Vec<std::path::PathBuf> = Vec::new();
    for key in ["ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"] {
        if let Some(root) = std::env::var_os(key) {
            let root = std::path::PathBuf::from(root);
            candidates.push(root.join("Microsoft").join("Edge").join("Application").join("msedge.exe"));
            candidates.push(root.join("Google").join("Chrome").join("Application").join("chrome.exe"));
        }
    }
    candidates.into_iter().find(|path| path.is_file())
}

pub fn navigate(url: &str) -> Result<String, String> {
    with_browser(|cdp| {
        let session = cdp.ensure_page(url)?;
        // 等一会儿让页面真的加载（headless 下没有 load 事件也照样能 eval）
        std::thread::sleep(Duration::from_millis(600));
        let title = cdp.evaluate_in(&session, "document.title").unwrap_or_default();
        let href = cdp.evaluate_in(&session, "location.href").unwrap_or_else(|_| url.to_string());
        Ok(format!("已打开：{href}\n标题：{title}"))
    })
}

pub fn new_page(url: &str) -> Result<String, String> {
    with_browser(|cdp| {
        let session = cdp.new_page(url)?;
        std::thread::sleep(Duration::from_millis(600));
        let title = cdp.evaluate_in(&session, "document.title").unwrap_or_default();
        Ok(format!("新页面 #{} · {url} · {title}", cdp.pages.len() - 1))
    })
}

pub fn list_pages() -> Result<String, String> {
    with_browser(|cdp| {
        if cdp.pages.is_empty() {
            return Ok("还没有打开任何页面".to_string());
        }
        let mut out = Vec::new();
        for (index, (session, url)) in cdp.pages.clone().iter().enumerate() {
            let title = cdp.evaluate_in(session, "document.title").unwrap_or_default();
            let mark = if index == cdp.current { "*" } else { " " };
            out.push(format!("{mark} #{index} · {url} · {title}"));
        }
        Ok(out.join("
"))
    })
}

pub fn use_page(index: usize) -> Result<String, String> {
    with_browser(|cdp| {
        if index >= cdp.pages.len() {
            return Err(format!("没有第 {index} 个页面"));
        }
        cdp.current = index;
        let (session, url) = cdp.pages[index].clone();
        let title = cdp.evaluate_in(&session, "document.title").unwrap_or_default();
        Ok(format!("切到页面 #{index} · {url} · {title}"))
    })
}

/// 给 file input 设置本地文件（真上传）：DOM.getDocument → querySelector → setFileInputFiles
pub fn upload(selector: &str, path: &str) -> Result<String, String> {
    if !std::path::Path::new(path).is_file() {
        return Err(format!("{path} 不是文件"));
    }
    with_browser(|cdp| {
        let session = cdp.ensure_page("about:blank")?;
        let _ = cdp.call("DOM.enable", json!({}), Some(session.clone()));
        let document = cdp.call("DOM.getDocument", json!({ "depth": -1 }), Some(session.clone()))?;
        let root = document
            .get("root")
            .and_then(|root| root.get("nodeId"))
            .and_then(|v| v.as_u64())
            .ok_or_else(|| "拿不到文档根节点".to_string())?;
        let found = cdp.call(
            "DOM.querySelector",
            json!({ "nodeId": root, "selector": selector }),
            Some(session.clone()),
        )?;
        let node = found
            .get("nodeId")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        if node == 0 {
            return Err(format!("页面上找不到 {selector}"));
        }
        cdp.call(
            "DOM.setFileInputFiles",
            json!({ "files": [path], "nodeId": node }),
            Some(session),
        )?;
        Ok(format!("已把 {path} 设置到 {selector}"))
    })
}

pub fn list_downloads() -> Result<String, String> {
    let dir = std::env::temp_dir().join("rpiforge-downloads");
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Ok("还没有下载（下载目录还没建）".to_string());
    };
    let mut names: Vec<String> = entries
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().to_string())
        .collect();
    names.sort();
    if names.is_empty() {
        return Ok(format!("还没有下载（目录 {}）", dir.display()));
    }
    Ok(names.join("
"))
}

pub fn evaluate(expression: &str) -> Result<String, String> {
    with_browser(|cdp| {
        let session = cdp.ensure_page("about:blank")?;
        let value = cdp.evaluate_in(&session, expression)?;
        Ok(if value.is_empty() { "（无返回值）".to_string() } else { value })
    })
}

/// 关掉浏览器（给设置里的「关闭」按钮 / 测试收尾用）
pub fn shutdown() {
    if let Ok(mut slot) = BROWSER.lock() {
        *slot = None;
    }
}

fn with_browser<T>(f: impl FnOnce(&mut Cdp) -> Result<T, String>) -> Result<T, String> {
    let mut slot = BROWSER.lock().map_err(|_| "浏览器状态锁坏了".to_string())?;
    if slot.is_none() {
        *slot = Some(Cdp::launch()?);
    }
    let cdp = slot.as_mut().expect("刚放进去的");
    match f(cdp) {
        Ok(value) => Ok(value),
        Err(error) => {
            // 连不上 / 页面没了：下一轮重开，别把坏状态留着
            *slot = None;
            Err(error)
        }
    }
}

struct Cdp {
    /// 自己拉起的浏览器（连外部已有的调试端口时为 None）
    child: Option<Child>,
    ws: Ws,
    next_id: u64,
    /// 打开的页面：(CDP sessionId, url)
    pages: Vec<(String, String)>,
    /// 当前页面下标
    current: usize,
    /// 下载目录（launch 时把 Browser.setDownloadBehavior 指到这里）
    downloads: std::path::PathBuf,
}

impl Cdp {
    /// 连一个已经开着的 DevTools 端口（RPI_BROWSER_PORT=9334 时用；调试与复用都靠它）
    fn attach(port: u16, child: Option<Child>) -> Result<Self, String> {
        let deadline = Instant::now() + Duration::from_secs(15);
        let mut ws_url = None;
        let mut last_response = String::new();
        while Instant::now() < deadline {
            match http_get(port, "/json/version") {
                Ok(text) => {
                    last_response = text.chars().take(200).collect();
                    if let Ok(value) = serde_json::from_str::<Value>(&text) {
                        if let Some(url) = value.get("webSocketDebuggerUrl").and_then(|v| v.as_str()) {
                            ws_url = Some(url.to_string());
                            break;
                        }
                    }
                }
                Err(error) => last_response = format!("连接失败：{error}"),
            }
            std::thread::sleep(Duration::from_millis(300));
        }
        let Some(ws_url) = ws_url else {
            return Err(format!("DevTools 端口 {port} 没起来（回包：{last_response}）"));
        };
        let ws = Ws::connect(&ws_url)?;
        let downloads = std::env::temp_dir().join("rpiforge-downloads");
        let _ = std::fs::create_dir_all(&downloads);
        Ok(Self { child, ws, next_id: 1, pages: Vec::new(), current: 0, downloads })
    }

    fn launch() -> Result<Self, String> {
        // 已经有一个带调试端口的浏览器：直接连，省一次启动（也方便调试）
        if let Ok(text) = std::env::var("RPI_BROWSER_PORT") {
            if let Ok(port) = text.trim().parse::<u16>() {
                return Self::attach(port, None);
            }
        }
        let browser = find_browser().ok_or_else(|| {
            "本机没找到 Edge / Chrome（看 %ProgramFiles%\\Microsoft\\Edge\\Application\\msedge.exe）".to_string()
        })?;
        let port = free_port().ok_or_else(|| "找不到空闲端口".to_string())?;
        // 每次一开都要一个**新的非默认** profile：Edge 拒绝在默认或复用的 profile 上开 DevTools
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_millis())
            .unwrap_or(0);
        let profile = std::env::temp_dir().join(format!("rpiforge-browser-{}-{stamp}", std::process::id()));
        let stderr_path = profile.with_extension("err.log");
        let mut command = Command::new(&browser);
        command
            .args([
                "--headless=new",
                "--disable-gpu",
                "--no-first-run",
                "--no-default-browser-check",
                "--disable-extensions",
                &format!("--remote-debugging-port={port}"),
                &format!("--user-data-dir={}", profile.display()),
                "about:blank",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(std::fs::File::create(&stderr_path).map(Stdio::from).unwrap_or_else(|_| Stdio::null()));
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000);
        }
        let mut child = command.spawn().map_err(|error| format!("起不来浏览器：{error}"))?;
        // 等 DevTools 端口就绪
        let deadline = Instant::now() + Duration::from_secs(15);
        let mut ws_url = None;
        let mut last_response = String::new();
        while Instant::now() < deadline {
            match http_get(port, "/json/version") {
                Ok(text) => {
                    last_response = text.chars().take(200).collect();
                    if let Ok(value) = serde_json::from_str::<Value>(&text) {
                        if let Some(url) = value.get("webSocketDebuggerUrl").and_then(|v| v.as_str()) {
                            ws_url = Some(url.to_string());
                            break;
                        }
                    }
                }
                Err(error) => last_response = format!("连接失败：{error}"),
            }
            std::thread::sleep(Duration::from_millis(300));
        }
        let ws_url = match ws_url {
            Some(url) => url,
            None => {
                let tail = std::fs::read_to_string(&stderr_path)
                    .map(|text| {
                        let lines: Vec<&str> = text.lines().filter(|line| !line.trim().is_empty()).collect();
                        lines.iter().rev().take(3).cloned().collect::<Vec<_>>().join(" / ")
                    })
                    .unwrap_or_default();
                let exited = child.try_wait().ok().flatten().map(|status| status.to_string());
                return Err(match exited {
                    Some(status) => format!("浏览器退出了（{status}）：{tail}"),
                    None => format!("浏览器 DevTools 端口没起来（port {port}，回包：{last_response}）：{tail}"),
                });
            }
        };
        let ws = Ws::connect(&ws_url)?;
        let downloads = std::env::temp_dir().join("rpiforge-downloads");
        let _ = std::fs::create_dir_all(&downloads);
        Ok(Self { child: Some(child), ws, next_id: 1, pages: Vec::new(), current: 0, downloads })
    }

    /// 确保有一个页面：没有就建一个 target 并 attach
    fn ensure_page(&mut self, url: &str) -> Result<String, String> {
        if let Some((page, _)) = self.pages.get(self.current).cloned() {
            if url != "about:blank" {
                let _ = self.call("Page.navigate", json!({ "url": url }), Some(page.clone()));
                if let Some(entry) = self.pages.get_mut(self.current) {
                    entry.1 = url.to_string();
                }
            }
            return Ok(page);
        }
        self.new_page(url)
    }

    /// 新开一个页面（并在它上面继续后续调用）
    fn new_page(&mut self, url: &str) -> Result<String, String> {
        let target = self.call("Target.createTarget", json!({ "url": url }), None)?;
        let target_id = target
            .get("targetId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "建页面失败（没有 targetId）".to_string())?
            .to_string();
        let attached = self.call(
            "Target.attachToTarget",
            json!({ "targetId": target_id, "flatten": true }),
            None,
        )?;
        let session = attached
            .get("sessionId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "attach 失败（没有 sessionId）".to_string())?
            .to_string();
        self.pages.push((session.clone(), url.to_string()));
        self.current = self.pages.len() - 1;
        // 下载行为：允许下载并指到临时目录（页面里点下载会落到这里）
        let downloads = self.downloads.display().to_string();
        let _ = self.call(
            "Browser.setDownloadBehavior",
            json!({ "behavior": "allow", "downloadPath": downloads, "eventsEnabled": false }),
            None,
        );
        Ok(session)
    }

    fn session(&self) -> Result<String, String> {
        self.pages
            .get(self.current)
            .map(|(session, _)| session.clone())
            .ok_or_else(|| "还没有打开任何页面（先 browser_navigate）".to_string())
    }

    fn evaluate_in(&mut self, session: &str, expression: &str) -> Result<String, String> {
        let result = self.call(
            "Runtime.evaluate",
            json!({
                "expression": expression,
                "awaitPromise": true,
                "returnByValue": true,
                "userGesture": true,
            }),
            Some(session.to_string()),
        )?;
        if let Some(details) = result.get("exceptionDetails") {
            let text = details
                .get("exception")
                .and_then(|v| v.get("description"))
                .and_then(|v| v.as_str())
                .or_else(|| details.get("text").and_then(|v| v.as_str()))
                .unwrap_or("脚本报错");
            return Err(format!("JS 报错：{text}"));
        }
        let value = result.get("result").cloned().unwrap_or(Value::Null);
        Ok(match value.get("value") {
            Some(Value::String(text)) => text.clone(),
            Some(other) => other.to_string(),
            None => value.get("description").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        })
    }

    fn call(&mut self, method: &str, params: Value, session: Option<String>) -> Result<Value, String> {
        let id = self.next_id;
        self.next_id += 1;
        let mut message = json!({ "id": id, "method": method, "params": params });
        if let Some(session) = session {
            message["sessionId"] = json!(session);
        }
        self.ws.send_text(&message.to_string())?;
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if Instant::now() > deadline {
                return Err(format!("{method} 超时"));
            }
            let text = self.ws.read_text()?;
            let Ok(value) = serde_json::from_str::<Value>(&text) else {
                continue;
            };
            if value.get("id").and_then(|v| v.as_u64()) != Some(id) {
                continue;
            }
            if let Some(error) = value.get("error") {
                let message = error.get("message").and_then(|v| v.as_str()).unwrap_or("CDP 报错");
                return Err(format!("{method} 失败：{message}"));
            }
            return Ok(value.get("result").cloned().unwrap_or(Value::Null));
        }
    }
}

impl Drop for Cdp {
    fn drop(&mut self) {
        if let Some(child) = &mut self.child {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn free_port() -> Option<u16> {
    std::net::TcpListener::bind("127.0.0.1:0").ok()?.local_addr().ok().map(|addr| addr.port())
}

/// 极简 HTTP GET（只用于 DevTools 的 /json/version）
fn http_get(port: u16, path: &str) -> Result<String, String> {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).map_err(|error| error.to_string())?;
    // 短读超时 + 自己攒数据：Chromium 的 DevTools 端点常带着 keep-alive，
    // 一直 read_to_string 会等成超时（WSAETIMEDOUT 10060），把「已经收到」当成失败。
    stream.set_read_timeout(Some(Duration::from_millis(800))).ok();
    let request = format!(
        "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(request.as_bytes()).map_err(|error| error.to_string())?;
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => {
                buffer.extend_from_slice(&chunk[..read]);
                if complete_http(&buffer) {
                    break;
                }
            }
            Err(_) => break,
        }
    }
    if buffer.is_empty() {
        return Err("没有回包".to_string());
    }
    let text = String::from_utf8_lossy(&buffer).to_string();
    Ok(text.split_once("\r\n\r\n").map(|(_, body)| body.to_string()).unwrap_or(text))
}

/// 头部有 Content-Length 且正文够长就算收完
fn complete_http(buffer: &[u8]) -> bool {
    let text = String::from_utf8_lossy(buffer);
    let Some((head, body)) = text.split_once("\r\n\r\n") else {
        return false;
    };
    let length = head
        .lines()
        .filter_map(|line| line.to_ascii_lowercase().strip_prefix("content-length:").map(str::to_string))
        .next()
        .and_then(|value| value.trim().parse::<usize>().ok());
    match length {
        Some(length) => body.len() >= length,
        None => false,
    }
}

// ---- WebSocket（RFC 6455 的最小实现：文本帧 + 掩码 + ping/pong） ----

struct Ws {
    stream: TcpStream,
    buffer: Vec<u8>,
}

impl Ws {
    fn connect(url: &str) -> Result<Self, String> {
        let rest = url
            .strip_prefix("ws://")
            .ok_or_else(|| format!("只支持 ws:// 的 DevTools 地址：{url}"))?;
        let authority = rest.split('/').next().unwrap_or("");
        let path = &rest[authority.len()..];
        let address = if let Some((host, port)) = authority.split_once(':') {
            format!("{host}:{port}")
        } else {
            format!("{authority}:80")
        };
        let mut stream = TcpStream::connect(&address).map_err(|error| format!("连不上 {address}：{error}"))?;
        stream.set_read_timeout(Some(Duration::from_secs(30))).ok();
        stream.set_nodelay(true).ok();
        let key = base64(&pseudo_random(16));
        let request = format!(
            "GET {path} HTTP/1.1\r\nHost: {authority}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n"
        );
        stream.write_all(request.as_bytes()).map_err(|error| error.to_string())?;
        // 读到握手结束
        let mut buffer = Vec::new();
        let mut chunk = [0u8; 1024];
        loop {
            let read = stream.read(&mut chunk).map_err(|error| error.to_string())?;
            if read == 0 {
                return Err("WebSocket 握手被关闭".to_string());
            }
            buffer.extend_from_slice(&chunk[..read]);
            if let Some(end) = find(&buffer, b"\r\n\r\n") {
                let head = String::from_utf8_lossy(&buffer[..end]).to_string();
                if !head.starts_with("HTTP/1.1 101") {
                    return Err(format!("WebSocket 握手失败：{}", head.lines().next().unwrap_or("")));
                }
                let rest = buffer[end + 4..].to_vec();
                return Ok(Self { stream, buffer: rest });
            }
        }
    }

    fn send_text(&mut self, text: &str) -> Result<(), String> {
        self.send_frame(0x1, text.as_bytes())
    }

    fn send_frame(&mut self, opcode: u8, payload: &[u8]) -> Result<(), String> {
        let mut frame = Vec::with_capacity(payload.len() + 14);
        frame.push(0x80 | opcode);
        let len = payload.len();
        if len < 126 {
            frame.push(0x80 | len as u8);
        } else if len <= u16::MAX as usize {
            frame.push(0x80 | 126);
            frame.extend_from_slice(&(len as u16).to_be_bytes());
        } else {
            frame.push(0x80 | 127);
            frame.extend_from_slice(&(len as u64).to_be_bytes());
        }
        let mask = pseudo_random(4);
        frame.extend_from_slice(&mask);
        frame.extend(payload.iter().enumerate().map(|(index, byte)| byte ^ mask[index % 4]));
        self.stream.write_all(&frame).map_err(|error| error.to_string())
    }

    fn read_text(&mut self) -> Result<String, String> {
        loop {
            // 先看 buffer 里有没有一整帧
            if let Some((opcode, payload, consumed)) = parse_frame(&self.buffer)? {
                self.buffer.drain(..consumed);
                match opcode {
                    0x1 => {
                        return String::from_utf8(payload).map_err(|error| error.to_string());
                    }
                    0x9 => {
                        // ping → pong
                        self.send_frame(0xA, &payload)?;
                        continue;
                    }
                    0x8 => return Err("WebSocket 被关闭".to_string()),
                    _ => continue,
                }
            }
            let mut chunk = [0u8; 8192];
            let read = self.stream.read(&mut chunk).map_err(|error| error.to_string())?;
            if read == 0 {
                return Err("WebSocket 读到了 EOF".to_string());
            }
            self.buffer.extend_from_slice(&chunk[..read]);
        }
    }
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|window| window == needle)
}

/// 解析一帧，返回 (opcode, payload, 消耗的字节数)。数据不够就 None。
fn parse_frame(buffer: &[u8]) -> Result<Option<(u8, Vec<u8>, usize)>, String> {
    if buffer.len() < 2 {
        return Ok(None);
    }
    let opcode = buffer[0] & 0x0F;
    let masked = buffer[1] & 0x80 != 0;
    let mut length = (buffer[1] & 0x7F) as usize;
    let mut offset = 2;
    if length == 126 {
        if buffer.len() < offset + 2 {
            return Ok(None);
        }
        length = u16::from_be_bytes([buffer[offset], buffer[offset + 1]]) as usize;
        offset += 2;
    } else if length == 127 {
        if buffer.len() < offset + 8 {
            return Ok(None);
        }
        let mut bytes = [0u8; 8];
        bytes.copy_from_slice(&buffer[offset..offset + 8]);
        length = u64::from_be_bytes(bytes) as usize;
        offset += 8;
    }
    let mut mask = [0u8; 4];
    if masked {
        if buffer.len() < offset + 4 {
            return Ok(None);
        }
        mask.copy_from_slice(&buffer[offset..offset + 4]);
        offset += 4;
    }
    if buffer.len() < offset + length {
        return Ok(None);
    }
    let mut payload = buffer[offset..offset + length].to_vec();
    if masked {
        for (index, byte) in payload.iter_mut().enumerate() {
            *byte ^= mask[index % 4];
        }
    }
    Ok(Some((opcode, payload, offset + length)))
}

fn pseudo_random(count: usize) -> Vec<u8> {
    let mut seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos() as u64)
        .unwrap_or(1)
        ^ (std::process::id() as u64) << 32;
    (0..count)
        .map(|_| {
            // xorshift64
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed & 0xFF) as u8
        })
        .collect()
}

fn base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(TABLE[(n >> 18) as usize & 63] as char);
        out.push(TABLE[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { TABLE[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { TABLE[n as usize & 63] as char } else { '=' });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_与握手_key_长度对得上() {
        assert_eq!(base64(b"abc"), "YWJj");
        assert_eq!(base64(b"ab"), "YWI=");
        let key = base64(&pseudo_random(16));
        assert_eq!(key.len(), 24);
    }

    #[test]
    fn 解析掩码文本帧() {
        let payload = b"{\"id\":1}";
        let mask = [1u8, 2, 3, 4];
        let mut frame = vec![0x81, 0x80 | payload.len() as u8];
        frame.extend_from_slice(&mask);
        frame.extend(payload.iter().enumerate().map(|(index, byte)| byte ^ mask[index % 4]));
        let (opcode, data, consumed) = parse_frame(&frame).unwrap().unwrap();
        assert_eq!(opcode, 0x1);
        assert_eq!(data, payload.to_vec());
        assert_eq!(consumed, frame.len());
        // 数据不够时返回 None，不 panic
        assert!(parse_frame(&frame[..3]).unwrap().is_none());
    }

    #[test]
    fn 工具名与参数校验() {
        assert!(handles(TOOL_NAVIGATE) && handles(TOOL_EVAL));
        assert!(!handles("browser_read"));
        assert!(execute(TOOL_NAVIGATE, &json!({ "url": "file:///x" })).is_err());
        assert!(execute(TOOL_EVAL, &json!({ "expression": "  " })).is_err());
    }

    #[test]
    fn 找不到浏览器也不崩() {
        let _ = find_browser();
    }
}
