//! 浏览器能力（壳侧，最小可用）：真去抓页面折成文本 + 用系统浏览器打开链接。
//!
//! 为什么不是「内嵌浏览器」：egui 栈里没有 webview，也没有浏览器驱动宿主，
//! 做不了点击/输入这类交互。能做到且真有用的是**读取**：
//!   browser_read { url }  → 抓 HTML，去脚本样式标签，折成纯文本（给模型看）
//!   browser_open { url }  → 交给系统默认浏览器打开（与 desktop_open_url 同实现）
//!
//! 交互（点击 / 输入）仍然没有宿主：界面上如实写「未接」，不摆假开关。

use serde_json::{json, Value};

pub const TOOL_READ: &str = "browser_read";
pub const TOOL_OPEN: &str = "browser_open";

/// 折出来的正文上限（字符）：一次塞给模型太多没有意义，也烧 token
pub const TEXT_LIMIT: usize = 8000;

pub fn definitions() -> Value {
    json!([
        {
            "name": TOOL_READ,
            "description": "抓取一个 http(s) 页面并返回可读正文（去掉脚本、样式与标签）。只读，不执行页面里的交互。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "url": { "type": "string", "description": "要读取的 http(s) 链接" }
                },
                "required": ["url"],
                "additionalProperties": false
            }
        },
        {
            "name": TOOL_OPEN,
            "description": "用系统默认浏览器打开一个 http(s) 链接（不在壳内嵌页面）。",
            "inputSchema": {
                "type": "object",
                "properties": { "url": { "type": "string", "description": "要打开的 http(s) 链接" } },
                "required": ["url"],
                "additionalProperties": false
            }
        }
    ])
}

pub fn handles(name: &str) -> bool {
    name == TOOL_READ || name == TOOL_OPEN
}

pub fn execute(name: &str, arguments: &Value) -> Result<String, String> {
    let url = arguments.get("url").and_then(|v| v.as_str()).unwrap_or_default().trim();
    if url.is_empty() {
        return Err(crate::itext!("{name} 需要 url", name = name));
    }
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err("只支持 http(s) 链接".to_string());
    }
    match name {
        TOOL_READ => fetch_text(url),
        TOOL_OPEN => {
            crate::desktop::open_url(url)?;
            Ok(crate::itext!("已在系统浏览器打开：{url}"))
        }
        other => Err(crate::itext!("不认识的浏览器工具：{other}", other = other)),
    }
}

/// 按内核要求的形状包一条 external_tool_response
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

/// 设置页「试读一个链接」：后台抓，结果进通知中心（不在绘制线程等网络）
pub fn fetch_async(url: String, shared: Option<crate::state::Shared>) {
    let shared_for_thread = shared.clone();
    let spawned = std::thread::Builder::new().name("rpiforge-browser-read".into()).spawn(move || {
        let text = match fetch_text(&url) {
            Ok(text) => {
                let preview: String = text.chars().take(120).collect();
                crate::itext!("读到了：{preview}…", preview = preview)
            }
            Err(error) => crate::itext!("读取失败：{error}"),
        };
        if let Some(shared) = shared_for_thread {
            if let Ok(mut guard) = shared.lock() {
                guard.control.notify(text);
            }
        }
    });
    if spawned.is_err() {
        if let Some(shared) = shared {
            if let Ok(mut guard) = shared.lock() {
                guard.control.notify(crate::i18n::t("浏览器读取线程起不来").to_string());
            }
        }
    }
}

/// 真抓一次页面并折成文本
pub fn fetch_text(url: &str) -> Result<String, String> {
    let builder = reqwest::blocking::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(8))
        .timeout(std::time::Duration::from_secs(25))
        .user_agent("RPiForge-shell/0.1 (+browser_read)");
    // 本地 / 内网页面不走系统代理（代理一拒就成了「连不上」，与 provider 探测同一个坑）
    let builder = if crate::envprobe::local_url(url) {
        builder.no_proxy()
    } else {
        builder
    };
    let client = builder.build().map_err(|error| error.to_string())?;
    let response = client.get(url).send().map_err(|error| crate::auxmodel::friendly(&error))?;
    let status = response.status();
    let body = response.text().map_err(|error| crate::auxmodel::friendly(&error))?;
    if !status.is_success() {
        return Err(format!("HTTP {}", status.as_u16()));
    }
    let title = page_title(&body).unwrap_or_default();
    let text = html_to_text(&body);
    if text.trim().is_empty() {
        return Err("页面没有可读正文（可能需要 JS 渲染，壳不会执行脚本）".to_string());
    }
    let mut out = String::new();
    if !title.is_empty() {
        out.push_str(&format!("# {title}\n"));
    }
    out.push_str(&text);
    Ok(out)
}

