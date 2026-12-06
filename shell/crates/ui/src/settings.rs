//! 设置：与 Web 侧「设置菜单 + 设置弹窗」结构对齐。
//!
//! Web 的底部齿轮弹 11 项菜单（Workbench.tsx 的 settingsMenu），每一项打开一个独立的设置弹窗。
//! 原生侧照抄这个结构：菜单 11 项 + 一个双栏弹窗（左导航 / 右内容）。
//!
//! 每一项只有两种状态，不写第三种：
//! 1. **已接**：值来自内核回读（模型 / 思考档位）或壳自己的状态（主题 / 缩放），点了真的生效；
//! 2. **未接**：弹窗里写清「Web 侧是什么」「这里为什么没有」（内核 v0.36.0 缺命令，或那功能
//!    属于 Web 的 agent-host），不留假开关。
//!
//! 金图基线不受影响：弹窗默认关闭，且 shot 模式没有指针。

use eframe::egui::{self, pos2, vec2, Color32, FontFamily, FontId, Rect};

use crate::fileio::Tier;
use crate::runtime::RuntimeHandle;
use crate::shell::{soft_shadow, text, text_b, text_center};
use crate::state::{self, Shared, Snapshot};
use crate::theme::{self, Theme};

pub struct Section {
    pub id: &'static str,
    pub label: &'static str,
    /// 菜单里的副标题（照 Web 的 settings.menu.*Hint）
    pub hint: &'static str,
}

/// 11 项，顺序与 Web 的菜单完全一致。
pub const SECTIONS: &[Section] = &[
    Section { id: "general", label: "General", hint: "常规：语言、字号、热加载" },
    Section { id: "models", label: "Models", hint: "模型与登录：选择模型、登录账号" },
    Section { id: "auto", label: "Auto", hint: "Auto 路由：按任务难度自动选快 / 强模型" },
    Section { id: "aux", label: "Aux", hint: "辅助模型：生图、决策、标题等轻量任务" },
    Section { id: "scene", label: "Scene", hint: "场景：私密模式下只用本地模型" },
    Section { id: "provider", label: "Provider", hint: "自定义 Provider：Ollama、自建网关等" },
    Section { id: "plugins", label: "Plugins", hint: "插件：启用 / 停用扩展" },
    Section { id: "dev", label: "Dev", hint: "开发环境与内置浏览器权限" },
    Section { id: "extensions", label: "Extensions", hint: "扩展与集成总览" },
    Section { id: "skills", label: "Skills", hint: "技能安装与管理" },
    Section { id: "help", label: "Help", hint: "帮助：PiForge 功能总览" },
];

fn open_key() -> egui::Id {
    egui::Id::new("rpiforge-settings-open")
}

fn section_key() -> egui::Id {
    egui::Id::new("rpiforge-settings-section")
}

fn scroll_key() -> egui::Id {
    egui::Id::new("rpiforge-settings-scroll")
}

pub fn is_open(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<bool>(open_key())).unwrap_or(false)
}

pub fn open(ui: &egui::Ui, section: &str) {
    ui.ctx().data_mut(|d| d.insert_temp(open_key(), true));
    ui.ctx().data_mut(|d| d.insert_temp(section_key(), section.to_string()));
    ui.ctx().data_mut(|d| d.insert_temp(scroll_key(), 0.0f32));
}

pub fn close(ctx: &egui::Context) {
    ctx.data_mut(|d| d.insert_temp(open_key(), false));
}

fn current_section(ctx: &egui::Context) -> String {
    ctx.data(|d| d.get_temp::<String>(section_key())).unwrap_or_else(|| "general".to_string())
}

/// 设置菜单（Web 的 absolute bottom-full left-2 right-2 popover）。
///
/// 只有菜单开着的时候，壳才调它；bottom 是弹层下边缘（底部工具行上方）。
pub fn menu(ui: &egui::Ui, painter: &egui::Painter, t: &Theme, hover_pos: Option<egui::Pos2>, bottom: f32) {
    let p = t.palette;
    let ink = theme::color(p.ink);
    let faint = theme::color(p.ink_faint);
    let width = 243.0;
    let row_h = 30.0;
    let height = SECTIONS.len() as f32 * row_h + 12.0;
    let menu = Rect::from_min_size(pos2(8.0, bottom - height), vec2(width, height));
    soft_shadow(painter, menu, 12.0, 4.0, 10.0, 2);
    painter.rect_filled(menu, theme::corner(10.0), theme::color(p.bg_elevated));
    painter.rect_stroke(
        menu,
        theme::corner(10.0),
        egui::Stroke::new(1.0, theme::color(p.border)),
        egui::StrokeKind::Inside,
    );
    for (index, section) in SECTIONS.iter().enumerate() {
        let row = Rect::from_min_size(
            pos2(menu.left() + 6.0, menu.top() + 6.0 + index as f32 * row_h),
            vec2(width - 12.0, row_h - 2.0),
        );
        if hover_pos.map(|pos| row.contains(pos)).unwrap_or(false) {
            painter.rect_filled(row, theme::corner(6.0), theme::color(p.bg_hover));
        }
        text_b(painter, row.left() + 8.0, row.top() + 2.0, 12.0, ink, section.label);
        text(painter, row.left() + 8.0, row.top() + 15.0, 10.0, faint, section.hint);
        if ui.interact(row, egui::Id::new(("rpiforge-settings-item", section.id)), egui::Sense::click()).clicked() {
            open(ui, section.id);
        }
    }
}

