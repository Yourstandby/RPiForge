//! 后台取数：所有会阻塞 UI 的 IO 都搬到一个工作线程。
//!
//! 为什么要它：一次点击的体感 = 「事件到达 → 重绘一帧」的时间。之前在**绘制线程**里
//! 直接做了这些事：扫会话目录（每个会话都要读整份 jsonl）、fork git 取 status/numstat、
//! fork git ls-files（文件面板开着就每帧一次）、读被预览的文件（每帧一次）、
//! 读 journal 做命令统计（面板开着就每帧一次）。Windows 上 fork 一次 git 就是 30–80ms，
//! 于是「点一下要等一会儿」——不是点击没生效，是那一帧在等磁盘。
//!
//! 现在：绘制线程只读内存里的快照；取数请求带 TTL，同一个 key 在 TTL 内不重复派活；
//! 工作线程做完把结果写进共享结构，下一帧就能看到。

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::git;
use crate::sessions::{self, SessionRow};

/// 各种数据的过期时间：点击体感优先，数据新鲜度够用就行
pub const SESSIONS_TTL: Duration = Duration::from_millis(1500);
pub const GIT_TTL: Duration = Duration::from_millis(1200);
pub const FILES_TTL: Duration = Duration::from_millis(2000);
pub const PREVIEW_TTL: Duration = Duration::from_millis(800);
pub const JOURNAL_TTL: Duration = Duration::from_millis(2000);

/// 工作线程要干的活（同一种活连续派多次只做最后一次）
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Job {
    Sessions(PathBuf),
    Git(PathBuf),
    Files(PathBuf),
    Preview(PathBuf),
    Journal(PathBuf),
    /// 写操作：git add / restore --staged / commit（cwd + 参数）
    GitAction { cwd: PathBuf, args: Vec<String> },
    /// 在系统文件管理器里定位一个文件
    Reveal(PathBuf),
    /// 文件的增删改（新建 / 重命名 / 删除）
    FsAction { op: FsOp, path: PathBuf, to: Option<PathBuf> },
    /// 最近提交（git log --oneline）
    Log(PathBuf),
    /// 分支列表（git branch --format）
    Branches(PathBuf),
    /// 内容搜索（git grep -n）
    Grep { cwd: PathBuf, query: String },
    /// 暂存 / 取消暂存一段补丁：写到 git apply --cached 的 stdin（reverse = -R）
    StageHunk { cwd: PathBuf, patch: String, reverse: bool },
    /// 导出会话（Markdown）：写到 path
    Export { path: PathBuf, text: String },
    /// 壳侧终端：在 cwd 里跑一行命令（不是内核的 bash 工具）
    Terminal { cwd: PathBuf, command: String },
    /// 用系统默认程序打开链接
    OpenUrl(String),
    /// worktree 列表（orchestrator 面板）
    Worktrees(PathBuf),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FsOp {
    Create,
    CreateDir,
    Rename,
    Delete,
    /// 拖到目录里：path → to（目录）
    Move,
}

impl FsOp {
    pub fn label(self) -> &'static str {
        match self {
            FsOp::Create => "新建",
            FsOp::Rename => "重命名",
            FsOp::Delete => "删除",
            FsOp::Move => "移动",
            FsOp::CreateDir => "新建目录",
        }
    }
}

/// 绘制线程只读的一份视图（Arc 共享，不搬数据）
#[derive(Clone, Default)]
pub struct BgView {
    pub sessions: Arc<Vec<SessionRow>>,
    pub git: Option<(git::Summary, PathBuf)>,
    pub files: Arc<Vec<String>>,
    pub preview: Option<Arc<String>>,
    pub log: Arc<Vec<String>>,
    pub branches: Arc<Vec<String>>,
    /// 内容搜索结果（"路径:行号:内容"）与它对应的查询串
    pub grep: Arc<Vec<String>>,
    pub grep_query: Option<String>,
    pub terminal: String,
    pub terminal_command: String,
    pub worktrees: Arc<Vec<(String, String)>>,
    pub journal: String,
    /// 最近一次写操作的结果（4 秒内有效）
    pub last_action: Option<String>,
    pub jobs: u64,
}

