//! Composer：状态行 + 输入卡（真实键盘输入 + IME）+ 卡内工具行 + 底部工具条。
//!
//! 数字全部来自 Web 侧 DOM 快照（capture --dom / --js）：
//! - 状态行 (292,457) 475×22：danger 图标 13×13 @(296,459)、主文 @315、附注 @559
//! - 输入卡 (292,487) 521×80 r16，textarea @(302,497) 501×28，占位文本基线 y=501 fs15
//! - 卡内工具行 y529：28×28 按钮 @306/@338/@739，圆形发送键 @(785,543) r14
//! - 底部工具条 (292,575) 521×36：6 个 h28 按钮
//!
//! 输入为什么用 egui 的 TextEdit 而不是自己收键盘：IME（中文输入法）要处理 preedit、
//! 候选窗定位、组字中回车不上屏，这些 winit/egui 已经接好了；自己实现必然漏。
//! 代价是 TextEdit 自带一套绘制，所以只把它的「文本区」放进卡内，卡与工具条的边框仍由
//! 这里的 painter 画——两者互不重叠。
//!
//! 占位文本仍由这里画（不是 TextEdit 的 hint_text）：金图基线是「未聚焦 + 空输入」那一帧，
//! 让 TextEdit 画 hint 会带来亚像素差异；输入框为空且未聚焦时它什么都不画，画面就与基线一致。

use eframe::egui::{self, pos2, vec2, Color32, Rect};

use crate::shell::text;
use crate::state::{Engine, Snapshot};
use crate::theme::{self, Theme};

/// 输入框在卡里的位置（DOM：textarea 302,497 501×28，px-2 pt-1）
const INPUT: (f32, f32, f32, f32) = (304.0, 499.0, 497.0, 30.0);
const PLACEHOLDER: &str = "问点什么，或者描述你想构建的东西…（@ 引用文件）";
/// 禁用态发送键底色。浅色是 DOM 量到的 #e9e9e5；深色下它不是同一个令牌，
/// 用 web 深色基线实测的中位数 #2e333c（探针：sharp 读 baseline 该按钮区域）。
const SEND_OFF_LIGHT: Color32 = Color32::from_rgb(0xe9, 0xe9, 0xe5);
const SEND_OFF_DARK: Color32 = Color32::from_rgb(0x2e, 0x33, 0x3c);
/// 深色下工具条按钮的实底。DOM 实测 rgb(39,44,52)，令牌里没有对应项
/// （bg-elevated #1f232a / bg-subtle #22262d 都偏暗），所以按测量值写在这里，
/// 和 SEND_OFF_DARK 同一个理由：深色不是浅色那组令牌的简单映射。
const TOOL_BTN_DARK_BG: Color32 = Color32::from_rgb(0x27, 0x2c, 0x34);

pub struct ComposerOutcome {
    /// 运行中点了停止键（对应内核的 abort）
    pub abort: bool,
    /// 要发给内核的文本（Enter 且非空且引擎就绪）
    pub send: Option<String>,
    /// Alt+Enter：排队（内核 queue_message，本轮结束后自动发出）
    pub queue: Option<String>,
    /// 点了「排队 N 条」：把内核队列里的都取消
    pub cancel_queue: bool,
    /// 取消队列里的某一条（entryId）
    pub cancel_entry: Option<String>,
    /// 编辑队列里的某一条：(entryId, 新文本)
    pub queue_replace: Option<(String, String)>,
    /// 计划已就绪：点了「执行计划」（切换工具集并发确认）
    pub execute_plan: bool,
    pub focused: bool,
}

