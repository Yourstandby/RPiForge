//! 右栏 Git 面板的后端：跑 git、解析 status/numstat，界面只吃这几个字段。
//!
//! 为什么放壳里而不是内核里：内核没有 git 概念（SUPPORTED_COMMANDS 里没有 diff），
//! Web 侧的 Git 面板也是壳自己跑 git。壳只做「取数 + 展示」，不实现 git 语义。
//!
//! 性能：每次读盘都要 fork git（Windows 上 ~30ms），所以由界面按帧数节流，
//! 面板只在 live 模式且右栏可见时才刷新。

use std::path::Path;
use std::process::Command;

/// 面板最多列多少个改动文件（再多也没人看，且会拖慢绘制）
pub const MAX_FILES: usize = 40;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangedFile {
    pub path: String,
    /// git status 的短码（M / A / D / ?? …）
    pub status: char,
    /// 是否在暂存区（porcelain 的第一列 X）；未暂存看第二列 Y
    pub staged: bool,
    pub added: i64,
    pub removed: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Summary {
    pub branch: String,
    pub files: Vec<ChangedFile>,
}

fn run_git(cwd: &Path, args: &[&str]) -> Option<String> {
    let output = Command::new("git").arg("-C").arg(cwd).args(args).output().ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).to_string())
}

/// 读一次面板数据。不是 git 仓库 / 没装 git 都只是 None（面板回落到「暂无项目」）。
pub fn summary(cwd: &Path) -> Option<Summary> {
    let branch = run_git(cwd, &["rev-parse", "--abbrev-ref", "HEAD"])
        .map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty())
        .unwrap_or_else(|| "（无分支）".to_string());
    let status = run_git(cwd, &["status", "--porcelain=v1"])?;
    let numstat = run_git(cwd, &["diff", "--numstat"]).unwrap_or_default();
    let mut files = merge(parse_status(&status), parse_numstat(&numstat));
    files.truncate(MAX_FILES);
    Some(Summary { branch, files })
}

/// porcelain v1：两列状态码 + 空格 + 路径。重命名形如 "R  old -> new"，取新路径。
pub fn parse_status(text: &str) -> Vec<(char, bool, String)> {
    let mut out = Vec::new();
    for line in text.lines() {
        let bytes = line.as_bytes();
        if bytes.len() < 4 {
            continue;
        }
        // porcelain v1 两列：X=暂存区状态、Y=工作区状态
        let x = bytes[0] as char;
        let y = bytes[1] as char;
        let staged = x != ' ' && x != '?';
        let code = if staged { x } else { y };
        let raw = line[3..].trim();
        let path = raw.rsplit(" -> ").next().unwrap_or(raw).to_string();
        if !path.is_empty() {
            out.push((code, staged, path));
        }
    }
    out
}

/// numstat：三列 tab 分隔（增、删、路径）；二进制文件是 "-" 两列，按 0 记。
pub fn parse_numstat(text: &str) -> Vec<(String, i64, i64)> {
    let mut out = Vec::new();
    for line in text.lines() {
        let mut parts = line.splitn(3, '\t');
        let (Some(added), Some(removed), Some(path)) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        let path = path.rsplit(" -> ").next().unwrap_or(path).to_string();
        out.push((path, added.parse().unwrap_or(0), removed.parse().unwrap_or(0)));
    }
    out
}

/// status 与 numstat 按路径合并：numstat 给增删行数，status 给短码。
pub fn merge(status: Vec<(char, bool, String)>, numstat: Vec<(String, i64, i64)>) -> Vec<ChangedFile> {
    let mut files: Vec<ChangedFile> = status
        .into_iter()
        .map(|(code, staged, path)| {
            let (added, removed) = numstat
                .iter()
                .find(|(other, _, _)| other == &path)
                .map(|(_, added, removed)| (*added, *removed))
                .unwrap_or((0, 0));
            ChangedFile { path, status: code, staged, added, removed }
        })
        .collect();
    // status 里没有、numstat 里有的改动也要补进来，否则会漏
    for (path, added, removed) in numstat {
        if !files.iter().any(|file| file.path == path) {
            files.push(ChangedFile { path, status: 'M', staged: false, added, removed });
        }
    }
    // 已暂存的排在前面（暂存区是用户下一步要提交的东西）
    files.sort_by(|a, b| b.staged.cmp(&a.staged).then_with(|| a.path.cmp(&b.path)));
    files
}

/// 仓库文件列表（@ 引用补全用）：git ls-files，取不到就空。
/// 只取前 4000 个，避免在超大仓库里把内存吃光。
pub fn list_files(cwd: &Path) -> Vec<String> {
    let Some(text) = run_git(cwd, &["ls-files"]) else {
        return Vec::new();
    };
    text.lines().take(4000).map(|line| line.trim().to_string()).filter(|line| !line.is_empty()).collect()
}

/// 一条 diff 行：'+' 新增 / '-' 删除 / ' ' 上下文 / '@' hunk 头
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffLine {
    pub kind: char,
    pub text: String,
}

