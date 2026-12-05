//! 右侧图标栏（aside 内的 nav，x 845..890，宽 44）。
//!
//! 几何来自 DOM 实测：
//! - nav 846,36 44×844；按钮水平居中（x = 846 + (44-36)/2 = 849.5）
//! - 顶部一个 32×32 @(851.5,40)，下面是 36×36 的项，间距 38：y = 83,121,159,…
//!   两组之间有空档（387 之后跳到 432），这里按「同一列、按 y 命中」处理，不硬编码页码
//! - 选中项：36×36 圆角 6 的 bg-selected 底 + 左缘 2×24 强调色指示条 @(845.5, y+6)
//!
//! 图标本身由 icons.rs 统一画；这里只负责命中区、选中底与指示条。

use eframe::egui::{self, pos2, vec2, Rect};

use crate::theme::{self, Theme};

pub const RAIL_X: f32 = 845.0;
pub const RAIL_W: f32 = 44.0;

/// 顶部按钮与列表项的几何（DOM 实测）
const TOP: (f32, f32, f32) = (851.5, 40.0, 32.0);
const ITEM_X: f32 = 849.5;
const ITEM_SIZE: f32 = 36.0;
const ITEM_TOPS: [f32; 12] = [83.0, 121.0, 159.0, 197.0, 235.0, 273.0, 311.0, 349.0, 387.0, 432.0, 470.0, 508.0];

pub(crate) fn rect_at_shift(index: usize, shift: f32) -> Rect {
    let rect = rect_at(index);
    Rect::from_min_size(pos2(rect.left() + shift, rect.top()), rect.size())
}

pub(crate) fn rect_at(index: usize) -> Rect {
    if index == 0 {
        let (x, y, s) = TOP;
        return Rect::from_min_size(pos2(x, y), vec2(s, s));
    }
    let top = ITEM_TOPS
        .get(index - 1)
        .copied()
        .unwrap_or(83.0 + (index as f32 - 1.0) * 38.0);
    Rect::from_min_size(pos2(ITEM_X, top), vec2(ITEM_SIZE, ITEM_SIZE))
}

/// 命中测试：返回被点到/悬停的项下标。
pub fn hit(ui: &egui::Ui) -> Option<usize> {
    hit_shifted(ui, 0.0)
}

pub fn hit_shifted(ui: &egui::Ui, shift: f32) -> Option<usize> {
    let pos = ui.input(|i| i.pointer.interact_pos())?;
    if !ui.input(|i| i.pointer.any_click()) {
        return None;
    }
    (0..=ITEM_TOPS.len()).find(|index| rect_at_shift(*index, shift).contains(pos))
}

#[cfg(test)]
mod tests {
    use super::rect_at;

    #[test]
    fn 右栏命中区按_dom_网格排列且互不重叠() {
        let top = rect_at(0);
        assert_eq!((top.min.x, top.min.y, top.width()), (851.5, 40.0, 32.0));
        // 选中项（默认 index 1）必须正好在原设计稿的 y=83 上，否则金图指示条会挪位
        let item = rect_at(1);
        assert_eq!((item.min.x, item.min.y, item.width(), item.height()), (849.5, 83.0, 36.0, 36.0));
        // 相邻项不重叠（间距 38 > 36）
        for i in 1..6 {
            let a = rect_at(i);
            let b = rect_at(i + 1);
            assert!(a.max.y <= b.min.y, "第 {i} 与 {} 项重叠", i + 1);
        }
    }
}

pub fn draw(painter: &egui::Painter, t: &Theme, active: usize) {
    draw_shifted(painter, t, active, 0.0);
}

pub fn draw_shifted(painter: &egui::Painter, t: &Theme, active: usize, shift: f32) {
    let p = t.palette;
    let selected = rect_at_shift(active, shift);
    painter.rect_filled(selected, theme::corner(6.0), theme::color(p.bg_selected));
    // 指示条贴在 nav 左缘，垂直居中于选中项
    painter.rect_filled(
        Rect::from_min_size(pos2(845.5 + shift, selected.center().y - 12.0), vec2(2.0, 24.0)),
        theme::corner(1.0),
        theme::color(p.accent),
    );
}
