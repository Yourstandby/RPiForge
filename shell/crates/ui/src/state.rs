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
    /// 这条助手消息的思考过程（内核 thinking_delta / message_end 里的 thinking 块）。
    /// 收下来就存着，渲不渲染由设置里的开关决定（关 = 不画，不是不接收）。
    pub thinking: String,
    /// 这条消息里的工具调用（结构化存着，渲染时可以展开看完整参数）
    pub calls: Vec<ToolCall>,
}

/// 一次工具调用：名字 + 原始参数（JSON 文本）+ 结果。
///
/// 结果是**按 toolCallId 配回来的**（内核的结果消息带这个字段），不是按顺序猜的——
/// 并行调用时按顺序配对会把 A 的结果贴到 B 上。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub args: String,
    pub result: Option<String>,
    pub is_error: bool,
}

impl ToolCall {
    pub fn new(id: impl Into<String>, name: impl Into<String>, args: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            args: args.into(),
            result: None,
            is_error: false,
        }
    }
}

/// 把一条结果挂到对应的调用上。找不到就不动，返回 false（调用方决定要不要当成独立消息）。
pub fn attach_tool_result(messages: &mut [Message], tool_call_id: &str, text: &str) -> bool {
    for message in messages.iter_mut().rev() {
        for call in message.calls.iter_mut().rev() {
            if call.id == tool_call_id {
                call.is_error = text.starts_with("tool error") || text.starts_with("error:");
                call.result = Some(text.to_string());
                return true;
            }
        }
    }
    false
}

/// 内核回报的模型（provider + modelId + 展示名）。get_state 是唯一来源，界面不猜。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelInfo {
    pub provider: Option<String>,
    pub model: String,
    pub name: String,
}

/// get_available_models 的一项（切模型菜单的条目）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelOption {
    pub provider: String,
    pub model_id: String,
    pub name: String,
}

/// 内核运行统计（get_stats）：token 用量、费用、操作计数、缓存命中率。
/// 一条会话的用量（token / 费用）。内核只给「当前会话」的 get_stats，
/// 历史会话要壳自己记账 —— 记在这里，会话列表就能显示每个会话花了多少。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SessionStat {
    pub tokens: u64,
    pub cost: f64,
}

fn session_stats_path(session_dir: &std::path::Path) -> std::path::PathBuf {
    session_dir.join("session-stats.json")
}

pub fn load_session_stats(session_dir: &std::path::Path) -> std::collections::HashMap<String, SessionStat> {
    let Ok(text) = std::fs::read_to_string(session_stats_path(session_dir)) else {
        return std::collections::HashMap::new();
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
        return std::collections::HashMap::new();
    };
    let mut out = std::collections::HashMap::new();
    if let Some(map) = value.as_object() {
        for (id, item) in map {
            out.insert(
                id.clone(),
                SessionStat {
                    tokens: item.get("tokens").and_then(|v| v.as_u64()).unwrap_or(0),
                    cost: item.get("cost").and_then(|v| v.as_f64()).unwrap_or(0.0),
                },
            );
        }
    }
    out
}

/// 写一条会话的用量（合并进已有表；tokens 没变就不写，避免每帧落盘）
pub fn save_session_stat(session_dir: &std::path::Path, id: &str, stat: SessionStat) {
    if id.is_empty() {
        return;
    }
    let mut all = load_session_stats(session_dir);
    if let Some(existing) = all.get(id) {
        if existing.tokens == stat.tokens && (existing.cost - stat.cost).abs() < 1e-9 {
            return;
        }
    }
    all.insert(id.to_string(), stat);
    let mut map = serde_json::Map::new();
    for (key, value) in all {
        map.insert(
            key,
            serde_json::json!({ "tokens": value.tokens, "cost": value.cost }),
        );
    }
    if let Ok(text) = serde_json::to_string_pretty(&serde_json::Value::Object(map)) {
        let _ = std::fs::create_dir_all(session_dir);
        let _ = std::fs::write(session_stats_path(session_dir), text);
    }
}

/// 壳侧界面偏好（只存真正需要跨启动保留的：右栏宽度）
pub fn load_ui_prefs(session_dir: &std::path::Path) -> Option<f32> {
    let text = std::fs::read_to_string(session_dir.join("ui.json")).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    value.get("rightWidth").and_then(|v| v.as_f64()).map(|v| v as f32)
}

