//! 内核控制面：模型切换（set_model）+ 思考强度（get_available_thinking_levels / set_thinking_level）
//! + 标签栏「单 Agent / 协作」分段控件的真实交互。
//!
//! 三条硬规矩，就是「界面与后端逻辑一致」的落地方式：
//!
//! 1. **界面值只来自内核回读**。点完菜单先记 pending，内核 get_state 回读后填真值；
//!    命令失败写 error，界面照实显示——不做「点了就当成功」的本地乐观值。
//! 2. **命令能否下发以 ready 帧为准**（RpcSession::supports_command），缺能力报错，
//!    不静默降级（docs/contract/kernel-contract.md §5-3）。
//! 3. **分段控件是标签级状态**（与 Web 的 useAgentCollaboration 同语义：默认单 Agent、
//!    不落盘、关标签即清）。内核 v0.36.0 的 52 条命令里没有协作模式命令，所以切到
//!    「协作」只改标签状态，并把缺口写在状态行——既不偷偷改回单 Agent，也不假装生效。
//!
//! 性能：菜单关闭时这里每帧只做几次命中测试、零分配；打开时才按项数走一遍。
//! 弹层用 ui.interact + 主 painter，和壳其余部分同一套绘制路径，不进 egui 的 Area/Window
//! （那会引入额外 layer 与 tessellation，坐标也难对上金图）。

use eframe::egui::{self, pos2, vec2, Rect};
use serde_json::{json, Value};
use std::sync::Arc;

use crate::runtime::RuntimeHandle;
use crate::shell::text;
use crate::state::{ModelInfo, ModelOption, Shared, Snapshot};
use crate::theme::{self, Theme};

/// 内核没给档位表时的兜底三档。
///
/// 为什么不像 Web 那样固定成 auto/high/medium/low：内核的 ThinkingLevel 枚举里**没有 auto**
/// （实机 get_available_thinking_levels 返回的是 off..max 七档，见 core-rpc 的 controls 探针）。
/// Web 的 auto 是「不下发、沿用默认」的客户端概念，在原生侧它的后果只有一个：
/// 点完菜单没有任何可回读的变化。所以这里改成以内核档位表为准，只列点得动、回读得到的东西。
pub const FALLBACK_THINKING: [&str; 3] = ["low", "medium", "high"];

/// 全档位（内核 ThinkingLevel 的 serde 形态是 camelCase 小写）。单测用它保证每个档位都有标签。
#[cfg(test)]
pub const ALL_THINKING: [&str; 8] = ["off", "minimal", "low", "medium", "high", "xhigh", "max", "auto"];

// ---- 几何：全部来自 Web 侧 DOM（见 shell.rs 顶部注释与 README 的交互表）----
/// 分段控件外槽 703,43 104×24；两个选项块：单 Agent 705,45 62×20 / 协作 767,45 38×20
pub const SEG_TRACK: Rect = Rect { min: pos2(703.0, 43.0), max: pos2(807.0, 67.0) };
pub const SEG_SINGLE: Rect = Rect { min: pos2(705.0, 45.0), max: pos2(767.0, 65.0) };
pub const SEG_COLLAB: Rect = Rect { min: pos2(767.0, 45.0), max: pos2(805.0, 65.0) };
/// 思考强度按钮：图标 369,586.3 13×13 + 右侧 chevron（h28，px-1.5 ⇒ 363..403）
pub const THINKING_BTN: Rect = Rect { min: pos2(363.0, 578.0), max: pos2(403.0, 606.0) };
/// 权限/文件 IO 档位按钮（盾牌 + chevron）：图标 300,586.3 13×13 + chevron 317 ⇒ 294..334（h28）
pub const SHIELD_BTN: Rect = Rect { min: pos2(294.0, 578.0), max: pos2(334.0, 606.0) };
/// 计划模式按钮：图标 342,586.3 13×13（ListTodo），无 chevron ⇒ 336..358（h28）
pub const PLAN_BTN: Rect = Rect { min: pos2(336.0, 578.0), max: pos2(358.0, 606.0) };
/// 压缩上下文按钮：图标 412,585.8 14×14（FileMinus + CIRCLE），⇒ 406..444（h28）
pub const COMPACT_BTN: Rect = Rect { min: pos2(406.0, 578.0), max: pos2(444.0, 606.0) };
/// 提示音按钮：图标 472,585.8 14×14（Volume2）⇒ 466..504（h28）
pub const SOUND_BTN: Rect = Rect { min: pos2(466.0, 578.0), max: pos2(504.0, 606.0) };
/// 计划模式只读白名单：读文件与文档查询。bash / powershell / edit / write / durable 都会写。
pub const READ_ONLY_TOOLS: [&str; 2] = ["read", "docs"];

/// 状态行的模型文本（点击开模型菜单）。文本落笔点在 315,458.5，这里给它一条可点的带。
pub const MODEL_ANCHOR: Rect = Rect { min: pos2(313.0, 452.0), max: pos2(560.0, 474.0) };

/// 当前打开的菜单（放在 egui 的临时数据里，不占 App 字段）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Open {
    None,
    Thinking,
    Model,
    /// 文件 IO 权限档位（盾牌按钮）
    Io,
    /// 附件按钮：从仓库文件里挑一个插进草稿（@ 引用）
    Files,
}

pub fn palette_action_id() -> egui::Id {
    egui::Id::new("rpiforge-palette-action")
}

fn open_id() -> egui::Id {
    egui::Id::new("rpiforge-controls-open")
}

// ---------------------------------------------------------------- 纯函数（单测覆盖）

/// 思考档位的中文标签（Web 侧 statusBar / THINKING_LABELS 的同一套文案）。
pub fn level_label(level: &str) -> &'static str {
    match level {
        "off" => "关闭",
        "minimal" => "极简",
        "low" => "低",
        "medium" => "均衡",
        "high" => "高",
        "xhigh" => "很高",
        "max" => "最大",
        _ => "自动",
    }
}

/// get_state → (模型, 思考档位)。键名见 docs/contract/kernel-contract.md §6；
/// 兼容「call() 直接给 data」与「外面再套一层 data」两种返回。
pub fn parse_get_state(value: &Value) -> (Option<ModelInfo>, String) {
    let data = value.get("data").unwrap_or(value);
    let provider = data.get("provider").and_then(|v| v.as_str()).map(str::to_string);
    let id = data.get("modelId").and_then(|v| v.as_str()).unwrap_or_default().to_string();
    let display = data.get("model").and_then(|v| v.as_str()).map(str::to_string);
    let model = if !id.is_empty() {
        Some(ModelInfo { provider, model: id, name: display.clone().unwrap_or_default() })
    } else {
        display.map(|name| ModelInfo { provider, model: name.clone(), name })
    };
    let thinking = data.get("thinkingLevel").and_then(|v| v.as_str()).unwrap_or_default().to_string();
    (model, thinking)
}

