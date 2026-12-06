//! 转录区（画布内的消息流）：虚拟化 + 排版缓存 + 滚动。
//!
//! 三件事，都是为了「消息多了也不掉帧」：
//! 1. **排版缓存**：每条消息的排版结果只算一次（markdown 解析 + 逐词 galley），
//!    之后每帧只按 y 画。galley 是转录里最贵的东西。
//! 2. **可视裁剪**：只画与可视窗口相交的块。屏幕里最多十几条，其余连 Shape 都不生成。
//! 3. **O(1) 快照**：消息存 Arc，每帧克隆只拷指针（见 state.rs）。
//!
//! 缓存失效条件：消息数/内容版本变了（revision）、换行宽度变了（窗口大小）。
//! 流式文本不进缓存——它每帧都在变，缓存反而更慢。

use std::sync::Arc;

use eframe::egui::{self, pos2, vec2, Align2, Color32, FontFamily, FontId, Galley, Rect};

use crate::assets::Assets;
use crate::markdown as md;
use crate::shell::{bold_family, text, text_center};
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
    pub wheel: f32,
    pub to_end: bool,
    pub to_home: bool,
}

/// 一个已排好版的绘制单元：相对块的坐标 + galley + 颜色。
#[derive(Clone)]
struct Item {
    x: f32,
    y: f32,
    galley: Arc<Galley>,
    color: Color32,
}

enum Piece {
    Rich { y: f32, h: f32, items: Vec<Item> },
    Code { y: f32, h: f32, lang: String, body: String, lines: Vec<Item> },
    /// 一次工具调用：默认一行摘要，点开看完整参数与结果
    Tool {
        y: f32,
        h: f32,
        name: String,
        expanded: bool,
        is_error: bool,
        hit: Rect,
        items: Vec<Item>,
    },
}

struct Block {
    y: f32,
    h: f32,
    label: String,
    pieces: Vec<Piece>,
}

/// 展开状态（块下标, 调用下标）的集合，影响缓存键
fn expand_sum(expanded: &[(usize, usize)]) -> u64 {
    expanded.iter().map(|(block, call)| (*block as u64) * 1000 + *call as u64 + 1).sum()
}

/// 转录视图状态：缓存 + 滚动位置。放在 App 里，跟着窗口活。
pub struct View {
    blocks: Vec<Block>,
    total_h: f32,
    key: Option<(u64, usize, i32, u64)>,
    /// 哪些工具调用被点开了（块下标, 调用下标）
    pub expanded_calls: Vec<(usize, usize)>,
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
            expanded_calls: Vec::new(),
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

    pub fn stats(&self) -> (usize, f32) {
        (self.blocks.len(), self.total_h)
    }

    /// 工具调用行的命中区：返回 (rect, 块下标, 调用下标)
    fn tool_rows(&self, top: f32) -> Vec<(Rect, usize, usize)> {
        let mut out = Vec::new();
        for (block_index, block) in self.blocks.iter().enumerate() {
            let mut call_index = 0;
            for piece in &block.pieces {
                if let Piece::Tool { y, h, .. } = piece {
                    out.push((
                        Rect::from_min_size(
                            pos2(TEXT_X, top + block.y + y),
                            vec2(TEXT_WRAP, *h),
                        ),
                        block_index,
                        call_index,
                    ));
                    call_index += 1;
                }
            }
        }
        out
    }

    /// 代码块命中区（复制按钮）：块顶 + 片段内偏移，返回 (rect, 该块正文)
    fn code_buttons(&self, top: f32) -> Vec<(Rect, String)> {
        let mut out = Vec::new();
        for block in &self.blocks {
            for piece in &block.pieces {
                if let Piece::Code { y, lang, body, .. } = piece {
                    let _ = lang;
                    let rect = Rect::from_min_size(
                        pos2(TEXT_X + TEXT_WRAP - 34.0, top + block.y + y + 3.0),
                        vec2(30.0, 16.0),
                    );
                    out.push((rect, body.clone()));
                }
            }
        }
        out
    }
}