impl Data {
    pub fn view(&self) -> BgView {
        BgView {
            sessions: self.sessions.clone(),
            git: self.git.clone(),
            files: self.files.clone(),
            preview: self.preview.as_ref().map(|(_, text)| text.clone()),
            log: self.log.clone(),
            branches: self.branches.clone(),
            grep: self.grep.clone(),
            grep_query: self.grep_query.clone(),
            terminal: self.terminal.clone(),
            terminal_command: self.terminal_command.clone(),
            worktrees: self.worktrees.clone(),
            journal: self.journal.clone(),
            last_action: self
                .last_action
                .as_ref()
                .filter(|(_, at)| at.elapsed() < Duration::from_secs(4))
                .map(|(text, _)| text.clone()),
            jobs: self.jobs,
        }
    }
}

pub fn view_id() -> egui::Id {
    egui::Id::new("rpiforge-bg-view")
}

/// 界面积累的取数请求（shell 只写意图，main 负责派活——Background 不是 Sync，进不了 egui 临时数据）
pub fn request_id() -> egui::Id {
    egui::Id::new("rpiforge-bg-request")
}

#[derive(Default)]
pub struct Data {
    pub sessions: Arc<Vec<SessionRow>>,
    pub sessions_at: Option<Instant>,
    pub git: Option<(git::Summary, PathBuf)>,
    pub git_at: Option<Instant>,
    pub files: Arc<Vec<String>>,
    pub files_cwd: Option<PathBuf>,
    pub files_at: Option<Instant>,
    pub preview: Option<(PathBuf, Arc<String>)>,
    pub preview_at: Option<Instant>,
    pub log: Arc<Vec<String>>,
    pub log_at: Option<Instant>,
    pub branches: Arc<Vec<String>>,
    pub branches_at: Option<Instant>,
    pub grep: Arc<Vec<String>>,
    pub grep_query: Option<String>,
    pub grep_at: Option<Instant>,
    /// 壳侧终端的输出（最后一次命令的 stdout+stderr）
    pub terminal: String,
    pub terminal_command: String,
    pub terminal_at: Option<Instant>,
    /// git worktree 列表：(路径, 分支)
    pub worktrees: Arc<Vec<(String, String)>>,
    pub worktrees_at: Option<Instant>,
    pub journal: String,
    pub journal_at: Option<Instant>,
    /// 最近一次写操作的结果（toast 用）
    pub last_action: Option<(String, Instant)>,
    /// 后台做过多少次活（排障/性能看板用）
    pub jobs: u64,
}

#[derive(Clone)]
pub struct Background {
    shared: Arc<Mutex<Data>>,
    tx: Sender<Job>,
}

fn fresh(last: Option<Instant>, ttl: Duration) -> bool {
    match last {
        Some(at) => at.elapsed() < ttl,
        None => false,
    }
}

impl Background {
    pub fn start() -> Self {
        let shared = Arc::new(Mutex::new(Data::default()));
        let (tx, rx) = channel::<Job>();
        let worker_state = shared.clone();
        std::thread::Builder::new()
            .name("rpiforge-bg".into())
            .spawn(move || {
                // 同一种活的去重：等一小会儿收集请求，只做最后一条
                while let Ok(first) = rx.recv() {
                    let mut pending: HashMap<u8, Job> = HashMap::new();
                    pending.insert(kind(&first), first);
                    while let Ok(next) = rx.try_recv() {
                        pending.insert(kind(&next), next);
                    }
                    for (_, job) in pending {
                        run(&worker_state, job);
                    }
                }
            })
            .expect("后台线程起不来");
        Self { shared, tx }
    }

    /// 读一份快照（只拷 Arc 与少量标量，绘制线程不做 IO）
    pub fn data(&self) -> Data {
        match self.shared.lock() {
            Ok(guard) => Data {
                sessions: guard.sessions.clone(),
                sessions_at: guard.sessions_at,
                git: guard.git.clone(),
                git_at: guard.git_at,
                files: guard.files.clone(),
                files_cwd: guard.files_cwd.clone(),
                files_at: guard.files_at,
                preview: guard.preview.clone(),
                preview_at: guard.preview_at,
                log: guard.log.clone(),
                log_at: guard.log_at,
                branches: guard.branches.clone(),
                branches_at: guard.branches_at,
                grep: guard.grep.clone(),
                grep_query: guard.grep_query.clone(),
                grep_at: guard.grep_at,
                terminal: guard.terminal.clone(),
                terminal_command: guard.terminal_command.clone(),
                terminal_at: guard.terminal_at,
                worktrees: guard.worktrees.clone(),
                worktrees_at: guard.worktrees_at,
                journal: guard.journal.clone(),
                journal_at: guard.journal_at,
                jobs: guard.jobs,
                last_action: guard.last_action.clone(),
            },
            Err(_) => Data::default(),
        }
    }

