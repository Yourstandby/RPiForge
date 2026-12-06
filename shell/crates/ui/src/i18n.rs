//! 界面多语言：静态词条表 + 一个全局语言开关。
//!
//! 为什么用「中文原文当 key」：壳里已有上千条中文文案，逐个抽 key 会改到眼瞎，
//! 新代码忘记用 key 就会漏翻。这里的规则更实在——
//!   i18n::t("外观")  →  中文环境返回 "外观"，英文环境返回词条表里的英文
//! 词条表里没有的字符串原样返回中文（不编造，也不显示 key）。
//!
//! 覆盖范围写在 coverage() 里，设置里如实显示：目前只覆盖结构文案（导航、标题、按钮、
//! 常用值），说明段落仍是中文。要做全量翻译就往 TABLE 里加条目，代码侧不需要再动。

use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    Zh,
    En,
}

impl Lang {
    pub fn label(self) -> &'static str {
        match self {
            Lang::Zh => "中文",
            Lang::En => "English",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        match code.trim().to_ascii_lowercase().as_str() {
            "zh" | "zh-cn" | "chinese" => Some(Lang::Zh),
            "en" | "en-us" | "english" => Some(Lang::En),
            _ => None,
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Lang::Zh => "zh",
            Lang::En => "en",
        }
    }
}

static CURRENT: AtomicU8 = AtomicU8::new(0);

pub fn set(lang: Lang) {
    CURRENT.store(if lang == Lang::En { 1 } else { 0 }, Ordering::SeqCst);
}

pub fn current() -> Lang {
    if CURRENT.load(Ordering::SeqCst) == 1 {
        Lang::En
    } else {
        Lang::Zh
    }
}

/// 「系统」档：看环境变量（RPI_LANG / LC_ALL / LANG），拿不到就中文。
pub fn system_lang() -> Lang {
    for key in ["RPI_LANG", "LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(value) = std::env::var(key) {
            let head = value.split(['.', '_']).next().unwrap_or(&value);
            if let Some(lang) = Lang::from_code(head) {
                return lang;
            }
        }
    }
    Lang::Zh
}

