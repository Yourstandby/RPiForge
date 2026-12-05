//! Aux（辅助模型）：用一个小模型给会话起标题。
//!
//! 内核 v0.36.0 没有「生成标题」命令，壳的标题原本靠首条消息截断（titles.json 覆盖）。
//! 这里补的是 Web 侧 Aux 的一条真实用途：拿辅助模型把首条需求压成一行标题。
//!
//! HTTP 走 reqwest（blocking + rustls）：http 与 https 端点都能用，跟 Web 侧支持的
//! OpenAI 兼容服务完全一致。请求在后台线程里跑，绝不在绘制线程等网络。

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

/// 拼出完整 URL（http / https 都行，末尾斜杠归一）
pub fn completions_url(base_url: &str) -> String {
    format!("{}/chat/completions", base_url.trim().trim_end_matches('/'))
}

/// 网络错误翻成人话：超时 / 连不上 / 其它
pub fn friendly(error: &reqwest::Error) -> String {
    if error.is_timeout() {
        "请求超时".to_string()
    } else if error.is_connect() {
        crate::itext!("连不上：{error}", error = error)
    } else if error.is_decode() {
        crate::itext!("回包解不开：{error}", error = error)
    } else {
        error.to_string()
    }
}

/// 从响应体里取 choices[0].message.content（reqwest 已解压/解码，不含 chunked 头）
pub fn parse_content(body: &str) -> Option<String> {
    let start = body.find('{')?;
    let value: serde_json::Value = serde_json::from_str(&body[start..]).ok()?;
    value.get("choices")?.get(0)?.get("message")?.get("content")?.as_str().map(str::to_string)
}

/// 模型给的东西压成一行标题：去引号、去「标题：」前缀、折叠空白、按字符截断
pub fn tidy_title(raw: &str) -> String {
    let line = raw.lines().map(str::trim).find(|line| !line.is_empty()).unwrap_or("");
    let line = line.trim_matches(|c: char| {
        c == '"' || c == '\'' || c == '「' || c == '」' || c == '：' || c == ':'
    });
    let line = line.trim_start_matches("标题").trim_start_matches('：').trim_start_matches(':').trim();
    let collapsed = line.split_whitespace().collect::<Vec<_>>().join(" ");
    collapsed.chars().take(TITLE_CHARS).collect()
}

/// 真的发一次请求（后台线程里调）。超时 30 秒，失败照实返回原因。
pub fn fetch_title(
    base_url: &str,
    api_key: &str,
    model_id: &str,
    prompt: &str,
) -> Result<String, String> {
    if base_url.trim().is_empty() {
        return Err("provider 没有 baseUrl".to_string());
    }
    // no_proxy：本地 / 内网 provider 不该走系统代理（否则代理一拒就变成「连不上」，
    // 把「模型服务没开」误报成「网络有问题」——踩过）。
    let client = reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(30))
        .no_proxy()
        .build()
        .map_err(|error| error.to_string())?;
    let mut request = client.post(completions_url(base_url)).json(&request_body(model_id, prompt));
    if !api_key.is_empty() {
        request = request.bearer_auth(api_key);
    }
    let response = request.send().map_err(|error| friendly(&error))?;
    let status = response.status();
    let body = response.text().map_err(|error| friendly(&error))?;
    if !status.is_success() {
        let first = body.lines().next().unwrap_or("").chars().take(120).collect::<String>();
        return Err(format!("HTTP {}：{first}", status.as_u16()));
    }
    let content = parse_content(&body).unwrap_or_else(|| {
        let head: String = body.chars().take(120).collect();
        crate::itext!("回包看不懂：{head}", head = head)
    });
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
                Ok(()) => notify(&shared_for_thread, crate::itext!("辅助模型已改标题：{title}")),
                Err(error) => notify(&shared_for_thread, crate::itext!("标题写不进去：{error}")),
            },
            Err(error) => notify(&shared_for_thread, crate::itext!("辅助模型失败：{error}")),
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
    fn 拼_url_归一末尾斜杠() {
        assert_eq!(
            completions_url("http://127.0.0.1:8081/v1"),
            "http://127.0.0.1:8081/v1/chat/completions"
        );
        assert_eq!(
            completions_url("https://api.deepseek.com/v1/"),
            "https://api.deepseek.com/v1/chat/completions"
        );
    }

    #[test]
    fn 请求体带模型与指令() {
        let body = request_body("m1", "重构登录");
        assert_eq!(body["model"], "m1");
        assert_eq!(body["stream"], false);
        assert!(body["messages"][0]["content"].as_str().unwrap().contains("重构登录"));
    }

    #[test]
    fn 解析响应拿到正文() {
        let body = "{\"choices\":[{\"message\":{\"content\":\"修登录\"}}]}";
        assert_eq!(parse_content(body).as_deref(), Some("修登录"));
        assert!(parse_content("{\"error\":\"x\"}").is_none());
        assert!(parse_content("not json").is_none());
    }

    #[test]
    fn 标题被压成一行并截断() {
        assert_eq!(tidy_title("  \"标题：重构登录模块\"\n"), "重构登录模块");
        assert_eq!(tidy_title("  多个   空格  "), "多个 空格");
        assert_eq!(tidy_title(&"很长".repeat(20)).chars().count(), TITLE_CHARS);
        assert_eq!(tidy_title("   "), "");
    }
}
