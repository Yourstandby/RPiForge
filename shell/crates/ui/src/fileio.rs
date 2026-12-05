//! 壳侧文件 IO 服务：内核把「读/写文件」交给客户端执行时（file_io_request），
//! 这里按权限档位真的去做，并回一条内核认得的应答。
//!
//! 应答形状来自 rpc/file_io.rs（不是猜的）：
//!   读  → {"type":"file_io_response","requestId":…,"result":{"content":"…"}}
//!   写  → {"type":"file_io_response","requestId":…,"result":{}}（result 必须是空对象）
//!   拒绝 → {"type":"file_io_response","requestId":…,"error":{"code":"cancelled","message":…}}
//!
//! 权限档位只管「写不写」：读默认开（Web 侧也是只读优先），写必须显式打开。
//! 外部工具（external_tool_request）不是文件 IO，走 controls.rs 的拒绝应答。

use std::path::Path;

use serde_json::{json, Value};

/// 壳愿意承担的文件 IO 范围。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tier {
    /// 只读：readText=true / writeText=false（默认）
    #[default]
    ReadOnly,
    /// 可写：readText=true / writeText=true
    Write,
    /// 询问：能力声明按可写来（否则内核不会问），但每个请求都要用户点一下
    Ask,
}

impl Tier {
    pub fn label(self) -> &'static str {
        match self {
            Tier::ReadOnly => "只读",
            Tier::Write => "可写",
            Tier::Ask => "询问",
        }
    }

    pub fn write_enabled(self) -> bool {
        matches!(self, Tier::Write | Tier::Ask)
    }

    /// 每个请求是否要先问用户（询问档）
    pub fn needs_approval(self) -> bool {
        matches!(self, Tier::Ask)
    }
}

/// 告诉内核我们能承担什么（不发这条，内核不会把 IO 派给壳）。
pub fn configure_frame(tier: Tier) -> Value {
    json!({ "type": "configure_file_io", "readText": true, "writeText": tier.write_enabled() })
}

/// 应答一条 file_io_request；不是这类帧就返回 None，调用方原样透传。
pub fn reply(request: &Value, tier: Tier) -> Option<Value> {
    if request.get("type").and_then(|v| v.as_str()) != Some("file_io_request") {
        return None;
    }
    let id = request.get("requestId").and_then(|v| v.as_str())?.to_string();
    let operation = request.get("operation").and_then(|v| v.as_str()).unwrap_or_default();
    let path = request.get("path").and_then(|v| v.as_str()).unwrap_or_default().to_string();
    Some(match operation {
        "read_text_file" => read_reply(&id, &path, request),
        "write_text_file" => {
            if !tier.write_enabled() {
                denied(&id, "当前权限档位不允许写入")
            } else {
                let content = request.get("content").and_then(|v| v.as_str()).unwrap_or_default();
                match write_file(&path, content) {
                    Ok(()) => json!({ "type": "file_io_response", "requestId": id, "result": {} }),
                    Err(error) => denied(&id, &crate::itext!("写入失败：{error}", error = error)),
                }
            }
        }
        other => denied(&id, &crate::itext!("不支持的操作 {other}", other = other)),
    })
}

/// 拒绝应答（内核要求 error 是 {code, message} 两键，code 必须是它认得的枚举）。
pub fn denied(id: &str, message: &str) -> Value {
    json!({
        "type": "file_io_response",
        "requestId": id,
        "error": { "code": "cancelled", "message": message }
    })
}

fn read_reply(id: &str, path: &str, request: &Value) -> Value {
    let max_bytes = request
        .get("maxBytes")
        .and_then(|v| v.as_u64())
        .unwrap_or(1024 * 1024) as usize;
    match read_file(path, max_bytes) {
        Ok(text) => {
            let text = slice_lines(
                &text,
                request.get("line").and_then(|v| v.as_u64()),
                request.get("limit").and_then(|v| v.as_u64()),
            );
            json!({ "type": "file_io_response", "requestId": id, "result": { "content": text } })
        }
        Err(error) => denied(id, &crate::itext!("读取失败：{error}")),
    }
}

