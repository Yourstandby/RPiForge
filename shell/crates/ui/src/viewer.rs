//! 浮层文件查看器（对齐 Web 的 FloatingFileViewer）：点树里的文件，内容开在浮层里，
//! 树不被替换掉——这样连续看几个文件时不用来回「返回」。
//!
//! 浮层可以拖着标题栏移动、滚轮滚动、Esc 或 × 关闭。内容由后台线程读好（bg::Job::Preview），
//! 这里只负责画。

use std::path::PathBuf;

use eframe::egui::{self, pos2, vec2, Pos2, Rect};

use crate::shell::text;
use crate::theme::{self, Theme};

pub const SIZE: (f32, f32) = (720.0, 540.0);
const TITLE_H: f32 = 30.0;
const LINE_H: f32 = 14.0;

#[derive(Clone, Debug, PartialEq)]
pub struct Viewer {
    pub path: PathBuf,
    pub pos: Pos2,
    pub scroll: f32,
}

pub fn id() -> egui::Id {
    egui::Id::new("rpiforge-viewer")
}

pub fn open(ui: &egui::Ui, path: PathBuf) {
    open_at(ui, path, 0);
}

/// 打开并滚到某一行（1 起算；0 = 从头看）。内容由后台线程取回后再按 scroll 定位，
/// 所以这里只记「要落在哪」，不在绘制线程读盘。
pub fn open_at(ui: &egui::Ui, path: PathBuf, line: usize) {
    let scroll = if line > 1 { (line - 1) as f32 * LINE_H } else { 0.0 };
    ui.ctx().data_mut(|d| {
        d.insert_temp(
            id(),
            Some(Viewer { path, pos: pos2(300.0, 110.0), scroll }),
        )
    });
}

/// 画浮层；返回 true 表示这一帧被关掉了（调用方用来清 preview 缓存）
pub fn draw(ui: &mut egui::Ui, painter: &egui::Painter, t: &Theme, content: Option<&str>) -> bool {
    let Some(mut viewer) = ui.ctx().data(|d| d.get_temp::<Viewer>(id())) else {
        return false;
    };
    let p = t.palette;
    let card = Rect::from_min_size(viewer.pos, vec2(SIZE.0, SIZE.1));
    crate::shell::soft_shadow(painter, card, 14.0, 10.0, 22.0, 2);
    painter.rect_filled(card, theme::corner(12.0), theme::color(p.bg_elevated));
    painter.rect_stroke(
        card,
        theme::corner(12.0),
        egui::Stroke::new(1.0, theme::color(p.border)),
        egui::StrokeKind::Inside,
    );

    // 标题栏：可拖动
    let title = Rect::from_min_size(card.min, vec2(card.width(), TITLE_H));
    painter.rect_filled(title, theme::corner(12.0), theme::color(p.bg_subtle));
    let name = viewer
        .path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| viewer.path.to_string_lossy().to_string());
    text(painter, title.left() + 12.0, title.top() + 8.0, 12.0, theme::color(p.ink), &name);
    text(
        painter,
        title.left() + 12.0 + name.chars().count() as f32 * 7.0,
        title.top() + 9.0,
        10.5,
        theme::color(p.ink_faint),
        &crate::git::shorten(&viewer.path.to_string_lossy(), 46),
    );

    let drag = ui.interact(
        Rect::from_min_size(title.min, vec2(title.width() - 36.0, title.height())),
        egui::Id::new("rpiforge-viewer-drag"),
        egui::Sense::drag(),
    );
    if drag.dragged() {
        viewer.pos += drag.drag_delta();
    }

    // 关闭
    let close = Rect::from_min_size(pos2(card.right() - 30.0, card.top() + 7.0), vec2(20.0, 16.0));
    let close_resp = ui.interact(close, egui::Id::new("rpiforge-viewer-close"), egui::Sense::click());
    if close_resp.hovered() {
        painter.rect_filled(close, theme::corner(4.0), theme::color(p.bg_hover));
    }
    let ink = theme::color(p.ink_muted);
    painter.line_segment([close.left_top() + vec2(5.0, 4.0), close.right_bottom() - vec2(5.0, 4.0)], egui::Stroke::new(1.2, ink));
    painter.line_segment([pos2(close.right() - 5.0, close.top() + 4.0), pos2(close.left() + 5.0, close.bottom() - 4.0)], egui::Stroke::new(1.2, ink));
    let mut closed = close_resp.clicked();
    if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        closed = true;
    }

    // 正文：行号 + 等宽，滚轮滚动
    let body = Rect::from_min_size(pos2(card.left(), card.top() + TITLE_H), vec2(card.width(), card.height() - TITLE_H));
    let lines: Vec<&str> = content.map(|text| text.lines().collect()).unwrap_or_default();
    let rows = ((body.height() - 8.0) / LINE_H) as usize;
    let max_scroll = (lines.len().saturating_sub(rows)) as f32 * LINE_H;
    if ui.input(|i| i.pointer.hover_pos()).map(|p| body.contains(p)).unwrap_or(false) {
        let wheel = ui.input(|i| i.smooth_scroll_delta.y);
        viewer.scroll = (viewer.scroll - wheel).clamp(0.0, max_scroll);
    }
    let clipped = painter.with_clip_rect(body);
    if content.is_none() {
        text(&clipped, body.left() + 12.0, body.top() + 10.0, 11.0, theme::color(p.ink_faint), "读取中…");
    }
    let first = (viewer.scroll / LINE_H) as usize;
    for (index, line) in lines.iter().enumerate().skip(first).take(rows) {
        let y = body.top() + 6.0 + (index - first) as f32 * LINE_H;
        clipped.text(
            pos2(body.left() + 10.0, y),
            egui::Align2::LEFT_TOP,
            format!("{:>4}", index + 1),
            egui::FontId::new(10.5, egui::FontFamily::Monospace),
            theme::color(p.ink_faint),
        );
        clipped.text(
            pos2(body.left() + 46.0, y),
            egui::Align2::LEFT_TOP,
            *line,
            egui::FontId::new(11.0, egui::FontFamily::Monospace),
            theme::color(p.ink),
        );
    }

    if closed {
        ui.ctx().data_mut(|d| d.insert_temp(id(), Option::<Viewer>::None));
    } else {
        ui.ctx().data_mut(|d| d.insert_temp(id(), Some(viewer)));
    }
    closed
}
