//! Aux（辅助模型）：用一个小模型给会话起标题。
//!
//! 内核 v0.36.0 没有「生成标题」命令，壳的标题原本靠首条消息截断（titles.json 覆盖）。
//! 这里补的是 Web 侧 Aux 的一条真实用途：拿辅助模型把首条需求压成一行标题。
//!
//! 传输刻意写死成 \`http://\`：本机的 provider（127.0.0.1:8081 / 192.168.1.227:18080）都是明文 HTTP，
//! 而 https 要 TLS 栈——为了一条标题引入整个 TLS 依赖不值得，界面如实写「只支持 http 端点」，
//! 不做点了没反应的假支持。请求在后台线程里跑，绝不在绘制线程等网络。

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::time::Duration;

/// 标题长度上限（字符），超过就截断——标题是列表里的一行，不是摘要
pub const TITLE_CHARS: usize = 24;

/// 辅助模型配置（写 ui.json 的 aux 键）
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AuxConfig {
    pub on: bool,
    pub provider: String,
    pub model_id: String,
}

impl AuxConfig {
    pub fn ready(&self) -> bool {
        !self.provider.is_empty() && !self.model_id.is_empty()
    }

    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({ "on": self.on, "provider": self.provider, "modelId": self.model_id })
    }

    pub fn from_json(value: &serde_json::Value) -> Self {
        Self {
            on: value.get("on").and_then(|v| v.as_bool()).unwrap_or(false),
            provider: value.get("provider").and_then(|v| v.as_str()).unwrap_or_default().to_string(),
            model_id: value.get("modelId").and_then(|v| v.as_str()).unwrap_or_default().to_string(),
        }
    }
}

/// 发给模型的指令（短、明确、只要一行标题）
pub fn instruction(prompt: &str) -> String {
    format!(
        "用不超过 12 个字概括下面这条需求的标题，只输出标题本身，不要标点解释：\n{}",
        prompt.trim()
    )
}

/// OpenAI 兼容的 chat/completions 请求体
pub fn request_body(model_id: &str, prompt: &str) -> serde_json::Value {
    serde_json::json!({
        "model": model_id,
        "messages": [{ "role": "user", "content": instruction(prompt) }],
        "max_tokens": 64,
        "stream": false,
    })
}

/// HTTP/1.1 请求串（\`Host\` 取 baseUrl 的 authority）
pub fn request_text(host: &str, path: &str, api_key: &str, body: &str) -> String {
    format!(
        "POST {path} HTTP/1.1\r\nHost: {host}\r\nContent-Type: application/json\r\nAuthorization: Bearer {api_key}\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n{body}",
        len = body.len()
    )
}

/// 把 baseUrl 拆成 (host:port, path)，只认 http://
pub fn endpoint(base_url: &str) -> Option<(String, String)> {
    let rest = base_url.trim().strip_prefix("http://")?;
    let authority = rest.split('/').next()?.to_string();
    if authority.is_empty() {
        return None;
    }
    let path = rest[authority.len()..].trim_end_matches('/');
    let path = if path.is_empty() { String::new() } else { path.to_string() };
    Some((authority, format!("{path}/chat/completions")))
}

/// 从响应里取 models 的正文：跳过头、处理 chunked、取第一个 JSON 的 choices[0].message.content
pub fn parse_content(response: &str) -> Option<String> {
    let (headers, body) = match response.split_once("\r\n\r\n") {
        Some((headers, body)) => (headers, body),
        None => ("", response),
    };
    let body = if headers.to_ascii_lowercase().contains("transfer-encoding: chunked") {
        dechunk(body)
    } else {
        body.to_string()
    };
    let start = body.find('{')?;
    let value: serde_json::Value = serde_json::from_str(&body[start..]).ok()?;
    let content = value
        .get("choices")?
        .get(0)?
        .get("message")?
        .get("content")?
        .as_str()?
        .to_string();
    Some(content)
}

/// chunked 解包（够用就行：十六进制长度行 + 数据块，长度 0 结束）
pub fn dechunk(body: &str) -> String {
    let mut out = String::new();
    let mut rest = body;
    loop {
        let Some((line, tail)) = rest.split_once("\r\n") else {
            break;
        };
        let size = usize::from_str_radix(line.trim().split(';').next().unwrap_or(""), 16).unwrap_or(0);
        if size == 0 || tail.len() < size {
            out.push_str(&tail[..tail.len().min(size)]);
            break;
        }
        out.push_str(&tail[..size]);
        rest = tail[size..].trim_start_matches("\r\n");
    }
    out
}

