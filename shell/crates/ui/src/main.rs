//! rpiforge-ui：原生外壳。
//!
//! 两条用法：
//!   rpiforge-ui                                 开窗口（真机交互，后续阶段）
//!   rpiforge-ui --shot <path> --theme light      渲染一帧 → <path>.png.b64（金图门禁用）
//!
//! 截图模式的窗口是 2640×1760 物理像素 + pixels_per_point=2，等价于 Web 侧的
//! 1320×880 CSS 像素 @dpr2 —— 与 shell/ui/goldens/manifest.json 的视口契约同一套数字。

mod assets;
mod composer;
mod fonts;
mod icons;
mod rail;
mod svg;
mod transcript;
mod shell;
mod shot;
mod theme;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use rpiforge_theme::Mode;

struct Args {
    mode: Mode,
    shot: Option<PathBuf>,
}

fn parse_args() -> Args {
    let mut args = Args { mode: Mode::Light, shot: None };
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    while i < argv.len() {
        match argv[i].as_str() {
            "--theme" => {
                if let Some(v) = argv.get(i + 1) {
                    args.mode = Mode::from_str_opt(v).unwrap_or(Mode::Light);
                }
                i += 2;
            }
            "--shot" => {
                args.shot = argv.get(i + 1).map(PathBuf::from);
                i += 2;
            }
            other => {
                eprintln!("未知参数 {other}（支持 --theme light|dark、--shot <path>）");
                i += 1;
            }
        }
    }
    args
}

struct App {
    assets: assets::Assets,
    mode: Mode,
    shot: Option<PathBuf>,
    frames: u32,
    done: Arc<AtomicBool>,
}

impl App {
    fn new(args: Args, assets: assets::Assets) -> Self {
        Self { assets, mode: args.mode, shot: args.shot, frames: 0, done: Arc::new(AtomicBool::new(false)) }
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
        // 每帧钉一次：后端可能按系统缩放改它，而金图要求固定 2x。
        ctx.set_pixels_per_point(2.0);

        if self.frames == 0 {
            println!(
                "viewport: screen_rect={:?} pixels_per_point={} 目标={}x{}",
                ui.max_rect(),
                ctx.pixels_per_point(),
                shell::VIEWPORT[0],
                shell::VIEWPORT[1]
            );
        }

        shell::draw(ui, &theme::Theme::new(self.mode), &self.assets);
        self.frames += 1;

        if let Some(path) = self.shot.clone() {
            if self.frames == 6 {
                let done = self.done.clone();
                ctx.request_screenshot(move |image| {
                    match shot::write_png_b64(&path, &image) {
                        Ok((w, h, bytes)) => println!("shot {}x{} {} bytes → {}", w, h, bytes, path.with_extension("png.b64").display()),
                        Err(e) => eprintln!("shot 失败: {e}"),
                    }
                    done.store(true, Ordering::SeqCst);
                });
            }
            // 截图回调不触发重绘：自己要一下，否则等不到结果
            ctx.request_repaint();
            if self.done.load(Ordering::SeqCst) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            } else if self.frames > 600 {
                eprintln!("600 帧还没拿到截图，放弃");
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }
}

fn main() -> eframe::Result {
    let args = parse_args();
    let mut viewport = egui::ViewportBuilder::default()
        // 物理像素 = CSS 像素 × 2：与 Web 侧 dpr=2 同一套换算
        .with_inner_size([shell::VIEWPORT[0] * 2.0, shell::VIEWPORT[1] * 2.0])
        .with_position([0.0, 0.0])
        .with_decorations(false)
        .with_resizable(false)
        .with_title("RPiForge");
    // 窗口/任务栏图标：与界面里的 logo 同一张（来自 RPiForge.ico）
    if let Some(icon) = crate::assets::icon_data() {
        println!("icon: {}x{}", icon.width, icon.height);
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    eframe::run_native(
        "RPiForge",
        options,
        Box::new(move |cc| {
            let loaded = fonts::install(&cc.egui_ctx);
            println!("fonts: {}", if loaded.is_empty() { "（只用内置字体）".to_string() } else { loaded.join(" ") });
            let assets = assets::Assets::load(&cc.egui_ctx);
            println!("assets: logo={}", assets.logo.is_some());
            Ok(Box::new(App::new(args, assets)))
        }),
    )
}
