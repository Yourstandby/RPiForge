//! 转录区（画布内的消息流）：虚拟化 + 排版缓存 + 滚动。
//!
//! 三件事，都是为了「消息多了也不掉帧」：
//! 1. **排版缓存**：每条消息的 galley（文字排版结果）只算一次，之后每帧只按 y 画。
//!    galley 是转录里最贵的东西——1000 条消息每帧重排等于每帧把全文排一遍。
//! 2. **可视裁剪**：只画与可视窗口相交的块。屏幕里最多十几条，其余连 Shape 都不生成。
//! 3. **O(1) 快照**：消息存 Arc，每帧克隆只拷指针（见 state.rs）。
//!
//! 缓存失效条件：消息数/内容版本变了（revision）、换行宽度变了（窗口大小）。
//! 流式文本不进缓存——它每帧都在变，缓存反而更慢。
//!
//! --baseline-render 会把缓存与裁剪都关掉，用来做「优化前 vs 优化后」的对照测量。

use std::sync::Arc;

use eframe::egui::{self, pos2, vec2, Align2, Color32, FontFamily, FontId, Galley, Rect};

use crate::assets::Assets;
use crate::shell::{text, text_center};
use crate::state::Snapshot;
use crate::theme::{self, Theme};

const TEXT_X: f32 = 320.0;
const TEXT_WRAP: f32 = 470.0;
const BODY_SIZE: f32 = 13.5;
const LABEL_SIZE: f32 = 11.0;
const CODE_SIZE: f32 = 12.5;
const CODE_HEADER_H: f32 = 22.0;
const BLOCK_GAP: f32 = 18.0;
const TOP_PAD: f32 = 26.0;

/// 渲染开关：默认全开；--baseline-render 关掉用于对照。
#[derive(Clone, Copy)]
pub struct RenderOptions {
    pub cache: bool,
    pub cull: bool,
}

impl Default for RenderOptions {
    fn default() -> Self {
        Self { cache: true, cull: true }
    }
}

/// 滚动输入（主循环收，转录区用）。
#[derive(Clone, Copy, Default)]
pub struct ScrollInput {
    /// 向上的滚轮增量（像素，正数=往上）
    pub wheel: f32,
    pub to_end: bool,
    pub to_home: bool,
}

enum Piece {
    Text { y: f32, h: f32, galley: Arc<Galley> },
    Code { y: f32, h: f32, lang: String, body: Arc<Galley> },
}

struct Block {
    y: f32,
    h: f32,
    label: String,
    pieces: Vec<Piece>,
}

/// 转录视图状态：缓存 + 滚动位置。放在 App 里，跟着窗口活。
pub struct View {
    blocks: Vec<Block>,
    total_h: f32,
    key: Option<(u64, usize, i32)>,
    /// 是否跟随底部（新内容来时自动贴底）
    pub follow: bool,
    pub scroll: f32,
    viewport_h: f32,
}

impl Default for View {
    fn default() -> Self {
        Self {
            blocks: Vec::new(),
            total_h: 0.0,
            key: None,
            follow: true,
            scroll: 0.0,
            viewport_h: 0.0,
        }
    }
}

impl View {
    pub fn max_scroll(&self) -> f32 {
        (self.total_h + TOP_PAD - self.viewport_h).max(0.0)
    }

    /// 可观测指标（bench 用）：缓存块数、总高度
    pub fn stats(&self) -> (usize, f32) {
        (self.blocks.len(), self.total_h)
    }
}