/// get_available_thinking_levels → 档位名列表。三种已知形态都吃：
/// 数组 / {"levels":[...]} / {"levels":[{"level":"low"}]}。
pub fn parse_available_levels(value: &Value) -> Vec<String> {
    let data = value.get("data").unwrap_or(value);
    let list = data
        .as_array()
        .or_else(|| data.get("levels").and_then(|v| v.as_array()))
        .or_else(|| data.get("available").and_then(|v| v.as_array()));
    let mut out: Vec<String> = Vec::new();
    if let Some(list) = list {
        for item in list {
            let name = item
                .as_str()
                .map(str::to_string)
                .or_else(|| item.get("level").and_then(|v| v.as_str()).map(str::to_string));
            if let Some(name) = name {
                if !out.iter().any(|seen| seen == &name) {
                    out.push(name);
                }
            }
        }
    }
    out
}

/// get_available_models → 可切模型。内核形态未在契约里钉死，这里按三种常见形态吃：
/// 数组 / {"models":[...]} / {"modelList":[...]}。缺 modelId 的条目直接丢（切不了的东西不该出现）。
pub fn parse_available_models(value: &Value) -> Vec<ModelOption> {
    let data = value.get("data").unwrap_or(value);
    let list = data
        .as_array()
        .or_else(|| data.get("models").and_then(|v| v.as_array()))
        .or_else(|| data.get("modelList").and_then(|v| v.as_array()));
    let mut out: Vec<ModelOption> = Vec::new();
    if let Some(list) = list {
        for item in list {
            let id = item
                .get("modelId")
                .or_else(|| item.get("id"))
                .and_then(|v| v.as_str())
                .unwrap_or_default();
            if id.is_empty() {
                continue;
            }
            let provider = item.get("provider").and_then(|v| v.as_str()).unwrap_or("auto").to_string();
            let name = item.get("name").and_then(|v| v.as_str()).unwrap_or(id).to_string();
            let option = ModelOption { provider, model_id: id.to_string(), name };
            if !out.iter().any(|seen| seen.provider == option.provider && seen.model_id == option.model_id) {
                out.push(option);
            }
        }
    }
    out
}

/// 菜单要显示的档位：**内核声明的档位表**（顺序也照内核）+ 当前档位（回读值缺失时也要能回显）。
/// 拿不到档位表时才退到兜底三档——宁可少给，也不给点不动的项。
pub fn curated_levels(available: &[String], current: &str) -> Vec<String> {
    let mut out: Vec<String> = if available.is_empty() {
        FALLBACK_THINKING.iter().map(|level| level.to_string()).collect()
    } else {
        available.to_vec()
    };
    if !current.is_empty() && !out.iter().any(|level| level == current) {
        out.insert(0, current.to_string());
    }
    if out.is_empty() {
        out.push("medium".to_string());
    }
    out
}

/// 模型菜单的勾选键：provider:modelId（同名模型跨 provider 不会误命中）。
pub fn model_key(provider: &str, model_id: &str) -> String {
    format!("{provider}:{model_id}")
}

/// set_model 帧。provider 可选（内核归一化后回传）。
pub fn set_model_frame(provider: Option<&str>, model_id: &str) -> Value {
    let mut frame = json!({ "type": "set_model", "modelId": model_id });
    if let Some(provider) = provider {
        frame["provider"] = json!(provider);
    }
    frame
}

/// set_thinking_level 帧。
pub fn set_thinking_frame(level: &str) -> Value {
    json!({ "type": "set_thinking_level", "level": level })
}

/// 协作模式的实现说明（v0.36.0 的 SUPPORTED_COMMANDS 里没有协作命令）。
///
/// 所以协作是**壳侧**做的：切到协作后，每次发送除了主内核那一路，还会往舰队并发派一路
/// worker（独立 worktree + 独立内核进程），成果提交到分支 <id>，由人择优合并。
/// 这个函数只负责在内核真的声明了协作命令时提示缺口，其余情况返回 None。
pub fn collab_note(collab: bool, supported: bool) -> Option<&'static str> {
    if collab && !supported {
        Some(crate::i18n::t("协作：内核未声明协作命令"))
    } else {
        None
    }
}

/// get_state.context → 上下文占用（tokens/window/percent 都可能缺，缺就 None）。
pub fn parse_context(data: &Value) -> Option<crate::state::ContextInfo> {
    let context = data.get("context")?;
    let percent = context.get("percent").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
    let tokens = context.get("tokens").and_then(|v| v.as_u64()).unwrap_or(0);
    let window = context.get("window").and_then(|v| v.as_u64()).unwrap_or(0);
    if window == 0 && tokens == 0 {
        return None;
    }
    Some(crate::state::ContextInfo { tokens, window, percent })
}

/// 工具名列表：数组（字符串或 {name}）或对象（tools / available）。三种形态都吃。
pub fn parse_tool_list(value: Option<&Value>) -> Vec<String> {
    let Some(value) = value else { return Vec::new() };
    let list = value
        .as_array()
        .or_else(|| value.get("tools").and_then(|v| v.as_array()))
        .or_else(|| value.get("available").and_then(|v| v.as_array()));
    let mut out: Vec<String> = Vec::new();
    if let Some(list) = list {
        for item in list {
            let name = item
                .as_str()
                .map(str::to_string)
                .or_else(|| item.get("name").and_then(|v| v.as_str()).map(str::to_string));
            if let Some(name) = name {
                if !out.iter().any(|seen| seen == &name) {
                    out.push(name);
                }
            }
        }
    }
    out
}

/// 计划模式要下发的工具集：白名单与内核声明取交集（内核没有的工具不硬塞）。
pub fn read_only_tools(all: &[String]) -> Vec<String> {
    READ_ONLY_TOOLS
        .iter()
        .filter(|tool| all.iter().any(|name| name == *tool))
        .map(|tool| tool.to_string())
        .collect()
}

/// 计划模式选中态：内核回读的 activeTools 正好是只读集（空集不算——那是没回读到）。
pub fn plan_mode_active(active: &[String]) -> bool {
    !active.is_empty() && active.iter().all(|tool| READ_ONLY_TOOLS.contains(&tool.as_str()))
}

/// set_active_tools 帧。
pub fn active_tools_frame(tools: &[String]) -> Value {
    json!({ "type": "set_active_tools", "tools": tools })
}

/// compact 帧（customInstructions 留空：界面不编压缩提示词）。
pub fn compact_frame() -> Value {
    json!({ "type": "compact" })
}