/// 弹窗本体。Esc / 点遮罩 / 点 × 关闭。
pub fn draw(
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    t: &Theme,
    snap: &Snapshot,
    handle: Option<&RuntimeHandle>,
    shared: Option<&Shared>,
    session_dir: &std::path::Path,
    cwd: &std::path::Path,
) {
    if !is_open(ui.ctx()) {
        return;
    }
    let p = t.palette;
    let ink = theme::color(p.ink);
    let faint = theme::color(p.ink_faint);
    let soft_line = theme::color(p.border_subtle);

    if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        close(ui.ctx());
        return;
    }

    // 遮罩：点空白关窗（Web 的 ModalSurface 同语义）；尺寸跟窗口走
    let (vp_w, vp_h) = crate::shell::viewport();
    let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(vp_w, vp_h));
    painter.rect_filled(screen, 0.0, Color32::from_black_alpha(28));
    if ui.interact(screen, egui::Id::new("rpiforge-settings-backdrop"), egui::Sense::click()).clicked() {
        close(ui.ctx());
        return;
    }

    // 居中，但不超出窗口（最大化/缩小都还在窗口里）
    let card_size = vec2(760.0f32.min(vp_w - 40.0), 600.0f32.min(vp_h - 60.0));
    let card = Rect::from_center_size(pos2(vp_w * 0.5, vp_h * 0.5), card_size);
    soft_shadow(painter, card, 16.0, 6.0, 16.0, 3);
    painter.rect_filled(card, theme::corner(14.0), theme::color(p.bg_elevated));
    painter.rect_stroke(
        card,
        theme::corner(14.0),
        egui::Stroke::new(1.0, theme::color(p.border)),
        egui::StrokeKind::Inside,
    );

    let section = current_section(ui.ctx());
    let title = SECTIONS.iter().find(|s| s.id == section).map(|s| s.label).unwrap_or("Settings");

    text_b(painter, card.left() + 18.0, card.top() + 14.0, 15.0, ink, title);
    painter.line_segment(
        [pos2(card.left(), card.top() + 44.0), pos2(card.right(), card.top() + 44.0)],
        egui::Stroke::new(1.0, soft_line),
    );
    let hover_pos = ui.input(|i| i.pointer.hover_pos());
    let close_btn = Rect::from_min_size(pos2(card.right() - 40.0, card.top() + 10.0), vec2(28.0, 28.0));
    if hover_pos.map(|pos| close_btn.contains(pos)).unwrap_or(false) {
        painter.rect_filled(close_btn, theme::corner(8.0), theme::color(p.bg_hover));
    }
    text_center(painter, close_btn.center().x, close_btn.top() + 6.0, 15.0, faint, "×");
    if ui.interact(close_btn, egui::Id::new("rpiforge-settings-close"), egui::Sense::click()).clicked() {
        close(ui.ctx());
        return;
    }

    // 左导航（11 项）
    let nav = Rect::from_min_size(pos2(card.left() + 10.0, card.top() + 52.0), vec2(180.0, card.height() - 64.0));
    for (index, entry) in SECTIONS.iter().enumerate() {
        let row = Rect::from_min_size(pos2(nav.left(), nav.top() + index as f32 * 30.0), vec2(nav.width(), 28.0));
        let active = entry.id == section;
        if active {
            painter.rect_filled(row, theme::corner(8.0), theme::color(p.bg_selected));
        } else if hover_pos.map(|pos| row.contains(pos)).unwrap_or(false) {
            painter.rect_filled(row, theme::corner(8.0), theme::color(p.bg_hover));
        }
        let color = if active { theme::color(p.accent_strong) } else { ink };
        text_b(painter, row.left() + 10.0, row.top() + 7.0, 12.5, color, entry.label);
        if ui.interact(row, egui::Id::new(("rpiforge-settings-nav", entry.id)), egui::Sense::click()).clicked() {
            ui.ctx().data_mut(|d| d.insert_temp(section_key(), entry.id.to_string()));
            ui.ctx().data_mut(|d| d.insert_temp(scroll_key(), 0.0f32));
        }
    }

    // 右内容区（滚轮滚动，超出裁剪）
    let content = Rect::from_min_size(
        pos2(nav.right() + 14.0, card.top() + 52.0),
        vec2(card.right() - nav.right() - 28.0, card.height() - 76.0),
    );
    painter.line_segment(
        [pos2(content.left() - 8.0, card.top() + 52.0), pos2(content.left() - 8.0, card.bottom() - 24.0)],
        egui::Stroke::new(1.0, soft_line),
    );
    let mut scroll: f32 = ui.ctx().data(|d| d.get_temp(scroll_key())).unwrap_or(0.0);
    if hover_pos.map(|pos| content.contains(pos)).unwrap_or(false) {
        let wheel = ui.input(|i| i.smooth_scroll_delta.y);
        scroll = (scroll - wheel).max(0.0);
    }
    let clipped = painter.with_clip_rect(content);
    let start_y = content.top() - scroll;
    let mut cursor = Cursor {
        painter: &clipped,
        ui: &mut *ui,
        t,
        content,
        y: start_y,
    };
    match section.as_str() {
        "general" => section_general(&mut cursor, snap, handle, shared, session_dir),
        "models" => section_models(&mut cursor, snap, handle),
        "scene" => section_scene(&mut cursor, snap, shared, session_dir),
        "auto" => section_auto(&mut cursor, snap, shared, session_dir),
        "aux" => section_aux(&mut cursor, snap, shared, session_dir),
        "provider" => section_provider(&mut cursor, snap),
        "skills" => section_skills(&mut cursor, cwd, shared),
        "dev" => section_dev(&mut cursor, shared),
        "plugins" => section_plugins(&mut cursor, snap, handle),
        "extensions" => section_extensions(&mut cursor, cwd, session_dir),
        "help" => section_help(&mut cursor),
        other => section_gap(&mut cursor, other),
    }
    let used = cursor.y - start_y;
    let max_scroll = (used - content.height()).max(0.0);
    ui.ctx().data_mut(|d| d.insert_temp(scroll_key(), scroll.min(max_scroll)));
}

/// 内容区绘制用的坐标上下文：y 自上而下推进。
struct Cursor<'a> {
    painter: &'a egui::Painter,
    ui: &'a mut egui::Ui,
    t: &'a Theme,
    content: Rect,
    y: f32,
}

impl<'a> Cursor<'a> {
    fn ink(&self) -> Color32 {
        theme::color(self.t.palette.ink)
    }

    fn muted(&self) -> Color32 {
        theme::color(self.t.palette.ink_muted)
    }

    fn faint(&self) -> Color32 {
        theme::color(self.t.palette.ink_faint)
    }

    fn title(&mut self, s: &str) {
        text_b(self.painter, self.content.left(), self.y, 12.5, self.ink(), &crate::i18n::tf(s));
        self.y += 20.0;
    }

    /// 自动换行的段落
    fn para(&mut self, s: &str, size: f32, color: Color32) {
        let galley = self.painter.layout(
            crate::i18n::tf(s),
            FontId::new(size, FontFamily::Proportional),
            color,
            self.content.width(),
        );
        let h = galley.size().y;
        self.painter.galley(egui::pos2(self.content.left(), self.y), galley, color);
        self.y += h + 6.0;
    }

    /// 缺口说明：浅底一块，说清为什么没接
    fn gap(&mut self, why: &str) {
        let galley = self.painter.layout(
            crate::i18n::tf(why),
            FontId::new(11.5, FontFamily::Proportional),
            self.faint(),
            self.content.width() - 16.0,
        );
        let h = galley.size().y + 12.0;
        let box_rect = Rect::from_min_size(egui::pos2(self.content.left(), self.y), vec2(self.content.width(), h));
        self.painter.rect_filled(box_rect, theme::corner(8.0), theme::color(self.t.palette.bg_subtle));
        self.painter.galley(egui::pos2(box_rect.left() + 8.0, box_rect.top() + 6.0), galley, self.faint());
        self.y += h + 12.0;
    }

    /// 一行「标签 + 分段按钮」，返回点了第几档（已经是当前档则返回 None）
    fn segmented(&mut self, label: &str, id: &str, options: &[(&str, bool)], hint: &str) -> Option<usize> {
        text_b(self.painter, self.content.left(), self.y + 3.0, 12.0, self.ink(), label);
        let mut x = self.content.left() + 96.0;
        let mut clicked = None;
        for (index, (name, active)) in options.iter().enumerate() {
            let rect = Rect::from_min_size(pos2(x, self.y), vec2(64.0, 24.0));
            let fill = if *active { self.t.palette.accent_soft } else { self.t.palette.bg_subtle };
            self.painter.rect_filled(rect, theme::corner(6.0), theme::color(fill));
            let color = if *active { theme::color(self.t.palette.accent_strong) } else { self.muted() };
            text_center(self.painter, rect.center().x, rect.top() + 4.0, 11.5, color, name);
            if self
                .ui
                .interact(rect, egui::Id::new(("rpiforge-settings-seg", id, index)), egui::Sense::click())
                .clicked()
                && !*active
            {
                clicked = Some(index);
            }
            x += 70.0;
        }
        if !hint.is_empty() {
            let hint = crate::i18n::tf(hint);
            text(self.painter, x + 4.0, self.y + 5.0, 10.5, self.faint(), &hint);
        }
        self.y += 32.0;
        clicked
    }

    fn kv(&mut self, key: &str, value: &str) {
        text_b(self.painter, self.content.left(), self.y, 11.5, self.muted(), &crate::i18n::tf(key));
        text(self.painter, self.content.left() + 96.0, self.y, 11.5, self.ink(), &crate::i18n::tf(value));
        self.y += 20.0;
    }