pub fn draw(
    ui: &mut egui::Ui,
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
        draw_empty(painter, t, assets, canvas, snap);
        return;
    }

    let ink = theme::color(t.palette.ink);
    let faint = theme::color(t.palette.ink_faint);
    // 换行宽度跟着画布走：右栏被拖宽时正文要跟着变窄，不能顶出去
    let wrap = (canvas.width() - 2.0 * 28.0).clamp(320.0, TEXT_WRAP);
    // 思考开关也进缓存键：切开关必然要重排
    let show_thinking = snap.control.show_thinking;
    let key = (
        snap.revision,
        snap.message_count(),
        wrap as i32,
        expand_sum(&view.expanded_calls) ^ if show_thinking { 1u64 << 62 } else { 0 },
    );
    if !opts.cache || view.key != Some(key) {
        view.blocks.clear();
        let mut y = 0.0;
        for (index, message) in snap.messages.iter().enumerate() {
            // 关掉渲染时传空串：事件照收照存，只是不画
            let thinking = if show_thinking { message.thinking.as_str() } else { "" };
            let block = layout_block(
                painter,
                t,
                y,
                message.role.label(),
                &message.text,
                thinking,
                &message.calls,
                index,
                &view.expanded_calls,
                wrap,
            );
            y = block.y + block.h;
            view.blocks.push(block);
        }
        view.total_h = y;
        view.key = Some(key);
    }
    view.viewport_h = canvas.height();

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

    // 复制反馈要的时钟与状态（画代码块时就要用，所以放在循环之前）
    let now = ui.input(|i| i.time);
    let copied_until_time = ui
        .ctx()
        .data(|d| d.get_temp::<(usize, f64)>(egui::Id::new("rpiforge-copied")))
        .map(|(_, at)| at)
        .unwrap_or(0.0);
    let clipped = painter.with_clip_rect(canvas);
    let top = canvas.top() + TOP_PAD - view.scroll;
    let bottom = canvas.bottom();
    for block in &view.blocks {
        let by0 = top + block.y;
        let by1 = by0 + block.h;
        if opts.cull && (by0 >= bottom || by1 <= canvas.top()) {
            if opts.cull {
                continue;
            }
        }
        // 角色标签用真粗体：正文 / 工具行 / 标签三层才分得开
        clipped.text(
            pos2(TEXT_X, by0),
            Align2::LEFT_TOP,
            &block.label,
            FontId::new(LABEL_SIZE, bold_family()),
            faint,
        );
        for piece in &block.pieces {
            match piece {
                Piece::Rich { y, items, .. } => {
                    for item in items {
                        clipped.galley(
                            pos2(TEXT_X + item.x, by0 + y + item.y),
                            item.galley.clone(),
                            item.color,
                        );
                    }
                }
                Piece::Code { y, lang, lines, .. } => {
                    // 复制反馈：刚点过的那一块在 2 秒内显示「已复制」
                    let heading = if copied_until_time > now { "已复制" } else { "复制" };
                    paint_code(&clipped, t, TEXT_X, by0 + y, wrap, lang, heading, lines);
                }
                Piece::Tool { y, name, expanded, is_error, hit, items, .. } => {
                    let marker = if *expanded {
                        "\u{25BE}"
                    } else if *is_error {
                        "\u{25B8}"
                    } else {
                        "\u{25B8}"
                    };
                    clipped.text(
                        pos2(TEXT_X + hit.left(), by0 + y + hit.top()),
                        Align2::LEFT_TOP,
                        marker,
                        FontId::new(11.5, FontFamily::Proportional),
                        faint,
                    );
                    let _ = name;
                    for item in items {
                        clipped.galley(
                            pos2(TEXT_X + item.x, by0 + y + item.y),
                            item.galley.clone(),
                            item.color,
                        );
                    }
                }
            }
        }
    }

    // ---- 转录内搜索（Ctrl+F）----
    let find_key = egui::Id::new("rpiforge-find-open");
    let find_open: bool = ui.ctx().data(|d| d.get_temp(find_key)).unwrap_or(false);
    if ui.input(|i| i.key_pressed(egui::Key::F) && (i.modifiers.command || i.modifiers.ctrl)) {
        ui.ctx().data_mut(|d| d.insert_temp(find_key, !find_open));
    }
    let find_open: bool = ui.ctx().data(|d| d.get_temp(find_key)).unwrap_or(false);
    if find_open {
        let query_key = egui::Id::new("rpiforge-find-query");
        let mut query: String = ui.ctx().data(|d| d.get_temp(query_key)).unwrap_or_default();
        let box_rect = Rect::from_min_size(pos2(canvas.right() - 268.0, canvas.top() + 8.0), vec2(256.0, 28.0));
        crate::shell::soft_shadow(&clipped, box_rect, 8.0, 2.0, 8.0, 2);
        clipped.rect_filled(box_rect, theme::corner(8.0), theme::color(t.palette.bg_elevated));
        clipped.rect_stroke(box_rect, theme::corner(8.0), egui::Stroke::new(1.0, theme::color(t.palette.border)), egui::StrokeKind::Inside);
        let edit_rect = Rect::from_min_size(pos2(box_rect.left() + 8.0, box_rect.top() + 4.0), vec2(box_rect.width() - 76.0, 20.0));
        ui.put(
            edit_rect,
            egui::TextEdit::singleline(&mut query)
                .frame(egui::Frame::NONE)
                .font(egui::FontId::new(12.0, FontFamily::Proportional))
                .text_color(ink)
                .margin(egui::Margin::symmetric(0, 0)),
        );
        let needle = query.trim().to_lowercase();
        let matches: Vec<usize> = snap
            .messages
            .iter()
            .enumerate()
            .filter(|(_, message)| !needle.is_empty() && message.text.to_lowercase().contains(&needle))
            .map(|(index, _)| index)
            .collect();
        let current_key = egui::Id::new("rpiforge-find-current");
        let mut current: usize = ui.ctx().data(|d| d.get_temp(current_key)).unwrap_or(0);
        current = current.min(matches.len().saturating_sub(1));
        // 命中块画一层强调底，当前命中的那一条跳过去
        for (order, index) in matches.iter().enumerate() {
            if let Some(block) = view.blocks.get(*index) {
                let color = if order == current {
                    egui::Color32::from_rgba_unmultiplied(37, 99, 235, 40)
                } else {
                    egui::Color32::from_rgba_unmultiplied(37, 99, 235, 18)
                };
                clipped.rect_filled(
                    Rect::from_min_size(pos2(TEXT_X - 6.0, top + block.y - 2.0), vec2(TEXT_WRAP + 12.0, block.h)),
                    theme::corner(4.0),
                    color,
                );
            }
        }
        if ui.input(|i| i.key_pressed(egui::Key::Enter)) && !matches.is_empty() {
            current = (current + 1) % matches.len();
            if let Some(block) = view.blocks.get(matches[current]) {
                view.scroll = (top_index(view, block) - 40.0).max(0.0);
                view.follow = false;
            }
        }
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            ui.ctx().data_mut(|d| d.insert_temp(find_key, false));
        }
        let status = if needle.is_empty() {
            "输入关键词".to_string()
        } else {
            format!("{}/{}", if matches.is_empty() { 0 } else { current + 1 }, matches.len())
        };
        text(&clipped, box_rect.right() - 62.0, box_rect.top() + 8.0, 11.0, faint, &status);
        ui.ctx().data_mut(|d| {
            d.insert_temp(query_key, query);
            d.insert_temp(current_key, current);
        });
    }

    // 滚动条：内容超出视口才画（空态/不滚动的基线帧没有这条）
    if max_scroll > 0.0 {
        let track = canvas.height();
        let thumb_h = (track * track / (view.total_h + TOP_PAD)).max(28.0);
        let position = if max_scroll > 0.0 { view.scroll / max_scroll } else { 0.0 };
        let y = canvas.top() + (track - thumb_h) * position;
        painter.rect_filled(
            Rect::from_min_size(pos2(canvas.right() - 6.0, y), vec2(3.0, thumb_h)),
            theme::corner(2.0),
            Color32::from_black_alpha(26),
        );
    }

    // 复制按钮：命中即写系统剪贴板（egui 自带），2 秒内显示「已复制」
    for (index, (rect, body)) in view.code_buttons(top).into_iter().enumerate() {
        if !canvas.contains(rect.center()) {
            continue;
        }
        let response = ui.interact(rect, egui::Id::new(("rpiforge-copy", block_id(index))), egui::Sense::click());
        if response.clicked() {
            ui.ctx().copy_text(body);
            ui.ctx()
                .data_mut(|d| d.insert_temp(egui::Id::new("rpiforge-copied"), (index, now + 2.0)));
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(2000));
        }
    }


    // 工具调用行：点一行就展开/收起参数
    for (rect, block_index, call_index) in view.tool_rows(top) {
        if !canvas.contains(rect.center()) {
            continue;
        }
        let response = ui.interact(
            rect,
            egui::Id::new(("rpiforge-tool", block_index, call_index)),
            egui::Sense::click(),
        );
        if response.hovered() {
            painter.rect_filled(
                rect,
                theme::corner(4.0),
                theme::color(t.palette.bg_hover),
            );
        }
        if response.clicked() {
            let key = (block_index, call_index);
            if let Some(index) = view.expanded_calls.iter().position(|item| item == &key) {
                view.expanded_calls.remove(index);
            } else {
                view.expanded_calls.push(key);
            }
            // 展开状态变了要重排：把缓存键作废
            view.key = None;
        }
    }

    // 流式文本：不缓存（每帧都变），保持纯文本排版，避免每帧跑一遍 markdown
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
            // 流式也用 markdown 排版：收尾前后不会「突然变样」（代价是每帧重排一段短文本）
            let (items, _height) = layout_markdown(painter, t, &snap.streaming, 0.0, wrap);
            let body_top = y + LABEL_SIZE + 6.0;
            for item in items {
                clipped.galley(pos2(TEXT_X + item.x, body_top + item.y), item.galley, item.color);
            }
        }
    }
}