pub fn save_ui_prefs(session_dir: &std::path::Path, right_width: f32) {
    merge_ui_pref(session_dir, "rightWidth", serde_json::json!(right_width));
}

/// 界面缩放（Ctrl+滚轮或设置里的 90/100/110%）。与右栏宽度共用 ui.json。
pub fn load_ui_zoom(session_dir: &std::path::Path) -> Option<f32> {
    let text = std::fs::read_to_string(session_dir.join("ui.json")).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    value.get("zoom").and_then(|v| v.as_f64()).map(|v| v as f32)
}

pub fn save_ui_zoom(session_dir: &std::path::Path, zoom: f32) {
    merge_ui_pref(session_dir, "zoom", serde_json::json!(zoom));
}

/// 场景（常规 / 私密）。与缩放、右栏宽度共用 ui.json。
pub fn load_ui_scene(session_dir: &std::path::Path) -> bool {
    let Ok(text) = std::fs::read_to_string(session_dir.join("ui.json")) else {
        return false;
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
        return false;
    };
    value.get("scene").and_then(|v| v.as_str()).map(|v| v == "private").unwrap_or(false)
}

pub fn save_ui_scene(session_dir: &std::path::Path, private: bool) {
    merge_ui_pref(session_dir, "scene", serde_json::json!(if private { "private" } else { "normal" }));
}

/// 思考过程渲染开关（General）。默认开。
pub fn load_ui_show_thinking(session_dir: &std::path::Path) -> bool {
    let Ok(text) = std::fs::read_to_string(session_dir.join("ui.json")) else {
        return true;
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
        return true;
    };
    value.get("showThinking").and_then(|v| v.as_bool()).unwrap_or(true)
}

pub fn save_ui_show_thinking(session_dir: &std::path::Path, show: bool) {
    merge_ui_pref(session_dir, "showThinking", serde_json::json!(show));
}

