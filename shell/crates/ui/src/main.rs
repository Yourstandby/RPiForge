//! rpiforge-ui：原生外壳。
//!
//! 用法：
//!   rpiforge-ui                                          开窗口并连内核（默认 live）
//!   rpiforge-ui --shot <path> --theme light               只渲染一帧，不连内核（金图基线用）
//!   rpiforge-ui --shot <path> --settings skills            设置弹窗直接开到某个分区（核对分区内容）
//!   rpiforge-ui --shot <path> --live --wait-events 3      连内核、等 3 条事件后截图
//!
//! 关键约定：**shot 模式默认不连内核**。金图基线就是在没有内核的情况下抓的，
//! 一旦 shot 顺手起了内核，画面会随引擎状态漂，门禁就不再是「同一帧」的对比。

mod assets;
mod auto;
mod auxmodel;
mod bg;
mod browser;
mod browser_cdp;
mod composer;
mod controls;
mod desktop;
mod envprobe;
mod fileio;
mod files;
mod fleet;
mod fonts;
mod git;
mod i18n;
mod icons;
mod journal;
mod markdown;
mod mcp;
mod panel;
mod rail;
mod runtime;
mod sessions;
mod shell;
mod selftest;
mod settings;
mod shot;
mod state;
mod svg;
mod terminal;
mod theme;
mod viewer;
mod transcript;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rpiforge_theme::Mode;

struct Args {
    mode: Mode,
    shot: Option<PathBuf>,
    live: bool,
    wait_events: usize,
    model: Option<String>,
    kernel: Option<PathBuf>,
    session_dir: Option<PathBuf>,
    // 连上内核后自动发一条 prompt（冒烟/自动化用；窗口交互以后再做）
    prompt: Option<String>,
    /// 合成 N 条消息（性能测量用）
    stress: usize,
    /// 跑 N 帧后打印耗时统计并退出
    bench: usize,
    /// 关掉排版缓存与可视裁剪：对照基线
    baseline_render: bool,
    /// 只打印扫描到的会话（排障用，不开窗口）
    list_sessions: bool,
    /// 离线重放某个事件日志，打印重建出的转录（排障用，不开窗口）
    replay: Option<PathBuf>,
    /// 打印本次会话的命令日志统计（排障用，不开窗口）
    journal: bool,
    /// 交互自检：用合成指针事件点一遍界面，打印每处结局（不开窗口）
    selftest: bool,
    /// 启动即打开设置弹窗到某个分区（截金图 / 核对分区内容用）
    settings: Option<String>,
    /// 联调入口：用配置好的辅助模型生成一条标题并打印
    aux_title: Option<String>,
    /// 联调入口：测某个 provider 的连通性（GET <baseUrl>/models）
    probe: Option<String>,
    /// 联调入口：读一个页面（browser_read）
    read: Option<String>,
    /// 联调入口：预置几个标签（截图核对标签栏用，形如 a,b,c）
    tabs: Option<String>,
    /// 联调入口：headless 浏览器打开一个页面（browser_navigate）
    browser_nav: Option<String>,
    /// 联调入口：列出 mcp.json 里各 server 的工具（走 stdio 或 http 传输）
    mcp_tools: bool,
    /// 联调入口：浏览器多页面 smoke（打开 → 新开 → 列出 → 切回 → eval）
    browser_smoke: Option<String>,
    /// 联调入口：在页面里执行 JS（browser_eval）
    browser_eval: Option<String>,
    /// 多 agent 冒烟：派一个 worker 等它跑完（不开窗口）
    fleet_smoke: bool,
    /// 只打印内核二进制的解析结果（排障/打包自检用，不开窗口）
    where_kernel: bool,
}

fn parse_args() -> Args {
    let mut args = Args {
        mode: Mode::Light,
        shot: None,
        live: false,
        wait_events: 0,
        model: None,
        kernel: None,
        session_dir: None,
        prompt: None,
        stress: 0,
        bench: 0,
        baseline_render: false,
        list_sessions: false,
        replay: None,
        journal: false,
        selftest: false,
        settings: None,
        aux_title: None,
        probe: None,
        read: None,
        tabs: None,
        browser_nav: None,
        mcp_tools: false,
        browser_smoke: None,
        browser_eval: None,
        fleet_smoke: false,
        where_kernel: false,
    };
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    while i < argv.len() {
        let value = argv.get(i + 1).cloned();
        match argv[i].as_str() {
            "--theme" => {
                args.mode = value.as_deref().and_then(Mode::from_str_opt).unwrap_or(Mode::Light);
                i += 2;
            }
            "--shot" => {
                args.shot = value.map(PathBuf::from);
                i += 2;
            }
            "--wait-events" => {
                args.wait_events = value.and_then(|v| v.parse().ok()).unwrap_or(0);
                i += 2;
            }
            "--model" => {
                args.model = value;
                i += 2;
            }
            "--kernel" => {
                args.kernel = value.map(PathBuf::from);
                i += 2;
            }
            "--session-dir" => {
                args.session_dir = value.map(PathBuf::from);
                i += 2;
            }
            "--prompt" => {
                args.prompt = value;
                i += 2;
            }
            "--stress" => {
                args.stress = value.and_then(|v| v.parse().ok()).unwrap_or(0);
                i += 2;
            }
            "--bench" => {
                args.bench = value.and_then(|v| v.parse().ok()).unwrap_or(120);
                i += 2;
            }
            "--list-sessions" => {
                args.list_sessions = true;
                i += 1;
            }
            "--replay" => {
                args.replay = value.map(PathBuf::from);
                i += 2;
            }
            "--journal" => {
                args.journal = true;
                i += 1;
            }
            "--selftest" => {
                args.selftest = true;
                i += 1;
            }
            "--settings" => {
                args.settings = value;
                i += 2;
            }
            "--aux-title" => {
                args.aux_title = value;
                i += 2;
            }
            "--probe" => {
                args.probe = value;
                i += 2;
            }
            "--read" => {
                args.read = value;
                i += 2;
            }
            "--tabs" => {
                args.tabs = value;
                i += 2;
            }
            "--browser-smoke" => {
                args.browser_smoke = value;
                i += 2;
            }
            "--mcp-tools" => {
                args.mcp_tools = true;
                i += 1;
            }
            "--browser-nav" => {
                args.browser_nav = value;
                i += 2;
            }
            "--browser-eval" => {
                args.browser_eval = value;
                i += 2;
            }
            "--fleet-smoke" => {
                args.fleet_smoke = true;
                i += 1;
            }
            "--where-kernel" => {
                args.where_kernel = true;
                i += 1;
            }
            "--baseline-render" => {
                args.baseline_render = true;
                i += 1;
            }
            "--live" => {
                args.live = true;
                i += 1;
            }
            other => {
                eprintln!("未知参数 {other}（支持 --theme --shot --live --wait-events --model --kernel --session-dir）");
                i += 1;
            }
        }
    }
    args
}

fn default_kernel() -> PathBuf {
    resolve_kernel(
        std::env::var("PI_RPI_BINARY").ok(),
        std::env::var("RPI_BINARY_PATH").ok(),
        std::env::current_exe().ok(),
    )
}

/// 内核二进制的查找顺序：显式环境变量 → 与壳同目录 → 壳同目录下的 `rpi/` → 仓库开发布局。
///
/// 「与壳同目录」是为可分发的包存在：`dist/RPiForge/` 里并排放 `rpiforge-ui.exe` 与
/// `rpi.exe`，双击即可跑，不要求用户配 `PI_RPI_BINARY`。开发时（`cargo run` 出来的
/// exe 在 `target/debug`）前两条不命中，仍落到仓库相对路径，行为与之前一致。
fn resolve_kernel(
    pi_binary: Option<String>,
    rpi_binary_path: Option<String>,
    exe: Option<PathBuf>,
) -> PathBuf {
    for value in [pi_binary, rpi_binary_path].into_iter().flatten() {
        if !value.is_empty() {
            return PathBuf::from(value);
        }
    }
    let name = if cfg!(windows) { "rpi.exe" } else { "rpi" };
    if let Some(dir) = exe.as_deref().and_then(|path| path.parent()) {
        for candidate in [dir.join(name), dir.join("rpi").join(name)] {
            if candidate.is_file() {
                return candidate;
            }
        }
    }
    PathBuf::from("core/pi-rust/target/release").join(name)
}

