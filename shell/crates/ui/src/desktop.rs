//! 桌面集成工具宿主：内核把「打开链接 / 读写剪贴板 / 提示」这类活派给壳，
//! 壳真的去做，并按 rpc/external_tools.rs 的校验形状回包。
//!
//! 为什么这几个工具：内核自带 bash/edit/write，真正的缺口是**桌面集成**——
//! 打开系统默认浏览器、读写系统剪贴板、给个提示。这些只有壳能做。
//!
//! 回包形状（来自 rpc/external_tools.rs::validate_result / decode_content）：
//!   成功 {"type":"external_tool_response","requestId":..,"result":{"content":[{"type":"text","text":".."}]}}
//!   失败 {"type":"external_tool_response","requestId":..,"error":".."}（error 必须是字符串）
//!   拒绝 {"type":"external_tool_response","requestId":..,"cancelled":true}
//!
//! 权限：只读档一个都不执行；可写档直接执行；询问档先入队等人点。

use serde_json::{json, Value};
use std::process::{Command, Stdio};

/// 工具定义（发给内核 configure_external_tools）。schema 必须合法 JSON Schema。
pub fn definitions() -> Value {
    json!([
        {
            "name": "desktop_open_url",
            "description": "在系统默认浏览器里打开一个 http(s) 链接，返回是否已发起。",
            "inputSchema": {
                "type": "object",
                "properties": { "url": { "type": "string", "description": "要打开的 http(s) 链接" } },
                "required": ["url"],
                "additionalProperties": false
            }
        },
        {
            "name": "desktop_clipboard_read",
            "description": "读取系统剪贴板里的纯文本。",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
        },
        {
            "name": "desktop_clipboard_write",
            "description": "把纯文本写入系统剪贴板。",
            "inputSchema": {
                "type": "object",
                "properties": { "text": { "type": "string" } },
                "required": ["text"],
                "additionalProperties": false
            }
        },
        {
            "name": "desktop_notify",
            "description": "在应用内提示一行消息并响一声系统提示音。",
            "inputSchema": {
                "type": "object",
                "properties": { "message": { "type": "string" } },
                "required": ["message"],
                "additionalProperties": false
            }
        }
    ])
}

/// 声明我们提供哪些外部工具。不发这条，内核不会把外部工具请求派过来。
pub fn configure_frame() -> Value {
    // 桌面四件 + MCP 两件（mcp_servers / mcp_call）一起声明：MCP server 是壳自己起的，
    // 工具清单由 mcp_call 动态转发，所以不需要在 server 变化时重新 configure。
    let mut tools = definitions();
    for extra in [
        crate::mcp::definitions(),
        crate::browser::definitions(),
        crate::browser_cdp::definitions(),
    ] {
        if let (Some(list), Some(more)) = (tools.as_array_mut(), extra.as_array().cloned()) {
            list.extend(more);
        }
    }
    json!({ "type": "configure_external_tools", "tools": tools })
}

pub fn is_request(value: &Value) -> bool {
    value.get("type").and_then(|v| v.as_str()) == Some("external_tool_request")
}

/// 执行一个工具调用。返回给人/模型看的文本。
pub fn execute(name: &str, arguments: &Value) -> Result<String, String> {
    match name {
        "desktop_open_url" => {
            let url = arguments.get("url").and_then(|v| v.as_str()).unwrap_or_default();
            open_url(url)
        }
        "desktop_clipboard_read" => clipboard_read().map(|text| {
            if text.trim().is_empty() {
                "（剪贴板是空的）".to_string()
            } else {
                text
            }
        }),
        "desktop_clipboard_write" => {
            let text = arguments.get("text").and_then(|v| v.as_str()).unwrap_or_default();
            clipboard_write(text).map(|_| format!("已写入剪贴板（{} 字符）", text.chars().count()))
        }
        "desktop_notify" => {
            let message = arguments.get("message").and_then(|v| v.as_str()).unwrap_or_default();
            crate::controls::beep();
            Ok(format!("已提示：{message}"))
        }
        other => Err(format!("没有这个桌面工具：{other}")),
    }
}

/// 按请求造回包：执行成功给 result，失败给 error（内核要求 error 是字符串）。
pub fn reply_for(request: &Value) -> Value {
    let id = request.get("requestId").and_then(|v| v.as_str()).unwrap_or_default().to_string();
    let name = request.get("toolName").and_then(|v| v.as_str()).unwrap_or_default();
    let arguments = request.get("arguments").cloned().unwrap_or_else(|| json!({}));
    match execute(name, &arguments) {
        Ok(text) => result_reply(&id, &text),
        Err(message) => error_reply(&id, &message),
    }
}

pub fn result_reply(id: &str, text: &str) -> Value {
    json!({
        "type": "external_tool_response",
        "requestId": id,
        "result": { "content": [ { "type": "text", "text": text } ] }
    })
}

pub fn error_reply(id: &str, message: &str) -> Value {
    json!({ "type": "external_tool_response", "requestId": id, "error": message })
}