    /// 单行输入框（值存 egui 临时数据，跨帧保留），返回当前文本
    fn input(&mut self, id: &str, hint: &str) -> String {
        let hint = crate::i18n::tf(hint);
        let hint = hint.as_str();
        let key = egui::Id::new(("rpiforge-settings-input", id));
        let mut buf: String = self.ui.ctx().data(|d| d.get_temp(key)).unwrap_or_default();
        let rect = Rect::from_min_size(pos2(self.content.left(), self.y), vec2(self.content.width(), 24.0));
        self.painter
            .rect_filled(rect, theme::corner(6.0), theme::color(self.t.palette.bg_subtle));
        self.ui.put(
            rect.shrink2(vec2(6.0, 3.0)),
            egui::TextEdit::singleline(&mut buf)
                .hint_text(hint)
                .desired_width(rect.width() - 12.0)
                .text_color(self.ink()),
        );
        self.ui.ctx().data_mut(|d| d.insert_temp(key, buf.clone()));
        self.y += 30.0;
        buf
    }

    /// 内容区里的小按钮（重新检测 / 刷新这类），返回 true = 点了
    fn button(&mut self, id: &str, label: &str) -> bool {
        let label = crate::i18n::tf(label);
        let label = label.as_str();
        let width = (label.chars().count() as f32 * 11.5 + 20.0).max(56.0);
        let rect = Rect::from_min_size(pos2(self.content.left(), self.y), vec2(width, 22.0));
        let hover = self
            .ui
            .input(|i| i.pointer.hover_pos())
            .map(|pos| rect.contains(pos))
            .unwrap_or(false);
        let bg = if hover { self.t.palette.bg_hover } else { self.t.palette.bg_subtle };
        self.painter.rect_filled(rect, theme::corner(6.0), theme::color(bg));
        text_center(self.painter, rect.center().x, rect.top() + 3.0, 11.0, self.ink(), label);
        let clicked = self
            .ui
            .interact(rect, egui::Id::new(("rpiforge-settings-btn", id)), egui::Sense::click())
            .clicked();
        self.y += 28.0;
        clicked
    }

    /// 审计表格的一行：通道名 + 说明 + 状态（ok=false 用告警色）
    fn lane(&mut self, name: &str, detail: &str, status: &str, ok: bool) {
        text_b(self.painter, self.content.left(), self.y, 11.5, self.ink(), name);
        text(self.painter, self.content.left() + 108.0, self.y, 10.5, self.faint(), detail);
        let color = if ok { self.muted() } else { theme::color(self.t.palette.danger) };
        text(self.painter, self.content.right() - 96.0, self.y, 10.5, color, status);
        self.y += 19.0;
    }
}

fn section_general(
    v: &mut Cursor,
    snap: &Snapshot,
    handle: Option<&RuntimeHandle>,
    shared: Option<&Shared>,
    session_dir: &std::path::Path,
) {
    let dark = matches!(v.t.mode, rpiforge_theme::Mode::Dark);
    v.title(crate::i18n::t("外观"));
    if v.segmented("主题", "theme", &[("浅色", !dark), ("深色", dark)], "").is_some() {
        // 换主题要清排版缓存，只有 main 拿得到那个 View：借命令面板的动作通道
        v.ui.ctx().data_mut(|d| {
            d.insert_temp(crate::controls::palette_action_id(), Some("theme".to_string()))
        });
    }
    let zoom = v.ui.ctx().zoom_factor();
    let options = [
        ("90%", (zoom - 0.9).abs() < 0.01),
        ("100%", (zoom - 1.0).abs() < 0.01),
        ("110%", (zoom - 1.1).abs() < 0.01),
    ];
    if let Some(index) = v.segmented("界面缩放", "zoom", &options, "") {
        let zoom = [0.9, 1.0, 1.1][index];
        v.ui.ctx().set_zoom_factor(zoom);
        // 与右栏宽度共用 session_dir/ui.json（读改写，别把 rightWidth 抹掉）
        state::save_ui_zoom(session_dir, zoom);
    }
    v.gap(crate::i18n::t("缩放写 session_dir/ui.json（与右栏宽度同一个文件），下次启动沿用；Web 是写 localStorage，语义一样。"));
    v.y += 4.0;

    v.title(crate::i18n::t("思考强度"));
    if snap.control.levels.is_empty() {
        v.para(crate::i18n::t("内核还没回读可用档位（未连接）。"), 11.5, v.faint());
    } else {
        let levels: Vec<String> = snap.control.levels.iter().cloned().collect();
        let mut x = v.content.left();
        for (index, level) in levels.iter().enumerate() {
            let rect = Rect::from_min_size(pos2(x, v.y), vec2(52.0, 24.0));
            let active = snap.control.thinking == *level;
            let fill = if active { v.t.palette.accent_soft } else { v.t.palette.bg_subtle };
            v.painter.rect_filled(rect, theme::corner(6.0), theme::color(fill));
            let color = if active { theme::color(v.t.palette.accent_strong) } else { v.muted() };
            text_center(v.painter, rect.center().x, rect.top() + 4.0, 11.0, color, level);
            if v.ui.interact(rect, egui::Id::new(("rpiforge-settings-level", index)), egui::Sense::click()).clicked() {
                if let Some(handle) = handle {
                    handle.set_thinking(level.clone());
                }
            }
            x += 58.0;
            if x + 52.0 > v.content.right() {
                x = v.content.left();
                v.y += 30.0;
            }
        }
        v.y += 32.0;
        let now = if snap.control.thinking.is_empty() { "未知" } else { snap.control.thinking.as_str() };
        v.para(&crate::itext!("当前：{now}（值以内核 get_state 回读为准）"), 11.0, v.faint());
    }
    v.y += 4.0;

    v.title(crate::i18n::t("行为"));
    // 完成提示音：壳侧偏好，与工具条最后一颗是同一个开关
    if v
        .segmented("完成提示音", "sound", &[("开", snap.control.sound), ("关", !snap.control.sound)], "")
        .is_some()
    {
        if let Some(shared) = shared {
            if let Ok(mut guard) = shared.lock() {
                guard.control.sound = !snap.control.sound;
                let label = if guard.control.sound { "完成提示音：开" } else { "完成提示音：关" };
                guard.control.notify(label);
            }
        }
    }
    // 思考过程：只是渲染开关——关掉事件照收照存，不画而已（不假装内核没给）
    let show_thinking = snap.control.show_thinking;
    if v
        .segmented("思考过程", "show-thinking", &[("显示", show_thinking), ("隐藏", !show_thinking)], "")
        .is_some()
    {
        crate::state::save_ui_show_thinking(session_dir, !show_thinking);
        if let Some(shared) = shared {
            if let Ok(mut guard) = shared.lock() {
                guard.control.show_thinking = !show_thinking;
                guard
                    .control
                    .notify(if show_thinking { "思考过程：已隐藏（事件仍照收）" } else { "思考过程：已显示" });
            }
        }
    }
    v.gap(crate::i18n::t("思考过程来自内核的 thinking_delta；隐藏只是不渲染，事件仍照收照存。"));

    // 权限档：只读 / 可写 / 询问，走 configure_file_io 告知内核
    let tiers = [Tier::ReadOnly, Tier::Write, Tier::Ask];
    let options: Vec<(&str, bool)> = tiers
        .iter()
        .map(|tier| (tier.label(), snap.control.io_tier == *tier))
        .collect();
    if let Some(index) = v.segmented("文件权限", "io-tier", &options, "") {
        if let Some(handle) = handle {
            handle.set_io_tier(tiers[index]);
        }
    }
    v.gap(crate::i18n::t("权限档会 configure_file_io 告知内核；询问档的请求进画布顶部审批卡片（允许 / 拒绝）。"));
    v.y += 4.0;

    v.title(crate::i18n::t("输入"));
    let queue_default = snap.control.enter_queue;
    if let Some(index) =
        v.segmented("Enter 行为", "enter-mode", &[("发送", !queue_default), ("排队", queue_default)], "")
    {
        let queue = index == 1;
        if let Some(shared) = shared {
            if let Ok(mut guard) = shared.lock() {
                guard.control.enter_queue = queue;
                guard.control.notify(if queue {
                    "Enter：排队（Alt+Enter 改为直接发送）"
                } else {
                    "Enter：发送"
                });
            }
            state::save_ui_enter_queue(session_dir, queue);
        }
    }
    v.kv("Shift+Enter", "换行（永远）");
    v.kv("Alt+Enter", if queue_default { "直接发送" } else { "排队" });
    v.gap(crate::i18n::t("排队走内核 queue_message（deliverAs=nextTurn）：队列是内核自己的，不打断当前这一轮。偏好写 ui.json，重启沿用——与 Web 的 settings.enter 同语义。"));
    v.title(crate::i18n::t("语言"));
    let lang = snap.control.lang.clone();
    let options = [
        ("系统", lang == "system"),
        ("中文", lang == "zh"),
        ("English", lang == "en"),
    ];
    if let Some(index) = v.segmented("语言", "lang", &options, "") {
        let code = ["system", "zh", "en"][index].to_string();
        crate::i18n::set(match code.as_str() {
            "en" => crate::i18n::Lang::En,
            "zh" => crate::i18n::Lang::Zh,
            _ => crate::i18n::system_lang(),
        });
        if let Some(shared) = shared {
            if let Ok(mut guard) = shared.lock() {
                guard.control.lang = code.clone();
                guard.control.notify(crate::itext!("界面语言：{code}", code = code));
            }
            state::save_ui_lang(session_dir, &code);
        }
    }
    let (translated, total) = crate::i18n::coverage();
    v.gap(&crate::itext!("已英文化 {translated}/{total} 条结构文案（导航说明、分区标题、按钮、常用值）；说明段落仍是中文。词条表在 i18n.rs，往里加条目就能继续扩，代码侧不用改。"
    ));
}

