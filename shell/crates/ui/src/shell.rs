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

fn bold_family() -> FontFamily {
    FontFamily::Name(std::sync::Arc::from(crate::fonts::BOLD_FAMILY))
}

/// fw>=600 用真粗体字族（egui 不会合成粗体）。
fn text_b(painter: &egui::Painter, x: f32, y: f32, size: f32, color: Color32, s: &str) {
    painter.text(pos2(x, y), Align2::LEFT_TOP, s, FontId::new(size, bold_family()), color);
}

fn text_center_b(painter: &egui::Painter, cx: f32, y: f32, size: f32, color: Color32, s: &str) {
    painter.text(pos2(cx, y), Align2::CENTER_TOP, s, FontId::new(size, bold_family()), color);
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

pub fn draw(ui: &mut egui::Ui, t: &Theme, assets: &crate::assets::Assets) {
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
            // 右上角 24×24 按钮（DOM: button 111,6 24x24 br6）+ 5×5 强调色小圆点
            let tb_btn = Rect::from_min_size(pos2(111.0, 6.0), vec2(24.0, 24.0));
            painter.rect_filled(tb_btn, theme::corner(6.0), theme::color(p.bg_hover));
            painter.circle_filled(pos2(130.5, 10.5), 2.5, theme::color(p.accent));

            // ---- 左：会话侧栏 260×844 @y36 ----
            let body_top = TITLEBAR_H;
            let sidebar = Rect::from_min_size(pos2(0.0, body_top), vec2(SIDEBAR_W, VIEWPORT[1] - body_top));
            fill(&painter, sidebar, theme::color(p.bg_elevated));
            painter.line_segment(
                [pos2(SIDEBAR_W - 0.5, body_top), pos2(SIDEBAR_W - 0.5, VIEWPORT[1])],
                egui::Stroke::new(1.0, line),
            );
            // 新建会话按钮 (10,46) 199×36 r8：白底 + 1px 边 + 1px 阴影
            let nb = Rect::from_min_size(pos2(10.0, 46.0), vec2(199.0, 36.0));
            painter.rect_filled(nb, theme::corner(8.0), theme::color(p.bg_elevated));
            painter.rect_stroke(nb, theme::corner(8.0), egui::Stroke::new(1.0, line), egui::StrokeKind::Inside);
            // 加号图标 (72,57) 14×14
            let (ix, iy) = (79.0, 64.0);
            painter.line_segment([pos2(ix - 4.0, iy), pos2(ix + 4.0, iy)], egui::Stroke::new(1.0, ink));
            painter.line_segment([pos2(ix, iy - 4.0), pos2(ix, iy + 4.0)], egui::Stroke::new(1.0, ink));
            text_b(&painter, 92.0, 56.0, 14.0, ink, "新建会话");
            // 右侧 32×32 图标按钮 (217,48)，里面是 16×16 图形
            painter.rect_stroke(
                Rect::from_min_size(pos2(225.0, 56.0), vec2(16.0, 16.0)),
                theme::corner(3.0),
                egui::Stroke::new(1.0, faint),
                egui::StrokeKind::Inside,
            );
            // 搜索行 (10,90) 239×30：放大镜 (18,98) 14×14 + 输入框起点 x38
            painter.circle_stroke(pos2(25.0, 105.0), 5.0, egui::Stroke::new(1.0, faint));
            painter.line_segment([pos2(29.0, 109.0), pos2(32.5, 112.0)], egui::Stroke::new(1.0, faint));
            text(&painter, 38.0, 98.0, 12.5, faint, "搜索项目和会话…");
            text_b(&painter, 12.0, 136.0, 11.0, faint, "项目");
            // 段标题右侧两个 20×24 小按钮 (126,132) (150,132)
            for x in [126.0, 150.0] {
                painter.rect_stroke(
                    Rect::from_min_size(pos2(x + 2.0, 138.0), vec2(16.0, 12.0)),
                    theme::corner(3.0),
                    egui::Stroke::new(1.0, soft_line),
                    egui::StrokeKind::Inside,
                );
            }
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
            // 标签页 chip：DOM 量到 div @(266,40) 114×32 r4，含标题 span @(274,47) 78×19
            // 与关闭按钮 @(358,47) 18×18；激活态由底部 2px 强调色下划线表达（墨迹探针量到
            // web 暗像素 bbox x266..379.5 y50.5..70.5 —— 113px 宽的下划线是那块多出来的墨）
            text_b(&painter, 274.0, 47.0, 12.5, ink, "New session");
            let x_icon = Rect::from_min_size(pos2(362.0, 51.0), vec2(11.0, 11.0));
            painter.line_segment([x_icon.left_top(), x_icon.right_bottom()], egui::Stroke::new(1.0, faint));
            painter.line_segment([x_icon.right_top(), x_icon.left_bottom()], egui::Stroke::new(1.0, faint));
            painter.rect_filled(
                Rect::from_min_size(pos2(266.0, 70.0), vec2(114.0, 2.0)),
                0.0,
                theme::color(p.accent),
            );
            // 单 Agent / 协作 分段控件
            let seg = Rect::from_min_size(pos2(705.0, 45.0), vec2(62.0, 20.0));
            painter.rect_filled(seg, theme::corner(6.0), theme::color(p.bg_hover));
            text_center(&painter, seg.center().x, 48.0, 11.0, ink, "单 Agent");
            text(&painter, 771.0, 48.0, 11.0, RAW_COLLAB_FG, "协作");

            let canvas = Rect::from_min_size(
                pos2(center_x, body_top + TABS_H),
                vec2(center_w, VIEWPORT[1] - body_top - TABS_H),
            );
            empty_canvas(&painter, canvas, t.mode);

            // 空态文案：DOM 量到 p @(494,413) 117×20 fs13，居中于 292..813
            let block_cx = canvas.center().x;
            // 空态 hero：DOM 量到 img @(521,341) 64×64，src=/logo.svg
            if let Some(logo) = &assets.logo {
                painter.image(
                    logo.id(),
                    Rect::from_min_size(pos2(521.0, 341.0), vec2(64.0, 64.0)),
                    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                    Color32::WHITE,
                );
            }
            text_center(&painter, block_cx, 413.0, 13.0, faint, "今天想构建点什么？");

            // 状态行 (292,457) 475×22：danger 图标 13×13 @(296,459) + 说明文字左对齐 @x559
            let danger = theme::color(p.danger);
            painter.circle_stroke(pos2(302.5, 465.5), 5.5, egui::Stroke::new(1.0, danger));
            painter.line_segment([pos2(302.5, 462.0), pos2(302.5, 466.0)], egui::Stroke::new(1.0, danger));
            painter.circle_filled(pos2(302.5, 469.0), 0.7, danger);
            // 状态行主文（DOM: span @315,457 448×18 fs12 danger 色）
            // y 用墨迹探针校准：LEFT_TOP 落笔后的实际墨迹比 web 高 1.5px（web 墨迹顶 460.0）
            text(&painter, 315.0, 458.5, 12.0, danger, "后台引擎启动中（界面已就绪，可先看会话）");
            text(&painter, 559.0, 459.5, 12.0, faint, "（发送已停用；引擎恢复后自动可用）");

            // 输入卡 (292,487) 521×80 r16 白底 + 1px 边
            let card = Rect::from_min_size(pos2(292.0, 487.0), vec2(521.0, 80.0));
            painter.rect_filled(card, theme::corner(16.0), theme::color(p.bg_elevated));
            painter.rect_stroke(card, theme::corner(16.0), egui::Stroke::new(1.0, soft_line), egui::StrokeKind::Inside);
            // textarea 占位文本（DOM: textarea @302,497 501×28 fs15，px-2 pt-1）
            text(&painter, 310.0, 501.0, 15.0, faint, "问点什么，或者描述你想构建的东西…（@ 引用文件）");
            // 卡内工具行 (302,529) 501×28：两个 28×28 图标按钮 + 提示文字 @x370
            for x in [306.0f32, 338.0] {
                painter.rect_stroke(
                    Rect::from_min_size(pos2(x, 529.0), vec2(28.0, 28.0)),
                    theme::corner(6.0),
                    egui::Stroke::new(1.0, soft_line),
                    egui::StrokeKind::Inside,
                );
            }
            // 试过按墨迹探针 +1.5 对齐 web（墨迹顶 537.5），SSIM 反而 -0.0005：
            // 11px 小字的行内位置对 SSIM 的影响小于 AA 差异，保持原值。
            text(&painter, 370.0, 535.0, 11.0, faint, "Enter 发送 · Shift + Enter 换行 · @ 引用文件 · 拖拽添加");
            // 右侧：28×28 按钮 @739 + 圆形发送键（禁用底色 #e9e9e5）@771
            painter.rect_stroke(
                Rect::from_min_size(pos2(739.0, 529.0), vec2(28.0, 28.0)),
                theme::corner(6.0),
                egui::Stroke::new(1.0, soft_line),
                egui::StrokeKind::Inside,
            );
            painter.circle_filled(pos2(785.0, 543.0), 14.0, Color32::from_rgb(0xe9, 0xe9, 0xe5));

            // 底部工具条 (292,575) 521×36：6 个 h28 按钮，文字色 ink-muted
            let muted = theme::color(p.ink_muted);
            for (x, w) in [(294.0f32, 40.0f32), (336.0, 25.0), (363.0, 40.0), (405.0, 28.0), (435.0, 28.0), (465.0, 28.0)] {
                let r = Rect::from_min_size(pos2(x, 579.0), vec2(w, 28.0));
                painter.rect_stroke(r, theme::corner(6.0), egui::Stroke::new(1.0, soft_line), egui::StrokeKind::Inside);
            }
            let _ = muted;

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

            // 图标最后画：几何与位置都来自 Web 侧 DOM（icons.rs 由 export-icons.mjs 生成）
            crate::svg::draw_all(&painter, t);
    }
}
