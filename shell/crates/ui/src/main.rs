//! rpiforge-ui：原生外壳。
//!
//! 用法：
//!   rpiforge-ui                                          开窗口并连内核（默认 live）
//!   rpiforge-ui --shot <path> --theme light               只渲染一帧，不连内核（金图基线用）
//!   rpiforge-ui --shot <path> --live --wait-events 3      连内核、等 3 条事件后截图
//!
//! 关键约定：**shot 模式默认不连内核**。金图基线就是在没有内核的情况下抓的，
//! 一旦 shot 顺手起了内核，画面会随引擎状态漂，门禁就不再是「同一帧」的对比。

mod assets;
mod composer;
mod fonts;
mod icons;
mod rail;
mod runtime;
mod shell;
mod shot;
mod state;
mod svg;
mod theme;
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
    for key in ["PI_RPI_BINARY", "RPI_BINARY_PATH"] {
        if let Ok(value) = std::env::var(key) {
            return PathBuf::from(value);
        }
    }
    let name = if cfg!(windows) { "rpi.exe" } else { "rpi" };
    PathBuf::from("core/pi-rust/target/release").join(name)
}

struct App {
    assets: assets::Assets,
    mode: Mode,
    shot: Option<PathBuf>,
    frames: u32,
    shot_requested: bool,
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

        // 事件线程写、这里读：每帧拷一份快照，绘制不持锁
        if let Some(shared) = &self.shared {
            if let Ok(guard) = shared.lock() {
                self.snap = guard.snapshot();
            }
            ctx.request_repaint_after(Duration::from_millis(120));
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

        let send = shell::draw(ui, &theme::Theme::new(self.mode), &self.assets, &self.snap, &mut self.draft);
        if let Some(text) = send {
            // 乐观上屏：用户消息立刻进转录，不等内核回来
            if let Some(shared) = &self.shared {
                if let Ok(mut guard) = shared.lock() {
                    guard.messages.push(state::Message { role: state::Role::User, text: text.clone() });
                    guard.prompt_error = None;
                }
            }
            if let Some(handle) = &self.handle {
                let _ = handle.prompt_tx.send(text);
            }
        }
        self.frames += 1;

        let Some(path) = self.shot.clone() else { return };
        let waited = self.wait_events == 0
            || self.snap.events >= self.wait_events
            || self.started.elapsed() > Duration::from_secs(25);
        if !self.shot_requested && self.frames >= 6 && waited {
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
    let live = args.live || args.shot.is_none();
    let session_dir = args
        .session_dir
        .clone()
        .unwrap_or_else(|| PathBuf::from(".pi/native-session"));
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));

    let shared = state::UiState::shared(session_dir.clone());
    let mut handle = None;
    if live {
        let kernel = args.kernel.clone().unwrap_or_else(default_kernel);
        println!("内核：{}（会话目录 {}）", kernel.display(), session_dir.display());
        handle = Some(runtime::start(
            runtime::RuntimeConfig {
                kernel,
                session_dir: session_dir.clone(),
                cwd,
                model: args.model.clone(),
            },
            shared.clone(),
        ));
    } else {
        println!("shot 模式：不启动内核（画面即金图基线）");
    }
    // 通道无界，先发出去也没问题：接收端在内核线程里等
    if let (Some(handle), Some(text)) = (&handle, &args.prompt) {
        println!("自动 prompt：{text}");
        let _ = handle.prompt_tx.send(text.clone());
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
    eframe::run_native(
        "RPiForge",
        options,
        Box::new(move |cc| {
            let loaded = fonts::install(&cc.egui_ctx);
            println!("fonts: {}", if loaded.is_empty() { "（只用内置字体）".to_string() } else { loaded.join(" ") });
            let assets = assets::Assets::load(&cc.egui_ctx);
            println!("assets: logo={}", assets.logo.is_some());
            Ok(Box::new(App {
                assets,
                mode,
                shot,
                frames: 0,
                shot_requested: false,
                done: Arc::new(AtomicBool::new(false)),
                snap: snapshot,
                shared: shared_for_app,
                handle,
                wait_events,
                started: Instant::now(),
                live,
                draft: String::new(),
            }))
        }),
    )
}
