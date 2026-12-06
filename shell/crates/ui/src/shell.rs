//! 壳首屏：标题栏 / 会话侧栏 / 标签栏 / 空会话画布 + Composer / 右侧面板。
//!
//! 所有几何数字来自金图抓取时的 DOM 快照（scripts/golden/capture.mjs --dom 1 ，
//! 产物 build/golden/actual/dom-shell-light.json）。改布局之前先重新抓一次，
//! 不要凭记忆调像素。
//!
//! 还没做的部分（金图会直接指出来）：标题栏图标、侧栏 workspace 切换器的内部结构、
//! 右侧图标栏的图标、Composer 的工具栏按钮、加粗字重（egui 需要单独装 bold 字体）。

use eframe::egui::{self, pos2, vec2, Align2, Color32, FontFamily, FontId, Rect};

use crate::theme::{self, Theme};

/// 视口契约：CSS 像素。金图按 1320×880@2x 比对，这里必须一致。
pub const VIEWPORT: [f32; 2] = [1320.0, 880.0];

/// 窗口此刻的实际尺寸（css px），每帧开头由 main 写入。
/// 设计稿 1320×880 只是基线：多出来的宽度给画布（右栏贴右边缘），
/// 多出来的高度给转录区（状态行 / 输入卡 / 工具条那一排贴下边缘）。
static VP_W: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
static VP_H: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

pub fn set_viewport(w: f32, h: f32) {
    VP_W.store(w.to_bits(), std::sync::atomic::Ordering::Relaxed);
    VP_H.store(h.to_bits(), std::sync::atomic::Ordering::Relaxed);
}

pub fn viewport() -> (f32, f32) {
    let w = f32::from_bits(VP_W.load(std::sync::atomic::Ordering::Relaxed));
    let h = f32::from_bits(VP_H.load(std::sync::atomic::Ordering::Relaxed));
    if w <= 0.0 || h <= 0.0 {
        (VIEWPORT[0], VIEWPORT[1])
    } else {
        (w, h)
    }
}

/// 底部那一排（状态行 / 输入卡 / 工具条）相对设计稿的竖直偏移
pub fn dy() -> f32 {
    viewport().1 - VIEWPORT[1]
}

const TITLEBAR_H: f32 = 36.0;
const SIDEBAR_W: f32 = 260.0;
const RIGHT_W: f32 = 475.0;
const RAIL_W: f32 = 44.0;
const TABS_H: f32 = 36.0;

/// DOM 里量到的、但设计令牌里没有的原色。留在这一处，方便以后往 globals.css 补令牌。
const RAW_TABS_BG: Color32 = Color32::from_rgb(0xf7, 0xf7, 0xf9);

/// 各层「表面」的底色。
///
/// 浅色下这些正好是令牌（bg / bg-elevated / bg-panel），但**深色不是同一组令牌**：
/// 用 capture --js 探针量到的深色实际值是
///   标题栏/侧栏/输入卡 = #1f232a = bg-elevated
///   标签栏/右面板     = #22262d = bg-subtle
///   body             = #14161a = bg
/// 直接写 bg / bg-panel 会让整屏偏暗（实测深色 ssim 只有 0.947）。
enum Surface {
    Titlebar,
    Sidebar,
    Tabs,
    Panel,
}

fn surface(t: &Theme, kind: Surface) -> Color32 {
    let p = t.palette;
    let dark = matches!(t.mode, rpiforge_theme::Mode::Dark);
    match (kind, dark) {
        (Surface::Titlebar, false) => theme::color(p.bg),
        (Surface::Titlebar, true) => theme::color(p.bg_elevated),
        (Surface::Sidebar, _) => theme::color(p.bg_elevated),
        (Surface::Tabs, false) => RAW_TABS_BG,
        (Surface::Tabs, true) => theme::color(p.bg_subtle),
        (Surface::Panel, false) => theme::color(p.bg_panel),
        (Surface::Panel, true) => theme::color(p.bg_subtle),
    }
}
const RAW_COLLAB_FG: Color32 = Color32::from_rgb(0x8b, 0x93, 0xa1);

pub(crate) fn text(
    painter: &egui::Painter,
    x: f32,
    y: f32,
    size: f32,
    color: Color32,
    s: &str,
) {
    painter.text(
        pos2(x, y),
        Align2::LEFT_TOP,
        s,
        FontId::new(size, FontFamily::Proportional),
        color,
    );
}

pub(crate) fn text_center(painter: &egui::Painter, cx: f32, y: f32, size: f32, color: Color32, s: &str) {
    painter.text(
        pos2(cx, y),
        Align2::CENTER_TOP,
        s,
        FontId::new(size, FontFamily::Proportional),
        color,
    );
}

pub(crate) fn bold_family() -> FontFamily {
    FontFamily::Name(std::sync::Arc::from(crate::fonts::BOLD_FAMILY))
}

/// fw>=600 用真粗体字族（egui 不会合成粗体）。
pub(crate) fn text_b(painter: &egui::Painter, x: f32, y: f32, size: f32, color: Color32, s: &str) {
    painter.text(pos2(x, y), Align2::LEFT_TOP, s, FontId::new(size, bold_family()), color);
}

fn text_center_b(painter: &egui::Painter, cx: f32, y: f32, size: f32, color: Color32, s: &str) {
    painter.text(pos2(cx, y), Align2::CENTER_TOP, s, FontId::new(size, bold_family()), color);
}

/// 柔光阴影的近似：用几层逐渐变淡、逐渐外扩的圆角矩形代替高斯模糊。
///
/// egui 没有 box-shadow：Shape::Rect 只有模糊宽度字段，且会连填充一起糊掉。
/// Web 侧的阴影都很淡（rgba 0.03~0.10，模糊 2~12px），三四层线性衰减已经看不出台阶，
/// 而且比真实模糊便宜得多。
pub(crate) fn soft_shadow(painter: &egui::Painter, rect: Rect, radius: f32, offset_y: f32, blur: f32, per_layer: u8) {
    const LAYERS: usize = 4;
    // alpha 是**每层**的：Web 的阴影都很淡（rgba 0.03~0.05），四层叠加约 4×per_layer/255。
    // 实测口径：卡片下方 web 只比背景暗 3~7 级，所以每层 2 就够；给大了会立刻过冲（踩过）。
    for i in (1..=LAYERS).rev() {
        let grow = blur * i as f32 / LAYERS as f32;
        painter.rect_filled(
            rect.expand(grow).translate(vec2(0.0, offset_y)),
            theme::corner(radius + grow),
            Color32::from_black_alpha(per_layer.max(1)),
        );
    }
}

fn fill(painter: &egui::Painter, r: Rect, c: Color32) {
    painter.rect_filled(r, 0.0, c);
}

/// 空会话画布的径向渐变：CSS 的 radial-gradient(ellipse at center, ...) 三档。
/// 值不在 Palette 里（它们是渐变停靠点，不是令牌），来源是 tokens::RAW 的 empty-canvas。
static CANVAS_MESH: std::sync::OnceLock<(egui::Mesh, egui::Mesh)> = std::sync::OnceLock::new();

/// 渐变做成 Mesh 缓存：原先每帧 24×16=384 个 rect_filled（= 384 次 tessellation），
/// 现在只建浅/深两份三角网格，之后每帧一次 mesh 绘制。
fn empty_canvas(painter: &egui::Painter, r: Rect, mode: rpiforge_theme::Mode) {
    let (light, dark) =
        CANVAS_MESH.get_or_init(|| (build_canvas_mesh(r, false), build_canvas_mesh(r, true)));
    let mesh = match mode {
        rpiforge_theme::Mode::Light => light,
        rpiforge_theme::Mode::Dark => dark,
    };
    painter.add(egui::Shape::mesh(mesh.clone()));
}