pub fn draw(ui: &mut egui::Ui, painter: &egui::Painter, t: &Theme, snap: &Snapshot, draft: &mut String) -> ComposerOutcome {
    // 窗口比设计稿高时，整簇（状态行 / 输入卡 / 工具条）贴下边缘
    let dy = crate::shell::dy();
    let p = t.palette;
    let faint = theme::color(p.ink_faint);
    let soft_line = theme::color(p.border_subtle);
    let ready = snap.is_ready();

    // ---- 状态行 ----
    // Web 侧「启动中」这一行本来就是 danger 色（图标 + 文字），只有就绪后才是中性色；
    // 这里跟着 Web 走，否则金图基线会漂。
    let failed = matches!(snap.engine, Engine::Failed { .. });
    let connecting = matches!(snap.engine, Engine::Connecting);
    let accent = theme::color(p.danger);
    let mark = if failed || connecting { accent } else { theme::color(p.ink_faint) };
    painter.circle_stroke(pos2(302.5, 465.5 + dy), 5.5, egui::Stroke::new(1.0, mark));
    painter.line_segment([pos2(302.5, 462.0 + dy), pos2(302.5, 466.0 + dy)], egui::Stroke::new(1.0, mark));
    painter.circle_filled(pos2(302.5, 469.0 + dy), 0.7, mark);
    // y 由墨迹探针校准：LEFT_TOP 落笔后实际墨迹比 web 高 1.5px（web 墨迹顶 460.0）
    let color = if failed || connecting { accent } else { theme::color(p.ink_muted) };
    text(painter, 315.0, 458.5 + dy, 12.0, color, &snap.status_line());
    if !ready {
        text(painter, 559.0, 459.5 + dy, 12.0, faint, "（发送已停用；引擎恢复后自动可用）");
    } else if let Some(note) = snap.status_note() {
        // 控制面的实话：正在切换 / 命令失败 / 协作缺内核能力。不写这句，
        // 用户点了菜单看到画面没变就会以为卡死。
        text(painter, 559.0, 459.5 + dy, 12.0, theme::color(p.ink_faint), note);
    }

    // ---- 输入卡 ----
    // 输入卡（DOM）：rounded-2xl bg-white + shadow-[0_2px_12px_rgba(17,17,17,0.05)] + ring-1
    // 注意 Web 侧**没有边框**，观感上的「边」就是那个 ring —— 所以这里先阴影、再白底、再 1px 环
    // 多行输入：Web 侧输入卡是向上长的（底部锚定）。这里同语义——只把卡顶边上移，
    // 工具行 / 发送键 / 底部工具条的位置一动不动，所以空草稿那一帧与金图基线完全一致。
    let lines = draft.lines().count().max(1).min(4) as f32;
    let extra = (lines - 1.0) * 18.0;
    let card = Rect::from_min_size(pos2(292.0, 487.0 - extra), vec2(521.0, 80.0 + extra));
    crate::shell::soft_shadow(painter, card, 16.0, 2.0, 8.0, 2);
    painter.rect_filled(card, theme::corner(16.0), theme::color(p.bg_elevated));
    painter.rect_stroke(
        card,
        theme::corner(16.0),
        egui::Stroke::new(1.0, Color32::from_black_alpha(18)),
        egui::StrokeKind::Inside,
    );

    // ---- 真正的输入框（IME 靠它）----
    let (x, y, w, h) = (INPUT.0, INPUT.1 - extra, INPUT.2, INPUT.3 + extra);
    let rect = Rect::from_min_size(pos2(x, y), vec2(w, h));
    let ink = theme::color(p.ink);
    let response = ui.put(
        rect,
        egui::TextEdit::multiline(draft)
            .frame(egui::Frame::NONE)
            .desired_rows(1)
            .desired_width(w)
            .font(egui::FontId::new(15.0, egui::FontFamily::Proportional))
            .text_color(ink)
            .margin(egui::Margin::symmetric(0, 0)),
    );
    let focused = response.has_focus();
    if draft.is_empty() && !focused {
        // 空且未聚焦：与金图基线一致的那行占位文字
        text(painter, 310.0, 501.0 - extra, 15.0, faint, PLACEHOLDER);
    }

    // ---- 深色下工具条按钮的底 ----
    // 逐元素审计（parity，深色场景）指着这几处说「缺元素」：Web 的按钮有 rgb(39,44,52) 的实底，
    // 原生没画，于是整块看着少一层。浅色下这些按钮是透明的，所以只在深色画。
    if matches!(t.mode, rpiforge_theme::Mode::Dark) {
        for (rect, radius) in [
            (Rect::from_min_size(pos2(306.0, 528.75 + dy), vec2(28.0, 28.0)), 6.0),
            (Rect::from_min_size(pos2(338.0, 528.75 + dy), vec2(28.0, 28.0)), 6.0),
            (Rect::from_min_size(pos2(771.0, 528.75 + dy), vec2(28.0, 28.0)), 14.0),
            (Rect::from_min_size(pos2(294.0, 578.75 + dy), vec2(40.0, 28.0)), 6.0),
            (Rect::from_min_size(pos2(363.0, 578.75 + dy), vec2(40.0, 28.0)), 6.0),
        ] {
            painter.rect_filled(rect, theme::corner(radius), TOOL_BTN_DARK_BG);
        }
    }

    // ---- 卡内工具行 ----
    // DOM 实测：这三个 28×28 按钮 **没有边框也没有背景**（bd=- / bg=-），只有 svg 图标，
    // 图标由 icons.rs 按真实 path 画。之前我给它们画了边框，等于凭空造了三块方块。
    let _ = soft_line;
    // 11px 小字：试过按墨迹探针 +1.5 对齐 web，SSIM 反而 -0.0005，保持原值（AA 差异大于位置差）
    let mut cancel_queue = false;
    let mut cancel_entry: Option<String> = None;
    let mut queue_replace: Option<(String, String)> = None;
    let mut execute_plan = false;
    text(
        painter,
        370.0,
        535.0 + dy,
        11.0,
        faint,
        crate::i18n::t("Enter 发送 · Shift + Enter 换行 · @ 引用文件 · 拖拽添加"),
    );
    // 计划模式：只读那轮跑完了，给一颗「执行计划」（切回全量工具再发确认）
    if snap.control.plan_mode && snap.control.plan_pending {
        let rect = Rect::from_min_size(pos2(468.0, 530.0 + dy), vec2(118.0, 18.0));
        let hover = ui
            .input(|i| i.pointer.hover_pos())
            .map(|pos| rect.contains(pos))
            .unwrap_or(false);
        let fill = if hover { p.bg_hover } else { p.accent_soft };
        painter.rect_filled(rect, theme::corner(5.0), theme::color(fill));
        let color = if hover { p.ink } else { p.accent_strong };
        text(painter, rect.left() + 8.0, 533.0 + dy, 10.5, theme::color(color), crate::i18n::t("执行计划"));
        if ui.interact(rect, egui::Id::new("rpiforge-execute-plan"), egui::Sense::click()).clicked() {
            execute_plan = true;
        }
    }
    // 排队提示（只在有排队时画，金图基线不变）：点一下把内核队列里的都取消
    let queued = snap.control.queue.len();
    if queued > 0 {
        let label = crate::i18n::fmt_seq(
            crate::i18n::t("排队 {} 条 · 点此取消"),
            &[queued.to_string()],
        );
        let rect = Rect::from_min_size(pos2(596.0, 530.0 + dy), vec2(160.0, 18.0));
        let hover = ui
            .input(|i| i.pointer.hover_pos())
            .map(|pos| rect.contains(pos))
            .unwrap_or(false);
        if hover {
            painter.rect_filled(rect, theme::corner(5.0), theme::color(p.bg_hover));
        }
        text(painter, rect.left() + 6.0, 533.0 + dy, 10.5, faint, &label);
        let open_key = egui::Id::new("rpiforge-queue-open");
        let mut open: bool = ui.ctx().data(|d| d.get_temp(open_key)).unwrap_or(false);
        if ui.interact(rect, egui::Id::new("rpiforge-queue-toggle"), egui::Sense::click()).clicked() {
            open = !open;
            ui.ctx().data_mut(|d| d.insert_temp(open_key, open));
        }
        // 逐条队列面板：编辑 = 取消旧的 + 放下这条的正文到输入框（回车重新入队）
        if open {
            let rows = snap.control.queue.iter().take(6).collect::<Vec<_>>();
            let panel_h = rows.len() as f32 * 20.0 + 24.0;
            let panel = Rect::from_min_size(pos2(430.0, 524.0 + dy - panel_h), vec2(330.0, panel_h));
            crate::shell::soft_shadow(painter, panel, 12.0, 6.0, 18.0, 2);
            painter.rect_filled(panel, theme::corner(10.0), theme::color(p.bg_elevated));
            painter.rect_stroke(
                panel,
                theme::corner(10.0),
                egui::Stroke::new(1.0, Color32::from_black_alpha(24)),
                egui::StrokeKind::Inside,
            );
            let mut row_y = panel.top() + 4.0;
            for item in rows.iter() {
                let edit_btn = Rect::from_min_size(pos2(panel.right() - 88.0, row_y), vec2(38.0, 16.0));
                let cancel_btn = Rect::from_min_size(pos2(panel.right() - 46.0, row_y), vec2(38.0, 16.0));
                text(painter, panel.left() + 8.0, row_y + 2.0, 10.5, ink, &crate::git::shorten(&item.text, 40));
                for (btn, label, id) in [
                    (edit_btn, crate::i18n::t("编辑"), ("rpiforge-queue-edit", item.entry_id.as_str())),
                    (cancel_btn, crate::i18n::t("取消"), ("rpiforge-queue-drop", item.entry_id.as_str())),
                ] {
                    let hover = ui
                        .input(|i| i.pointer.hover_pos())
                        .map(|pos| btn.contains(pos))
                        .unwrap_or(false);
                    painter.rect_filled(btn, theme::corner(5.0), theme::color(if hover { p.bg_hover } else { p.bg_subtle }));
                    text(painter, btn.left() + 8.0, btn.top() + 1.0, 10.0, theme::color(p.ink_muted), label);
                    if ui.interact(btn, egui::Id::new(id), egui::Sense::click()).clicked() {
                        if id.0 == "rpiforge-queue-edit" {
                            draft.clear();
                            draft.push_str(&item.text);
                            ui.ctx().data_mut(|d| {
                                d.insert_temp(egui::Id::new("rpiforge-queue-editing"), Some(item.entry_id.clone()));
                                d.insert_temp(open_key, false);
                            });
                        } else {
                            cancel_entry = Some(item.entry_id.clone());
                        }
                    }
                }
                row_y += 20.0;
            }
            let all = Rect::from_min_size(pos2(panel.left() + 8.0, panel.bottom() - 20.0), vec2(64.0, 16.0));
            text(painter, all.left(), all.top() + 1.0, 10.0, faint, crate::i18n::t("全部取消"));
            if ui.interact(all, egui::Id::new("rpiforge-queue-cancel"), egui::Sense::click()).clicked() {
                cancel_queue = true;
            }
        }
    }

    // ---- 发送：Enter 发送、Shift+Enter 换行 ----
    let (enter, shift, alt) =
        ui.input(|i| (i.key_pressed(egui::Key::Enter), i.modifiers.shift, i.modifiers.alt));
    let queue_default = snap.control.enter_queue;
    let mut send = None;
    let mut queue = None;
    // @ 补全开着时 Enter 先选第一条：否则会把「看看 @sr」这种半截引用发出去
    if enter && !shift && focused && at_completion_visible(ui, draft) {
        if let Some(query) = at_query(draft) {
            let cwd: Option<std::path::PathBuf> =
                ui.ctx().data(|d| d.get_temp(egui::Id::new("rpiforge-cwd")));
            if let Some(cwd) = cwd {
                if let Some(first) = crate::git::list_files(&cwd)
                    .into_iter()
                    .find(|file| query.is_empty() || file.to_lowercase().contains(&query))
                {
                    replace_at(draft, &first);
                    return ComposerOutcome {
                        send: None,
                        queue: None,
                        cancel_entry: None,
                        queue_replace: None,
                        cancel_queue: false,
                        execute_plan: false,
                        focused,
                        abort: false,
                    };
                }
            }
        }
    }
    // Enter 的动作（发送 / 排队）按设置里的偏好决定，修饰键取反：
    // Web 的 settings.enter.label 同语义——「默认发送」或「默认排队」。
    // 「编辑」过的这条：回车一律重新入队（取消旧的 + queue_message 新的）
    let editing_id: Option<String> = ui.ctx().data(|d| d.get_temp(egui::Id::new("rpiforge-queue-editing")));
    match enter_action(enter, shift, alt, draft, ready, focused, queue_default) {
        Some(Action::Send) if editing_id.is_some() => {
            let id = editing_id.clone().unwrap_or_default();
            let body = draft.trim_end().to_string();
            draft.clear();
            ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new("rpiforge-queue-editing"), Option::<String>::None));
            queue_replace = Some((id, body));
        }
        Some(Action::Queue) if editing_id.is_some() => {
            let id = editing_id.clone().unwrap_or_default();
            let body = draft.trim_end().to_string();
            draft.clear();
            ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new("rpiforge-queue-editing"), Option::<String>::None));
            queue_replace = Some((id, body));
        }
        Some(Action::Send) => {
            let body = draft.trim_end().to_string();
            draft.clear();
            send = Some(body);
        }
        Some(Action::Queue) => {
            let body = draft.trim_end().to_string();
            draft.clear();
            queue = Some(body);
        }
        None => {}
    }
    // 鼠标点发送键也能发
    let hit_send = ui.input(|i| i.pointer.any_click())
        && ui
            .input(|i| i.pointer.interact_pos())
            .map(|pos| pos.distance(pos2(785.0, 543.0 + dy)) <= 14.0)
            .unwrap_or(false);
    if hit_send && ready && !draft.trim().is_empty() {
        let body = draft.trim_end().to_string();
        draft.clear();
        send = Some(body);
    }

    // ---- 发送键 ----
    // Web 行为：agent 运行中这颗键变成「停止」，点了就 abort。
    let running = snap.running();
    let mut abort = false;
    if hit_send && running {
        abort = true;
    }
    // Esc 也能停（Web 侧同一习惯）
    if running && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        abort = true;
    }
    let can_send = ready && send.is_some();
    if running {
        // 停止键：强调色圆 + 白色方块
        painter.circle_filled(pos2(785.0, 543.0 + dy), 14.0, theme::color(p.accent));
        painter.rect_filled(
            Rect::from_min_size(pos2(780.0, 538.0 + dy), vec2(10.0, 10.0)),
            theme::corner(2.0),
            Color32::WHITE,
        );
    } else if ready {
        let accent = theme::color(p.accent);
        painter.circle_filled(pos2(785.0, 543.0 + dy), 14.0, if can_send { accent } else { theme::color(p.accent_soft) });
        painter.line_segment([pos2(785.0, 548.0 + dy), pos2(785.0, 538.0 + dy)], egui::Stroke::new(1.6, Color32::WHITE));
        painter.line_segment([pos2(781.5, 541.5 + dy), pos2(785.0, 538.0 + dy)], egui::Stroke::new(1.6, Color32::WHITE));
        painter.line_segment([pos2(788.5, 541.5 + dy), pos2(785.0, 538.0 + dy)], egui::Stroke::new(1.6, Color32::WHITE));
    } else {
        let off = if matches!(t.mode, rpiforge_theme::Mode::Dark) { SEND_OFF_DARK } else { SEND_OFF_LIGHT };
        painter.circle_filled(pos2(785.0, 543.0 + dy), 14.0, off);
    }

    // ---- 底部工具条 ----
    // 同样：6 个按钮是纯透明底（只有 hover 才有底色），边框是我之前凭空加的。
    // 图标由 icons.rs 画；标签文字（Agent 模式 / 计划模式 / 思考强度）在 Web 里是 svg 旁边的
    // 11px 文本，DOM 里没有独立 text 节点（在 button 内部），所以这里不画。

    // ---- @ 引用补全：草稿最后一段以 @ 开头时，列出仓库里匹配的文件 ----
    if let Some(query) = at_query(draft) {
        let cwd: Option<std::path::PathBuf> =
            ui.ctx().data(|d| d.get_temp(egui::Id::new("rpiforge-cwd")));
        if let Some(cwd) = cwd {
            let files = crate::git::list_files(&cwd);
            let matches: Vec<String> = files
                .into_iter()
                .filter(|file| query.is_empty() || file.to_lowercase().contains(&query))
                .take(6)
                .collect();
            if !matches.is_empty() {
                let row_h = 22.0;
                let popup = Rect::from_min_size(
                    pos2(304.0, 499.0 - extra - matches.len() as f32 * row_h - 14.0),
                    vec2(320.0, matches.len() as f32 * row_h + 8.0),
                );
                painter.rect_filled(popup, theme::corner(8.0), theme::color(p.bg_elevated));
                painter.rect_stroke(
                    popup,
                    theme::corner(8.0),
                    egui::Stroke::new(1.0, theme::color(p.border)),
                    egui::StrokeKind::Inside,
                );
                for (index, file) in matches.iter().enumerate() {
                    let row = Rect::from_min_size(
                        pos2(popup.left() + 4.0, popup.top() + 4.0 + index as f32 * row_h),
                        vec2(popup.width() - 8.0, row_h),
                    );
                    let resp = ui.interact(row, egui::Id::new(("rpiforge-at", index)), egui::Sense::click());
                    if resp.hovered() {
                        painter.rect_filled(row, theme::corner(6.0), theme::color(p.bg_selected));
                    }
                    text(painter, row.left() + 8.0, row.top() + 4.0, 11.5, theme::color(p.ink_muted), file);
                    if resp.clicked() {
                        replace_at(draft, file);
                    }
                }
            }
        }
    }

    // ---- 拖拽文件进来 = 引用路径（Web 侧同一习惯）----
    let dropped: Vec<String> = ui.input(|i| {
        i.raw
            .dropped_files
            .iter()
            .map(|file| file.path().to_string_lossy().to_string())
            .collect()
    });
    for path in dropped {
        if !draft.is_empty() && !draft.ends_with(' ') {
            draft.push(' ');
        }
        draft.push('@');
        draft.push_str(&path);
        draft.push(' ');
    }

    ComposerOutcome { send, queue, cancel_queue, cancel_entry, queue_replace, execute_plan, focused, abort }
}

