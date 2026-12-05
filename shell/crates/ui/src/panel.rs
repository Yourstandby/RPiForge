//! 右栏面板：对应 PiForge 的 FilePanel 标签（图标栏每一项 = 一个标签）。
//!
//! 标签定义取自 Web 侧 shell/ui/src/components/FilePanel.tsx 的 PANEL_TABS（顺序与图标栏
//! 的 y 坐标一一对应，图标形状也对得上：文件 / 分支 / 地球 / 终端 / 终端方格 / 雷达 /
//! 用户 / 服务器 / 网格 / 拼图 / 机器人）。
//!
//!   1 files · 2 git · 3 browser · 4 processes · 5 terminal · 6 monitor
//!   7 fleet · 8 fabric · 9 orchestrator · 10 plugins · 11 agents
//!
//! files 与 git 由 shell.rs 直接渲染（要 git 数据与交互）；其余在这里。
//! 内核没有的能力（浏览器 / 终端 / 舰队 / 服务网格 / 编排 / 插件 / 子 Agent）一律**明说**，
//! 不画空壳——判据见 docs/decisions/0004-ui-scope.md。

use eframe::egui::{self, Rect};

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
}

pub fn info_id() -> egui::Id {
    egui::Id::new("rpiforge-panel-info")
}

/// 图标栏下标 → 面板名（与 FilePanel 的 PANEL_TABS 一致）
pub fn label(index: usize) -> &'static str {
    match index {
        0 => "新建",
        1 => "文件",
        2 => "Git",
        3 => "浏览器",
        4 => "进程",
        5 => "终端",
        6 => "监控",
        7 => "舰队",
        8 => "服务网格",
        9 => "编排",
        10 => "插件",
        11 => "Agents",
        _ => "面板",
    }
}