fn build_canvas_mesh(r: Rect, dark: bool) -> egui::Mesh {
    let (inner, mid, outer) = if dark {
        (
            Color32::from_rgb(0x1b, 0x20, 0x28),
            Color32::from_rgb(0x17, 0x1a, 0x20),
            Color32::from_rgb(0x14, 0x16, 0x1a),
        )
    } else {
        (
            Color32::from_rgb(0xff, 0xff, 0xff),
            Color32::from_rgb(0xf8, 0xfa, 0xfd),
            Color32::from_rgb(0xee, 0xf3, 0xfb),
        )
    };
    let mut mesh = egui::Mesh::default();
    const NX: usize = 24;
    const NY: usize = 16;
    let cw = r.width() / NX as f32;
    let ch = r.height() / NY as f32;
    for iy in 0..NY {
        for ix in 0..NX {
            let cx = r.left() + (ix as f32 + 0.5) * cw;
            let cy = r.top() + (iy as f32 + 0.5) * ch;
            let nx = (cx - r.center().x) / (r.width() * 0.5);
            let ny = (cy - r.center().y) / (r.height() * 0.5);
            let t = (nx * nx + ny * ny).sqrt().min(1.0);
            let c = if t < 0.55 {
                lerp_color(inner, mid, t / 0.55)
            } else {
                lerp_color(mid, outer, (t - 0.55) / 0.45)
            };
            let quad = Rect::from_min_size(
                pos2(r.left() + ix as f32 * cw, r.top() + iy as f32 * ch),
                vec2(cw + 0.5, ch + 0.5),
            );
            mesh.add_colored_rect(quad, c);
        }
    }
    mesh
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let f = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(f(a.r(), b.r()), f(a.g(), b.g()), f(a.b(), b.b()))
}