fn section_models(v: &mut Cursor, snap: &Snapshot, handle: Option<&RuntimeHandle>) {
    let current = snap
        .control
        .model
        .as_ref()
        .map(|m| format!("{} · {}", m.provider.clone().unwrap_or_else(|| "-".to_string()), m.name))
        .unwrap_or_else(|| "未连接".to_string());
    v.kv(crate::i18n::t("当前模型"), &current);
    let thinking = if snap.control.thinking.is_empty() { "未知" } else { snap.control.thinking.as_str() };
    v.kv(crate::i18n::t("思考强度"), thinking);
    v.y += 6.0;
    v.title(crate::i18n::t("内核声明的模型"));
    if snap.control.models.is_empty() {
        v.para(crate::i18n::t("内核还没回读模型表（未连接或凭据缺失）。"), 11.5, v.faint());
    } else {
        let models: Vec<_> = snap.control.models.iter().cloned().collect();
        let mut provider = String::new();
        for (index, model) in models.iter().enumerate() {
            if model.provider != provider {
                provider = model.provider.clone();
                v.y += 4.0;
                text(v.painter, v.content.left(), v.y, 10.5, v.faint(), &provider);
                v.y += 16.0;
            }
            let row = Rect::from_min_size(pos2(v.content.left(), v.y), vec2(v.content.width(), 24.0));
            let active = snap
                .control
                .model
                .as_ref()
                .map(|m| m.model == model.model_id)
                .unwrap_or(false);
            if active {
                v.painter.rect_filled(row, theme::corner(6.0), theme::color(v.t.palette.bg_selected));
            }
            let color = if active { theme::color(v.t.palette.accent_strong) } else { v.ink() };
            text(v.painter, row.left() + 8.0, row.top() + 4.0, 11.5, color, &model.name);
            text(v.painter, row.left() + 240.0, row.top() + 5.0, 10.5, v.faint(), &model.model_id);
            if !active
                && v.ui
                    .interact(row, egui::Id::new(("rpiforge-settings-model", index)), egui::Sense::click())
                    .clicked()
            {
                if let Some(handle) = handle {
                    handle.set_model(Some(model.provider.clone()), model.model_id.clone());
                }
            }
            v.y += 26.0;
        }
    }
    v.y += 6.0;
    v.gap(crate::i18n::t("登录 / 账号体系在 Web 的 agent-host 里；本机凭据由内核自己读配置，壳不改也不存。"));
}

fn section_plugins(v: &mut Cursor, snap: &Snapshot, handle: Option<&RuntimeHandle>) {
    v.title(crate::i18n::t("内核包命令（list_package_commands）"));
    if snap.control.package_commands.is_empty() {
        v.para(crate::i18n::t("内核没装任何包命令。装包后这里会出现可点的一行。"), 11.5, v.faint());
    } else {
        let commands: Vec<String> = snap.control.package_commands.iter().cloned().collect();
        for (index, name) in commands.iter().enumerate() {
            let row = Rect::from_min_size(pos2(v.content.left(), v.y), vec2(v.content.width(), 24.0));
            let hover = v
                .ui
                .input(|i| i.pointer.hover_pos())
                .map(|pos| row.contains(pos))
                .unwrap_or(false);
            if hover {
                v.painter.rect_filled(row, theme::corner(6.0), theme::color(v.t.palette.bg_hover));
            }
            text_b(v.painter, row.left() + 8.0, row.top() + 4.0, 11.5, v.ink(), name);
            text(v.painter, row.right() - 64.0, row.top() + 5.0, 10.5, v.faint(), "调用");
            if v.ui
                .interact(row, egui::Id::new(("rpiforge-settings-pkgcmd", index)), egui::Sense::click())
                .clicked()
            {
                if let Some(handle) = handle {
                    handle.invoke_package(name.clone());
                }
            }
            v.y += 26.0;
        }
    }
    v.y += 6.0;
    v.title(crate::i18n::t("壳侧工具"));
    for name in ["desktop_open_url", "desktop_clipboard_read", "desktop_clipboard_write", "desktop_notify"] {
        text(v.painter, v.content.left(), v.y, 11.5, v.ink(), name);
        v.y += 18.0;
    }
    v.y += 6.0;
    v.gap(crate::i18n::t("点一行 = 内核 invoke_package_command：它把包命令渲染成 prompt 再跑一轮，过程和结果都走正常事件流（转录里能看见）。启用 / 停用包归内核的包管理，壳不装不卸。"));
}

fn section_gap(v: &mut Cursor, section: &str) {
    let (web, here) = match section {
        _ => ("未知分区。", "没有对应实现。"),
    };
    v.title(crate::i18n::t("Web 侧"));
    v.para(web, 12.0, v.ink());
    v.y += 4.0;
    v.title(crate::i18n::t("本机"));
    v.para(here, 12.0, v.muted());
    v.y += 6.0;
    v.gap(crate::i18n::t("状态：未接。这里不摆开关——摆了也只会改本地变量，模型那边不会变。"));
}