pub fn draw(
    painter: &egui::Painter,
    t: &Theme,
    assets: &Assets,
    canvas: Rect,
    snap: &Snapshot,
    view: &mut View,
    scroll: ScrollInput,
    opts: RenderOptions,
) {
    if snap.is_empty() {
        view.blocks.clear();
        view.total_h = 0.0;
        view.key = None;
        draw_empty(painter, t, assets, canvas);
        return;
    }

    let ink = theme::color(t.palette.ink);
    let faint = theme::color(t.palette.ink_faint);
    let key = (snap.revision, snap.message_count(), TEXT_WRAP as i32);
    if !opts.cache || view.key != Some(key) {
        view.blocks.clear();
        let mut y = 0.0;
        for message in snap.messages.iter() {
            let block = layout_block(painter, y, message.role.label(), &message.text, ink);
            y = block.y + block.h;
            view.blocks.push(block);
        }
        view.total_h = y;
        view.key = Some(key);
    }
    view.viewport_h = canvas.height();

    // 滚动：跟随底部 / 键盘 / 滚轮
    let max_scroll = view.max_scroll();
    if scroll.to_home {
        view.scroll = 0.0;
        view.follow = false;
    }
    if scroll.to_end {
        view.scroll = max_scroll;
        view.follow = true;
    }
    if scroll.wheel.abs() > 0.0 {
        view.scroll -= scroll.wheel;
        view.follow = false;
    }
    if view.follow {
        view.scroll = max_scroll;
    }
    view.scroll = view.scroll.clamp(0.0, max_scroll);

    // 裁剪：只画与可视窗口相交的块
    let clipped = painter.with_clip_rect(canvas);
    let top = canvas.top() + TOP_PAD - view.scroll;
    let bottom = canvas.bottom();
    for block in &view.blocks {
        let by0 = top + block.y;
        let by1 = by0 + block.h;
        if opts.cull && (by0 >= bottom || by1 <= canvas.top()) {
            continue;
        }
        clipped.text(
            pos2(TEXT_X, by0),
            Align2::LEFT_TOP,
            &block.label,
            FontId::new(LABEL_SIZE, FontFamily::Proportional),
            faint,
        );
        for piece in &block.pieces {
            match piece {
                Piece::Text { y, galley, .. } => {
                    clipped.galley(pos2(TEXT_X, top + block.y + y), galley.clone(), ink);
                }
                Piece::Code { y, lang, body, .. } => {
                    paint_code(&clipped, t, TEXT_X, top + block.y + y, TEXT_WRAP, lang, body.clone());
                }
            }
        }
    }

    // 流式文本：不缓存（每帧都变）
    if !snap.streaming.trim().is_empty() {
        let y = top + view.total_h;
        if !opts.cull || (y < bottom && y + 200.0 > canvas.top()) {
            clipped.text(
                pos2(TEXT_X, y),
                Align2::LEFT_TOP,
                "Pi ·",
                FontId::new(LABEL_SIZE, FontFamily::Proportional),
                faint,
            );
            let galley = painter.layout(
                snap.streaming.to_string(),
                FontId::new(BODY_SIZE, FontFamily::Proportional),
                ink,
                TEXT_WRAP,
            );
            clipped.galley(pos2(TEXT_X, y + LABEL_SIZE + 6.0), galley, ink);
        }
    }
}

/// 排版一条消息：高度与 galley 都算好存起来，之后每帧只画。
fn layout_block(painter: &egui::Painter, y: f32, label: &str, body: &str, ink: Color32) -> Block {
    let mut pieces = Vec::new();
    let mut cursor = LABEL_SIZE + 6.0;
    for segment in split_fences(body) {
        match segment {
            Segment::Text(text) => {
                let galley = painter.layout(
                    text,
                    FontId::new(BODY_SIZE, FontFamily::Proportional),
                    ink,
                    TEXT_WRAP,
                );
                let h = galley.size().y;
                pieces.push(Piece::Text { y: cursor, h, galley });
                cursor += h + 8.0;
            }
            Segment::Code { lang, body } => {
                let galley = painter.layout(
                    body.trim_end().to_string(),
                    FontId::new(CODE_SIZE, FontFamily::Monospace),
                    ink,
                    TEXT_WRAP - 16.0,
                );
                let h = CODE_HEADER_H + galley.size().y + 16.0;
                pieces.push(Piece::Code { y: cursor, h, lang, body: galley });
                cursor += h + 8.0;
            }
        }
    }
    Block { y, h: cursor + BLOCK_GAP, label: label.to_string(), pieces }
}

