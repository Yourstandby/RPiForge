//! UI 状态：内核连接态 + 转录内容。
//!
//! 分两层：
//! - UiState 活在内核事件线程里（Arc<Mutex<...>>）
//! - Snapshot 每帧拷一份给绘制用——绘制过程不持锁，事件线程不会因为画一帧被卡住
//!
//! 默认态刻意等于「还没连上内核」：金图基线就是在没有内核的情况下抓的，
//! 所以 shot 模式不启动内核，画面必须仍然是「后台引擎启动中 + 发送已停用」。

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Instant;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Engine {
    /// 还没连上（金图基线就是这个状态）
    Connecting,
    Ready { model: String },
    Failed { reason: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    User,
    Assistant,
    Tool,
}

impl Role {
    pub fn label(self) -> &'static str {
        match self {
            Role::User => "你",
            Role::Assistant => "Pi",
            Role::Tool => "工具",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Message {
    pub role: Role,
    pub text: String,
}

pub struct UiState {
    pub engine: Engine,
    /// Arc 而不是 Vec：每帧快照只拷指针（O(1)），否则消息一多，光是 clone 就吃掉帧预算
    pub messages: Arc<Vec<Message>>,
    /// 正在流式输出的助手文本（还没落进 messages）。同样用 Arc<str>，改一次拷一次
    pub streaming: Arc<str>,
    /// 消息/流式内容每变一次 +1，渲染侧用它判断缓存是否失效
    pub revision: u64,
    pub events: usize,
    pub last_event: String,
    pub prompt_error: Option<String>,
    pub session_dir: PathBuf,
    pub started: Instant,
}

impl UiState {
    pub fn new(session_dir: PathBuf) -> Self {
        Self {
            engine: Engine::Connecting,
            messages: Arc::new(Vec::new()),
            streaming: Arc::from(""),
            revision: 0,
            events: 0,
            last_event: String::new(),
            prompt_error: None,
            session_dir,
            started: Instant::now(),
        }
    }

    pub fn shared(session_dir: PathBuf) -> Shared {
        Arc::new(Mutex::new(Self::new(session_dir)))
    }

    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            engine: self.engine.clone(),
            messages: self.messages.clone(),
            streaming: self.streaming.clone(),
            revision: self.revision,
            events: self.events,
            last_event: self.last_event.clone(),
            prompt_error: self.prompt_error.clone(),
        }
    }
}

pub type Shared = Arc<Mutex<UiState>>;

#[derive(Clone, Debug)]
pub struct Snapshot {
    pub engine: Engine,
    pub messages: Arc<Vec<Message>>,
    pub streaming: Arc<str>,
    pub revision: u64,
    pub events: usize,
    pub last_event: String,
    pub prompt_error: Option<String>,
}

impl Snapshot {
    pub fn idle(session_dir: &std::path::Path) -> Self {
        UiState::new(session_dir.to_path_buf()).snapshot()
    }

    pub fn is_ready(&self) -> bool {
        matches!(self.engine, Engine::Ready { .. })
    }

    pub fn is_empty(&self) -> bool {
        self.messages.is_empty() && self.streaming.trim().is_empty()
    }

    /// 消息数量：转录的虚拟化按它判断缓存是否过期（配合 revision）
    pub fn message_count(&self) -> usize {
        self.messages.len()
    }

    /// 状态行文案：与 Web 侧同一套语义（就绪 / 启动中 / 失败）。
    pub fn status_line(&self) -> String {
        match &self.engine {
            Engine::Connecting => "后台引擎启动中（界面已就绪，可先看会话）".to_string(),
            Engine::Ready { model } if model.is_empty() => "引擎已就绪".to_string(),
            Engine::Ready { model } => format!("引擎已就绪 · {model}"),
            Engine::Failed { reason } => format!("引擎不可用：{reason}"),
        }
    }
}