/// Auto 路由配置（快档 / 强档 / 开关）。与缩放、场景共用 ui.json。
pub fn load_ui_auto(session_dir: &std::path::Path) -> crate::auto::AutoRoute {
    std::fs::read_to_string(session_dir.join("ui.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .and_then(|value| value.get("auto").map(crate::auto::AutoRoute::from_json))
        .unwrap_or_default()
}

pub fn save_ui_auto(session_dir: &std::path::Path, route: &crate::auto::AutoRoute) {
    merge_ui_pref(session_dir, "auto", route.to_json());
}

/// 辅助模型配置（ui.json 的 aux 键）
pub fn load_ui_aux(session_dir: &std::path::Path) -> crate::auxmodel::AuxConfig {
    std::fs::read_to_string(session_dir.join("ui.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .and_then(|value| value.get("aux").map(crate::auxmodel::AuxConfig::from_json))
        .unwrap_or_default()
}

pub fn save_ui_aux(session_dir: &std::path::Path, config: &crate::auxmodel::AuxConfig) {
    merge_ui_pref(session_dir, "aux", config.to_json());
}

/// Enter 默认动作（ui.json 的 enterQueue 键）：false = 发送，true = 排队。
pub fn load_ui_enter_queue(session_dir: &std::path::Path) -> bool {
    std::fs::read_to_string(session_dir.join("ui.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .and_then(|value| value.get("enterQueue").and_then(|v| v.as_bool()))
        .unwrap_or(false)
}

pub fn save_ui_enter_queue(session_dir: &std::path::Path, queue: bool) {
    merge_ui_pref(session_dir, "enterQueue", serde_json::json!(queue));
}

/// 界面语言（ui.json 的 lang 键）：system / zh / en。缺省按 system。
pub fn load_ui_lang(session_dir: &std::path::Path) -> String {
    std::fs::read_to_string(session_dir.join("ui.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .and_then(|value| value.get("lang").and_then(|v| v.as_str()).map(str::to_string))
        .unwrap_or_else(|| "system".to_string())
}

pub fn save_ui_lang(session_dir: &std::path::Path, lang: &str) {
    merge_ui_pref(session_dir, "lang", serde_json::json!(lang));
}

/// 打开过的标签（ui.json 的 tabs 键）：下次启动把它们放回标签栏，点开时才起内核。
pub fn load_ui_tabs(session_dir: &std::path::Path) -> Vec<String> {
    std::fs::read_to_string(session_dir.join("ui.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .and_then(|value| {
            value.get("tabs").and_then(|v| v.as_array()).map(|list| {
                list.iter()
                    .filter_map(|item| item.as_str().map(str::to_string))
                    .collect::<Vec<_>>()
            })
        })
        .unwrap_or_default()
}

pub fn save_ui_tabs(session_dir: &std::path::Path, tabs: &[String]) {
    merge_ui_pref(session_dir, "tabs", serde_json::json!(tabs));
}

/// 读改写：ui.json 里放好几个键，谁写都不能把别人的抹掉。
fn merge_ui_pref(session_dir: &std::path::Path, key: &str, value: serde_json::Value) {
    let path = session_dir.join("ui.json");
    let mut prefs: serde_json::Value = std::fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_else(|| serde_json::json!({}));
    if !prefs.is_object() {
        prefs = serde_json::json!({});
    }
    prefs[key] = value;
    let _ = std::fs::create_dir_all(session_dir);
    if let Ok(text) = serde_json::to_string_pretty(&prefs) {
        let _ = std::fs::write(path, text);
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stats {
    pub total_tokens: u64,
    pub cached_tokens: u64,
    pub cost_total: f64,
    pub messages: u64,
    pub operations: u64,
    pub compactions: u64,
    pub retries: u64,
    pub cache_hit: Option<f64>,
}

/// 内核回报的上下文占用（get_state.context）。压缩前后的唯一可观测量。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ContextInfo {
    pub tokens: u64,
    pub window: u64,
    pub percent: f32,
}

/// 控制面状态：模型、思考强度、分段控件。
///
/// 两条铁律：
/// - 值以内核 get_state 回读为准（pending 只表示「命令发出去了、等回读」）；
/// - 集合用 Arc 装，Snapshot 每帧 clone 只拷指针，不把菜单数据搬一遍。
#[derive(Clone, Debug)]
pub struct Control {
    pub model: Option<ModelInfo>,
    /// 内核回报的当前思考档位（off/minimal/low/medium/high/xhigh/max；空 = 还没回读）
    pub thinking: String,
    /// 内核声明的可用档位（空 = 拿不到，菜单按完整四档显示）
    pub levels: Arc<Vec<String>>,
    /// 内核返回的可切模型
    pub models: Arc<Vec<ModelOption>>,
    /// 分段控件：单 Agent / 协作。标签级状态（Web 的 useAgentCollaboration 同语义）
    pub collab: bool,
    /// ready 帧的 supportedCommands 里有没有协作命令（v0.36.0 = false）
    pub collab_supported: bool,
    /// 正在下发的控制命令名，等 get_state 回读后清掉
    pub pending: Option<String>,
    pub error: Option<String>,
    /// 内核声明的全部工具（计划模式退出时按它还原，不从界面猜）
    pub all_tools: Arc<Vec<String>>,
    /// 内核回读的当前生效工具（get_state.activeTools）
    pub active_tools: Arc<Vec<String>>,
    /// 计划模式 = 当前生效工具正好是只读子集（判定看内核回读，不看本地开关）
    pub plan_mode: bool,
    pub context: Option<ContextInfo>,
    /// 压缩请求已受理、还没看到上下文变化
    pub compacting: bool,
    /// 一次性提示（例如「压缩已受理」），8 秒后自动过期，避免永久挂在状态行
    pub notice: Option<(String, Instant)>,
    /// 最近 30 条事件类型（新的在前），事件面板用
    pub recent_events: Arc<Vec<String>>,
    /// 事件到达时间（monitor 画速率曲线用，最多 240 条）
    pub event_times: Arc<Vec<Instant>>,
    /// 运行统计（token / 费用 / 操作数）
    pub stats: Option<Stats>,
    /// 包命令清单（list_package_commands）：插件面板用
    pub package_commands: Arc<Vec<String>>,
    /// 通知中心：最近 20 条提示（新的在前）
    pub notices: Arc<Vec<(String, Instant)>>,
    /// 完成提示音开关（壳侧偏好，不下发内核）
    pub sound: bool,
    /// 内核跑完一轮的次数（agent_settled），界面拿它和自己记住的值比来决定响不响
    pub beeps: u64,
    /// 壳愿意承担的文件 IO 范围（只读 / 可写 / 询问），用 configure_file_io 告知内核
    pub io_tier: crate::fileio::Tier,
    /// 询问档下等用户点「允许/拒绝」的请求（内核那边在等应答）
    pub pending_io: Arc<Vec<PendingIo>>,
    /// 场景（Web 的 SceneConfig）：私密 = 只放行本地/内网 provider，切模型时由 runtime 拦
    pub scene_private: bool,
    /// models.json 里真实的 provider 表：Scene 的闸门与 Provider 分区的数据源
    pub providers: Arc<Vec<crate::envprobe::ProviderInfo>>,
    /// Auto 路由：快档 / 强档 / 开关（壳侧规则，发送前 set_model）
    pub auto: crate::auto::AutoRoute,
    /// 辅助模型：用哪个小模型给会话起标题（壳侧 HTTP，内核没有这个命令）
    pub aux: crate::auxmodel::AuxConfig,
    /// Enter 默认动作：false = 发送（运行中即打断式），true = 排队（queue_message）
    pub enter_queue: bool,
    /// 界面语言：system / zh / en（设置里切，写 ui.json）
    pub lang: String,
    /// 是否渲染思考过程（General 开关；关掉只是不画，事件照收照存）
    pub show_thinking: bool,
    /// 内核队列里还排着的消息（get_queue 的 status=queued），壳只显示与取消
    pub queue: Arc<Vec<QueueItem>>,
    /// 计划模式：已经让内核出过一轮计划、还没执行（「执行计划」按钮据此显示）
    pub plan_pending: bool,
}

/// 内核队列里的一条（get_queue 回读）
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueueItem {
    pub entry_id: String,
    pub text: String,
}

/// 一条等批准的文件 IO 请求。request 原样留着——批准时才按它去执行。
#[derive(Clone, Debug)]
pub struct PendingIo {
    pub id: String,
    /// 给人看的一行摘要（读/写 + 路径）
    pub summary: String,
    pub request: Arc<serde_json::Value>,
}

impl Default for Control {
    fn default() -> Self {
        Self {
            model: None,
            thinking: String::new(),
            levels: Arc::new(Vec::new()),
            models: Arc::new(Vec::new()),
            collab: false,
            collab_supported: false,
            show_thinking: true,
            pending: None,
            error: None,
            all_tools: Arc::new(Vec::new()),
            active_tools: Arc::new(Vec::new()),
            plan_mode: false,
            context: None,
            compacting: false,
            notice: None,
            recent_events: Arc::new(Vec::new()),
            event_times: Arc::new(Vec::new()),
            stats: None,
            package_commands: Arc::new(Vec::new()),
            notices: Arc::new(Vec::new()),
            sound: false,
            beeps: 0,
            io_tier: crate::fileio::Tier::ReadOnly,
            pending_io: Arc::new(Vec::new()),
            scene_private: false,
            providers: Arc::new(Vec::new()),
            auto: crate::auto::AutoRoute::default(),
            aux: crate::auxmodel::AuxConfig::default(),
            enter_queue: false,
            lang: "system".to_string(),
            queue: Arc::new(Vec::new()),
            plan_pending: false,
        }
    }
}

impl Control {
    /// 发一条提示：既当浮层 toast（最新一条），也进通知中心（最近 20 条）
    pub fn notify(&mut self, text: impl Into<String>) {
        let text = text.into();
        let at = Instant::now();
        self.notice = Some((text.clone(), at));
        let list = Arc::make_mut(&mut self.notices);
        list.insert(0, (text, at));
        list.truncate(20);
    }

    /// 状态行右侧的附注：出错 > 正在切换 > 正在压缩 > 一次性提示。都空就不画，基线画面不变。
    pub fn note(&self) -> Option<&str> {
        if let Some(error) = &self.error {
            return Some(error.as_str());
        }
        if self.pending.is_some() {
            return Some("正在切换…");
        }
        if self.compacting {
            return Some("正在压缩上下文…");
        }
        if let Some((text, at)) = &self.notice {
            if at.elapsed() < std::time::Duration::from_secs(8) {
                return Some(text.as_str());
            }
        }
        None
    }
}

pub struct UiState {
    pub engine: Engine,
    /// Arc 而不是 Vec：每帧快照只拷指针（O(1)），否则消息一多，光是 clone 就吃掉帧预算
    pub messages: Arc<Vec<Message>>,
    /// 正在流式输出的助手文本（还没落进 messages）。同样用 Arc<str>，改一次拷一次
    pub streaming: Arc<str>,
    /// 正在流式输出的思考过程（thinking_delta）
    pub streaming_thinking: Arc<str>,
    /// 消息/流式内容每变一次 +1，渲染侧用它判断缓存是否失效
    pub revision: u64,
    pub events: usize,
    pub last_event: String,
    pub prompt_error: Option<String>,
    pub session_dir: PathBuf,
    pub started: Instant,
    /// 控制面（模型 / 思考档位 / 协作标签），值全部来自内核回读
    pub control: Control,
}

impl UiState {
    pub fn new(session_dir: PathBuf) -> Self {
        Self {
            engine: Engine::Connecting,
            messages: Arc::new(Vec::new()),
            streaming: Arc::from(""),
            streaming_thinking: Arc::from(""),
            revision: 0,
            events: 0,
            last_event: String::new(),
            prompt_error: None,
            session_dir,
            started: Instant::now(),
            control: Control::default(),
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
            control: self.control.clone(),
        }
    }
}

pub type Shared = Arc<Mutex<UiState>>;

/// 新建会话时重置界面状态（清转录、清流式、清错误、bump revision）。
/// 抽出来是为了能单测：漏清一个字段，切会话后就会看到上一个会话的残留。
pub fn reset_for_new_session(shared: &Shared) {
    if let Ok(mut guard) = shared.lock() {
        guard.messages = Arc::new(Vec::new());
        guard.streaming = Arc::from("");
        guard.revision += 1;
        guard.prompt_error = None;
        guard.events = 0;
        guard.last_event.clear();
        // 控制面：协作是标签级状态（Web 同语义，关标签即清）；
        // 模型/档位不在这里清——新内核起来会回读覆盖，清成空反而会闪一帧假值
        guard.control.collab = false;
        guard.control.pending = None;
        guard.control.error = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 工具结果按_id_配回对应调用() {
        let mut messages = vec![
            Message {
                thinking: String::new(),
                role: Role::Assistant,
                text: String::new(),
                calls: vec![
                    ToolCall::new("call_a", "read", "{\"p\":1}"),
                    ToolCall::new("call_b", "bash", "{\"c\":2}"),
                ],
            },
            Message { role: Role::User, text: "继续".into(), thinking: String::new(), calls: Vec::new() },
        ];
        // 结果顺序故意与调用顺序相反：按 id 配对才不会串
        assert!(attach_tool_result(&mut messages, "call_b", "tool error: boom"));
        assert!(attach_tool_result(&mut messages, "call_a", "文件内容"));
        assert_eq!(messages[0].calls[0].result.as_deref(), Some("文件内容"));
        assert!(!messages[0].calls[0].is_error);
        assert_eq!(messages[0].calls[1].result.as_deref(), Some("tool error: boom"));
        assert!(messages[0].calls[1].is_error, "tool error 要标成失败");
        // 找不到的 id 不能乱挂
        assert!(!attach_tool_result(&mut messages, "call_zzz", "x"));
    }

    #[test]
    fn 会话用量能按_id_存取且幂等() {
        let dir = std::env::temp_dir().join("rpiforge-session-stats-test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert!(load_session_stats(&dir).is_empty());
        save_session_stat(&dir, "s1", SessionStat { tokens: 1200, cost: 0.03 });
        save_session_stat(&dir, "s2", SessionStat { tokens: 50, cost: 0.0 });
        let all = load_session_stats(&dir);
        assert_eq!(all.len(), 2);
        assert_eq!(all["s1"].tokens, 1200);
        assert!((all["s1"].cost - 0.03).abs() < 1e-9);
        // 空 id 不写
        save_session_stat(&dir, "", SessionStat { tokens: 9, cost: 9.0 });
        assert_eq!(load_session_stats(&dir).len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 导出_markdown_带上工具调用与结果() {
        let mut state = UiState::new(std::path::PathBuf::from("/tmp"));
        state.engine = Engine::Ready { model: "m1".into() };
        state.messages = Arc::new(vec![
            Message { role: Role::User, text: "看看文件".into(), thinking: String::new(), calls: Vec::new() },
            Message {
                thinking: String::new(),
                role: Role::Assistant,
                text: "我读了".into(),
                calls: vec![ToolCall {
                    id: "c1".into(),
                    name: "read".into(),
                    args: "{\"path\":\"a.txt\"}".into(),
                    result: Some("内容\n第二行".into()),
                    is_error: false,
                }],
            },
        ]);
        let text = state.snapshot().to_markdown();
        assert!(text.starts_with("# 会话导出（m1）"));
        assert!(text.contains("## 你") && text.contains("## Pi"));
        assert!(text.contains("read") && text.contains("a.txt"), "工具名与参数要在导出里");
        assert!(text.contains("结果：内容 第二行"), "结果换行要压成一行：{text}");
    }

    #[test]
    fn 新建会话会清空转录与流式状态() {
        let shared = UiState::shared(std::path::PathBuf::from("/tmp"));
        {
            let mut guard = shared.lock().unwrap();
            guard.messages = Arc::new(vec![Message { role: Role::User, text: "旧".into(), thinking: String::new(), calls: Vec::new() }]);

            guard.streaming = Arc::from("写一半");
            guard.events = 9;
            guard.last_event = "message_update".into();
            guard.prompt_error = Some("上一个错误".into());
        }
        let before = shared.lock().unwrap().revision;
        reset_for_new_session(&shared);
        let snap = shared.lock().unwrap().snapshot();
        assert!(snap.messages.is_empty(), "消息没清干净");
        assert!(snap.streaming.is_empty(), "流式没清干净");
        assert_eq!(snap.events, 0);
        assert!(snap.last_event.is_empty());
        assert!(snap.prompt_error.is_none());
        assert_eq!(snap.revision, before + 1, "revision 要 +1 让排版缓存失效");
        assert!(!snap.control.collab, "协作是标签级状态，新会话要回到单 Agent");
        assert!(snap.control.error.is_none());
    }
}

#[derive(Clone, Debug)]
pub struct Snapshot {
    pub engine: Engine,
    pub control: Control,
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

    /// 引擎在跑（有流式输出或刚发出还没回）——发送键这时是「停止」。
    pub fn running(&self) -> bool {
        !self.streaming.trim().is_empty()
    }

    /// 状态行右侧的附注（控制面正在切 / 出错 / 协作缺能力）
    pub fn status_note(&self) -> Option<&str> {
        self.control.note()
    }

    /// 消息数量：转录的虚拟化按它判断缓存是否过期（配合 revision）
    pub fn message_count(&self) -> usize {
        self.messages.len()
    }

    /// 引擎的一句话描述（导出标题用）
    pub fn engine_label(&self) -> &str {
        match &self.engine {
            Engine::Connecting => "启动中",
            Engine::Ready { model } => model,
            Engine::Failed { reason } => reason,
        }
    }

    /// 把整条会话转成 Markdown（导出用；工具调用与结果一并带上）
    pub fn to_markdown(&self) -> String {
        let mut body = String::new();
        body.push_str("# 会话导出（");
        body.push_str(self.engine_label());
        body.push_str("）");
        body.push('\n');
        body.push('\n');
        for message in self.messages.iter() {
            body.push_str("## ");
            body.push_str(message.role.label());
            body.push('\n');
            body.push('\n');
            body.push_str(&message.text);
            body.push('\n');
            for call in message.calls.iter() {
                body.push_str("- 工具 \u{60}");
                body.push_str(&call.name);
                body.push_str("\u{60}：\u{60}");
                body.push_str(&call.args);
                body.push_str("\u{60}");
                body.push('\n');
                if let Some(result) = &call.result {
                    body.push_str("  - 结果：");
                    body.push_str(&result.replace('\n', " "));
                    body.push('\n');
                }
            }
            body.push('\n');
        }
        body
    }

    /// 状态行文案：与 Web 侧同一套语义（就绪 / 启动中 / 失败）。
    pub fn status_line(&self) -> String {
        match &self.engine {
            Engine::Connecting => "后台引擎启动中（界面已就绪，可先看会话）".to_string(),
            Engine::Ready { model } if model.is_empty() => "引擎已就绪".to_string(),
            // 思考档位来自内核回读：有就一起显示，没有就不编（不写死 medium）
            Engine::Ready { model } if self.control.thinking.is_empty() => crate::itext!("引擎已就绪 · {model}", model = model),
            Engine::Ready { model } => {
                let mut line = format!(
                    "引擎已就绪 · {model} · 思考{}",
                    crate::controls::level_label(&self.control.thinking)
                );
                // 上下文占用：Web 底部状态条有，原生之前完全没显示（压缩上下文看不到效果）
                if let Some(context) = self.control.context {
                    if context.window > 0 {
                        line.push_str(&format!(
                            " · 上下文 {:.1}k/{}k（{:.0}%）",
                            context.tokens as f64 / 1000.0,
                            context.window / 1000,
                            context.percent.max(0.0)
                        ));
                    }
                }
                line
            }
            Engine::Failed { reason } => crate::itext!("引擎不可用：{reason}", reason = reason),
        }
    }
}