/// 面板最多显示多少行 diff（再多没人看，还会拖慢绘制）
pub const MAX_DIFF_LINES: usize = 400;

/// 跑 git diff 并解析。只看相对 HEAD 的改动（含暂存）：够回答「我改了什么」。
/// 看哪一侧的 diff：工作区（默认）或暂存区（--cached）
pub fn diff(cwd: &Path, path: &str, staged: bool) -> Vec<DiffLine> {
    let text = if staged {
        // 暂存区：已暂存的内容 vs HEAD
        run_git(cwd, &["diff", "--no-color", "-U3", "--cached", "--", path]).unwrap_or_default()
    } else {
        run_git(cwd, &["diff", "--no-color", "-U3", "HEAD", "--", path])
            .or_else(|| run_git(cwd, &["diff", "--no-color", "-U3", "--", path]))
            .unwrap_or_default()
    };
    let mut lines = parse_diff(&text);
    lines.truncate(MAX_DIFF_LINES);
    lines
}

/// 解析 unified diff：丢掉文件头（diff --git / index / --- / +++），保留 hunk 与正文。
pub fn parse_diff(text: &str) -> Vec<DiffLine> {
    let mut out = Vec::new();
    for line in text.lines() {
        if line.starts_with("diff --git") || line.starts_with("index ") {
            continue;
        }
        if line.starts_with("--- ") || line.starts_with("+++ ") {
            continue;
        }
        let kind = match line.chars().next() {
            Some('+') => '+',
            Some('-') => '-',
            Some('@') => '@',
            _ => ' ',
        };
        let body = if kind == '@' {
            line.to_string()
        } else if line.is_empty() {
            String::new()
        } else {
            line.chars().skip(1).collect()
        };
        out.push(DiffLine { kind, text: body });
    }
    out
}

/// 右栏面板：分支 + 改动清单（状态码 / 路径 / 增删行数）。
/// 这是原生侧自己的排版（Web 的 Git 面板 DOM 还没抓），所以只用令牌与 11px 文本，
/// 不引新的视觉语言。行数超出一屏就截断——面板不做滚动，别装作能滚。
/// 面板这一帧要做的写操作（由 shell 写进后台队列，UI 线程不执行 git）
#[derive(Default, Clone, Debug, PartialEq, Eq)]
pub struct Actions {
    pub stage: Option<String>,
    pub unstage: Option<String>,
    pub commit: Option<String>,
    /// 丢弃工作区改动（git restore -- <path>）
    pub discard: Option<String>,
    /// 切分支（git checkout <name>）
    pub checkout: Option<String>,
    /// 在浮层里打开选中文件
    pub open: Option<std::path::PathBuf>,
    /// 暂存单个 hunk（组装好的补丁，交给 git apply --cached）
    pub stage_hunk: Option<String>,
    /// 行级暂存的补丁
    pub stage_lines: Option<String>,
    /// 行级**取消**暂存（同一条补丁反向 apply）
    pub unstage_lines: Option<String>,
    /// push / pull
    pub git_op: Option<String>,
}

/// 行级暂存：只把 selected（全局行下标）里选中的 +/- 行加进暂存区，
/// 上下文行保留、未选中的增删行丢掉，并按实际内容重算 @@ 的两个计数。
pub fn patch_selected_lines(path: &str, lines: &[DiffLine], selected: &[usize]) -> Option<String> {
    if selected.is_empty() {
        return None;
    }
    let mut body = String::new();
    let mut index = 0;
    let mut any = false;
    while index < lines.len() {
        if lines[index].kind != '@' {
            index += 1;
            continue;
        }
        let header = lines[index].text.clone();
        let mut hunk: Vec<(usize, char, String)> = Vec::new();
        let mut cursor = index + 1;
        while cursor < lines.len() && lines[cursor].kind != '@' {
            hunk.push((cursor, lines[cursor].kind, lines[cursor].text.clone()));
            cursor += 1;
        }
        let keep: Vec<(usize, char, String)> = hunk
            .iter()
            .filter(|(line_index, kind, _)| *kind == ' ' || selected.contains(line_index))
            .cloned()
            .collect();
        if keep.iter().any(|(line_index, _, _)| selected.contains(line_index)) {
            any = true;
            // 从原头里取两个起始行号，重算计数
            let (old_start, new_start) = parse_hunk_starts(&header);
            let old_count = keep.iter().filter(|(_, kind, _)| *kind != '+').count();
            let new_count = keep.iter().filter(|(_, kind, _)| *kind != '-').count();
            body.push_str(&format!(
                "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -{old_start},{old_count} +{new_start},{new_count} @@\n"
            ));
            for (_, kind, text) in &keep {
                let prefix = match kind {
                    '+' => "+",
                    '-' => "-",
                    _ => " ",
                };
                body.push_str(prefix);
                body.push_str(text);
                body.push('\n');
            }
        }
        index = cursor;
    }
    if any { Some(body) } else { None }
}