fn block_id(index: usize) -> usize {
    index
}

/// 块在转录里的纵向位置（含顶部留白）
fn top_index(view: &View, block: &Block) -> f32 {
    let _ = view;
    block.y
}

/// 排版一条消息：markdown 解析 + 逐词 galley，全部算一次存起来。
fn layout_block(
    painter: &egui::Painter,
    t: &Theme,
    y: f32,
    label: &str,
    body: &str,
    thinking: &str,
    calls: &[crate::state::ToolCall],
    block_index: usize,
    expanded: &[(usize, usize)],
    wrap: f32,
) -> Block {
    let mut pieces = Vec::new();
    let mut cursor = LABEL_SIZE + 6.0;
    // 思考过程排在最前，整体压成淡色：看得见层次，也不抢正文
    if !thinking.trim().is_empty() {
        let faint = theme::color(t.palette.ink_faint);
        let text = crate::itext!("思考：{thinking}");
        let (mut items, h) = layout_markdown(painter, t, &text, cursor, wrap);
        for item in items.iter_mut() {
            item.color = faint;
        }
        pieces.push(Piece::Rich { y: cursor, h, items });
        cursor += h + 8.0;
    }
    for segment in split_fences(body) {
        match segment {
            Segment::Text(text) => {
                let (items, h) = layout_markdown(painter, t, &text, cursor, wrap);
                pieces.push(Piece::Rich { y: cursor, h, items });
                cursor += h + 8.0;
            }
            Segment::Code { lang, body } => {
                let (lines, h) = layout_code(painter, t, &lang, &body);
                pieces.push(Piece::Code { y: cursor, h, lang, body, lines });
                cursor += h + 8.0;
            }
        }
    }
    // 工具调用排在正文之后：默认一行摘要，点开看完整参数
    for (call_index, call) in calls.iter().enumerate() {
        let is_expanded = expanded.iter().any(|(b, c)| *b == block_index && *c == call_index);
        let (items, h) = layout_tool(painter, t, call, is_expanded);
        let hit = Rect::from_min_size(pos2(0.0, cursor), vec2(TEXT_WRAP, h));
        pieces.push(Piece::Tool {
            y: cursor,
            h,
            name: call.name.clone(),
            expanded: is_expanded,
            is_error: call.is_error,
            hit,
            items,
        });
        cursor += h + 6.0;
    }
    Block { y, h: cursor + BLOCK_GAP, label: label.to_string(), pieces }
}

