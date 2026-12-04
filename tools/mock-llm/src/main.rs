//! 离线假模型服务器（OpenAI-compatible，SSE）。
//!
//! 为什么用 HTTP 假服务而不是内核的 faux provider：faux 只在 `rpi-ai` crate 内部可用，
//! 而铁律 0001 禁止我们改内核、链接内核。所以桩只能待在**协议边界外面** ——
//! 一个真的 HTTP 端点，走内核真的 provider 代码路径、真的 SSE 解析、真的工具循环。
//! 这样测出来的东西和线上同构。
//!
//! 剧本（两轮）：
//!   第 1 轮（请求里没有 role=tool）→ 返回一个 `read` 工具调用，读 RPI_MOCK_TOOL_PATH
//!   第 2 轮（请求里有 role=tool）    → 返回文本 "smoke-done"
//!
//! 每个请求体原样落到 `RPI_MOCK_REQUEST_DIR/<n>.json`，冒烟脚本据此断言
//! 「工具真的执行了、结果真的回传了」，而不是只看事件类型。

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use serde_json::{json, Value};

fn env_or(name: &str, fallback: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| fallback.to_string())
}

fn main() {
    let port: u16 = env_or("RPI_MOCK_PORT", "47821").parse().expect("RPI_MOCK_PORT 不是端口");
    let tool_path = env_or("RPI_MOCK_TOOL_PATH", "smoke.txt");
    let request_dir = PathBuf::from(env_or("RPI_MOCK_REQUEST_DIR", "mock-requests"));
    std::fs::create_dir_all(&request_dir).expect("建请求记录目录失败");

    // port=0 时由系统分配：脚本据此避免和机器上别的服务撞端口（踩过一次，
    // 撞上别人的服务会让内核连到一个假服务器上，症状是「冒烟卡住」而不是报错）。
    let listener = TcpListener::bind(("127.0.0.1", port)).expect("端口被占用，换个 RPI_MOCK_PORT");
    let port = listener.local_addr().expect("取本地端口失败").port();
    if let Ok(path) = std::env::var("RPI_MOCK_PORT_FILE") {
        let _ = std::fs::write(path, port.to_string());
    }
    println!("mock-llm listening on http://127.0.0.1:{port}");
    println!("tool_path={tool_path}");
    println!("request_dir={}", request_dir.display());
    let _ = std::io::stdout().flush();

    let counter = Arc::new(AtomicUsize::new(0));
    let tool_path = Arc::new(tool_path);
    let request_dir = Arc::new(request_dir);

    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        let counter = Arc::clone(&counter);
        let tool_path = Arc::clone(&tool_path);
        let request_dir = Arc::clone(&request_dir);
        std::thread::spawn(move || {
            let _ = handle(stream, &counter, &tool_path, &request_dir);
        });
    }
}

fn handle(
    mut stream: TcpStream,
    counter: &AtomicUsize,
    tool_path: &str,
    request_dir: &PathBuf,
) -> std::io::Result<()> {
    stream.set_read_timeout(Some(std::time::Duration::from_secs(30)))?;
    let mut reader = BufReader::new(stream.try_clone()?);

    let mut request_line = String::new();
    if reader.read_line(&mut request_line)? == 0 {
        return Ok(());
    }
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let path = parts.next().unwrap_or("").to_string();

    let mut content_length = 0usize;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 {
            break;
        }
        if line == "\r\n" || line == "\n" {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                content_length = value.trim().parse().unwrap_or(0);
            }
        }
    }

    let mut body = vec![0u8; content_length];
    if content_length > 0 {
        reader.read_exact(&mut body)?;
    }

    if method == "GET" && (path == "/health" || path.starts_with("/health?")) {
        let payload = b"ok";
        write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 2\r\nConnection: close\r\n\r\n")?;
        stream.write_all(payload)?;
        return stream.flush();
    }

    if !path.contains("/chat/completions") {
        write!(stream, "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")?;
        return stream.flush();
    }

    // 记录请求体：断言材料，不解析语义。
    let index = counter.fetch_add(1, Ordering::SeqCst) + 1;
    let record = request_dir.join(format!("{index}.json"));
    let _ = std::fs::write(&record, &body);

    // 轮次按**本进程收到的第几条请求**判定，不看请求体：内核可能带着已有历史
    // 恢复会话，第一条请求里就已经有 role=tool，嗅探请求体会把剧本走反。
    let second_round = index > 1;

    let chunks: Vec<Value> = if second_round {
        vec![
            chunk(json!({ "role": "assistant", "content": "smoke-" })),
            chunk(json!({ "content": "done" })),
            finish("stop"),
        ]
    } else {
        let arguments = json!({ "path": tool_path }).to_string();
        vec![
            chunk(json!({
                "role": "assistant",
                "content": Value::Null,
                "tool_calls": [{
                    "index": 0,
                    "id": "call_smoke_1",
                    "type": "function",
                    "function": { "name": "read", "arguments": arguments }
                }]
            })),
            finish("tool_calls"),
        ]
    };

    write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n"
    )?;
    for payload in chunks {
        let line = format!("data: {payload}\n\n");
        write!(stream, "{:x}\r\n", line.len())?;
        stream.write_all(line.as_bytes())?;
        stream.write_all(b"\r\n")?;
    }
    let done = "data: [DONE]\n\n";
    write!(stream, "{:x}\r\n", done.len())?;
    stream.write_all(done.as_bytes())?;
    stream.write_all(b"\r\n")?;
    stream.write_all(b"0\r\n\r\n")?;
    stream.flush()
}

fn chunk(delta: Value) -> Value {
    json!({
        "id": "chatcmpl-smoke",
        "object": "chat.completion.chunk",
        "created": 0,
        "model": "smoke-model",
        "choices": [{ "index": 0, "delta": delta, "finish_reason": Value::Null }]
    })
}

fn finish(reason: &str) -> Value {
    json!({
        "id": "chatcmpl-smoke",
        "object": "chat.completion.chunk",
        "created": 0,
        "model": "smoke-model",
        "choices": [{ "index": 0, "delta": {}, "finish_reason": reason }]
    })
}