/// 从 "@@ -12,5 +12,7 @@ ..." 里取 (old_start, new_start)
fn parse_hunk_starts(header: &str) -> (u32, u32) {
    let mut old_start = 1;
    let mut new_start = 1;
    for token in header.split(' ') {
        if let Some(rest) = token.strip_prefix('-') {
            old_start = rest.split(',').next().and_then(|v| v.parse().ok()).unwrap_or(1);
        } else if let Some(rest) = token.strip_prefix('+') {
            new_start = rest.split(',').next().and_then(|v| v.parse().ok()).unwrap_or(1);
        }
    }
    (old_start, new_start)
}

/// 从第 start 行（必须是 hunk 头 '@@'）开始，组装一个只含该 hunk 的补丁。
/// 交给 git apply --cached 时必须有 diff --git / --- / +++ 三行头。
pub fn hunk_patch(path: &str, lines: &[DiffLine], start: usize) -> Option<String> {
    let header = lines.get(start)?;
    if header.kind != '@' {
        return None;
    }
    let mut out = String::new();
    out.push_str(&format!("diff --git a/{path} b/{path}\n"));
    out.push_str(&format!("--- a/{path}\n"));
    out.push_str(&format!("+++ b/{path}\n"));
    out.push_str(&format!("{}\n", header.text));
    for line in lines.iter().skip(start + 1) {
        if line.kind == '@' {
            break;
        }
        let prefix = match line.kind {
            '+' => "+",
            '-' => "-",
            _ => " ",
        };
        out.push_str(prefix);
        out.push_str(&line.text);
        out.push('\n');
    }
    Some(out)
}