struct App {
    assets: assets::Assets,
    mode: Mode,
    shot: Option<PathBuf>,
    frames: u32,
    shot_requested: bool,
    /// 截图前的静帧计数：内容连续几帧没变才抓（金图不再抓到半途那一帧）
    quiet_frames: u32,
    /// 上一帧的内容指纹（revision / 事件数 / beeps / 队列 / 提示条）
    quiet_key: Option<(u64, usize, u64, usize, bool)>,
    done: Arc<AtomicBool>,
    snap: state::Snapshot,
    shared: Option<state::Shared>,
    #[allow(dead_code)]
    handle: Option<runtime::RuntimeHandle>,
    wait_events: usize,
    started: Instant,
    live: bool,
    /// Composer 的草稿（只在绘制线程里，不进共享状态）
    draft: String,
    /// 每个会话各自的草稿（切会话不丢；新会话用空 key ""）
    drafts: std::collections::HashMap<String, String>,
    /// 上一次落盘的会话用量（(会话 id, tokens)：变了才写）
    stats_saved: Option<(String, u64)>,
    /// 会话列表（只在 live 模式下扫描磁盘；shot 模式必须保持空，否则金图基线会漂）
    sessions: Vec<sessions::SessionRow>,
    /// 侧栏搜索框内容（过滤会话列表）
    filter: String,
    /// 右栏选中的项（0 = 顶部按钮，1.. = 功能项；默认 1 与设计稿的选中位置一致）
    rail_active: usize,
    active: Option<String>,
    /// 切换会话时要用它重启内核
    kernel: Option<PathBuf>,
    cwd: PathBuf,
    model: Option<String>,
    session_dir: PathBuf,
    view: transcript::View,
    render: transcript::RenderOptions,
    samples: Vec<f32>,
    bench_frames: usize,
    /// 后台取数（扫会话、fork git、读预览、算 journal 统计）
    background: bg::Background,
    /// 上一次落盘的右栏宽度（变了才写文件）
    right_width_saved: f32,
    /// 壳侧多 agent（fleet / agents / fabric 面板）
    fleet: std::sync::Arc<fleet::Fleet>,
    /// 上次已经响过的轮次计数（0 = 还没响过）
    last_beep: u64,
    /// 已经让辅助模型试过起标题的会话（一个会话只试一次，失败不重试到打脸）
    aux_tried: std::collections::HashSet<String>,
    /// 多标签：非活动标签各自压着自己的一套内核 + 状态 + 视图（真并发，最多 MAX_TABS 个）
    parked: Vec<ParkedTab>,
    /// 截图核对用的假标签（--tabs a,b,c），正常运行为空
    debug_tabs: Vec<(String, String)>,
    /// 上次开过的标签（从 ui.json 恢复）：只在标签栏占位，点开时才起内核
    cold_tabs: Vec<String>,
}

/// 同时最多几个标签（每个标签一个内核进程 + 一份 UiState）
const MAX_TABS: usize = 5;

/// 一个非活动标签：它的内核还在跑，只是不画。
struct ParkedTab {
    /// 会话 id；未落盘的新会话用 tab-<n> 占位
    id: String,
    title: String,
    shared: state::Shared,
    handle: Option<runtime::RuntimeHandle>,
    snap: state::Snapshot,
    view: transcript::View,
    draft: String,
}

impl App {
    /// 当前标签数（活动 + 停放）
    fn tab_count(&self) -> usize {
        self.parked.len() + usize::from(self.shared.is_some())
    }