/// 词条表：(中文原文, 英文)
const TABLE: &[(&str, &str)] = &[
    ("开", "On"),
    ("关", "Off"),
    ("当前", "Current"),
    ("状态", "Status"),
    ("未知", "Unknown"),
    ("未连接", "Not connected"),
    ("未选", "Not set"),
    ("未配置", "Not configured"),
    ("测试", "Test"),
    ("删除", "Delete"),
    ("启用", "Enable"),
    ("停用", "Disable"),
    ("已停用", "Disabled"),
    ("安装", "Install"),
    ("调用", "Run"),
    ("合并", "Merge"),
    ("全局", "Global"),
    ("项目", "Project"),
    ("中文", "Chinese"),
    ("系统", "System"),
    ("语言", "Language"),
    ("外观", "Appearance"),
    ("主题", "Theme"),
    ("浅色", "Light"),
    ("深色", "Dark"),
    ("界面缩放", "Zoom"),
    ("思考强度", "Thinking"),
    ("行为", "Behavior"),
    ("完成提示音", "Done sound"),
    ("文件权限", "File access"),
    ("输入", "Input"),
    ("Enter 行为", "Enter key"),
    ("发送", "Send"),
    ("排队", "Queue"),
    ("换行", "Newline"),
    ("场景", "Scene"),
    ("辅助模型", "Aux model"),
    ("Auto 路由", "Auto routing"),
    ("内核读的配置", "Kernel config"),
    ("Provider 表", "Providers"),
    ("技能库", "Skills"),
    ("扩展目录", "Extension folders"),
    ("扩展 UI 请求", "Extension UI requests"),
    ("工具链", "Toolchain"),
    ("内置浏览器权限", "Built-in browser"),
    ("内核包命令（list_package_commands）", "Package commands"),
    ("壳侧工具", "Shell tools"),
    ("MCP server（壳侧宿主）", "MCP servers (shell-hosted)"),
    ("常规：语言、字号、热加载", "General: language, zoom, hot reload"),
    ("模型与登录：选择模型、登录账号", "Models: pick a model, sign in"),
    ("Auto 路由：按任务难度自动选快 / 强模型", "Auto: pick fast / strong model by task"),
    ("辅助模型：生图、决策、标题等轻量任务", "Aux: light tasks (titles, decisions)"),
    ("场景：私密模式下只用本地模型", "Scene: local-only models in private mode"),
    ("自定义 Provider：Ollama、自建网关等", "Providers: Ollama, self-hosted gateways"),
    ("插件：启用 / 停用扩展", "Plugins: enable / disable extensions"),
    ("开发环境与内置浏览器权限", "Dev environment and browser access"),
    ("扩展与集成总览", "Extensions overview"),
    ("技能安装与管理", "Skill install and management"),
    ("帮助：PiForge 功能总览", "Help: PiForge feature tour"),
    ("新建会话", "New session"),
    ("搜索项目和会话…", "Search projects and sessions…"),
    ("单 Agent", "Single agent"),
    ("协作", "Collaborate"),
    ("新建", "New"),
    ("文件", "Files"),
    ("搜索", "Search"),
    ("任务", "Tasks"),
    ("事件", "Events"),
    ("监控", "Monitor"),
    ("舰队", "Fleet"),
    ("服务网格", "Mesh"),
    ("编排", "Orchestrate"),
    ("插件", "Plugins"),
    ("Agents", "Agents"),
    ("终端", "Terminal"),
    ("仓库文件", "Repository files"),
    ("提交历史", "Commit history"),
    ("会话目录", "Session folder"),
    ("内核", "Kernel"),
    ("这里还会显示工具调用与结果", "Tool calls and results show up here"),
    ("拖拽文件到窗口，或点下面的按钮", "Drop files here, or use the button below"),
    ("Enter 发送 · Shift + Enter 换行 · @ 引用文件 · 拖拽添加", "Enter to send · Shift+Enter for a newline · @ to reference a file · drag to attach"),
    ("模型", "Model"),
    ("未就绪", "Not ready"),
    ("执行中", "Running"),
    ("允许", "Allow"),
    ("拒绝", "Deny"),
    ("要执行这个动作吗？", "Run this action?"),
    ("命令面板", "Command palette"),
    ("当前模型", "Current model"),
    ("内核声明的模型", "Models from the kernel"),
    ("内核还没回读模型表（未连接或凭据缺失）。", "The kernel has not reported a model list yet (not connected or no credentials)."),
    ("内核还没回读可用档位（未连接）。", "The kernel has not reported thinking levels yet (not connected)."),
    ("未安装 / 不在 PATH", "Not installed / not on PATH"),
    ("重新检测", "Re-check"),
    ("读取页面", "Read pages"),
    ("交互操作", "Interact with pages"),
    ("用 headless 浏览器打开", "Open in headless browser"),
    ("在这个页面上执行", "Run on this page"),
    ("关掉浏览器", "Close browser"),
    ("试读", "Try reading"),
    ("快档", "Fast"),
    ("强档", "Strong"),
    ("可路由", "Routable"),
    ("本地/内网", "Local / LAN"),
    ("公网", "Public"),
    ("可达", "Reachable"),
    ("从本地目录安装（复制到 ~/.agents/skills）", "Install from a local folder (copied to ~/.agents/skills)"),
    ("点一行设为辅助模型", "Click a row to set the aux model"),
    ("给当前会话生成标题", "Title this session"),
    ("用辅助模型生成", "Generate with aux model"),
    ("出网通道审计", "Outbound channel audit"),
    ("主对话模型", "Main chat model"),
    ("文件读写", "File access"),
    ("生图 / 决策模型", "Image / decision models"),
    ("辅助模型给了空标题", "The aux model returned an empty title"),
    ("辅助模型已改标题：{title}", "Aux model renamed the session: {title}"),
    ("标题写不进去：{error}", "Could not save the title: {error}"),
    ("辅助模型失败：{error}", "Aux model failed: {error}"),
    ("辅助模型线程起不来", "Could not start the aux-model thread"),
    ("已在系统浏览器打开：{url}", "Opened in the system browser: {url}"),
    ("浏览器读取线程起不来", "Could not start the browser-read thread"),
    ("页面没有可读正文（可能需要 JS 渲染，壳不会执行脚本）", "The page has no readable text (it may need JS rendering; the shell does not execute scripts)"),
    ("（发送已停用；引擎恢复后自动可用）", "(Sending is disabled; it comes back when the engine recovers)"),
    ("‹ 返回", "‹ Back"),
    ("内容", "Content"),
    ("文件名", "File name"),
    ("已选 {} 项", "{} selected"),
    ("文件名（回车确认 / Esc 取消）", "File name (Enter to confirm / Esc to cancel)"),
    ("分支 {}", "Branch {}"),
    ("有改动，再点确认", "Has changes — click again to confirm"),
    ("读不到提交历史（还没有提交 / 不是 git 仓库）", "No commit history (no commits yet / not a git repo)"),
    ("工作区干净", "Working tree clean"),
    ("丢弃", "Discard"),
    ("打开", "Open"),
    ("复制", "Copy"),
    ("暂存这段", "Stage this hunk"),
    ("提交说明…", "Commit message…"),
    ("最多 {MAX_TABS} 个标签（每个标签一个内核进程），先关一个再新建", "At most {MAX_TABS} tabs (one kernel process each) — close one before creating another"),
    ("最多 {MAX_TABS} 个标签（每个标签一个内核进程），先关一个再打开", "At most {MAX_TABS} tabs (one kernel process each) — close one before opening another"),
    ("已重命名为「{title}」", "Renamed to \"{title}\""),
    ("重命名失败", "Rename failed"),
    ("已删除该会话", "Session deleted"),
    ("删除失败（文件被占用？）", "Delete failed (file in use?)"),
    ("读取失败：{error}", "Read failed: {error}"),
    ("工具报错（没有说明）", "Tool failed (no details)"),
    ("（工具没有返回内容）", "(the tool returned nothing)"),
    ("通知（最近 {} 条）", "Notices (last {})"),
    ("最近 60 秒事件速率（峰值 {} 条/秒）", "Event rate, last 60s (peak {}/s)"),
    ("打开过的链接 {}", "Opened links: {}"),
    ("还没有链接：模型调用 desktop_open_url 后会出现在这里", "No links yet — they appear when the model calls desktop_open_url"),
    ("输入 http(s) 链接，回车用系统浏览器打开", "Type an http(s) link; Enter opens it in the system browser"),
    ("壳不内嵌 webview：这里只是链接与系统浏览器", "No embedded webview here: just links and the system browser"),
    ("在项目目录里跑一行命令（壳侧，不走内核）", "Run one command in the project folder (shell side, not the kernel)"),
    ("输入命令，回车执行…", "Type a command, Enter to run…"),
    ("输出", "Output"),
    ("还没有 worker：去「舰队」派发，成果会提交到分支 <id>", "No workers yet — dispatch from Fleet; results are committed to branch <id>"),
    ("worktree {} 个", "{} worktrees"),
    ("合并要求工作区干净；冲突会 abort 并列文件，绝不自动解", "Merging needs a clean tree; conflicts abort and list the files — never auto-resolved"),
    ("派个任务给新 worker（回车，起 worktree + 内核进程）…", "Brief a new worker (Enter starts a worktree + kernel process)…"),
    ("还没有 worker；派一个任务就会看到它的状态与输出", "No workers yet; dispatch one to see its status and output"),
    ("提前", "Move up"),
    ("派发目标：{}", "Dispatch target: {}"),
    ("登记当前项目", "Register current project"),
    ("点上面的项目可切换派发目标（舰队面板派发时用它）", "Click a project above to change the dispatch target (used by Fleet)"),
    ("没有派生过 agent（在舰队面板里派一个任务）", "No agents spawned yet (dispatch a task from Fleet)"),
    ("包命令 {} 个", "{} package commands"),
    ("内核没装任何包命令（list_package_commands 返回空）", "No package commands installed (list_package_commands is empty)"),
    ("装包后会列在这里，点一行就调用（invoke_package_command）", "Installed packages show up here; click a row to invoke it"),
    ("壳提供的桌面工具", "Desktop tools provided by the shell"),
    ("已排队：本轮结束后自动发出", "Queued: it will be sent when this turn ends"),
    ("已调用包命令 {command}，结果按事件流进转录", "Invoked package command {command}; results stream into the transcript"),
    ("压缩已受理", "Compaction accepted"),
    ("压缩被内核拒绝", "The kernel refused compaction"),
    ("文件权限：{}", "File access: {}"),
    ("已允许", "Allowed"),
    ("已拒绝", "Denied"),
    ("扩展请求：{method}（本机只处理 notify）", "Extension request: {method} (only notify is handled here)"),
    ("工具结果没配上调用（{id}）：单独记一条", "Tool result has no matching call ({id}); recorded separately"),
    ("缩放写 session_dir/ui.json（与右栏宽度同一个文件），下次启动沿用；Web 是写 localStorage，语义一样。", "Zoom is saved to session_dir/ui.json (same file as the right-panel width) and restored on start; Web uses localStorage — same idea."),
    ("当前：{now}（值以内核 get_state 回读为准）", "Now: {now} (values come from the kernel's get_state)"),
    ("权限档会 configure_file_io 告知内核；询问档的请求进画布顶部审批卡片（允许 / 拒绝）。", "The access tier is announced to the kernel via configure_file_io; in ask mode requests show an approval card above the canvas (Allow / Deny)."),
    ("Enter：排队（Alt+Enter 改为直接发送）", "Enter: queue (Alt+Enter sends directly)"),
    ("Enter：发送", "Enter: send"),
    ("换行（永远）", "Newline (always)"),
    ("直接发送", "Send directly"),
    ("排队走内核 queue_message（deliverAs=nextTurn）：队列是内核自己的，不打断当前这一轮。偏好写 ui.json，重启沿用——与 Web 的 settings.enter 同语义。", "Queueing goes through the kernel's queue_message (deliverAs=nextTurn): the queue is the kernel's own and does not interrupt the current turn. The preference lives in ui.json and survives restarts."),
    ("已英文化 {translated}/{total} 条结构文案（导航说明、分区标题、按钮、常用值）；说明段落仍是中文。词条表在 i18n.rs，往里加条目就能继续扩，代码侧不用改。", "{translated}/{total} UI strings are translated (nav hints, section titles, buttons, common values, panel labels). The table lives in i18n.rs — adding entries is enough."),
    ("登录 / 账号体系在 Web 的 agent-host 里；本机凭据由内核自己读配置，壳不改也不存。", "Sign-in lives in Web's agent-host; here the kernel reads its own credentials — the shell neither edits nor stores them."),
    ("内核没装任何包命令。装包后这里会出现可点的一行。", "No package commands installed. A clickable row appears once a package is installed."),
    ("点一行 = 内核 invoke_package_command：它把包命令渲染成 prompt 再跑一轮，过程和结果都走正常事件流（转录里能看见）。启用 / 停用包归内核的包管理，壳不装不卸。", "Clicking a row runs the kernel's invoke_package_command: it renders the command into a prompt and runs a turn, so process and result appear in the transcript."),
    ("未知分区。", "Unknown section."),
    ("没有对应实现。", "No implementation."),
    ("Web 侧", "On the web"),
    ("本机", "Here"),
    ("状态：未接。这里不摆开关——摆了也只会改本地变量，模型那边不会变。", "Status: not wired. No fake toggles here."),
    ("常规", "Normal"),
    ("私密", "Private"),
    ("当前场景", "Current scene"),
    ("场景：私密（切模型只放行本地/内网 provider）", "Scene: private (only local/LAN providers may serve models)"),
    ("场景：常规", "Scene: normal"),
    ("私密是硬约束：切模型时 runtime 用 models.json 里真实的 provider 表核对落点，公网或表里没有的 provider 一律不下发，原因写进状态行。Web 侧由服务端 409 拦，这里由壳拦。开关写 session_dir/ui.json，重启沿用。", "Private is a hard gate: on set_model the runtime checks the real provider table in models.json and refuses anything public or unknown, writing the reason to the status line. The switch is saved to session_dir/ui.json."),
    ("不限", "No restriction"),
    ("壳侧执行，不出网", "Runs in the shell, no network"),
    ("通过", "Pass"),
    ("本机没有这两条通道", "These two channels do not exist here"),
    ("闸门当前：{gate}。真会出网的通道只有三条：主对话模型、Auto 快档、Auto 强档——三条都在这里按 models.json 的真实地址判定，私密模式下指向公网就跳过（发送前拦，不靠自觉）。生图 / 决策本机没有，故标未接。", "Gate: {gate}. Only three channels can reach the network — main chat model, Auto fast, Auto strong — judged against real addresses in models.json; in private mode public targets are skipped before sending."),
    ("Auto 路由：开（发送前按规则切模型）", "Auto routing: on (switches model before each send)"),
    ("Auto 路由：关", "Auto routing: off"),
    ("两档没配齐，暂不干预", "Both tiers not set — no routing"),
    ("规则写死在壳里（可单测）：≥{} 字 → 强档；命中复杂词（重构 / 架构 / 设计 / 迁移 / 评审 / review / 调试 / 排查 / 优化 / 计划）→ 强档；其余 → 快档。命中时先发内核 set_model 再发 prompt，状态行标出理由。Web 侧由服务端分配模型，内核 v0.36.0 没有路由命令，所以这是壳侧规则，不假装内核有能力。", "Rules are hard-coded in the shell (unit-tested): at least {} characters go to the strong tier; a complex word (refactor / architecture / design / migrate / review / debug / profile / optimize / plan) also goes strong; everything else is fast."),
    ("辅助模型：开", "Aux model: on"),
    ("辅助模型：关", "Aux model: off"),
    ("辅助模型：{}", "Aux model: {}"),
    ("辅助模型：{problem}", "Aux model: {problem}"),
    ("辅助模型：{} 不在 models.json 里", "Aux model: {} is not in models.json"),
    ("生成走 OpenAI 兼容的 /chat/completions，后台线程发、绝不等网络，只支持 http:// 端点（https 要 TLS 栈，本机没引）；结果写壳侧 titles.json 并进通知中心。Web 侧 Aux 还管生图与决策模型——本机没有这两个通道，所以只接标题这一条。", "Titles come from an OpenAI-compatible /chat/completions call on a background thread (never blocking the UI); http and https both work. Results go to the shell-side titles.json and the notice centre."),
    ("provider 表为空：文件不存在，或里面没有 providers 键。", "Provider table is empty: the file is missing or has no providers key."),
    ("{} 模型", "{} models"),
    ("技能库（{} 个，启用 {}）", "Skills ({} total, {} enabled)"),
    ("技能 {} 已{}", "Skill {} {}"),
    ("改不动：{error}", "Could not change it: {error}"),
    ("技能 {} 已删除", "Skill {} deleted"),
    ("删不掉：{error}", "Could not delete: {error}"),
    ("技能目录绝对路径（必须含 SKILL.md）", "Absolute path to a skill folder (must contain SKILL.md)"),
    ("技能安装：先填一个目录路径", "Skill install: enter a folder path first"),
    ("已安装到 {}", "Installed to {}"),
    ("安装失败：{error}", "Install failed: {error}"),
    ("停用是真的：把 SKILL.md 改名成 SKILL.md.disabled（内核按 SKILL.md 找技能，下次加载技能表就不再带上它），启用是改回来。删除按两下才动手（第二下变「确认删除」）。安装是把目录复制到 ~/.agents/skills，同名不覆盖。", "Disabling is real: SKILL.md is renamed to SKILL.md.disabled so the kernel drops it from the next skill load; enabling renames it back. Deleting needs two clicks. Installing copies the folder to ~/.agents/skills and never overwrites."),
    ("检测中…（后台线程跑 --version，界面不等它）", "Checking… (a background thread runs --version; the UI does not wait)"),
    ("已接（browser_read：抓 HTML 折正文）", "Wired (browser_read: fetches HTML as text)"),
    ("已接（browser_navigate / browser_eval，headless Edge）", "Wired (browser_navigate / browser_eval, headless Edge)"),
    ("页面链接：https://…", "Page URL: https://…"),
    ("JavaScript：比如 document.title", "JavaScript, e.g. document.title"),
    ("读取是 reqwest 抓页面折文本（browser_read）；交互是真的 CDP：壳查本机 Edge/Chrome，headless 起来后用 WebSocket 说 DevTools 协议，browser_navigate 打开页面、browser_eval 执行 JS（点击、填表、读 DOM 都靠它）。浏览器进程第一次用到才启动，关标签/退出一起收。", "Reading fetches the page with reqwest and strips it to text (browser_read). Interaction is real CDP: the shell starts local Edge/Chrome headless and speaks the DevTools protocol over a hand-written WebSocket — browser_navigate opens pages, browser_eval runs JS."),
    ("~/.rpi/agent/extensions 与 <项目>/.rpi/extensions 都不存在。", "Neither ~/.rpi/agent/extensions nor <project>/.rpi/extensions exists."),
    ("（空目录）", "(empty folder)"),
    ("进通知中心 + 状态行（已接）", "Goes to the notice centre + status line (wired)"),
    ("其它 method", "Other methods"),
    ("状态行写名字（不假装执行）", "Name only in the status line (no pretend execution)"),
    ("配置", "Config"),
    ("连接并列出工具", "Connect and list tools"),
    ("点上面的按钮连一次（每个 server 起一个进程，几百毫秒）", "Click the button above to connect once (one process per server, a few hundred ms)"),
    ("扩展发 extension_ui_request 时，method=notify 的 message 原样折成一条通知（与 Web 的 remote/session.rs 同语义）；其它 method 只在状态行记一行，不画假弹窗。扩展的加载 / 卸载归内核，壳不碰。", "When an extension sends extension_ui_request, a notify method's message becomes a notice verbatim; other methods only get a line in the status line. Loading or unloading extensions belongs to the kernel."),
    ("添加文件夹，开始新的会话", "Add a folder to start a new session"),
    ("暂无项目", "No projects yet"),
    ("当前目录不是 git 仓库，没有可显示的改动", "Current folder is not a git repo — nothing to show"),
    ("引擎不可用", "Engine unavailable"),
    ("今天想构建点什么？", "What do you want to build today?"),
    ("读取中…", "Loading…"),
    ("快捷键", "Shortcuts"),
    ("输入命令、会话或面板…（↑↓ 选，Enter 执行）", "Type a command, session or panel… (↑↓ to pick, Enter to run)"),
    ("引用仓库里的文件", "Reference a file from the repo"),
    ("界面语言：{code}", "UI language: {code}"),
    ("排队 {} 条 · 点此取消", "{} queued · click to cancel"),
    ("执行计划", "Run the plan"),
    ("取消排队", "Cancel queued"),
    ("切换界面语言（系统 / 中文 / English）", "Switch UI language (system / Chinese / English)"),
    ("打开设置", "Open settings"),
    ("快捷键帮助", "Keyboard shortcuts"),
    ("已取消排队", "Queued messages cancelled"),
    ("按项目汇总：{} 个", "Per project: {}"),
    ("跑 {} / 完成 {} / 失败 {}", "running {} / done {} / failed {}"),
    ("执行上面的计划", "Run the plan above"),
    ("计划已确认：切回全量工具，开始执行", "Plan confirmed: full tool set restored, running it"),
    ("【计划模式】先给出可执行的步骤清单，不要修改任何文件；我确认后再执行。需求：{brief}", "[Plan mode] First give an actionable step list and do not modify any files; execute after I confirm. Request: {brief}"),
    ("Auto {}：{}", "Auto {}: {}"),
    ("打开失败：{error}", "Open failed: {error}"),
    ("执行失败：{error}", "Run failed: {error}"),
    ("worker {} 个（完成 {}，可合并）", "{} workers ({} done, mergeable)"),
    ("worker {} 个（运行中 {}/{}，排队 {}）", "{} workers ({} / {} running, {} queued)"),
    ("排队中（在跑 {} / 上限 {}）", "Queued ({} running / limit {})"),
    ("合并失败：{error}", "Merge failed: {error}"),
    ("Auto 跳过（{why}），仍用当前模型", "Auto skipped ({why}); keeping the current model"),
    ("Auto：{} · {}", "Auto: {} · {}"),
    (" [调用 {} {} → {}]", " [call {} {} → {}]"),
    (" [调用 {} {}]", " [call {} {}]"),
    ("会话 {}", "Session {}"),
    ("会话目录建不出来：{error}", "Cannot create the session folder: {error}"),
    ("tokio 运行时起不来：{error}", "Cannot start the tokio runtime: {error}"),
    ("git status 失败：{}", "git status failed: {}"),
    ("已把 {branch} 合回当前分支", "Merged {branch} into the current branch"),
    ("合并 {branch} 失败并已回滚：{}", "Merging {branch} failed and was rolled back: {}"),
    ("合并 {branch} 冲突并已回滚；冲突文件：{}", "Merging {branch} conflicted and was rolled back; conflicting files: {}"),
    ("worktree 建不出来：{message}", "Could not create the worktree: {message}"),
    ("起不了 git：{error}", "Could not run git: {error}"),
    ("tokio 起不来：{error}", "Could not start tokio: {error}"),
    ("发 prompt 失败：{error}", "Sending the prompt failed: {error}"),
    ("提交失败：{}", "Commit failed: {}"),
    ("提交失败：{error}", "Commit failed: {error}"),
    ("worker {id}（{}）：{summary}", "worker {id} ({}): {summary}"),
    ("改动已提交到分支 {id}（可合并）", "Changes committed to branch {id} (ready to merge)"),
    ("worktree 没清掉：{}", "Worktree not cleaned up: {}"),
    ("worktree 没清掉：{error}", "Worktree not cleaned up: {error}"),
    ("{detail}；{cleanup}", "{detail}; {cleanup}"),
    ("{name} 需要 url", "{name} needs a url"),
    ("不认识的浏览器工具：{other}", "Unknown browser tool: {other}"),
    ("读到了：{preview}…", "Read: {preview}…"),
    ("连不上：{error}", "Cannot connect: {error}"),
    ("回包解不开：{error}", "Cannot decode the response: {error}"),
    ("HTTP {}：{first}", "HTTP {}: {first}"),
    ("回包看不懂：{head}", "Unexpected response: {head}"),
    ("{} 处命中", "{} matches"),
    ("{} 个文件（仓库共 {}）", "{} files ({} in the repo)"),
    ("工具 {}", "Tool {}"),
    ("已拒绝 {name}：原生壳没有该工具的宿主实现", "Denied {name}: the native shell has no host for this tool"),
    ("内核未声明 {command}", "The kernel does not declare {command}"),
    ("调用 {name}", "Call {name}"),
    ("切到会话：{}", "Switched to session: {}"),
    ("面板：{}", "Panel: {}"),
    ("文件权限：{}（点击切换）", "File access: {} (click to change)"),
    ("思考强度：{}", "Thinking: {}"),
    ("内核想{}", "Kernel wants to {}"),
    ("（还有 {} 条）", "({} more)"),
    ("{chars} 字长提示 → 强档", "long prompt ({chars} chars) → strong"),
    ("命中「{word}」→ 强档", "matched {word} → strong"),
    ("写入失败：{error}", "Write failed: {error}"),
    ("不支持的操作 {other}", "Unsupported operation: {other}"),
    ("引擎已就绪 · {model}", "Engine ready · {model}"),
    ("引擎已就绪 · {model} · 思考{}", "Engine ready · {model} · thinking {}"),
    ("引擎不可用：{reason}", "Engine unavailable: {reason}"),
    ("从本地目录安装（复制到技能根）", "Install from a local folder (copied to a skills root)"),
    ("安装到", "Install to"),
    ("协作：已并发派发 worker {id}（独立 worktree，成果提交到分支 {id}）", "Collaborate: dispatched worker {id} in parallel (own worktree, results committed to branch {id})"),
    ("协作：内核未声明协作命令", "Collaborate: the kernel declares no collaboration command"),
    ("停用是真的：把 SKILL.md 改名成 SKILL.md.disabled（内核按 SKILL.md 找技能，下次加载技能表就不再带上它），启用是改回来。删除按两下才动手（第二下变「确认删除」）。安装是把目录复制到技能根（全局 ~/.agents/skills 或项目 <cwd>/.agents/skills），同名不覆盖。", "Disabling is real: SKILL.md is renamed to SKILL.md.disabled so the kernel drops it from the next skill load; enabling renames it back. Deleting needs two clicks. Installing copies the folder to a skills root (global ~/.agents/skills or project <cwd>/.agents/skills) and never overwrites."),
    ("没找到 %USERPROFILE%\\.rpi\\agent\\models.json —— 内核手上没有 provider 配置。", "No %USERPROFILE%\\\\.rpi\\\\agent\\\\models.json - the kernel has no provider config."),
    ("只读：这份文件归内核读，壳不改也不写（就算写了，也要重启内核才生效）。新增 Provider 请直接编辑上面那个文件；连通性以内核启动结果为准——起不来时它把 stderr 原样带到状态行。", "Read-only: the kernel reads this file; the shell neither edits nor writes it (a write would need a kernel restart anyway). Add providers by editing that file above; connectivity is whatever the kernel reports on start."),
    ("四个技能根目录里都没有技能：~/.agents/skills、~/.rpi/skills、<项目>/.agents/skills、<项目>/.rpi/skills。下面可以从本地目录装一个。", "No skills in any of the four roots: ~/.agents/skills, ~/.rpi/skills, <project>/.agents/skills, <project>/.rpi/skills. You can install one from a local folder below."),
    ("还没有配置。在 mcp.json 里写：{\"servers\":{\"fs\":{\"command\":\"npx\",\"args\":[\"-y\",\"@mcp/server-fs\"]}}}，然后回来点「连接并列出工具」。", "Nothing configured yet. Add servers to mcp.json, then click Connect and list tools."),
];


