//! 内核事件循环：spawn rpi、订阅事件、把结果写进 UiState。
//!
//! 线程模型：kept simple —— 一个 std 线程跑一个 current_thread tokio 运行时。
//! 绘制线程（eframe/winit）只读 Snapshot，两边不共享锁以外的东西。
//!
//! 事件解析刻意「宽进」：不认识的帧照样计数并记 last_event，文本增量只认
//! core-rpc 的 read_text_delta（它已经处理了两种嵌套）。真实 schema 的样本
//! 会落在 <session_dir>/events.jsonl，需要更细的字段时照样本加。

use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use rpiforge_core_rpc::{read_text_delta, read_thinking_delta, LaunchOptions, RpcSession};
use serde_json::{json, Value};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};

use crate::state::{Engine, Message, Role, Shared};

#[derive(Clone, Debug)]
pub struct RuntimeConfig {
    pub kernel: PathBuf,
    pub session_dir: PathBuf,
    /// 内核的工作目录（会话里就是它）
    pub cwd: PathBuf,
    /// 可选：启动后切到指定模型（和 Web 侧同一个命令）
    pub model: Option<String>,
    /// 可选：从某个内核会话文件接着往下聊（切换会话时用）
    pub resume: Option<PathBuf>,
}

/// 界面 → 内核 的命令。
#[derive(Debug, Clone)]
pub enum KernelCommand {
    Prompt(String),
    /// Alt+Enter 排队：内核 queue_message（deliverAs = nextTurn，本轮结束后自动发出）
    QueuePrompt(String),
    Abort,
    /// 切模型（内核 set_model；provider 可选，内核归一化后回传）
    SetModel { provider: Option<String>, model_id: String },
    /// 切思考强度（内核 set_thinking_level）
    SetThinking(String),
    /// 计划模式：只读工具集 <-> 全量工具集（内核 set_active_tools）
    SetPlanMode(bool),
    /// 压缩上下文（内核 compact）
    Compact,
    /// 调一个包命令（内核 invoke_package_command，结果是正常 prompt 流程）
    InvokePackage(String),
    /// 关标签：真的结束这个内核（退出 drive 循环 → session drop → 子进程收尾）
    Shutdown,
    /// 取消排队：Some(entryId) 取消一条，None 取消全部
    CancelQueued(Option<String>),
    /// 文件 IO 权限档位（内核 configure_file_io）
    SetIoTier(crate::fileio::Tier),
    /// 询问档下用户点了允许/拒绝
    AnswerIo { id: String, allow: bool },
}

#[derive(Clone)]
pub struct RuntimeHandle {
    pub tx: UnboundedSender<KernelCommand>,
}

impl RuntimeHandle {
    pub fn prompt(&self, text: impl Into<String>) {
        let _ = self.tx.send(KernelCommand::Prompt(text.into()));
    }

    pub fn queue_prompt(&self, text: impl Into<String>) {
        let _ = self.tx.send(KernelCommand::QueuePrompt(text.into()));
    }

    pub fn invoke_package(&self, command: impl Into<String>) {
        let _ = self.tx.send(KernelCommand::InvokePackage(command.into()));
    }

    /// 取消排队（None = 全部取消）
    pub fn cancel_queued(&self, entry_id: Option<String>) {
        let _ = self.tx.send(KernelCommand::CancelQueued(entry_id));
    }

    /// 关标签时调：结束内核线程与子进程（只 drop 句柄不够——select 里的分支会静默禁用）
    pub fn shutdown(&self) {
        let _ = self.tx.send(KernelCommand::Shutdown);
    }

    pub fn abort(&self) {
        let _ = self.tx.send(KernelCommand::Abort);
    }

    pub fn set_model(&self, provider: Option<String>, model_id: String) {
        let _ = self.tx.send(KernelCommand::SetModel { provider, model_id });
    }

    pub fn set_thinking(&self, level: String) {
        let _ = self.tx.send(KernelCommand::SetThinking(level));
    }

    pub fn set_plan_mode(&self, on: bool) {
        let _ = self.tx.send(KernelCommand::SetPlanMode(on));
    }

    pub fn compact(&self) {
        let _ = self.tx.send(KernelCommand::Compact);
    }

    pub fn set_io_tier(&self, tier: crate::fileio::Tier) {
        let _ = self.tx.send(KernelCommand::SetIoTier(tier));
    }

    pub fn answer_io(&self, id: String, allow: bool) {
        let _ = self.tx.send(KernelCommand::AnswerIo { id, allow });
    }
}

