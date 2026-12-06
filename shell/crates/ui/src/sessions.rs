//! 会话发现与历史加载。
//!
//! 数据源是**内核自己的会话文件**：`<session_dir>/<cwd-slug>/<时间戳>_<uuid>.jsonl`，
//! 一行一个事件帧（和 runtime.rs 收到的同一种帧）。壳不解析内核的私有字段，
//! 只认 message_end 的 message.content 内容块——和实时渲染走同一条解析路径（runtime::extract_message）。
//!
//! 为什么不走 rpiforge-session-store：那是**壳自己**的日志（source=shell 的 prompt 记录），
//! 需要壳主动写。原生外壳目前只被动收事件，没写壳日志；直接读内核会话文件更短、也不用改内核。
//! 等原生侧开始写壳日志（离线可重建）时，再切到 store 的 fold。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::runtime::extract_message;
use crate::state::{Message, Role};

#[derive(Clone, Debug)]
pub struct SessionRow {
    pub id: String,
    pub file: PathBuf,
    pub title: String,
    pub turns: usize,
    /// 这条会话里发生过多少次工具调用（扫文件时顺手数，不额外读盘）
    pub calls: usize,
    /// 壳侧记的用量（token / 费用）：内核只给当前会话的 get_stats
    pub tokens: u64,
    pub cost: f64,
    pub modified: SystemTime,
}

impl SessionRow {
    /// 列表第二行：轮数 + 时间
    pub fn subtitle(&self) -> String {
        let when = self
            .modified
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        // 不引 chrono：只做相对时间，够用且不增加依赖
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let ago = now.saturating_sub(when);
        let human = if ago < 60 {
            "刚刚".to_string()
        } else if ago < 3600 {
            format!("{} 分钟前", ago / 60)
        } else if ago < 86400 {
            format!("{} 小时前", ago / 3600)
        } else {
            format!("{} 天前", ago / 86400)
        };
        let mut parts = vec![format!("{} 条", self.turns)];
        if self.calls > 0 {
            parts.push(format!("{} 工具", self.calls));
        }
        if self.tokens > 0 {
            parts.push(format!("{:.1}k tok", self.tokens as f64 / 1000.0));
        }
        if self.cost > 0.0 {
            parts.push(format!("USD {:.3}", self.cost));
        }
        parts.push(human);
        parts.join(" · ")
    }
}

/// 搜索过滤：标题包含关键词（大小写不敏感）。空关键词全通过。
/// 抽成纯函数是为了能单测——Web 侧搜索框按项目名 + 会话名匹配。
pub fn matches(filter: &str, row: &SessionRow) -> bool {
    let needle = filter.trim().to_lowercase();
    needle.is_empty() || row.title.to_lowercase().contains(&needle)
}

/// 重命名落盘位置：**壳自己的**标题覆盖表，不碰内核写的会话文件。
/// 键是会话 id（内核文件名的主干：时间戳_uuid），值是用户起的名字。
pub fn titles_path(session_dir: &Path) -> PathBuf {
    session_dir.join("titles.json")
}