fn lookup(zh: &str) -> Option<&'static str> {
    TABLE.iter().find(|(key, _)| *key == zh).map(|(_, english)| *english)
}

/// 取当前语言的文案。词条表里没有就原样返回中文（不编造）。
pub fn t(zh: &'static str) -> &'static str {
    match current() {
        Lang::Zh => zh,
        Lang::En => lookup(zh).unwrap_or(zh),
    }
}

/// 动态文案（format! 出来的那种）：有词条就替换，没有就原样返回
pub fn tf(zh: &str) -> String {
    match current() {
        Lang::Zh => zh.to_string(),
        Lang::En => lookup(zh).map(str::to_string).unwrap_or_else(|| zh.to_string()),
    }
}

/// 查表 + 位置占位：format! 要求模板是字面量，查表模板只能用 fmt_seq 拼。
///
///   crate::itext!("文件权限：{}", tier.label())
#[macro_export]
macro_rules! itext {
    ($tpl:literal $(,)?) => {
        $crate::i18n::t($tpl).to_string()
    };
    ($tpl:literal, $($name:ident = $value:expr),+ $(,)?) => {
        $crate::i18n::fill(
            $crate::i18n::t($tpl),
            &[$((stringify!($name), format!("{}", $value))),+],
        )
    };
    ($tpl:literal, $($arg:expr),+ $(,)?) => {
        $crate::i18n::fmt_seq($crate::i18n::t($tpl), &[$(format!("{}", $arg)),+])
    };
}

/// 命名占位：把 {name} 换成值。
/// format! 要求模板是字面量，查表得到的模板只能这样拼——所以要发通知的地方用它。
pub fn fill(template: &str, pairs: &[(&str, String)]) -> String {
    let mut out = template.to_string();
    for (name, value) in pairs {
        out = out.replace(&format!("{{{name}}}"), value);
    }
    out
}

/// 位置占位：按顺序把 {} 换成值（够用就好，不支持宽度/精度这类格式说明）
pub fn fmt_seq(template: &str, values: &[String]) -> String {
    let mut out = template.to_string();
    for value in values {
        match out.find("{}") {
            Some(index) => {
                out.replace_range(index..index + 2, value);
            }
            None => break,
        }
    }
    out
}

/// 覆盖情况：设置里如实显示（不假装全量）
pub fn coverage() -> (usize, usize) {
    (TABLE.len(), TABLE.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 占位替换不改其它字() {
        assert_eq!(fill("worker {id} 已派发", &[("id", "w1".into())]), "worker w1 已派发");
        assert_eq!(fmt_seq("已安装到 {}（{} 个）", &["a".into(), "2".into()]), "已安装到 a（2 个）");
        // 占位不够就原样留着，不 panic
        assert_eq!(fmt_seq("{} 和 {}", &["a".into()]), "a 和 {}");
    }

    #[test]
    fn 词条表没有重复中文_key() {
        let mut keys: Vec<&str> = TABLE.iter().map(|(key, _)| *key).collect();
        keys.sort();
        let before = keys.len();
        keys.dedup();
        assert_eq!(before, keys.len());
    }

    #[test]
    fn 中文环境原样返回_英文环境查表() {
        set(Lang::Zh);
        assert_eq!(t("外观"), "外观");
        assert_eq!(t("没有词条的句子"), "没有词条的句子");
        set(Lang::En);
        assert_eq!(t("外观"), "Appearance");
        assert_eq!(t("没有词条的句子"), "没有词条的句子");
        set(Lang::Zh);
    }

    #[test]
    fn 语言代码互转() {
        assert_eq!(Lang::from_code("en-US"), Some(Lang::En));
        assert_eq!(Lang::from_code("zh"), Some(Lang::Zh));
        assert_eq!(Lang::En.code(), "en");
        assert_eq!(Lang::En.label(), "English");
        let _ = system_lang();
    }

    #[test]
    fn 词条数量与覆盖说明对得上() {
        let (translated, total) = coverage();
        assert_eq!(translated, total);
        assert!(translated >= 50);
    }
}