/// 外部工具请求的拒绝应答。内核在等客户端执行工具，原生壳没有这些宿主实现，
/// 就立刻回 cancelled（形状见 rpc/external_tools.rs::respond：requestId + 三选一）。
pub fn deny_frame(value: &Value) -> Option<Value> {
    if value.get("type").and_then(|v| v.as_str()) != Some("external_tool_request") {
        return None;
    }
    let id = value.get("requestId").and_then(|v| v.as_str())?;
    Some(json!({ "type": "external_tool_response", "requestId": id, "cancelled": true }))
}

/// 拒绝时写进状态行的一句话（带工具名，用户才看得出拒绝的是什么）。
pub fn denied_notice(value: &Value) -> String {
    let name = value.get("toolName").and_then(|v| v.as_str()).unwrap_or("外部工具");
    crate::itext!("已拒绝 {name}：原生壳没有该工具的宿主实现", name = name)
}

/// 完成提示音。Windows 走 MessageBeep（跟随系统「默认提示音」设置），不引额外依赖；
/// 其他平台退化成终端响铃（GUI 下无声，但不会崩）。
pub fn beep() {
    #[cfg(windows)]
    {
        #[link(name = "user32")]
        extern "system" {
            fn MessageBeep(kind: u32) -> i32;
        }
        // 0xFFFFFFFF = MB_SIMPLE
        unsafe {
            MessageBeep(0xFFFF_FFFF);
        }
    }
    #[cfg(not(windows))]
    {
        print!("");
    }
}

/// 内核对不上命令时的统一错误文案（runtime 用它写状态行）。
pub fn capability_error(command: &str) -> String {
    crate::itext!("内核未声明 {command}", command = command)
}

/// 把一条 file_io_request 变成「等人批准」的队列项。摘要要能让人一眼看出读还是写、哪个文件。
pub fn pending_io(value: &Value) -> Option<crate::state::PendingIo> {
    let id = value.get("requestId").and_then(|v| v.as_str())?.to_string();
    // 桌面工具请求走同一条审批队列，摘要用工具名
    if crate::desktop::is_request(value) {
        let name = value.get("toolName").and_then(|v| v.as_str()).unwrap_or("桌面工具");
        return Some(crate::state::PendingIo {
            id,
            summary: crate::itext!("调用 {name}", name = name),
            request: std::sync::Arc::new(value.clone()),
        });
    }
    let operation = value.get("operation").and_then(|v| v.as_str()).unwrap_or_default();
    let path = value.get("path").and_then(|v| v.as_str()).unwrap_or_default();
    let verb = match operation {
        "read_text_file" => "读取",
        "write_text_file" => "写入",
        _ => "访问",
    };
    Some(crate::state::PendingIo {
        id,
        summary: format!("{verb} {}", shorten_path(path)),
        request: std::sync::Arc::new(value.clone()),
    })
}

/// 只保留路径尾部，卡片一行放得下
pub fn shorten_path(path: &str) -> String {
    let normalized = path.replace('\\', "/");
    let parts: Vec<&str> = normalized.split('/').filter(|p| !p.is_empty()).collect();
    if parts.len() <= 2 {
        return normalized;
    }
    format!("…/{}", parts[parts.len() - 2..].join("/"))
}

/// 视口右边界（toast 靠右摆用；与 shell::VIEWPORT 一致）
const VIEWPORT_RIGHT: f32 = 1320.0;

/// Git Diff 按钮（图标 442,585.8 14×14）⇒ 436..474（h28）：切右栏到 Git 面板
pub const GIT_BTN: Rect = Rect { min: pos2(436.0, 578.0), max: pos2(474.0, 606.0) };

/// 附件按钮：输入卡工具行第一颗（Web 里是附件/上传，原生改成「从仓库文件里挑一个」）
pub const ATTACH_BTN: Rect = Rect { min: pos2(306.0, 528.75), max: pos2(334.0, 556.75) };

/// 快捷键帮助卡片
pub const HELP_CARD: Rect = Rect { min: pos2(410.0, 280.0), max: pos2(910.0, 600.0) };

/// 审批卡片的位置：画布顶部一条，不压住转录首行也不用挤进输入卡
pub const APPROVAL_RECT: Rect = Rect { min: pos2(292.0, 96.0), max: pos2(813.0, 140.0) };

// ---------------------------------------------------------------- 菜单项

struct Item {
    key: Option<String>,
    label: String,
    active: bool,
    header: bool,
}

impl Item {
    fn row(label: impl Into<String>, key: impl Into<String>, active: bool) -> Self {
        Self { key: Some(key.into()), label: label.into(), active, header: false }
    }

    fn header(label: impl Into<String>) -> Self {
        Self { key: None, label: label.into(), active: false, header: true }
    }
}

const ROW_H: f32 = 26.0;
const HEADER_H: f32 = 20.0;
const PAD: f32 = 4.0;

fn text_px(label: &str) -> f32 {
    label.chars().map(|c| if (c as u32) < 0x2e80 { 6.9 } else { 13.0 }).sum()
}

fn layout(items: &[Item]) -> (f32, f32, Vec<f32>) {
    let mut dy = PAD;
    let mut offsets = Vec::with_capacity(items.len());
    let mut widest: f32 = 124.0;
    for item in items {
        offsets.push(dy);
        widest = widest.max(text_px(&item.label) + 16.0 + 18.0 + 24.0);
        dy += if item.header { HEADER_H } else { ROW_H };
    }
    (widest.min(300.0), dy + PAD, offsets)
}

fn thinking_items(snap: &Snapshot) -> Vec<Item> {
    let current = snap.control.thinking.clone();
    let levels = curated_levels(&snap.control.levels, &current);
    let mut items: Vec<Item> = levels
        .iter()
        .map(|level| Item::row(level_label(level), level.clone(), *level == current))
        .collect();
    if current.is_empty() {
        items.push(Item::header("内核未回读档位"));
    }
    items
}

fn io_items(snap: &Snapshot) -> Vec<Item> {
    use crate::fileio::Tier;
    [Tier::ReadOnly, Tier::Write, Tier::Ask]
        .iter()
        .map(|tier| Item::row(tier.label(), tier.label(), snap.control.io_tier == *tier))
        .collect()
}

fn model_items(snap: &Snapshot) -> Vec<Item> {
    let active_key = snap
        .control
        .model
        .as_ref()
        .map(|info| model_key(info.provider.as_deref().unwrap_or("auto"), &info.model));
    let mut items: Vec<Item> = Vec::new();
    if snap.control.models.is_empty() {
        items.push(Item::header("内核未返回可用模型"));
        return items;
    }
    let mut seen_provider: Vec<&str> = Vec::new();
    for option in snap.control.models.iter() {
        if !seen_provider.iter().any(|p| *p == option.provider.as_str()) {
            seen_provider.push(option.provider.as_str());
            items.push(Item::header(option.provider.to_uppercase()));
        }
        let key = model_key(&option.provider, &option.model_id);
        let active = active_key.as_deref() == Some(key.as_str());
        items.push(Item::row(option.name.clone(), key, active));
    }
    items
}

