//! 右栏面板：图标栏每一项各管一块信息。
//!
//! 图标的名字是**从 svg 路径推出来的**（icons.rs 里的 path 是我们唯一有的语义线索），
//! 推不出的就按「它显示的内容」命名并在 README 里注明。宁可名字朴素，也别把面板做成空壳。
//!
//! 全部面板共用一套排版约定：标题 11px 粗体 + 每行 11px、行高 18、右侧对齐数值。
//! 数据一律来自 Snapshot / egui 临时数据里已有的东西，这一层不做任何 IO（除了 journal 摘要）。

use eframe::egui::{self, pos2, vec2, Rect};

use crate::shell::text;
use crate::state::Snapshot;
use crate::theme::{self, Theme};

/// 面板需要的、但不在 Snapshot 里的运行时信息（main 每帧写进 egui 临时数据）
#[derive(Clone, Debug, Default)]
pub struct PanelInfo {
    pub pid: u32,
    pub session_dir: String,
    pub kernel: String,
    /// 转录统计：(块数, 总高)
    pub blocks: usize,
    pub total_h: f32,
    /// 最近事件（新的在前）
    pub recent_events: Vec<String>,
}

pub fn info_id() -> egui::Id {
    egui::Id::new("rpiforge-panel-info")
}

/// 图标栏下标 → 面板名。下标从 DOM 的 y 坐标顺序来（83/121/159/… 每项 38）：
///   1 文件 / 2 搜索 / 3 任务（控制面状态）/ 4 Git / 5 事件 / 6 历史 / 7 工具 / 8 进程 / 9 渲染 / 10 扩展 / 11 模型
pub fn label(index: usize) -> &'static str {
    match index {
        0 => "新建",
        1 => "文件",
        2 => "搜索",
        3 => "任务",
        4 => "Git",
        5 => "事件",
        6 => "历史",
        7 => "工具",
        8 => "进程",
        9 => "渲染",
        10 => "扩展",
        11 => "模型",
        _ => "面板",
    }
}

