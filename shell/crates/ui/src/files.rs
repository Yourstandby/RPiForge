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
pub fn draw_tab(
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    t: &Theme,
    rect: Rect,
    cwd: &Path,
) {
    let p = t.palette;
    let ink = theme::color(p.ink);
    let muted = theme::color(p.ink_muted);
    let faint = theme::color(p.ink_faint);

    let mut query: String = ui.ctx().data(|d| d.get_temp(query_id())).unwrap_or_default();
    let mut collapsed: Vec<String> = ui.ctx().data(|d| d.get_temp(collapsed_id())).unwrap_or_default();
    let preview: Option<String> = ui.ctx().data(|d| d.get_temp(preview_id()));

    // 预览态：整块换成文件内容 + 返回
    if let Some(path) = &preview {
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
            &crate::git::shorten(path, 34),
        );
        if resp.clicked() {
            ui.ctx().data_mut(|d| d.insert_temp(preview_id(), Option::<String>::None));
        }
        let body_top = rect.top() + 32.0;
        let line_h = 14.0;
        let lines = match read_preview(&cwd.join(path), ((rect.bottom() - body_top) / line_h) as usize) {
            Ok(lines) => lines,
            Err(error) => vec![format!("读不出来：{error}")],
        };
        let clipped = painter.with_clip_rect(rect);
        let mut y = body_top;
        for (index, line) in lines.iter().enumerate() {
            let number = format!("{:>4}", index + 1);
            clipped.text(pos2(rect.left() + 8.0, y), egui::Align2::LEFT_TOP, number, egui::FontId::new(10.5, egui::FontFamily::Monospace), faint);
            clipped.text(pos2(rect.left() + 44.0, y), egui::Align2::LEFT_TOP, line, egui::FontId::new(11.0, egui::FontFamily::Monospace), muted);
            y += line_h;
        }
        return;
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
        text(painter, box_rect.left() + 8.0, box_rect.top() + 6.0, 12.0, faint, "过滤文件…");
    }
    ui.ctx().data_mut(|d| d.insert_temp(query_id(), query.clone()));

    // 树
    let all = crate::git::list_files(cwd);
    let needle = query.trim().to_lowercase();
    let filtered: Vec<String> = all
        .iter()
        .filter(|path| needle.is_empty() || path.to_lowercase().contains(&needle))
        .cloned()
        .collect();
    let nodes = tree(&filtered, &collapsed);
    text(
        painter,
        rect.left() + 12.0,
        box_rect.bottom() + 8.0,
        10.5,
        faint,
        &format!("{} 个文件（仓库共 {}）", filtered.len(), all.len()),
    );
    let mut y = box_rect.bottom() + 26.0;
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
            text(painter, x, y, 11.0, muted, &node.name);
            if resp.clicked() {
                ui.ctx().data_mut(|d| d.insert_temp(preview_id(), Some(node.path.clone())));
            }
        }
        y += row_h;
    }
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