pub fn load_titles(session_dir: &Path) -> BTreeMap<String, String> {
    std::fs::read_to_string(titles_path(session_dir))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

/// 写一条覆盖。空标题 = 撤销覆盖（回到内核内容推导出来的标题）。
pub fn save_title(session_dir: &Path, id: &str, title: &str) -> std::io::Result<()> {
    let mut titles = load_titles(session_dir);
    let trimmed = title.trim();
    if trimmed.is_empty() {
        titles.remove(id);
    } else {
        titles.insert(id.to_string(), trimmed.to_string());
    }
    if let Some(parent) = titles_path(session_dir).parent() {
        std::fs::create_dir_all(parent)?;
    }
    let text = serde_json::to_string_pretty(&titles).unwrap_or_else(|_| "{}".to_string());
    std::fs::write(titles_path(session_dir), text)
}

/// 会话分组：项目（按会话文件所在目录）/ 空会话 / 测试会话。
#[derive(Clone, Debug)]
pub struct Group {
    pub title: String,
    pub rows: Vec<SessionRow>,
    /// 默认折叠（空会话与测试会话）
    pub collapsed_by_default: bool,
}

/// 测试会话的判据：脚本用的 session-id 前缀。它们不该混进真实列表首屏。
pub fn is_test_session(id: &str) -> bool {
    let lower = id.to_lowercase();
    ["smoke", "controls", "roundtrip", "selftest"].iter().any(|needle| lower.contains(needle))
}

/// 按「项目 → 空会话 → 测试会话」分组。项目名取会话文件所在目录名的尾段。
pub fn group(rows: Vec<SessionRow>) -> Vec<Group> {
    let mut projects: Vec<Group> = Vec::new();
    let mut empty: Vec<SessionRow> = Vec::new();
    let mut tests: Vec<SessionRow> = Vec::new();
    for row in rows {
        if is_test_session(&row.id) {
            tests.push(row);
            continue;
        }
        if row.turns == 0 {
            empty.push(row);
            continue;
        }
        let slug = row
            .file
            .parent()
            .and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_else(|| "会话".to_string());
        // cwd slug 形如 D--Pi-RPiForge：取最后两段当项目名更可读
        let parts: Vec<&str> = slug.split('-').filter(|part| !part.is_empty()).collect();
        let title = parts
            .iter()
            .rev()
            .take(2)
            .cloned()
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join("-");
        match projects.iter_mut().find(|group| group.title == title) {
            Some(group) => group.rows.push(row),
            None => projects.push(Group { title, rows: vec![row], collapsed_by_default: false }),
        }
    }
    projects.sort_by(|a, b| {
        let left = a.rows.first().map(|row| row.modified).unwrap_or(SystemTime::UNIX_EPOCH);
        let right = b.rows.first().map(|row| row.modified).unwrap_or(SystemTime::UNIX_EPOCH);
        right.cmp(&left)
    });
    let mut out = projects;
    if !empty.is_empty() {
        out.push(Group { title: format!("空会话（{}）", empty.len()), rows: empty, collapsed_by_default: true });
    }
    if !tests.is_empty() {
        out.push(Group { title: format!("测试会话（{}）", tests.len()), rows: tests, collapsed_by_default: true });
    }
    out
}

fn is_session_file(path: &Path) -> bool {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    name.ends_with(".jsonl") && !name.ends_with(".progress.jsonl")
}

/// 扫一层子目录找会话文件。按修改时间倒序（最近的会话在最上面）。
pub fn discover(session_dir: &Path) -> Vec<SessionRow> {
    let mut out = Vec::new();
    let Ok(dirs) = std::fs::read_dir(session_dir) else {
        return out;
    };
    for entry in dirs.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let Ok(files) = std::fs::read_dir(&path) else {
            continue;
        };
        for file in files.flatten() {
            let path = file.path();
            if !is_session_file(&path) {
                continue;
            }
            let modified = file
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(SystemTime::UNIX_EPOCH);
            let (turns, calls, title) = scan(&path);
            let id = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("session")
                .to_string();
            out.push(SessionRow {
                id,
                file: path,
                title: if title.is_empty() { "（空会话）".to_string() } else { title },
                turns,
                calls,
                tokens: 0,
                cost: 0.0,
                modified,
            });
        }
    }
    out.sort_by(|a, b| b.modified.cmp(&a.modified));
    // 用户改过的标题优先（壳侧覆盖，不动内核文件）
    let titles = load_titles(session_dir);
    let stats = crate::state::load_session_stats(session_dir);
    for row in &mut out {
        if let Some(stat) = stats.get(&row.id) {
            row.tokens = stat.tokens;
            row.cost = stat.cost;
        }
        if let Some(title) = titles.get(&row.id) {
            if !title.trim().is_empty() {
                row.title = title.clone();
            }
        }
    }
    out
}

/// 扫一遍文件：轮数 + 标题（第一条助手文本，因为内核不记录用户消息）。
fn scan(path: &Path) -> (usize, usize, String) {
    let Ok(text) = std::fs::read_to_string(path) else {
        return (0, 0, String::new());
    };
    let mut turns = 0;
    let mut calls = 0;
    let mut title = String::new();
    for line in text.lines() {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        if let Some((role, body, extracted, _tool_call_id)) = extract_message(&value) {
            turns += 1;
            calls += extracted.len();
            // 标题只取「真正的助手文字」：纯工具调用行（[调用 read]）不适合当标题
            if title.is_empty()
                && role == Role::Assistant
                && !body.trim_start().starts_with("[调用")
            {
                title = truncate(body.trim(), 42);
            }
        }
    }
    (turns, calls, title)
}

fn truncate(text: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for (i, ch) in text.chars().enumerate() {
        if i >= max_chars {
            out.push('…');
            break;
        }
        if ch == '\n' {
            out.push(' ');
        } else {
            out.push(ch);
        }
    }
    out.trim().to_string()
}