/// 补全浮层是不是正开着（开着的时候 Enter 归补全，不归发送）
pub fn at_completion_visible(ui: &egui::Ui, draft: &str) -> bool {
    let Some(query) = at_query(draft) else { return false };
    let Some(cwd) = ui.ctx().data(|d| d.get_temp::<std::path::PathBuf>(egui::Id::new("rpiforge-cwd"))) else {
        return false;
    };
    crate::git::list_files(&cwd)
        .iter()
        .any(|file| query.is_empty() || file.to_lowercase().contains(&query))
}

/// 草稿最后一个以 @ 开头的片段（不含 @，转小写用于匹配）。没有就 None。
/// 规则：@ 必须出现在行首或空白之后，否则邮箱地址会误触发。
pub fn at_query(draft: &str) -> Option<String> {
    let tail = draft.rsplit(char::is_whitespace).next().unwrap_or("");
    if !tail.starts_with('@') || tail.len() < 1 {
        return None;
    }
    Some(tail[1..].to_lowercase())
}

/// 用选中的文件替换掉草稿里那个 @ 片段，并补一个空格便于继续输入。
pub fn replace_at(draft: &mut String, file: &str) {
    let keep = match draft.rfind(|c: char| c.is_whitespace()) {
        Some(index) => index + 1,
        None => 0,
    };
    draft.truncate(keep);
    draft.push_str(file);
    draft.push(' ');
}