/// <title>…</title>
pub fn page_title(html: &str) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    let start = lower.find("<title")?;
    let open_end = lower[start..].find('>')? + start + 1;
    let end = lower[open_end..].find("</title>")? + open_end;
    let title = collapse(&decode_entities(&html[open_end..end]));
    (!title.is_empty()).then_some(title)
}

/// HTML → 纯文本：丢掉 script/style/noscript/svg，块级标签换行，其余标签剔除，
/// 实体解码、空白折叠，最后按字符上限截断。
pub fn html_to_text(html: &str) -> String {
    let mut out = String::with_capacity(html.len() / 2);
    let lower = html.to_ascii_lowercase();
    let mut i = 0usize;
    while i < html.len() {
        if html.as_bytes()[i] == b'<' && i + 1 < html.len() {
            // 跳过整段 script/style/noscript/svg
            let mut skipped = false;
            for tag in ["script", "style", "noscript", "svg"] {
                if lower[i..].starts_with(&format!("<{tag}")) {
                    let close = format!("</{tag}");
                    match lower[i..].find(&close) {
                        Some(offset) => {
                            let after = i + offset;
                            i = lower[after..].find('>').map(|end| after + end + 1).unwrap_or(html.len());
                        }
                        None => i = html.len(),
                    }
                    skipped = true;
                    break;
                }
            }
            if skipped {
                continue;
            }
            // 块级标签落一个换行，行内标签直接剔除
            let end = lower[i..].find('>').map(|end| i + end + 1).unwrap_or(html.len());
            let tag = &lower[i..end.min(lower.len())];
            if ["<p", "<br", "<div", "<li", "<h1", "<h2", "<h3", "<h4", "<tr", "<section", "<article"]
                .iter()
                .any(|prefix| tag.starts_with(prefix))
            {
                out.push('\n');
            } else if tag.starts_with("</p") || tag.starts_with("</div") || tag.starts_with("</li") {
                out.push('\n');
            }
            i = end;
            continue;
        }
        // 取一段文本直到下一个标签
        let next = html[i..].find('<').map(|offset| i + offset).unwrap_or(html.len());
        out.push_str(&decode_entities(&html[i..next]));
        i = next;
    }
    let collapsed = collapse(&out);
    collapsed.chars().take(TEXT_LIMIT).collect()
}

fn collapse(text: &str) -> String {
    let mut lines: Vec<String> = Vec::new();
    for line in text.lines() {
        let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if line.is_empty() {
            if lines.last().map(|last| !last.is_empty()).unwrap_or(false) {
                lines.push(String::new());
            }
        } else {
            lines.push(line);
        }
    }
    lines.join("\n").trim().to_string()
}

/// 只处理最常见的几个实体（够读文档，不做完整 HTML 解析）
pub fn decode_entities(text: &str) -> String {
    text.replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&mdash;", "—")
        .replace("&hellip;", "…")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 抓正文丢掉脚本与样式() {
        let html = r#"<html><head><title>文档 &amp; 标题</title>
            <style>body{color:red}</style><script>var a=1;</script></head>
            <body><h1>第一节</h1><p>正文<br>第二行</p><noscript>x</noscript></body></html>"#;
        assert_eq!(page_title(html).as_deref(), Some("文档 & 标题"));
        let text = html_to_text(html);
        assert!(text.contains("第一节"), "{text}");
        assert!(text.contains("正文\n第二行"), "{text}");
        assert!(!text.contains("color:red") && !text.contains("var a=1"), "{text}");
        assert!(!text.contains('x'), "{text}");
        assert!(!text.contains('<'), "{text}");
    }

    #[test]
    fn 长度上限与实体解码() {
        let long = format!("<p>{}</p>", "字".repeat(20000));
        assert_eq!(html_to_text(&long).chars().count(), TEXT_LIMIT);
        assert_eq!(decode_entities("&lt;a&gt; &amp; &quot;b&quot;"), "<a> & \"b\"");
    }

    #[test]
    fn 只接_http_链接() {
        assert!(execute(TOOL_READ, &json!({ "url": "file:///etc/passwd" })).is_err());
        assert!(execute(TOOL_READ, &json!({})).is_err());
        assert!(!handles("desktop_notify") && handles(TOOL_READ) && handles(TOOL_OPEN));
    }
}
