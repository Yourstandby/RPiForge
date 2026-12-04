//! 右侧图标栏（aside 内的 nav，x 845..890，宽 44）。
//!
//! 几何与状态全部来自 Web 侧 DOM 探针：
//! - nav 846,36 44×844，图标按钮 36×36 水平居中（x = 846 + (44-36)/2 = 849.5）
//! - 选中项：按钮底 rgb(232,239,251) = 令牌 bg-selected，圆角 6
//! - 选中项左缘：2×24 的强调色指示条 @(845.5, 89)，两端全圆角
//!
//! 图标本身不在这里画：所有 svg 的几何由 icons.rs 统一渲染（svg::draw_all），
//! 这里只负责「哪个按钮是选中态」这层背景与指示条。

use eframe::egui::{self, pos2, vec2, Rect};

use crate::theme::{self, Theme};

pub const RAIL_X: f32 = 845.0;
pub const RAIL_W: f32 = 44.0;

/// 选中项（当前是第一个功能图标「文件」）。
const ACTIVE: (f32, f32, f32) = (849.5, 83.0, 36.0);
/// 指示条：2 宽、24 高、贴在 nav 左缘。
const INDICATOR: (f32, f32, f32, f32) = (845.5, 89.0, 2.0, 24.0);

pub fn draw(painter: &egui::Painter, t: &Theme) {
    let p = t.palette;
    let (x, y, size) = ACTIVE;
    painter.rect_filled(
        Rect::from_min_size(pos2(x, y), vec2(size, size)),
        theme::corner(6.0),
        theme::color(p.bg_selected),
    );
    let (ix, iy, iw, ih) = INDICATOR;
    painter.rect_filled(
        Rect::from_min_size(pos2(ix, iy), vec2(iw, ih)),
        theme::corner(1.0),
        theme::color(p.accent),
    );
}