/// Enter 发送的判定（抽成纯函数是为了能单测：IME 组字/修饰键/空文本/引擎未就绪都不发）。
/// Enter 的两种动作
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// 直接发（运行中就是打断式）
    Send,
    /// 排队：内核 queue_message，本轮结束再发
    Queue,
}

/// Enter 按哪个动作：偏好决定默认，Alt 取反；Shift+Enter 永远是换行（返回 None）。
/// 就绪 / 焦点 / 非空三条与以前一样，缺一条就不动作。
pub fn enter_action(
    enter: bool,
    shift: bool,
    alt: bool,
    draft: &str,
    ready: bool,
    focused: bool,
    queue_default: bool,
) -> Option<Action> {
    if !enter || shift || !ready || !focused || draft.trim().is_empty() {
        return None;
    }
    let queue = queue_default ^ alt;
    Some(if queue { Action::Queue } else { Action::Send })
}

/// 兼容旧调用点：Enter 会不会发送（默认偏好下的发送）
pub fn should_send(enter: bool, shift: bool, draft: &str, ready: bool, focused: bool) -> bool {
    enter_action(enter, shift, false, draft, ready, focused, false) == Some(Action::Send)
}

#[cfg(test)]
mod tests {
    use super::{at_query, enter_action, replace_at, should_send, Action};