pub fn start(config: RuntimeConfig, state: Shared) -> RuntimeHandle {
    let (prompt_tx, prompt_rx) = unbounded_channel::<KernelCommand>();
    let session_dir = config.session_dir.clone();
    std::thread::Builder::new()
        .name("rpiforge-kernel".into())
        .spawn(move || {
            if let Err(error) = std::fs::create_dir_all(&session_dir) {
                set_failed(&state, crate::itext!("会话目录建不出来：{error}", error = error));
                return;
            }
            let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
                Ok(rt) => rt,
                Err(error) => {
                    set_failed(&state, crate::itext!("tokio 运行时起不来：{error}", error = error));
                    return;
                }
            };
            runtime.block_on(drive(config, state, prompt_rx));
        })
        .expect("内核线程启动失败");
    RuntimeHandle { tx: prompt_tx }
}

fn set_failed(state: &Shared, reason: String) {
    if let Ok(mut guard) = state.lock() {
        guard.engine = Engine::Failed { reason };
    }
}

async fn drive(config: RuntimeConfig, state: Shared, mut cmd_rx: UnboundedReceiver<KernelCommand>) {
    let mut options = LaunchOptions::new(&config.session_dir, &config.cwd);
    if let Some(resume) = &config.resume {
        options = options.with_resume(resume.clone());
    }
    let session = match RpcSession::spawn(&config.kernel, &options).await {
        Ok(session) => session,
        Err(error) => {
            set_failed(&state, format!("{error}"));
            return;
        }
    };

    if let Some(model) = &config.model {
        let _ = session.call(json!({ "type": "set_model", "modelId": model })).await;
    }
    // 协作模式：内核 v0.36.0 的 52 条命令里没有协作命令。这里按 ready 帧如实记下能力，
    // 界面照它决定「切到协作时是提示缺口还是真的下发命令」——不写死，也不静默降级。
    let collab_supported = session.supports_command("set_collaboration_mode");
    if let Ok(mut guard) = state.lock() {
        guard.control.collab_supported = collab_supported;
    }
    // 文件 IO：先按当前档位声明一次能力，内核才会把读/写派给壳（不发就永远不会问）
    let tier = state
        .lock()
        .map(|guard| guard.control.io_tier)
        .unwrap_or(crate::fileio::Tier::ReadOnly);
    let _ = session.call(crate::fileio::configure_frame(tier)).await;
    // 桌面集成的外部工具（打开链接 / 剪贴板 / 提示）：声明一次，内核才会派过来
    if session.supports_command("configure_external_tools") {
        let frame = crate::desktop::configure_frame();
        crate::journal::append_command(&config.session_dir, &frame);
        let _ = session.call(frame).await;
    }
    // 模型 / 思考档位 / 可用集合全部走内核回读：界面只显示后端真值
    read_back(&session, &state).await;

    let events_path = config.session_dir.join("events.jsonl");
    let mut events_log = std::fs::File::create(&events_path).ok();
    let mut rx = session.subscribe();
    // MCP 工具调用是阻塞的（起子进程 + 握手 + 调用）：它们跑在 std 线程里，
    // 回包从这条通道送回事件循环，事件循环本身不被卡住。
    let (out_tx, mut out_rx) = unbounded_channel::<Value>();

    loop {
        tokio::select! {
            // 后台线程（MCP）产生的回包
            outgoing = out_rx.recv() => {
                if let Some(frame) = outgoing {
                    let _ = session.call(frame).await;
                }
            }
            incoming = rx.recv() => match incoming {
                Ok(value) => {
                    if let Some(log) = events_log.as_mut() {
                        let _ = writeln!(log, "{value}");
                    }
                    // 外部工具请求：内核在等客户端执行工具。原生壳没有这些宿主实现，
                    // 就按契约立刻回 cancelled（而不是让内核干等到超时），并把原因写进状态行。
                    // 文件 IO：内核请壳代读/代写。按当前档位真的去做并应答（形状见 fileio.rs）
                    let tier = state
                        .lock()
                        .map(|guard| guard.control.io_tier)
                        .unwrap_or(crate::fileio::Tier::ReadOnly);
                    let kind = value.get("type").and_then(|v| v.as_str()).unwrap_or_default();
                    let is_io = kind == "file_io_request";
                    let is_tool = crate::desktop::is_request(&value);
                    if (is_io || is_tool) && tier.needs_approval() {
                        // 询问档：不自动应答，入队等用户点（内核那边带自己的超时）
                        if let Some(pending) = crate::controls::pending_io(&value) {
                            if let Ok(mut guard) = state.lock() {
                                let list = std::sync::Arc::make_mut(&mut guard.control.pending_io);
                                if !list.iter().any(|item| item.id == pending.id) {
                                    list.push(pending);
                                }
                            }
                        }
                    } else if is_io {
                        if let Some(reply) = crate::fileio::reply(&value, tier) {
                            let _ = session.call(reply).await;
                        }
                    } else if is_tool {
                        // 只读档不执行桌面动作；可写档直接做，并把结果按内核的形状回包
                        if tier.write_enabled() {
                            let tool_name = value
                                .get("name")
                                .and_then(|v| v.as_str())
                                .unwrap_or_default()
                                .to_string();
                            if crate::mcp::handles(&tool_name) || crate::browser::handles(&tool_name) || crate::browser_cdp::handles(&tool_name) {
                                // MCP / 浏览器抓取都可能在网络或子进程上等：放线程里跑，
                                // 回包经 out_tx 回事件循环（事件流不被卡住）
                                let mut request = value.clone();
                                request["__session_dir"] =
                                    serde_json::json!(config.session_dir.to_string_lossy());
                                let tx = out_tx.clone();
                                std::thread::spawn(move || {
                                    let reply = external_reply(&tool_name, &request);
                                    let _ = tx.send(reply);
                                });
                            } else {
                                let reply = crate::desktop::reply_for(&value);
                                let _ = session.call(reply).await;
                            }
                        } else if let Some(reply) = crate::controls::deny_frame(&value) {
                            let _ = session.call(reply).await;
                            if let Ok(mut guard) = state.lock() {
                                guard.control.error = Some("只读档不执行桌面工具".to_string());
                            }
                        }
                    }
                    apply_event(&state, &value);
                }
                // 通道关闭 = 内核进程退出
                Err(_) => {
                    set_failed(&state, session.stderr_tail().lines().last().unwrap_or("内核已退出").to_string());
                    return;
                }
            },
            cmd = cmd_rx.recv() => match cmd {
                Some(KernelCommand::Prompt(text)) => {
                    let frame = json!({ "type": "prompt", "message": text });
                    crate::journal::append_command(&config.session_dir, &frame);
                    let result = session.call(frame).await;
                    // 用户消息由界面乐观上屏（main.rs），这里只记错误，避免重复一条
                    if let Ok(mut guard) = state.lock() {
                        guard.prompt_error = result.err().map(|e| e.to_string());
                    }
                }
                // 取消排队：内核自己维护队列，壳只发 cancel_queued 再回读
                Some(KernelCommand::CancelQueued(entry_id)) => {
                    if !session.supports_command("cancel_queued") {
                        set_control_error(&state, crate::controls::capability_error("cancel_queued"));
                    } else {
                        let ids: Vec<String> = match entry_id {
                            Some(id) => vec![id],
                            None => state
                                .lock()
                                .map(|guard| guard.control.queue.iter().map(|item| item.entry_id.clone()).collect())
                                .unwrap_or_default(),
                        };
                        for id in ids {
                            let frame = json!({ "type": "cancel_queued", "entryId": id });
                            crate::journal::append_command(&config.session_dir, &frame);
                            let _ = session.call(frame).await;
                        }
                        read_back(&session, &state).await;
                    }
                }
                // 关标签：跳出事件循环，session 随之 drop，内核子进程收尾
                Some(KernelCommand::Shutdown) => break,
                // 排队：本体不打断当前这一轮，内核把它挂到 nextTurn，本轮结束自动发出
                Some(KernelCommand::QueuePrompt(text)) => {
                    if !session.supports_command("queue_message") {
                        set_control_error(&state, crate::controls::capability_error("queue_message"));
                    } else {
                        let frame = json!({
                            "type": "queue_message",
                            "message": text,
                            "deliverAs": "nextTurn",
                        });
                        crate::journal::append_command(&config.session_dir, &frame);
                        match session.call(frame).await {
                            Ok(_) => {
                                if let Ok(mut guard) = state.lock() {
                                    guard.control.notify(crate::i18n::t("已排队：本轮结束后自动发出"));
                                }
                            }
                            Err(error) => set_control_error(&state, error.to_string()),
                        }
                    }
                }
                // 包命令：内核把它渲染成一段 prompt 再跑一轮（run 期间会拒绝，壳照实报错）
                Some(KernelCommand::InvokePackage(command)) => {
                    if !session.supports_command("invoke_package_command") {
                        set_control_error(
                            &state,
                            crate::controls::capability_error("invoke_package_command"),
                        );
                    } else {
                        let frame = json!({ "type": "invoke_package_command", "command": command });
                        crate::journal::append_command(&config.session_dir, &frame);
                        match session.call(frame).await {
                            Ok(_) => {
                                if let Ok(mut guard) = state.lock() {
                                    guard.control.notify(crate::itext!("已调用包命令 {command}，结果按事件流进转录"));
                                }
                            }
                            Err(error) => set_control_error(&state, error.to_string()),
                        }
                    }
                }
                // Web 侧发送键在「运行中」变成停止键，对应内核的 abort
                Some(KernelCommand::Abort) => {
                    let frame = json!({ "type": "abort" });
                    crate::journal::append_command(&config.session_dir, &frame);
                    let result = session.call(frame).await;
                    if let Ok(mut guard) = state.lock() {
                        guard.prompt_error = result.err().map(|e| e.to_string());
                        guard.last_event = "abort".to_string();
                    }
                }
                // 控制面命令：能不能发以 ready 帧（supportedCommands）为准，
                // 发成功后再 get_state 回读——界面不做「点了就当成功」的乐观值
                Some(KernelCommand::SetThinking(level)) => {
                    if !session.supports_command("set_thinking_level") {
                        set_control_error(&state, crate::controls::capability_error("set_thinking_level"));
                    } else {
                        let frame = crate::controls::set_thinking_frame(&level);
                        crate::journal::append_command(&config.session_dir, &frame);
                        match session.call(frame).await {
                            Ok(_) => read_back(&session, &state).await,
                            Err(error) => set_control_error(&state, error.to_string()),
                        }
                    }
                }
                Some(KernelCommand::SetModel { provider, model_id }) => {
                    // 私密场景是闸门：先拿 models.json 里真实的 provider 表核对落点，
                    // 公网 / 表里没有的 provider 一律不下发，原因写进状态行
                    let (private, known) = state
                        .lock()
                        .map(|guard| (guard.control.scene_private, guard.control.providers.clone()))
                        .unwrap_or((false, Arc::new(Vec::new())));
                    if let Some(reason) =
                        crate::envprobe::private_block(private, provider.as_deref(), &known)
                    {
                        set_control_error(&state, reason);
                    } else if !session.supports_command("set_model") {
                        set_control_error(&state, crate::controls::capability_error("set_model"));
                    } else {
                        let frame = crate::controls::set_model_frame(provider.as_deref(), &model_id);
                        crate::journal::append_command(&config.session_dir, &frame);
                        match session.call(frame).await {
                            Ok(_) => read_back(&session, &state).await,
                            Err(error) => set_control_error(&state, error.to_string()),
                        }
                    }
                }
                // 计划模式：不发「模式」这种内核没有的概念，直接切真实工具集，
                // 再用 get_state.activeTools 回读确认（界面显示的选中态只看回读）
                Some(KernelCommand::SetPlanMode(on)) => {
                    if !session.supports_command("set_active_tools") {
                        set_control_error(&state, crate::controls::capability_error("set_active_tools"));
                    } else {
                        let all = state
                            .lock()
                            .map(|guard| guard.control.all_tools.clone())
                            .unwrap_or_else(|_| Arc::new(Vec::new()));
                        let tools = if on {
                            crate::controls::read_only_tools(&all)
                        } else {
                            (*all).clone()
                        };
                        if tools.is_empty() {
                            set_control_error(&state, "内核没报工具集，无法切计划模式".to_string());
                        } else {
                            let frame = crate::controls::active_tools_frame(&tools);
                            crate::journal::append_command(&config.session_dir, &frame);
                            match session.call(frame).await {
                                Ok(_) => read_back(&session, &state).await,
                                Err(error) => set_control_error(&state, error.to_string()),
                            }
                        }
                    }
                }
                // 压缩上下文：内核回 accepted 才算受理；压缩前后的上下文占用靠 get_state 回读
                Some(KernelCommand::Compact) => {
                    if !session.supports_command("compact") {
                        set_control_error(&state, crate::controls::capability_error("compact"));
                    } else {
                        if let Ok(mut guard) = state.lock() {
                            guard.control.compacting = true;
                            guard.control.error = None;
                            guard.control.notice = None;
                        }
                        let frame = crate::controls::compact_frame();
                        crate::journal::append_command(&config.session_dir, &frame);
                        let result = session.call(frame).await;
                        match result {
                            Ok(value) => {
                                let accepted = value
                                    .get("accepted")
                                    .or_else(|| value.get("data").and_then(|d| d.get("accepted")))
                                    .and_then(|v| v.as_bool())
                                    .unwrap_or(true);
                                read_back(&session, &state).await;
                                if let Ok(mut guard) = state.lock() {
                                    guard.control.compacting = false;
                                    guard.control.notify(
                                        if accepted { "压缩已受理".to_string() } else { "压缩被内核拒绝".to_string() },
                                        );
                                }
                            }
                            Err(error) => {
                                if let Ok(mut guard) = state.lock() {
                                    guard.control.compacting = false;
                                }
                                set_control_error(&state, error.to_string());
                            }
                        }
                    }
                }
                // 权限档位：改档位 = 重新声明一次能力（内核按最新声明决定派不派活）
                Some(KernelCommand::SetIoTier(tier)) => {
                    if !session.supports_command("configure_file_io") {
                        set_control_error(&state, crate::controls::capability_error("configure_file_io"));
                    } else {
                        let frame = crate::fileio::configure_frame(tier);
                        crate::journal::append_command(&config.session_dir, &frame);
                        let result = session.call(frame).await;
                        match result {
                            Ok(_) => {
                                if let Ok(mut guard) = state.lock() {
                                    guard.control.io_tier = tier;
                                    guard.control.pending = None;
                                    guard.control.error = None;
                                    guard.control.notify(
                                        crate::itext!("文件权限：{}", tier.label()),
                                        );
                                }
                            }
                            Err(error) => set_control_error(&state, error.to_string()),
                        }
                    }
                }
                // 询问档：用户点完允许/拒绝，按原请求执行或直接拒绝
                Some(KernelCommand::AnswerIo { id, allow }) => {
                    let request = state.lock().ok().and_then(|mut guard| {
                        let list = std::sync::Arc::make_mut(&mut guard.control.pending_io);
                        let index = list.iter().position(|item| item.id == id)?;
                        Some(list.remove(index))
                    });
                    if let Some(pending) = request {
                        let mut reply = if allow {
                            if crate::desktop::is_request(&pending.request) {
                                let tool_name = pending
                                    .request
                                    .get("name")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or_default()
                                    .to_string();
                                if crate::mcp::handles(&tool_name) || crate::browser::handles(&tool_name) || crate::browser_cdp::handles(&tool_name) {
                                    let mut request = (*pending.request).clone();
                                    request["__session_dir"] =
                                        serde_json::json!(config.session_dir.to_string_lossy());
                                    let tx = out_tx.clone();
                                    std::thread::spawn(move || {
                                        let reply = external_reply(&tool_name, &request);
                                        let _ = tx.send(reply);
                                    });
                                    None
                                } else {
                                    Some(crate::desktop::reply_for(&pending.request))
                                }
                            } else {
                                crate::fileio::reply(&pending.request, crate::fileio::Tier::Write)
                            }
                        } else {
                            Some(crate::fileio::denied(&pending.id, "用户拒绝了这次访问"))
                        };
                        let _ = &mut reply;
                        if let Some(reply) = reply {
                            let _ = session.call(reply).await;
                        }
                        if let Ok(mut guard) = state.lock() {
                            guard.control.notify(
                                format!("{}：{}", if allow { "已允许" } else { "已拒绝" }, pending.summary),
                                );
                        }
                    }
                }
                None => return,
            },
        }
    }
}

