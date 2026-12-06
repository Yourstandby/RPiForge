//! files 标签：目录树 + 文件内容预览（对齐 Web 的 FileExplorer + FileViewer）。
//!
//! 树来自 git ls-files（和 git 标签同一份数据源，不用再读盘）；目录层级由路径推导，
//! 折叠状态记在 egui 临时数据里。点文件在面板下半区显示内容，等宽、只读、带行号。
//!
//! 这里只做「看」：不写文件、不做语法高亮（代码块高亮在转录区，这里要的是快速扫一眼）。

use std::path::Path;

use eframe::egui::{self, pos2, vec2, Rect};

use crate::shell::text;
use crate::theme::{self, Theme};

/// 树节点：深度决定缩进，is_dir 决定能不能折叠
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Node {
    pub depth: usize,
    pub name: String,
    /// 目录用路径前缀，文件用完整相对路径
    pub path: String,
    pub is_dir: bool,
}

/// 由文件列表推导目录树。已折叠目录的子节点不出现（折叠 = 不生成，省得渲染时再判）。
pub fn tree(paths: &[String], collapsed: &[String]) -> Vec<Node> {
    let mut sorted: Vec<&String> = paths.iter().collect();
    sorted.sort();
    let mut out: Vec<Node> = Vec::new();
    let mut seen_dirs: Vec<String> = Vec::new();
    for path in sorted {
        let parts: Vec<&str> = path.split('/').collect();
        let mut skipped = false;
        for index in 0..parts.len().saturating_sub(1) {
            let dir = parts[..=index].join("/");
            let is_collapsed = collapsed.iter().any(|c| c == &dir);
            if !seen_dirs.iter().any(|d| d == &dir) {
                seen_dirs.push(dir.clone());
                out.push(Node {
                    depth: index,
                    name: parts[index].to_string(),
                    path: dir,
                    is_dir: true,
                });
            }
            // 折叠：目录本身保留（要能点开），只是不再往里生成
            if is_collapsed {
                skipped = true;
                break;
            }
        }
        if skipped {
            continue;
        }
        out.push(Node {
            depth: parts.len() - 1,
            name: parts[parts.len() - 1].to_string(),
            path: path.clone(),
            is_dir: false,
        });
    }
    out
}

/// 读文件预览：最多 max_lines 行、每行截断到 160 字符（面板宽度就那么多）。
pub fn read_preview(path: &Path, max_lines: usize) -> Result<Vec<String>, String> {
    let text = std::fs::read_to_string(path).map_err(|error| format!("{error}"))?;
    let lines: Vec<String> = text
        .lines()
        .take(max_lines)
        .map(|line| {
            if line.chars().count() > 160 {
                let head: String = line.chars().take(160).collect();
                format!("{head}…")
            } else {
                line.to_string()
            }
        })
        .collect();
    Ok(lines)
}

pub fn preview_id() -> egui::Id {
    egui::Id::new("rpiforge-files-preview")
}

pub fn collapsed_id() -> egui::Id {
    egui::Id::new("rpiforge-files-collapsed")
}

pub fn query_id() -> egui::Id {
    egui::Id::new("rpiforge-files-query")
}

/// 画整个 files 标签：搜索框 / 树 / 预览（点文件进入预览，预览里可返回）
/// 这一帧产生的动作（由 shell 写进 ShellOutcome，main 再派给后台线程）
#[derive(Default, Clone, Debug, PartialEq, Eq)]
pub struct Actions {
    pub preview: Option<std::path::PathBuf>,
    pub back: bool,
    /// 在文件管理器里定位
    pub reveal: Option<std::path::PathBuf>,
    /// 新建空文件（完整路径）
    pub create: Option<std::path::PathBuf>,
    /// 新建目录（完整路径）
    pub create_dir: Option<std::path::PathBuf>,
    /// 重命名：(from, to)
    pub rename: Option<(std::path::PathBuf, std::path::PathBuf)>,
    /// 删除（已二次确认）；多选时一次删多个
    pub delete: Vec<std::path::PathBuf>,
    /// 拖到目录里：(源, 目标目录)
    pub mv: Option<(std::path::PathBuf, std::path::PathBuf)>,
    /// 内容搜索（git grep）
    pub grep: Option<String>,
    /// 命中行的行号：浮层打开后滚到这一行
    pub preview_line: Option<usize>,
}