/// 一次工具调用的排版：粗体「工具 name」+ 参数摘要（等宽）；展开时再加完整 JSON。
fn layout_tool(
    painter: &egui::Painter,
    t: &Theme,
    call: &crate::state::ToolCall,
    expanded: bool,
) -> (Vec<Item>, f32) {
    let muted = theme::color(t.palette.ink_muted);
    let faint = theme::color(t.palette.ink_faint);
    let mut items: Vec<Item> = Vec::new();
    let head = painter.layout_no_wrap(
        crate::itext!("工具 {}", call.name),
        FontId::new(11.5, bold_family()),
        muted,
    );
    let head_w = head.size().x;
    items.push(Item { x: 14.0, y: 0.0, galley: head, color: muted });
    let empty = call.args.is_empty() || call.args == "{}" || call.args == "null";
    let mut h = 16.0;
    if !empty && !expanded {
        let preview = truncate(&call.args, 72);
        let galley = painter.layout_no_wrap(preview, FontId::new(11.5, FontFamily::Monospace), faint);
        items.push(Item { x: 14.0 + head_w + 8.0, y: 1.0, galley, color: faint });
    }
    if expanded && !empty {
        let galley = painter.layout(
            call.args.clone(),
            FontId::new(11.5, FontFamily::Monospace),
            faint,
            TEXT_WRAP - 42.0,
        );
        let height = galley.size().y;
        items.push(Item { x: 28.0, y: h + 2.0, galley, color: faint });
        h += height + 6.0;
    }
    // 结果：折叠时一行摘要（✓/✗），展开时全文
    if let Some(result) = &call.result {
        let color = if call.is_error {
            theme::color(t.palette.danger)
        } else {
            theme::color(t.palette.success)
        };
        let mark = if call.is_error { "\u{2717}" } else { "\u{2713}" };
        // 短结果（≤2 行、≤120 字符）折叠时也整段显示：截断反而要多点一下
        let short = result.lines().count() <= 2 && result.chars().count() <= 120;
        let body = if expanded || short { result.clone() } else { truncate(result, 72) };
        let text_value = format!("{mark} {}", body.replace('\n', " "));
        let galley = painter.layout(
            text_value,
            FontId::new(11.5, FontFamily::Monospace),
            color,
            TEXT_WRAP - 42.0,
        );
        let height = galley.size().y;
        items.push(Item { x: 28.0, y: h + 1.0, galley, color });
        h += height + 4.0;
    }
    (items, h)
}