// ---------------------------------------------------------------- 交互 + 绘制

/// 每帧调用（在 shell::draw 之后，所以弹层画在图标之上）。
pub fn apply(
    ui: &mut egui::Ui,
    t: &Theme,
    snap: &Snapshot,
    shared: Option<&Shared>,
    handle: Option<&RuntimeHandle>,
    draft: Option<&mut String>,
) {
    let painter = ui.painter().clone();
    let p = t.palette;
    // 窗口比设计稿高时，底部这一簇（状态行 / 工具条 / 它们的弹层）整体贴下边缘
    let dy = crate::shell::dy();
    let shift = |rect: Rect| rect.translate(vec2(0.0, dy));
    let model_anchor = shift(MODEL_ANCHOR);
    let shield_btn = shift(SHIELD_BTN);
    let plan_btn = shift(PLAN_BTN);
    let thinking_btn = shift(THINKING_BTN);
    let compact_btn = shift(COMPACT_BTN);
    let sound_btn = shift(SOUND_BTN);
    let git_btn = shift(GIT_BTN);
    let attach_btn = shift(ATTACH_BTN);
    let ctx = ui.ctx().clone();
    let mut open = ctx.data(|d| d.get_temp::<Open>(open_id())).unwrap_or(Open::None);
    // 这一帧刚打开菜单：下面「点外面就关」必须让一步，否则同一次点击既开又关，
    // 表现就是「点了没反应」（--selftest 抓到的原文：menu=None）
    let mut just_opened = false;

    // ---- 分段控件：单 Agent / 协作（标签级状态）----
    for (index, want_collab, rect) in [(0usize, false, SEG_SINGLE), (1usize, true, SEG_COLLAB)] {
        if ui
            .interact(rect, egui::Id::new(("rpiforge-seg", index)), egui::Sense::click())
            .clicked()
            && snap.control.collab != want_collab
        {
            set_collab(shared, want_collab, snap.control.collab_supported);
        }
    }

    // ---- 工具条按钮：思考强度（h28 命中区，含图标与 chevron）----
    if ui
        .interact(thinking_btn, egui::Id::new("rpiforge-thinking-btn"), egui::Sense::click())
        .clicked()
    {
        open = if open == Open::Thinking { Open::None } else { Open::Thinking };
        just_opened = open != Open::None;
    }
    // 工具条按钮的悬停反馈：这些按钮在 Web 里是 hover:bg 的，原生之前完全没画，
    // 点了之后画面只有一小行状态行文字，观感就是「点了没反应」。
    // Git 按钮：切右栏面板（0=跟随 rail 选中项，1=Git）
    if ui.interact(git_btn, egui::Id::new("rpiforge-git-btn"), egui::Sense::click()).clicked() {
        let flag: u8 = ui
            .ctx()
            .data(|d| d.get_temp(egui::Id::new("rpiforge-right-panel")))
            .unwrap_or(0);
        ui.ctx()
            .data_mut(|d| d.insert_temp(egui::Id::new("rpiforge-right-panel"), if flag == 1 { 0u8 } else { 1u8 }));
    }

    // 附件按钮：悬停有底，点了弹出仓库文件列表（选一个就 @ 进草稿）
    let attach = ui.interact(attach_btn, egui::Id::new("rpiforge-attach"), egui::Sense::click());
    if attach.hovered() {
        painter.rect_filled(attach_btn, theme::corner(6.0), theme::color(p.bg_hover));
        attach.clone().on_hover_text("引用仓库里的文件");
    }
    // 加号只在「引擎就绪」时画：Web 在未就绪那一帧这几个按钮是空的，
    // 无条件画出来会让金图基线多一笔（一开始就是这么被门禁抓到的）
    if snap.is_ready() {
        let center = attach_btn.center();
        painter.line_segment(
            [pos2(center.x - 5.0, center.y), pos2(center.x + 5.0, center.y)],
            egui::Stroke::new(1.4, theme::color(p.ink_faint)),
        );
        painter.line_segment(
            [pos2(center.x, center.y - 5.0), pos2(center.x, center.y + 5.0)],
            egui::Stroke::new(1.4, theme::color(p.ink_faint)),
        );
    }
    if attach.clicked() {
        open = if open == Open::Files { Open::None } else { Open::Files };
        just_opened = open != Open::None;
    }
    // 命令面板：Ctrl+K 开关；↑↓ 选，Enter 执行，Esc 关闭
    let palette_key = egui::Id::new("rpiforge-palette-open");
    let palette_open: bool = ui.ctx().data(|d| d.get_temp(palette_key)).unwrap_or(false);
    if ui.input(|i| i.key_pressed(egui::Key::K) && (i.modifiers.command || i.modifiers.ctrl)) {
        ui.ctx().data_mut(|d| d.insert_temp(palette_key, !palette_open));
    }
    let palette_open: bool = ui.ctx().data(|d| d.get_temp(palette_key)).unwrap_or(false);
    if palette_open {
        let bg_view: crate::bg::BgView = ui
            .ctx()
            .data(|d| d.get_temp(crate::bg::view_id()))
            .unwrap_or_default();
        // 条目：动作 + 会话 + 面板
        let mut entries: Vec<(String, String)> = vec![
            ("新建会话".to_string(), "new".to_string()),
            ("压缩上下文".to_string(), "compact".to_string()),
            ("切换浅/深色".to_string(), "theme".to_string()),
            ("导出当前会话（Markdown）".to_string(), "export".to_string()),
            ("取消排队".to_string(), "cancel_queue".to_string()),
            ("执行计划".to_string(), "execute_plan".to_string()),
            ("切换界面语言（系统 / 中文 / English）".to_string(), "lang".to_string()),
            ("打开设置".to_string(), "settings".to_string()),
            ("快捷键帮助".to_string(), "help".to_string()),
        ];
        for row in bg_view.sessions.iter().take(8) {
            entries.push((crate::itext!("切到会话：{}", row.title), format!("session:{}", row.id)));
        }
        for index in 1..=11usize {
            entries.push((crate::itext!("面板：{}", crate::panel::label(index)), format!("rail:{index}")));
        }
        let query_key = egui::Id::new("rpiforge-palette-query");
        let mut query: String = ui.ctx().data(|d| d.get_temp(query_key)).unwrap_or_default();
        let needle = query.trim().to_lowercase();
        let items: Vec<(String, String)> = entries
            .into_iter()
            .filter(|(label, _)| needle.is_empty() || label.to_lowercase().contains(&needle))
            .take(10)
            .collect();
        let cursor_key = egui::Id::new("rpiforge-palette-cursor");
        let mut cursor: usize = ui.ctx().data(|d| d.get_temp(cursor_key)).unwrap_or(0);
        cursor = cursor.min(items.len().saturating_sub(1));
        if ui.input(|i| i.key_pressed(egui::Key::ArrowDown)) {
            cursor = (cursor + 1).min(items.len().saturating_sub(1));
        }
        if ui.input(|i| i.key_pressed(egui::Key::ArrowUp)) {
            cursor = cursor.saturating_sub(1);
        }

        let card = Rect::from_min_size(pos2(400.0, 140.0), vec2(520.0, 56.0 + items.len() as f32 * 22.0 + 8.0));
        crate::shell::soft_shadow(&painter, card, 14.0, 10.0, 22.0, 2);
        painter.rect_filled(card, theme::corner(14.0), theme::color(p.bg_elevated));
        painter.rect_stroke(card, theme::corner(14.0), egui::Stroke::new(1.0, theme::color(p.border)), egui::StrokeKind::Inside);
        let box_rect = Rect::from_min_size(pos2(card.left() + 10.0, card.top() + 10.0), vec2(card.width() - 20.0, 28.0));
        painter.rect_filled(box_rect, theme::corner(8.0), theme::color(p.bg_subtle));
        let edit_rect = Rect::from_min_size(pos2(box_rect.left() + 8.0, box_rect.top() + 4.0), vec2(box_rect.width() - 16.0, 20.0));
        ui.put(
            edit_rect,
            egui::TextEdit::singleline(&mut query)
                .frame(egui::Frame::NONE)
                .font(egui::FontId::new(12.5, egui::FontFamily::Proportional))
                .text_color(theme::color(p.ink))
                .margin(egui::Margin::symmetric(0, 0)),
        );
        if query.is_empty() {
            text(&painter, box_rect.left() + 8.0, box_rect.top() + 6.0, 12.0, theme::color(p.ink_faint), "输入命令、会话或面板…（↑↓ 选，Enter 执行）");
        }
        let mut chosen: Option<String> = None;
        let mut y = box_rect.bottom() + 6.0;
        for (index, (label, action)) in items.iter().enumerate() {
            let row = Rect::from_min_size(pos2(card.left() + 8.0, y), vec2(card.width() - 16.0, 22.0));
            if index == cursor {
                painter.rect_filled(row, theme::corner(6.0), theme::color(p.bg_selected));
            }
            text(&painter, row.left() + 8.0, row.top() + 3.0, 11.5, theme::color(p.ink_muted), label);
            if ui.interact(row, egui::Id::new(("rpiforge-palette", index)), egui::Sense::click()).clicked() {
                chosen = Some(action.clone());
            }
            y += 22.0;
        }
        if ui.input(|i| i.key_pressed(egui::Key::Enter)) && !items.is_empty() {
            chosen = Some(items[cursor].1.clone());
        }
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            ui.ctx().data_mut(|d| d.insert_temp(palette_key, false));
        }
        if let Some(action) = chosen {
            ui.ctx().data_mut(|d| d.insert_temp(palette_action_id(), Some(action)));
            ui.ctx().data_mut(|d| d.insert_temp(palette_key, false));
        }
        ui.ctx().data_mut(|d| {
            d.insert_temp(query_key, query);
            d.insert_temp(cursor_key, cursor);
        });
    }

    // F1 快捷键帮助（F1 或 Esc 关闭）
    let help_open: bool = ui
        .ctx()
        .data(|d| d.get_temp::<bool>(egui::Id::new("rpiforge-help")))
        .unwrap_or(false);
    if ui.input(|i| i.key_pressed(egui::Key::F1)) {
        ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new("rpiforge-help"), !help_open));
    }
    let help_open: bool = ui
        .ctx()
        .data(|d| d.get_temp::<bool>(egui::Id::new("rpiforge-help")))
        .unwrap_or(false);
    if help_open {
        let card = HELP_CARD;
        crate::shell::soft_shadow(&painter, card, 14.0, 8.0, 18.0, 2);
        painter.rect_filled(card, theme::corner(14.0), theme::color(p.bg_elevated));
        painter.rect_stroke(
            card,
            theme::corner(14.0),
            egui::Stroke::new(1.0, theme::color(p.border)),
            egui::StrokeKind::Inside,
        );
        text(&painter, card.left() + 18.0, card.top() + 14.0, 14.0, theme::color(p.ink), "快捷键");
        let rows = [
            ("Enter", "发送（Shift+Enter 换行）"),
            ("Esc", "停止当前这一轮"),
            ("@", "引用仓库文件（补全）"),
            ("拖拽文件", "追加 @路径"),
            ("Home / End", "转录跳到顶部 / 底部"),
            ("滚轮", "转录、会话列表、右栏都可滚"),
            ("双击会话", "重命名（回车保存 / Esc 取消）"),
            ("F1", "打开 / 关闭这张卡片"),
        ];
        let mut y = card.top() + 44.0;
        for (key, what) in rows {
            text(&painter, card.left() + 18.0, y, 12.0, theme::color(p.accent_strong), key);
            text(&painter, card.left() + 120.0, y, 12.0, theme::color(p.ink_muted), what);
            y += 22.0;
        }
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) || ui.input(|i| i.pointer.any_click() && !card.contains(ui.input(|i| i.pointer.interact_pos()).unwrap_or(pos2(-9.0, -9.0)))) {
            ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new("rpiforge-help"), false));
        }
    }

    let hints = [
        (shield_btn, crate::itext!("文件权限：{}（点击切换）", snap.control.io_tier.label())),
        (plan_btn, if snap.control.plan_mode { "计划模式：开（只读工具）".to_string() } else { "计划模式：关".to_string() }),
        (thinking_btn, crate::itext!("思考强度：{}", level_label(&snap.control.thinking))),
        (compact_btn, "压缩上下文".to_string()),
        (sound_btn, if snap.control.sound { "完成提示音：开".to_string() } else { "完成提示音：关".to_string() }),
        (git_btn, "右栏切到 Git 改动与 diff".to_string()),
    ];
    for (rect, hint) in hints {
        let resp = ui.interact(rect, egui::Id::new(("rpiforge-hover", rect.left() as i32)), egui::Sense::hover());
        if resp.hovered() {
            painter.rect_filled(rect, theme::corner(6.0), theme::color(p.bg_hover));
            resp.on_hover_text(hint);
        }
    }
    // 一次性提示做成右侧 toast：状态行那 12px 小字看不见，反馈等于没有
    if let Some((notice, at)) = &snap.control.notice {
        if at.elapsed() < std::time::Duration::from_secs(4) {
            let toast = Rect::from_min_size(
                pos2(crate::shell::viewport().0 - 268.0, 72.0),
                vec2(256.0, 30.0),
            );
            crate::shell::soft_shadow(&painter, toast, 10.0, 4.0, 10.0, 2);
            painter.rect_filled(toast, theme::corner(10.0), theme::color(p.bg_elevated));
            painter.rect_stroke(
                toast,
                theme::corner(10.0),
                egui::Stroke::new(1.0, theme::color(p.border)),
                egui::StrokeKind::Inside,
            );
            let label: String = notice.chars().take(30).collect();
            text(&painter, toast.left() + 12.0, toast.top() + 8.0, 12.0, theme::color(p.ink), &label);
        }
    }

    // ---- 工具条：权限档位（盾牌按钮，切文件 IO 能力声明）----
    if ui
        .interact(shield_btn, egui::Id::new("rpiforge-shield-btn"), egui::Sense::click())
        .clicked()
    {
        open = if open == Open::Io { Open::None } else { Open::Io };
        just_opened = open != Open::None;
    }

    // ---- 工具条：计划模式（切真实工具集）、压缩上下文（compact）----
    if snap.is_ready()
        && ui
            .interact(plan_btn, egui::Id::new("rpiforge-plan-btn"), egui::Sense::click())
            .clicked()
    {
        if let Some(handle) = handle {
            handle.set_plan_mode(!snap.control.plan_mode);
        }
        if let Some(shared) = shared {
            if let Ok(mut guard) = shared.lock() {
                guard.control.pending = Some("set_active_tools".to_string());
                guard.control.error = None;
            }
        }
    }
    if snap.is_ready()
        && ui
            .interact(compact_btn, egui::Id::new("rpiforge-compact-btn"), egui::Sense::click())
            .clicked()
    {
        if let Some(handle) = handle {
            handle.compact();
        }
    }

    // ---- 工具条：完成提示音（壳侧偏好，不下发内核）----
    if ui
        .interact(sound_btn, egui::Id::new("rpiforge-sound-btn"), egui::Sense::click())
        .clicked()
    {
        if let Some(shared) = shared {
            if let Ok(mut guard) = shared.lock() {
                guard.control.sound = !guard.control.sound;
                let text_value = if guard.control.sound { "完成提示音：开" } else { "完成提示音：关" };
                guard.control.notify(text_value);
            }
        }
    }

    // ---- 状态行模型文本：点击切模型（内核已就绪才给点）----
    if snap.is_ready()
        && ui
            .interact(model_anchor, egui::Id::new("rpiforge-model-btn"), egui::Sense::click())
            .clicked()
    {
        open = if open == Open::Model { Open::None } else { Open::Model };
        just_opened = open != Open::None;
    }

    // 任务面板里点的「允许/拒绝」也走这条通道（面板只写意图，派发在这里做）
    let panel_answer: Option<(String, bool)> = ctx
        .data(|d| d.get_temp(egui::Id::new("rpiforge-io-answer")));
    if let Some((id, allow)) = panel_answer {
        if let Some(handle) = handle {
            handle.answer_io(id, allow);
        }
        ctx.data_mut(|d| d.insert_temp(egui::Id::new("rpiforge-io-answer"), Option::<(String, bool)>::None));
    }

    // ---- 审批卡片（询问档）：内核在等应答，不点就一直挂着 ----
    if let Some(first) = snap.control.pending_io.first() {
        let card = APPROVAL_RECT;
        let painter = ui.painter().clone();
        crate::shell::soft_shadow(&painter, card, 12.0, 6.0, 14.0, 2);
        painter.rect_filled(card, theme::corner(12.0), theme::color(p.bg_elevated));
        painter.rect_stroke(
            card,
            theme::corner(12.0),
            egui::Stroke::new(1.0, theme::color(p.border)),
            egui::StrokeKind::Inside,
        );
        let mut headline = crate::itext!("内核想{}", first.summary);
        if snap.control.pending_io.len() > 1 {
            headline.push_str(&crate::itext!("（还有 {} 条）", snap.control.pending_io.len() - 1));
        }
        text(&painter, card.left() + 14.0, card.top() + 8.0, 12.0, theme::color(p.ink), &headline);
        text(
            &painter,
            card.left() + 14.0,
            card.top() + 26.0,
            11.0,
            theme::color(p.ink_faint),
            "原生壳按你的选择去执行；拒绝会把原因回给内核",
        );
        let allow = Rect::from_min_size(pos2(card.right() - 148.0, card.top() + 10.0), vec2(62.0, 24.0));
        let deny = Rect::from_min_size(pos2(card.right() - 78.0, card.top() + 10.0), vec2(62.0, 24.0));
        painter.rect_filled(allow, theme::corner(6.0), theme::color(p.accent));
        painter.rect_filled(deny, theme::corner(6.0), theme::color(p.bg_selected));
        text(&painter, allow.left() + 18.0, allow.top() + 4.0, 12.0, egui::Color32::WHITE, crate::i18n::t("允许"));
        text(&painter, deny.left() + 18.0, deny.top() + 4.0, 12.0, theme::color(p.ink_muted), crate::i18n::t("拒绝"));
        if ui.interact(allow, egui::Id::new("rpiforge-io-allow"), egui::Sense::click()).clicked() {
            if let Some(handle) = handle {
                handle.answer_io(first.id.clone(), true);
            }
        }
        if ui.interact(deny, egui::Id::new("rpiforge-io-deny"), egui::Sense::click()).clicked() {
            if let Some(handle) = handle {
                handle.answer_io(first.id.clone(), false);
            }
        }
    }

    if open == Open::None {
        ctx.data_mut(|d| d.insert_temp(open_id(), open));
        return;
    }

    // ---- 弹层 ----
    let (items, anchor) = match open {
        Open::Thinking => (thinking_items(snap), thinking_btn),
        Open::Model => (model_items(snap), model_anchor),
        Open::Io => (io_items(snap), shield_btn),
        Open::Files => {
            let cwd: Option<std::path::PathBuf> =
                ui.ctx().data(|d| d.get_temp(egui::Id::new("rpiforge-cwd")));
            let files = cwd.map(|cwd| crate::git::list_files(&cwd)).unwrap_or_default();
            let mut items: Vec<Item> = files
                .iter()
                .take(10)
                .map(|path| Item::row(path.clone(), path.clone(), false))
                .collect();
            if items.is_empty() {
                items.push(Item::header("仓库里没有可引用的文件"));
            }
            (items, attach_btn)
        }
        Open::None => (Vec::new(), thinking_btn),
    };
    // 只有「@ 文件补全」这种纯列表才需要「没有可选项就别弹」。
    // 模型 / 思考 / 权限三档弹层即使只有表头也要开——「内核未返回可用模型」这句
    // 本身就是反馈；默默关掉等于点了没反应（自检一直红在这条上）。
    if open == Open::Files && !items.iter().any(|item| !item.header) {
        ctx.data_mut(|d| d.insert_temp(open_id(), Open::None));
        return;
    }

    let (width, height, offsets) = layout(&items);
    let rect = Rect::from_min_size(pos2(anchor.left(), anchor.top() - 6.0 - height), vec2(width, height));

    // 阴影 + 底 + 1px 边（与 Web 的 material-popover 同层次：底—边—内容）
    crate::shell::soft_shadow(&painter, rect, 12.0, 4.0, 12.0, 2);
    painter.rect_filled(rect, theme::corner(12.0), theme::color(p.bg_elevated));
    painter.rect_stroke(
        rect,
        theme::corner(12.0),
        egui::Stroke::new(1.0, theme::color(p.border)),
        egui::StrokeKind::Inside,
    );

    let hover = ctx.input(|i| i.pointer.hover_pos());
    let mut picked: Option<String> = None;
    for (index, offset) in offsets.iter().enumerate() {
        let item = &items[index];
        if item.header {
            text(&painter, rect.left() + 10.0, rect.top() + offset + 4.0, 10.0, theme::color(p.ink_faint), &item.label);
            continue;
        }
        let row = Rect::from_min_size(
            pos2(rect.left() + PAD, rect.top() + offset),
            vec2(rect.width() - PAD * 2.0, ROW_H),
        );
        if let Some(pos) = hover {
            if row.contains(pos) {
                painter.rect_filled(row, theme::corner(8.0), theme::color(p.bg_selected));
            }
        }
        if item.active {
            // 勾选：两笔折线（不引字体图元，和发送键箭头同一个画法）
            let accent = theme::color(p.accent);
            let cy = row.center().y;
            painter.line_segment([pos2(row.left() + 8.0, cy), pos2(row.left() + 11.0, cy + 3.0)], egui::Stroke::new(1.6, accent));
            painter.line_segment([pos2(row.left() + 11.0, cy + 3.0), pos2(row.left() + 16.0, cy - 3.0)], egui::Stroke::new(1.6, accent));
        }
        let color = if item.active { theme::color(p.ink) } else { theme::color(p.ink_muted) };
        text(&painter, row.left() + 22.0, row.top() + 5.5, 12.0, color, &item.label);
        if ui
            .interact(row, egui::Id::new(("rpiforge-ctrl-row", index)), egui::Sense::click())
            .clicked()
        {
            picked = item.key.clone();
        }
    }

    // 点空白处关闭：先判行点击，避免「点行」和「点外面」同时成立
    let outside = ctx.input(|i| {
        i.pointer.any_click()
            && i.pointer.interact_pos().map(|pos| !rect.contains(pos)).unwrap_or(false)
    });
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        open = Open::None;
    }

    if let Some(key) = picked {
        dispatch(open, &key, snap, shared, handle, draft);
        open = Open::None;
    } else if outside && !just_opened {
        open = Open::None;
    }
    ctx.data_mut(|d| d.insert_temp(open_id(), open));
}