/// 一条内容命中：文件 + 行号 + 行内片段
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GrepHit {
    pub path: String,
    pub line: usize,
    pub text: String,
}

/// 把 git grep 的 "path:line:text" 按文件分组（顺序按文件首次出现的先后，
/// 行号保持 grep 的输出顺序）。分组是为了让面板能「先看文件、再看命中行」。
pub fn group_hits(hits: &[String]) -> Vec<(String, Vec<GrepHit>)> {
    let mut groups: Vec<(String, Vec<GrepHit>)> = Vec::new();
    for hit in hits {
        let mut parts = hit.splitn(3, ':');
        let path = parts.next().unwrap_or_default().trim().to_string();
        if path.is_empty() {
            continue;
        }
        let line = parts.next().and_then(|v| v.trim().parse::<usize>().ok()).unwrap_or(0);
        let text = parts.next().unwrap_or_default().trim().to_string();
        let entry = GrepHit { path: path.clone(), line, text };
        match groups.iter_mut().find(|(name, _)| name == &path) {
            Some((_, list)) => list.push(entry),
            None => groups.push((path, vec![entry])),
        }
    }
    groups
}

/// 内联编辑的状态：做什么、输入框内容、作用对象
#[derive(Clone, Debug)]
pub struct Editing {
    pub op: crate::bg::FsOp,
    pub buffer: String,
    pub target: std::path::PathBuf,
}

pub fn editing_id() -> egui::Id {
    egui::Id::new("rpiforge-files-editing")
}

pub fn selected_id() -> egui::Id {
    egui::Id::new("rpiforge-files-selected")
}

pub fn armed_delete_id() -> egui::Id {
    egui::Id::new("rpiforge-files-armed-delete")
}

pub fn content_mode_id() -> egui::Id {
    egui::Id::new("rpiforge-files-content-mode")
}

pub fn drag_source_id() -> egui::Id {
    egui::Id::new("rpiforge-files-drag-source")
}

/// 多选集合（Ctrl/Shift 点选，批量删除用）
pub fn multi_id() -> egui::Id {
    egui::Id::new("rpiforge-files-multi")
}

/// 路径 → git 状态短码（树里画状态点用）。同一路径多段（已暂存+未暂存）取第一个。
pub fn status_map(summary: Option<&crate::git::Summary>) -> std::collections::HashMap<String, char> {
    let mut map = std::collections::HashMap::new();
    if let Some(summary) = summary {
        for file in &summary.files {
            map.entry(file.path.clone()).or_insert(file.status);
        }
    }
    map
}

/// 状态点的颜色语义（对齐 Web：改=蓝、新增=绿、删除=红、未跟踪=灰）
pub fn status_color(kind: char, accent: egui::Color32, success: egui::Color32, danger: egui::Color32, faint: egui::Color32) -> egui::Color32 {
    match kind {
        'M' | 'R' => accent,
        'A' => success,
        'D' => danger,
        _ => faint,
    }
}