pub fn open_url(url: &str) -> Result<String, String> {
    let trimmed = url.trim();
    if !(trimmed.starts_with("http://") || trimmed.starts_with("https://")) {
        return Err("只支持 http(s) 链接".to_string());
    }
    let status = if cfg!(windows) {
        Command::new("cmd").args(["/C", "start", "", trimmed]).stdout(Stdio::null()).stderr(Stdio::null()).status()
    } else if cfg!(target_os = "macos") {
        Command::new("open").arg(trimmed).status()
    } else {
        Command::new("xdg-open").arg(trimmed).status()
    }
    .map_err(|error| format!("起不了浏览器：{error}"))?;
    if status.success() {
        Ok(format!("已在默认浏览器打开 {trimmed}"))
    } else {
        Err(format!("浏览器返回状态 {status}"))
    }
}

fn clipboard_read() -> Result<String, String> {
    let mut command = if cfg!(windows) {
        let mut command = Command::new("powershell");
        command.args(["-NoProfile", "-NonInteractive", "-Command", "Get-Clipboard -Raw"]);
        command
    } else if cfg!(target_os = "macos") {
        Command::new("pbpaste")
    } else {
        let mut command = Command::new("xclip");
        command.args(["-selection", "clipboard", "-o"]);
        command
    };
    let output = command
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .map_err(|error| format!("读剪贴板失败：{error}"))?;
    if !output.status.success() {
        return Err("读剪贴板失败（系统命令返回非零）".to_string());
    }
    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}

fn clipboard_write(text: &str) -> Result<(), String> {
    // 文本走 base64 传参，避免引号/换行把 powershell 命令行搞坏
    let encoded = b64_encode(text.as_bytes());
    if cfg!(windows) {
        let script = format!(
            "[Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('{encoded}')) | Set-Clipboard"
        );
        let status = Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map_err(|error| format!("写剪贴板失败：{error}"))?;
        if status.success() {
            return Ok(());
        }
        return Err(format!("写剪贴板失败（状态 {status}）"));
    }
    let decoder = if cfg!(target_os = "macos") { "base64 -D" } else { "base64 -d" };
    let script = if cfg!(target_os = "macos") { "pbcopy" } else { "xclip -selection clipboard" };
    let command = format!("printf %s '{encoded}' | {decoder} | {script}");
    let status = Command::new("sh")
        .args(["-c", &command])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|error| format!("写剪贴板失败：{error}"))?;
    if status.success() { Ok(()) } else { Err(format!("写剪贴板失败（状态 {status}）")) }
}

/// 标准 base64（带 padding）。只为了把文本安全塞进命令行，不引依赖。
pub fn b64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[(triple >> 18) as usize & 63] as char);
        out.push(TABLE[(triple >> 12) as usize & 63] as char);
        if chunk.len() > 1 {
            out.push(TABLE[(triple >> 6) as usize & 63] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[triple as usize & 63] as char);
        } else {
            out.push('=');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 工具定义带_schema_且名字唯一() {
        let defs = definitions();
        let list = defs.as_array().expect("要是数组");
        assert_eq!(list.len(), 4);
        let mut names: Vec<&str> = Vec::new();
        for item in list {
            let name = item["name"].as_str().unwrap_or_default();
            assert!(!name.is_empty());
            assert!(item["description"].as_str().unwrap_or_default().len() > 4);
            assert!(item["inputSchema"]["type"].as_str() == Some("object"));
            names.push(name);
        }
        names.sort();
        names.dedup();
        assert_eq!(names.len(), 4, "工具名不能重复");
    }

    #[test]
    fn 回包形状符合内核校验() {
        let ok = result_reply("r1", "做完了");
        assert_eq!(ok["result"]["content"][0]["type"], "text");
        assert_eq!(ok["result"]["content"][0]["text"], "做完了");
        let bad = error_reply("r2", "出错了");
        assert!(bad["error"].is_string(), "内核要求 error 是字符串");
    }

    #[test]
    fn 只接受_http_链接() {
        assert!(open_url("file:///etc/passwd").is_err());
        assert!(open_url("javascript:alert(1)").is_err());
        assert!(execute("desktop_open_url", &json!({"url":"nope"})).is_err());
        assert!(execute("desktop_unknown", &json!({})).is_err());
    }

    #[test]
    fn base64_编码与已知向量一致() {
        assert_eq!(b64_encode(b""), "");
        assert_eq!(b64_encode(b"f"), "Zg==");
        assert_eq!(b64_encode(b"fo"), "Zm8=");
        assert_eq!(b64_encode(b"foo"), "Zm9v");
        // 标准 base64（URL-safe 会是 ...p2_，这里要的是标准表）
        assert_eq!(b64_encode("剪贴板".as_bytes()), "5Ymq6LS05p2/");
    }

    #[test]
    fn 提示工具不发外部命令() {
        let text = execute("desktop_notify", &json!({"message":"好了"})).expect("要成功");
        assert!(text.contains("好了"));
    }
}
