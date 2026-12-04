//! 从事件日志重建转录。
//!
//! 折叠规则全部来自实测事件形状（rpi 0.36.0，见 `docs/contract/kernel-contract.md`）：
//!
//! | 日志里出现的东西 | 转录里的东西 |
//! | --- | --- |
//! | shell 动作 `prompt` | `Turn::User`（内核不回显用户消息，只能由壳记） |
//! | `message_end` + `kind: assistant` | `Turn::Assistant`（文本 + toolCall 列表） |
//! | `message_end` + `kind: tool_result` | `Turn::Tool`（工具输出正文） |
//! | `agent_settled` | `Turn::RunEnd`（结局、最终文本、错误） |
//!
//! `message_update`（增量帧）**不参与折叠**：它只服务在线渲染。转录的真相来自
//! `message_end` 的完整消息，所以重连、重启、丢了增量都不会导致历史错位。

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{Entry, Source};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: Option<String>,
    pub name: String,
    pub arguments: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Turn {
    User {
        text: String,
        seq: u64,
    },
    Assistant {
        text: String,
        tool_calls: Vec<ToolCall>,
        stop_reason: Option<String>,
        model: Option<String>,
        seq: u64,
    },
    Tool {
        name: Option<String>,
        call_id: Option<String>,
        text: String,
        is_error: bool,
        seq: u64,
    },
    RunEnd {
        outcome: String,
        final_text: Option<String>,
        error: Option<String>,
        seq: u64,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Transcript {
    pub turns: Vec<Turn>,
    pub last_seq: u64,
}

impl Transcript {
    /// 只取纯文本，便于测试与断言。
    pub fn plain_text(&self) -> String {
        let mut out = String::new();
        for turn in &self.turns {
            match turn {
                Turn::User { text, .. } => out.push_str(text),
                Turn::Assistant { text, .. } => out.push_str(text),
                Turn::Tool { text, .. } => out.push_str(text),
                Turn::RunEnd { final_text, .. } => {
                    if let Some(text) = final_text {
                        out.push_str(text);
                    }
                }
            }
        }
        out
    }
}

pub fn fold(entries: &[Entry]) -> Transcript {
    let mut turns = Vec::new();
    let mut last_seq = 0;

    for entry in entries {
        last_seq = last_seq.max(entry.seq);
        match entry.source {
            Source::Shell => {
                if entry.payload.get("type").and_then(Value::as_str) == Some("prompt") {
                    let text = entry
                        .payload
                        .get("text")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    turns.push(Turn::User {
                        text,
                        seq: entry.seq,
                    });
                }
            }
            Source::Kernel => {
                if let Some(turn) = fold_kernel_event(&entry.payload, entry.seq) {
                    turns.push(turn);
                }
            }
        }
    }

    Transcript { turns, last_seq }
}

fn fold_kernel_event(event: &Value, seq: u64) -> Option<Turn> {
    match event.get("type").and_then(Value::as_str)? {
        "message_end" => {
            let message = event.get("message")?;
            let role = message.get("role").and_then(Value::as_str).unwrap_or("");
            let parts = message
                .get("content")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            match role {
                "assistant" => {
                    let mut text = String::new();
                    let mut tool_calls = Vec::new();
                    for part in &parts {
                        match part.get("type").and_then(Value::as_str) {
                            Some("text") => {
                                if let Some(chunk) = part.get("text").and_then(Value::as_str) {
                                    text.push_str(chunk);
                                }
                            }
                            Some("toolCall") => tool_calls.push(ToolCall {
                                id: part.get("id").and_then(Value::as_str).map(str::to_string),
                                name: part
                                    .get("name")
                                    .and_then(Value::as_str)
                                    .unwrap_or("unknown")
                                    .to_string(),
                                arguments: part.get("arguments").cloned().unwrap_or(Value::Null),
                            }),
                            _ => {}
                        }
                    }
                    Some(Turn::Assistant {
                        text,
                        tool_calls,
                        stop_reason: message
                            .get("stopReason")
                            .and_then(Value::as_str)
                            .map(str::to_string),
                        model: message.get("modelId").or_else(|| message.get("model")).and_then(Value::as_str).map(str::to_string),
                        seq,
                    })
                }
                "toolResult" => Some(Turn::Tool {
                    name: message.get("toolName").and_then(Value::as_str).map(str::to_string),
                    call_id: message
                        .get("toolCallId")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    text: join_text(&parts),
                    is_error: message.get("isError").and_then(Value::as_bool).unwrap_or(false),
                    seq,
                }),
                // 内核目前不回显 user；真回显了也不重复记（壳自己的 prompt 是真源）。
                _ => None,
            }
        }
        "agent_settled" => Some(Turn::RunEnd {
            outcome: event
                .get("outcome")
                .and_then(Value::as_str)
                .unwrap_or("unknown")
                .to_string(),
            final_text: event
                .get("finalText")
                .and_then(Value::as_str)
                .map(str::to_string),
            error: event.get("error").and_then(|value| {
                if value.is_null() {
                    None
                } else {
                    Some(value.to_string())
                }
            }),
            seq,
        }),
        _ => None,
    }
}

fn join_text(parts: &[Value]) -> String {
    let mut out = String::new();
    for part in parts {
        if part.get("type").and_then(Value::as_str) == Some("text") {
            if let Some(text) = part.get("text").and_then(Value::as_str) {
                out.push_str(text);
            }
        }
    }
    out
}