    /// 标签栏要画的列表：停放的那些 + 当前这个（调试用假标签另算）
    fn tab_labels(&self) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = self
            .parked
            .iter()
            .map(|tab| (tab.id.clone(), tab.title.clone()))
            .collect();
        if let Some(id) = &self.active {
            out.push((id.clone(), self.tab_title(id)));
        }
        for id in &self.cold_tabs {
            out.push((id.clone(), self.tab_title(id)));
        }
        out.extend(self.debug_tabs.iter().cloned());
        out
    }

    /// 标签变化后落盘（下次启动恢复标签栏）
    fn save_tabs(&self) {
        if !self.live {
            return;
        }
        let mut ids: Vec<String> = self.parked.iter().map(|tab| tab.id.clone()).collect();
        if let Some(active) = &self.active {
            ids.push(active.clone());
        }
        ids.extend(self.cold_tabs.iter().cloned());
        ids.dedup();
        state::save_ui_tabs(&self.session_dir, &ids);
    }

    fn tab_title(&self, id: &str) -> String {
        self.sessions
            .iter()
            .find(|row| row.id == id)
            .map(|row| row.title.clone())
            .unwrap_or_else(|| id.chars().take(12).collect())
    }

    /// 把当前这套（内核 + 状态 + 视图 + 草稿）收进停放区：内核继续跑，只是不画。
    fn park_active(&mut self) {
        let Some(shared) = self.shared.take() else {
            return;
        };
        if let Ok(guard) = shared.lock() {
            self.snap = guard.snapshot();
        }
        let id = self.active.clone().unwrap_or_else(|| format!("tab-{}", self.parked.len() + 1));
        let title = match &self.active {
            Some(active) => self.tab_title(active),
            None => "New session".to_string(),
        };
        self.parked.push(ParkedTab {
            id,
            title,
            shared,
            handle: self.handle.take(),
            snap: std::mem::replace(&mut self.snap, state::Snapshot::idle(&self.session_dir)),
            view: std::mem::take(&mut self.view),
            draft: std::mem::take(&mut self.draft),
        });
        self.active = None;
        self.last_beep = 0;
        self.save_tabs();
    }

    /// 把某个停放标签换成当前标签：纯内存交换，不重启内核
    fn activate(&mut self, index: usize) {
        if index >= self.parked.len() {
            return;
        }
        self.park_active();
        let tab = self.parked.remove(index);
        self.shared = Some(tab.shared);
        self.handle = tab.handle;
        self.snap = tab.snap;
        self.view = tab.view;
        self.draft = tab.draft;
        self.active = if tab.id.starts_with("tab-") { None } else { Some(tab.id) };
        // 停放期间事件还在跑：激活时补一次最新快照，beeps 基线跟着对齐
        if let Some(shared) = &self.shared {
            if let Ok(guard) = shared.lock() {
                self.snap = guard.snapshot();
            }
        }
        self.last_beep = self.snap.control.beeps;
        self.save_tabs();
    }

    /// 起一个新标签：resume = None 为新会话，Some(id) 为接着某条历史会话聊
    fn start_tab(&mut self, resume: Option<String>) {
        let resume_file = resume.as_ref().and_then(|id| {
            self.sessions.iter().find(|row| &row.id == id).map(|row| row.file.clone())
        });
        let shared = state::UiState::shared(self.session_dir.clone());
        if let Ok(mut guard) = shared.lock() {
            guard.control.providers = std::sync::Arc::new(envprobe::providers());
            guard.control.scene_private = state::load_ui_scene(&self.session_dir);
            guard.control.auto = state::load_ui_auto(&self.session_dir);
            guard.control.aux = state::load_ui_aux(&self.session_dir);
            guard.control.enter_queue = state::load_ui_enter_queue(&self.session_dir);
            guard.control.show_thinking = state::load_ui_show_thinking(&self.session_dir);
            guard.control.lang = state::load_ui_lang(&self.session_dir);
            if let Some(row) = resume
                .as_ref()
                .and_then(|id| self.sessions.iter().find(|row| &row.id == id))
            {
                let history = sessions::history(&row.file);
                guard.messages = std::sync::Arc::new(history);
                guard.revision += 1;
            }
        }
        self.snap = shared
            .lock()
            .map(|guard| guard.snapshot())
            .unwrap_or_else(|_| state::Snapshot::idle(&self.session_dir));
        self.view = transcript::View::default();
        self.draft = resume
            .as_ref()
            .and_then(|id| self.drafts.get(id).cloned())
            .unwrap_or_default();
        self.handle = match (&self.kernel, self.live) {
            (Some(kernel), true) => Some(runtime::start(
                runtime::RuntimeConfig {
                    kernel: kernel.clone(),
                    session_dir: self.session_dir.clone(),
                    cwd: self.cwd.clone(),
                    model: self.model.clone(),
                    resume: resume_file,
                },
                shared,
            )),
            _ => None,
        };
        self.active = resume;
        self.last_beep = 0;
        self.cold_tabs.retain(|id| Some(id) != self.active.as_ref());
        self.save_tabs();
    }

    /// 辅助模型自动起标题：一个会话只试一次，已经有壳侧标题（用户重命名过）就不动。
    fn auto_title(&mut self) {
        let config = self.snap.control.aux.clone();
        if !config.on || !config.ready() {
            return;
        }
        let Some(session) = self.active.clone() else {
            return;
        };
        if session.is_empty() || self.aux_tried.contains(&session) {
            return;
        }
        if crate::sessions::load_titles(&self.session_dir).contains_key(&session) {
            return;
        }
        let prompt = self
            .snap
            .messages
            .iter()
            .find(|message| matches!(message.role, state::Role::User))
            .map(|message| message.text.clone())
            .unwrap_or_default();
        if prompt.trim().is_empty() {
            return;
        }
        let Some((base, key)) = envprobe::provider_auth(&config.provider) else {
            return;
        };
        self.aux_tried.insert(session.clone());
        auxmodel::spawn_title_job(
            self.session_dir.clone(),
            session,
            base,
            key,
            config.model_id.clone(),
            prompt,
            self.shared.clone(),
        );
    }

    fn refresh_sessions(&mut self) {
        if !self.live {
            return;
        }
        let rows = sessions::discover(&self.session_dir);
        if let Some(active) = &self.active {
            if !rows.iter().any(|row| &row.id == active) {
                self.active = None;
            }
        }
        self.sessions = rows;
    }

    /// 新建会话：清空转录、丢掉旧内核会话、重启一个不带 resume 的内核。
    /// Web 侧「侧栏新建会话」与「关闭标签页 ×」都归到这里。
    fn new_session(&mut self) {
        // 草稿按会话存（新会话用空 key）
        let key = self.active.clone().unwrap_or_default();
        self.drafts.insert(key, std::mem::take(&mut self.draft));
        self.draft = String::new();
        // 一个标签一个内核进程：满了就先把话说清楚，不偷偷顶掉别人的会话
        if self.tab_count() >= MAX_TABS {
            if let Some(shared) = &self.shared {
                if let Ok(mut guard) = shared.lock() {
                    guard.control.notify(crate::itext!("最多 {MAX_TABS} 个标签（每个标签一个内核进程），先关一个再新建"
                    ));
                }
            }
            return;
        }
        // 当前这套收进停放区（内核继续跑），再起一个新标签
        self.park_active();
        self.start_tab(None);
        // 会话列表由后台线程按 TTL 刷新（见 bg.rs），这里不再扫盘
    }

    /// 切到某个历史会话：回填转录 + 带 resume 重启内核。
    fn switch_to(&mut self, id: String) {
        // 已经在某个标签里（转后台跑着）：直接换回来，内核不用重启
        if let Some(index) = self.parked.iter().position(|tab| tab.id == id) {
            self.activate(index);
            return;
        }
        if self.tab_count() >= MAX_TABS {
            if let Some(shared) = &self.shared {
                if let Ok(mut guard) = shared.lock() {
                    guard.control.notify(crate::itext!("最多 {MAX_TABS} 个标签（每个标签一个内核进程），先关一个再打开"
                    ));
                }
            }
            return;
        }
        if !self.sessions.iter().any(|row| row.id == id) {
            return;
        }
        // 草稿按会话存：切走时存当前的，切回来时恢复
        let previous = self.active.clone().unwrap_or_default();
        self.drafts.insert(previous, std::mem::take(&mut self.draft));
        self.draft = String::new();
        // 新开一个标签接这条历史会话（带 resume）
        self.park_active();
        self.start_tab(Some(id));
    }

    fn report_bench(&self) {
        if self.samples.is_empty() {
            println!("bench: 没有采样");
            return;
        }
        let mut s = self.samples.clone();
        s.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let pick = |q: f64| s[(((s.len() - 1) as f64 * q) as usize).min(s.len() - 1)];
        let mean = s.iter().sum::<f32>() / s.len() as f32;
        let (blocks, total) = self.view.stats();
        println!(
            "bench: {} 帧（预热 5 帧不计）  p50 {:.2}ms  p95 {:.2}ms  max {:.2}ms  均值 {:.2}ms  ≈{:.0} fps",
            s.len(),
            pick(0.5),
            pick(0.95),
            s[s.len() - 1],
            mean,
            1000.0 / mean.max(0.001) as f64
        );
        println!(
            "转录: {} 块 / 总高 {:.0}px / 滚动 {:.0} of {:.0}",
            blocks,
            total,
            self.view.scroll,
            self.view.max_scroll()
        );
        println!(
            "渲染: cache={} cull={}",
            self.render.cache,
            self.render.cull
        );
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        // 目标：物理 2640×1760 @ppp2 = 逻辑 1320×880（与金图视口契约一致）。
        // 窗口初始尺寸按系统缩放换算成逻辑点，所以第一帧先量出系统缩放再改尺寸，
        // 否则 1.25 倍屏上窗口会被裁到显示器边界、点空间就不是 1320×880 了。
        if self.frames == 0 {
            let os_scale = ctx.pixels_per_point().max(0.5);
            let target = egui::vec2(shell::VIEWPORT[0] * 2.0, shell::VIEWPORT[1] * 2.0);
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(target / os_scale));
        }
        ctx.set_pixels_per_point(2.0);

        // 会话列表：只在 live 模式下扫盘（shot 模式必须保持空，否则金图基线会漂）
        // 右栏面板要的运行时信息（PID / 目录 / 转录统计）：每帧小结构体，别让它去猜
        {
            let (blocks, total_h) = self.view.stats();
            let info = panel::PanelInfo {
                pid: std::process::id(),
                session_dir: self.session_dir.to_string_lossy().to_string(),
                kernel: self
                    .kernel
                    .as_ref()
                    .map(|path| path.to_string_lossy().to_string())
                    .unwrap_or_else(|| "（shot 模式未连内核）".to_string()),
                blocks,
                total_h,
            };
            ctx.data_mut(|d| d.insert_temp(panel::info_id(), info));
        }
        // 右栏宽度持久化：拖动结束时写一次（宽度变了才写，避免每帧落盘）
        {
            let width: f32 = ctx
                .data(|d| d.get_temp(egui::Id::new("rpiforge-right-width")))
                .unwrap_or(self.right_width_saved);
            let released = ctx.input(|i| i.pointer.any_released());
            if released && (width - self.right_width_saved).abs() > 1.0 {
                state::save_ui_prefs(&self.session_dir, width);
                self.right_width_saved = width;
            }
        }
        // @ 引用补全要知道工作目录（composer 只拿到 painter，不从参数里再加一层）
        ctx.data_mut(|d| d.insert_temp(egui::Id::new("rpiforge-cwd"), self.cwd.clone()));

        // ---- 后台取数：请求 → 工作线程；结果快照每帧读一次给绘制用 ----
        if self.live {
            // 周期性刷新（TTL 在 Background 里判定，这里只管按需派）
            self.background.request(bg::Job::Sessions(self.session_dir.clone()));
            self.background.request(bg::Job::Git(self.cwd.clone()));
            self.background.request(bg::Job::Files(self.cwd.clone()));
            self.background.request(bg::Job::Journal(self.session_dir.clone()));
            self.background.request(bg::Job::Log(self.cwd.clone()));
            self.background.request(bg::Job::Branches(self.cwd.clone()));
            self.background.request(bg::Job::Worktrees(self.cwd.clone()));
            // 界面积累的请求（点文件看预览、返回列表）
            let requests: Vec<bg::Job> = ctx
                .data(|d| d.get_temp(bg::request_id()))
                .unwrap_or_default();
            for job in requests {
                match &job {
                    bg::Job::Preview(path) if path.as_os_str().is_empty() => {
                        self.background.clear_preview()
                    }
                    _ => {
                        self.background.request(job);
                    }
                }
            }
            ctx.data_mut(|d| d.insert_temp(bg::request_id(), Vec::<bg::Job>::new()));
            // fleet 快照给面板读；面板派发请求写进队列，这里统一执行
            let workers = self.fleet.snapshot();
            ctx.data_mut(|d| d.insert_temp(fleet::view_id(), workers));
            let projects: Vec<String> = self
                .fleet
                .projects()
                .iter()
                .map(|path| path.to_string_lossy().to_string())
                .collect();
            ctx.data_mut(|d| d.insert_temp(egui::Id::new("rpiforge-fleet-projects"), projects));
            let register: bool = ctx.data(|d| d.get_temp(fleet::register_id())).unwrap_or(false);
            if register {
                ctx.data_mut(|d| d.insert_temp(fleet::register_id(), false));
                self.fleet.register(self.cwd.clone());
            }
            let spawn: Option<String> = ctx.data(|d| d.get_temp(fleet::spawn_id()));
            if let Some(prompt) = spawn {
                ctx.data_mut(|d| d.insert_temp(fleet::spawn_id(), Option::<String>::None));
                if !prompt.trim().is_empty() {
                    // fabric 面板选了目标项目就派到那儿，否则用当前项目
                    let target: Option<String> = ctx.data(|d| d.get_temp(fleet::target_id()));
                    match target {
                        Some(path) if !path.is_empty() => {
                            self.fleet.spawn_in(prompt, std::path::PathBuf::from(path));
                        }
                        _ => {
                            self.fleet.spawn(prompt);
                        }
                    }
                }
            }
            // worker 命令：停止 / 取消排队 / 提到队首
            let command: Option<(String, String)> = ctx.data(|d| d.get_temp(fleet::command_id()));
            if let Some((id, action)) = command {
                ctx.data_mut(|d| d.insert_temp(fleet::command_id(), Option::<(String, String)>::None));
                match action.as_str() {
                    "merge" => {}
                    "stop" => self.fleet.stop(&id),
                    "cancel" => self.fleet.cancel(&id),
                    "promote" => self.fleet.promote(&id),
                    _ => {}
                }
            }
            // 插件面板里点了包命令：直接下发 invoke_package_command（内核渲染成 prompt 再跑一轮）
            let package_call: Option<String> = ctx.data(|d| d.get_temp(crate::panel::package_call_id()));
            if let Some(command) = package_call {
                ctx.data_mut(|d| d.insert_temp(crate::panel::package_call_id(), Option::<String>::None));
                if let Some(handle) = &self.handle {
                    handle.invoke_package(command);
                }
            }
            // 合并 worker 分支：后台线程跑 git merge，冲突就回滚并列文件（绝不在绘制线程等）
            let merge: Option<String> = ctx.data(|d| d.get_temp(fleet::merge_id()));
            if let Some(id) = merge {
                ctx.data_mut(|d| d.insert_temp(fleet::merge_id(), Option::<String>::None));
                let cwd = self.cwd.clone();
                let shared = self.shared.clone();
                std::thread::Builder::new()
                    .name("rpiforge-merge".into())
                    .spawn(move || {
                        let result = fleet::merge_branch(&cwd, &id);
                        if let Some(shared) = shared {
                            if let Ok(mut guard) = shared.lock() {
                                guard.control.notify(match result {
                                    Ok(ok) => ok,
                                    Err(error) => crate::itext!("合并失败：{error}", error = error),
                                });
                            }
                        }
                    })
                    .ok();
            }
            let data = self.background.data();
            // 会话列表直接用后台那份（UI 线程不再扫盘）
            self.sessions = (*data.sessions).clone();
            ctx.data_mut(|d| d.insert_temp(bg::view_id(), data.view()));
        } else {
            // shot 模式（金图基线）必须完全静止：不扫会话、不取 git，否则那一帧会随
            // 后台线程什么时候跑完而变——实测浅色没变、深色变了，就是一个竞态。
            ctx.data_mut(|d| d.insert_temp(bg::view_id(), bg::BgView::default()));
        }
        // 会话扫描 / git 取数 / 文件列表 / 预览 / journal 统计全部在后台线程（见 bg.rs）。
        // 这里之前是同步扫盘 + fork git，一次点击要等几十毫秒——那才是「点了没反应」的元凶。

        // 事件线程写、这里读：每帧拷一份快照，绘制不持锁
        if let Some(shared) = &self.shared {
            if let Ok(guard) = shared.lock() {
                self.snap = guard.snapshot();
            }
            ctx.request_repaint_after(Duration::from_millis(120));
        }
        // 完成提示音：内核跑完一轮（agent_settled）且开关打开。判断放在绘制线程，
        // 事件线程只加计数——响铃不该占内核线程的时间。
        if self.snap.control.beeps > self.last_beep {
            self.last_beep = self.snap.control.beeps;
            if self.snap.control.sound {
                controls::beep();
            }
            // 一轮跑完：如果辅助模型开着、这个会话还没有壳侧标题，就让 Aux 起一个
            self.auto_title();
        }

        if self.frames == 0 || (self.frames < 4) {
            println!(
                "frame {}: engine={:?} events={} max_rect={:?} ppp={}",
                self.frames,
                self.snap.engine,
                self.snap.events,
                ui.max_rect(),
                ctx.pixels_per_point()
            );
        }

        // 滚动：滚轮 + Home/End（有输入焦点时让给输入框）
        let focus_free = ctx.memory(|m| m.focused().is_none());
        let (wheel, home, end) = ui.input(|i| {
            (
                i.smooth_scroll_delta.y,
                focus_free && i.key_pressed(egui::Key::Home),
                focus_free && i.key_pressed(egui::Key::End),
            )
        });
        let scroll = transcript::ScrollInput { wheel, to_home: home, to_end: end };

        // 搜索过滤：标题/轮数匹配即可（Web 侧按项目名+会话名匹配）
        let needle = self.filter.trim().to_lowercase();
        let _ = &needle;
        let mut visible_sessions: Vec<sessions::SessionRow> = self
            .sessions
            .iter()
            .filter(|row| sessions::matches(&self.filter, row))
            .cloned()
            .collect();
        // 默认只列「真实会话」：空会话与测试会话（smoke/controls/roundtrip）收起来。
        // 搜索时不过滤（想找历史空会话仍然搜得到）；一个真实会话都没有时也不过滤，
        // 免得新用户看到空列表以为坏了。分组/折叠的完整 UI 见 sessions::group。
        if self.filter.trim().is_empty() {
            let real: Vec<sessions::SessionRow> = visible_sessions
                .iter()
                .filter(|row| !sessions::is_test_session(&row.id) && row.turns > 0)
                .cloned()
                .collect();
            if !real.is_empty() {
                visible_sessions = real;
            }
        }

        // 实际窗口尺寸：布局按它分配多出来的宽（给画布）与高（给转录区）
        // 当前会话 id：设置里的辅助模型（生成标题）要知道写哪一个会话
        ui.ctx().data_mut(|d| {
            d.insert_temp(
                egui::Id::new("rpiforge-active-session"),
                self.active.clone().unwrap_or_default(),
            )
        });
        let frame_rect = ui.max_rect();
        shell::set_viewport(frame_rect.width(), frame_rect.height());
        let draw_start = Instant::now();
        // 标签标题跟会话列表同步（重命名后标签跟着变）；clone 一份避开借用冲突
        let sessions_snapshot = self.sessions.clone();
        for tab in self.parked.iter_mut() {
            if let Some(row) = sessions_snapshot.iter().find(|row| row.id == tab.id) {
                tab.title = row.title.clone();
            }
        }
        let tabs_snapshot = self.tab_labels();
        let outcome = shell::draw(
            ui,
            &theme::Theme::new(self.mode),
            &self.assets,
            &self.snap,
            &mut self.draft,
            &mut self.view,
            scroll,
            self.render,
            &visible_sessions,
            self.active.as_deref(),
            &tabs_snapshot,
            &mut self.filter,
            self.rail_active,
        );
        // 控制面（模型 / 思考强度 / 分段控件）画在最后：弹层要盖住图标与转录
        let control_theme = theme::Theme::new(self.mode);
        controls::apply(
            ui,
            &control_theme,
            &self.snap,
            self.shared.as_ref(),
            self.handle.as_ref(),
            Some(&mut self.draft),
        );
        // 浮层文件查看器：画在最后（盖住面板与菜单），Esc / × 关闭
        let viewer_text: Option<String> = ctx
            .data(|d| d.get_temp::<bg::BgView>(bg::view_id()))
            .and_then(|view| view.preview.map(|text| text.to_string()));
        let viewer_painter = ui.painter().clone();
        if viewer::draw(ui, &viewer_painter, &control_theme, viewer_text.as_deref()) {
            self.background.clear_preview();
        }
        // 设置弹窗最上层（遮罩 + 双栏卡片）：Esc / 点遮罩 / 点 × 关闭
        settings::draw(
            ui,
            &viewer_painter,
            &control_theme,
            &self.snap,
            self.handle.as_ref(),
            self.shared.as_ref(),
            &self.session_dir,
            &self.cwd,
        );

        let draw_ms = draw_start.elapsed().as_secs_f32() * 1000.0;
        if let Some(text) = outcome.send {
            // Auto 路由：命中规则就先切模型再发（set_model 与 prompt 同一通道，顺序有保证），
            // 理由写进状态行——切了哪个模型、为什么切，用户当场能看见
            if let Some(handle) = &self.handle {
                if let Some((target, reason)) = auto::decide(&self.snap.control.auto, &text) {
                    // 私密场景下 Auto 也得让路：目标 provider 不是本地/内网就整条路由跳过，
                    // 否则等于绕开 Scene 的闸门把内容发到公网
                    let blocked = envprobe::private_block(
                        self.snap.control.scene_private,
                        Some(target.provider.as_str()),
                        &self.snap.control.providers,
                    );
                    let note = match blocked {
                        Some(why) => crate::itext!("Auto 跳过（{why}），仍用当前模型", why = why),
                        None => {
                            handle.set_model(Some(target.provider.clone()), target.model_id.clone());
                            crate::itext!("Auto：{} · {}", target.model_id, reason.label())
                        }
                    };
                    if let Some(shared) = &self.shared {
                        if let Ok(mut guard) = shared.lock() {
                            guard.control.notify(note);
                        }
                    }
                }
            }
            // 乐观上屏：用户消息立刻进转录，不等内核回来
            if let Some(shared) = &self.shared {
                if let Ok(mut guard) = shared.lock() {
                    let messages = std::sync::Arc::make_mut(&mut guard.messages);
                    messages.push(state::Message { role: state::Role::User, text: text.clone(), thinking: String::new(), calls: Vec::new() });
                    guard.revision += 1;
                    guard.prompt_error = None;
                }
            }
            if let Some(handle) = &self.handle {
                // 计划模式：这一轮只出计划——前缀一句约束，并记下「计划待执行」
                if self.snap.control.plan_mode {
                    let prefixed = crate::i18n::fill(
                        crate::i18n::t("【计划模式】先给出可执行的步骤清单，不要修改任何文件；我确认后再执行。需求：{brief}"),
                        &[("brief", text.clone())],
                    );
                    if let Some(shared) = &self.shared {
                        if let Ok(mut guard) = shared.lock() {
                            guard.control.plan_pending = true;
                        }
                    }
                    // 计划这一轮不派 worker：先计划，确认执行时再并发
                    handle.prompt(prefixed);
                } else {
                    // 协作模式：主路之外并发派一路 worker（壳侧做的：内核没有协作命令）
                    if self.snap.control.collab {
                    let id = self.fleet.spawn(text.clone());
                    if let Some(shared) = &self.shared {
                        if let Ok(mut guard) = shared.lock() {
                            guard.control.notify(crate::i18n::fill(
                                crate::i18n::t("协作：已并发派发 worker {id}（独立 worktree，成果提交到分支 {id}）"),
                                &[("id", id.clone())],
                            ));
                        }
                    }
                    }
                    handle.prompt(text);
                }
            }
        }
        // 计划模式：先让内核只出计划（工具集已经是只读），跑了再点「执行计划」
        if outcome.execute_plan {
            if let Some(handle) = &self.handle {
                handle.set_plan_mode(false);
                handle.prompt(crate::i18n::t("执行上面的计划"));
            }
            if let Some(shared) = &self.shared {
                if let Ok(mut guard) = shared.lock() {
                    guard.control.plan_pending = false;
                    guard.control.notify(crate::i18n::t("计划已确认：切回全量工具，开始执行"));
                }
            }
        }
        if outcome.cancel_queue {
            if let Some(handle) = &self.handle {
                handle.cancel_queued(None);
            }
        }
        // Alt+Enter：排队（内核 queue_message），不打断当前这一轮
        if let Some(id) = outcome.cancel_entry.clone() {
            if let Some(handle) = &self.handle {
                handle.cancel_queued(Some(id));
            }
        }
        // 编辑队列中的一条 = 取消旧的 + 用新正文重新入队（内核 get_queue 回读会是新内容）
        if let Some((id, text)) = outcome.queue_replace.clone() {
            if let Some(handle) = &self.handle {
                handle.cancel_queued(Some(id));
                handle.queue_prompt(text);
            }
        }
        if let Some(text) = outcome.queue {
            if let Some(handle) = &self.handle {
                handle.queue_prompt(text);
            }
        }
        // Ctrl+滚轮 = 整体缩放（0.8x..1.5x）：字小的时候不用去改系统缩放
        {
            let (ctrl, wheel) = ctx.input(|i| {
                (
                    i.modifiers.command || i.modifiers.ctrl,
                    i.smooth_scroll_delta.y,
                )
            });
            if ctrl && wheel.abs() > 0.5 {
                let step = if wheel > 0.0 { 0.05 } else { -0.05 };
                let next = (ctx.zoom_factor() + step).clamp(0.8, 1.5);
                ctx.set_zoom_factor(next);
            }
        }

        // 会话用量记账：内核只给当前会话的 get_stats，历史会话靠这条落盘
        if let Some(stats) = self.snap.control.stats {
            let key = self.active.clone().unwrap_or_default();
            let changed = self
                .stats_saved
                .as_ref()
                .map(|(saved_id, saved_tokens)| saved_id != &key || *saved_tokens != stats.total_tokens)
                .unwrap_or(true);
            if changed && !key.is_empty() {
                state::save_session_stat(
                    &self.session_dir,
                    &key,
                    state::SessionStat { tokens: stats.total_tokens, cost: stats.cost_total },
                );
                self.stats_saved = Some((key, stats.total_tokens));
            }
        }

        // Ctrl+E：导出当前会话为 Markdown（写盘交给后台线程）
        if ctx.input(|i| i.key_pressed(egui::Key::E) && (i.modifiers.command || i.modifiers.ctrl)) {
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let path = self.session_dir.join("exports").join(format!("session-{stamp}.md"));
            self.background
                .request(bg::Job::Export { path, text: self.snap.to_markdown() });
        }
        // 命令面板的动作（会话切换 / 面板切换 / 动作）
        let palette_action: Option<String> = ctx
            .data(|d| d.get_temp(controls::palette_action_id()));
        if let Some(action) = palette_action {
            ctx.data_mut(|d| d.insert_temp(controls::palette_action_id(), Option::<String>::None));
            if let Some(id) = action.strip_prefix("session:") {
                self.switch_to(id.to_string());
            } else if let Some(index) = action.strip_prefix("rail:").and_then(|v| v.parse::<usize>().ok()) {
                self.rail_active = index;
                ctx.data_mut(|d| d.insert_temp(egui::Id::new("rpiforge-right-panel"), 0u8));
            } else {
                match action.as_str() {
                    "new" => self.new_session(),
                    "compact" => {
                        if let Some(handle) = &self.handle {
                            handle.compact();
                        }
                    }
                    "export" => {
                        // 与 Ctrl+E 同一条路径（设置菜单也走这里）
                        let stamp = std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|d| d.as_secs())
                            .unwrap_or(0);
                        let path = self.session_dir.join("exports").join(format!("session-{stamp}.md"));
                        self.background.request(bg::Job::Export { path, text: self.snap.to_markdown() });
                    }
                    "cancel_queue" => {
                        if let Some(handle) = &self.handle {
                            handle.cancel_queued(None);
                        }
                        if let Some(shared) = &self.shared {
                            if let Ok(mut guard) = shared.lock() {
                                guard.control.notify(crate::i18n::t("已取消排队"));
                            }
                        }
                    }
                    "execute_plan" => {
                        if let Some(handle) = &self.handle {
                            handle.set_plan_mode(false);
                            handle.prompt(crate::i18n::t("执行上面的计划"));
                        }
                        if let Some(shared) = &self.shared {
                            if let Ok(mut guard) = shared.lock() {
                                guard.control.plan_pending = false;
                            }
                        }
                    }
                    "lang" => {
                        // 循环切换：系统 → 中文 → English → 系统
                        let current = self.snap.control.lang.clone();
                        let (next, lang) = match current.as_str() {
                            "zh" => ("en", i18n::Lang::En),
                            "en" => ("system", i18n::system_lang()),
                            _ => ("zh", i18n::Lang::Zh),
                        };
                        i18n::set(lang);
                        state::save_ui_lang(&self.session_dir, next);
                        if let Some(shared) = &self.shared {
                            if let Ok(mut guard) = shared.lock() {
                                guard.control.lang = next.to_string();
                                guard.control.notify(crate::i18n::fill(
                                    crate::i18n::t("界面语言：{code}"),
                                    &[("code", next.to_string())],
                                ));
                            }
                        }
                        self.view = transcript::View::default();
                    }
                    "settings" => settings::open(ui, "general"),
                    "help" => settings::open(ui, "help"),
                    "theme" => {
                        self.mode = match self.mode {
                            rpiforge_theme::Mode::Light => rpiforge_theme::Mode::Dark,
                            rpiforge_theme::Mode::Dark => rpiforge_theme::Mode::Light,
                        };
                        self.view = transcript::View::default();
                    }
                    _ => {}
                }
            }
        }
        if let Some(id) = outcome.switch {
            self.switch_to(id);
        }
        // 点了标签：停放的那套直接换回来（内核一直在跑，不重启）
        if let Some(id) = outcome.tab {
            self.switch_to(id);
        }
        // 标签上的 ×：关掉那个标签（内核句柄一丢，内核线程 select 收到 None 后退出）
        if let Some(id) = outcome.tab_close {
            if self.cold_tabs.iter().any(|cold| cold == &id) {
                // 只是标签栏里的占位（内核还没起）：移掉就行
                self.cold_tabs.retain(|cold| cold != &id);
                self.save_tabs();
            } else {
            match self.parked.iter().position(|tab| tab.id == id) {
                Some(index) => {
                    let tab = self.parked.remove(index);
                    if let Some(handle) = &tab.handle {
                        handle.shutdown();
                    }
                    self.save_tabs();
                }
                None => {
                    // 关的是当前标签：结束它的内核，再切到最近一个停放标签；没有就新起一个
                    if let Some(handle) = &self.handle {
                        handle.shutdown();
                    }
                    self.shared = None;
                    self.handle = None;
                    self.active = None;
                    self.draft.clear();
                    self.snap = state::Snapshot::idle(&self.session_dir);
                    self.view = transcript::View::default();
                    if !self.parked.is_empty() {
                        self.activate(0);
                    } else if self.live {
                        self.start_tab(None);
                    }
                }
            }
            }
        }
        if outcome.new_session {
            self.new_session();
        }
        if let Some(index) = outcome.rail {
            self.rail_active = index;
        }
        // 侧栏底部四颗：插件 / Agents 面板、设置菜单、帮助卡
        if let Some(index) = outcome.open_panel {
            self.rail_active = index;
            ctx.data_mut(|d| d.insert_temp(egui::Id::new("rpiforge-right-panel"), 0u8));
        }
        if outcome.open_palette {
            ctx.data_mut(|d| d.insert_temp(egui::Id::new("rpiforge-palette-open"), true));
        }
        if outcome.toggle_help {
            // Web 的帮助按钮打开 HelpModal；原生把这份内容放在设置弹窗的 Help 分区
            settings::open(ui, "help");
        }
        // 改名/删除都要有回执：静悄悄成功也是「没反馈」
        if outcome.theme_toggle {
            self.mode = match self.mode {
                rpiforge_theme::Mode::Light => rpiforge_theme::Mode::Dark,
                rpiforge_theme::Mode::Dark => rpiforge_theme::Mode::Light,
            };
            // 排版缓存里烤进了颜色，换主题必须让它失效
            self.view = transcript::View::default();
        }
        if let Some((id, title)) = outcome.rename {
            let saved = crate::sessions::save_title(&self.session_dir, &id, &title).is_ok();
            if let Some(shared) = &self.shared {
                if let Ok(mut guard) = shared.lock() {
                    guard.control.notify(
                        if saved { crate::itext!("已重命名为「{title}」") } else { "重命名失败".to_string() },
                        );
                }
            }
            let _ = saved;
        }
        if let Some(file) = outcome.delete {
            let removed = std::fs::remove_file(&file).is_ok();
            if let Some(shared) = &self.shared {
                if let Ok(mut guard) = shared.lock() {
                    guard.control.notify(
                        if removed { "已删除该会话".to_string() } else { "删除失败（文件被占用？）".to_string() },
                        );
                }
            }
            if removed {
                self.active = None;
            }
        }
        if outcome.abort {
            if let Some(handle) = &self.handle {
                handle.abort();
            }
        }

        self.frames += 1;

        if self.bench_frames > 0 {
            // 前几帧要建字体 atlas 与排版缓存，不计入统计
            if self.frames > 5 {
                self.samples.push(draw_ms);
            }
            if self.frames as usize >= self.bench_frames {
                self.report_bench();
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                return;
            }
            ctx.request_repaint();
            return;
        }

        let Some(path) = self.shot.clone() else { return };
        let waited = self.wait_events == 0
            || self.snap.events >= self.wait_events
            || self.started.elapsed() > Duration::from_secs(25);
        // 静帧：内容指纹连续 5 帧不变才抓。抓图前的那一帧如果还在变（流式增量、提示条过期、
        // 控制面回读），金图就会随机漂——Web 侧抓图同一个坑，两边都按静帧来。
        let key = (
            self.snap.revision,
            self.snap.events,
            self.snap.control.beeps,
            self.snap.control.queue.len(),
            self.snap.control.notice.is_some(),
        );
        if self.quiet_key == Some(key) {
            self.quiet_frames += 1;
        } else {
            self.quiet_frames = 0;
            self.quiet_key = Some(key);
        }
        if !self.shot_requested && self.frames >= 6 && waited && self.quiet_frames >= 5 {
            self.shot_requested = true;
            let done = self.done.clone();
            ctx.request_screenshot(move |image| {
                match shot::write_png_b64(&path, &image) {
                    Ok((w, h, bytes)) => println!("shot {}x{} {} bytes → {}", w, h, bytes, path.with_extension("png.b64").display()),
                    Err(e) => eprintln!("shot 失败: {e}"),
                }
                done.store(true, Ordering::SeqCst);
            });
        }
        // 截图回调不触发重绘：自己要一下，否则等不到结果。
        // 等事件期间用定时重绘，不要 request_repaint()——那会每帧狂转，几百帧就撞到帧数上限。
        if self.shot_requested {
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(Duration::from_millis(80));
        }
        if self.done.load(Ordering::SeqCst) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        } else if self.started.elapsed() > Duration::from_secs(60) {
            eprintln!("60 秒还没拿到截图（事件 {} 条），放弃", self.snap.events);
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        let _ = self.live;
    }
}

