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

/// git worktree list --porcelain 的解析：每个块以 "worktree <路径>" 开头，
/// 随后可能有 "branch refs/heads/x"（主工作区也可能是 "detached"）。
pub fn parse_worktrees(text: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut current: Option<String> = None;
    for line in text.lines() {
        if let Some(path) = line.strip_prefix("worktree ") {
            if let Some(previous) = current.take() {
                out.push((previous, String::new()));
            }
            current = Some(path.trim().to_string());
        } else if let Some(branch) = line.strip_prefix("branch ") {
            if let Some(path) = current.clone() {
                let name = branch.trim().trim_start_matches("refs/heads/").to_string();
                // 覆盖刚刚推入的占位项
                if let Some(last) = out.last_mut() {
                    if last.0 == path {
                        last.1 = name;
                        continue;
                    }
                }
                out.push((path, name));
                current = None;
            }
        }
    }
    if let Some(path) = current {
        out.push((path, String::new()));
    }
    out
}

/// 从转录里收集内核/壳打开过的链接（desktop_open_url 的参数）
pub fn urls_from_messages(messages: &[crate::state::Message]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for message in messages {
        for call in message.calls.iter() {
            if call.name != "desktop_open_url" {
                continue;
            }
            if let Ok(value) = serde_json::from_str::<serde_json::Value>(&call.args) {
                if let Some(url) = value.get("url").and_then(|v| v.as_str()) {
                    if !out.iter().any(|seen| seen == url) {
                        out.push(url.to_string());
                    }
                }
            }
        }
    }
    out
}

/// 图标栏下标 → 面板名（与 FilePanel 的 PANEL_TABS 一致）
pub fn label(index: usize) -> &'static str {
    crate::i18n::t(label_raw(index))
}

fn label_raw(index: usize) -> &'static str {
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

/// 插件面板里点一行包命令 → 交给主循环下发（与设置里的 Plugins 分区同一条命令）
pub fn package_call_id() -> egui::Id {
    egui::Id::new("rpiforge-panel-package-call")
}

