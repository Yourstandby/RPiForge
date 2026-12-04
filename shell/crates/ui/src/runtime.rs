//! 内核事件循环：spawn rpi、订阅事件、把结果写进 UiState。
//!
//! 线程模型：kept simple —— 一个 std 线程跑一个 current_thread tokio 运行时。
//! 绘制线程（eframe/winit）只读 Snapshot，两边不共享锁以外的东西。
//!
//! 事件解析刻意「宽进」：不认识的帧照样计数并记 last_event，文本增量只认
//! core-rpc 的 read_text_delta（它已经处理了两种嵌套）。真实 schema 的样本
//! 会落在 <session_dir>/events.jsonl，需要更细的字段时照样本加。

use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use rpiforge_core_rpc::{read_text_delta, LaunchOptions, RpcSession};
use serde_json::{json, Value};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};

use crate::state::{Engine, Message, Role, Shared};

#[derive(Clone, Debug)]
pub struct RuntimeConfig {
    pub kernel: PathBuf,
    pub session_dir: PathBuf,
    /// 内核的工作目录（会话里就是它）
    pub cwd: PathBuf,
    /// 可选：启动后切到指定模型（和 Web 侧同一个命令）
    pub model: Option<String>,
    /// 可选：从某个内核会话文件接着往下聊（切换会话时用）
    pub resume: Option<PathBuf>,
}

/// 界面 → 内核 的命令。
#[derive(Debug, Clone)]
pub enum KernelCommand {
    Prompt(String),
    Abort,
}

#[derive(Clone)]
pub struct RuntimeHandle {
    pub tx: UnboundedSender<KernelCommand>,
}

impl RuntimeHandle {
    pub fn prompt(&self, text: impl Into<String>) {
        let _ = self.tx.send(KernelCommand::Prompt(text.into()));
    }

    pub fn abort(&self) {
        let _ = self.tx.send(KernelCommand::Abort);
    }
}

pub fn start(config: RuntimeConfig, state: Shared) -> RuntimeHandle {
    let (prompt_tx, prompt_rx) = unbounded_channel::<KernelCommand>();
    let session_dir = config.session_dir.clone();
    std::thread::Builder::new()
        .name("rpiforge-kernel".into())
        .spawn(move || {
            if let Err(error) = std::fs::create_dir_all(&session_dir) {
                set_failed(&state, format!("会话目录建不出来：{error}"));
                return;
            }
            let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
                Ok(rt) => rt,
                Err(error) => {
                    set_failed(&state, format!("tokio 运行时起不来：{error}"));
                    return;
                }
            };
            runtime.block_on(drive(config, state, prompt_rx));
        })
        .expect("内核线程启动失败");
    RuntimeHandle { tx: prompt_tx }
}

fn set_failed(state: &Shared, reason: String) {
    if let Ok(mut guard) = state.lock() {
        guard.engine = Engine::Failed { reason };
    }
}

async fn drive(config: RuntimeConfig, state: Shared, mut cmd_rx: UnboundedReceiver<KernelCommand>) {
    let mut options = LaunchOptions::new(&config.session_dir, &config.cwd);
    if let Some(resume) = &config.resume {
        options = options.with_resume(resume.clone());
    }
    let session = match RpcSession::spawn(&config.kernel, &options).await {
        Ok(session) => session,
        Err(error) => {
            set_failed(&state, format!("{error}"));
            return;
        }
    };

    if let Some(model) = &config.model {
        let _ = session.call(json!({ "type": "set_model", "modelId": model })).await;
    }
    // get_state 能拿到当前模型名：状态行显示它，比显示 "已就绪" 有用
    let model = session
        .call(json!({ "type": "get_state" }))
        .await
        .ok()
        .and_then(|value| value.get("model").and_then(|m| m.as_str()).map(str::to_string))
        .unwrap_or_default();
    if let Ok(mut guard) = state.lock() {
        guard.engine = Engine::Ready { model };
    }

    let events_path = config.session_dir.join("events.jsonl");
    let mut events_log = std::fs::File::create(&events_path).ok();
    let mut rx = session.subscribe();

    loop {
        tokio::select! {
            incoming = rx.recv() => match incoming {
                Ok(value) => {
                    if let Some(log) = events_log.as_mut() {
                        let _ = writeln!(log, "{value}");
                    }
                    apply_event(&state, &value);
                }
                // 通道关闭 = 内核进程退出
                Err(_) => {
                    set_failed(&state, session.stderr_tail().lines().last().unwrap_or("内核已退出").to_string());
                    return;
                }
            },
            cmd = cmd_rx.recv() => match cmd {
                Some(KernelCommand::Prompt(text)) => {
                    let result = session.call(json!({ "type": "prompt", "message": text })).await;
                    // 用户消息由界面乐观上屏（main.rs），这里只记错误，避免重复一条
                    if let Ok(mut guard) = state.lock() {
                        guard.prompt_error = result.err().map(|e| e.to_string());
                    }
                }
                // Web 侧发送键在「运行中」变成停止键，对应内核的 abort
                Some(KernelCommand::Abort) => {
                    let result = session.call(json!({ "type": "abort" })).await;
                    if let Ok(mut guard) = state.lock() {
                        guard.prompt_error = result.err().map(|e| e.to_string());
                        guard.last_event = "abort".to_string();
                    }
                }
                None => return,
            },
        }
    }
}