/// 场景：常规 / 私密。私密是**闸门**，不是建议——具体拦截在 runtime 的 set_model 分支里，
/// 这里只负责切开关、把真实 provider 表摊开给用户看，以及如实标出哪条通道本机根本没有。
fn section_scene(
    v: &mut Cursor,
    snap: &Snapshot,
    shared: Option<&Shared>,
    session_dir: &std::path::Path,
) {
    let private = snap.control.scene_private;
    v.title(crate::i18n::t("场景"));
    let options = [("常规", !private), ("私密", private)];
    if let Some(index) = v.segmented("当前场景", "scene", &options, "") {
        let on = index == 1;
        if let Some(shared) = shared {
            if let Ok(mut guard) = shared.lock() {
                guard.control.scene_private = on;
                guard.control.notify(if on {
                    "场景：私密（切模型只放行本地/内网 provider）"
                } else {
                    "场景：常规"
                });
            }
            state::save_ui_scene(session_dir, on);
        }
    }
    v.gap(crate::i18n::t("私密是硬约束：切模型时 runtime 用 models.json 里真实的 provider 表核对落点，公网或表里没有的 provider 一律不下发，原因写进状态行。Web 侧由服务端 409 拦，这里由壳拦。开关写 session_dir/ui.json，重启沿用。"));
    v.y += 4.0;

    v.title(crate::i18n::t("出网通道审计"));
    let known: Vec<crate::envprobe::ProviderInfo> = snap.control.providers.iter().cloned().collect();
    let provider = snap.control.model.as_ref().and_then(|m| m.provider.clone());
    let (detail, status, ok) = match crate::envprobe::model_provider_local(provider.as_deref(), &known) {
        Some(true) => (provider.clone().unwrap_or_default(), "本地/内网", true),
        Some(false) => (provider.clone().unwrap_or_default(), "公网 → 拒绝", false),
        None => (provider.clone().unwrap_or_else(|| "未连接".to_string()), "无法确认 → 拒绝", false),
    };
    v.lane(crate::i18n::t("主对话模型"), &detail, if private { status } else { "不限" }, !private || ok);
    // Auto 的两档也是真通道：私密模式下它必须同样落在本地/内网（发送前会被 main.rs 拦）
    let auto = snap.control.auto.clone();
    let lane_of = |model: &Option<crate::auto::ModelRef>| match model {
        Some(model) => {
            let local = crate::envprobe::model_provider_local(Some(&model.provider), &known);
            let status = match local {
                Some(true) => "本地/内网",
                Some(false) => "公网 → 跳过",
                None => "无法确认 → 跳过",
            };
            (model.model_id.clone(), status, local == Some(true))
        }
        None => ("未配置".to_string(), "未配置", true),
    };
    for (name, model) in [("Auto 快档", &auto.fast), ("Auto 强档", &auto.strong)] {
        let (picked, status, local) = lane_of(model);
        let state = if !auto.on {
            "未启用"
        } else if private {
            status
        } else {
            "不限"
        };
        v.lane(name, &picked, state, !auto.on || !private || local);
    }
    v.lane(crate::i18n::t("文件读写"), "壳侧执行，不出网", "通过", true);
    v.lane(crate::i18n::t("生图 / 决策模型"), "本机没有这两条通道", "未接", true);
    v.y += 6.0;
    let gate = if private { "开" } else { "关" };
    v.para(&crate::itext!("闸门当前：{gate}。真会出网的通道只有三条：主对话模型、Auto 快档、Auto 强档——三条都在这里按 models.json 的真实地址判定，私密模式下指向公网就跳过（发送前拦，不靠自觉）。生图 / 决策本机没有，故标未接。"), 11.0, v.faint());
}

/// Provider：读内核自己那份 models.json 的真实 provider 表（只读，含本地/内网判定）。
/// Auto：壳侧按复杂度在快档 / 强档之间切模型（发送前 set_model，状态行给理由）。
fn section_auto(
    v: &mut Cursor,
    snap: &Snapshot,
    shared: Option<&Shared>,
    session_dir: &std::path::Path,
) {
    let route = snap.control.auto.clone();
    v.title(crate::i18n::t("Auto 路由"));
    let on = route.on;
    if v.segmented("启用", "auto-on", &[("开", on), ("关", !on)], "").is_some() {
        let mut next = route.clone();
        next.on = !on;
        if let Some(shared) = shared {
            if let Ok(mut guard) = shared.lock() {
                guard.control.auto = next.clone();
                guard.control.notify(if next.on {
                    "Auto 路由：开（发送前按规则切模型）"
                } else {
                    "Auto 路由：关"
                });
            }
            state::save_ui_auto(session_dir, &next);
        }
    }
    let name_of = |model: &Option<crate::auto::ModelRef>| {
        model
            .as_ref()
            .map(|m| format!("{} · {}", m.provider, m.model_id))
            .unwrap_or_else(|| "未选".to_string())
    };
    v.kv(crate::i18n::t("快档"), &name_of(&route.fast));
    v.kv(crate::i18n::t("强档"), &name_of(&route.strong));
    v.kv(crate::i18n::t("状态"), if route.ready() { "可路由" } else { "两档没配齐，暂不干预" });
    v.y += 4.0;

    // 目标档位：下面的模型行点一下就赋给选中的档
    let target_key = egui::Id::new("rpiforge-settings-auto-target");
    let mut target: u8 = v.ui.ctx().data(|d| d.get_temp(target_key)).unwrap_or(0);
    if let Some(index) = v.segmented("把模型设为", "auto-target", &[("快档", target == 0), ("强档", target == 1)], "") {
        target = index as u8;
        v.ui.ctx().data_mut(|d| d.insert_temp(target_key, target));
    }
    v.title(crate::i18n::t("内核声明的模型"));
    if snap.control.models.is_empty() {
        v.para(crate::i18n::t("内核还没回读模型表（未连接或凭据缺失）。"), 11.5, v.faint());
    } else {
        let models: Vec<crate::state::ModelOption> = snap.control.models.iter().cloned().collect();
        for (index, model) in models.iter().enumerate() {
            let row = Rect::from_min_size(pos2(v.content.left(), v.y), vec2(v.content.width(), 24.0));
            let is_fast = route.fast.as_ref().map(|m| m.model_id == model.model_id).unwrap_or(false);
            let is_strong = route.strong.as_ref().map(|m| m.model_id == model.model_id).unwrap_or(false);
            if is_fast || is_strong {
                v.painter.rect_filled(row, theme::corner(6.0), theme::color(v.t.palette.bg_selected));
            }
            text(v.painter, row.left() + 8.0, row.top() + 4.0, 11.5, v.ink(), &model.name);
            let tag = if is_fast && is_strong {
                "快 + 强"
            } else if is_fast {
                "快档"
            } else if is_strong {
                "强档"
            } else {
                ""
            };
            if !tag.is_empty() {
                text(
                    v.painter,
                    row.right() - 58.0,
                    row.top() + 5.0,
                    10.5,
                    theme::color(v.t.palette.accent_strong),
                    tag,
                );
            }
            if v.ui
                .interact(row, egui::Id::new(("rpiforge-settings-auto-model", index)), egui::Sense::click())
                .clicked()
            {
                if let Some(shared) = shared {
                    let picked = crate::auto::ModelRef {
                        provider: model.provider.clone(),
                        model_id: model.model_id.clone(),
                    };
                    let mut next = route.clone();
                    if target == 0 {
                        next.fast = Some(picked);
                    } else {
                        next.strong = Some(picked);
                    }
                    if let Ok(mut guard) = shared.lock() {
                        guard.control.auto = next.clone();
                        guard.control.notify(crate::itext!("Auto {}：{}",
                            if target == 0 { "快档" } else { "强档" },
                            model.model_id
                        ));
                    }
                    state::save_ui_auto(session_dir, &next);
                }
            }
            v.y += 26.0;
        }
    }
    v.y += 4.0;
    v.gap(&crate::itext!("规则写死在壳里（可单测）：≥{} 字 → 强档；命中复杂词（重构 / 架构 / 设计 / 迁移 / 评审 / review / 调试 / 排查 / 优化 / 计划）→ 强档；其余 → 快档。命中时先发内核 set_model 再发 prompt，状态行标出理由。Web 侧由服务端分配模型，内核 v0.36.0 没有路由命令，所以这是壳侧规则，不假装内核有能力。",
        crate::auto::LONG_PROMPT
    ));
}