/// 用内核的真实状态覆盖界面：模型、思考档位、可用档位、可用模型。
/// 拿不到的项保持原值（不造假值）；pending 清掉——它只表示「命令发出去了、等这次回读」。
async fn read_back(session: &RpcSession, state: &Shared) {
    let mut model = None;
    let mut thinking = String::new();
    let mut context = None;
    let mut active_tools: Vec<String> = Vec::new();
    if let Ok(value) = session.call(json!({ "type": "get_state" })).await {
        let (info, level) = crate::controls::parse_get_state(&value);
        model = info;
        thinking = level;
        let data = value.get("data").unwrap_or(&value);
        context = crate::controls::parse_context(data);
        active_tools = crate::controls::parse_tool_list(data.get("activeTools"));
    }
    let all_tools = match session.call(json!({ "type": "get_available_tools" })).await {
        Ok(value) => {
            let data = value.get("data").unwrap_or(&value);
            crate::controls::parse_tool_list(data.get("tools").or(Some(data)))
        }
        Err(_) => Vec::new(),
    };
    let levels = match session.call(json!({ "type": "get_available_thinking_levels" })).await {
        Ok(value) => crate::controls::parse_available_levels(&value),
        Err(_) => Vec::new(),
    };
    // 运行统计（token / 费用 / 操作数）：monitor 面板与状态行用
    let stats = match session.call(json!({ "type": "get_stats" })).await {
        Ok(value) => {
            let data = value.get("data").unwrap_or(&value);
            Some(crate::state::Stats {
                total_tokens: data.get("totalTokens").and_then(|v| v.as_u64()).unwrap_or(0),
                cached_tokens: data.get("cachedTokens").and_then(|v| v.as_u64()).unwrap_or(0),
                cost_total: data.get("costTotal").and_then(|v| v.as_f64()).unwrap_or(0.0),
                messages: data.get("messageCount").and_then(|v| v.as_u64()).unwrap_or(0),
                operations: data.get("operationCount").and_then(|v| v.as_u64()).unwrap_or(0),
                compactions: data.get("compactionCount").and_then(|v| v.as_u64()).unwrap_or(0),
                retries: data.get("retryCount").and_then(|v| v.as_u64()).unwrap_or(0),
                cache_hit: data.get("cacheHitRatio").and_then(|v| v.as_f64()),
            })
        }
        Err(_) => None,
    };
    // 包命令（插件面板）：内核装了包才有内容，空表也是真实状态
    let package_commands = match session.call(json!({ "type": "list_package_commands" })).await {
        Ok(value) => {
            let data = value.get("data").unwrap_or(&value);
            crate::controls::parse_tool_list(data.get("commands"))
        }
        Err(_) => Vec::new(),
    };
    // 排队中的消息（get_queue：只留 status=queued；取消走 cancel_queued）
    let queue = if session.supports_command("get_queue") {
        match session.call(json!({ "type": "get_queue" })).await {
            Ok(value) => {
                let data = value.get("data").unwrap_or(&value);
                data.get("items")
                    .and_then(|v| v.as_array())
                    .map(|items| {
                        items
                            .iter()
                            .filter(|item| item.get("status").and_then(|v| v.as_str()) == Some("queued"))
                            .filter_map(|item| {
                                Some(crate::state::QueueItem {
                                    entry_id: item.get("entryId").and_then(|v| v.as_str())?.to_string(),
                                    text: item
                                        .get("text")
                                        .and_then(|v| v.as_str())
                                        .unwrap_or_default()
                                        .to_string(),
                                })
                            })
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default()
            }
            Err(_) => Vec::new(),
        }
    } else {
        Vec::new()
    };
    let models = match session.call(json!({ "type": "get_available_models" })).await {
        Ok(value) => crate::controls::parse_available_models(&value),
        Err(_) => Vec::new(),
    };
    if let Ok(mut guard) = state.lock() {
        let display = model
            .as_ref()
            .map(|info| if info.name.is_empty() { info.model.clone() } else { info.name.clone() })
            .unwrap_or_default();
        guard.engine = Engine::Ready { model: display };
        guard.control.model = model;
        guard.control.thinking = thinking;
        if !levels.is_empty() {
            guard.control.levels = crate::controls::arc_levels(levels);
        }
        if !models.is_empty() {
            guard.control.models = Arc::new(models);
        }
        guard.control.context = context;
        if !all_tools.is_empty() {
            guard.control.all_tools = Arc::new(all_tools);
        }
        // 计划模式的选中态只看内核回读：等于只读子集才算开着
        guard.control.plan_mode = crate::controls::plan_mode_active(&active_tools);
        guard.control.active_tools = Arc::new(active_tools);
        guard.control.stats = stats;
        guard.control.package_commands = Arc::new(package_commands);
        guard.control.queue = Arc::new(queue);
        guard.control.pending = None;
        guard.control.notify("");
    }
}

/// 控制面命令失败（含能力缺口）：写错误、清 pending，界面照实显示。
/// 不 bump revision——控制面不参与转录排版缓存。
fn set_control_error(state: &Shared, reason: String) {
    if let Ok(mut guard) = state.lock() {
        guard.control.pending = None;
        guard.control.error = Some(reason);
    }
}


/// 外部工具回包：MCP / 浏览器交互 / 浏览器读取，三者按工具名分派
fn external_reply(tool_name: &str, request: &Value) -> Value {
    if crate::mcp::handles(tool_name) {
        crate::mcp::reply_for(request)
    } else if crate::browser_cdp::handles(tool_name) {
        crate::browser_cdp::reply_for(request)
    } else {
        crate::browser::reply_for(request)
    }
}

fn apply_event(state: &Mutex<crate::state::UiState>, value: &Value) {
    let kind = value
        .get("type")
        .and_then(|v| v.as_str())
        .unwrap_or("unknown")
        .to_string();
    let mut guard = match state.lock() {
        Ok(guard) => guard,
        Err(_) => return,
    };
    guard.events += 1;
    guard.last_event = kind.clone();
    {
        // 环形缓冲：事件面板显示最近发生了什么（新的在前，最多 30 条）
        let list = Arc::make_mut(&mut guard.control.recent_events);
        list.insert(0, kind.clone());
        list.truncate(30);
        let times = Arc::make_mut(&mut guard.control.event_times);
        times.push(std::time::Instant::now());
        if times.len() > 240 {
            times.remove(0);
        }
    }

    // 扩展主动发的 UI 请求：method=notify 就是一条提示，进通知中心与状态行。
    // 与 Web 的 remote/session.rs 同语义（那边也是把 notify 折成通知），不吞掉。
    if kind == "extension_ui_request" {
        let method = value.get("method").and_then(|v| v.as_str()).unwrap_or("");
        let message = value.get("message").and_then(|v| v.as_str()).unwrap_or("");
        let level = value.get("notifyType").and_then(|v| v.as_str()).unwrap_or("info");
        if !message.is_empty() {
            let prefix = match level {
                "error" => "扩展出错：",
                "warning" | "warn" => "扩展提醒：",
                _ => "扩展：",
            };
            guard.control.notify(format!("{prefix}{message}"));
        } else if !method.is_empty() {
            guard.control.notify(crate::itext!("扩展请求：{method}（本机只处理 notify）"));
        }
    }

    // 思考增量：收下来存进 streaming_thinking（渲不渲染由设置开关决定）
    if let Some(delta) = read_thinking_delta(value) {
        let mut thinking = guard.streaming_thinking.to_string();
        thinking.push_str(&delta);
        guard.streaming_thinking = thinking.into();
        guard.revision += 1;
    }

    if let Some(delta) = read_text_delta(value) {
        let mut text = guard.streaming.to_string();
        text.push_str(&delta);
        guard.streaming = text.into();
        guard.revision += 1;
    }

    // message_end 带完整消息（权威）：content 是内容块数组，文本块拼起来，
    // 工具调用块单独成行——这样转录里能看出「模型调了哪个工具」。
    if kind == "message_end" {
        if let Some((role, text, calls, tool_call_id)) = extract_message(value) {
            // 思考过程：message_end 里的 thinking 块优先，没有就用流式累计的
            let blocks_thinking = extract_thinking(value);
            let thinking = if blocks_thinking.trim().is_empty() {
                guard.streaming_thinking.to_string()
            } else {
                blocks_thinking
            };
            guard.streaming = Arc::from("");
            guard.streaming_thinking = Arc::from("");
            // 结果消息：按 toolCallId 挂到对应调用上，不再单独成条（否则同一件事出现两次）
            if let Some(id) = tool_call_id {
                let messages = Arc::make_mut(&mut guard.messages);
                if crate::state::attach_tool_result(messages, &id, &text) {
                    guard.revision += 1;
                    return;
                }
                // 配不上就别装作配上了：老会话没有 toolCallId，或那次调用被截断掉了
                guard.control.notify(crate::itext!("工具结果没配上调用（{id}）：单独记一条"));
            }
            Arc::make_mut(&mut guard.messages).push(Message { role, text, thinking, calls });
            guard.revision += 1;
            return;
        }
    }

    // 一轮跑完（agent_settled）计数 +1：完成提示音靠它触发，不在绘制线程里判断事件
    if kind == "agent_settled" {
        guard.control.beeps += 1;
    }

    // 兜底：如果内核没给 message_end（或给的是空的），用流式累计收一条
    let finished = kind == "turn_end" || kind == "agent_end" || kind == "agent_settled";
    if finished && !guard.streaming.trim().is_empty() {
        let text = guard.streaming.to_string();
        let thinking = guard.streaming_thinking.to_string();
        guard.streaming = Arc::from("");
        guard.streaming_thinking = Arc::from("");
        Arc::make_mut(&mut guard.messages).push(Message {
            role: Role::Assistant,
            text,
            thinking,
            calls: Vec::new(),
        });
        guard.revision += 1;
    }
}

/// 从 message_end / message 帧里取出 (角色, 文本)。
/// 真实形状（本机 mock 模型跑出来的）：
///   {"type":"message_end","message":{"role":"assistant","content":[
///       {"type":"text","text":"smoke-done"},
///       {"type":"toolCall","name":"read","arguments":{...}}]}}
/// 从 message_end 里取出思考块（content 里 type=thinking 的项）。
/// 内核的 assistantMessageEvent 有 ThinkingDelta，落盘后就是这个形状。
pub(crate) fn extract_thinking(value: &Value) -> String {
    let Some(message) = value.get("message") else {
        return String::new();
    };
    let Some(Value::Array(blocks)) = message.get("content") else {
        return String::new();
    };
    let mut out = String::new();
    for block in blocks {
        if block.get("type").and_then(|t| t.as_str()) == Some("thinking") {
            if let Some(text) = block.get("thinking").and_then(|t| t.as_str()) {
                if !out.is_empty() {
                    out.push('\n');
                }
                out.push_str(text);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::extract_message;
    use crate::state::Role;
    use serde_json::json;

    #[test]
    fn 思考块被单独取出来() {
        let frame = serde_json::json!({
            "type": "message_end",
            "message": { "role": "assistant", "content": [
                {"type": "thinking", "thinking": "先看看有没有旧实现"},
                {"type": "text", "text": "我来改"}
            ]}
        });
        assert_eq!(super::extract_thinking(&frame), "先看看有没有旧实现");
        let (_, text, _, _) = super::extract_message(&frame).expect("正文还在");
        assert_eq!(text, "我来改", "思考不该混进正文");
    }

    #[test]
    fn 工具调用被结构化提取而不是拼进正文() {
        let frame = json!({
            "type": "message_end",
            "message": {
                "role": "assistant",
                "content": [
                    {"type": "text", "text": "我先看下文件"},
                    {"type": "toolCall", "name": "read", "arguments": {"path": "src/main.rs"}}
                ]
            }
        });
        let (role, text, calls, tool_id) = extract_message(&frame).expect("要解析出来");
        assert!(tool_id.is_none(), "助手消息不该带 toolCallId");
        assert_eq!(role, Role::Assistant);
        assert_eq!(text, "我先看下文件", "正文只放文本块，不再拼 [调用 x]");
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].name, "read");
        assert!(calls[0].args.contains("src/main.rs"), "参数要原样保留：{}", calls[0].args);
    }

    #[test]
    fn 只有工具调用没有正文也算一条消息() {
        let frame = json!({
            "type": "message_end",
            "message": {"role": "assistant", "content": [{"type": "toolCall", "name": "bash", "arguments": {"cmd": "ls"}}]}
        });
        let (_, text, calls, _) = extract_message(&frame).expect("要解析出来");
        assert!(text.trim().is_empty());
        assert_eq!(calls.len(), 1);
    }
}

pub(crate) fn extract_message(
    value: &Value,
) -> Option<(Role, String, Vec<crate::state::ToolCall>, Option<String>)> {
    let message = value.get("message")?;
    // 结果消息带 toolCallId，用它配对（并行调用也不会串）
    let tool_call_id = message
        .get("toolCallId")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let role = match message.get("role").and_then(|r| r.as_str()).unwrap_or_default() {
        "user" => Role::User,
        "assistant" => Role::Assistant,
        _ => Role::Tool,
    };
    let mut out = String::new();
    let mut calls: Vec<crate::state::ToolCall> = Vec::new();
    match message.get("content") {
        Some(Value::String(text)) => out.push_str(text),
        Some(Value::Array(blocks)) => {
            for block in blocks {
                let kind = block.get("type").and_then(|t| t.as_str()).unwrap_or_default();
                if kind == "text" {
                    if let Some(text) = block.get("text").and_then(|t| t.as_str()) {
                        if !out.is_empty() {
                            out.push('\n');
                        }
                        out.push_str(text);
                    }
                } else if kind == "toolCall" {
                    let name = block.get("name").and_then(|n| n.as_str()).unwrap_or("工具");
                    // 结构化存起来，渲染时由转录区决定显示多少、能不能展开
                    let args = block
                        .get("arguments")
                        .map(|value| value.to_string())
                        .unwrap_or_default();
                    let id = block.get("id").and_then(|v| v.as_str()).unwrap_or_default();
                    calls.push(crate::state::ToolCall::new(id, name, args));
                }
            }
        }
        _ => {}
    }
    if out.trim().is_empty() && calls.is_empty() {
        None
    } else {
        Some((role, out, calls, tool_call_id))
    }
}