/// 内核/壳当前没有这个能力的面板，一句话说清缺什么
fn missing(index: usize) -> &'static str {
    match index {
        3 => "内核没有浏览器能力：外部工具里只有桌面四件（打开链接/剪贴板/提示）",
        5 => "内核有 bash 工具，但没有「终端会话」接口；命令只能由模型通过工具调用执行",
        7 => "舰队（多 agent 并行）需要子 Agent 派生，内核没有对应命令",
        8 => "服务网格：内核没有服务/节点概念",
        9 => "编排：壳里有 orchestrator crate（worktree worker），还没接到界面上",
        10 => "插件：扩展机制（rpi-plugin-sdk）还没接",
        11 => "Agents：子 Agent 面板需要内核的派生与状态事件",
        _ => "该面板还没做（见 docs/decisions/0004-ui-scope.md）",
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
    let info: PanelInfo = ui.ctx().data(|d| d.get_temp(info_id())).unwrap_or_default();

    // 面板内滚动：内容比面板高时用滚轮（每个面板各记一份位置）
    let scroll_key = egui::Id::new(("rpiforge-panel-scroll", index));
    let mut scroll: f32 = ui.ctx().data(|d| d.get_temp(scroll_key)).unwrap_or(0.0);
    if ui.input(|i| i.pointer.hover_pos()).map(|pos| rect.contains(pos)).unwrap_or(false) {
        let wheel = ui.input(|i| i.smooth_scroll_delta.y);
        scroll = (scroll - wheel).clamp(0.0, 900.0);
        ui.ctx().data_mut(|d| d.insert_temp(scroll_key, scroll));
    }
    let scrollbar = scroll > 0.0;

    let left = rect.left() + 12.0;
    let mut y = rect.top() + 10.0 - scroll;
    if scrollbar {
        painter.rect_filled(
            Rect::from_min_size(egui::pos2(rect.right() - 5.0, rect.top() + scroll * 0.3), egui::vec2(3.0, 40.0)),
            theme::corner(2.0),
            egui::Color32::from_black_alpha(26),
        );
    }
    text(painter, left, y, 11.0, ink, label(index));
    y += 22.0;

    let mut row = |name: &str, value: &str, color: egui::Color32, y: &mut f32| {
        text(painter, left, *y, 11.0, muted, name);
        let width = value.chars().count() as f32 * 6.2;
        text(painter, rect.right() - width - 12.0, *y, 11.0, color, value);
        *y += 18.0;
    };

    match index {
        4 => {
            // 进程：壳与内核进程、目录、事件数
            row("壳 PID", &info.pid.to_string(), muted, &mut y);
            row("事件", &snap.events.to_string(), muted, &mut y);
            row("最近", if snap.last_event.is_empty() { "-" } else { &snap.last_event }, faint, &mut y);
            row("待批准", &snap.control.pending_io.len().to_string(), faint, &mut y);
            y += 4.0;
            text(painter, left, y, 10.5, faint, "内核");
            y += 16.0;
            text(painter, left + 8.0, y, 10.5, muted, &crate::git::shorten(&info.kernel, 44));
            y += 16.0;
            text(painter, left, y, 10.5, faint, "会话目录");
            y += 16.0;
            text(painter, left + 8.0, y, 10.5, muted, &crate::git::shorten(&info.session_dir, 44));
        }
        6 => {
            // 监控：上下文占用 + 转录规模 + 最近事件（排障看这一屏）
            let _ = &mut y;
            if let Some(context) = snap.control.context {
                row("上下文", &format!("{:.1}k / {}k", context.tokens as f64 / 1000.0, context.window / 1000), muted, &mut y);
                row("占用", &format!("{:.0}%", context.percent.max(0.0)), muted, &mut y);
            }
            row("消息", &snap.message_count().to_string(), muted, &mut y);
            row("排版块", &info.blocks.to_string(), muted, &mut y);
            row("总高", &format!("{:.0}px", info.total_h), faint, &mut y);
            row("流式中", if snap.running() { "是" } else { "否" }, faint, &mut y);
            if let Some(stats) = snap.control.stats {
                row("累计 token", &format!("{:.1}k", stats.total_tokens as f64 / 1000.0), muted, &mut y);
                if let Some(hit) = stats.cache_hit {
                    row("缓存命中", &format!("{:.0}%", hit * 100.0), faint, &mut y);
                }
                if stats.cost_total > 0.0 {
                    row("费用", &format!("USD {:.4}", stats.cost_total), muted, &mut y);
                }
                row("操作", &stats.operations.to_string(), faint, &mut y);
                row("重试/压缩", &format!("{} / {}", stats.retries, stats.compactions), faint, &mut y);
            }
            y += 6.0;
            text(painter, left, y, 10.5, faint, &format!("通知（最近 {} 条）", snap.control.notices.len()));
            y += 16.0;
            for (text_value, _) in snap.control.notices.iter().take(5) {
                text(painter, left + 8.0, y, 10.5, muted, text_value);
                y += 15.0;
            }
            // 速率曲线：最近 60 秒每秒的事件数（柱状），一眼看出有没有在跑
            y += 4.0;
            let now = std::time::Instant::now();
            let mut buckets = [0u32; 60];
            for at in snap.control.event_times.iter() {
                if let Some(age) = now.checked_duration_since(*at) {
                    let second = age.as_secs();
                    if second < 60 {
                        buckets[(59 - second as usize).min(59)] += 1;
                    }
                }
            }
            let peak = buckets.iter().copied().max().unwrap_or(0).max(1);
            let chart = egui::Rect::from_min_size(egui::pos2(left, y), egui::vec2(rect.width() - 24.0, 22.0));
            for (index, count) in buckets.iter().enumerate() {
                let h = (*count as f32 / peak as f32) * chart.height();
                if h > 0.0 {
                    let x = chart.left() + index as f32 * (chart.width() / 60.0);
                    painter.rect_filled(
                        egui::Rect::from_min_size(egui::pos2(x, chart.bottom() - h), egui::vec2(chart.width() / 60.0 - 1.0, h)),
                        1.0,
                        theme::color(p.accent_soft),
                    );
                }
            }
            y += 26.0;
            text(painter, left, y, 10.5, faint, &format!("最近 60 秒事件速率（峰值 {} 条/秒）", peak));
            y += 16.0;
            for event in snap.control.recent_events.iter().take(6) {
                text(painter, left + 8.0, y, 10.5, muted, event);
                y += 15.0;
            }
        }
        10 => {
            // 插件：内核的包命令 + 壳自己的桌面工具
            text(painter, left, y, 11.0, faint, &format!("包命令 {} 个", snap.control.package_commands.len()));
            y += 18.0;
            if snap.control.package_commands.is_empty() {
                text(painter, left + 8.0, y, 10.5, muted, "内核没装任何包命令（list_package_commands 返回空）");
                y += 16.0;
                text(painter, left + 8.0, y, 10.5, faint, "装包后会列在这里；调用入口还没做（要权限与确认）");
                y += 16.0;
            } else {
                for command in snap.control.package_commands.iter().take(10) {
                    text(painter, left + 8.0, y, 10.5, muted, command);
                    y += 16.0;
                }
            }
            y += 6.0;
            text(painter, left, y, 11.0, faint, "壳提供的桌面工具");
            y += 18.0;
            for tool in ["desktop_open_url", "desktop_clipboard_read", "desktop_clipboard_write", "desktop_notify"] {
                text(painter, left + 8.0, y, 10.5, muted, tool);
                y += 16.0;
            }
        }
        other => {
            let line = missing(other);
            text(painter, left, y, 10.5, faint, line);
        }
        #[allow(unreachable_patterns)]
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 面板名与_piforge_标签一致() {
        let expected = [
            (1, "文件"),
            (2, "Git"),
            (3, "浏览器"),
            (4, "进程"),
            (5, "终端"),
            (6, "监控"),
            (7, "舰队"),
            (8, "服务网格"),
            (9, "编排"),
            (10, "插件"),
            (11, "Agents"),
        ];
        for (index, name) in expected {
            assert_eq!(label(index), name, "第 {index} 项");
        }
        for index in 0..=11 {
            assert!(!label(index).is_empty());
        }
    }

    #[test]
    fn 未实现的面板都有明确说明() {
        for index in [3, 5, 7, 8, 9, 10, 11] {
            let line = missing(index);
            assert!(line.chars().count() > 10, "{index} 的说明太短：{line}");
            assert!(!line.contains("还没做"), "{index} 应该说明缺什么能力");
        }
    }
}