/// 读一个会话文件的全部消息（按帧顺序），用于切换会话时回填转录。
pub fn history(file: &Path) -> Vec<Message> {
    let Ok(text) = std::fs::read_to_string(file) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for line in text.lines() {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        if let Some((role, body, calls, tool_call_id)) = extract_message(&value) {
            if let Some(id) = tool_call_id {
                if crate::state::attach_tool_result(&mut out, &id, &body) {
                    continue;
                }
            }
            out.push(Message { role, text: body, thinking: String::new(), calls });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 分组把空会话与测试会话折到最后() {
        let make = |id: &str, turns: usize| SessionRow {
            id: id.to_string(),
            file: PathBuf::from(format!("sessions/D--Pi-RPiForge/{id}.jsonl")),
            title: id.to_string(),
            turns,
            calls: 1,
            tokens: 0,
            cost: 0.0,
            modified: SystemTime::now(),
        };
        let groups = group(vec![
            make("real-1", 3),
            make("smoke-20260101", 4),
            make("empty-1", 0),
            make("controls-20260101", 5),
            make("real-2", 2),
        ]);
        let titles: Vec<&str> = groups.iter().map(|g| g.title.as_str()).collect();
        assert_eq!(groups.len(), 3, "项目 / 空会话 / 测试会话：{titles:?}");
        assert!(groups[0].title.contains("RPiForge"), "项目名取 cwd slug 尾段：{}", groups[0].title);
        assert_eq!(groups[0].rows.len(), 2, "两个真实会话归到同一个项目组");
        assert!(groups[1].title.starts_with("空会话"));
        assert!(groups[1].collapsed_by_default && groups[2].collapsed_by_default);
        assert!(groups[2].title.starts_with("测试会话"));
        assert_eq!(groups[2].rows.len(), 2);
    }

    #[test]
    fn 标题覆盖能写入读回并撤销() {
        let dir = temp_dir("titles");
        assert!(load_titles(&dir).is_empty(), "一开始没有覆盖表");
        save_title(&dir, "s1", "  我的会话  ").unwrap();
        assert_eq!(load_titles(&dir).get("s1").map(String::as_str), Some("我的会话"), "首尾空白要去掉");
        save_title(&dir, "s2", "另一个").unwrap();
        assert_eq!(load_titles(&dir).len(), 2);
        // 空标题 = 撤销覆盖
        save_title(&dir, "s1", "   ").unwrap();
        assert!(load_titles(&dir).get("s1").is_none());
        assert!(titles_path(&dir).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn discover_会用覆盖标题替换内核推导标题() {
        let dir = temp_dir("discover-rename");
        let sub = dir.join("cwd-slug");
        std::fs::create_dir_all(&sub).unwrap();
        // 一条真实的 message_end，让 scan 推导出标题「原题」
        let entry = serde_json::json!({
            "type": "message_end",
            "message": { "role": "assistant", "content": [{"type":"text","text":"原题"}] }
        });
        std::fs::write(sub.join("20260101_abc.jsonl"), format!("{entry}\n")).unwrap();
        let rows = discover(&dir);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].title, "原题");
        save_title(&dir, &rows[0].id, "新名").unwrap();
        let rows = discover(&dir);
        assert_eq!(rows[0].title, "新名", "覆盖标题要优先");
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rpiforge-sessions-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn 能从内核会话文件里读出轮数与标题() {
        let dir = temp_dir("scan");
        let sub = dir.join("--D--x--");
        std::fs::create_dir_all(&sub).unwrap();
        let file = sub.join("s1.jsonl");
        let frames = [
            r#"{"type":"message_end","message":{"role":"assistant","content":[{"type":"text","text":"第一句助手回复"}]}}"#,
            r#"{"type":"message_end","message":{"role":"assistant","content":[{"type":"text","text":"第二句"}]}}"#,
            r#"{"type":"turn_end"}"#,
        ];
        std::fs::write(&file, frames.join("\n")).unwrap();
        // .progress.jsonl 必须被忽略
        std::fs::write(sub.join("s1.jsonl.progress.jsonl"), "").unwrap();
        let rows = discover(&dir);
        assert_eq!(rows.len(), 1, "只认主会话文件");
        assert_eq!(rows[0].turns, 2);
        assert_eq!(rows[0].title, "第一句助手回复");
        let history = history(&rows[0].file);
        assert_eq!(history.len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 标题会截断且去掉换行() {
        let long = "a".repeat(60);
        let title = truncate(&format!("{long}\n第二行"), 42);
        assert!(title.chars().count() <= 43);
        assert!(!title.contains('\n'));
    }

    #[test]
    fn 搜索按标题过滤且空关键词全通过() {
        let row = SessionRow {
            id: "s1".into(),
            file: PathBuf::from("/tmp/s1.jsonl"),
            title: "把工具条补齐".into(),
            turns: 2,
            calls: 0,
            tokens: 0,
            cost: 0.0,
            modified: SystemTime::UNIX_EPOCH,
        };
        assert!(matches("", &row));
        assert!(matches("  ", &row));
        assert!(matches("工具条", &row));
        assert!(!matches("别的", &row));
    }

    #[test]
    fn 空目录得到空列表() {
        let dir = temp_dir("empty");
        assert!(discover(&dir).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