pub fn draw(
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    t: &Theme,
    rect: Rect,
    index: usize,
    snap: &Snapshot,
) {
    let p = t.palette;
    let ink = theme::color(p.ink);
    let muted = theme::color(p.ink_muted);
    let faint = theme::color(p.ink_faint);
    let info: PanelInfo = ui
        .ctx()
        .data(|d| d.get_temp(info_id()))
        .unwrap_or_default();

    let left = rect.left() + 12.0;
    let mut y = rect.top() + 10.0;
    text(painter, left, y, 11.0, ink, label(index));
    y += 22.0;

    // 行渲染：左边标签、右边数值
    let mut row = |name: &str, value: &str, color: egui::Color32, y: &mut f32| {
        text(painter, left, *y, 11.0, muted, name);
        let width = value.chars().count() as f32 * 6.2;
        text(painter, rect.right() - width - 12.0, *y, 11.0, color, value);
        *y += 18.0;
    };

    match index {
        3 => {
            // 控制面状态：一眼看清当前用什么模型、什么档位、什么权限
            let model = snap
                .control
                .model
                .as_ref()
                .map(|m| m.model.clone())
                .unwrap_or_else(|| "（未回读）".to_string());
            row("模型", &model, ink, &mut y);
            row(
                "思考",
                crate::controls::level_label(&snap.control.thinking),
                ink,
                &mut y,
            );
            row("权限", snap.control.io_tier.label(), ink, &mut y);
            row(
                "计划模式",
                if snap.control.plan_mode { "开" } else { "关" },
                if snap.control.plan_mode { theme::color(p.accent) } else { faint },
                &mut y,
            );
            row(
                "协作",
                if snap.control.collab { "开（内核无此命令）" } else { "关" },
                faint,
                &mut y,
            );
            if let Some(context) = snap.control.context {
                row(
                    "上下文",
                    &format!("{:.1}k / {}k", context.tokens as f64 / 1000.0, context.window / 1000),
                    muted,
                    &mut y,
                );
            }
            y += 6.0;
            text(painter, left, y, 10.5, faint, &format!("待批准 {} 条", snap.control.pending_io.len()));
            for pending in snap.control.pending_io.iter().take(4) {
                y += 18.0;
                text(painter, left + 8.0, y, 10.5, muted, &crate::controls::shorten_path(&pending.summary));
                let allow = Rect::from_min_size(pos2(rect.right() - 96.0, y - 3.0), vec2(40.0, 16.0));
                let deny = Rect::from_min_size(pos2(rect.right() - 50.0, y - 3.0), vec2(40.0, 16.0));
                painter.rect_filled(allow, theme::corner(4.0), theme::color(p.accent_soft));
                painter.rect_filled(deny, theme::corner(4.0), theme::color(p.bg_selected));
                text(painter, allow.left() + 8.0, allow.top() + 1.0, 10.5, theme::color(p.accent_strong), "允许");
                text(painter, deny.left() + 8.0, deny.top() + 1.0, 10.5, theme::color(p.ink_muted), "拒绝");
                if ui.interact(allow, egui::Id::new(("panel-allow", pending.id.as_str())), egui::Sense::click()).clicked() {
                    ui.ctx().data_mut(|d| {
                        d.insert_temp(egui::Id::new("rpiforge-io-answer"), (pending.id.clone(), true))
                    });
                }
                if ui.interact(deny, egui::Id::new(("panel-deny", pending.id.as_str())), egui::Sense::click()).clicked() {
                    ui.ctx().data_mut(|d| {
                        d.insert_temp(egui::Id::new("rpiforge-io-answer"), (pending.id.clone(), false))
                    });
                }
            }
        }
        5 => {
            // 事件流：最近收到什么（排障先看这个）
            text(painter, left, y, 11.0, faint, &format!("共 {} 条，最近：", snap.events));
            y += 18.0;
            for event in info.recent_events.iter().take(14) {
                text(painter, left + 8.0, y, 10.5, muted, event);
                y += 16.0;
            }
        }
        6 => {
            // 历史：壳下发过的命令统计
            let summary = crate::journal::summarize(std::path::Path::new(&info.session_dir));
            text(painter, left, y, 11.0, muted, &summary);
            y += 22.0;
            text(painter, left, y, 10.5, faint, "journal/commands.jsonl");
        }
        7 => {
            // 工具：内核当前生效的工具集（计划模式就是它的子集）
            text(painter, left, y, 11.0, faint, "生效中");
            y += 18.0;
            for tool in snap.control.active_tools.iter() {
                text(painter, left + 8.0, y, 10.5, muted, tool);
                y += 16.0;
            }
            y += 8.0;
            text(painter, left, y, 11.0, faint, &format!("内核共声明 {} 个", snap.control.all_tools.len()));
        }
        8 => {
            // 进程：壳与内核进程、目录、事件数
            row("壳 PID", &info.pid.to_string(), muted, &mut y);
            row("事件", &snap.events.to_string(), muted, &mut y);
            y += 4.0;
            text(painter, left, y, 10.5, faint, "内核");
            y += 16.0;
            text(painter, left + 8.0, y, 10.5, muted, &crate::git::shorten(&info.kernel, 44));
            y += 16.0;
            text(painter, left, y, 10.5, faint, "会话目录");
            y += 16.0;
            text(painter, left + 8.0, y, 10.5, muted, &crate::git::shorten(&info.session_dir, 44));
        }
        9 => {
            // 渲染：转录缓存规模（性能排障）
            row("消息", &snap.message_count().to_string(), muted, &mut y);
            row("排版块", &info.blocks.to_string(), muted, &mut y);
            row("总高", &format!("{:.0}px", info.total_h), muted, &mut y);
            row("revision", &snap.revision.to_string(), faint, &mut y);
            row("流式中", if snap.running() { "是" } else { "否" }, faint, &mut y);
        }
        10 => {
            // 扩展：壳对外提供的桌面工具（都是我们自己实现的，没有空壳）
            text(painter, left, y, 11.0, faint, "桌面工具");
            y += 18.0;
            for tool in ["desktop_open_url", "desktop_clipboard_read", "desktop_clipboard_write", "desktop_notify"] {
                text(painter, left + 8.0, y, 10.5, muted, tool);
                y += 16.0;
            }
            y += 8.0;
            text(painter, left, y, 10.5, faint, "文件 IO：由权限档位控制（见任务面板）");
        }
        11 => {
            // 模型：内核给的可选模型清单
            let active = snap.control.model.as_ref().map(|m| m.model.clone()).unwrap_or_default();
            text(painter, left, y, 11.0, faint, &format!("共 {} 个可选", snap.control.models.len()));
            y += 18.0;
            for model in snap.control.models.iter().take(12) {
                let is_active = model.model_id == active;
                let color = if is_active { theme::color(p.accent) } else { muted };
                let mark = if is_active { "* " } else { "  " };
                text(painter, left, y, 10.5, color, &format!("{mark}{}", crate::git::shorten(&model.name, 26)));
                y += 16.0;
            }
        }
        _ => {
            text(painter, left, y, 10.5, faint, "该面板还没做（见 docs/decisions/0004-ui-scope.md）");
        }
    }
    let _ = vec2(0.0, 0.0);
    let _ = pos2(0.0, 0.0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 图标栏下标都映射到面板名() {
        for index in 0..=11 {
            assert!(!label(index).is_empty(), "{index} 没名字");
        }
        assert_eq!(label(1), "文件");
        assert_eq!(label(4), "Git");
        assert_ne!(label(12), "");
    }
}
