//! rpi RPC 的帧形状。
//!
//! 上游定义在 `core/pi-rust/crates/rpi-cli/src/rpc/protocol.rs`：stdin 每行一个命令对象
//! （`{ id?, type, ... }`），stdout 每行一个帧，三种形态：
//!
//! - `{"type":"ready", …}`：启动就绪，自报 `piCompatibilityTarget` / `supportedCommands` / `supportedEvents`
//! - `{"type":"response","id":…,"status":"ok"|"error",…}`：命令响应
//! - 其余（`message_update` 等）：事件流
//!
//! 这里只做**形状描述**，不认识具体命令语义。命令集合会随上游长，把语义一条条抄进来
//! 只会变成第二份 protocol.rs，且必然漂移。判定「会不会」一律以 ready 帧自报为准。

use serde_json::Value;

/// 上游 `PI_BASELINE`。与 `scripts/check-core.sh` 里的期望值必须一致。
pub const PI_BASELINE: &str = "1.2.0";

/// 与上游 `MAX_FRAME_BYTES` 一致：超长帧直接丢，不把内存交给对端决定。
pub const MAX_FRAME_BYTES: usize = 4 * 1024 * 1024;

/// 实测：内核在**没有凭据**时直接退出（exit 2），连 ready 帧都不发，stderr 给
/// "No API key. Set one of: …"。所以「没收到 ready」不能一律当超时，必须把
/// 子进程的 stderr 带回去，否则用户只看到一句 30 秒超时。

#[derive(Debug, Clone, PartialEq)]
pub enum Frame {
    Ready(Ready),
    Response(Response),
    /// 事件帧：字段由上游定义，原样透传。壳只按 `type` 分流，不猜字段。
    Event(Value),
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Ready {
    /// 上游自报兼容的 Pi 基线；缺省回落 `PI_BASELINE`。
    pub pi_baseline: String,
    pub supported_commands: Vec<String>,
    pub supported_events: Vec<String>,
    /// 原始帧：上游加字段时壳不用改结构体。
    pub raw: Value,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Response {
    pub id: Option<Value>,
    pub ok: bool,
    pub command: Option<String>,
    /// `result` 优先，回落 `data`（老客户端兼容字段）。
    pub result: Value,
    pub error: Value,
}

impl Ready {
    pub fn supports_command(&self, name: &str) -> bool {
        self.supported_commands.iter().any(|entry| entry == name)
    }

    pub fn supports_event(&self, name: &str) -> bool {
        self.supported_events.iter().any(|entry| entry == name)
    }
}

/// 解析一行 stdout。空行、非 JSON、非对象、缺 `type`、超长帧一律 `None`：
/// 上游可能打印日志，客户端不能因为一行杂音就崩。
pub fn parse_frame(line: &str) -> Option<Frame> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_FRAME_BYTES {
        return None;
    }
    let parsed: Value = serde_json::from_str(trimmed).ok()?;
    let object = parsed.as_object()?;
    let kind = object.get("type")?.as_str()?;

    match kind {
        "ready" => Some(Frame::Ready(Ready {
            pi_baseline: object
                .get("piCompatibilityTarget")
                .and_then(Value::as_str)
                .filter(|value| !value.trim().is_empty())
                .unwrap_or(PI_BASELINE)
                .to_string(),
            supported_commands: read_string_array(object.get("supportedCommands")),
            supported_events: read_string_array(object.get("supportedEvents")),
            raw: parsed.clone(),
        })),
        "response" => {
            let status_error = object.get("status").and_then(Value::as_str) == Some("error");
            // 新字段 success 与 status 不一致时以 status 为准。
            let ok = !status_error;
            Some(Frame::Response(Response {
                id: object.get("id").cloned(),
                ok,
                command: object
                    .get("command")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                result: object
                    .get("result")
                    .cloned()
                    .or_else(|| object.get("data").cloned())
                    .unwrap_or(Value::Null),
                error: object.get("error").cloned().unwrap_or(Value::Null),
            }))
        }
        _ => Some(Frame::Event(parsed)),
    }
}

fn read_string_array(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// 从 `message_update` 事件里取文本增量。
///
/// 上游放在 `assistantMessageEvent`（`{type:"text_delta",delta}`），同时为便于单层解析
/// 在帧顶层重复一份 `eventType`/`delta`。非文本增量返回 `None`。
pub fn read_text_delta(event: &Value) -> Option<&str> {
    // 嵌套位置缺席不是错误：上游在帧顶层也重复了一份。
    if let Some(inner) = event.get("assistantMessageEvent") {
        if inner.get("type").and_then(Value::as_str) == Some("text_delta") {
            if let Some(delta) = inner.get("delta").and_then(Value::as_str) {
                return Some(delta);
            }
        }
    }
    if event.get("eventType").and_then(Value::as_str) == Some("text_delta") {
        return event.get("delta").and_then(Value::as_str);
    }
    None
}

/// 思考增量（内核 assistantMessageEvent.type = thinking_delta）。
/// 之前这条增量被丢掉，界面上就等于「没有思考过程」——不是内核没给。
pub fn read_thinking_delta(event: &Value) -> Option<&str> {
    if let Some(inner) = event.get("assistantMessageEvent") {
        if inner.get("type").and_then(Value::as_str) == Some("thinking_delta") {
            if let Some(delta) = inner.get("delta").and_then(Value::as_str) {
                return Some(delta);
            }
        }
    }
    if event.get("eventType").and_then(Value::as_str) == Some("thinking_delta") {
        return event.get("delta").and_then(Value::as_str);
    }
    None
}

/// 把上游 error 字段压成一句人能看懂的原因。
pub fn describe_error(error: &Value) -> String {
    match error {
        Value::Null => "未知错误".to_string(),
        Value::String(text) => text.clone(),
        Value::Object(object) => object
            .get("message")
            .and_then(Value::as_str)
            .or_else(|| object.get("detail").and_then(Value::as_str))
            .map(str::to_string)
            .unwrap_or_else(|| error.to_string()),
        other => other.to_string(),
    }
}