fn paint_code(
    painter: &egui::Painter,
    t: &Theme,
    x: f32,
    y: f32,
    w: f32,
    lang: &str,
    body: Arc<Galley>,
) {
    let p = t.palette;
    let total = CODE_HEADER_H + body.size().y + 16.0;
    let rect = Rect::from_min_size(pos2(x, y), vec2(w, total));
    painter.rect_filled(rect, theme::corner(8.0), theme::color(p.code_bg));
    let header = Rect::from_min_size(pos2(x, y), vec2(w, CODE_HEADER_H));
    painter.rect_filled(header, theme::corner(8.0), theme::color(p.code_header_bg));
    text(painter, x + 8.0, y + 6.0, 10.5, theme::color(p.ink_muted), if lang.is_empty() { "code" } else { lang });
    text(painter, x + w - 26.0, y + 6.0, 10.5, theme::color(p.ink_faint), "复制");
    painter.galley(pos2(x + 8.0, y + CODE_HEADER_H + 8.0), body, theme::color(p.ink));
    painter.rect_stroke(
        rect,
        theme::corner(8.0),
        egui::Stroke::new(1.0, theme::color(p.border_subtle)),
        egui::StrokeKind::Inside,
    );
}

/// 空态：hero + 一句话。
pub fn draw_empty(painter: &egui::Painter, t: &Theme, assets: &Assets, canvas: Rect) {
    let faint = theme::color(t.palette.ink_faint);
    if let Some(logo) = &assets.logo {
        // 位置用「位移扫描」校准过：把原生图在设备像素上左右移 1px、上下移 1px，
        // 与 web 的平均差从 5.37% 降到 3.28%（最优在 -0.5css, +0.5css）——
        // Web 侧这个 img 是 flex 居中算出来的，getBoundingClientRect 四舍五入到了 521/341。
        painter.image(
            logo.id(),
            Rect::from_min_size(pos2(520.5, 341.5), vec2(64.0, 64.0)),
            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    }
    text_center(painter, canvas.center().x, 413.0, 13.0, faint, "今天想构建点什么？");
}

#[derive(Debug, PartialEq)]
pub enum Segment {
    Text(String),
    Code { lang: String, body: String },
}

/// 只认围栏代码块；没闭合的围栏按普通文本处理（宁可少画一个框，也不要吞掉半段内容）。
pub fn split_fences(input: &str) -> Vec<Segment> {
    let mut out = Vec::new();
    let mut plain = String::new();
    let mut lines = input.split('\n').peekable();
    while let Some(line) = lines.next() {
        let trimmed = line.trim_start();
        if let Some(rest) = trimmed.strip_prefix("\u{60}\u{60}\u{60}") {
            let mut body = String::new();
            let mut closed = false;
            for inner in lines.by_ref() {
                if inner.trim_start().starts_with("\u{60}\u{60}\u{60}") {
                    closed = true;
                    break;
                }
                body.push_str(inner);
                body.push('\n');
            }
            if !closed {
                plain.push_str(line);
                plain.push('\n');
                plain.push_str(&body);
                continue;
            }
            if !plain.is_empty() {
                out.push(Segment::Text(std::mem::take(&mut plain)));
            }
            out.push(Segment::Code { lang: rest.trim().to_string(), body });
        } else {
            plain.push_str(line);
            plain.push('\n');
        }
    }
    if !plain.trim().is_empty() {
        out.push(Segment::Text(plain));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{split_fences, Segment};

    #[test]
    fn 认围栏代码块并保留语言() {
        let text = "先看代码：\n\u{60}\u{60}\u{60}rust\nfn main() {}\n\u{60}\u{60}\u{60}\n结束";
        let segs = split_fences(text);
        assert_eq!(segs.len(), 3);
        assert!(matches!(&segs[1], Segment::Code { lang, body } if lang == "rust" && body.contains("fn main")));
    }

    #[test]
    fn 未闭合的围栏按文本处理() {
        let segs = split_fences("\u{60}\u{60}\u{60}rust\n没闭合");
        assert!(segs.iter().all(|s| matches!(s, Segment::Text(_))));
    }

    #[test]
    fn 纯文本就是一段() {
        let segs = split_fences("你好");
        assert_eq!(segs.len(), 1);
        assert!(matches!(&segs[0], Segment::Text(_)));
    }
}