/// Aux：辅助模型只做一件本机能真做的事——给会话起标题（壳侧 HTTP，内核没有这个命令）。
fn section_aux(
    v: &mut Cursor,
    snap: &Snapshot,
    shared: Option<&Shared>,
    session_dir: &std::path::Path,
) {
    let config = snap.control.aux.clone();
    v.title(crate::i18n::t("辅助模型"));
    let on = config.on;
    if v.segmented("启用", "aux-on", &[("开", on), ("关", !on)], "").is_some() {
        let mut next = config.clone();
        next.on = !on;
        if let Some(shared) = shared {
            if let Ok(mut guard) = shared.lock() {
                guard.control.aux = next.clone();
                guard.control.notify(if next.on { "辅助模型：开" } else { "辅助模型：关" });
            }
            state::save_ui_aux(session_dir, &next);
        }
    }
    let picked = if config.ready() {
        format!("{} · {}", config.provider, config.model_id)
    } else {
        "未选".to_string()
    };
    v.kv(crate::i18n::t("当前"), &picked);
    v.y += 4.0;

    v.title(crate::i18n::t("点一行设为辅助模型"));
    if snap.control.models.is_empty() {
        v.para(crate::i18n::t("内核还没回读模型表（未连接或凭据缺失）。"), 11.5, v.faint());
    } else {
        let models: Vec<crate::state::ModelOption> = snap.control.models.iter().cloned().collect();
        for (index, model) in models.iter().enumerate() {
            let row = Rect::from_min_size(pos2(v.content.left(), v.y), vec2(v.content.width(), 24.0));
            let active = config.provider == model.provider && config.model_id == model.model_id;
            if active {
                v.painter.rect_filled(row, theme::corner(6.0), theme::color(v.t.palette.bg_selected));
            }
            let color = if active { theme::color(v.t.palette.accent_strong) } else { v.ink() };
            text(v.painter, row.left() + 8.0, row.top() + 4.0, 11.5, color, &model.name);
            text(v.painter, row.right() - 92.0, row.top() + 5.0, 10.5, v.faint(), &model.provider);
            if !active
                && v.ui
                    .interact(row, egui::Id::new(("rpiforge-settings-aux-model", index)), egui::Sense::click())
                    .clicked()
            {
                if let Some(shared) = shared {
                    let mut next = config.clone();
                    next.provider = model.provider.clone();
                    next.model_id = model.model_id.clone();
                    if let Ok(mut guard) = shared.lock() {
                        guard.control.aux = next.clone();
                        guard.control.notify(crate::itext!("辅助模型：{}", model.model_id));
                    }
                    state::save_ui_aux(session_dir, &next);
                }
            }
            v.y += 26.0;
        }
    }
    v.y += 4.0;

    v.title(crate::i18n::t("给当前会话生成标题"));
    if v.button("aux-title", "用辅助模型生成") {
        let session: String = v
            .ui
            .ctx()
            .data(|d| d.get_temp(egui::Id::new("rpiforge-active-session")))
            .unwrap_or_default();
        let prompt = snap
            .messages
            .iter()
            .find(|message| matches!(message.role, crate::state::Role::User))
            .map(|message| message.text.clone())
            .unwrap_or_default();
        let mut problem: Option<String> = None;
        if session.is_empty() {
            problem = Some("没有打开的会话".to_string());
        } else if prompt.trim().is_empty() {
            problem = Some("这个会话还没有你的消息".to_string());
        } else if !config.ready() {
            problem = Some("还没选辅助模型".to_string());
        }
        if let Some(problem) = problem {
            if let Some(shared) = shared {
                if let Ok(mut guard) = shared.lock() {
                    guard.control.notify(crate::itext!("辅助模型：{problem}"));
                }
            }
        } else if let Some((base, key)) = crate::envprobe::provider_auth(&config.provider) {
            crate::auxmodel::spawn_title_job(
                session_dir.to_path_buf(),
                session,
                base,
                key,
                config.model_id.clone(),
                prompt,
                shared.cloned(),
            );
        } else if let Some(shared) = shared {
            if let Ok(mut guard) = shared.lock() {
                guard.control.notify(crate::itext!("辅助模型：{} 不在 models.json 里", config.provider));
            }
        }
    }
    v.y += 2.0;
    v.gap(crate::i18n::t("生成走 OpenAI 兼容的 /chat/completions，后台线程发、绝不等网络，只支持 http:// 端点（https 要 TLS 栈，本机没引）；结果写壳侧 titles.json 并进通知中心。Web 侧 Aux 还管生图与决策模型——本机没有这两个通道，所以只接标题这一条。"));
}

fn section_provider(v: &mut Cursor, snap: &Snapshot) {
    v.title(crate::i18n::t("内核读的配置"));
    match crate::envprobe::models_json_path() {
        Some(path) => v.kv("models.json", &path.display().to_string()),
        None => v.para(
            crate::i18n::t("没找到 %USERPROFILE%\\.rpi\\agent\\models.json —— 内核手上没有 provider 配置。"),
            11.5,
            v.faint(),
        ),
    }
    v.y += 4.0;
    v.title(crate::i18n::t("Provider 表"));
    let known: Vec<crate::envprobe::ProviderInfo> = snap.control.providers.iter().cloned().collect();
    if known.is_empty() {
        v.para(crate::i18n::t("provider 表为空：文件不存在，或里面没有 providers 键。"), 11.5, v.faint());
    } else {
        for info in &known {
            let row = Rect::from_min_size(pos2(v.content.left(), v.y), vec2(v.content.width(), 26.0));
            text_b(v.painter, row.left(), row.top() + 4.0, 11.5, v.ink(), &info.id);
            let addr = if info.base_url.is_empty() { "（无 baseUrl）".to_string() } else { info.base_url.clone() };
            text(v.painter, row.left() + 116.0, row.top() + 5.0, 10.5, v.faint(), &addr);
            let (tag, color) = if info.local {
                ("本地/内网", v.muted())
            } else {
                ("公网", theme::color(v.t.palette.danger))
            };
            text(v.painter, row.right() - 176.0, row.top() + 5.0, 10.5, color, tag);
            text(v.painter, row.right() - 116.0, row.top() + 5.0, 10.5, v.faint(), &crate::itext!("{} 模型", info.models));
            // 测连通性：真连一次 <baseUrl>/models（后台线程，界面不等网络）
            let btn = Rect::from_min_size(pos2(row.right() - 56.0, row.top() + 3.0), vec2(48.0, 17.0));
            let hover = v
                .ui
                .input(|i| i.pointer.hover_pos())
                .map(|pos| btn.contains(pos))
                .unwrap_or(false);
            let fill = if hover { v.t.palette.bg_hover } else { v.t.palette.bg_subtle };
            v.painter.rect_filled(btn, theme::corner(5.0), theme::color(fill));
            text_center(v.painter, btn.center().x, btn.top() + 1.0, 10.0, v.muted(), "测试");
            if v.ui
                .interact(btn, egui::Id::new(("rpiforge-settings-probe", &info.id)), egui::Sense::click())
                .clicked()
            {
                crate::envprobe::probe_async(info.id.clone());
            }
            v.y += 26.0;
            if let Some(result) = crate::envprobe::probe_result(&info.id) {
                let color = if result.starts_with("可达") {
                    v.muted()
                } else {
                    theme::color(v.t.palette.danger)
                };
                v.para(&result, 10.0, color);
            }
            v.y += 2.0;
        }
    }
    v.y += 4.0;
    v.gap(crate::i18n::t("只读：这份文件归内核读，壳不改也不写（就算写了，也要重启内核才生效）。新增 Provider 请直接编辑上面那个文件；连通性以内核启动结果为准——起不来时它把 stderr 原样带到状态行。"));
}

