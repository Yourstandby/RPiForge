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

const TITLEBAR_H: f32 = 36.0;
const SIDEBAR_W: f32 = 260.0;
const RIGHT_W: f32 = 475.0;
const RAIL_W: f32 = 44.0;
const TABS_H: f32 = 36.0;

/// DOM 里量到的、但设计令牌里没有的原色。留在这一处，方便以后往 globals.css 补令牌。
const RAW_TABS_BG: Color32 = Color32::from_rgb(0xf7, 0xf7, 0xf9);
const RAW_COLLAB_FG: Color32 = Color32::from_rgb(0x8b, 0x93, 0xa1);

fn text(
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

fn text_center(painter: &egui::Painter, cx: f32, y: f32, size: f32, color: Color32, s: &str) {
    painter.text(
        pos2(cx, y),
        Align2::CENTER_TOP,
        s,
        FontId::new(size, FontFamily::Proportional),
        color,
    );
}

fn fill(painter: &egui::Painter, r: Rect, c: Color32) {
    painter.rect_filled(r, 0.0, c);
}

/// 空会话画布的径向渐变：CSS 的 radial-gradient(ellipse at center, ...) 三档。
/// 值不在 Palette 里（它们是渐变停靠点，不是令牌），来源是 tokens::RAW 的 empty-canvas。
fn empty_canvas(painter: &egui::Painter, r: Rect, mode: rpiforge_theme::Mode) {
    let (inner, mid, outer) = match mode {
        rpiforge_theme::Mode::Light => (
            Color32::from_rgb(0xff, 0xff, 0xff),
            Color32::from_rgb(0xf8, 0xfa, 0xfd),
            Color32::from_rgb(0xee, 0xf3, 0xfb),
        ),
        rpiforge_theme::Mode::Dark => (
            Color32::from_rgb(0x1b, 0x20, 0x28),
            Color32::from_rgb(0x17, 0x1a, 0x20),
            Color32::from_rgb(0x14, 0x16, 0x1a),
        ),
    };
    // 网格近似：24×16 个四边形，按归一化椭圆半径插值。够近，且比照抄 CSS 便宜。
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
            let quad = Rect::from_min_size(pos2(r.left() + ix as f32 * cw, r.top() + iy as f32 * ch), vec2(cw + 0.5, ch + 0.5));
            painter.rect_filled(quad, 0.0, c);
        }
    }
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let f = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(f(a.r(), b.r()), f(a.g(), b.g()), f(a.b(), b.b()))
}