pub fn draw(
    ui: &mut egui::Ui,
    t: &Theme,
    assets: &crate::assets::Assets,
    snap: &crate::state::Snapshot,
    draft: &mut String,
    view: &mut crate::transcript::View,
    scroll: crate::transcript::ScrollInput,
    render: crate::transcript::RenderOptions,
    sessions: &[crate::sessions::SessionRow],
    active: Option<&str>,
    // 多标签：本进程打开过的会话 (id, 标题)。一次只活一个内核，切标签 = 重起内核 + --resume
    opened_tabs: &[(String, String)],
    filter: &mut String,
    rail_active: usize,
) -> ShellOutcome {
    let p = t.palette;
    let mut send: Option<String> = None;
    let mut new_session = false;
    let mut rail = None;
    let mut composer_abort = false;
    let mut queue: Option<String> = None;
    let mut cancel_queue = false;
    let mut cancel_entry: Option<String> = None;
    let mut queue_replace: Option<(String, String)> = None;
    let mut execute_plan = false;
    let mut switch: Option<String> = None;
    let mut delete: Option<std::path::PathBuf> = None;
    let mut rename: Option<(String, String)> = None;
    let mut theme_toggle = false;
    let mut open_panel: Option<usize> = None;
    let mut open_palette = false;
    let mut toggle_help = false;
    let mut tab_click: Option<String> = None;
    let mut tab_close: Option<String> = None;
    {
            let painter = ui.painter().clone();
            fill(&painter, ui.max_rect(), theme::color(p.bg));
            // 用视口契约，而不是 ui.max_rect()：窗口若被系统缩放改变，布局不能跟着漂。
            let (vp_w, vp_h) = viewport();
            let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(vp_w, vp_h));
            let ink_soft = theme::color(p.ink_soft);
            let ink = theme::color(p.ink);
            let faint = theme::color(p.ink_faint);
            let line = theme::color(p.line);
            let soft_line = theme::color(p.border_subtle);
            let dark = matches!(t.mode, rpiforge_theme::Mode::Dark);

            // ---- 标题栏 1320×36 ----
            let titlebar = Rect::from_min_size(screen.min, vec2(vp_w, TITLEBAR_H));
            fill(&painter, titlebar, surface(t, Surface::Titlebar));
            painter.line_segment(
                [pos2(0.0, TITLEBAR_H - 0.5), pos2(vp_w, TITLEBAR_H - 0.5)],
                // DOM: border-b oklab(0 0 0 / 0.06) —— 中性 6% 黑，不是 border-subtle
                egui::Stroke::new(1.0, Color32::from_black_alpha(15)),
            );
            // 图标 22×22 @(20,7)：与 Web 同一个位图（上游 logo.svg 内嵌的 PNG，见 assets.rs）
            let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            if let Some(logo) = &assets.logo {
                painter.image(
                    logo.id(),
                    Rect::from_min_size(pos2(20.0, 7.0), vec2(22.0, 22.0)),
                    uv,
                    Color32::WHITE,
                );
            }
            text_b(&painter, 50.0, 9.0, 12.0, ink_soft, "PiForge");

            // ---- 标题栏拖动 + 窗口按钮 ----
            // 无边框窗口（decorations=false）必须自己给拖动区，否则窗口根本挪不动。
            // 右侧两个按钮只在鼠标进标题栏时出现，所以金图基线（无指针）不变。
            let drag_zone = Rect::from_min_size(pos2(0.0, 0.0), vec2(vp_w - 96.0, TITLEBAR_H));
            let drag = ui.interact(drag_zone, egui::Id::new("rpiforge-titlebar-drag"), egui::Sense::click_and_drag());
            let close_rect = Rect::from_min_size(pos2(vp_w - 36.0, 4.0), vec2(28.0, 28.0));
            let min_rect = Rect::from_min_size(pos2(vp_w - 68.0, 4.0), vec2(28.0, 28.0));
            // 最大化 / 还原（Web 由系统标题栏提供；原生是无边框窗口，得自己画）
            let max_rect = Rect::from_min_size(pos2(vp_w - 100.0, 4.0), vec2(28.0, 28.0));
            if drag.drag_started() {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
            }
            let hover_titlebar = ui
                .input(|i| i.pointer.hover_pos())
                .map(|pos| pos.y < TITLEBAR_H)
                .unwrap_or(false);
            // 主题切换：只在鼠标进标题栏时出现（不污染金图基线那一帧）
            if hover_titlebar {
                let theme_btn = Rect::from_min_size(pos2(vp_w - 132.0, 4.0), vec2(28.0, 28.0));
                let resp = ui.interact(theme_btn, egui::Id::new("rpiforge-theme-btn"), egui::Sense::click());
                if resp.hovered() {
                    painter.rect_filled(theme_btn, theme::corner(6.0), theme::color(p.bg_hover));
                }
                // 月亮（当前浅色）/ 太阳（当前深色）
                let center = theme_btn.center();
                if dark {
                    painter.circle_filled(center, 4.0, ink_soft);
                    for step in 0..8 {
                        let angle = step as f32 * std::f32::consts::PI / 4.0;
                        let inner = pos2(center.x + angle.cos() * 6.5, center.y + angle.sin() * 6.5);
                        let outer = pos2(center.x + angle.cos() * 8.5, center.y + angle.sin() * 8.5);
                        painter.line_segment([inner, outer], egui::Stroke::new(1.1, ink_soft));
                    }
                } else {
                    painter.circle_filled(center, 5.0, ink_soft);
                    painter.circle_filled(pos2(center.x + 3.0, center.y - 2.0), 4.0, theme::color(p.bg_elevated));
                }
                if resp.clicked() {
                    theme_toggle = true;
                }
            }
            // 窗口按钮常显：Web 由系统标题栏提供，原生无边框窗口里藏起来会找不到
            {
                for (rect, id) in [
                    (max_rect, "rpiforge-win-max"),
                    (min_rect, "rpiforge-win-min"),
                    (close_rect, "rpiforge-win-close"),
                ] {
                    let resp = ui.interact(rect, egui::Id::new(id), egui::Sense::click());
                    if resp.hovered() {
                        painter.rect_filled(rect, theme::corner(6.0), theme::color(p.bg_hover));
                    }
                }
                let close = ui.interact(close_rect, egui::Id::new("rpiforge-win-close-draw"), egui::Sense::click());
                let min = ui.interact(min_rect, egui::Id::new("rpiforge-win-min-draw"), egui::Sense::click());
                painter.line_segment([pos2(close_rect.center().x - 5.0, close_rect.center().y - 5.0), pos2(close_rect.center().x + 5.0, close_rect.center().y + 5.0)], egui::Stroke::new(1.2, ink_soft));
                painter.line_segment([pos2(close_rect.center().x + 5.0, close_rect.center().y - 5.0), pos2(close_rect.center().x - 5.0, close_rect.center().y + 5.0)], egui::Stroke::new(1.2, ink_soft));
                painter.line_segment([pos2(min_rect.center().x - 5.0, min_rect.center().y + 3.0), pos2(min_rect.center().x + 5.0, min_rect.center().y + 3.0)], egui::Stroke::new(1.2, ink_soft));
                if close.clicked() {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                }
                if min.clicked() {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                }
                // 最大化 / 还原：当前是不是最大化以窗口自己的回读为准，不记本地布尔
                let maximized = ui.ctx().input(|i| i.viewport().maximized).unwrap_or(false);
                let max = ui.interact(max_rect, egui::Id::new("rpiforge-win-max-draw"), egui::Sense::click());
                if maximized {
                    let back = Rect::from_min_size(max_rect.center() - vec2(4.5, 4.5), vec2(7.0, 7.0));
                    let front = Rect::from_min_size(max_rect.center() - vec2(2.5, 2.5), vec2(7.0, 7.0));
                    painter.rect_stroke(back, theme::corner(1.5), egui::Stroke::new(1.1, ink_soft), egui::StrokeKind::Inside);
                    painter.rect_stroke(front, theme::corner(1.5), egui::Stroke::new(1.1, ink_soft), egui::StrokeKind::Inside);
                } else {
                    let frame = Rect::from_min_size(max_rect.center() - vec2(5.0, 5.0), vec2(10.0, 10.0));
                    painter.rect_stroke(frame, theme::corner(1.5), egui::Stroke::new(1.1, ink_soft), egui::StrokeKind::Inside);
                }
                if max.clicked() {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
                }
            }
            // 右上角 24×24 按钮（DOM: button 111,6 24x24 br6）+ 5×5 强调色小圆点
            // DOM 实测：这个 24×24 按钮 **没有背景**（bg=-），只有图标 + 5×5 强调色小圆点。
            // 之前给它填了 bg-hover，导致那一整格均值暗 8 级、逐格 Δ6%。（图标由 icons.rs 统一画）
            // 活动指示点：Web 那个 5×5 蓝点是「有活动」的信号，不该常亮——
            // 常亮时它跟旁边的图标叠在一起，看着像一颗脏点
            if snap.events > 0 || snap.running() {
                painter.circle_filled(pos2(130.5, 10.5), 2.5, theme::color(p.accent));
            }

            // ---- 左：会话侧栏 260×844 @y36 ----
            let body_top = TITLEBAR_H;
            let sidebar = Rect::from_min_size(pos2(0.0, body_top), vec2(SIDEBAR_W, vp_h - body_top));
            fill(&painter, sidebar, surface(t, Surface::Sidebar));
            painter.line_segment(
                [pos2(SIDEBAR_W - 0.5, body_top), pos2(SIDEBAR_W - 0.5, vp_h)],
                egui::Stroke::new(1.0, line),
            );
            // 新建会话按钮 (10,46) 199×36 r8：白底 + 1px 边 + 1px 阴影
            let nb = Rect::from_min_size(pos2(10.0, 46.0), vec2(199.0, 36.0));
            painter.rect_filled(nb, theme::corner(8.0), theme::color(p.bg_elevated));
            soft_shadow(&painter, nb, 8.0, 1.0, 2.0, 2);
            painter.rect_filled(nb, theme::corner(8.0), theme::color(p.bg_elevated));
            painter.rect_stroke(nb, theme::corner(8.0), egui::Stroke::new(1.0, line), egui::StrokeKind::Inside);
            // 按钮里的加号图标由 icons.rs 按真实 path 画（这里再画一遍就是双重绘制）
            text_b(&painter, 92.0, 56.0, 14.0, ink, crate::i18n::t("新建会话"));
            // Web 里这是 <button>：点了开新会话（空转录 + 新内核会话）
            if ui.interact(nb, egui::Id::new("sidebar-new-session"), egui::Sense::click()).clicked() {
                new_session = true;
            }
            // 折叠侧栏 / 放大镜 / 段标题右侧两个小图标 —— 全部由 icons.rs 按真实 svg path 画，
            // 这里只留输入框的占位文字（图标是图形，不该手搓近似）
            // 侧栏搜索：真实输入框（IME 由 egui 处理），空且未聚焦时画占位文字（与基线一致）
            let search_rect = Rect::from_min_size(pos2(38.0, 90.0), vec2(203.0, 30.0));
            let search = ui.put(
                search_rect,
                egui::TextEdit::singleline(filter)
                    .frame(egui::Frame::NONE)
                    .font(egui::FontId::new(12.5, egui::FontFamily::Proportional))
                    .text_color(ink)
                    .margin(egui::Margin::symmetric(0, 0)),
            );
            if filter.is_empty() && !search.has_focus() {
                text(&painter, 38.0, 98.0, 12.5, faint, crate::i18n::t("搜索项目和会话…"));
            }
            // 清除按钮：有内容才出现（空输入框时与基线一致）
            if !filter.is_empty() {
                let clear = Rect::from_min_size(pos2(224.0, 96.0), vec2(16.0, 16.0));
                if clear.contains(ui.input(|i| i.pointer.hover_pos()).unwrap_or(pos2(-9.0, -9.0))) {
                    painter.rect_filled(clear, theme::corner(8.0), theme::color(p.bg_hover));
                }
                painter.line_segment([clear.left_top() + vec2(5.0, 5.0), clear.right_bottom() - vec2(5.0, 5.0)], egui::Stroke::new(1.2, faint));
                painter.line_segment([pos2(clear.right() - 5.0, clear.top() + 5.0), pos2(clear.left() + 5.0, clear.bottom() - 5.0)], egui::Stroke::new(1.2, faint));
                if ui.interact(clear, egui::Id::new("sidebar-search-clear"), egui::Sense::click()).clicked() {
                    filter.clear();
                }
            }
            text_b(&painter, 12.0, 136.0, 11.0, faint, crate::i18n::t("项目"));
            if sessions.is_empty() {
                // 空侧栏提示框：DOM 量到 (8,168) 243×38
                let empty_proj = Rect::from_min_size(pos2(8.0, 168.0), vec2(243.0, 38.0));
                painter.rect_stroke(
                    empty_proj,
                    theme::corner(6.0),
                    egui::Stroke::new(1.0, soft_line),
                    egui::StrokeKind::Inside,
                );
                text_center(&painter, empty_proj.center().x, empty_proj.top() + 12.0, 12.0, faint, "添加文件夹，开始新的会话");
            } else {
                // 会话列表：行高 36，滚轮滚动（超出视口就裁掉），悬停行显示删除按钮
                // 底部 44px 是设置/帮助那一行图标，列表不能压上去（之前压到 870 有重叠）
                let list_rect = Rect::from_min_size(pos2(8.0, 166.0), vec2(243.0, vp_h - 166.0 - 44.0));
                let armed: Option<String> = ui
                    .ctx()
                    .data(|d| d.get_temp(egui::Id::new("rpiforge-delete-armed")));
                let scroll_key = egui::Id::new("rpiforge-session-scroll");
                let mut list_scroll = ui.ctx().data(|d| d.get_temp::<f32>(scroll_key)).unwrap_or(0.0);
                if ui.input(|i| i.pointer.hover_pos()).map(|pos| list_rect.contains(pos)).unwrap_or(false) {
                    let wheel = ui.input(|i| i.smooth_scroll_delta.y);
                    list_scroll = (list_scroll - wheel).max(0.0);
                }
                let row_h = 36.0;
                // 分组：项目 → 空会话 → 测试会话（sessions::group）。空/测试默认折叠，
                // 折叠状态记在 egui 临时数据里：显式折叠存 "标题"，显式展开存 "!标题"。
                let collapsed_state: Vec<String> = ui
                    .ctx()
                    .data(|d| d.get_temp(egui::Id::new("rpiforge-collapsed")))
                    .unwrap_or_default();
                let groups = crate::sessions::group(sessions.to_vec());
                let mut headers: Vec<(f32, String, bool, bool)> = Vec::new();
                let mut laid_out: Vec<(f32, crate::sessions::SessionRow)> = Vec::new();
                let mut cursor = 166.0;
                for group in &groups {
                    let is_collapsed = if collapsed_state.iter().any(|t| t == &group.title) {
                        true
                    } else if collapsed_state.iter().any(|t| t == &format!("!{}", group.title)) {
                        false
                    } else {
                        group.collapsed_by_default
                    };
                    // 当前会话在哪个项目组里，这个组就要看得出来
                    let holds_active = active
                        .map(|id| group.rows.iter().any(|row| row.id == id))
                        .unwrap_or(false);
                    headers.push((cursor, group.title.clone(), is_collapsed, holds_active));
                    cursor += 24.0;
                    if !is_collapsed {
                        for row in &group.rows {
                            laid_out.push((cursor, row.clone()));
                            cursor += row_h;
                        }
                    }
                }
                let clipped = painter.with_clip_rect(list_rect);
                // 画分组头（可点折叠）
                for (top, title, is_collapsed, holds_active) in &headers {
                    let y = top - list_scroll;
                    if y + 24.0 < list_rect.top() || y > list_rect.bottom() {
                        continue;
                    }
                    let head = Rect::from_min_size(pos2(12.0, y), vec2(232.0, 20.0));
                    let resp = ui.interact(head, egui::Id::new(("group", title.as_str())), egui::Sense::click());
                    if resp.hovered() {
                        clipped.rect_filled(head, theme::corner(4.0), theme::color(p.bg_hover));
                    }
                    let title_color = if *holds_active { theme::color(p.accent_strong) } else { faint };
                    if *holds_active {
                        clipped.circle_filled(pos2(14.0, y + 10.0), 2.0, theme::color(p.accent));
                        text_b(&clipped, 22.0, y + 3.0, 10.5, title_color, title);
                    } else {
                        text_b(&clipped, 14.0, y + 3.0, 10.5, title_color, title);
                    }
                    let arrow_x = 224.0;
                    let arrow = if *is_collapsed { "›" } else { "⌄" };
                    text(&clipped, arrow_x, y + 1.0, 11.0, faint, arrow);
                    if resp.clicked() {
                        let mut state = collapsed_state.clone();
                        if *is_collapsed {
                            state.retain(|t| t != title && t != &format!("!{title}"));
                            state.push(format!("!{title}"));
                        } else {
                            state.retain(|t| t != title && t != &format!("!{title}"));
                            state.push(title.clone());
                        }
                        ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new("rpiforge-collapsed"), state));
                    }
                }
                // 键盘导航：↑/↓ 移动光标（不切换内核，切内核要重启进程），Enter 才打开
                let cursor_key = egui::Id::new("rpiforge-session-cursor");
                let mut nav_cursor: Option<usize> = ui.ctx().data(|d| d.get_temp(cursor_key));
                if !laid_out.is_empty() {
                    let focus_free = ui.ctx().memory(|m| m.focused().is_none());
                    if focus_free && ui.input(|i| i.key_pressed(egui::Key::ArrowDown)) {
                        nav_cursor = Some(match nav_cursor {
                            Some(index) => (index + 1).min(laid_out.len() - 1),
                            None => 0,
                        });
                    }
                    if focus_free && ui.input(|i| i.key_pressed(egui::Key::ArrowUp)) {
                        nav_cursor = Some(match nav_cursor {
                            Some(index) => index.saturating_sub(1),
                            None => 0,
                        });
                    }
                    if focus_free && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        if let Some(index) = nav_cursor {
                            if let Some((_, row)) = laid_out.get(index) {
                                if active != Some(row.id.as_str()) {
                                    switch = Some(row.id.clone());
                                }
                            }
                        }
                    }
                    ui.ctx().data_mut(|d| d.insert_temp(cursor_key, nav_cursor));
                }
                let content_h = (cursor - 166.0).max(0.0);
                let max_scroll = (content_h - list_rect.height()).max(0.0);
                list_scroll = list_scroll.min(max_scroll);
                for (row_top, row) in laid_out.iter() {
                    let row_y = *row_top - list_scroll;
                    let rect = Rect::from_min_size(pos2(8.0, row_y), vec2(243.0, 34.0));
                    if rect.bottom() < list_rect.top() {
                        continue;
                    }
                    if rect.top() > list_rect.bottom() {
                        break;
                    }
                    let row = row;
                    let resp = ui.interact(rect, egui::Id::new(("session", row.id.as_str())), egui::Sense::click());
                    // 键盘光标：细边框，跟选中态（整块底色）区分开
                    if nav_cursor == Some(laid_out.iter().position(|(_, r)| r.id == row.id).unwrap_or(usize::MAX)) {
                        clipped.rect_stroke(rect, theme::corner(6.0), egui::Stroke::new(1.0, theme::color(p.accent)), egui::StrokeKind::Inside);
                    }
                    if active == Some(row.id.as_str()) {
                        clipped.rect_filled(rect, theme::corner(6.0), theme::color(p.bg_selected));
                    } else if resp.hovered() {
                        clipped.rect_filled(rect, theme::corner(6.0), theme::color(p.bg_hover));
                    }
                    // 重命名：双击行进入内联编辑，回车提交 / Esc 取消
                    let renaming: Option<String> =
                        ui.ctx().data(|d| d.get_temp(egui::Id::new("rpiforge-renaming")));
                    if renaming.as_deref() == Some(row.id.as_str()) {
                        let mut buffer: String = ui
                            .ctx()
                            .data(|d| d.get_temp(egui::Id::new("rpiforge-rename-buf")))
                            .unwrap_or_else(|| row.title.clone());
                        let edit_rect = Rect::from_min_size(pos2(12.0, row_y + 4.0), vec2(212.0, 26.0));
                        let response = ui.put(
                            edit_rect,
                            egui::TextEdit::singleline(&mut buffer)
                                .font(egui::FontId::new(12.0, egui::FontFamily::Proportional))
                                .text_color(ink)
                                .margin(egui::Margin::symmetric(2, 4)),
                        );
                        ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new("rpiforge-rename-buf"), buffer.clone()));
                        if ui.input(|i| i.key_pressed(egui::Key::Enter)) || (response.lost_focus() && !buffer.trim().is_empty()) {
                            rename = Some((row.id.clone(), buffer.trim().to_string()));
                            ui.ctx().data_mut(|d| {
                                d.insert_temp(egui::Id::new("rpiforge-renaming"), Option::<String>::None)
                            });
                        } else if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                            ui.ctx().data_mut(|d| {
                                d.insert_temp(egui::Id::new("rpiforge-renaming"), Option::<String>::None)
                            });
                        }
                        continue;
                    }
                    text_b(&clipped, 14.0, row_y + 5.0, 12.0, ink, &row.title);
                    text(&clipped, 14.0, row_y + 21.0, 10.5, faint, &row.subtitle());
                    if resp.double_clicked() {
                        ui.ctx().data_mut(|d| {
                            d.insert_temp(egui::Id::new("rpiforge-renaming"), Some(row.id.clone()));
                            d.insert_temp(egui::Id::new("rpiforge-rename-buf"), row.title.clone());
                        });
                    }
                    if resp.clicked() && active != Some(row.id.as_str()) {
                        switch = Some(row.id.clone());
                    }
                    // 删除：悬停出现叉号；第一次点是「上膛」（变红 + 提示再点一次），
                    // 第二次才真删。删内核会话文件不可撤销，之前一点就没了。
                    if resp.hovered() || armed.as_deref() == Some(row.id.as_str()) {
                        let del = Rect::from_min_size(pos2(rect.right() - 26.0, row_y + 8.0), vec2(18.0, 18.0));
                        let is_armed = armed.as_deref() == Some(row.id.as_str());
                        let color = if is_armed { theme::color(p.danger) } else { faint };
                        if is_armed {
                            clipped.rect_filled(del, theme::corner(4.0), theme::color(p.danger_bg));
                        }
                        clipped.line_segment([del.left_top() + vec2(4.0, 4.0), del.right_bottom() - vec2(4.0, 4.0)], egui::Stroke::new(1.2, color));
                        clipped.line_segment([pos2(del.right() - 4.0, del.top() + 4.0), pos2(del.left() + 4.0, del.bottom() - 4.0)], egui::Stroke::new(1.2, color));
                        if ui.interact(del, egui::Id::new(("session-del", row.id.as_str())), egui::Sense::click()).clicked() {
                            if is_armed {
                                delete = Some(row.file.clone());
                                ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new("rpiforge-delete-armed"), Option::<String>::None));
                            } else {
                                ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new("rpiforge-delete-armed"), Some(row.id.clone())));
                            }
                        }
                    }
                }
                // 滚动条：只有内容超出时才画（空列表/不滚动的基线帧没有这条）
                if max_scroll > 0.0 {
                    let track_h = list_rect.height();
                    let thumb_h = (track_h * track_h / content_h.max(1.0)).max(24.0);
                    let t = list_scroll / max_scroll;
                    let thumb_y = list_rect.top() + (track_h - thumb_h) * t;
                    clipped.rect_filled(
                        Rect::from_min_size(pos2(list_rect.right() - 4.0, thumb_y), vec2(3.0, thumb_h)),
                        theme::corner(2.0),
                        Color32::from_black_alpha(28),
                    );
                }
                ui.ctx().data_mut(|d| d.insert_temp(scroll_key, list_scroll));
            }

            // ---- 中：标签栏 + 画布，x 260..845 ----
            // 右栏宽度可拖（默认 475 = 金图契约；范围 380..760）。右栏左边缘一动，
            // 图标栏（x≈845..890）整体跟着平移，所以下面所有几何都用 right_w。
            let mut right_w: f32 = ui
                .ctx()
                .data(|d| d.get_temp(egui::Id::new("rpiforge-right-width")))
                .unwrap_or(RIGHT_W);
            // 右栏开关（tab 栏右端 811,41 的 28×28 按钮）：Web 点它折叠整块 aside。
            // 折叠后右栏与图标栏一起移出视口，475px 全给画布——不画假的占位。
            let right_hidden: bool = ui
                .ctx()
                .data(|d| d.get_temp(egui::Id::new("rpiforge-right-hidden")))
                .unwrap_or(false);
            if right_hidden {
                right_w = 0.0;
            }
            let panel_left = vp_w - right_w;
            let rail_shift = panel_left - (vp_w - RIGHT_W);
            let handle = Rect::from_min_size(pos2(panel_left - 3.0, body_top), vec2(6.0, vp_h - body_top));
            let handle_resp = ui.interact(handle, egui::Id::new("rpiforge-right-resize"), egui::Sense::drag());
            if right_hidden {
                // 折叠时没有分隔条可拖
            } else if handle_resp.hovered() || handle_resp.dragged() {
                painter.rect_filled(handle, theme::corner(2.0), theme::color(p.accent_soft));
            }
            if handle_resp.dragged() && !right_hidden {
                if let Some(pointer) = ui.input(|i| i.pointer.interact_pos()) {
                    let next = (vp_w - pointer.x).clamp(380.0, 760.0);
                    right_w = next;
                    ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new("rpiforge-right-width"), next));
                }
            }
            let center_x = SIDEBAR_W;
            let center_w = vp_w - SIDEBAR_W - right_w;
            let tabs = Rect::from_min_size(pos2(center_x, body_top), vec2(center_w, TABS_H));
            fill(&painter, tabs, surface(t, Surface::Tabs));
            painter.line_segment(
                [pos2(center_x, body_top + TABS_H - 0.5), pos2(center_x + center_w, body_top + TABS_H - 0.5)],
                // DOM: 浅色标签栏下边框 rgb(231,233,238)，深色 rgb(43,48,56)=border 令牌
                egui::Stroke::new(
                    1.0,
                    if matches!(t.mode, rpiforge_theme::Mode::Dark) {
                        theme::color(p.border)
                    } else {
                        Color32::from_rgb(0xe7, 0xe9, 0xee)
                    },
                ),
            );
            // 标签页 chip：DOM 量到 div @(266,40) 114×32 r4，含标题 span @(274,47) 78×19
            // 与关闭按钮 @(358,47) 18×18；激活态由底部 2px 强调色下划线表达（墨迹探针量到
            // web 暗像素 bbox x266..379.5 y50.5..70.5 —— 113px 宽的下划线是那块多出来的墨）
            // 第一个 chip 是「当前」：有活跃会话就显示它的标题，没有就是 New session
            let active_label = active
                .and_then(|id| {
                    opened_tabs.iter()
                        .find(|(tab_id, _)| tab_id == id)
                        .map(|(_, title)| title.as_str())
                })
                .unwrap_or("New session");
            let active_label = crate::git::shorten(active_label, 12);
            text_b(&painter, 274.0, 47.0, 12.5, ink, &active_label);
            let x_icon = Rect::from_min_size(pos2(362.0, 51.0), vec2(11.0, 11.0));
            painter.line_segment([x_icon.left_top(), x_icon.right_bottom()], egui::Stroke::new(1.0, faint));
            painter.line_segment([x_icon.right_top(), x_icon.left_bottom()], egui::Stroke::new(1.0, faint));
            // 关闭标签页：Web 点 × 关掉当前会话标签（这里等价于回到新会话）
            let close_hit = Rect::from_min_size(pos2(358.0, 47.0), vec2(18.0, 18.0));
            if ui.interact(close_hit, egui::Id::new("tab-close"), egui::Sense::click()).clicked() {
                new_session = true;
            }
            // 多标签：其余已打开的会话排在右边（116px 一格，超出可用宽度就截断）
            let mut chip_x = 386.0;
            let hover_pos = ui.input(|i| i.pointer.hover_pos());
            for (id, title) in opened_tabs.iter().filter(|(id, _)| Some(id.as_str()) != active) {
                if chip_x + 112.0 > center_x + center_w - 44.0 {
                    break;
                }
                let chip = Rect::from_min_size(pos2(chip_x, 40.0), vec2(112.0, 32.0));
                let hovered = hover_pos.map(|pos| chip.contains(pos)).unwrap_or(false);
                if hovered {
                    painter.rect_filled(chip, theme::corner(4.0), theme::color(p.bg_hover));
                }
                let label = crate::git::shorten(title, 11);
                text(&painter, chip.left() + 8.0, 47.0, 12.0, theme::color(p.ink_muted), &label);
                let x_icon = Rect::from_min_size(pos2(chip.right() - 18.0, 51.0), vec2(9.0, 9.0));
                painter.line_segment([x_icon.left_top(), x_icon.right_bottom()], egui::Stroke::new(1.0, faint));
                painter.line_segment([x_icon.right_top(), x_icon.left_bottom()], egui::Stroke::new(1.0, faint));
                let close_hit = Rect::from_min_size(pos2(chip.right() - 22.0, 47.0), vec2(18.0, 18.0));
                if ui
                    .interact(close_hit, egui::Id::new(("tab-close-extra", id.as_str())), egui::Sense::click())
                    .clicked()
                {
                    tab_close = Some(id.clone());
                } else if ui
                    .interact(chip, egui::Id::new(("tab-chip", id.as_str())), egui::Sense::click())
                    .clicked()
                {
                    tab_click = Some(id.clone());
                }
                chip_x += 116.0;
            }
            // 右栏开关（DOM: button 811,41 28×28）。折叠后图标跟着走到画布右端，
            // 原来那个位置（818,47.5）的图标从 icons.rs 的绘制里跳过。
            let panel_btn = if right_hidden {
                Rect::from_min_size(pos2(vp_w - 40.0, 41.0), vec2(28.0, 28.0))
            } else {
                Rect::from_min_size(pos2(811.0, 41.0), vec2(28.0, 28.0))
            };
            let panel_resp = ui.interact(panel_btn, egui::Id::new("rpiforge-panel-toggle"), egui::Sense::click());
            if panel_resp.hovered() {
                painter.rect_filled(panel_btn, theme::corner(6.0), theme::color(p.bg_hover));
            }
            if right_hidden {
                let glyph = Rect::from_min_size(
                    pos2(panel_btn.center().x - 7.0, panel_btn.center().y - 7.0),
                    vec2(14.0, 14.0),
                );
                painter.rect_stroke(
                    glyph,
                    theme::corner(2.0),
                    egui::Stroke::new(1.2, faint),
                    egui::StrokeKind::Inside,
                );
                painter.line_segment(
                    [pos2(glyph.left() + 4.5, glyph.top()), pos2(glyph.left() + 4.5, glyph.bottom())],
                    egui::Stroke::new(1.2, faint),
                );
            }
            if panel_resp.clicked() {
                ui.ctx().data_mut(|d| {
                    d.insert_temp(egui::Id::new("rpiforge-right-hidden"), !right_hidden)
                });
            }
            // 深色下这两个按钮有 bg-selected 底（浅色没有）：关闭按钮 18×18 r4、右端 28×28 r6。
            // DOM 实测：浅色两项都是 bg=-，深色是 rgb(30,44,69)=bg-selected —— 只在深色画。
            if dark {
                painter.rect_filled(
                    Rect::from_min_size(pos2(358.0, 47.0), vec2(18.0, 18.0)),
                    theme::corner(4.0),
                    theme::color(p.bg_selected),
                );
                painter.rect_filled(
                    Rect::from_min_size(pos2(811.0, 41.0), vec2(28.0, 28.0)),
                    theme::corner(6.0),
                    theme::color(p.bg_selected),
                );
            }
            // 激活态是 chip 的 inset 阴影：rgb(37,99,235) 0 -2px 0 0 inset → chip 底部内侧 2px
            painter.rect_filled(
                Rect::from_min_size(pos2(266.0, 70.0), vec2(114.0, 2.0)),
                0.0,
                theme::color(p.accent_strong),
            );
            // 单 Agent / 协作 分段控件
            // 分段控件（DOM 实测，两种主题各一套值）：
            //   浅色 外槽 rgb(242,243,246) / 选中块白底 / 1px 黑 6% 环
            //   深色 外槽 rgb(34,38,45)=bg-subtle / 选中块 rgb(31,35,42)=bg-elevated / 1px 白 7% 环
            // 直接写死浅色值会让深色整块偏亮（实测那一格 Δ14.6%）。
            // 外槽与命中区同一个常量（controls::SEG_TRACK），避免画的和点的不在一处
            let seg_track = crate::controls::SEG_TRACK;
            let track_color = if dark {
                theme::color(p.bg_subtle)
            } else {
                Color32::from_rgb(0xf2, 0xf3, 0xf6)
            };
            painter.rect_filled(seg_track, theme::corner(8.0), track_color);
            // 选中块跟着状态走（DOM 两个选项块：单 Agent 705..767 / 协作 767..805）
            let collab = snap.control.collab;
            let seg = if collab {
                Rect::from_min_size(pos2(767.0, 45.0), vec2(38.0, 20.0))
            } else {
                Rect::from_min_size(pos2(705.0, 45.0), vec2(62.0, 20.0))
            };
            painter.rect_filled(seg, theme::corner(7.0), theme::color(p.bg_elevated));
            let ring = if dark {
                Color32::from_white_alpha(18)
            } else {
                Color32::from_black_alpha(15)
            };
            painter.rect_stroke(seg, theme::corner(7.0), egui::Stroke::new(1.0, ring), egui::StrokeKind::Inside);
            painter.line_segment(
                [pos2(seg.left() + 1.0, seg.bottom() + 0.5), pos2(seg.right() - 1.0, seg.bottom() + 0.5)],
                egui::Stroke::new(1.0, Color32::from_rgba_unmultiplied(15, 23, 42, 31)),
            );
            // 选中项 = 粗体 ink，未选中 = 灰字（Web：选中 font-medium，未选中 text-[#8B93A1]）
            if collab {
                text_center(&painter, 736.0, 48.0, 11.0, RAW_COLLAB_FG, crate::i18n::t("单 Agent"));
                text_b(&painter, 774.0, 48.0, 11.0, ink, crate::i18n::t("协作"));
            } else {
                text_center(&painter, seg.center().x, 48.0, 11.0, ink, crate::i18n::t("单 Agent"));
                text(&painter, 771.0, 48.0, 11.0, RAW_COLLAB_FG, crate::i18n::t("协作"));
            }

            let canvas = Rect::from_min_size(
                pos2(center_x, body_top + TABS_H),
                vec2(center_w, vp_h - body_top - TABS_H),
            );
            empty_canvas(&painter, canvas, t.mode);

            // 空态与 Composer 各自成模块（路径独立，后续可并行改）
            crate::transcript::draw(ui, &painter, t, assets, canvas, snap, view, scroll, render);
            // Composer 要拿 &mut Ui 放真正的输入框（IME 靠它），所以在这里消化掉发送动作
            let outcome = crate::composer::draw(ui, &painter, t, snap, draft);
            send = outcome.send;
            queue = outcome.queue;
            cancel_queue = outcome.cancel_queue;
            cancel_entry = outcome.cancel_entry;
            queue_replace = outcome.queue_replace;
            execute_plan = outcome.execute_plan;
            composer_abort = outcome.abort;


            // ---- 侧栏底部工具行（DOM: 8,840 243×32；四个 32×32 按钮，justify-evenly）----
            // 与 Web 一一对应：插件面板 / Agents 面板 / 设置菜单 / 快捷键帮助。
            // 图标本身在 icons.rs 里（x=36.6 / 93.2 / 149.8 / 206.4, y=848），这里只做命中区、
            // 悬停底与提示，并把点按变成 ShellOutcome。
            let footer = [
                (28.59_f32, "插件", "footer-plugins"),
                (85.2, "Agents", "footer-agents"),
                (141.8, "设置", "footer-settings"),
                (198.39, "帮助", "footer-help"),
            ];
            let hover_pos = ui.input(|i| i.pointer.hover_pos());
            let settings_key = egui::Id::new("rpiforge-footer-settings-open");
            // 底部那一排贴窗口下边缘（窗口比 880 高时整体下移）
            let dy_bottom = crate::shell::dy();
            for (x, label, id) in footer {
                let rect = Rect::from_min_size(pos2(x, 840.0 + dy_bottom), vec2(32.0, 32.0));
                let hovered = hover_pos.map(|pos| rect.contains(pos)).unwrap_or(false);
                if hovered {
                    painter.rect_filled(rect, theme::corner(8.0), theme::color(p.bg_hover));
                }
                if ui.interact(rect, egui::Id::new(id), egui::Sense::click()).clicked() {
                    match id {
                        "footer-plugins" => open_panel = Some(10),
                        "footer-agents" => open_panel = Some(11),
                        "footer-settings" => {
                            let open: bool =
                                ui.ctx().data(|d| d.get_temp(settings_key)).unwrap_or(false);
                            ui.ctx().data_mut(|d| d.insert_temp(settings_key, !open));
                        }
                        _ => toggle_help = true,
                    }
                }
                if hovered {
                    // Web 用 title 属性；这里画一个 11px 小提示，位置在按钮上方
                    let width = 20.0 + label.chars().count() as f32 * 11.0;
                    let tip = Rect::from_min_size(
                        pos2(rect.center().x - width * 0.5, rect.top() - 27.0),
                        vec2(width, 21.0),
                    );
                    painter.rect_filled(tip, theme::corner(6.0), theme::color(p.bg_elevated));
                    painter.rect_stroke(
                        tip,
                        theme::corner(6.0),
                        egui::Stroke::new(1.0, soft_line),
                        egui::StrokeKind::Inside,
                    );
                    text_center(&painter, tip.center().x, tip.top() + 4.0, 11.0, ink, label);
                }
            }

            // 设置菜单：11 项，与 Web 的 settingsMenu 完全一致（内容在 settings.rs）。
            // 弹窗一开就收菜单，否则菜单会盖在遮罩下面。
            let menu_open = ui.ctx().data(|d| d.get_temp::<bool>(settings_key)).unwrap_or(false)
                && !crate::settings::is_open(ui.ctx());
            if menu_open {
                crate::settings::menu(ui, &painter, t, hover_pos, 836.0 + dy_bottom);
            }
            if crate::settings::is_open(ui.ctx()) {
                ui.ctx().data_mut(|d| d.insert_temp(settings_key, false));
            }

            // ---- 右：面板 475×844 @x845 ----
            let right = Rect::from_min_size(pos2(vp_w - right_w, body_top), vec2(right_w, vp_h - body_top));
            fill(&painter, right, surface(t, Surface::Panel));
            painter.line_segment(
                [pos2(right.left() + 0.5, body_top), pos2(right.left() + 0.5, vp_h)],
                egui::Stroke::new(1.0, line),
            );
            // 图标栏 44px
            painter.line_segment(
                [pos2(right.left() + RAIL_W + 0.5, body_top), pos2(right.left() + RAIL_W + 0.5, vp_h)],
                egui::Stroke::new(1.0, soft_line),
            );
            // 右栏内容：有 git 数据就画改动清单（只有 live 模式会去读 git，
            // shot 模式读不到 → 仍画「暂无项目」，金图基线不变）
            // 右栏所有数据来自后台线程的快照（绘制线程不做 IO，点击才不会卡在磁盘上）
            let bg_view: crate::bg::BgView = ui
                .ctx()
                .data(|d| d.get_temp(crate::bg::view_id()))
                .unwrap_or_default();
            let git_data = bg_view.git.clone();
            // 面板内容必须跟选中项一致：只有「文件」这一项（默认选中）用 git 数据渲染，
            // 别的项还没做，就明说「还没做」，而不是把 Git 面板贴到每一项上。
            // 面板选择：rail 的「文件」项默认看文件面板；点工具条 Git 按钮可切到 Git 面板
            let panel_flag: u8 = ui
                .ctx()
                .data(|d| d.get_temp(egui::Id::new("rpiforge-right-panel")))
                .unwrap_or(0);
            // 文件（1）与 Git（4）都用 git 数据；工具栏 Git 按钮也把它调出来
            // 面板 = PiForge FilePanel 的标签：1 files / 2 git / 3 browser / 4 processes / 5 terminal /
            // 6 monitor / 7 fleet / 8 fabric / 9 orchestrator / 10 plugins / 11 agents。
            // 工具栏 Git 按钮会把 panel_flag 设成 2，直接跳 Git 标签。
            let effective: usize = if panel_flag == 0 { rail_active } else { panel_flag as usize };
            let files_panel = effective == 1;
            let git_panel = effective == 2;
            let git_data = if git_panel { git_data } else { None };
            // 文件面板只在引擎就绪时展开（金字基线那一帧 Web 是「暂无项目」，
            // 提前画搜索框与文件列表会让基线多一大块）
            if files_panel && snap.is_ready() {
                // files 标签交给 files.rs：目录树 + 点文件看内容（对齐 Web 的 FileExplorer + FileViewer）
                let panel = Rect::from_min_size(
                    pos2(right.left() + RAIL_W, body_top),
                    vec2(right_w - RAIL_W, vp_h - body_top),
                );
                if let Some(cwd) = ui
                    .ctx()
                    .data(|d| d.get_temp::<std::path::PathBuf>(egui::Id::new("rpiforge-cwd")))
                {
                    let statuses = crate::files::status_map(
                        bg_view.git.as_ref().map(|(summary, _)| summary),
                    );
                    let actions = crate::files::draw_tab(
                        ui,
                        &painter,
                        t,
                        panel,
                        &cwd,
                        &bg_view.files,
                        // 浮层 viewer 已经承担了看内容，面板内不再替换列表
                        None,
                        &statuses,
                        &bg_view.grep,
                    );
                    // 取数请求写进队列，main 每帧统一派给后台线程
                    let mut requests: Vec<crate::bg::Job> = ui
                        .ctx()
                        .data(|d| d.get_temp(crate::bg::request_id()))
                        .unwrap_or_default();
                    if let Some(path) = actions.preview {
                        // 点文件 / 点内容搜索的命中行 → 浮层打开（对齐 Web 的 FloatingFileViewer）
                        match actions.preview_line {
                            Some(line) => crate::viewer::open_at(ui, path.clone(), line),
                            None => crate::viewer::open(ui, path.clone()),
                        }
                        requests.push(crate::bg::Job::Preview(path));
                    }
                    if actions.back {
                        requests.push(crate::bg::Job::Preview(std::path::PathBuf::new()));
                    }
                    if let Some(path) = actions.reveal {
                        requests.push(crate::bg::Job::Reveal(path));
                    }
                    if let Some(path) = actions.create {
                        requests.push(crate::bg::Job::FsAction {
                            op: crate::bg::FsOp::Create,
                            path,
                            to: None,
                        });
                    }
                    if let Some((from, to)) = actions.rename {
                        requests.push(crate::bg::Job::FsAction {
                            op: crate::bg::FsOp::Rename,
                            path: from,
                            to: Some(to),
                        });
                    }
                    for path in actions.delete {
                        requests.push(crate::bg::Job::FsAction {
                            op: crate::bg::FsOp::Delete,
                            path,
                            to: None,
                        });
                    }
                    if let Some(path) = actions.create_dir {
                        requests.push(crate::bg::Job::FsAction {
                            op: crate::bg::FsOp::CreateDir,
                            path,
                            to: None,
                        });
                    }
                    if let Some((from, dir)) = actions.mv {
                        requests.push(crate::bg::Job::FsAction {
                            op: crate::bg::FsOp::Move,
                            path: from,
                            to: Some(dir),
                        });
                    }
                    if let Some(query) = actions.grep {
                        requests.push(crate::bg::Job::Grep { cwd: cwd.clone(), query });
                    }
                    ui.ctx()
                        .data_mut(|d| d.insert_temp(crate::bg::request_id(), requests));
                }
            }
            match git_data.as_ref() {
                Some((summary, cwd)) => {
                    let actions = crate::git::draw_panel(
                        ui,
                        &painter,
                        t,
                        Rect::from_min_size(
                            pos2(right.left() + RAIL_W, body_top),
                            vec2(right_w - RAIL_W, vp_h - body_top),
                        ),
                        cwd,
                        summary,
                        &bg_view.log,
                        &bg_view.branches,
                    );
                    // 暂存 / 取消暂存 / 提交都派给后台线程（UI 线程不跑 git）
                    if actions.stage.is_some()
                        || actions.unstage.is_some()
                        || actions.commit.is_some()
                        || actions.discard.is_some()
                        || actions.checkout.is_some()
                        || actions.open.is_some()
                        || actions.stage_hunk.is_some()
                        || actions.stage_lines.is_some()
                        || actions.unstage_lines.is_some()
                        || actions.git_op.is_some()
                    {
                        let mut requests: Vec<crate::bg::Job> = ui
                            .ctx()
                            .data(|d| d.get_temp(crate::bg::request_id()))
                            .unwrap_or_default();
                        let cwd = cwd.clone();
                        if let Some(path) = actions.stage {
                            requests.push(crate::bg::Job::GitAction {
                                cwd: cwd.clone(),
                                args: vec!["add".into(), "--".into(), path],
                            });
                        }
                        if let Some(path) = actions.unstage {
                            requests.push(crate::bg::Job::GitAction {
                                cwd: cwd.clone(),
                                args: vec!["restore".into(), "--staged".into(), "--".into(), path],
                            });
                        }
                        if let Some(patch) = actions.stage_lines {
                            requests.push(crate::bg::Job::StageHunk { cwd: cwd.clone(), patch, reverse: false });
                        }
                        if let Some(patch) = actions.unstage_lines {
                            requests.push(crate::bg::Job::StageHunk { cwd: cwd.clone(), patch, reverse: true });
                        }
                        if let Some(op) = actions.git_op {
                            requests.push(crate::bg::Job::GitAction {
                                cwd: cwd.clone(),
                                args: vec![op],
                            });
                        }
                        if let Some(patch) = actions.stage_hunk {
                            requests.push(crate::bg::Job::StageHunk { cwd: cwd.clone(), patch, reverse: false });
                        }
                        if let Some(path) = actions.open {
                            crate::viewer::open(ui, path.clone());
                            requests.push(crate::bg::Job::Preview(path));
                        }
                        if let Some(name) = actions.checkout {
                            requests.push(crate::bg::Job::GitAction {
                                cwd: cwd.clone(),
                                args: vec!["checkout".into(), name],
                            });
                        }
                        if let Some(path) = actions.discard {
                            requests.push(crate::bg::Job::GitAction {
                                cwd: cwd.clone(),
                                args: vec!["restore".into(), "--".into(), path],
                            });
                        }
                        if let Some(message) = actions.commit {
                            requests.push(crate::bg::Job::GitAction {
                                cwd,
                                args: vec!["commit".into(), "-m".into(), message],
                            });
                        }
                        ui.ctx()
                            .data_mut(|d| d.insert_temp(crate::bg::request_id(), requests));
                    }
                }
                None if files_panel => {
                    // Web 的空文件面板就是这一句，别自己加标题（金图会立刻指着它）
                    text(&painter, right.left() + RAIL_W + 12.0, 46.0, 11.0, faint, "暂无项目")
                }
                None if git_panel => {
                    text_b(&painter, right.left() + RAIL_W + 12.0, 46.0, 11.0, faint, "Git");
                    text(&painter, right.left() + RAIL_W + 12.0, 66.0, 11.0, faint, "当前目录不是 git 仓库，没有可显示的改动");
                }
                None => {
                    // 其余图标项各有自己的面板（任务 / 事件 / 历史 / 工具 / 进程 / 渲染 / 扩展 / 模型）
                    crate::panel::draw(
                        ui,
                        &painter,
                        t,
                        Rect::from_min_size(
                            pos2(right.left() + RAIL_W, body_top),
                            vec2(right_w - RAIL_W, vp_h - body_top),
                        ),
                        effective,
                        snap,
                    );
                }
            }

            // 右栏选中态层（任务 rail：背景 + 指示条）
            crate::rail::draw_shifted(&painter, t, rail_active, rail_shift);
            rail = crate::rail::hit_shifted(ui, rail_shift);

            // 工具条选中态（计划模式）：底色必须画在图标之前，否则会把图标盖掉。
            // Web 的 active 样式是 bg-[#E8EFFB] + ring，这里用 accent-soft 令牌近似底色。
            if snap.control.plan_mode {
                // Web 的 active 是 bg-[#E8EFFB] + ring-1 ring-[#C9DCFB]；原生补上环，
                // 再加一条 2px 强调色底条——只靠一层淡底色基本看不出「已开启」
                painter.rect_filled(
                    crate::controls::PLAN_BTN,
                    theme::corner(6.0),
                    theme::color(p.accent_soft),
                );
                painter.rect_stroke(
                    crate::controls::PLAN_BTN,
                    theme::corner(6.0),
                    egui::Stroke::new(1.0, theme::color(p.accent)),
                    egui::StrokeKind::Inside,
                );
                painter.rect_filled(
                    Rect::from_min_size(
                        pos2(crate::controls::PLAN_BTN.left() + 3.0, crate::controls::PLAN_BTN.bottom() - 4.0),
                        vec2(crate::controls::PLAN_BTN.width() - 6.0, 2.0),
                    ),
                    theme::corner(1.0),
                    theme::color(p.accent_strong),
                );
            }

            // 后台写操作的回执（新建/重命名/删除/暂存/提交都走这条：静悄悄成功也是没反馈）
            if let Some(text_value) = &bg_view.last_action {
                let toast = Rect::from_min_size(pos2(vp_w - right_w - 268.0, 72.0), vec2(256.0, 30.0));
                soft_shadow(&painter, toast, 10.0, 4.0, 10.0, 2);
                painter.rect_filled(toast, theme::corner(10.0), theme::color(p.bg_elevated));
                painter.rect_stroke(
                    toast,
                    theme::corner(10.0),
                    egui::Stroke::new(1.0, theme::color(p.border)),
                    egui::StrokeKind::Inside,
                );
                let label: String = text_value.chars().take(32).collect();
                text(&painter, toast.left() + 12.0, toast.top() + 8.0, 12.0, theme::color(p.ink), &label);
            }

            // 图标最后画：几何与位置都来自 Web 侧 DOM（icons.rs 由 export-icons.mjs 生成）。
            // 条件图标按状态跳过：
            //  - (789.5,421.3) 是 Web 的「滚动到底」箭头，只在有内容且没贴底时才有意义
            //  - 卡内工具行 (745.5 / 777.5, 535.3) 是附件/多模态的条件按钮，原生还没接，画出来只会是乱码字形
            let mut skip = vec![
                Rect::from_min_size(pos2(742.0, 531.0), vec2(40.0, 40.0)),
                Rect::from_min_size(pos2(774.0, 531.0), vec2(40.0, 40.0)),
            ];
            // 右栏折叠后，tab 栏那颗按钮的图标跟着换位置（自己画），旧位置不能留一个幽灵
            if right_hidden {
                skip.push(Rect::from_min_size(pos2(806.0, 36.0), vec2(40.0, 40.0)));
            }
            let scroll_hint = !snap.is_empty() && view.max_scroll() - view.scroll > 4.0;
            if !scroll_hint {
                skip.push(Rect::from_min_size(pos2(786.0, 418.0), vec2(10.0, 10.0)));
            }
            if rail_shift.abs() < 0.01 {
                crate::svg::draw_all_except(&painter, t, &skip);
            } else {
                crate::svg::draw_all_with_rail(&painter, t, rail_shift);
            }
    }
    ShellOutcome {
        send,
        switch,
        new_session,
        rail,
        abort: composer_abort,
        delete,
        rename,
        theme_toggle,
        open_panel,
        open_palette,
        toggle_help,
        queue,
        cancel_queue,
        cancel_entry,
        queue_replace,
        execute_plan,
        tab: tab_click,
        tab_close,
    }
}

