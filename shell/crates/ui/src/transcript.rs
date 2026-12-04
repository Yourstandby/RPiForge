//! 转录区（画布内的消息流）。
//!
//! 本阶段只做**空态**：hero 图标 64×64 + 「今天想构建点什么？」。消息卡片、代码块、
//! 工具调用行等接内核事件之后再进来，几何一律照 Web 侧 DOM 快照。
//!
//! 位置来自 DOM：img @(521,341) 64×64；p @(494,413) 117×20 居中于画布 292..813。

use eframe::egui::{self, pos2, vec2, Color32, Rect};

use crate::assets::Assets;
use crate::shell::text_center;
use crate::theme::{self, Theme};

/// 空态：hero + 一句话。canvas 是画布矩形（不含标签栏）。
pub fn draw_empty(painter: &egui::Painter, t: &Theme, assets: &Assets, canvas: Rect) {
    let faint = theme::color(t.palette.ink_faint);
    if let Some(logo) = &assets.logo {
        painter.image(
            logo.id(),
            Rect::from_min_size(pos2(521.0, 341.0), vec2(64.0, 64.0)),
            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    }
    // p 的盒子是 494..611，中线与画布中心一致，所以直接按画布中心居中
    text_center(painter, canvas.center().x, 413.0, 13.0, faint, "今天想构建点什么？");
}