fn truncate(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let head: String = text.chars().take(max).collect();
    format!("{head}…")
}

/// 粗略文本宽度（等宽估算：ASCII 约 7px、CJK 约 13px，按字号缩放）—— 表格列宽用
fn text_width(text: &str, size: f32) -> f32 {
    let scale = size / 13.5;
    text.chars()
        .map(|ch| if (ch as u32) < 0x2e80 { 7.0 } else { 13.0 })
        .sum::<f32>()
        * scale
}

/// markdown 块 → 绘制单元。返回 (items, 总高)。
fn layout_markdown(painter: &egui::Painter, t: &Theme, text: &str, top: f32, wrap: f32) -> (Vec<Item>, f32) {
    let p = t.palette;
    let ink = theme::color(p.ink);
    let muted = theme::color(p.ink_muted);
    let accent = theme::color(p.accent_strong);
    let mut items: Vec<Item> = Vec::new();
    let mut y = 0.0f32;
    for block in md::parse(text) {
        // 表格单独排版：按列宽铺开，表头加粗 + 一条分隔线
        if let md::Block::Table { header, rows } = &block {
            let cols = header
                .len()
                .max(rows.iter().map(|row| row.len()).max().unwrap_or(0))
                .max(1);
            let size = BODY_SIZE;
            let mut widths = vec![0.0f32; cols];
            for row in std::iter::once(header).chain(rows.iter()) {
                for (index, cell) in row.iter().enumerate() {
                    if index < cols {
                        widths[index] = widths[index].max(text_width(cell, size) + 18.0);
                    }
                }
            }
            let line_h = size * 1.6;
            let mut row_y = 0.0f32;
            for (row_index, row) in std::iter::once(header).chain(rows.iter()).enumerate() {
                let mut x = 0.0f32;
                for (index, cell) in row.iter().enumerate() {
                    if index >= cols {
                        break;
                    }
                    let font = if row_index == 0 {
                        FontId::new(size, bold_family())
                    } else {
                        FontId::new(size, FontFamily::Proportional)
                    };
                    let galley = painter.layout_no_wrap(cell.clone(), font, ink);
                    items.push(Item { x, y: top + row_y, galley, color: ink });
                    x += widths[index];
                }
                row_y += line_h;
                if row_index == 0 {
                    // 表头下方的分隔线：用一串横线字符画（不用额外 Shape，保持纯 galley 缓存）
                    let total: f32 = widths.iter().sum();
                    let dashes = (total / 7.0).max(1.0) as usize;
                    let galley = painter.layout_no_wrap("─".repeat(dashes), FontId::new(size - 3.0, FontFamily::Proportional), theme::color(p.ink_faint));
                    items.push(Item { x: 0.0, y: top + row_y - 6.0, galley, color: theme::color(p.ink_faint) });
                }
            }
            y += row_y + 8.0;
            continue;
        }
        let (runs, size, indent, force_bold, color, gap) = match &block {
            md::Block::Heading { level, runs } => {
                let size = match level {
                    1 => 18.0,
                    2 => 15.5,
                    3 => 14.0,
                    _ => 13.5,
                };
                (runs.clone(), size, 0.0, true, ink, 8.0)
            }
            md::Block::Paragraph(runs) => (runs.clone(), BODY_SIZE, 0.0, false, ink, 6.0),
            md::Block::Bullet(bullet_runs) => {
                let mut runs = vec![md::Run::new(md::Style::Plain, "\u{2022}  ")];
                runs.extend(bullet_runs.clone());
                (runs, BODY_SIZE, 2.0, false, ink, 4.0)
            }
            md::Block::Ordered { prefix, runs } => {
                let mut all = vec![md::Run::new(md::Style::Plain, format!("{prefix}  "))];
                all.extend(runs.clone());
                (all, BODY_SIZE, 2.0, false, ink, 4.0)
            }
            md::Block::Quote(runs) => (runs.clone(), BODY_SIZE, 12.0, false, muted, 6.0),
            md::Block::Task { done, runs } => {
                let mark = if *done { "\u{2611}  " } else { "\u{2610}  " };
                let mut all = vec![md::Run::new(md::Style::Plain, mark)];
                all.extend(runs.clone());
                (all, BODY_SIZE, 2.0, false, ink, 4.0)
            }
            // 表格在上面的 if 分支里已经 continue 掉了，这里只是给 match 一个占位
            md::Block::Table { .. } => (Vec::new(), BODY_SIZE, 0.0, false, ink, 6.0),
        };
        // 工具调用行：等宽 + 灰字，和正文区分开（参数是 JSON，比例字体看着很乱）
        let joined: String = runs.iter().map(|run| run.text.as_str()).collect();
        let is_tool = joined.trim_start().starts_with("[调用");
        let (line_items, h) = layout_runs(
            painter,
            &runs,
            wrap,
            if is_tool { size - 0.5 } else { size },
            indent,
            y + top,
            force_bold,
            if is_tool { theme::color(p.ink_muted) } else { color },
            accent,
            is_tool,
        );
        items.extend(line_items);
        y += h + gap;
    }
    (items, y.max(BODY_SIZE))
}