    #[test]
    fn at_引用只在空白后触发() {
        assert_eq!(at_query("@src"), Some("src".to_string()));
        assert_eq!(at_query("看看 @src/main"), Some("src/main".to_string()));
        assert_eq!(at_query("@"), Some(String::new()));
        // 邮箱不算引用
        assert!(at_query("mail me@host.com").is_none());
        assert!(at_query("普通文本").is_none());
    }

    #[test]
    fn 选中文件会替换掉_at_片段() {
        let mut draft = "看看 @sr".to_string();
        replace_at(&mut draft, "src/main.rs");
        assert_eq!(draft, "看看 src/main.rs ");
        let mut only = "@".to_string();
        replace_at(&mut only, "a.txt");
        assert_eq!(only, "a.txt ");
    }

    #[test]
    fn enter_发送需要同时满足五个条件() {
        assert!(should_send(true, false, "hi", true, true));
        // 默认偏好「发送」：Enter 发送，Alt+Enter 排队
        assert_eq!(enter_action(true, false, false, "hi", true, true, false), Some(Action::Send));
        assert_eq!(enter_action(true, false, true, "hi", true, true, false), Some(Action::Queue));
        // 偏好「排队」：反过来
        assert_eq!(enter_action(true, false, false, "hi", true, true, true), Some(Action::Queue));
        assert_eq!(enter_action(true, false, true, "hi", true, true, true), Some(Action::Send));
        // Shift+Enter 永远是换行；空白 / 未就绪 / 没焦点都不动作
        assert_eq!(enter_action(true, true, false, "hi", true, true, true), None);
        assert_eq!(enter_action(true, false, false, "  ", true, true, false), None);
        assert_eq!(enter_action(true, false, false, "hi", false, true, false), None);
        assert_eq!(enter_action(true, false, false, "hi", true, false, false), None);
        // Shift+Enter 是换行
        assert!(!should_send(true, true, "hi", true, true));
        // 空白不发
        assert!(!should_send(true, false, "   \n ", true, true));
        // 引擎没就绪不发
        assert!(!should_send(true, false, "hi", false, true));
        // 没聚焦（在别处按回车）不发
        assert!(!should_send(true, false, "hi", true, false));
        // 没按回车不发
        assert!(!should_send(false, false, "hi", true, true));
    }
}
