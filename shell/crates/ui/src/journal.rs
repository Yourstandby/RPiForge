//! 壳侧日志：把「壳发给内核的命令」与「内核回来的帧」按行追加，离线可重建。
//!
//! 为什么需要它：转录现在只活在内核会话文件里，换个壳（或壳升级后）就读不出
//! 「当时壳按什么意图发的命令」。有了这条日志，一次会话可以完全离线复盘：
//! 命令 → 帧，一一对应，不依赖内核进程或网络。
//!
//! 落盘布局（都在 session_dir 下，不碰用户目录）：
//!   journal/commands.jsonl   壳 → 内核（set_model / set_thinking_level / prompt / abort …）
//!   events.jsonl             内核 → 壳（已有，runtime 一直在写）
//!
//! 这里只做「追加 + 读回」，不做压缩与轮转：一次运行的文件量在 MB 级以下。

use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::runtime::extract_message;
use crate::state::{Message, Role};

/// 命令日志路径
pub fn commands_path(session_dir: &Path) -> PathBuf {
    session_dir.join("journal").join("commands.jsonl")
}

/// 追加一条命令记录。写失败不打断主流程（日志是辅助，不是功能）。
pub fn append_command(session_dir: &Path, frame: &Value) {
    let path = commands_path(session_dir);
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let line = json!({
        "ts": std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0),
        "direction": "shell->kernel",
        "frame": frame,
    });
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(file, "{line}");
    }
}

/// 从事件日志重建转录（离线）。与实时渲染走同一条解析路径，所以长得一样。
pub fn replay_messages(events_path: &Path) -> Vec<Message> {
    let Ok(text) = std::fs::read_to_string(events_path) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for line in text.lines() {
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if value.get("type").and_then(|v| v.as_str()) == Some("message_end") {
            if let Some((role, body, calls, tool_call_id)) = extract_message(&value) {
                if let Some(id) = tool_call_id {
                    if crate::state::attach_tool_result(&mut out, &id, &body) {
                        continue;
                    }
                }
                out.push(Message { role, text: body, thinking: String::new(), calls });
            }
        }
    }
    out
}

/// 命令日志里的命令名序列（排障用：看一眼这次会话都下发过什么）。
pub fn command_names(session_dir: &Path) -> Vec<String> {
    let Ok(text) = std::fs::read_to_string(commands_path(session_dir)) else {
        return Vec::new();
    };
    text.lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter_map(|value| {
            value
                .get("frame")
                .and_then(|f| f.get("type"))
                .and_then(|t| t.as_str())
                .map(str::to_string)
        })
        .collect()
}

/// 把一条命令归类成统计（tokens 用不到，但排障时一眼看出「这次切了几次模型」）。
pub fn summarize(session_dir: &Path) -> String {
    let names = command_names(session_dir);
    let mut counts: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    for name in &names {
        *counts.entry(name.clone()).or_insert(0) += 1;
    }
    if counts.is_empty() {
        return "（没有命令记录）".to_string();
    }
    counts
        .iter()
        .map(|(name, count)| format!("{name}×{count}"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// 转录里各角色的条数（--replay 打印用）
pub fn role_counts(messages: &[Message]) -> (usize, usize, usize) {
    let mut user = 0;
    let mut assistant = 0;
    let mut tool = 0;
    for message in messages {
        match message.role {
            Role::User => user += 1,
            Role::Assistant => assistant += 1,
            Role::Tool => tool += 1,
        }
    }
    (user, assistant, tool)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rpiforge-journal-{name}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn 命令日志能追加并统计() {
        let dir = temp_dir("commands");
        append_command(&dir, &json!({"type":"set_model","modelId":"m1"}));
        append_command(&dir, &json!({"type":"set_thinking_level","level":"high"}));
        append_command(&dir, &json!({"type":"prompt","message":"hi"}));
        assert_eq!(command_names(&dir), vec!["set_model", "set_thinking_level", "prompt"]);
        assert!(summarize(&dir).contains("set_model×1"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 事件日志能离线重建成转录() {
        let dir = temp_dir("replay");
        let path = dir.join("events.jsonl");
        let text = format!(
            "{}\n{}\n{}\n",
            json!({"type":"message_start"}),
            json!({"type":"message_end","message":{"role":"assistant","content":[{"type":"text","text":"你好"}]}}),
            json!({"type":"message_end","message":{"role":"user","content":"发出去的话"}})
        );
        std::fs::write(&path, text).unwrap();
        let messages = replay_messages(&path);
        assert_eq!(messages.len(), 2, "两条 message_end 都要重建出来");
        assert_eq!(messages[0].text, "你好");
        assert_eq!(messages[1].role, Role::User);
        assert_eq!(role_counts(&messages), (1, 1, 0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 坏行不影响其它行() {
        let dir = temp_dir("badline");
        let path = dir.join("events.jsonl");
        std::fs::write(&path, "not json\n{\"type\":\"message_end\",\"message\":{\"role\":\"assistant\",\"content\":\"ok\"}}\n").unwrap();
        assert_eq!(replay_messages(&path).len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