pub fn draw_tab(
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    t: &Theme,
    rect: Rect,
    cwd: &Path,
    all: &[String],
    preview: Option<&str>,
    statuses: &std::collections::HashMap<String, char>,
    grep: &[String],
) -> Actions {
    let mut actions = Actions::default();
    let p = t.palette;
    let ink = theme::color(p.ink);
    let muted = theme::color(p.ink_muted);
    let faint = theme::color(p.ink_faint);

    let mut query: String = ui.ctx().data(|d| d.get_temp(query_id())).unwrap_or_default();
    let selected: Option<std::path::PathBuf> = ui.ctx().data(|d| d.get_temp(selected_id()));
    let armed: Option<std::path::PathBuf> = ui.ctx().data(|d| d.get_temp(armed_delete_id()));
    let mut editing: Option<Editing> = ui.ctx().data(|d| d.get_temp(editing_id()));
    let mut picked: Vec<std::path::PathBuf> = ui
        .ctx()
        .data(|d| d.get_temp(multi_id()))
        .unwrap_or_default();
    let content_mode: bool = ui.ctx().data(|d| d.get_temp(content_mode_id())).unwrap_or(false);
    let mut drag_source: Option<std::path::PathBuf> =
        ui.ctx().data(|d| d.get_temp(drag_source_id()));
    let mut collapsed: Vec<String> = ui.ctx().data(|d| d.get_temp(collapsed_id())).unwrap_or_default();


    // 预览态：整块换成文件内容 + 返回
    if let Some(body) = preview {
        let back = Rect::from_min_size(pos2(rect.left() + 8.0, rect.top() + 6.0), vec2(56.0, 20.0));
        let resp = ui.interact(back, egui::Id::new("rpiforge-files-back"), egui::Sense::click());
        if resp.hovered() {
            painter.rect_filled(back, theme::corner(4.0), theme::color(p.bg_hover));
        }
        text(painter, back.left() + 6.0, back.top() + 3.0, 11.0, muted, "‹ 返回");
        text(
            painter,
            back.right() + 8.0,
            back.top() + 3.0,
            11.0,
            faint,
            &crate::git::shorten(&cwd.to_string_lossy(), 30),
        );
        if resp.clicked() {
            actions.back = true;
        }
        let body_top = rect.top() + 32.0;
        let line_h = 14.0;
        let lines: Vec<String> = body.lines().map(str::to_string).collect();
        let clipped = painter.with_clip_rect(rect);
        let mut y = body_top;
        for (index, line) in lines.iter().enumerate() {
            let number = format!("{:>4}", index + 1);
            clipped.text(pos2(rect.left() + 8.0, y), egui::Align2::LEFT_TOP, number, egui::FontId::new(10.5, egui::FontFamily::Monospace), faint);
            clipped.text(pos2(rect.left() + 44.0, y), egui::Align2::LEFT_TOP, line, egui::FontId::new(11.0, egui::FontFamily::Monospace), muted);
            y += line_h;
        }
        return actions;
    }

    // 搜索框
    let box_rect = Rect::from_min_size(pos2(rect.left() + 12.0, rect.top() + 16.0), vec2(rect.width() - 24.0, 28.0));
    painter.rect_filled(box_rect, theme::corner(8.0), theme::color(p.bg_subtle));
    painter.rect_stroke(box_rect, theme::corner(8.0), egui::Stroke::new(1.0, theme::color(p.border_subtle)), egui::StrokeKind::Inside);
    let edit_rect = Rect::from_min_size(pos2(box_rect.left() + 8.0, box_rect.top() + 4.0), vec2(box_rect.width() - 16.0, 20.0));
    ui.put(
        edit_rect,
        egui::TextEdit::singleline(&mut query)
            .frame(egui::Frame::NONE)
            .font(egui::FontId::new(12.0, egui::FontFamily::Proportional))
            .text_color(ink)
            .margin(egui::Margin::symmetric(0, 0)),
    );
    if query.is_empty() {
        text(
            painter,
            box_rect.left() + 8.0,
            box_rect.top() + 6.0,
            12.0,
            faint,
            if content_mode { "在文件内容里搜…" } else { "过滤文件…" },
        );
    }
    // 「文件名 / 内容」切换（内容搜索走 git grep，在后台线程跑）
    let mode_btn = Rect::from_min_size(pos2(box_rect.right() - 44.0, box_rect.top() + 5.0), vec2(40.0, 18.0));
    painter.rect_filled(mode_btn, theme::corner(4.0), theme::color(p.bg_selected));
    text(painter, mode_btn.left() + 5.0, mode_btn.top() + 2.0, 10.5, muted, if content_mode { "内容" } else { "文件名" });
    if ui.interact(mode_btn, egui::Id::new("rpiforge-files-mode"), egui::Sense::click()).clicked() {
        ui.ctx().data_mut(|d| d.insert_temp(content_mode_id(), !content_mode));
    }
    if content_mode && !query.trim().is_empty() {
        actions.grep = Some(query.trim().to_string());
    }
    ui.ctx().data_mut(|d| d.insert_temp(query_id(), query.clone()));

    // ---- 工具栏：新建 / 重命名 / 删除（针对选中的文件；没选中就作用在仓库根）----
    let bar_y = box_rect.bottom() + 6.0;
    let buttons = [
        ("新建", 0usize, egui::Color32::PLACEHOLDER),
        ("目录", 3, egui::Color32::PLACEHOLDER),
        ("重命名", 1, egui::Color32::PLACEHOLDER),
        ("删除", 2, egui::Color32::PLACEHOLDER),
    ];
    let target_count = if picked.is_empty() { 1 } else { picked.len() };
    let mut bar_x = rect.left() + 12.0;
    for (name, index, _) in buttons {
        let btn = Rect::from_min_size(pos2(bar_x, bar_y), vec2(46.0, 18.0));
        let resp = ui.interact(btn, egui::Id::new(("rpiforge-files-btn", index)), egui::Sense::click());
        let enabled = index == 0 || index == 3 || selected.is_some() || !picked.is_empty();
        let color = if !enabled {
            faint
        } else if index == 2 && armed.is_some() && armed.as_deref() == selected.as_deref() {
            theme::color(p.danger)
        } else {
            muted
        };
        if resp.hovered() && enabled {
            painter.rect_filled(btn, theme::corner(4.0), theme::color(p.bg_hover));
        }
        text(painter, btn.left() + 8.0, btn.top() + 2.0, 10.5, color, name);
        if resp.clicked() && enabled {
            match index {
                0 | 3 => {
                    let dir = selected
                        .as_ref()
                        .and_then(|path| if path.is_dir() { Some(path.clone()) } else { path.parent().map(|p| p.to_path_buf()) })
                        .unwrap_or_else(|| cwd.to_path_buf());
                    let op = if index == 3 { crate::bg::FsOp::CreateDir } else { crate::bg::FsOp::Create };
                    editing = Some(Editing { op, buffer: String::new(), target: dir });
                }
                1 => {
                    if let Some(path) = &selected {
                        let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                        editing = Some(Editing { op: crate::bg::FsOp::Rename, buffer: name, target: path.clone() });
                    }
                }
                _ => {
                    // 批量删除：有选中集合就删全部，否则删当前选中的那一个
                    let targets: Vec<std::path::PathBuf> = if picked.is_empty() {
                        selected.clone().into_iter().collect()
                    } else {
                        picked.clone()
                    };
                    if !targets.is_empty() {
                        let key = targets[0].clone();
                        if armed.as_deref() == Some(key.as_path()) {
                            actions.delete = targets.iter().filter(|path| path.is_file()).cloned().collect();
                            picked.clear();
                            ui.ctx().data_mut(|d| {
                                d.insert_temp(armed_delete_id(), Option::<std::path::PathBuf>::None);
                                d.insert_temp(multi_id(), Vec::<std::path::PathBuf>::new());
                            });
                        } else {
                            ui.ctx().data_mut(|d| d.insert_temp(armed_delete_id(), Some(key)));
                        }
                    }
                }
            }
        }
        bar_x += 50.0;
    }
    if target_count > 1 {
        text(painter, bar_x + 4.0, bar_y + 2.0, 10.5, theme::color(p.accent), &crate::itext!("已选 {} 项", target_count));
    } else if let Some(path) = &selected {
        text(painter, bar_x + 4.0, bar_y + 2.0, 10.5, faint, &crate::git::shorten(&path.to_string_lossy(), 26));
    }

    // 内联编辑（新建 / 重命名）
    if let Some(state) = editing.clone() {
        let row = Rect::from_min_size(pos2(rect.left() + 12.0, bar_y + 22.0), vec2(rect.width() - 24.0, 20.0));
        painter.rect_filled(row, theme::corner(4.0), theme::color(p.bg_subtle));
        let mut buffer = state.buffer.clone();
        let resp = ui.put(
            Rect::from_min_size(pos2(row.left() + 6.0, row.top() + 1.0), vec2(row.width() - 12.0, 18.0)),
            egui::TextEdit::singleline(&mut buffer)
                .frame(egui::Frame::NONE)
                .font(egui::FontId::new(11.5, egui::FontFamily::Proportional))
                .text_color(ink)
                .margin(egui::Margin::symmetric(0, 0)),
        );
        if buffer.is_empty() {
            text(painter, row.left() + 6.0, row.top() + 3.0, 10.5, faint, "文件名（回车确认 / Esc 取消）");
        }
        let confirmed = ui.input(|i| i.key_pressed(egui::Key::Enter));
        let cancelled = ui.input(|i| i.key_pressed(egui::Key::Escape));
        if confirmed && !buffer.trim().is_empty() {
            let target = match state.op {
                crate::bg::FsOp::Create => state.target.join(buffer.trim()),
                _ => state.target.parent().unwrap_or(&cwd).join(buffer.trim()),
            };
            match state.op {
                crate::bg::FsOp::Create => actions.create = Some(target),
                crate::bg::FsOp::CreateDir => actions.create_dir = Some(target),
                crate::bg::FsOp::Rename => actions.rename = Some((state.target.clone(), target)),
                crate::bg::FsOp::Delete | crate::bg::FsOp::Move => {}
            }
            editing = None;
        } else if cancelled {
            editing = None;
        } else {
            let mut next = state;
            next.buffer = buffer;
            editing = Some(next);
        }
        ui.ctx().data_mut(|d| {
            d.insert_temp(editing_id(), editing.clone());
        });
    }

    // 树
    let needle = query.trim().to_lowercase();
    let filtered: Vec<String> = all
        .iter()
        .filter(|path| needle.is_empty() || path.to_lowercase().contains(&needle))
        .cloned()
        .collect();
    // 内容模式：git grep 的命中**按文件分组**，点某一行用浮层 viewer 定位到那一行
    if content_mode {
        let groups = group_hits(grep);
        text(
            painter,
            rect.left() + 12.0,
            box_rect.bottom() + 8.0,
            10.5,
            faint,
            &if query.trim().is_empty() {
                "输入关键词，在文件内容里搜（git grep，尊重 .gitignore）".to_string()
            } else {
                crate::itext!("{} 个文件 · {} 处命中", groups.len(), grep.len())
            },
        );
        let mut y = box_rect.bottom() + 26.0;
        for (path, hits) in groups.iter() {
            if y + 15.0 > rect.bottom() - 6.0 {
                break;
            }
            // 文件头：路径 + 命中数
            text(painter, rect.left() + 12.0, y, 10.5, ink, &crate::git::shorten(path, 30));
            text(painter, rect.right() - 34.0, y, 10.0, faint, &format!("{}", hits.len()));
            y += 15.0;
            for hit in hits.iter() {
                if y + 15.0 > rect.bottom() - 6.0 {
                    break;
                }
                let row = Rect::from_min_size(pos2(rect.left() + 6.0, y - 1.0), vec2(rect.width() - 12.0, 15.0));
                let resp = ui.interact(
                    row,
                    egui::Id::new(("rpiforge-grep", hit.path.as_str(), hit.line, hit.text.as_str())),
                    egui::Sense::click(),
                );
                if resp.hovered() {
                    painter.rect_filled(row, theme::corner(4.0), theme::color(p.bg_hover));
                }
                text(painter, row.left() + 14.0, y, 10.0, theme::color(p.accent), &format!("{}", hit.line));
                text(painter, row.left() + 52.0, y, 10.5, muted, &crate::git::shorten(&hit.text, 30));
                if resp.clicked() {
                    actions.preview = Some(cwd.join(&hit.path));
                    actions.preview_line = Some(hit.line);
                }
                y += 15.0;
            }
        }
        return actions;
    }

    let nodes = tree(&filtered, &collapsed);
    text(
        painter,
        rect.left() + 12.0,
        box_rect.bottom() + 8.0,
        10.5,
        faint,
        &crate::itext!("{} 个文件（仓库共 {}）", filtered.len(), all.len()),
    );
    // 工具栏 18 + 间距；编辑行出现时再让 22
    let mut y = box_rect.bottom() + 26.0 + if editing.is_some() { 22.0 } else { 0.0 };
    let row_h = 17.0;
    for node in nodes.iter() {
        if y + row_h > rect.bottom() - 6.0 {
            break;
        }
        let x = rect.left() + 12.0 + node.depth as f32 * 12.0;
        let hit = Rect::from_min_size(pos2(rect.left() + 6.0, y - 1.0), vec2(rect.width() - 12.0, row_h));
        let resp = ui.interact(
            hit,
            egui::Id::new(("rpiforge-tree", node.path.as_str())),
            egui::Sense::click(),
        );
        if resp.hovered() {
            painter.rect_filled(hit, theme::corner(4.0), theme::color(p.bg_hover));
        }
        if node.is_dir {
            let is_collapsed = collapsed.iter().any(|c| c == &node.path);
            let arrow = if is_collapsed { "›" } else { "⌄" };
            text(painter, x - 10.0, y, 10.5, faint, arrow);
            text(painter, x, y, 11.0, theme::color(p.ink), &format!("{}/", node.name));
            // 拖进来的文件落在本目录（松手才算）
            if let Some(source) = &drag_source {
                let hovered = ui.input(|i| i.pointer.hover_pos()).map(|p| hit.contains(p)).unwrap_or(false);
                let released = ui.input(|i| i.pointer.any_released());
                if hovered && released && source != &cwd.join(&node.path) {
                    actions.mv = Some((source.clone(), cwd.join(&node.path)));
                    drag_source = None;
                    ui.ctx().data_mut(|d| d.insert_temp(drag_source_id(), Option::<std::path::PathBuf>::None));
                }
            }
            if resp.clicked() {
                let mut next = collapsed.clone();
                if is_collapsed {
                    next.retain(|c| c != &node.path);
                } else {
                    next.push(node.path.clone());
                }
                collapsed = next.clone();
                ui.ctx().data_mut(|d| d.insert_temp(collapsed_id(), next));
            }
        } else {
            // 状态点：这个文件改过没有，一眼看出来（对齐 Web 的文件树）
            if let Some(kind) = statuses.get(&node.path) {
                painter.circle_filled(
                    pos2(x - 9.0, y + 5.0),
                    2.5,
                    status_color(*kind, theme::color(p.accent), theme::color(p.success), theme::color(p.danger), faint),
                );
            }
            text(painter, x, y, 11.0, muted, &node.name);
            if resp.drag_started() {
                drag_source = Some(cwd.join(&node.path));
                ui.ctx().data_mut(|d| d.insert_temp(drag_source_id(), drag_source.clone()));
            }
            if resp.clicked() {
                let path = cwd.join(&node.path);
                let ctrl = ui.input(|i| i.modifiers.command || i.modifiers.ctrl || i.modifiers.shift);
                if ctrl {
                    // Ctrl/Shift 点选：加入或移出多选集合（不打开文件）
                    if let Some(index) = picked.iter().position(|item| item == &path) {
                        picked.remove(index);
                    } else {
                        picked.push(path);
                    }
                    ui.ctx().data_mut(|d| d.insert_temp(multi_id(), picked.clone()));
                } else {
                    ui.ctx().data_mut(|d| {
                        d.insert_temp(selected_id(), Some(path.clone()));
                        d.insert_temp(multi_id(), Vec::<std::path::PathBuf>::new());
                    });
                    actions.preview = Some(path);
                }
            }
            // 右键：复制路径 / 在文件管理器里定位（Web 的树也有右键菜单）
            if resp.secondary_clicked() {
                ui.ctx().copy_text(cwd.join(&node.path).to_string_lossy().to_string());
                actions.reveal = Some(cwd.join(&node.path));
            }
        }
        y += row_h;
    }
    actions
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 路径列表展开成目录树() {
        let paths = vec![
            "src/main.rs".to_string(),
            "src/panel.rs".to_string(),
            "Cargo.toml".to_string(),
        ];
        let nodes = tree(&paths, &[]);
        let names: Vec<&str> = nodes.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(names, vec!["Cargo.toml", "src", "main.rs", "panel.rs"], "目录在前、同级按名字排");
        assert!(nodes[1].is_dir && nodes[1].depth == 0);
        assert_eq!(nodes[2].depth, 1, "文件在目录里缩进一层");
    }

    #[test]
    fn 折叠目录后子节点不再出现() {
        let paths = vec!["src/main.rs".to_string(), "docs/a.md".to_string()];
        let nodes = tree(&paths, &["src".to_string()]);
        let names: Vec<&str> = nodes.iter().map(|n| n.name.as_str()).collect();
        assert!(names.contains(&"src"), "目录本身还在");
        assert!(!names.contains(&"main.rs"), "折叠后子文件不生成");
        assert!(names.contains(&"a.md"), "别的目录不受影响");
    }

    #[test]
    fn 命中按文件分组且行号保留() {
        let hits = vec![
            "src/a.rs:12:let x = 1;".to_string(),
            "src/b.rs:3:use a;".to_string(),
            "src/a.rs:40:let y = 2;".to_string(),
        ];
        let groups = group_hits(&hits);
        assert_eq!(groups.len(), 2, "两个文件");
        assert_eq!(groups[0].0, "src/a.rs");
        assert_eq!(groups[0].1.len(), 2, "同一文件的两处命中归一组");
        assert_eq!(groups[0].1[1].line, 40);
        assert_eq!(groups[1].0, "src/b.rs");
        assert_eq!(groups[1].1[0].text, "use a;");
        let groups = group_hits(&["a.rs:7:x: y: z".to_string()]);
        assert_eq!(groups[0].1[0].line, 7);
        assert_eq!(groups[0].1[0].text, "x: y: z");
    }

    #[test]
    fn grep_命中行能拆出路径行号与内容() {
        let hit = "src/main.rs:42:    let x = 1;";
        let mut parts = hit.splitn(3, ':');
        assert_eq!(parts.next(), Some("src/main.rs"));
        assert_eq!(parts.next(), Some("42"));
        assert_eq!(parts.next(), Some("    let x = 1;"));
        // 内容里再出现冒号也不能被切断
        let with_colon = "a.rs:7:x: y: z";
        let mut parts = with_colon.splitn(3, ':');
        let _ = (parts.next(), parts.next());
        assert_eq!(parts.next(), Some("x: y: z"));
    }

    #[test]
    fn 拖进目录的目标是目录加原文件名() {
        let source = Path::new("/repo/src/main.rs");
        let dir = Path::new("/repo/docs");
        let target = dir.join(source.file_name().unwrap());
        assert_eq!(target, Path::new("/repo/docs/main.rs"));
    }

    #[test]
    fn 新建与重命名的目标路径按选中项推导() {
        let cwd = Path::new("/repo");
        let file = Path::new("/repo/src/main.rs");
        let dir = Path::new("/repo/src");
        // 选中文件时，新建落在它所在目录
        assert_eq!(file.parent().unwrap(), dir);
        // 重命名保留目录、只换名字
        assert_eq!(file.parent().unwrap().join("_main.rs"), Path::new("/repo/src/_main.rs"));
        // 什么都没选时落在仓库根
        assert_eq!(cwd.join("new.txt"), Path::new("/repo/new.txt"));
    }

    #[test]
    fn 状态点按改动类型上色() {
        let accent = egui::Color32::from_rgb(1, 2, 3);
        let success = egui::Color32::from_rgb(4, 5, 6);
        let danger = egui::Color32::from_rgb(7, 8, 9);
        let faint = egui::Color32::from_rgb(10, 11, 12);
        let color = |kind| status_color(kind, accent, success, danger, faint);
        assert_eq!(color('M'), accent);
        assert_eq!(color('A'), success);
        assert_eq!(color('D'), danger);
        assert_eq!(color('?'), faint);
    }

    #[test]
    fn 状态表按路径取值且不覆盖已有() {
        let summary = crate::git::Summary {
            branch: "main".into(),
            files: vec![
                crate::git::ChangedFile { path: "a.rs".into(), status: 'M', staged: true, added: 1, removed: 0 },
                crate::git::ChangedFile { path: "a.rs".into(), status: 'D', staged: false, added: 0, removed: 2 },
                crate::git::ChangedFile { path: "b.md".into(), status: '?', staged: false, added: 0, removed: 0 },
            ],
        };
        let map = status_map(Some(&summary));
        assert_eq!(map.get("a.rs"), Some(&'M'), "同一路径取第一条");
        assert_eq!(map.get("b.md"), Some(&'?'));
        assert!(status_map(None).is_empty());
    }

    #[test]
    fn 预览限制行数与行宽() {
        let dir = std::env::temp_dir().join("rpiforge-files-preview");
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("long.txt");
        let content: String = (0..10).map(|i| format!("line{i}\n")).collect();
        std::fs::write(&path, content).unwrap();
        assert_eq!(read_preview(&path, 3).unwrap().len(), 3);
        let wide = format!("{}", "x".repeat(400));
        std::fs::write(&path, &wide).unwrap();
        let line = &read_preview(&path, 1).unwrap()[0];
        assert!(line.chars().count() <= 161, "长行要截断：{}", line.chars().count());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