pub fn draw_panel(
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    t: &crate::theme::Theme,
    rect: egui::Rect,
    cwd: &Path,
    summary: &Summary,
    log: &[String],
    branches: &[String],
) -> Actions {
    let mut actions = Actions::default();
    // 行级暂存的选择（路径 + 选中的行下标），路径一变就清空
    let sel_key = egui::Id::new("rpiforge-git-line-sel");
    let mut selection: (String, Vec<usize>) = ui
        .ctx()
        .data(|d| d.get_temp(sel_key))
        .unwrap_or((String::new(), Vec::new()));
    use crate::shell::text;
    use crate::theme;

    let p = t.palette;
    let faint = theme::color(p.ink_faint);
    let muted = theme::color(p.ink_muted);
    let ink = theme::color(p.ink);
    let accent = theme::color(p.accent);
    let danger = theme::color(p.danger);

    text(painter, rect.left() + 12.0, rect.top() + 10.0, 11.0, faint, &crate::itext!("分支 {}", summary.branch));

    // 分支下拉：点分支名展开，选一个就切换（写操作走后台）
    let branch_btn = egui::Rect::from_min_size(egui::pos2(rect.left() + 84.0, rect.top() + 7.0), egui::vec2(14.0, 14.0));
    text(painter, branch_btn.left() + 3.0, branch_btn.top(), 10.0, faint, "▾");
    let drop_key = egui::Id::new("rpiforge-git-branches-open");
    let open: bool = ui.ctx().data(|d| d.get_temp(drop_key)).unwrap_or(false);
    if ui.interact(branch_btn, egui::Id::new("rpiforge-git-branch-btn"), egui::Sense::click()).clicked() {
        ui.ctx().data_mut(|d| d.insert_temp(drop_key, !open));
    }
    let open: bool = ui.ctx().data(|d| d.get_temp(drop_key)).unwrap_or(false);
    if open && !branches.is_empty() {
        let list = egui::Rect::from_min_size(
            egui::pos2(rect.left() + 10.0, rect.top() + 26.0),
            egui::vec2(200.0, (branches.len().min(10) as f32) * 18.0 + 8.0),
        );
        painter.rect_filled(list, theme::corner(8.0), theme::color(p.bg_elevated));
        painter.rect_stroke(list, theme::corner(8.0), egui::Stroke::new(1.0, theme::color(p.border)), egui::StrokeKind::Inside);
        let mut y = list.top() + 4.0;
        for name in branches.iter().take(10) {
            let row = egui::Rect::from_min_size(egui::pos2(list.left() + 4.0, y), egui::vec2(list.width() - 8.0, 18.0));
            let is_head = name.ends_with('*');
            let clean = name.trim_end_matches('*');
            let resp = ui.interact(row, egui::Id::new(("rpiforge-git-branch", clean)), egui::Sense::click());
            if resp.hovered() {
                painter.rect_filled(row, theme::corner(4.0), theme::color(p.bg_hover));
            }
            text(painter, row.left() + 6.0, y + 3.0, 11.0, if is_head { theme::color(p.accent) } else { muted }, name);
            if resp.clicked() && !is_head {
                // 有未提交改动时，切分支会把改动带过去（或失败）：第一次点上膛、第二次才切
                let dirty = !summary.files.is_empty();
                let armed_key = egui::Id::new("rpiforge-git-branch-armed");
                let armed_branch: Option<String> = ui.ctx().data(|d| d.get_temp(armed_key));
                if dirty && armed_branch.as_deref() != Some(clean) {
                    ui.ctx().data_mut(|d| d.insert_temp(armed_key, Some(clean.to_string())));
                    text(painter, row.right() - 60.0, y + 3.0, 10.0, theme::color(p.danger), "有改动，再点确认");
                } else {
                    actions.checkout = Some(clean.to_string());
                    ui.ctx().data_mut(|d| {
                        d.insert_temp(drop_key, false);
                        d.insert_temp(armed_key, Option::<String>::None);
                    });
                }
            }
            y += 18.0;
        }
    }

    // ---- 「改动 / 历史」小标签（Web 的 GitPanel 也有提交历史）----
    let tab_key = egui::Id::new("rpiforge-git-tab");
    let history: bool = ui.ctx().data(|d| d.get_temp(tab_key)).unwrap_or(false);
    let mut x = rect.left() + 12.0;
    for (label, want_history) in [("改动", false), ("历史", true)] {
        let tab = egui::Rect::from_min_size(egui::pos2(x, rect.top() + 26.0), egui::vec2(36.0, 16.0));
        let active = history == want_history;
        let color = if active { ink } else { faint };
        if active {
            painter.rect_filled(tab, theme::corner(4.0), theme::color(p.bg_selected));
        }
        text(painter, tab.left() + 6.0, tab.top() + 2.0, 10.5, color, label);
        if ui.interact(tab, egui::Id::new(("rpiforge-git-tab", label)), egui::Sense::click()).clicked() {
            ui.ctx().data_mut(|d| d.insert_temp(tab_key, want_history));
        }
        x += 42.0;
    }
    if history {
        let top = rect.top() + 48.0;
        let clipped = painter.with_clip_rect(rect);
        if log.is_empty() {
            text(&clipped, rect.left() + 12.0, top, 11.0, faint, "读不到提交历史（还没有提交 / 不是 git 仓库）");
        }
        // 推送 / 拉取（网络写操作，二次确认）
        let armed_key = egui::Id::new("rpiforge-git-op-armed");
        let armed_op: Option<String> = ui.ctx().data(|d| d.get_temp(armed_key));
        let mut x = rect.left() + 12.0;
        for (label, op) in [("推送", "push"), ("拉取", "pull")] {
            let btn = egui::Rect::from_min_size(egui::pos2(x, rect.bottom() - 30.0), egui::vec2(52.0, 20.0));
            let is_armed = armed_op.as_deref() == Some(op);
            painter.rect_filled(btn, theme::corner(4.0), if is_armed { theme::color(p.danger_bg) } else { theme::color(p.bg_selected) });
            text(painter, btn.left() + 10.0, btn.top() + 3.0, 11.0, if is_armed { theme::color(p.danger) } else { muted }, if is_armed { "确认?" } else { label });
            if ui.interact(btn, egui::Id::new(("rpiforge-git-op", op)), egui::Sense::click()).clicked() {
                if is_armed {
                    actions.git_op = Some(op.to_string());
                    ui.ctx().data_mut(|d| d.insert_temp(armed_key, Option::<String>::None));
                } else {
                    ui.ctx().data_mut(|d| d.insert_temp(armed_key, Some(op.to_string())));
                }
            }
            x += 58.0;
        }
        let mut y = top;
        for line in log.iter().take(20) {
            if y + 15.0 > rect.bottom() - 8.0 {
                break;
            }
            clipped.text(
                egui::pos2(rect.left() + 12.0, y),
                egui::Align2::LEFT_TOP,
                line,
                egui::FontId::new(11.0, egui::FontFamily::Monospace),
                muted,
            );
            y += 15.0;
        }
        return actions;
    }
    if summary.files.is_empty() {
        text(painter, rect.left() + 12.0, rect.top() + 32.0, 11.0, faint, "工作区干净");
        return actions;
    }

    // 列表与 diff 各自滚动：滚轮落在哪半边就滚哪个
    let list_key = egui::Id::new("rpiforge-git-list-scroll");
    let diff_key = egui::Id::new("rpiforge-git-diff-scroll");
    let selected_key = egui::Id::new("rpiforge-git-selected");
    let cache_key = egui::Id::new("rpiforge-git-diff-cache");
    // 工作区 / 暂存区 切换（放到 diff 区标题行左侧）
    let mode_key = egui::Id::new("rpiforge-git-diff-staged");
    let staged_view: bool = ui.ctx().data(|d| d.get_temp(mode_key)).unwrap_or(false);
    let mut list_scroll = ui.ctx().data(|d| d.get_temp::<f32>(list_key)).unwrap_or(0.0);
    let mut diff_scroll = ui.ctx().data(|d| d.get_temp::<f32>(diff_key)).unwrap_or(0.0);
    let selected: Option<String> = ui.ctx().data(|d| d.get_temp(selected_key));

    let list_top = rect.top() + 48.0;
    let list_bottom = rect.bottom() - 8.0;
    let row_h = 18.0;
    let visible_rows = (((list_bottom - list_top) / row_h) as usize).min(summary.files.len());

    let pointer = ui.input(|i| i.pointer.hover_pos());
    let wheel = ui.input(|i| i.smooth_scroll_delta.y);
    if let Some(pos) = pointer {
        if rect.contains(pos) && wheel.abs() > 0.0 {
            if pos.y < (list_top + list_bottom) * 0.5 {
                list_scroll = (list_scroll - wheel).max(0.0);
            } else {
                diff_scroll = (diff_scroll - wheel).max(0.0);
            }
        }
    }
    let max_list_scroll = (summary.files.len() as f32 * row_h - (list_bottom - list_top)).max(0.0);
    list_scroll = list_scroll.min(max_list_scroll);

    let mut last_section: Option<bool> = None;
    for (index, file) in summary.files.iter().enumerate().skip((list_scroll / row_h) as usize) {
        let y = list_top + index as f32 * row_h - list_scroll;
        if y + row_h > list_bottom {
            break;
        }
        // 段落标题：已暂存 / 未暂存（porcelain 的 X 列决定）
        if last_section != Some(file.staged) {
            last_section = Some(file.staged);
            text(
                painter,
                rect.left() + 8.0,
                y - 12.0,
                10.0,
                faint,
                if file.staged { "已暂存" } else { "未暂存" },
            );
        }
        let row = egui::Rect::from_min_size(egui::pos2(rect.left() + 6.0, y - 2.0), egui::vec2(rect.width() - 12.0, row_h));
        let active = selected.as_deref() == Some(file.path.as_str());
        if active {
            painter.rect_filled(row, theme::corner(4.0), theme::color(p.bg_selected));
        }
        let color = if file.status == '?' { faint } else { muted };
        text(painter, row.left() + 6.0, y, 11.0, color, &format!("{}  {}", file.status, shorten(&file.path, 32)));
        if file.added != 0 || file.removed != 0 {
            let stats = format!("+{} -{}", file.added, file.removed);
            let width = stats.chars().count() as f32 * 6.2;
            text(painter, row.right() - width - 4.0, y, 11.0, faint, &stats);
        }
        if ui
            .interact(row, egui::Id::new(("rpiforge-git-row", index)), egui::Sense::click())
            .clicked()
        {
            let path = file.path.clone();
            ui.ctx().data_mut(|d| {
                d.insert_temp(selected_key, path.clone());
                d.insert_temp(diff_key, 0.0f32);
                d.insert_temp(cache_key, (path.clone(), Vec::<DiffLine>::new()));
            });
        }
        // 行尾的暂存/取消暂存（Web 的 GitPanel 也是每行一个动作）
        let action_rect = egui::Rect::from_min_size(
            egui::pos2(row.right() - 44.0, row.top() + 1.0),
            egui::vec2(42.0, 16.0),
        );
        let label = if file.staged { "取消" } else { "暂存" };
        text(painter, action_rect.left() + 6.0, action_rect.top() + 1.0, 10.0, if file.staged { faint } else { accent }, label);
        // 丢弃：只对未暂存的改动有意义（已暂存的要先取消暂存）
        let discard_rect = egui::Rect::from_min_size(
            egui::pos2(row.right() - 82.0, row.top() + 1.0),
            egui::vec2(34.0, 16.0),
        );
        if !file.staged {
            text(painter, discard_rect.left() + 2.0, discard_rect.top() + 1.0, 10.0, faint, "丢弃");
            if ui
                .interact(discard_rect, egui::Id::new(("rpiforge-git-discard", index)), egui::Sense::click())
                .clicked()
            {
                actions.discard = Some(file.path.clone());
            }
        }
        if ui
            .interact(action_rect, egui::Id::new(("rpiforge-git-stage", index)), egui::Sense::click())
            .clicked()
        {
            if file.staged {
                actions.unstage = Some(file.path.clone());
            } else {
                actions.stage = Some(file.path.clone());
            }
        }
    }
    let _ = visible_rows;

    // 选中文件的 diff（缓存 1.5 秒：git diff 要 fork 进程，不能每帧跑）
    if let Some(path) = selected {
        let cached = ui
            .ctx()
            .data(|d| d.get_temp::<(String, Vec<DiffLine>)>(cache_key));
        // 缓存命中就复用（**空 diff 也算命中**：之前空结果会被判成 miss，
        // 于是没有改动的文件每帧都 fork 一次 git）
        let now = std::time::Instant::now();
        if selection.0 != path {
            selection = (path.clone(), Vec::new());
        }
        let cache_id = format!("{path}|{staged_view}");
        let lines = match cached {
            Some((cached_path, lines)) if cached_path == cache_id => lines,
            _ => {
                let lines = diff(cwd, &path, staged_view);
                ui.ctx().data_mut(|d| {
                    d.insert_temp(cache_key, (cache_id.clone(), lines.clone()));
                    d.insert_temp(egui::Id::new("rpiforge-git-diff-at"), now);
                });
                lines
            }
        };
        // diff 区标题行：文件名 + 打开 / 复制 diff
        let head = egui::Rect::from_min_size(egui::pos2(rect.left() + 10.0, list_bottom - 20.0), egui::vec2(rect.width() - 20.0, 16.0));
        text(painter, head.left(), head.top(), 10.5, muted, &crate::git::shorten(&path, 34));
        // 「工作区 / 暂存区」两个小标签
        let mut tab_x = head.left() + crate::git::shorten(&path, 34).chars().count() as f32 * 5.6 + 10.0;
        for (label, want_staged) in [("工作区", false), ("暂存区", true)] {
            let tab = egui::Rect::from_min_size(egui::pos2(tab_x, head.top() - 1.0), egui::vec2(40.0, 15.0));
            let active = staged_view == want_staged;
            if active {
                painter.rect_filled(tab, theme::corner(3.0), theme::color(p.bg_selected));
            }
            text(painter, tab.left() + 4.0, tab.top() + 1.0, 10.0, if active { ink } else { faint }, label);
            if ui.interact(tab, egui::Id::new(("rpiforge-git-diff-mode", label)), egui::Sense::click()).clicked() {
                ui.ctx().data_mut(|d| {
                    d.insert_temp(mode_key, want_staged);
                    d.insert_temp(cache_key, (String::new(), Vec::<DiffLine>::new()));
                });
            }
            tab_x += 44.0;
        }
        let open_btn = egui::Rect::from_min_size(egui::pos2(head.right() - 62.0, head.top() - 1.0), egui::vec2(30.0, 16.0));
        let copy_btn = egui::Rect::from_min_size(egui::pos2(head.right() - 30.0, head.top() - 1.0), egui::vec2(30.0, 16.0));
        if !selection.1.is_empty() {
            // 暂存区视图里这个按钮变成「取消暂存选中行」（同一条补丁反向 apply）
            let label = if staged_view { "取消选中行" } else { "暂存选中行" };
            let line_btn = egui::Rect::from_min_size(egui::pos2(head.right() - 126.0, head.top() - 1.0), egui::vec2(62.0, 16.0));
            text(painter, line_btn.left() + 2.0, line_btn.top() + 1.0, 10.0, accent, label);
            if ui.interact(line_btn, egui::Id::new("rpiforge-git-stage-lines"), egui::Sense::click()).clicked() {
                let patch = patch_selected_lines(&path, &lines, &selection.1);
                if staged_view {
                    actions.unstage_lines = patch;
                } else {
                    actions.stage_lines = patch;
                }
                selection.1.clear();
            }
        }
        text(painter, open_btn.left() + 3.0, open_btn.top() + 1.0, 10.0, accent, "打开");
        text(painter, copy_btn.left() + 3.0, copy_btn.top() + 1.0, 10.0, faint, "复制");
        if ui.interact(open_btn, egui::Id::new("rpiforge-git-open"), egui::Sense::click()).clicked() {
            actions.open = Some(cwd.join(&path));
        }
        if ui.interact(copy_btn, egui::Id::new("rpiforge-git-copy"), egui::Sense::click()).clicked() {
            let text_body: String = lines
                .iter()
                .map(|line| {
                    let prefix = if line.kind == ' ' { String::new() } else { line.kind.to_string() };
                    format!("{prefix}{}", line.text)
                })
                .collect::<Vec<_>>()
                .join("\n");
            ui.ctx().copy_text(text_body);
        }

        let diff_top = list_bottom - 6.0;
        painter.line_segment(
            [egui::pos2(rect.left() + 10.0, diff_top), egui::pos2(rect.right() - 10.0, diff_top)],
            egui::Stroke::new(1.0, theme::color(p.border_subtle)),
        );
        let body_top = diff_top + 10.0;
        let line_h = 15.0;
        let rows = (((rect.bottom() - body_top) / line_h) as usize).max(1);
        let max_scroll = (lines.len() as f32 * line_h - rows as f32 * line_h).max(0.0);
        diff_scroll = diff_scroll.min(max_scroll);
        let clipped = painter.with_clip_rect(rect);
        for (index, line) in lines.iter().enumerate().skip((diff_scroll / line_h) as usize) {
            let y = body_top + index as f32 * line_h - diff_scroll;
            if y + line_h > rect.bottom() {
                break;
            }
            // 行级暂存：点 +/- 行切换选择（选中行前面画一条强调色竖条）
            if line.kind == '+' || line.kind == '-' {
                let row = egui::Rect::from_min_size(egui::pos2(rect.left() + 6.0, y), egui::vec2(rect.width() - 80.0, line_h));
                if ui.interact(row, egui::Id::new(("rpiforge-git-line", index)), egui::Sense::click()).clicked() {
                    if let Some(pos) = selection.1.iter().position(|item| *item == index) {
                        selection.1.remove(pos);
                    } else {
                        selection.1.push(index);
                    }
                }
                if selection.1.contains(&index) {
                    painter.rect_filled(
                        egui::Rect::from_min_size(egui::pos2(rect.left() + 4.0, y), egui::vec2(2.0, line_h)),
                        1.0,
                        theme::color(p.accent),
                    );
                }
            }
            let (color, prefix) = match line.kind {
                '+' => (accent, "+"),
                '-' => (danger, "-"),
                '@' => (muted, ""),
                _ => (muted, " "),
            };
            let shown = if line.text.chars().count() > 84 {
                let head: String = line.text.chars().take(84).collect();
                format!("{prefix}{head}")
            } else {
                format!("{prefix}{}", line.text)
            };
            let _ = ink;
            clipped.text(
                egui::pos2(rect.left() + 10.0, y),
                egui::Align2::LEFT_TOP,
                shown,
                egui::FontId::new(11.5, egui::FontFamily::Monospace),
                color,
            );
            // hunk 头：右边给「暂存」（只把这一个 hunk 加进暂存区）
            if line.kind == '@' {
                let btn = egui::Rect::from_min_size(egui::pos2(rect.right() - 62.0, y - 1.0), egui::vec2(50.0, 15.0));
                text(painter, btn.left() + 3.0, btn.top() + 1.0, 10.0, accent, "暂存这段");
                if ui
                    .interact(btn, egui::Id::new(("rpiforge-git-hunk", index)), egui::Sense::click())
                    .clicked()
                {
                    actions.stage_hunk = hunk_patch(&path, &lines, index);
                }
            }
        }
    }

    // ---- 提交区：消息输入 + 提交按钮（空消息禁用，回车提交）----
    let commit_box = egui::Rect::from_min_size(
        egui::pos2(rect.left() + 10.0, rect.bottom() - 62.0),
        egui::vec2(rect.width() - 20.0, 26.0),
    );
    painter.rect_filled(commit_box, theme::corner(6.0), theme::color(p.bg_subtle));
    painter.rect_stroke(
        commit_box,
        theme::corner(6.0),
        egui::Stroke::new(1.0, theme::color(p.border_subtle)),
        egui::StrokeKind::Inside,
    );
    let message_key = egui::Id::new("rpiforge-git-message");
    let mut message: String = ui.ctx().data(|d| d.get_temp(message_key)).unwrap_or_default();
    let edit_rect = egui::Rect::from_min_size(
        egui::pos2(commit_box.left() + 6.0, commit_box.top() + 4.0),
        egui::vec2(commit_box.width() - 96.0, 18.0),
    );
    let edit = ui.put(
        edit_rect,
        egui::TextEdit::singleline(&mut message)
            .frame(egui::Frame::NONE)
            .font(egui::FontId::new(11.5, egui::FontFamily::Proportional))
            .text_color(ink)
            .margin(egui::Margin::symmetric(0, 0)),
    );
    if message.is_empty() {
        text(painter, edit_rect.left(), edit_rect.top() + 2.0, 11.0, faint, "提交说明…");
    }
    ui.ctx().data_mut(|d| d.insert_temp(message_key, message.clone()));
    let commit_btn = egui::Rect::from_min_size(
        egui::pos2(commit_box.right() - 76.0, commit_box.top() + 3.0),
        egui::vec2(70.0, 20.0),
    );
    let can_commit = !message.trim().is_empty();
    painter.rect_filled(
        commit_btn,
        theme::corner(4.0),
        if can_commit { theme::color(p.accent) } else { theme::color(p.bg_selected) },
    );
    text(
        painter,
        commit_btn.left() + 18.0,
        commit_btn.top() + 3.0,
        11.0,
        if can_commit { egui::Color32::WHITE } else { faint },
        "提交",
    );
    let clicked = ui
        .interact(commit_btn, egui::Id::new("rpiforge-git-commit"), egui::Sense::click())
        .clicked();
    let entered = edit.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    if can_commit && (clicked || entered) {
        actions.commit = Some(message.trim().to_string());
        ui.ctx().data_mut(|d| d.insert_temp(message_key, String::new()));
    }

    ui.ctx().data_mut(|d| {
        d.insert_temp(list_key, list_scroll);
        d.insert_temp(diff_key, diff_scroll);
        d.insert_temp(sel_key, selection);
    });
    actions
}