fn set_collab(shared: Option<&Shared>, collab: bool, supported: bool) {
    if let Some(shared) = shared {
        if let Ok(mut guard) = shared.lock() {
            guard.control.collab = collab;
            guard.control.error = collab_note(collab, supported).map(str::to_string);
            // 不 bump revision：控制面变化与转录排版无关，动 revision 会让整屏 galley 重排
        }
    }
}

fn dispatch(
    open: Open,
    key: &str,
    snap: &Snapshot,
    shared: Option<&Shared>,
    handle: Option<&RuntimeHandle>,
    draft: Option<&mut String>,
) {
    match open {
        Open::Files => {
            if let Some(draft) = draft {
                if !draft.is_empty() && !draft.ends_with(' ') {
                    draft.push(' ');
                }
                draft.push('@');
                draft.push_str(key);
                draft.push(' ');
            }
        }
        Open::Thinking => {
            if let Some(handle) = handle {
                handle.set_thinking(key.to_string());
            }
            mark_pending(shared, "set_thinking_level");
        }
        Open::Io => {
            let tier = if key == crate::fileio::Tier::Write.label() {
                crate::fileio::Tier::Write
            } else if key == crate::fileio::Tier::Ask.label() {
                crate::fileio::Tier::Ask
            } else {
                crate::fileio::Tier::ReadOnly
            };
            if let Some(handle) = handle {
                handle.set_io_tier(tier);
            }
            mark_pending(shared, "configure_file_io");
        }
        Open::Model => {
            let Some(option) = snap
                .control
                .models
                .iter()
                .find(|option| model_key(&option.provider, &option.model_id) == key)
            else {
                return;
            };
            if let Some(handle) = handle {
                handle.set_model(Some(option.provider.clone()), option.model_id.clone());
            }
            mark_pending(shared, "set_model");
        }
        Open::None => {}
    }
}

