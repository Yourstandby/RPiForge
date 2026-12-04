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
pub fn parse_status(text: &str) -> Vec<(char, String)> {
    let mut out = Vec::new();
    for line in text.lines() {
        let bytes = line.as_bytes();
        if bytes.len() < 4 {
            continue;
        }
        // 索引区码优先；未跟踪是 '?'
        let code = bytes[0] as char;
        let code = if code == ' ' { bytes[1] as char } else { code };
        let raw = line[3..].trim();
        let path = raw.rsplit(" -> ").next().unwrap_or(raw).to_string();
        if !path.is_empty() {
            out.push((code, path));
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
pub fn merge(status: Vec<(char, String)>, numstat: Vec<(String, i64, i64)>) -> Vec<ChangedFile> {
    let mut files: Vec<ChangedFile> = status
        .into_iter()
        .map(|(code, path)| {
            let (added, removed) = numstat
                .iter()
                .find(|(other, _, _)| other == &path)
                .map(|(_, added, removed)| (*added, *removed))
                .unwrap_or((0, 0));
            ChangedFile { path, status: code, added, removed }
        })
        .collect();
    // status 里没有、numstat 里有的改动也要补进来，否则会漏
    for (path, added, removed) in numstat {
        if !files.iter().any(|file| file.path == path) {
            files.push(ChangedFile { path, status: 'M', added, removed });
        }
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    files
}

/// 右栏面板：分支 + 改动清单（状态码 / 路径 / 增删行数）。
/// 这是原生侧自己的排版（Web 的 Git 面板 DOM 还没抓），所以只用令牌与 11px 文本，
/// 不引新的视觉语言。行数超出一屏就截断——面板不做滚动，别装作能滚。
pub fn draw_panel(painter: &egui::Painter, t: &crate::theme::Theme, rect: egui::Rect, summary: &Summary) {
    use crate::shell::text;
    use crate::theme;

    let p = t.palette;
    let faint = theme::color(p.ink_faint);
    let muted = theme::color(p.ink_muted);
    text(painter, rect.left() + 12.0, rect.top() + 10.0, 11.0, faint, &format!("分支 {}", summary.branch));
    let mut y = rect.top() + 32.0;
    if summary.files.is_empty() {
        text(painter, rect.left() + 12.0, y, 11.0, faint, "工作区干净");
        return;
    }
    for file in summary.files.iter() {
        if y + 16.0 > rect.bottom() - 8.0 {
            break;
        }
        let color = if file.status == '?' { faint } else { muted };
        text(painter, rect.left() + 12.0, y, 11.0, color, &format!("{}  {}", file.status, shorten(&file.path, 34)));
        if file.added != 0 || file.removed != 0 {
            let stats = format!("+{} -{}", file.added, file.removed);
            let width = stats.chars().count() as f32 * 6.2;
            text(painter, rect.right() - width - 12.0, y, 11.0, faint, &stats);
        }
        y += 18.0;
    }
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
                ('M', "src/main.rs".to_string()),
                ('?', "docs/new.md".to_string()),
                ('R', "new/a.txt".to_string())
            ]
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
        let status = vec![('M', "b.rs".to_string()), ('A', "a.rs".to_string())];
        let numstat = vec![("b.rs".to_string(), 5, 1)];
        let files = merge(status, numstat);
        assert_eq!(files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), vec!["a.rs", "b.rs"]);
        assert_eq!((files[1].added, files[1].removed), (5, 1));
        assert_eq!(files[0].added, 0);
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