/// 壳这一帧产生的交互结果。
#[derive(Default)]
pub struct ShellOutcome {
    /// Composer 要发出去的文本
    pub send: Option<String>,
    /// 要切换到的会话 id
    pub switch: Option<String>,
    /// 新建会话（侧栏按钮 / 关闭标签页都走它）
    pub new_session: bool,
    /// 右栏点了哪一项
    pub rail: Option<usize>,
    /// 运行中点了停止键
    pub abort: bool,
    /// 删掉某个历史会话文件（侧栏行上的叉号）
    pub delete: Option<std::path::PathBuf>,
    /// 重命名会话：(id, 新标题)。落盘到壳侧 titles.json，不动内核会话文件
    pub rename: Option<(String, String)>,
    /// 点了标题栏的主题切换
    pub theme_toggle: bool,
    /// 侧栏底部「插件 / Agents」按钮：要切到的面板标签号
    pub open_panel: Option<usize>,
    /// 设置菜单里点了「打开命令面板」
    pub open_palette: bool,
    /// Alt+Enter 排队：交给内核 queue_message，本轮结束自动发出
    pub queue: Option<String>,
    /// 点了「排队 N 条 · 点此取消」
    pub cancel_queue: bool,
    /// 取消队列里的某一条（entryId）
    pub cancel_entry: Option<String>,
    /// 编辑队列里的某一条：(entryId, 新文本) → 取消旧的 + 重新入队
    pub queue_replace: Option<(String, String)>,
    /// 点了「执行计划」（计划模式：切回全量工具并发确认）
    pub execute_plan: bool,
    /// 点了某个标签（切到那个会话）
    pub tab: Option<String>,
    /// 点了某个标签上的 ×（关掉它）
    pub tab_close: Option<String>,
    /// 侧栏底部「帮助」按钮（与 F1 同一张卡）
    pub toggle_help: bool,
}