fn apply_event(state: &Mutex<crate::state::UiState>, value: &Value) {
    let kind = value
        .get("type")
        .and_then(|v| v.as_str())
        .unwrap_or("unknown")
        .to_string();
    let mut guard = match state.lock() {
        Ok(guard) => guard,
        Err(_) => return,
    };
    guard.events += 1;
    guard.last_event = kind.clone();

    if let Some(delta) = read_text_delta(value) {
        let mut text = guard.streaming.to_string();
        text.push_str(&delta);
        guard.streaming = text.into();
        guard.revision += 1;
    }

    // message_end 带完整消息（权威）：content 是内容块数组，文本块拼起来，
    // 工具调用块单独成行——这样转录里能看出「模型调了哪个工具」。
    if kind == "message_end" {
        if let Some((role, text)) = extract_message(value) {
            guard.streaming = Arc::from("");
            Arc::make_mut(&mut guard.messages).push(Message { role, text });
            guard.revision += 1;
            return;
        }
    }

    // 兜底：如果内核没给 message_end（或给的是空的），用流式累计收一条
    let finished = kind == "turn_end" || kind == "agent_end" || kind == "agent_settled";
    if finished && !guard.streaming.trim().is_empty() {
        let text = guard.streaming.to_string();
        guard.streaming = Arc::from("");
        Arc::make_mut(&mut guard.messages).push(Message { role: Role::Assistant, text });
        guard.revision += 1;
    }
}

/// 从 message_end / message 帧里取出 (角色, 文本)。
/// 真实形状（本机 mock 模型跑出来的）：
///   {"type":"message_end","message":{"role":"assistant","content":[
///       {"type":"text","text":"smoke-done"},
///       {"type":"toolCall","name":"read","arguments":{...}}]}}
pub(crate) fn extract_message(value: &Value) -> Option<(Role, String)> {
    let message = value.get("message")?;
    let role = match message.get("role").and_then(|r| r.as_str()).unwrap_or_default() {
        "user" => Role::User,
        "assistant" => Role::Assistant,
        _ => Role::Tool,
    };
    let mut out = String::new();
    match message.get("content") {
        Some(Value::String(text)) => out.push_str(text),
        Some(Value::Array(blocks)) => {
            for block in blocks {
                let kind = block.get("type").and_then(|t| t.as_str()).unwrap_or_default();
                if kind == "text" {
                    if let Some(text) = block.get("text").and_then(|t| t.as_str()) {
                        if !out.is_empty() {
                            out.push('\n');
                        }
                        out.push_str(text);
                    }
                } else if kind == "toolCall" {
                    let name = block.get("name").and_then(|n| n.as_str()).unwrap_or("工具");
                    if !out.is_empty() {
                        out.push('\n');
                    }
                    out.push_str(&format!("[调用 {name}]"));
                }
            }
        }
        _ => {}
    }
    if out.trim().is_empty() {
        None
    } else {
        Some((role, out))
    }
}
