//! Composer：状态行 + 输入卡 + 卡内工具行 + 底部工具条。
//!
//! 数字全部来自 Web 侧 DOM 快照（capture --dom / --js）：
//! - 状态行 (292,457) 475×22：danger 图标 13×13 @(296,459)、主文 @315、附注 @559
//! - 输入卡 (292,487) 521×80 r16，textarea 占位文本 @(310,501) fs15
//! - 卡内工具行 y529：28×28 按钮 @306/@338/@739，圆形发送键 @(785,543) r14
//! - 底部工具条 (292,575) 521×36：6 个 h28 按钮，标签与图标由 icons.rs 统一渲染
//!
//! 两种状态由内核连接态驱动（state.rs 的 Engine）：
//! - Connecting / Failed：发不出消息 → 灰发送键 + 「发送已停用」附注（这就是金图基线）
//! - Ready：状态行改成「引擎已就绪 · 模型名」，附注消失，发送键用强调色
//! 输入框本身还不接受键盘（下一步），所以 Ready 也只是「看起来能发」。

use eframe::egui::{self, pos2, vec2, Color32, Rect};

use crate::shell::text;
use crate::state::{Engine, Snapshot};
use crate::theme::{self, Theme};

pub fn draw(painter: &egui::Painter, t: &Theme, snap: &Snapshot) {
    let p = t.palette;
    let faint = theme::color(p.ink_faint);
    let soft_line = theme::color(p.border_subtle);

    // ---- 状态行 ----
    // Web 侧「启动中」这一行本来就是 danger 色（图标 + 文字），只有就绪后才是中性色；
    // 这里跟着 Web 走，否则金图基线会漂。
    let failed = matches!(snap.engine, Engine::Failed { .. });
    let connecting = matches!(snap.engine, Engine::Connecting);
    let accent = theme::color(p.danger);
    let mark = if failed || connecting { accent } else { theme::color(p.ink_faint) };
    painter.circle_stroke(pos2(302.5, 465.5), 5.5, egui::Stroke::new(1.0, mark));
    painter.line_segment([pos2(302.5, 462.0), pos2(302.5, 466.0)], egui::Stroke::new(1.0, mark));
    painter.circle_filled(pos2(302.5, 469.0), 0.7, mark);
    // y 由墨迹探针校准：LEFT_TOP 落笔后实际墨迹比 web 高 1.5px（web 墨迹顶 460.0）
    let color = if failed || connecting { accent } else { theme::color(p.ink_muted) };
    text(painter, 315.0, 458.5, 12.0, color, &snap.status_line());
    if !snap.is_ready() {
        text(painter, 559.0, 459.5, 12.0, faint, "（发送已停用；引擎恢复后自动可用）");
    }

    // ---- 输入卡 ----
    let card = Rect::from_min_size(pos2(292.0, 487.0), vec2(521.0, 80.0));
    painter.rect_filled(card, theme::corner(16.0), theme::color(p.bg_elevated));
    painter.rect_stroke(card, theme::corner(16.0), egui::Stroke::new(1.0, soft_line), egui::StrokeKind::Inside);
    text(painter, 310.0, 501.0, 15.0, faint, "问点什么，或者描述你想构建的东西…（@ 引用文件）");

    // ---- 卡内工具行 ----
    for x in [306.0f32, 338.0, 739.0] {
        painter.rect_stroke(
            Rect::from_min_size(pos2(x, 529.0), vec2(28.0, 28.0)),
            theme::corner(6.0),
            egui::Stroke::new(1.0, soft_line),
            egui::StrokeKind::Inside,
        );
    }
    // 11px 小字：试过按墨迹探针 +1.5 对齐 web，SSIM 反而 -0.0005，保持原值（AA 差异大于位置差）
    text(painter, 370.0, 535.0, 11.0, faint, "Enter 发送 · Shift + Enter 换行 · @ 引用文件 · 拖拽添加");
    // 发送键：就绪用强调色（带白色箭头），否则灰底（DOM 量到的 #e9e9e5）
    if snap.is_ready() {
        let accent = theme::color(p.accent);
        painter.circle_filled(pos2(785.0, 543.0), 14.0, accent);
        painter.line_segment([pos2(785.0, 548.0), pos2(785.0, 538.0)], egui::Stroke::new(1.6, Color32::WHITE));
        painter.line_segment([pos2(781.5, 541.5), pos2(785.0, 538.0)], egui::Stroke::new(1.6, Color32::WHITE));
        painter.line_segment([pos2(788.5, 541.5), pos2(785.0, 538.0)], egui::Stroke::new(1.6, Color32::WHITE));
    } else {
        painter.circle_filled(pos2(785.0, 543.0), 14.0, Color32::from_rgb(0xe9, 0xe9, 0xe5));
    }

    // ---- 底部工具条 ----
    for (x, w) in [(294.0f32, 40.0f32), (336.0, 25.0), (363.0, 40.0), (405.0, 28.0), (435.0, 28.0), (465.0, 28.0)] {
        painter.rect_stroke(
            Rect::from_min_size(pos2(x, 579.0), vec2(w, 28.0)),
            theme::corner(6.0),
            egui::Stroke::new(1.0, soft_line),
            egui::StrokeKind::Inside,
        );
    }
}