pub fn draw(ui: &mut egui::Ui, t: &Theme) {
    let p = t.palette;
    {
            let painter = ui.painter().clone();
            fill(&painter, ui.max_rect(), theme::color(p.bg));
            // 用视口契约，而不是 ui.max_rect()：窗口若被系统缩放改变，布局不能跟着漂。
            let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(VIEWPORT[0], VIEWPORT[1]));
            let ink_soft = theme::color(p.ink_soft);
            let ink = theme::color(p.ink);
            let faint = theme::color(p.ink_faint);
            let line = theme::color(p.line);
            let soft_line = theme::color(p.border_subtle);

            // ---- 标题栏 1320×36 ----
            let titlebar = Rect::from_min_size(screen.min, vec2(VIEWPORT[0], TITLEBAR_H));
            fill(&painter, titlebar, theme::color(p.bg));
            painter.line_segment(
                [pos2(0.0, TITLEBAR_H - 0.5), pos2(VIEWPORT[0], TITLEBAR_H - 0.5)],
                egui::Stroke::new(1.0, soft_line),
            );
            text(&painter, 50.0, 9.0, 12.0, ink_soft, "PiForge");

            // ---- 左：会话侧栏 260×844 @y36 ----
            let body_top = TITLEBAR_H;
            let sidebar = Rect::from_min_size(pos2(0.0, body_top), vec2(SIDEBAR_W, VIEWPORT[1] - body_top));
            fill(&painter, sidebar, theme::color(p.bg_elevated));
            painter.line_segment(
                [pos2(SIDEBAR_W - 0.5, body_top), pos2(SIDEBAR_W - 0.5, VIEWPORT[1])],
                egui::Stroke::new(1.0, line),
            );
            text(&painter, 12.0, 136.0, 11.0, faint, "项目");
            // 空侧栏提示框：DOM 量到 (8,168) 243×38
            let empty_proj = Rect::from_min_size(pos2(8.0, 168.0), vec2(243.0, 38.0));
            painter.rect_stroke(
                empty_proj,
                theme::corner(6.0),
                egui::Stroke::new(1.0, soft_line),
                egui::StrokeKind::Inside,
            );
            text_center(&painter, empty_proj.center().x, empty_proj.top() + 12.0, 12.0, faint, "添加文件夹，开始新的会话");

            // ---- 中：标签栏 + 画布，x 260..845 ----
            let center_x = SIDEBAR_W;
            let center_w = VIEWPORT[0] - SIDEBAR_W - RIGHT_W;
            let tabs = Rect::from_min_size(pos2(center_x, body_top), vec2(center_w, TABS_H));
            fill(&painter, tabs, if t.mode == rpiforge_theme::Mode::Light { RAW_TABS_BG } else { theme::color(p.bg_panel) });
            painter.line_segment(
                [pos2(center_x, body_top + TABS_H - 0.5), pos2(center_x + center_w, body_top + TABS_H - 0.5)],
                egui::Stroke::new(1.0, soft_line),
            );
            text(&painter, 274.0, 47.0, 12.5, ink, "New session");
            // 单 Agent / 协作 分段控件
            let seg = Rect::from_min_size(pos2(705.0, 45.0), vec2(62.0, 20.0));
            painter.rect_filled(seg, theme::corner(6.0), theme::color(p.bg_hover));
            text_center(&painter, seg.center().x, 48.0, 11.0, ink, "单 Agent");
            text_center(&painter, 786.0, 48.0, 11.0, RAW_COLLAB_FG, "协作");

            let canvas = Rect::from_min_size(
                pos2(center_x, body_top + TABS_H),
                vec2(center_w, VIEWPORT[1] - body_top - TABS_H),
            );
            empty_canvas(&painter, canvas, t.mode);

            // 空态文案 + Composer
            let block_cx = canvas.center().x;
            text_center(&painter, block_cx, 413.0, 13.0, faint, "今天想构建点什么？");
            text_center(&painter, block_cx, 458.0, 12.0, faint, "（发送已停用；引擎恢复后自动可用）");
            let card = Rect::from_min_size(pos2(292.0, 486.75), vec2(521.0, 80.0));
            painter.rect_filled(card, theme::corner(16.0), theme::color(p.bg_elevated));
            painter.rect_stroke(card, theme::corner(16.0), egui::Stroke::new(1.0, soft_line), egui::StrokeKind::Inside);
            text_center(&painter, block_cx, 535.0, 11.0, faint, "Enter 发送 · Shift + Enter 换行 · @ 引用文件 · 拖拽添加");

            // ---- 右：面板 475×844 @x845 ----
            let right = Rect::from_min_size(pos2(VIEWPORT[0] - RIGHT_W, body_top), vec2(RIGHT_W, VIEWPORT[1] - body_top));
            fill(&painter, right, theme::color(p.bg_panel));
            painter.line_segment(
                [pos2(right.left() + 0.5, body_top), pos2(right.left() + 0.5, VIEWPORT[1])],
                egui::Stroke::new(1.0, line),
            );
            // 图标栏 44px
            painter.line_segment(
                [pos2(right.left() + RAIL_W + 0.5, body_top), pos2(right.left() + RAIL_W + 0.5, VIEWPORT[1])],
                egui::Stroke::new(1.0, soft_line),
            );
            text(&painter, right.left() + RAIL_W + 12.0, 46.0, 11.0, faint, "暂无项目");
    }
}