fn main() -> eframe::Result {
    let args = parse_args();
    // shot 模式默认不连内核：金图基线是「没有内核」的那一帧
    // bench 模式不需要内核（要的是一帧的渲染成本）
    let live = args.live || (args.shot.is_none() && args.bench == 0);
    let session_dir = args
        .session_dir
        .clone()
        .unwrap_or_else(|| PathBuf::from(".pi/native-session"));
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));

    // 内核路径自检：打包后从任意目录跑一次就知道会不会找到内核（不开窗口）
    if args.where_kernel {
        let kernel = args.kernel.clone().unwrap_or_else(default_kernel);
        let exists = kernel.is_file();
        println!("内核 {}（{}）", kernel.display(), if exists { "存在" } else { "缺失" });
        if !exists {
            std::process::exit(3);
        }
        return Ok(());
    }

    if args.list_sessions {
        let rows = sessions::discover(&session_dir);
        println!("会话目录 {}：{} 个", session_dir.display(), rows.len());
        for row in rows.iter().take(20) {
            println!("  {:<46} {:>3} 条  {}", row.id, row.turns, row.title);
        }
        return Ok(());
    }

    // 离线重放：不需要窗口，也不需要内核——纯粹读壳侧日志
    if let Some(path) = &args.replay {
        let messages = journal::replay_messages(path);
        let (user, assistant, tool) = journal::role_counts(&messages);
        println!("重放 {}：{} 条（你 {} / Pi {} / 工具 {}）", path.display(), messages.len(), user, assistant, tool);
        for message in messages.iter().take(10) {
            let head: String = message.text.chars().take(60).collect();
            let calls: String = message
                .calls
                .iter()
                .map(|call| match &call.result {
                    Some(result) => {
                        let head: String = result.chars().take(40).collect();
                        crate::itext!(" [调用 {} {} → {}]", call.name, call.args, head)
                    }
                    None => crate::itext!(" [调用 {} {}]", call.name, call.args),
                })
                .collect();
            println!("  [{}] {head}{calls}", message.role.label());
        }
        return Ok(());
    }
    // 多 agent 冒烟：真起 worktree + 真起内核子进程，等它进终态（CC 里不需要窗口）
    if args.fleet_smoke {
        let kernel = args.kernel.clone().unwrap_or_else(default_kernel);
        if !kernel.is_file() {
            eprintln!("找不到内核二进制 {}（先构建 core/pi-rust）", kernel.display());
            std::process::exit(2);
        }
        let fleet = fleet::Fleet::new(kernel.clone(), session_dir.join("fleet-sessions"), cwd.clone());
        let prompt = args
            .prompt
            .clone()
            .unwrap_or_else(|| "用一句话证明你在工作".to_string());
        println!("fleet 冒烟：内核 {} / 项目 {}", kernel.display(), cwd.display());
        let id = fleet.spawn(prompt);
        let deadline = Instant::now() + Duration::from_secs(90);
        loop {
            let workers = fleet.snapshot();
            if let Some(worker) = workers.iter().find(|worker| worker.id == id) {
                if worker.status.is_terminal() {
                    println!("worker {} → {}（{}）", worker.id, worker.status.label(), worker.detail);
                    let text: String = worker.text.chars().take(200).collect();
                    println!("输出：{text}");
                    if worker.status == fleet::Status::Done {
                        return Ok(());
                    }
                    std::process::exit(1);
                }
            }
            if Instant::now() > deadline {
                eprintln!("fleet 冒烟超时：worker 没有进终态");
                std::process::exit(1);
            }
            std::thread::sleep(Duration::from_millis(300));
        }
    }
    if args.selftest {
        if let Err(error) = selftest::run() {
            eprintln!("selftest 失败：{error}");
            std::process::exit(1);
        }
        return Ok(());
    }
    if args.journal {
        println!("命令日志：{}", journal::summarize(&session_dir));
        return Ok(());
    }

    // 联调入口：列 MCP 工具（stdio / streamable HTTP 两种传输都走这条）
    if args.mcp_tools {
        match mcp::list_tools(&session_dir) {
            Ok(text) => println!("{text}"),
            Err(error) => eprintln!("列工具失败：{error}"),
        }
        return Ok(());
    }

    // 联调入口：浏览器多页面 smoke
    if let Some(url) = args.browser_smoke.clone() {
        let result = browser_cdp::navigate(&url)
            .and_then(|first| {
                println!("{first}");
                browser_cdp::new_page(&url)
            })
            .and_then(|second| {
                println!("{second}");
                browser_cdp::list_pages()
            })
            .and_then(|pages| {
                println!("{pages}");
                browser_cdp::use_page(0)
            })
            .and_then(|switched| {
                println!("{switched}");
                browser_cdp::evaluate("document.title")
            });
        match result {
            Ok(title) => println!("title: {title}"),
            Err(error) => eprintln!("失败：{error}"),
        }
        browser_cdp::shutdown();
        return Ok(());
    }

    // 联调入口：headless 浏览器（CDP）。两者都给时先打开再执行
    if let Some(expression) = args.browser_eval.clone() {
        let url = args
            .browser_nav
            .clone()
            .unwrap_or_else(|| "about:blank".to_string());
        let result = if url == "about:blank" {
            browser_cdp::evaluate(&expression)
        } else {
            browser_cdp::navigate(&url).and_then(|_| browser_cdp::evaluate(&expression))
        };
        match result {
            Ok(text) => println!("{text}"),
            Err(error) => eprintln!("执行失败：{error}"),
        }
        browser_cdp::shutdown();
        return Ok(());
    }
    if let Some(url) = args.browser_nav.clone() {
        match browser_cdp::navigate(&url) {
            Ok(text) => println!("{text}"),
            Err(error) => eprintln!("打开失败：{error}"),
        }
        browser_cdp::shutdown();
        return Ok(());
    }

    // 联调入口：读页面（browser_read 的同一实现）
    if let Some(url) = args.read.clone() {
        match browser::fetch_text(&url) {
            Ok(text) => println!("{text}"),
            Err(error) => eprintln!("读取失败：{error}"),
        }
        return Ok(());
    }

    // 联调入口：测 provider 连通性（真连一次 <baseUrl>/models）
    if let Some(id) = args.probe.clone() {
        match envprobe::probe(&id) {
            Ok(text) => println!("{id}: {text}"),
            Err(error) => eprintln!("{id}: 不可达：{error}"),
        }
        return Ok(());
    }

    // 联调入口：真发一次辅助模型请求（成功打印标题，失败照实打印原因）
    if let Some(text) = args.aux_title.clone() {
        let config = state::load_ui_aux(&session_dir);
        if !config.ready() {
            eprintln!("还没配辅助模型：设置 → Aux 里选一个模型");
            return Ok(());
        }
        let Some((base, key)) = envprobe::provider_auth(&config.provider) else {
            eprintln!("{} 不在 models.json 的 provider 表里", config.provider);
            return Ok(());
        };
        match auxmodel::fetch_title(&base, &key, &config.model_id, &text) {
            Ok(title) => println!("{title}"),
            Err(error) => eprintln!("辅助模型失败：{error}"),
        }
        return Ok(());
    }

    let shared = state::UiState::shared(session_dir.clone());
    // 场景与 provider 表：私密闸门要用真实 provider 表，启动就装进状态（只读，不写内核配置）
    if let Ok(mut guard) = shared.lock() {
        guard.control.providers = std::sync::Arc::new(envprobe::providers());
        guard.control.scene_private = state::load_ui_scene(&session_dir);
        guard.control.auto = state::load_ui_auto(&session_dir);
        guard.control.aux = state::load_ui_aux(&session_dir);
        guard.control.enter_queue = state::load_ui_enter_queue(&session_dir);
        guard.control.show_thinking = state::load_ui_show_thinking(&session_dir);
    }
    // 界面语言：system 走环境变量，其余按 ui.json
    match state::load_ui_lang(&session_dir).as_str() {
        "zh" => i18n::set(i18n::Lang::Zh),
        "en" => i18n::set(i18n::Lang::En),
        _ => i18n::set(i18n::system_lang()),
    }
    if let Ok(mut guard) = shared.lock() {
        guard.control.lang = state::load_ui_lang(&session_dir);
    }
    if args.stress > 0 {
        // 性能测量：合成 N 条消息（每 7 条插一个代码块，覆盖代码渲染路径）
        if let Ok(mut guard) = shared.lock() {
            let mut messages = Vec::with_capacity(args.stress);
            for i in 0..args.stress {
                let text = if i % 7 == 3 {
                    format!(
                        "第 {i} 条：看这段代码\n```rust\nfn main() {{ println!(\"{i}\"); }}\n```\n结束"
                    )
                } else {
                    format!("第 {i} 条消息：这是一段用于压测的模拟正文，长度接近真实回复，用来把排版与裁剪的压力压出来。")
                };
                messages.push(state::Message {
                    role: if i % 2 == 0 { state::Role::User } else { state::Role::Assistant },
                    text,
                    thinking: String::new(),
                    calls: Vec::new(),
                });
            }
            guard.messages = std::sync::Arc::new(messages);
            guard.engine = state::Engine::Ready { model: "bench".into() };
            guard.revision += 1;
        }
    }
    let mut handle = None;
    // 切换会话要用内核路径重启运行时，所以在 move 之前先留一份
    let kernel_path: Option<PathBuf> =
        if live { Some(args.kernel.clone().unwrap_or_else(default_kernel)) } else { None };
    let kernel_for_app = kernel_path.clone();
    let cwd_for_app = cwd.clone();
    let model_for_app = args.model.clone();
    let session_dir_for_app = session_dir.clone();
    if live {
        let kernel = kernel_path.clone().expect("live 模式下必有内核路径");
        println!("内核：{}（会话目录 {}）", kernel.display(), session_dir.display());
        handle = Some(runtime::start(
            runtime::RuntimeConfig {
                kernel,
                session_dir: session_dir.clone(),
                cwd: cwd.clone(),
                model: args.model.clone(),
                resume: None,
            },
            shared.clone(),
        ));
    } else {
        println!("shot 模式：不启动内核（画面即金图基线）");
    }
    // 通道无界，先发出去也没问题：接收端在内核线程里等
    if let (Some(handle), Some(text)) = (&handle, &args.prompt) {
        println!("自动 prompt：{text}");
        handle.prompt(text.clone());
    }

    let snapshot = shared.lock().map(|g| g.snapshot()).unwrap_or_else(|_| state::Snapshot::idle(&session_dir));
    let wait_events = args.wait_events;
    let mode = args.mode;
    let shot = args.shot.clone();

    let mut viewport = egui::ViewportBuilder::default()
        // 物理像素 = CSS 像素 × 2：与 Web 侧 dpr=2 同一套换算
        .with_inner_size([shell::VIEWPORT[0] * 2.0, shell::VIEWPORT[1] * 2.0])
        .with_position([0.0, 0.0])
        .with_decorations(false)
        .with_resizable(false)
        .with_title("RPiForge");
    // 窗口/任务栏图标：与界面里的 logo 同一张（来自 RPiForge.ico）
    if let Some(icon) = crate::assets::icon_data() {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions { viewport, ..Default::default() };

    let shared_for_app = if live { Some(shared) } else { None };
    let section_for_app = args.settings.clone();
    // 上次开过的标签：放回标签栏，点开时才起内核（启动不一次拉起 N 个进程）
    let cold_tabs_for_app: Vec<String> = if live { state::load_ui_tabs(&session_dir) } else { Vec::new() };
    // 截图核对用：临时塞几个标签（正常运行时标签栏由打开过的会话填充）
    let tabs_for_app: Vec<(String, String)> = args
        .tabs
        .as_deref()
        .map(|list| {
            list.split(',')
                .filter(|id| !id.trim().is_empty())
                .map(|id| (id.trim().to_string(), crate::itext!("会话 {}", id.trim())))
                .collect()
        })
        .unwrap_or_default();
    eframe::run_native(
        "RPiForge",
        options,
        Box::new(move |cc| {
            let loaded = fonts::install(&cc.egui_ctx);
            println!("fonts: {}", if loaded.is_empty() { "（只用内置字体）".to_string() } else { loaded.join(" ") });
            let assets = assets::Assets::load(&cc.egui_ctx);
            println!("assets: logo={}", assets.logo.is_some());
            // 缩放跨启动保留（与右栏宽度同一个 ui.json）。shot 模式不套用：
            // 金图基线必须是 1.0 那一帧，本地偏好不能把门禁带偏
            if shot.is_none() {
                if let Some(zoom) = state::load_ui_zoom(&session_dir_for_app) {
                    cc.egui_ctx.set_zoom_factor(zoom);
                }
            }
            // 设置弹窗直接开到指定分区（与点导航同一套临时数据键）
            if let Some(section) = section_for_app.as_ref() {
                cc.egui_ctx.data_mut(|d| {
                    d.insert_temp(egui::Id::new("rpiforge-settings-open"), true);
                    d.insert_temp(egui::Id::new("rpiforge-settings-section"), section.clone());
                });
            }
            Ok(Box::new(App {
                assets,
                mode,
                shot,
                frames: 0,
                shot_requested: false,
                quiet_frames: 0,
                quiet_key: None,
                done: Arc::new(AtomicBool::new(false)),
                snap: snapshot,
                shared: shared_for_app,
                handle,
                wait_events,
                started: Instant::now(),
                live,
                draft: String::new(),
                drafts: std::collections::HashMap::new(),
                stats_saved: None,
                sessions: Vec::new(),
                filter: String::new(),
                rail_active: 1,
                active: None,
                kernel: kernel_for_app.clone(),
                cwd: cwd_for_app.clone(),
                model: model_for_app.clone(),
                session_dir: session_dir_for_app.clone(),
                view: transcript::View::default(),
                render: if args.baseline_render {
                    transcript::RenderOptions { cache: false, cull: false }
                } else {
                    transcript::RenderOptions::default()
                },
                samples: Vec::new(),
                background: bg::Background::start(),
                // 右栏宽度跨启动保留（壳侧偏好，写 session_dir/ui.json）
                right_width_saved: state::load_ui_prefs(&session_dir_for_app).unwrap_or(475.0),
                fleet: std::sync::Arc::new(fleet::Fleet::new(
                    kernel_for_app.clone().unwrap_or_else(|| PathBuf::from("rpi")),
                    session_dir_for_app.join("fleet-sessions"),
                    cwd_for_app.clone(),
                )),
                last_beep: 0,
                aux_tried: std::collections::HashSet::new(),
                parked: Vec::new(),
                debug_tabs: tabs_for_app.clone(),
                cold_tabs: cold_tabs_for_app.clone(),
                bench_frames: args.bench,
            }))
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn core_name() -> &'static str {
        if cfg!(windows) { "rpi.exe" } else { "rpi" }
    }

    #[test]
    fn 环境变量优先于同目录内核() {
        let path = resolve_kernel(Some("/x/rpi".into()), Some("/y/rpi".into()), None);
        assert_eq!(path, PathBuf::from("/x/rpi"));
    }

    #[test]
    fn 空白环境变量被忽略() {
        let path = resolve_kernel(Some(String::new()), None, None);
        assert_eq!(path, PathBuf::from("core/pi-rust/target/release").join(core_name()));
    }

    #[test]
    fn 与壳同目录的内核能被找到() {
        let dir = std::env::temp_dir().join(format!("rpiforge-kernel-probe-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join(if cfg!(windows) { "rpiforge-ui.exe" } else { "rpiforge-ui" });
        std::fs::write(dir.join(core_name()), b"").unwrap();
        assert_eq!(resolve_kernel(None, None, Some(exe.clone())), dir.join(core_name()));
        // 平放找不到时，再看一层 rpi/ 子目录（安装包常见的 layout）
        std::fs::remove_file(dir.join(core_name())).unwrap();
        std::fs::create_dir_all(dir.join("rpi")).unwrap();
        std::fs::write(dir.join("rpi").join(core_name()), b"").unwrap();
        assert_eq!(resolve_kernel(None, None, Some(exe)), dir.join("rpi").join(core_name()));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
