//! 转录区（画布内的消息流）。
//!
//! 空态：hero 图标 64×64 + 「今天想构建点什么？」（几何照 Web DOM）。
//! 有内容：按消息顺序往下排；角色标签 11px 用 ink-faint，正文 13.5px 用 ink。
//!
//! 正文里认一种 markdown 元素：围栏代码块（三个反引号 + 语言）。代码块画成
//! 「头部条 + 等宽正文」，颜色用令牌 code-header-bg / code-bg——Web 侧会话里的代码块
//! 就是这个两段结构。其余 markdown（标题/列表/加粗/行内代码）暂时按纯文本画，
//! 属于已知偏差，等转录真的会显示真实模型输出时再补。
//!
//! 换行交给 egui 的 galley（painter.layout），不自己数字数。

use eframe::egui::{self, pos2, vec2, Align2, Color32, FontFamily, FontId, Rect};

use crate::assets::Assets;
use crate::shell::{text, text_center};
use crate::state::Snapshot;
use crate::theme::{self, Theme};

/// 消息区左右内边距：DOM 里空态块是 292..813，正文与之对齐
const TEXT_X: f32 = 320.0;
const TEXT_WRAP: f32 = 470.0;
const BODY_SIZE: f32 = 13.5;
const LABEL_SIZE: f32 = 11.0;
const CODE_SIZE: f32 = 12.5;
const CODE_HEADER_H: f32 = 22.0;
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
        y = block(painter, t, y, canvas, message.role.label(), &message.text, ink, faint);
    }
    if !snap.streaming.trim().is_empty() {
        // 流式中的助手文本：标签加个尾巴，表示还在写
        block(painter, t, y, canvas, "Pi ·", &snap.streaming, ink, faint);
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
    t: &Theme,
    y: f32,
    canvas: Rect,
    label: &str,
    body: &str,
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
    let mut y = y + LABEL_SIZE + 6.0;
    for segment in split_fences(body) {
        if y > canvas.bottom() - 40.0 {
            break;
        }
        match segment {
            Segment::Text(text) => {
                let galley = painter.layout(
                    text,
                    FontId::new(BODY_SIZE, FontFamily::Proportional),
                    ink,
                    TEXT_WRAP,
                );
                let height = galley.size().y;
                painter.galley(pos2(TEXT_X, y), galley, ink);
                y += height + 8.0;
            }
            Segment::Code { lang, body } => {
                y = code_block(painter, t, TEXT_X, y, TEXT_WRAP, &lang, &body);
            }
        }
    }
    y + BLOCK_GAP
}

fn code_block(painter: &egui::Painter, t: &Theme, x: f32, y: f32, w: f32, lang: &str, body: &str) -> f32 {
    let p = t.palette;
    let galley = painter.layout(
        body.trim_end().to_string(),
        FontId::new(CODE_SIZE, FontFamily::Monospace),
        theme::color(p.ink),
        w - 16.0,
    );
    let total = CODE_HEADER_H + galley.size().y + 16.0;
    let rect = Rect::from_min_size(pos2(x, y), vec2(w, total));
    painter.rect_filled(rect, theme::corner(8.0), theme::color(p.code_bg));
    let header = Rect::from_min_size(pos2(x, y), vec2(w, CODE_HEADER_H));
    painter.rect_filled(header, theme::corner(8.0), theme::color(p.code_header_bg));
    text(
        painter,
        x + 8.0,
        y + 6.0,
        10.5,
        theme::color(p.ink_muted),
        if lang.is_empty() { "code" } else { lang },
    );
    text(
        painter,
        x + w - 26.0,
        y + 6.0,
        10.5,
        theme::color(p.ink_faint),
        "复制",
    );
    painter.galley(pos2(x + 8.0, y + CODE_HEADER_H + 8.0), galley, theme::color(p.ink));
    painter.rect_stroke(
        rect,
        theme::corner(8.0),
        egui::Stroke::new(1.0, theme::color(p.border_subtle)),
        egui::StrokeKind::Inside,
    );
    y + total + 8.0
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
            // 找闭合围栏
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
            out.push(Segment::Code {
                lang: rest.trim().to_string(),
                body,
            });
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
        let text = "\u{60}\u{60}\u{60}rust\n没闭合";
        let segs = split_fences(text);
        assert!(segments_are_text(&segs));
    }

    #[test]
    fn 纯文本就是一段() {
        let segs = split_fences("你好");
        assert_eq!(segs.len(), 1);
        assert!(segments_are_text(&segs));
    }

    fn segments_are_text(segs: &[Segment]) -> bool {
        segs.iter().all(|s| matches!(s, Segment::Text(_)))
    }
}