fn read_file(path: &str, max_bytes: usize) -> std::io::Result<String> {
    let bytes = std::fs::read(path)?;
    let take = bytes.len().min(max_bytes);
    Ok(String::from_utf8_lossy(&bytes[..take]).to_string())
}

fn write_file(path: &str, content: &str) -> std::io::Result<()> {
    if let Some(parent) = Path::new(path).parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    std::fs::write(path, content)
}

/// 内核的行范围语义：line 是 1-based 起始行，limit 是行数。
pub fn slice_lines(text: &str, line: Option<u64>, limit: Option<u64>) -> String {
    if line.is_none() && limit.is_none() {
        return text.to_string();
    }
    let start = line.unwrap_or(1).max(1) as usize - 1;
    let take = limit.map(|n| n.max(1) as usize).unwrap_or(usize::MAX);
    text.lines()
        .skip(start)
        .take(take)
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 配置帧按档位声明读写能力() {
        assert_eq!(
            configure_frame(Tier::ReadOnly),
            json!({"type":"configure_file_io","readText":true,"writeText":false})
        );
        assert_eq!(
            configure_frame(Tier::Write),
            json!({"type":"configure_file_io","readText":true,"writeText":true})
        );
        // 询问档也要声明可写，否则内核根本不会把写请求派过来
        assert_eq!(configure_frame(Tier::Ask)["writeText"], json!(true));
        assert!(Tier::Ask.needs_approval() && !Tier::Write.needs_approval());
    }

    #[test]
    fn 只读档拒绝写入但照样读() {
        let write_req = json!({"type":"file_io_request","requestId":"w1","operation":"write_text_file","path":"x.txt","content":"hi"});
        let denied_reply = reply(&write_req, Tier::ReadOnly).expect("要应答");
        assert_eq!(denied_reply["error"]["code"], "cancelled");
        assert!(denied_reply.get("result").is_none());

        // 用绝对路径读本 crate 的 Cargo.toml（内核给的路径本来就是绝对路径）
        let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        let read_req = json!({"type":"file_io_request","requestId":"r1","operation":"read_text_file","path":manifest.to_string_lossy(),"maxBytes":4096});
        let read_reply = reply(&read_req, Tier::ReadOnly).expect("要应答");
        let content = read_reply["result"]["content"].as_str().unwrap_or_default();
        assert!(content.contains("rpiforge-ui"), "读到的应是本 crate 的 Cargo.toml：{content:.40}");
    }

    #[test]
    fn 可写档真的落盘并回空对象() {
        let dir = std::env::temp_dir().join("rpiforge-fileio-test");
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("hello.txt");
        let request = json!({
            "type": "file_io_request",
            "requestId": "w2",
            "operation": "write_text_file",
            "path": path.to_string_lossy(),
            "content": "写进去了"
        });
        let write_reply = reply(&request, Tier::Write).expect("要应答");
        assert_eq!(write_reply["result"], json!({}), "写的应答 result 必须是空对象");
        assert_eq!(std::fs::read_to_string(&path).unwrap_or_default(), "写进去了");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn 行范围按_1based_切() {
        assert_eq!(slice_lines("a\nb\nc\nd", Some(2), Some(2)), "b\nc");
        assert_eq!(slice_lines("a\nb\nc", Some(3), None), "c");
        assert_eq!(slice_lines("a\nb\nc", None, Some(1)), "a");
        assert_eq!(slice_lines("a\nb\nc", None, None), "a\nb\nc");
    }

    #[test]
    fn 不认识的帧与操作都不瞎回() {
        assert!(reply(&json!({"type":"message_update"}), Tier::Write).is_none());
        let weird = json!({"type":"file_io_request","requestId":"x","operation":"delete_file","path":"a"});
        assert_eq!(reply(&weird, Tier::Write).unwrap()["error"]["code"], "cancelled");
    }
}