/// Skills：扫磁盘上真实的技能目录（与内核同一批），只读。
fn section_skills(v: &mut Cursor, cwd: &std::path::Path, shared: Option<&Shared>) {
    fn notify(shared: Option<&Shared>, text: String) {
        if let Some(shared) = shared {
            if let Ok(mut guard) = shared.lock() {
                guard.control.notify(text);
            }
        }
    }
    let list = crate::envprobe::skills(cwd);
    let enabled = list.iter().filter(|skill| skill.enabled).count();
    v.title(&crate::itext!("技能库（{} 个，启用 {}）", list.len(), enabled));
    if list.is_empty() {
        v.para(
            crate::i18n::t("四个技能根目录里都没有技能：~/.agents/skills、~/.rpi/skills、<项目>/.agents/skills、<项目>/.rpi/skills。下面可以从本地目录装一个。"),
            11.5,
            v.faint(),
        );
    } else {
        for (index, skill) in list.iter().enumerate() {
            let row = Rect::from_min_size(pos2(v.content.left(), v.y), vec2(v.content.width(), 20.0));
            let color = if skill.enabled { v.ink() } else { v.faint() };
            text_b(v.painter, row.left(), row.top() + 2.0, 11.5, color, &skill.name);
            let scope = if skill.scope == "project" { "项目" } else { "全局" };
            text(v.painter, row.left() + 176.0, row.top() + 3.0, 10.0, v.faint(), scope);
            if !skill.enabled {
                text(v.painter, row.left() + 208.0, row.top() + 3.0, 10.0, v.faint(), "已停用");
            }
            // 启用 / 停用：改文件名（内核按 SKILL.md 找技能）
            let toggle = Rect::from_min_size(pos2(row.right() - 112.0, row.top()), vec2(52.0, 16.0));
            let hover_toggle = v
                .ui
                .input(|i| i.pointer.hover_pos())
                .map(|pos| toggle.contains(pos))
                .unwrap_or(false);
            let fill = if hover_toggle { v.t.palette.bg_hover } else { v.t.palette.bg_subtle };
            v.painter.rect_filled(toggle, theme::corner(5.0), theme::color(fill));
            text_center(
                v.painter,
                toggle.center().x,
                toggle.top() + 1.0,
                10.0,
                v.muted(),
                if skill.enabled { "停用" } else { "启用" },
            );
            if v.ui
                .interact(toggle, egui::Id::new(("rpiforge-skill-toggle", index)), egui::Sense::click())
                .clicked()
            {
                match crate::envprobe::set_skill_enabled(&skill.dir, !skill.enabled) {
                    Ok(()) => notify(
                        shared,
                        crate::itext!("技能 {} 已{}", skill.name, if skill.enabled { "停用" } else { "启用" }),
                    ),
                    Err(error) => notify(shared, crate::itext!("改不动：{error}")),
                }
            }
            // 删除：按两下才真删（第二下变「确认删除」）
            let armed_key = egui::Id::new(("rpiforge-skill-del-armed", index));
            let armed: bool = v.ui.ctx().data(|d| d.get_temp(armed_key)).unwrap_or(false);
            let delete = Rect::from_min_size(pos2(row.right() - 54.0, row.top()), vec2(54.0, 16.0));
            let hover_delete = v
                .ui
                .input(|i| i.pointer.hover_pos())
                .map(|pos| delete.contains(pos))
                .unwrap_or(false);
            let delete_fill = if hover_delete { v.t.palette.bg_hover } else { v.t.palette.bg_subtle };
            v.painter.rect_filled(delete, theme::corner(5.0), theme::color(delete_fill));
            let delete_color = if armed { theme::color(v.t.palette.danger) } else { v.muted() };
            text_center(
                v.painter,
                delete.center().x,
                delete.top() + 1.0,
                10.0,
                delete_color,
                if armed { "确认删除" } else { "删除" },
            );
            if v.ui
                .interact(delete, egui::Id::new(("rpiforge-skill-del", index)), egui::Sense::click())
                .clicked()
            {
                if armed {
                    match crate::envprobe::remove_skill(&skill.dir) {
                        Ok(()) => notify(shared, crate::itext!("技能 {} 已删除", skill.name)),
                        Err(error) => notify(shared, crate::itext!("删不掉：{error}")),
                    }
                    v.ui.ctx().data_mut(|d| d.insert_temp(armed_key, false));
                } else {
                    v.ui.ctx().data_mut(|d| d.insert_temp(armed_key, true));
                }
            }
            v.y += 22.0;
            if !skill.description.is_empty() {
                v.para(&skill.description, 10.0, v.faint());
            }
            v.y += 3.0;
        }
    }
    v.y += 4.0;
    v.title(crate::i18n::t("从本地目录安装（复制到技能根）"));
    // 装到哪：全局 ~/.agents/skills，还是当前项目 <cwd>/.agents/skills
    let scope_key = egui::Id::new("rpiforge-settings-skill-scope");
    let mut project_scope: bool = v.ui.ctx().data(|d| d.get_temp(scope_key)).unwrap_or(false);
    let options = [("全局", !project_scope), ("项目", project_scope)];
    if let Some(index) = v.segmented(crate::i18n::t("安装到"), "skill-scope", &options, "") {
        project_scope = index == 1;
        v.ui.ctx().data_mut(|d| d.insert_temp(scope_key, project_scope));
    }
    let path = v.input("skill-install", "技能目录绝对路径（必须含 SKILL.md）");
    if v.button("skill-install-go", "安装") {
        let trimmed = path.trim().to_string();
        if trimmed.is_empty() {
            notify(shared, "技能安装：先填一个目录路径".to_string());
        } else {
            let scope = if project_scope { "project" } else { "global" };
            match crate::envprobe::install_skill(std::path::Path::new(&trimmed), scope, Some(cwd)) {
                Ok(target) => notify(shared, crate::itext!("已安装到 {}", target.display())),
                Err(error) => notify(shared, crate::itext!("安装失败：{error}")),
            }
        }
    }
    v.gap(crate::i18n::t("停用是真的：把 SKILL.md 改名成 SKILL.md.disabled（内核按 SKILL.md 找技能，下次加载技能表就不再带上它），启用是改回来。删除按两下才动手（第二下变「确认删除」）。安装是把目录复制到技能根（全局 ~/.agents/skills 或项目 <cwd>/.agents/skills），同名不覆盖。"));
}

/// Dev：工具链走真实进程探测（后台线程 + 缓存，绘制不等它）；内置浏览器权限本机没有执行者。
fn section_dev(v: &mut Cursor, shared: Option<&Shared>) {
    v.title(crate::i18n::t("工具链"));
    match crate::envprobe::toolchain_cached(false) {
        None => v.para(crate::i18n::t("检测中…（后台线程跑 --version，界面不等它）"), 11.5, v.faint()),
        Some(tools) => {
            for tool in &tools {
                text_b(v.painter, v.content.left(), v.y, 11.5, v.ink(), tool.name);
                match &tool.version {
                    Some(version) => text(v.painter, v.content.left() + 72.0, v.y, 10.5, v.faint(), version),
                    None => text(v.painter, v.content.left() + 72.0, v.y, 10.5, v.faint(), "未安装 / 不在 PATH"),
                }
                v.y += 19.0;
            }
        }
    }
    if v.button("toolchain-refresh", "重新检测") {
        crate::envprobe::toolchain_cached(true);
    }
    v.y += 4.0;
    v.title(crate::i18n::t("内置浏览器权限"));
    v.kv(crate::i18n::t("读取页面"), "已接（browser_read：抓 HTML 折正文）");
    v.kv(crate::i18n::t("交互操作"), "已接（browser_navigate / browser_eval，headless Edge）");
    let url = v.input("browser-url", "页面链接：https://…");
    if v.button("browser-open-page", "用 headless 浏览器打开") {
        let url = url.trim().to_string();
        let shared = shared.cloned();
        std::thread::spawn(move || {
            let text = match crate::browser_cdp::navigate(&url) {
                Ok(text) => text,
                Err(error) => crate::itext!("打开失败：{error}", error = error),
            };
            if let Some(shared) = shared {
                if let Ok(mut guard) = shared.lock() {
                    guard.control.notify(text);
                }
            }
        });
    }
    let js = v.input("browser-js", "JavaScript：比如 document.title");
    if v.button("browser-eval", "在这个页面上执行") {
        let js = js.trim().to_string();
        let shared = shared.cloned();
        std::thread::spawn(move || {
            let text = match crate::browser_cdp::evaluate(&js) {
                Ok(text) => text,
                Err(error) => crate::itext!("执行失败：{error}", error = error),
            };
            if let Some(shared) = shared {
                if let Ok(mut guard) = shared.lock() {
                    guard.control.notify(text);
                }
            }
        });
    }
    if v.button("browser-close", "关掉浏览器") {
        crate::browser_cdp::shutdown();
    }
    v.gap(crate::i18n::t("读取是 reqwest 抓页面折文本（browser_read）；交互是真的 CDP：壳查本机 Edge/Chrome，headless 起来后用 WebSocket 说 DevTools 协议，browser_navigate 打开页面、browser_eval 执行 JS（点击、填表、读 DOM 都靠它）。浏览器进程第一次用到才启动，关标签/退出一起收。"));
}