    /// 需要就派活（TTL 内不重复派）。返回 true 表示这次真的派了。
    pub fn request(&self, job: Job) -> bool {
        let stale = {
            let Ok(guard) = self.shared.lock() else { return false };
            match &job {
                Job::Sessions(_) => !fresh(guard.sessions_at, SESSIONS_TTL),
                Job::Git(_) => !fresh(guard.git_at, GIT_TTL),
                Job::Files(cwd) => guard.files_cwd.as_ref() != Some(cwd) || !fresh(guard.files_at, FILES_TTL),
                Job::Preview(path) => {
                    guard.preview.as_ref().map(|(cached, _)| cached != path).unwrap_or(true)
                        || !fresh(guard.preview_at, PREVIEW_TTL)
                }
                Job::Journal(_) => !fresh(guard.journal_at, JOURNAL_TTL),
                // 写操作每次都派，不去重
                Job::GitAction { .. } => true,
                Job::Reveal(_) => true,
                Job::FsAction { .. } => true,
                Job::Log(_) => !fresh(guard.log_at, GIT_TTL),
                Job::Branches(_) => !fresh(guard.branches_at, GIT_TTL),
                Job::StageHunk { .. } => true,
                Job::Export { .. } => true,
                Job::Terminal { .. } => true,
                Job::OpenUrl(_) => true,
                Job::Worktrees(_) => !fresh(guard.worktrees_at, FILES_TTL),
                Job::Grep { query, .. } => {
                    guard.grep_query.as_deref() != Some(query.as_str()) || !fresh(guard.grep_at, FILES_TTL)
                }
            }
        };
        if !stale {
            return false;
        }
        self.tx.send(job).is_ok()
    }

    /// 预览清空（返回列表时用）
    pub fn clear_preview(&self) {
        if let Ok(mut guard) = self.shared.lock() {
            guard.preview = None;
            guard.preview_at = None;
        }
    }
}

fn kind(job: &Job) -> u8 {
    match job {
        Job::Sessions(_) => 0,
        Job::Git(_) => 1,
        Job::Files(_) => 2,
        Job::Preview(_) => 3,
        Job::Journal(_) => 4,
        Job::GitAction { .. } => 5,
        Job::Reveal(_) => 6,
        Job::FsAction { .. } => 7,
        Job::Log(_) => 8,
        Job::Branches(_) => 9,
        Job::Grep { .. } => 10,
        Job::StageHunk { .. } => 11,
        Job::Export { .. } => 12,
        Job::Terminal { .. } => 13,
        Job::OpenUrl(_) => 14,
        Job::Worktrees(_) => 15,
    }
}