#[cfg(test)]
mod io_menu_tests {
    use super::*;

    #[test]
    fn 权限菜单三档且待批准请求有摘要() {
        let mut snap = Snapshot::idle(std::path::Path::new("/tmp"));
        snap.control.io_tier = crate::fileio::Tier::ReadOnly;
        let items = io_items(&snap);
        assert_eq!(items.len(), 3);
        assert_eq!(items[0].label, "只读");
        assert!(items[0].active, "默认档位要打勾");
        snap.control.io_tier = crate::fileio::Tier::Ask;
        let items = io_items(&snap);
        assert!(items[2].active);
        assert!(!items[0].active);

        let read = json!({"type":"file_io_request","requestId":"r9","operation":"read_text_file","path":"C:/repo/src/main.rs"});
        let pending = pending_io(&read).expect("要入队");
        assert_eq!(pending.id, "r9");
        assert!(pending.summary.contains("读取") && pending.summary.ends_with("src/main.rs"));
        let write = json!({"type":"file_io_request","requestId":"w9","operation":"write_text_file","path":"a.txt","content":"x"});
        assert!(pending_io(&write).unwrap().summary.contains("写入"));
        // 桌面工具请求也进同一条审批队列
        let tool = json!({"type":"external_tool_request","requestId":"t1","toolName":"desktop_open_url","arguments":{"url":"https://x"}});
        assert!(pending_io(&tool).unwrap().summary.contains("desktop_open_url"));
        assert!(pending_io(&json!({"type":"file_io_request"})).is_none());
    }
}

