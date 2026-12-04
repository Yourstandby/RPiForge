//! 模型往返冒烟：prompt → 工具调用 → 工具结果 → 模型二次回复。
//!
//! 全程离线：假模型是 `tools/mock-llm`（真 HTTP/SSE），所以走的是内核真的
//! provider 代码路径与真的工具循环，而不是内核内部的 faux 捷径。
//!
//! 断言三件事（都不靠猜事件名）：
//!   1. 假模型收到了 2 次请求 → 工具循环真的转起来了
//!   2. 第 2 次请求体里带着 `read` 读到的文件内容 → 工具真的执行了、结果真的回传了
//!   3. 流式文本里出现 "smoke-done" → 助手回复被内核正确拼装并推给壳
//!
//! 用法见 `scripts/smoke-roundtrip.sh`。

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rpiforge_core_rpc::{read_text_delta, LaunchOptions, RpcSession};
use serde_json::{json, Value};

const TOOL_MARKER: &str = "rpi-smoke-ok";

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let binary = std::env::var("PI_RPI_BINARY")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(if cfg!(windows) { "rpi.exe" } else { "rpi" }));
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../build");
    let session_dir = root.join("roundtrip-sessions");
    let work_dir = root.join("smoke-work");
    let request_dir = std::env::var("RPI_MOCK_REQUEST_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| root.join("mock-requests"));
    let provider = std::env::var("RPI_MOCK_PROVIDER").unwrap_or_else(|_| "mock".into());
    let model = std::env::var("RPI_MOCK_MODEL").unwrap_or_else(|_| "smoke-model".into());

    // 必须用干净的会话目录：同一 --session-id 在已有落盘文件时会被内核「恢复」，
    // 于是 prompt 直接命中历史、工具不再执行，冒烟会假通过或假失败（踩过）。
    if session_dir.exists() {
        std::fs::remove_dir_all(&session_dir)?;
    }
    std::fs::create_dir_all(&session_dir)?;
    std::fs::create_dir_all(&work_dir)?;
    if request_dir.exists() {
        std::fs::remove_dir_all(&request_dir)?;
    }
    std::fs::create_dir_all(&request_dir)?;

    let options = LaunchOptions::new(&session_dir, &work_dir)
        .with_session_id("roundtrip")
        .with_extra_args([
            "--provider".to_string(),
            provider,
            "--model".to_string(),
            model,
        ]);
    let session = RpcSession::spawn(&binary, &options).await?;
    println!("ready: 基线={} 命令={}", session.handshake().pi_baseline, session.handshake().supported_commands.len());

    // 事件收集与命令调用必须并发：事件是广播，晚订阅就丢。
    let collected: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(Vec::new()));
    let mut events = session.subscribe();
    let sink = Arc::clone(&collected);
    tokio::spawn(async move {
        while let Ok(event) = events.recv().await {
            sink.lock().expect("事件锁中毒").push(event);
        }
    });

    let prompt = format!("读一下 smoke.txt，确认里面是不是 {TOOL_MARKER}");
    let response = tokio::time::timeout(
        Duration::from_secs(120),
        session.call(json!({ "type": "prompt", "message": prompt })),
    )
    .await;
    match response {
        Ok(Ok(result)) => println!("prompt 已受理: {}", summarize(&result)),
        Ok(Err(error)) => return Err(format!("prompt 失败：{error}").into()),
        Err(_) => return Err("prompt 120s 没有回应".into()),
    }

    // 跑到静止：activeOperation 连续两次为空即认为这一轮结束了。
    let mut idle_checks = 0;
    for _ in 0..300 {
        tokio::time::sleep(Duration::from_millis(300)).await;
        let state = session.call(json!({ "type": "get_state" })).await?;
        let busy = !state
            .get("activeOperation")
            .map(|value| value.is_null())
            .unwrap_or(true);
        if busy {
            idle_checks = 0;
        } else {
            idle_checks += 1;
            if idle_checks >= 2 {
                break;
            }
        }
    }

    let events = collected.lock().expect("事件锁中毒").clone();
    // RPI_DUMP_EVENTS=<path> 时把整段事件流原样落盘：折叠逻辑要按真实形状写，
    // 不能靠猜事件字段。
    if let Ok(path) = std::env::var("RPI_DUMP_EVENTS") {
        let mut out = String::new();
        for event in &events {
            out.push_str(&event.to_string());
            out.push('\n');
        }
        std::fs::write(&path, out)?;
        println!("事件流已落盘: {path}");
    }
    drop(session);

    let mut failures: Vec<String> = Vec::new();

    // 1. 事件里应该有工具往返痕迹
    let tool_events: Vec<String> = events
        .iter()
        .filter_map(|event| event.get("type").and_then(Value::as_str).map(str::to_string))
        .filter(|kind| kind.contains("tool"))
        .collect();
    println!("事件 {} 条，其中工具相关 {} 条：{:?}", events.len(), tool_events.len(), &tool_events[..tool_events.len().min(4)]);
    if tool_events.is_empty() {
        failures.push("没有收到任何 tool_* 事件：工具循环没转起来".to_string());
    }

    // 2. 假模型收到两轮请求，第二轮带着工具读到的内容
    let requests = read_requests(&request_dir)?;
    println!("假模型收到 {} 轮请求", requests.len());
    if requests.len() < 2 {
        failures.push(format!("只收到 {} 轮请求，期望 ≥2（模型→工具→模型）", requests.len()));
    } else if !requests.last().unwrap().contains(TOOL_MARKER) {
        failures.push(format!("第 2 轮请求里没有工具结果（缺 {TOOL_MARKER}）：工具可能没执行或结果没回传"));
    }

    // 3. 流式文本拼起来应该包含最终回复
    let streamed: String = events.iter().filter_map(read_text_delta).collect();
    println!("流式文本: {:?}", streamed.chars().take(80).collect::<String>());
    if !streamed.contains("smoke-done") {
        failures.push("流式文本里没有 smoke-done：snapshot 增量或消息拼装有问题".to_string());
    }

    if failures.is_empty() {
        println!("往返冒烟通过：模型 → 工具 → 模型 全链路离线跑通");
        Ok(())
    } else {
        for failure in &failures {
            eprintln!("失败：{failure}");
        }
        Err(format!("{} 项不通过", failures.len()).into())
    }
}

fn read_requests(dir: &PathBuf) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().and_then(|value| value.to_str()) == Some("json"))
        .collect();
    files.sort();
    Ok(files
        .iter()
        .map(|path| std::fs::read_to_string(path).unwrap_or_default())
        .collect())
}

fn summarize(result: &Value) -> String {
    let text = result.to_string();
    text.chars().take(80).collect()
}