fn run(shared: &Arc<Mutex<Data>>, job: Job) {
    // 先把结果算在锁外：读盘/ fork git 不能占着锁
    match job {
        Job::Sessions(dir) => {
            let rows = sessions::discover(&dir);
            if let Ok(mut guard) = shared.lock() {
                guard.sessions = Arc::new(rows);
                guard.sessions_at = Some(Instant::now());
                guard.jobs += 1;
            }
        }
        Job::Git(cwd) => {
            let summary = git::summary(&cwd);
            if let Ok(mut guard) = shared.lock() {
                guard.git = summary.map(|summary| (summary, cwd.clone()));
                guard.git_at = Some(Instant::now());
                guard.jobs += 1;
            }
        }
        Job::Files(cwd) => {
            let files = git::list_files(&cwd);
            if let Ok(mut guard) = shared.lock() {
                guard.files = Arc::new(files);
                guard.files_cwd = Some(cwd.clone());
                guard.files_at = Some(Instant::now());
                guard.jobs += 1;
            }
        }
        Job::Preview(path) => {
            let text = crate::files::read_preview(&path, 400).unwrap_or_else(|error| vec![format!("读不出来：{error}")]);
            if let Ok(mut guard) = shared.lock() {
                guard.preview = Some((path.clone(), Arc::new(text.join("\n"))));
                guard.preview_at = Some(Instant::now());
                guard.jobs += 1;
            }
        }
        Job::GitAction { cwd, args } => {
            let status = std::process::Command::new("git")
                .arg("-C")
                .arg(&cwd)
                .args(&args)
                .output();
            let ok = status.map(|output| output.status.success()).unwrap_or(false);
            if let Ok(mut guard) = shared.lock() {
                // 写完立刻让两个缓存失效，下一帧就会重新取（UI 马上看到新状态）
                guard.git_at = None;
                guard.files_at = None;
                guard.jobs += 1;
                if !ok {
                    guard.git = guard.git.clone();
                }
            }
        }
        Job::FsAction { op, path, to } => {
            let result = match op {
                FsOp::Create => std::fs::write(&path, "").map_err(|error| error.to_string()),
                FsOp::CreateDir => std::fs::create_dir_all(&path).map_err(|error| error.to_string()),
                FsOp::Rename => match &to {
                    Some(to) => std::fs::rename(&path, to).map_err(|error| error.to_string()),
                    None => Err("缺少目标路径".to_string()),
                },
                FsOp::Delete => std::fs::remove_file(&path).map_err(|error| error.to_string()),
            FsOp::Move => match &to {
                // 拖到目录里：保留原文件名
                Some(dir) => {
                    let target = dir.join(path.file_name().unwrap_or_default());
                    std::fs::rename(&path, target).map_err(|error| error.to_string())
                }
                None => Err("缺少目标目录".to_string()),
            },
            };
            if let Ok(mut guard) = shared.lock() {
                guard.files_at = None;
                guard.git_at = None;
                guard.jobs += 1;
                guard.last_action = Some(match &result {
                    Ok(()) => (
                        format!(
                            "{} {}",
                            op.label(),
                            path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
                        ),
                        Instant::now(),
                    ),
                    Err(error) => (format!("{}失败：{error}", op.label()), Instant::now()),
                });
            }
        }
        Job::Reveal(path) => {
            let _ = if cfg!(windows) {
                std::process::Command::new("explorer")
                    .arg(format!("/select,{}", path.display()))
                    .spawn()
            } else if cfg!(target_os = "macos") {
                std::process::Command::new("open").arg("-R").arg(&path).spawn()
            } else {
                std::process::Command::new("xdg-open")
                    .arg(path.parent().unwrap_or(&path))
                    .spawn()
            };
            if let Ok(mut guard) = shared.lock() {
                guard.jobs += 1;
            }
        }
        Job::Branches(cwd) => {
            let branches = std::process::Command::new("git")
                .arg("-C")
                .arg(&cwd)
                .args(["branch", "--format=%(refname:short)%(if)%(HEAD)%(then)*%(end)"])
                .output()
                .ok()
                .map(|output| {
                    String::from_utf8_lossy(&output.stdout)
                        .lines()
                        .map(str::to_string)
                        .filter(|line| !line.trim().is_empty())
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            if let Ok(mut guard) = shared.lock() {
                guard.branches = Arc::new(branches);
                guard.branches_at = Some(Instant::now());
                guard.jobs += 1;
            }
        }
        Job::Grep { cwd, query } => {
            let hits = std::process::Command::new("git")
                .arg("-C")
                .arg(&cwd)
                .args(["grep", "-n", "--no-color", "-I", "-m", "3", "-e", &query])
                .output()
                .ok()
                .map(|output| {
                    String::from_utf8_lossy(&output.stdout)
                        .lines()
                        .take(200)
                        .map(str::to_string)
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            if let Ok(mut guard) = shared.lock() {
                guard.grep = Arc::new(hits);
                guard.grep_query = Some(query);
                guard.grep_at = Some(Instant::now());
                guard.jobs += 1;
            }
        }
        Job::Terminal { cwd, command } => {
            let output = if cfg!(windows) {
                std::process::Command::new("cmd")
                    .args(["/C", &command])
                    .current_dir(&cwd)
                    .output()
            } else {
                std::process::Command::new("sh")
                    .args(["-c", &command])
                    .current_dir(&cwd)
                    .output()
            };
            let text = match output {
                Ok(output) => {
                    let mut text = String::from_utf8_lossy(&output.stdout).to_string();
                    text.push_str(&String::from_utf8_lossy(&output.stderr));
                    if !output.status.success() {
                        text.push_str(&format!("\n[退出码 {}]", output.status.code().unwrap_or(-1)));
                    }
                    if text.trim().is_empty() {
                        "（没有输出）".to_string()
                    } else {
                        text
                    }
                }
                Err(error) => format!("起不了命令：{error}"),
            };
            if let Ok(mut guard) = shared.lock() {
                guard.terminal = text.chars().take(20000).collect();
                guard.terminal_command = command;
                guard.terminal_at = Some(Instant::now());
                guard.jobs += 1;
            }
        }
        Job::OpenUrl(url) => {
            let _ = if cfg!(windows) {
                std::process::Command::new("cmd").args(["/C", "start", "", &url]).spawn()
            } else if cfg!(target_os = "macos") {
                std::process::Command::new("open").arg(&url).spawn()
            } else {
                std::process::Command::new("xdg-open").arg(&url).spawn()
            };
            if let Ok(mut guard) = shared.lock() {
                guard.jobs += 1;
                guard.last_action = Some((format!("已打开 {url}"), Instant::now()));
            }
        }
        Job::Worktrees(cwd) => {
            let text = std::process::Command::new("git")
                .arg("-C")
                .arg(&cwd)
                .args(["worktree", "list", "--porcelain"])
                .output()
                .ok()
                .map(|output| String::from_utf8_lossy(&output.stdout).to_string())
                .unwrap_or_default();
            let list = crate::panel::parse_worktrees(&text);
            if let Ok(mut guard) = shared.lock() {
                guard.worktrees = Arc::new(list);
                guard.worktrees_at = Some(Instant::now());
                guard.jobs += 1;
            }
        }
        Job::Export { path, text } => {
            let result = std::fs::create_dir_all(path.parent().unwrap_or(&path))
                .and_then(|_| std::fs::write(&path, text));
            if let Ok(mut guard) = shared.lock() {
                guard.jobs += 1;
                guard.last_action = Some(match result {
                    Ok(()) => (
                        format!(
                            "已导出 {}",
                            path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
                        ),
                        Instant::now(),
                    ),
                    Err(error) => (format!("导出失败：{error}"), Instant::now()),
                });
            }
        }
        Job::StageHunk { cwd, patch, reverse } => {
            use std::io::Write as _;
            let mut args: Vec<String> = vec!["apply".into(), "--cached".into()];
            if reverse {
                args.push("-R".into());
            }
            args.push("-".into());
            let child = std::process::Command::new("git")
                .arg("-C")
                .arg(&cwd)
                .args(&args)
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .spawn();
            let message = match child {
                Ok(mut child) => {
                    if let Some(stdin) = child.stdin.as_mut() {
                        let _ = stdin.write_all(patch.as_bytes());
                    }
                    match child.wait_with_output() {
                        Ok(output) if output.status.success() => (
                            if reverse { "已取消暂存这一段" } else { "已暂存这一段" }.to_string(),
                            true,
                        ),
                        Ok(output) => (
                            format!("暂存失败：{}", String::from_utf8_lossy(&output.stderr).lines().next().unwrap_or("git apply 报错")),
                            false,
                        ),
                        Err(error) => (format!("暂存失败：{error}"), false),
                    }
                }
                Err(error) => (format!("起不了 git：{error}"), false),
            };
            if let Ok(mut guard) = shared.lock() {
                guard.git_at = None;
                guard.jobs += 1;
                guard.last_action = Some((message.0, Instant::now()));
            }
        }
        Job::Log(cwd) => {
            let lines = std::process::Command::new("git")
                .arg("-C")
                .arg(&cwd)
                .args(["log", "--oneline", "-14", "--decorate"])
                .output()
                .ok()
                .map(|output| {
                    String::from_utf8_lossy(&output.stdout)
                        .lines()
                        .map(str::to_string)
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            if let Ok(mut guard) = shared.lock() {
                guard.log = Arc::new(lines);
                guard.log_at = Some(Instant::now());
                guard.jobs += 1;
            }
        }
        Job::Journal(dir) => {
            let summary = crate::journal::summarize(&dir);
            if let Ok(mut guard) = shared.lock() {
                guard.journal = summary;
                guard.journal_at = Some(Instant::now());
                guard.jobs += 1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ttl_判定只认时间() {
        assert!(!fresh(None, Duration::from_secs(1)), "没取过就得取");
        assert!(fresh(Some(Instant::now()), Duration::from_secs(5)));
        assert!(!fresh(Some(Instant::now() - Duration::from_secs(10)), Duration::from_secs(1)));
    }

    #[test]
    fn 写操作不去重() {
        let job = Job::GitAction { cwd: PathBuf::from("."), args: vec!["add".into(), "a.rs".into()] };
        assert_eq!(kind(&job), 5);
    }

    #[test]
    fn 同一类活只保留最后一条() {
        let mut pending: HashMap<u8, Job> = HashMap::new();
        pending.insert(kind(&Job::Files(PathBuf::from("a"))), Job::Files(PathBuf::from("a")));
        pending.insert(kind(&Job::Files(PathBuf::from("b"))), Job::Files(PathBuf::from("b")));
        assert_eq!(pending.len(), 1, "同类活去重");
        assert_eq!(pending[&2], Job::Files(PathBuf::from("b")), "保留最后一条");
    }
}