fn mark_pending(shared: Option<&Shared>, command: &str) {
    if let Some(shared) = shared {
        if let Ok(mut guard) = shared.lock() {
            guard.control.pending = Some(command.to_string());
            guard.control.error = None;
        }
    }
}

/// 让 runtime 侧构造可用档位也用同一条路径（避免两处各写一份 Arc 转换）。
pub fn arc_levels(levels: Vec<String>) -> Arc<Vec<String>> {
    Arc::new(levels)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn get_state_解析出模型与思考档位() {
        let value = json!({"modelId":"claude-opus-4-8","model":"Claude Opus 4.8","provider":"anthropic","thinkingLevel":"medium"});
        let (model, thinking) = parse_get_state(&value);
        let model = model.expect("要拿到模型");
        assert_eq!(model.model, "claude-opus-4-8");
        assert_eq!(model.provider.as_deref(), Some("anthropic"));
        assert_eq!(thinking, "medium");
        let wrapped = json!({"data":{"modelId":"gpt-6","provider":"openai","thinkingLevel":"low"}});
        assert_eq!(parse_get_state(&wrapped).1, "low");
        let empty = parse_get_state(&json!({}));
        assert!(empty.0.is_none());
        assert!(empty.1.is_empty());
    }

    #[test]
    fn 可用档位三种形态都吃得下() {
        assert_eq!(parse_available_levels(&json!(["low", "high"])), vec!["low", "high"]);
        assert_eq!(parse_available_levels(&json!({"levels": ["off", "max"]})), vec!["off", "max"]);
        assert_eq!(
            parse_available_levels(&json!({"levels": [{"level": "medium"}, {"level": "medium"}]})),
            vec!["medium"]
        );
        assert!(parse_available_levels(&json!({"weird": 1})).is_empty());
    }

    #[test]
    fn 可用模型会丢掉没有_modelId_的条目() {
        let models = parse_available_models(&json!([
            {"provider": "anthropic", "modelId": "claude-opus-4-8", "name": "Opus"},
            {"provider": "openai", "name": "没有 id"},
            {"provider": "anthropic", "modelId": "claude-opus-4-8", "name": "Opus"}
        ]));
        assert_eq!(models.len(), 1, "缺 id 与重复项都要去掉");
        assert_eq!(models[0].name, "Opus");
        assert_eq!(model_key(&models[0].provider, &models[0].model_id), "anthropic:claude-opus-4-8");
    }

    #[test]
    fn 菜单档位以内核声明为准并补回当前值() {
        // 内核声明了哪些就列哪些，顺序也照内核（实机就是 off..max 七档）
        let kernel = ["off", "minimal", "low", "medium", "high", "xhigh", "max"];
        let declared: Vec<String> = kernel.iter().map(|l| l.to_string()).collect();
        assert_eq!(curated_levels(&declared, "medium"), declared);
        // 拿不到档位表：兜底三档
        assert_eq!(curated_levels(&[], ""), vec!["low", "medium", "high"]);
        // 回读的当前值不在表里（比如内核换了一套命名）：也要出现在首位，否则菜单看不到现状
        assert_eq!(curated_levels(&["low".into()], "xhigh")[0], "xhigh");
        // 极端：表被过滤空、又没有当前值，至少留一个能点的
        assert_eq!(curated_levels(&[], ""), vec!["low", "medium", "high"]);
    }

    #[test]
    fn 每个档位都有中文标签() {
        for level in ALL_THINKING {
            assert!(!level_label(level).is_empty(), "{level} 没标签");
        }
        assert_eq!(level_label("medium"), "均衡");
        assert_eq!(level_label("不认识的档位"), "自动");
    }

    #[test]
    fn 命令帧的形状受单测保护() {
        assert_eq!(
            set_model_frame(Some("anthropic"), "claude-opus-4-8"),
            json!({"type": "set_model", "provider": "anthropic", "modelId": "claude-opus-4-8"})
        );
        assert_eq!(set_model_frame(None, "x"), json!({"type": "set_model", "modelId": "x"}));
        assert_eq!(set_thinking_frame("high"), json!({"type": "set_thinking_level", "level": "high"}));
    }

    #[test]
    fn 计划模式只下发内核真有的只读工具() {
        let all: Vec<String> = ["read", "bash", "edit", "write", "docs", "durable", "powershell"]
            .iter()
            .map(|t| t.to_string())
            .collect();
        assert_eq!(read_only_tools(&all), vec!["read", "docs"]);
        // 内核没有 docs 时只给 read（绝不把不存在的工具名塞进去）
        assert_eq!(read_only_tools(&["read".to_string(), "bash".to_string()]), vec!["read"]);
        assert!(read_only_tools(&[]).is_empty());
    }

    #[test]
    fn 计划模式选中态只看内核回读的工具集() {
        assert!(plan_mode_active(&["read".into(), "docs".into()]));
        assert!(!plan_mode_active(&["read".into(), "bash".into()]));
        // 空集是「没回读到」，不是「只读」——否则内核没起来也会显示计划模式开着
        assert!(!plan_mode_active(&[]));
    }

    #[test]
    fn 上下文占用与工具列表的解析() {
        let data = json!({"context": {"tokens": 1200, "window": 200000, "percent": 0.6}});
        let context = parse_context(&data).expect("要解析出上下文");
        assert_eq!(context.tokens, 1200);
        assert_eq!(context.window, 200000);
        assert!((context.percent - 0.6).abs() < 1e-6);
        // 没有 context 字段 / 全零：当作没回读到，不显示 0%
        assert!(parse_context(&json!({})).is_none());
        assert!(parse_context(&json!({"context": {"tokens": 0, "window": 0}})).is_none());

        let tools = json!({"tools": ["read", {"name": "bash"}, "read"], "activeTools": ["read"]});
        assert_eq!(parse_tool_list(tools.get("tools")), vec!["read", "bash"]);
        assert_eq!(parse_tool_list(Some(&json!(["docs"]))), vec!["docs"]);
        assert!(parse_tool_list(None).is_empty());
    }

    #[test]
    fn 两条新命令的帧形状受单测保护() {
        assert_eq!(compact_frame(), json!({"type": "compact"}));
        assert_eq!(
            active_tools_frame(&["read".to_string(), "docs".to_string()]),
            json!({"type": "set_active_tools", "tools": ["read", "docs"]})
        );
    }

    #[test]
    fn 外部工具请求会被立刻拒绝而不是干等() {
        let request = json!({"type":"external_tool_request","requestId":"r1","toolName":"browser","arguments":{}});
        assert_eq!(
            deny_frame(&request),
            Some(json!({"type":"external_tool_response","requestId":"r1","cancelled":true}))
        );
        assert!(denied_notice(&request).contains("browser"));
        // 别的帧一律不碰
        assert!(deny_frame(&json!({"type":"message_update"})).is_none());
        // 缺 requestId 的坏帧不能瞎回
        assert!(deny_frame(&json!({"type":"external_tool_request"})).is_none());
    }

    #[test]
    fn 协作缺口只在选中且内核没声明时才提示() {
        assert!(collab_note(false, false).is_none(), "单 Agent 不该有提示");
        assert!(collab_note(false, true).is_none());
        assert!(collab_note(true, true).is_none(), "内核以后声明了命令就不该再提示");
        assert!(collab_note(true, false).is_some());
    }
}