/// 模型给的东西压成一行标题：去引号、去「标题：」前缀、折叠空白、按字符截断
pub fn tidy_title(raw: &str) -> String {
    let line = raw
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("");
    let line = line.trim_matches(|c: char| c == '"' || c == '\'' || c == '「' || c == '」' || c == '：' || c == ':');
    let line = line.trim_start_matches("标题").trim_start_matches('：').trim_start_matches(':').trim();
    let collapsed = line.split_whitespace().collect::<Vec<_>>().join(" ");
    collapsed.chars().take(TITLE_CHARS).collect()
}

/// 真的发一次请求（后台线程里调）。超时 20 秒，失败照实返回原因。
pub fn fetch_title(base_url: &str, api_key: &str, model_id: &str, prompt: &str) -> Result<String, String> {
    let (authority, path) = endpoint(base_url).ok_or_else(|| "辅助模型端点不是 http:// （https 需要 TLS 栈，本机未支持）".to_string())?;
    let body = request_body(model_id, prompt).to_string();
    let request = request_text(&authority, &path, api_key, &body);
    let mut stream = TcpStream::connect(&authority).map_err(|e| format!("连不上 {authority}：{e}"))?;
    stream.set_read_timeout(Some(Duration::from_secs(20))).ok();
    stream.set_write_timeout(Some(Duration::from_secs(10))).ok();
    stream.write_all(request.as_bytes()).map_err(|e| e.to_string())?;
    let mut response = String::new();
    stream.read_to_string(&mut response).map_err(|e| e.to_string())?;
    let content = parse_content(&response).ok_or_else(|| {
        let head: String = response.lines().take(3).collect::<Vec<_>>().join(" / ");
        if head.is_empty() {
            "辅助模型没有回包".to_string()
        } else {
            format!("辅助模型回包看不懂：{head}")
        }
    })?;
    let title = tidy_title(&content);
    if title.is_empty() {
        Err("辅助模型给了空标题".to_string())
    } else {
        Ok(title)
    }
}

/// 起一条生成标题的后台任务：跑完写 titles.json，并把结果写进通知中心。
pub fn spawn_title_job(
    session_dir: PathBuf,
    session_id: String,
    base_url: String,
    api_key: String,
    model_id: String,
    prompt: String,
    shared: Option<crate::state::Shared>,
) {
    fn notify(shared: &Option<crate::state::Shared>, text: String) {
        if let Some(shared) = shared {
            if let Ok(mut guard) = shared.lock() {
                guard.control.notify(text);
            }
        }
    }
    let shared_for_thread = shared.clone();
    let spawned = std::thread::Builder::new().name("rpiforge-aux-title".into()).spawn(move || {
        match fetch_title(&base_url, &api_key, &model_id, &prompt) {
            Ok(title) => match crate::sessions::save_title(&session_dir, &session_id, &title) {
                Ok(()) => notify(&shared_for_thread, format!("辅助模型已改标题：{title}")),
                Err(error) => notify(&shared_for_thread, format!("标题写不进去：{error}")),
            },
            Err(error) => notify(&shared_for_thread, format!("辅助模型失败：{error}")),
        }
    });
    if spawned.is_err() {
        notify(&shared, "辅助模型线程起不来".to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 端点只认_http_并拼出_completions_路径() {
        assert_eq!(
            endpoint("http://127.0.0.1:8081/v1"),
            Some(("127.0.0.1:8081".to_string(), "/v1/chat/completions".to_string()))
        );
        assert_eq!(
            endpoint("http://192.168.1.227:18080/v1/"),
            Some(("192.168.1.227:18080".to_string(), "/v1/chat/completions".to_string()))
        );
        assert!(endpoint("https://api.deepseek.com/v1").is_none());
    }

    #[test]
    fn 请求串带授权与长度() {
        let body = request_body("m1", "重构登录").to_string();
        let text = request_text("127.0.0.1:8081", "/v1/chat/completions", "k-1", &body);
        assert!(text.starts_with("POST /v1/chat/completions HTTP/1.1\r\n"));
        assert!(text.contains("Host: 127.0.0.1:8081\r\n"));
        assert!(text.contains("Authorization: Bearer k-1\r\n"));
        assert!(text.contains(&format!("Content-Length: {}\r\n", body.len())));
    }

    #[test]
    fn 解析_chunked_响应拿到正文() {
        let body = "{\"choices\":[{\"message\":{\"content\":\"修登录\"}}]}";
        let chunked = format!("{:x}\r\n{}\r\n0\r\n\r\n", body.len(), body);
        let response = format!(
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n{chunked}"
        );
        assert_eq!(parse_content(&response).as_deref(), Some("修登录"));
    }

    #[test]
    fn 标题被压成一行并截断() {
        assert_eq!(tidy_title("  \"标题：重构登录模块\"\n"), "重构登录模块");
        assert_eq!(tidy_title("  多个   空格  "), "多个 空格");
        assert_eq!(tidy_title(&"很长".repeat(20)).chars().count(), TITLE_CHARS);
        assert_eq!(tidy_title("   "), "");
    }
}