/// 逐词排版：够用的贪心折行（词内不折），粗体/行内代码换字体。
fn layout_runs(
    painter: &egui::Painter,
    runs: &[md::Run],
    width: f32,
    size: f32,
    indent: f32,
    _top: f32,
    force_bold: bool,
    color: Color32,
    code_color: Color32,
    mono: bool,
) -> (Vec<Item>, f32) {
    let mut items: Vec<Item> = Vec::new();
    let line_h = size * 1.55;
    let mut x = indent;
    let mut y = 0.0f32;
    for run in runs {
        let (font, run_color) = if mono {
            (FontId::new(size, FontFamily::Monospace), color)
        } else {
            match run.style {
                md::Style::Code => (FontId::new(size - 0.5, FontFamily::Monospace), code_color),
                md::Style::Bold => (FontId::new(size, bold_family()), color),
                md::Style::Plain if force_bold => (FontId::new(size, bold_family()), color),
                md::Style::Plain => (FontId::new(size, FontFamily::Proportional), color),
            }
        };
        for word in split_words(&run.text) {
            let galley = painter.layout_no_wrap(word.clone(), font.clone(), run_color);
            let w = galley.size().x;
            if x + w > width && x > indent {
                x = indent;
                y += line_h;
            }
            items.push(Item { x, y, galley, color: run_color });
            x += w;
        }
    }
    (items, y + line_h)
}