/// 内核/壳当前没有这个能力的面板，一句话说清缺什么
fn missing(index: usize) -> &'static str {
    match index {
        3 => "内核没有浏览器能力：外部工具里只有桌面四件（打开链接/剪贴板/提示）",
        5 => "内核有 bash 工具，但没有「终端会话」接口；命令只能由模型通过工具调用执行",
        7 => "舰队：壳侧 worker 已接（独立 worktree + 独立内核进程），内核没有子 Agent 命令",
        8 => "服务网格：内核没有服务/节点概念",
        9 => "编排：worker 状态与「合并」已接；orchestrator crate 的调度器仍未用到",
        10 => "插件：包命令可调用（已接）；rpi-plugin-sdk 的扩展运行时归内核侧",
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
            text(painter, left, y, 10.5, faint, crate::i18n::t("内核"));
            y += 16.0;
            text(painter, left + 8.0, y, 10.5, muted, &crate::git::shorten(&info.kernel, 44));
            y += 16.0;
            text(painter, left, y, 10.5, faint, crate::i18n::t("会话目录"));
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
            text(painter, left, y, 10.5, faint, &crate::itext!("通知（最近 {} 条）", snap.control.notices.len()));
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
            text(painter, left, y, 10.5, faint, &crate::itext!("最近 60 秒事件速率（峰值 {} 条/秒）", peak));
            y += 16.0;
            for event in snap.control.recent_events.iter().take(6) {
                text(painter, left + 8.0, y, 10.5, muted, event);
                y += 15.0;
            }
        }
        3 => {
            // 浏览器：面板不内嵌 webview（egui 没有），只做「打开过的链接 + 手动打开」
            let urls = urls_from_messages(&snap.messages);
            text(painter, left, y, 11.0, faint, &crate::itext!("打开过的链接 {}", urls.len()));
            y += 18.0;
            if urls.is_empty() {
                text(painter, left + 8.0, y, 10.5, muted, "还没有链接：模型调用 desktop_open_url 后会出现在这里");
                y += 16.0;
            }
            for url in urls.iter().take(8) {
                text(painter, left + 8.0, y, 10.5, theme::color(p.accent), &crate::git::shorten(url, 44));
                y += 15.0;
            }
            // 手动打开一个链接
            let url_key = egui::Id::new("rpiforge-browser-url");
            let mut url: String = ui.ctx().data(|d| d.get_temp(url_key)).unwrap_or_default();
            let box_rect = Rect::from_min_size(egui::pos2(left, y + 4.0), egui::vec2(rect.width() - 24.0, 24.0));
            painter.rect_filled(box_rect, theme::corner(6.0), theme::color(p.bg_subtle));
            let resp = ui.put(
                Rect::from_min_size(egui::pos2(box_rect.left() + 6.0, box_rect.top() + 3.0), egui::vec2(box_rect.width() - 12.0, 18.0)),
                egui::TextEdit::singleline(&mut url)
                    .frame(egui::Frame::NONE)
                    .font(egui::FontId::new(11.5, egui::FontFamily::Monospace))
                    .text_color(ink)
                    .margin(egui::Margin::symmetric(0, 0)),
            );
            if url.is_empty() {
                text(painter, box_rect.left() + 6.0, box_rect.top() + 4.0, 10.5, faint, "输入 http(s) 链接，回车用系统浏览器打开");
            }
            ui.ctx().data_mut(|d| d.insert_temp(url_key, url.clone()));
            if resp.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && url.starts_with("http") {
                ui.ctx().data_mut(|d| {
                    let mut requests: Vec<crate::bg::Job> = d.get_temp(crate::bg::request_id()).unwrap_or_default();
                    requests.push(crate::bg::Job::OpenUrl(url.clone()));
                    d.insert_temp(crate::bg::request_id(), requests);
                    d.insert_temp(url_key, String::new());
                });
            }
            y = box_rect.bottom() + 8.0;
            text(painter, left, y, 10.5, faint, "壳不内嵌 webview：这里只是链接与系统浏览器");
        }
        5 => {
            // 终端：壳侧**持久** shell —— 同一个子进程，cd 与环境变量跨命令保持。
            // 边界：没有 PTY（本机拉不到 portable-pty），全屏交互程序与 SIGINT 都做不到，
            // 「中断」= 杀掉进程重建；文案与 docs/decisions/0004-ui-scope.md 一致，不装作有 PTY。
            let project_cwd = ui
                .ctx()
                .data(|d| d.get_temp::<std::path::PathBuf>(egui::Id::new("rpiforge-cwd")))
                .unwrap_or_else(|| std::path::PathBuf::from("."));
            let shell = crate::terminal::ensure(ui.ctx(), &project_cwd);
            let term = shell.snapshot();
            let mut y = rect.top() + 10.0;
            let running = term.busy.is_some();
            // 右上角：在跑给「中断」，空闲给「清空」
            let button = Rect::from_min_size(egui::pos2(rect.right() - 60.0, rect.top() + 8.0), egui::vec2(52.0, 17.0));
            let hover = ui.input(|i| i.pointer.hover_pos()).map(|pos| button.contains(pos)).unwrap_or(false);
            painter.rect_filled(button, theme::corner(5.0), theme::color(if hover { p.bg_hover } else { p.bg_subtle }));
            text(
                painter,
                button.left() + 12.0,
                button.top() + 2.0,
                10.0,
                if running { theme::color(p.danger) } else { muted },
                if running { crate::i18n::t("中断") } else { crate::i18n::t("清空") },
            );
            if ui
                .interact(button, egui::Id::new("rpiforge-term-action"), egui::Sense::click())
                .clicked()
            {
                if running {
                    shell.interrupt();
                } else {
                    shell.clear();
                }
            }
            text(
                painter,
                left,
                y,
                10.5,
                faint,
                &crate::itext!("持久 shell（壳侧，无 PTY）· {}", crate::git::shorten(&term.cwd, 32)),
            );
            y += 15.0;
            if let Some(error) = term.error.as_deref() {
                text(painter, left, y, 10.0, theme::color(p.danger), &crate::git::shorten(error, 54));
                y += 14.0;
            }
            if let Some(command) = term.busy.as_deref() {
                text(
                    painter,
                    left,
                    y,
                    10.0,
                    theme::color(p.accent),
                    &crate::itext!("运行中：{}", crate::git::shorten(command, 40)),
                );
                y += 14.0;
            }
            // 输出区：自己管行级滚动（面板的像素滚动对终端没意义，这里忽略它）
            let bottom = rect.bottom() - 34.0;
            let line_h = 13.0;
            let rows = (((bottom - y) / line_h).floor()).max(1.0) as usize;
            let total = term.lines.len();
            let max_offset = total.saturating_sub(rows);
            let scroll_key = egui::Id::new("rpiforge-term-lines");
            let mut offset: usize = ui.ctx().data(|d| d.get_temp(scroll_key)).unwrap_or(0);
            if ui.input(|i| i.pointer.hover_pos()).map(|pos| rect.contains(pos)).unwrap_or(false) {
                let wheel = ui.input(|i| i.smooth_scroll_delta.y);
                if wheel.abs() > 0.1 {
                    let step = (wheel / 24.0).round() as i32;
                    offset = (offset as i32 + step).clamp(0, max_offset as i32) as usize;
                    ui.ctx().data_mut(|d| d.insert_temp(scroll_key, offset));
                }
            }
            offset = offset.min(max_offset);
            if total == 0 {
                text(painter, left, y, 10.5, faint, "输入命令，回车执行（cd / pwd / echo 在同一会话里生效）");
            }
            let start = total.saturating_sub(rows + offset);
            let end = total.saturating_sub(offset);
            for line in term.lines[start..end].iter() {
                let color = if line.starts_with('›') { ink } else { muted };
                text(painter, left, y, 10.5, color, &crate::git::shorten(line, 54));
                y += line_h;
            }
            // 输入框固定在底部：输出再长也不把它顶出去
            let input_key = egui::Id::new("rpiforge-terminal-input");
            let mut command: String = ui.ctx().data(|d| d.get_temp(input_key)).unwrap_or_default();
            let box_rect = Rect::from_min_size(egui::pos2(left, rect.bottom() - 26.0), egui::vec2(rect.width() - 24.0, 22.0));
            painter.rect_filled(box_rect, theme::corner(6.0), theme::color(p.bg_subtle));
            let resp = ui.put(
                Rect::from_min_size(egui::pos2(box_rect.left() + 6.0, box_rect.top() + 2.0), egui::vec2(box_rect.width() - 12.0, 18.0)),
                egui::TextEdit::singleline(&mut command)
                    .frame(egui::Frame::NONE)
                    .font(egui::FontId::new(11.5, egui::FontFamily::Monospace))
                    .text_color(ink)
                    .margin(egui::Margin::symmetric(0, 0)),
            );
            if command.is_empty() {
                text(painter, box_rect.left() + 6.0, box_rect.top() + 4.0, 10.5, faint, "输入命令，回车执行…");
            }
            ui.ctx().data_mut(|d| d.insert_temp(input_key, command.clone()));
            if resp.has_focus() {
                let history_key = egui::Id::new("rpiforge-term-history-index");
                let mut index: usize = ui
                    .ctx()
                    .data(|d| d.get_temp(history_key))
                    .unwrap_or(term.history.len());
                let (up, down, enter) = ui.input(|i| {
                    (
                        i.key_pressed(egui::Key::ArrowUp),
                        i.key_pressed(egui::Key::ArrowDown),
                        i.key_pressed(egui::Key::Enter),
                    )
                });
                if up && index > 0 {
                    index -= 1;
                    command = term.history.get(index).cloned().unwrap_or_default();
                    ui.ctx().data_mut(|d| {
                        d.insert_temp(history_key, index);
                        d.insert_temp(input_key, command.clone());
                    });
                } else if down {
                    index = (index + 1).min(term.history.len());
                    command = term.history.get(index).cloned().unwrap_or_default();
                    ui.ctx().data_mut(|d| {
                        d.insert_temp(history_key, index);
                        d.insert_temp(input_key, command.clone());
                    });
                } else if enter && !command.trim().is_empty() {
                    shell.run(&command);
                    ui.ctx().data_mut(|d| {
                        d.insert_temp(input_key, String::new());
                        d.insert_temp(history_key, term.history.len() + 1);
                        d.insert_temp(scroll_key, 0usize);
                    });
                }
            }
        }
        9 => {
            // 编排：worker 的真实状态 + 分支 + 合并入口；下面是 git worktree 实况。
            // worker 收尾时已经把改动提交到分支 <id>（见 fleet.rs commit_work），所以这里能真的合并。
            let workers = ui
                .ctx()
                .data(|d| d.get_temp::<Vec<crate::fleet::Worker>>(crate::fleet::view_id()))
                .unwrap_or_default();
            let done = workers
                .iter()
                .filter(|worker| worker.status == crate::fleet::Status::Done)
                .count();
            text(
                painter,
                left,
                y,
                11.0,
                faint,
                &crate::itext!("worker {} 个（完成 {}，可合并）", workers.len(), done),
            );
            y += 18.0;
            if workers.is_empty() {
                text(painter, left + 8.0, y, 10.5, muted, "还没有 worker：去「舰队」派发，成果会提交到分支 <id>");
                y += 18.0;
            }
            for worker in workers.iter().take(6) {
                let color = match worker.status {
                    crate::fleet::Status::Done => theme::color(p.success),
                    crate::fleet::Status::Failed => theme::color(p.danger),
                    crate::fleet::Status::Running | crate::fleet::Status::Starting => {
                        theme::color(p.accent)
                    }
                    _ => faint,
                };
                text(painter, left + 8.0, y, 10.5, color, &format!("{} · {}", worker.id, worker.status.label()));
                let brief = worker.prompt.replace('\n', " ");
                text(painter, left + 8.0, y + 12.0, 10.0, muted, &crate::git::shorten(&brief, 34));
                if worker.status == crate::fleet::Status::Done {
                    let btn = Rect::from_min_size(egui::pos2(rect.right() - 54.0, y - 1.0), egui::vec2(46.0, 15.0));
                    let hover = ui
                        .input(|i| i.pointer.hover_pos())
                        .map(|pos| btn.contains(pos))
                        .unwrap_or(false);
                    let fill = if hover { p.bg_hover } else { p.bg_subtle };
                    painter.rect_filled(btn, theme::corner(5.0), theme::color(fill));
                    text(painter, btn.left() + 12.0, btn.top() + 1.0, 10.0, ink, crate::i18n::t("合并"));
                    if ui
                        .interact(btn, egui::Id::new(("rpiforge-orch-merge", &worker.id)), egui::Sense::click())
                        .clicked()
                    {
                        ui.ctx()
                            .data_mut(|d| d.insert_temp(crate::fleet::merge_id(), Some(worker.id.clone())));
                    }
                }
                y += 28.0;
            }
            y += 4.0;
            let workspaces = ui
                .ctx()
                .data(|d| d.get_temp::<crate::bg::BgView>(crate::bg::view_id()))
                .map(|view| view.worktrees)
                .unwrap_or_default();
            text(painter, left, y, 11.0, faint, &crate::itext!("worktree {} 个", workspaces.len()));
            y += 18.0;
            for (path, branch) in workspaces.iter().take(6) {
                text(painter, left + 8.0, y, 10.5, muted, &crate::git::shorten(path, 30));
                text(painter, rect.right() - 90.0, y, 10.5, faint, if branch.is_empty() { "detached" } else { branch });
                y += 16.0;
            }
            y += 4.0;
            text(painter, left, y, 10.0, faint, "合并要求工作区干净；冲突会 abort 并列文件，绝不自动解");
        }
        7 => {
            // 舰队：壳侧多 agent（每个 worker 一份 worktree + 一个内核进程）
            let workers = ui
                .ctx()
                .data(|d| d.get_temp::<Vec<crate::fleet::Worker>>(crate::fleet::view_id()))
                .unwrap_or_default();
            let active = workers.iter().filter(|w| w.status.is_active()).count();
            let queued = workers.iter().filter(|w| w.status == crate::fleet::Status::Queued).count();
            text(
                painter,
                left,
                y,
                11.0,
                faint,
                &crate::itext!("worker {} 个（运行中 {}/{}，排队 {}）", workers.len(), active, crate::fleet::MAX_ACTIVE, queued),
            );
            y += 18.0;
            // 派发输入框
            let input_key = egui::Id::new("rpiforge-fleet-prompt");
            let mut prompt: String = ui.ctx().data(|d| d.get_temp(input_key)).unwrap_or_default();
            let box_rect = Rect::from_min_size(egui::pos2(left, y), egui::vec2(rect.width() - 24.0, 24.0));
            painter.rect_filled(box_rect, theme::corner(6.0), theme::color(p.bg_subtle));
            let resp = ui.put(
                Rect::from_min_size(egui::pos2(box_rect.left() + 6.0, box_rect.top() + 3.0), egui::vec2(box_rect.width() - 12.0, 18.0)),
                egui::TextEdit::singleline(&mut prompt)
                    .frame(egui::Frame::NONE)
                    .font(egui::FontId::new(11.5, egui::FontFamily::Proportional))
                    .text_color(ink)
                    .margin(egui::Margin::symmetric(0, 0)),
            );
            if prompt.is_empty() {
                text(painter, box_rect.left() + 6.0, box_rect.top() + 4.0, 10.5, faint, "派个任务给新 worker（回车，起 worktree + 内核进程）…");
            }
            ui.ctx().data_mut(|d| d.insert_temp(input_key, prompt.clone()));
            if resp.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && !prompt.trim().is_empty() {
                ui.ctx().data_mut(|d| {
                    d.insert_temp(crate::fleet::spawn_id(), Some(prompt.clone()));
                    d.insert_temp(input_key, String::new());
                });
            }
            y = box_rect.bottom() + 8.0;
            if workers.is_empty() {
                text(painter, left, y, 10.5, muted, "还没有 worker；派一个任务就会看到它的状态与输出");
                y += 16.0;
            }
            for worker in workers.iter().take(5) {
                let color = match worker.status {
                    crate::fleet::Status::Running => theme::color(p.accent),
                    crate::fleet::Status::Done => theme::color(p.success),
                    crate::fleet::Status::Failed => theme::color(p.danger),
                    crate::fleet::Status::Starting => faint,
                    crate::fleet::Status::Queued => theme::color(p.ink_muted),
                    crate::fleet::Status::Stopped | crate::fleet::Status::Cancelled => faint,
                };
                painter.circle_filled(egui::pos2(left + 3.0, y + 5.0), 2.5, color);
                text(painter, left + 12.0, y, 10.5, muted, &format!("{} · {}", worker.id, worker.status.label()));
                y += 15.0;
                let line = worker.text.lines().last().unwrap_or(&worker.prompt);
                text(painter, left + 12.0, y, 10.0, faint, &crate::git::shorten(line, 40));
                // 行尾动作：在跑的「停止」，排队的「提前 / 取消」
                let action = match worker.status {
                    crate::fleet::Status::Running | crate::fleet::Status::Starting => Some("停止"),
                    crate::fleet::Status::Queued => Some("取消"),
                    _ => None,
                };
                if let Some(label) = action {
                    let btn = Rect::from_min_size(egui::pos2(rect.right() - 46.0, y - 2.0), egui::vec2(36.0, 15.0));
                    text(painter, btn.left() + 4.0, btn.top() + 1.0, 10.0, theme::color(p.danger), label);
                    if ui.interact(btn, egui::Id::new(("rpiforge-fleet-action", worker.id.as_str())), egui::Sense::click()).clicked() {
                        ui.ctx().data_mut(|d| {
                            d.insert_temp(
                                crate::fleet::command_id(),
                                Some((worker.id.clone(), if label == "停止" { "stop" } else { "cancel" }.to_string())),
                            )
                        });
                    }
                }
                if worker.status == crate::fleet::Status::Queued {
                    let up = Rect::from_min_size(egui::pos2(rect.right() - 84.0, y - 2.0), egui::vec2(32.0, 15.0));
                    text(painter, up.left() + 4.0, up.top() + 1.0, 10.0, muted, "提前");
                    if ui.interact(up, egui::Id::new(("rpiforge-fleet-promote", worker.id.as_str())), egui::Sense::click()).clicked() {
                        ui.ctx().data_mut(|d| {
                            d.insert_temp(
                                crate::fleet::command_id(),
                                Some((worker.id.clone(), "promote".to_string())),
                            )
                        });
                    }
                }
                y += 16.0;
            }
        }
        8 => {
            // 服务网格：跨项目视图。单项目下只能汇总：本项目 worker + worktree 数
            let workers = ui
                .ctx()
                .data(|d| d.get_temp::<Vec<crate::fleet::Worker>>(crate::fleet::view_id()))
                .unwrap_or_default();
            let workspaces = ui
                .ctx()
                .data(|d| d.get_temp::<crate::bg::BgView>(crate::bg::view_id()))
                .map(|view| view.worktrees)
                .unwrap_or_default();
            row("本项目 worker", &workers.len().to_string(), muted, &mut y);
            row("worktree", &workspaces.len().to_string(), muted, &mut y);
            row(
                "运行中",
                &workers.iter().filter(|w| w.status.is_active()).count().to_string(),
                muted,
                &mut y,
            );
            let projects: Vec<String> = ui
                .ctx()
                .data(|d| d.get_temp::<crate::bg::BgView>(crate::bg::view_id()))
                .map(|_| Vec::new())
                .unwrap_or_default();
            let _ = projects;
            let registered: Vec<String> = ui
                .ctx()
                .data(|d| d.get_temp::<Vec<String>>(egui::Id::new("rpiforge-fleet-projects")))
                .unwrap_or_default();
            row("登记项目", &registered.len().to_string(), muted, &mut y);
            y += 4.0;
            let target_key = crate::fleet::target_id();
            let target: Option<String> = ui.ctx().data(|d| d.get_temp(target_key));
            for path in registered.iter().take(5) {
                let row_rect = Rect::from_min_size(egui::pos2(left + 4.0, y - 1.0), egui::vec2(rect.width() - 20.0, 15.0));
                let picked = target.as_deref() == Some(path.as_str());
                if picked {
                    painter.rect_filled(row_rect, theme::corner(4.0), theme::color(p.bg_selected));
                }
                text(
                    painter,
                    left + 8.0,
                    y,
                    10.5,
                    if picked { theme::color(p.accent) } else { muted },
                    &crate::git::shorten(path, 44),
                );
                if ui.interact(row_rect, egui::Id::new(("rpiforge-fleet-target", path.as_str())), egui::Sense::click()).clicked() {
                    ui.ctx().data_mut(|d| d.insert_temp(target_key, Some(path.clone())));
                }
                y += 15.0;
            }
            let current_target = target.clone().unwrap_or_else(|| "（当前项目）".to_string());
            text(painter, left, y, 10.5, faint, &crate::itext!("派发目标：{}", crate::git::shorten(&current_target, 34)));
            // 登记当前项目
            let btn = Rect::from_min_size(egui::pos2(left, y + 4.0), egui::vec2(96.0, 20.0));
            painter.rect_filled(btn, theme::corner(4.0), theme::color(p.bg_selected));
            text(painter, btn.left() + 8.0, btn.top() + 3.0, 10.5, muted, "登记当前项目");
            if ui.interact(btn, egui::Id::new("rpiforge-fleet-register"), egui::Sense::click()).clicked() {
                ui.ctx().data_mut(|d| d.insert_temp(crate::fleet::register_id(), true));
            }
            y = btn.bottom() + 8.0;
            text(painter, left, y, 10.5, faint, "点上面的项目可切换派发目标（舰队面板派发时用它）");
        }
        11 => {
            // Agents：worker 详情（输出 + worktree），比舰队面板多给几行
            let workers = ui
                .ctx()
                .data(|d| d.get_temp::<Vec<crate::fleet::Worker>>(crate::fleet::view_id()))
                .unwrap_or_default();
            if workers.is_empty() {
                // fabric 看板：按项目汇总 worker（跑 / 完成 / 失败）
                {
                    let mut projects: Vec<(String, usize, usize, usize)> = Vec::new();
                    for worker in workers.iter() {
                        let name = crate::git::shorten(&worker.project, 26);
                        let position = match projects.iter().position(|(project, ..)| *project == name) {
                            Some(position) => position,
                            None => {
                                projects.push((name, 0, 0, 0));
                                projects.len() - 1
                            }
                        };
                        let entry = &mut projects[position];
                        if worker.status.is_active() {
                            entry.1 += 1;
                        } else if worker.status == crate::fleet::Status::Done {
                            entry.2 += 1;
                        } else if worker.status == crate::fleet::Status::Failed {
                            entry.3 += 1;
                        }
                    }
                    text(
                        painter,
                        left,
                        y,
                        11.0,
                        faint,
                        &crate::i18n::fmt_seq(crate::i18n::t("按项目汇总：{} 个"), &[projects.len().to_string()]),
                    );
                    y += 16.0;
                    for (project, running, done, failed) in projects {
                        text(painter, left + 8.0, y, 10.5, muted, &project);
                        text(
                            painter,
                            rect.right() - 130.0,
                            y,
                            10.5,
                            faint,
                            &crate::i18n::fmt_seq(
                                crate::i18n::t("跑 {} / 完成 {} / 失败 {}"),
                                &[running.to_string(), done.to_string(), failed.to_string()],
                            ),
                        );
                        y += 14.0;
                    }
                    y += 4.0;
                }
                text(painter, left, y, 10.5, muted, "没有派生过 agent（在舰队面板里派一个任务）");
                y += 16.0;
            }
            for worker in workers.iter().take(3) {
                text(painter, left, y, 10.5, muted, &format!("{} · {}", worker.id, worker.status.label()));
                y += 15.0;
                text(painter, left + 8.0, y, 10.0, faint, &crate::git::shorten(&worker.worktree, 44));
                y += 14.0;
                for line in worker.text.lines().rev().take(4).collect::<Vec<_>>().into_iter().rev() {
                    text(painter, left + 8.0, y, 10.0, muted, &crate::git::shorten(line, 48));
                    y += 13.0;
                }
                if !worker.detail.is_empty() {
                    text(painter, left + 8.0, y, 10.0, theme::color(p.danger), &crate::git::shorten(&worker.detail, 48));
                    y += 13.0;
                }
                y += 4.0;
            }
        }
        10 => {
            // 插件：内核的包命令 + 壳自己的桌面工具
            text(painter, left, y, 11.0, faint, &crate::itext!("包命令 {} 个", snap.control.package_commands.len()));
            y += 18.0;
            if snap.control.package_commands.is_empty() {
                text(painter, left + 8.0, y, 10.5, muted, "内核没装任何包命令（list_package_commands 返回空）");
                y += 16.0;
                text(painter, left + 8.0, y, 10.5, faint, "装包后会列在这里，点一行就调用（invoke_package_command）");
                y += 16.0;
            } else {
                for (index, command) in snap.control.package_commands.iter().take(10).enumerate() {
                    let row = Rect::from_min_size(
                        egui::pos2(left + 4.0, y - 2.0),
                        egui::vec2(rect.width() - 16.0, 15.0),
                    );
                    let hover = ui
                        .input(|i| i.pointer.hover_pos())
                        .map(|pos| row.contains(pos))
                        .unwrap_or(false);
                    if hover {
                        painter.rect_filled(row, theme::corner(4.0), theme::color(p.bg_hover));
                    }
                    text(painter, left + 8.0, y, 10.5, if hover { ink } else { muted }, command);
                    text(painter, rect.right() - 40.0, y, 10.0, faint, crate::i18n::t("调用"));
                    if ui
                        .interact(row, egui::Id::new(("rpiforge-panel-pkg", index)), egui::Sense::click())
                        .clicked()
                    {
                        ui.ctx()
                            .data_mut(|d| d.insert_temp(package_call_id(), Some(command.clone())));
                    }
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
    fn worktree_输出能解析出路径与分支() {
        let text = "worktree /repo\nHEAD abc123\nbranch refs/heads/main\n\nworktree /repo/.worktrees/w1\nHEAD def456\nbranch refs/heads/feat\n\nworktree /repo/detached\nHEAD 999\ndetached\n";
        let list = parse_worktrees(text);
        assert_eq!(list.len(), 3);
        assert_eq!(list[0], ("/repo".to_string(), "main".to_string()));
        assert_eq!(list[1], ("/repo/.worktrees/w1".to_string(), "feat".to_string()));
        assert_eq!(list[2].1, "", "detached 的工作区没有分支名");
    }

    #[test]
    fn 只收_desktop_open_url_的链接且去重() {
        use crate::state::{Message, Role, ToolCall};
        let messages = vec![Message {
                thinking: String::new(),
            role: Role::Assistant,
            text: String::new(),
            calls: vec![
                ToolCall::new("c1", "desktop_open_url", "{\"url\":\"https://a.example\"}"),
                ToolCall::new("c2", "desktop_open_url", "{\"url\":\"https://a.example\"}"),
                ToolCall::new("c3", "desktop_clipboard_write", "{\"text\":\"x\"}"),
            ],
        }];
        let urls = urls_from_messages(&messages);
        assert_eq!(urls, vec!["https://a.example".to_string()]);
    }

    #[test]
    fn 面板名与_piforge_标签一致() {
        let expected = [
            (1, crate::i18n::t("文件")),
            (2, "Git"),
            (3, "浏览器"),
            (4, "进程"),
            (5, crate::i18n::t("终端")),
            (6, crate::i18n::t("监控")),
            (7, crate::i18n::t("舰队")),
            (8, crate::i18n::t("服务网格")),
            (9, crate::i18n::t("编排")),
            (10, crate::i18n::t("插件")),
            (11, crate::i18n::t("Agents")),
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
