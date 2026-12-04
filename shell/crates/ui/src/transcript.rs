//! 转录区（画布内的消息流）。
//!
//! 空态：hero 图标 64×64 + 「今天想构建点什么？」（几何照 Web DOM）。
//! 有内容：按消息顺序往下排，角色标签 11px 用 ink-faint，正文 13.5px 用 ink，
//! 换行交给 egui 的 galley（painter.layout），不自己数字数。
//!
//! 现在只做「读」：消息从内核事件来（见 runtime.rs）。输入交互在 composer.rs。

use eframe::egui::{self, pos2, vec2, Align2, Color32, FontFamily, FontId, Rect};

use crate::assets::Assets;
use crate::shell::text_center;
use crate::state::Snapshot;
use crate::theme::{self, Theme};

/// 消息区左右内边距：DOM 里空态块是 292..813，正文与之对齐
const TEXT_X: f32 = 320.0;
const TEXT_WRAP: f32 = 470.0;
const BODY_SIZE: f32 = 13.5;
const LABEL_SIZE: f32 = 11.0;
const BLOCK_GAP: f32 = 18.0;

pub fn draw(painter: &egui::Painter, t: &Theme, assets: &Assets, canvas: Rect, snap: &Snapshot) {
    if snap.is_empty() {
        draw_empty(painter, t, assets, canvas);
        return;
    }
    let ink = theme::color(t.palette.ink);
    let faint = theme::color(t.palette.ink_faint);
    let mut y = canvas.top() + 26.0;
    for message in &snap.messages {
        y = block(painter, y, canvas, message.role.label(), &message.text, ink, faint);
    }
    if !snap.streaming.trim().is_empty() {
        // 流式中的助手文本：标签后面加个游标，表示还在写
        block(painter, y, canvas, "Pi ·", &snap.streaming, ink, faint);
    }
}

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

fn block(
    painter: &egui::Painter,
    y: f32,
    canvas: Rect,
    label: &str,
    text: &str,
    ink: Color32,
    faint: Color32,
) -> f32 {
    if y > canvas.bottom() - 40.0 {
        return y;
    }
    painter.text(
        pos2(TEXT_X, y),
        Align2::LEFT_TOP,
        label,
        FontId::new(LABEL_SIZE, FontFamily::Proportional),
        faint,
    );
    let galley = painter.layout(
        text.to_string(),
        FontId::new(BODY_SIZE, FontFamily::Proportional),
        ink,
        TEXT_WRAP,
    );
    let height = galley.size().y;
    painter.galley(pos2(TEXT_X, y + LABEL_SIZE + 6.0), galley, ink);
    y + LABEL_SIZE + 6.0 + height + BLOCK_GAP
}