/// 按「词 + 尾随空格」切，保留空格宽度，避免拼接处粘字。
fn split_words(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    for ch in text.chars() {
        current.push(ch);
        if ch == ' ' || ch == '\t' {
            out.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    if out.is_empty() {
        out.push(String::new());
    }
    out
}

fn layout_code(painter: &egui::Painter, t: &Theme, lang: &str, body: &str) -> (Vec<Item>, f32) {
    let p = t.palette;
    // token 配色：正文 / 关键字 / 字符串 / 注释 / 数字 / 类型 / 函数 / 属性
    let colors = (
        theme::color(p.ink),
        theme::color(p.accent_strong),
        theme::color(p.success),
        theme::color(p.ink_faint),
        theme::color(p.danger),
        theme::color(p.info),
        theme::color(p.accent),
        theme::color(p.ink_muted),
    );
    let line_h = CODE_SIZE * 1.45;
    let mut items: Vec<Item> = Vec::new();
    // diff / patch：按行上色（+绿 -红 @@灰），模型输出补丁时一眼能看出改了什么
    if matches!(lang, "diff" | "patch") {
        let lines: Vec<&str> = body.lines().collect();
        for (row, line) in lines.iter().enumerate() {
            let color = match md::diff_line_kind(line) {
                md::DiffKind::Add => theme::color(p.success),
                md::DiffKind::Remove => theme::color(p.danger),
                md::DiffKind::Hunk => theme::color(p.ink_faint),
                md::DiffKind::Plain => theme::color(p.ink),
            };
            let galley = painter.layout_no_wrap(
                (*line).to_string(),
                FontId::new(CODE_SIZE, FontFamily::Monospace),
                color,
            );
            items.push(Item { x: 0.0, y: row as f32 * line_h, galley, color });
        }
        let rows = lines.len().max(1) as f32;
        return (items, CODE_HEADER_H + rows * line_h + 14.0);
    }
    let tokens = md::highlight(body, lang);
    for (row, line) in tokens.iter().enumerate() {
        let mut x = 0.0f32;
        for token in line {
            let color = match token.kind {
                md::TokenKind::Plain => colors.0,
                md::TokenKind::Keyword => colors.1,
                md::TokenKind::Str => colors.2,
                md::TokenKind::Comment => colors.3,
                md::TokenKind::Number => colors.4,
                md::TokenKind::Type => colors.5,
                md::TokenKind::Function => colors.6,
                md::TokenKind::Attribute => colors.7,
            };
            let galley = painter.layout_no_wrap(
                token.text.clone(),
                FontId::new(CODE_SIZE, FontFamily::Monospace),
                color,
            );
            x += 0.0;
            let w = galley.size().x;
            items.push(Item { x, y: row as f32 * line_h, galley, color });
            x += w;
        }
    }
    let rows = tokens.len().max(1) as f32;
    (items, CODE_HEADER_H + rows * line_h + 14.0)
}

fn paint_code(
    painter: &egui::Painter,
    t: &Theme,
    x: f32,
    y: f32,
    w: f32,
    lang: &str,
    copy_label: &str,
    lines: &[Item],
) {
    let p = t.palette;
    let rows = lines.iter().map(|item| item.y).fold(0.0f32, f32::max) + CODE_SIZE * 1.45;
    let total = CODE_HEADER_H + rows + 14.0;
    let rect = Rect::from_min_size(pos2(x, y), vec2(w, total));
    painter.rect_filled(rect, theme::corner(8.0), theme::color(p.code_bg));
    let header = Rect::from_min_size(pos2(x, y), vec2(w, CODE_HEADER_H));
    painter.rect_filled(header, theme::corner(8.0), theme::color(p.code_header_bg));
    text(painter, x + 8.0, y + 6.0, 10.5, theme::color(p.ink_muted), if lang.is_empty() { "code" } else { lang });
    let copy_color = if copy_label == "已复制" {
        theme::color(p.success)
    } else {
        theme::color(p.ink_faint)
    };
    text(painter, x + w - 34.0, y + 6.0, 10.5, copy_color, copy_label);
    let body_top = y + CODE_HEADER_H + 8.0;
    for item in lines {
        painter.galley(pos2(x + 8.0 + item.x, body_top + item.y), item.galley.clone(), item.color);
    }
    painter.rect_stroke(
        rect,
        theme::corner(8.0),
        egui::Stroke::new(1.0, theme::color(p.border_subtle)),
        egui::StrokeKind::Inside,
    );
}

/// 空态：hero + 一句话。
pub fn draw_empty(
    painter: &egui::Painter,
    t: &Theme,
    assets: &Assets,
    canvas: Rect,
    snap: &Snapshot,
) {
    // 引擎起不来时，别只留一句状态行小字：把原因摊开写在画布中间
    if let crate::state::Engine::Failed { reason } = &snap.engine {
        let card = Rect::from_min_size(
            pos2(canvas.center().x - 240.0, canvas.center().y - 90.0),
            vec2(480.0, 180.0),
        );
        crate::shell::soft_shadow(painter, card, 14.0, 6.0, 16.0, 2);
        painter.rect_filled(card, theme::corner(14.0), theme::color(t.palette.bg_elevated));
        painter.rect_stroke(
            card,
            theme::corner(14.0),
            egui::Stroke::new(1.0, theme::color(t.palette.danger_border)),
            egui::StrokeKind::Inside,
        );
        text(painter, card.left() + 18.0, card.top() + 14.0, 14.0, theme::color(t.palette.danger), "引擎不可用");
        let body = painter.layout(
            reason.clone(),
            FontId::new(12.0, FontFamily::Proportional),
            theme::color(t.palette.ink_muted),
            444.0,
        );
        painter.galley(pos2(card.left() + 18.0, card.top() + 40.0), body, theme::color(t.palette.ink_muted));
        text(
            painter,
            card.left() + 18.0,
            card.bottom() - 26.0,
            11.0,
            theme::color(t.palette.ink_faint),
            "检查 PI_RPI_BINARY / 凭据；原始帧在 .pi/native-session/events.jsonl",
        );
        return;
    }
    let faint = theme::color(t.palette.ink_faint);
    if let Some(logo) = &assets.logo {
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
    use super::{split_fences, split_words, Segment};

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

    #[test]
    fn 分词保留尾随空格() {
        assert_eq!(split_words("ab cd "), vec!["ab ".to_string(), "cd ".to_string()]);
        assert_eq!(split_words(""), vec![String::new()]);
    }
}