/// 提交说明的合法性（空 / 全空白都不提交）——抽出来单测，避免「点提交没反应」这种哑巴 bug
pub fn commit_valid(message: &str) -> bool {
    !message.trim().is_empty()
}

/// 路径太长时保留尾部（文件名比上层目录有用），前面用省略号。
pub fn shorten(path: &str, max: usize) -> String {
    let chars: Vec<char> = path.chars().collect();
    if chars.len() <= max {
        return path.to_string();
    }
    let tail: String = chars[chars.len() - (max.saturating_sub(1))..].iter().collect();
    format!("…{tail}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_解析短码与重命名() {
        let text = " M src/main.rs\n?? docs/new.md\nR  old/a.txt -> new/a.txt\n";
        let parsed = parse_status(text);
        assert_eq!(
            parsed,
            vec![
                ('M', false, "src/main.rs".to_string()),
                ('?', false, "docs/new.md".to_string()),
                ('R', true, "new/a.txt".to_string())
            ],
            "porcelain 的 X 列非空才算已暂存"
        );
    }

    #[test]
    fn numstat_解析增删与二进制() {
        let parsed = parse_numstat("12\t3\tsrc/main.rs\n-\t-\tassets/logo.png\n");
        assert_eq!(parsed[0], ("src/main.rs".to_string(), 12, 3));
        assert_eq!(parsed[1], ("assets/logo.png".to_string(), 0, 0), "二进制按 0 记");
    }

    #[test]
    fn 合并按路径对齐并按路径排序() {
        let status = vec![('M', false, "b.rs".to_string()), ('A', true, "a.rs".to_string())];
        let numstat = vec![("b.rs".to_string(), 5, 1)];
        let files = merge(status, numstat);
        assert_eq!(files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), vec!["a.rs", "b.rs"]);
        assert_eq!((files[1].added, files[1].removed), (5, 1));
        assert_eq!(files[0].added, 0);
    }

    #[test]
    fn 行级补丁只留选中的增删行并重算计数() {
        let raw = "diff --git a/x.rs b/x.rs\n--- a/x.rs\n+++ b/x.rs\n@@ -1,3 +1,4 @@\n context\n-old a\n-old b\n+new a\n+new b\n";
        let lines = parse_diff(raw);
        // 只选「+new a」那一行（全局下标里最后第三行）
        let new_a = lines.iter().position(|l| l.kind == '+' && l.text == "new a").unwrap();
        let patch = patch_selected_lines("x.rs", &lines, &[new_a]).expect("要能组装");
        assert!(patch.contains("+new a"), "选中的行要在补丁里");
        assert!(!patch.contains("+new b"), "没选中的新增行不能带进去");
        assert!(!patch.contains("-old a"), "没选中的删除行不能带进去");
        assert!(patch.contains(" context"), "上下文要保留");
        // 计数：old = 1 行上下文，new = 上下文 + 1 行新增
        assert!(patch.contains("@@ -1,1 +1,2 @@"), "计数要按实际内容重算：{patch}");
        // 空选择直接拒绝
        assert!(patch_selected_lines("x.rs", &lines, &[]).is_none());
    }

    #[test]
    fn 从_hunk_头取两个起始行号() {
        assert_eq!(parse_hunk_starts("@@ -12,5 +13,7 @@ fn main"), (12, 13));
        assert_eq!(parse_hunk_starts("@@ -1 +1 @@"), (1, 1));
    }

    #[test]
    fn 单个_hunk_补丁带三行头且只含该段() {
        let raw = "diff --git a/x.rs b/x.rs\n--- a/x.rs\n+++ b/x.rs\n@@ -1 +1 @@\n-a\n+b\n@@ -10 +10 @@\n-c\n+d\n";
        let lines = parse_diff(raw);
        let patch = hunk_patch("x.rs", &lines, 0).expect("要能组装");
        assert!(patch.starts_with("diff --git a/x.rs b/x.rs"));
        assert!(patch.contains("--- a/x.rs") && patch.contains("+++ b/x.rs"));
        assert!(patch.contains("@@ -1 +1 @@"));
        assert!(patch.contains("-a") && patch.contains("+b"));
        assert!(!patch.contains("-c"), "第二个 hunk 不该被带进来");
        // 传入非 hunk 头要拒绝
        assert!(hunk_patch("x.rs", &lines, 1).is_none());
    }

    #[test]
    fn diff_解析丢掉文件头保留增删() {
        let raw = "diff --git a/x.rs b/x.rs
index 111..222 100644
--- a/x.rs
+++ b/x.rs
@@ -1,2 +1,2 @@
-old line
+new line
 context
";
        let lines = parse_diff(raw);
        assert_eq!(lines.len(), 4, "文件头三行要丢掉");
        assert_eq!(lines[0].kind, '@');
        assert_eq!(lines[1].kind, '-');
        assert_eq!(lines[1].text, "old line");
        assert_eq!(lines[2].kind, '+');
        assert_eq!(lines[3].kind, ' ');
        assert_eq!(lines[3].text, "context");
    }

    #[test]
    fn 长路径保留尾部() {
        assert_eq!(shorten("src/main.rs", 34), "src/main.rs");
        // 省略号占 1 个字符：max=14 时保留尾部 13 个字符
        let long = shorten("a/very/deep/directory/tree/file_name.rs", 14);
        assert_eq!(long.chars().count(), 14);
        assert!(long.starts_with('…'));
        assert!(long.ends_with("file_name.rs"));
    }

    #[test]
    fn 真仓库上能读到分支与改动() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let Some(summary) = summary(&root) else {
            return; // 没有 git 环境就跳过
        };
        assert!(!summary.branch.is_empty());
        assert!(summary.files.len() <= MAX_FILES);
    }
}
