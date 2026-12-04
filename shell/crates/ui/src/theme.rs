//! 令牌 → 渲染类型的唯一转换点。
//!
//! 原生侧不写颜色字面量：所有颜色都从 rpiforge_theme 取，再由这里转成 egui::Color32。
//! 这样 globals.css 一改、跑一次导出，原生窗口跟着变——不需要人去找。

pub use rpiforge_theme as tokens;
use rpiforge_theme::{Mode, Metrics, Palette, Rgba};

/// CSS 颜色 → egui 颜色。alpha 语义一致（预乘由 epaint 内部处理）。
pub fn color(c: Rgba) -> egui::Color32 {
    egui::Color32::from_rgba_unmultiplied(c.r, c.g, c.b, c.a)
}

/// 带透明度的令牌色（对应 CSS 的 rgba / color-mix 用法）。
pub fn color_alpha(c: Rgba, alpha: f32) -> egui::Color32 {
    let a = (alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
    egui::Color32::from_rgba_unmultiplied(c.r, c.g, c.b, a)
}

/// egui 的圆角类型是 u8，设计令牌是 px 的 f32：这一层只做一次换算。
pub fn corner(px: f32) -> egui::CornerRadius {
    egui::CornerRadius::same(px.round().clamp(0.0, 255.0) as u8)
}

pub fn hairline(c: Rgba) -> egui::Stroke {
    egui::Stroke::new(1.0, color(c))
}

/// 一帧绘制需要的全部排版输入：配色 + 尺度 + 像素比。
#[derive(Clone, Copy)]
pub struct Theme {
    pub mode: Mode,
    pub palette: &'static Palette,
    pub metrics: Metrics,
    pub ppp: f32,
}

impl Theme {
    pub fn new(mode: Mode) -> Self {
        Self {
            mode,
            palette: mode.palette(),
            metrics: rpiforge_theme::METRICS,
            ppp: 2.0,
        }
    }

    /// CSS px → 绘制单位。ppp=2 时两者相等，保留这个函数是为了以后接系统缩放。
    pub fn px(&self, css: f32) -> f32 {
        css
    }
}