/// Extensions：内核加载扩展的两个目录（真实内容）+ 扩展 UI 请求的处理方式。
fn section_extensions(v: &mut Cursor, cwd: &std::path::Path, session_dir: &std::path::Path) {
    v.title(crate::i18n::t("扩展目录"));
    let roots = crate::envprobe::extension_dirs(cwd);
    if roots.is_empty() {
        v.para(crate::i18n::t("~/.rpi/agent/extensions 与 <项目>/.rpi/extensions 都不存在。"), 11.5, v.faint());
    } else {
        for root in &roots {
            let scope = if root.scope == "project" { "项目" } else { "全局" };
            text_b(v.painter, v.content.left(), v.y, 11.5, v.ink(), &root.path.display().to_string());
            text(v.painter, v.content.right() - 26.0, v.y + 1.0, 10.0, v.faint(), scope);
            v.y += 17.0;
            if root.entries.is_empty() {
                v.para(crate::i18n::t("（空目录）"), 10.5, v.faint());
            } else {
                let line = root.entries.join(" · ");
                v.para(&line, 10.5, v.faint());
            }
            v.y += 3.0;
        }
    }
    v.y += 4.0;
    v.title(crate::i18n::t("扩展 UI 请求"));
    v.kv("notify", "进通知中心 + 状态行（已接）");
    v.kv(crate::i18n::t("其它 method"), "状态行写名字（不假装执行）");
    v.y += 4.0;
    v.title(crate::i18n::t("MCP server（壳侧宿主）"));
    v.kv(crate::i18n::t("配置"), &crate::mcp::config_path(session_dir).display().to_string());
    let servers = crate::mcp::load_config(session_dir);
    if servers.is_empty() {
        v.para(
            crate::i18n::t("还没有配置。在 mcp.json 里写：{\"servers\":{\"fs\":{\"command\":\"npx\",\"args\":[\"-y\",\"@mcp/server-fs\"]}}}，然后回来点「连接并列出工具」。"),
            10.5,
            v.faint(),
        );
    } else {
        for server in &servers {
            let line = if server.args.is_empty() {
                server.command.clone()
            } else {
                format!("{} {}", server.command, server.args.join(" "))
            };
            text_b(v.painter, v.content.left(), v.y, 11.0, v.ink(), &server.name);
            text(v.painter, v.content.left() + 90.0, v.y, 10.5, v.faint(), &line);
            v.y += 16.0;
        }
    }
    if v.button("mcp-tools", "连接并列出工具") {
        crate::mcp::refresh_tools_async(session_dir.to_path_buf());
    }
    match crate::mcp::cached_tools() {
        Some(text) => {
            for line in text.lines().take(14) {
                v.para(line, 10.0, v.muted());
            }
        }
        None if !servers.is_empty() => v.para(crate::i18n::t("点上面的按钮连一次（每个 server 起一个进程，几百毫秒）"), 10.0, v.faint()),
        None => {}
    }
    v.y += 2.0;
    v.gap(crate::i18n::t("扩展发 extension_ui_request 时，method=notify 的 message 原样折成一条通知（与 Web 的 remote/session.rs 同语义）；其它 method 只在状态行记一行，不画假弹窗。扩展的加载 / 卸载归内核，壳不碰。"));
}

struct Group {
    title: &'static str,
    items: &'static [(&'static str, &'static str)],
}

const HELP_GROUPS: &[Group] = &[
    Group {
        title: "对话与会话",
        items: &[
            ("Agent 对话", "描述目标，Pi 会读文件、跑命令并逐步完成；支持 @ 引用文件与拖拽附件。"),
            ("会话标签", "顶部标签可同时打开多个会话（每个独立运行、独立草稿）。"),
            ("分支 / Fork", "从任意一条消息开新分支或克隆整段会话，原会话不受影响。"),
            ("Plan 模式", "只读分析先给计划，确认后再改；工具条第 2 颗按钮。"),
            ("消息队列", "运行中 Enter 打断并发送，Alt+Enter 入队稍后执行。"),
        ],
    },
    Group {
        title: "右侧面板",
        items: &[
            ("Files", "项目文件树，带 Git 改动标记；点文件浮层查看内容。"),
            ("Git", "工作区 / 暂存区改动与 diff，可行级暂存与提交。"),
            ("Browser", "内置浏览器：Agent 可打开页面（原生壳只有外链，没有内嵌 webview）。"),
            ("Processes / Terminal", "受管进程与终端；原生侧跑一行命令，无 PTY。"),
            ("Agents / Fleet", "子代理与多代理并行视图（原生侧有 fleet 面板）。"),
            ("Orchestrator", "拆任务给多个代理并行推进。"),
        ],
    },
    Group {
        title: "左栏与底部",
        items: &[
            ("Plugins", "插件面板：查看扩展与内核包命令（本机只读）。"),
            ("Agents", "子代理面板：每个子任务的输入、工具调用与产出。"),
            ("Skills / MCP", "技能库（已接：扫四个技能目录，只读）；MCP 服务（内核无对应命令，未接）。"),
            ("底部四颗", "插件 / Agents / 设置 / 帮助；设置菜单共 11 项，逐项写着接没接。"),
        ],
    },
    Group {
        title: "设置项",
        items: &[
            ("Models", "选模型、看思考强度支持情况（已接内核）。"),
            ("Auto / Aux / Provider", "Auto 路由（壳侧规则，发送前切模型）；Aux 辅助模型（标题生成）；Provider（读 models.json 真实 provider 表）。"),
            ("Dev / Extensions / Skills", "工具链探测（已接）；内置浏览器权限（无宿主，未接）；扩展目录与 UI 请求（已接）；技能库（已接，只读）。"),
            ("状态栏", "引擎状态、模型、权限档、思考强度、Token / 费用 / 工具调用。"),
        ],
    },
];

fn section_help(v: &mut Cursor) {
    for group in HELP_GROUPS {
        v.title(group.title);
        for (name, desc) in group.items {
            text_b(v.painter, v.content.left(), v.y, 11.5, v.ink(), name);
            v.y += 16.0;
            v.para(desc, 11.0, v.faint());
        }
        v.y += 6.0;
    }
}

#[cfg(test)]
mod tests {
    use super::SECTIONS;

    #[test]
    fn 设置菜单是_web_的十一项且顺序一致() {
        let ids: Vec<&str> = SECTIONS.iter().map(|s| s.id).collect();
        assert_eq!(
            ids,
            vec![
                "general",
                "models",
                "auto",
                "aux",
                "scene",
                "provider",
                "plugins",
                "dev",
                "extensions",
                "skills",
                "help"
            ]
        );
    }

    #[test]
    fn 每项都有标签与说明() {
        for section in SECTIONS {
            assert!(!section.label.is_empty());
            assert!(!section.hint.is_empty());
        }
    }
}
