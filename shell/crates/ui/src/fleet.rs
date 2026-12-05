//! 壳侧多 agent（fleet / agents / fabric 面板的后端）。
//!
//! 内核没有「子 Agent」命令，但不需要：多 agent = 多个 rpi --mode rpc 子进程，
//! 每个跑在自己的 git worktree 里。壳本来就有 core-rpc 客户端，所以这件事能做成真的。
//!
//! 三条边界（2026-12 补齐）：
//!   - 并发上限：同时在跑的 worker 最多 MAX_ACTIVE 个，多余的进队列，有空位自动补上；
//!   - 自动清理：worker 进入终态后执行 git worktree remove --force 与 worktree prune，
//!     磁盘不堆垃圾；清理失败只记在 detail 里，不影响状态；
//!   - 项目登记表：<session_dir>/projects.json 记录参与协作的项目目录，
//!     fabric 面板按项目汇总；派发默认用当前项目。

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use rpiforge_core_rpc::{read_text_delta, LaunchOptions, RpcSession};
use serde_json::json;

/// 同时在跑的 worker 上限（每个都是独立内核进程 + 独立 worktree，别一次开太多）
pub const MAX_ACTIVE: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Queued,
    Starting,
    Running,
    Done,
    Failed,
    /// 用户点了停止
    Stopped,
    /// 用户把排队项取消了
    Cancelled,
}

impl Status {
    pub fn label(self) -> &'static str {
        match self {
            Status::Queued => "排队中",
            Status::Starting => "启动中",
            Status::Running => "运行中",
            Status::Done => "完成",
            Status::Failed => "失败",
            Status::Stopped => "已停止",
            Status::Cancelled => "已取消",
        }
    }

    pub fn is_active(self) -> bool {
        matches!(self, Status::Starting | Status::Running)
    }

    pub fn is_terminal(self) -> bool {
        matches!(self, Status::Done | Status::Failed | Status::Stopped | Status::Cancelled)
    }
}

#[derive(Clone, Debug)]
pub struct Worker {
    pub id: String,
    pub prompt: String,
    pub worktree: String,
    pub project: String,
    pub status: Status,
    pub text: String,
    /// 终态时的一句话（失败原因 / 清理结果）
    pub detail: String,
    pub started: Instant,
}

fn git_run(cwd: &str, args: &[&str]) -> Result<(bool, String, String), String> {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(cwd)
        .args(args)
        .output()
        .map_err(|error| error.to_string())?;
    Ok((
        output.status.success(),
        String::from_utf8_lossy(&output.stdout).to_string(),
        String::from_utf8_lossy(&output.stderr).to_string(),
    ))
}

fn first_line(text: &str) -> String {
    text.lines().next().unwrap_or("git 报错").to_string()
}

/// 把 worker 分支合回当前分支：要求工作区干净，冲突就 **abort 并列出文件**，绝不自动解冲突
/// （与 orchestrator crate 的 merge_branch 同语义，壳不引那层依赖，只做同一件事）。
pub fn merge_branch(cwd: &Path, branch: &str) -> Result<String, String> {
    let cwd = cwd.to_string_lossy().to_string();
    let (ok, dirty, stderr) = git_run(&cwd, &["status", "--porcelain"])?;
    if !ok {
        return Err(crate::itext!("git status 失败：{}", first_line(&stderr)));
    }
    if !dirty.trim().is_empty() {
        return Err("工作区不干净：先提交或 stash。半合的树比不合更糟，所以这里直接拒。".to_string());
    }
    let (merged, _, stderr) = git_run(&cwd, &["merge", "--no-ff", "--no-edit", branch])?;
    if merged {
        return Ok(crate::itext!("已把 {branch} 合回当前分支", branch = branch));
    }
    let (_, conflicts, _) = git_run(&cwd, &["diff", "--name-only", "--diff-filter=U"])?;
    let _ = git_run(&cwd, &["merge", "--abort"]);
    Err(if conflicts.trim().is_empty() {
        format!("合并 {branch} 失败并已回滚：{}", first_line(&stderr))
    } else {
        format!("合并 {branch} 冲突并已回滚；冲突文件：{}", conflicts.trim().replace('\n', " "))
    })
}

pub fn merge_id() -> egui::Id {
    egui::Id::new("rpiforge-fleet-merge")
}

pub fn view_id() -> egui::Id {
    egui::Id::new("rpiforge-fleet-view")
}

pub fn spawn_id() -> egui::Id {
    egui::Id::new("rpiforge-fleet-spawn")
}

/// 面板请求登记当前项目
pub fn register_id() -> egui::Id {
    egui::Id::new("rpiforge-fleet-register")
}

/// 面板的 worker 命令：(worker id, "stop" | "cancel" | "promote")
pub fn command_id() -> egui::Id {
    egui::Id::new("rpiforge-fleet-command")
}

/// 派发目标项目（fabric 面板选中）
pub fn target_id() -> egui::Id {
    egui::Id::new("rpiforge-fleet-target")
}

struct Inner {
    workers: Mutex<Vec<Worker>>,
    /// 队列：(排队 id, prompt, 项目目录)
    queue: Mutex<Vec<(String, String, PathBuf)>>,
    /// 停止信号：worker id → 通道
    stops: Mutex<std::collections::HashMap<String, tokio::sync::mpsc::UnboundedSender<()>>>,
    projects: Mutex<Vec<PathBuf>>,
    counter: Mutex<u32>,
    kernel: PathBuf,
    session_root: PathBuf,
    cwd: PathBuf,
}

#[derive(Clone)]
pub struct Fleet {
    inner: Arc<Inner>,
}

/// 还能不能再起一个（纯函数，单测用）
pub fn has_slot(active: usize) -> bool {
    active < MAX_ACTIVE
}

impl Fleet {
    pub fn new(kernel: PathBuf, session_root: PathBuf, cwd: PathBuf) -> Self {
        let projects_file = session_root
            .parent()
            .map(|dir| dir.join("projects.json"))
            .unwrap_or_else(|| session_root.join("projects.json"));
        let projects = load_projects(&projects_file);
        Self {
            inner: Arc::new(Inner {
                workers: Mutex::new(Vec::new()),
                queue: Mutex::new(Vec::new()),
                stops: Mutex::new(std::collections::HashMap::new()),
                projects: Mutex::new(projects),
                counter: Mutex::new(0),
                kernel,
                session_root,
                cwd,
            }),
        }
    }

    pub fn snapshot(&self) -> Vec<Worker> {
        self.inner.workers.lock().map(|list| list.clone()).unwrap_or_default()
    }

    pub fn queued(&self) -> usize {
        self.inner.queue.lock().map(|queue| queue.len()).unwrap_or(0)
    }

    pub fn projects(&self) -> Vec<PathBuf> {
        self.inner.projects.lock().map(|list| list.clone()).unwrap_or_default()
    }

    pub fn active(&self) -> usize {
        self.snapshot().iter().filter(|worker| worker.status.is_active()).count()
    }

    fn projects_file(&self) -> PathBuf {
        self.inner
            .session_root
            .parent()
            .map(|dir| dir.join("projects.json"))
            .unwrap_or_else(|| self.inner.session_root.join("projects.json"))
    }

    /// 把当前项目登记进表（幂等）
    pub fn register(&self, path: PathBuf) {
        let file = self.projects_file();
        let mut list = load_projects(&file);
        let key = path.to_string_lossy().to_string();
        if !list.iter().any(|item| item.to_string_lossy() == key) {
            list.push(path);
            save_projects(&file, &list);
        }
        if let Ok(mut projects) = self.inner.projects.lock() {
            *projects = list;
        }
    }

    /// 派任务到当前项目
    pub fn spawn(&self, prompt: String) -> String {
        self.spawn_in(prompt, self.inner.cwd.clone())
    }

    /// 派任务到指定项目（fabric 面板的跨项目派发走这里）
    pub fn spawn_in(&self, prompt: String, project: PathBuf) -> String {
        if has_slot(self.active()) {
            self.launch(prompt, project)
        } else {
            let id = {
                let mut counter = self.inner.counter.lock().unwrap_or_else(|e| e.into_inner());
                *counter += 1;
                format!("q{}", *counter)
            };
            if let Ok(mut list) = self.inner.workers.lock() {
                list.insert(
                    0,
                    Worker {
                        id: id.clone(),
                        prompt: prompt.clone(),
                        worktree: String::new(),
                        project: project.to_string_lossy().to_string(),
                        status: Status::Queued,
                        text: String::new(),
                        detail: crate::itext!("排队中（在跑 {} / 上限 {}）", self.active(), MAX_ACTIVE),
                        started: Instant::now(),
                    },
                );
            }
            if let Ok(mut queue) = self.inner.queue.lock() {
                queue.push((id.clone(), prompt, project));
            }
            id
        }
    }

    /// 停止一个在跑的 worker
    pub fn stop(&self, id: &str) {
        let sender = self.inner.stops.lock().ok().and_then(|map| map.get(id).cloned());
        if let Some(sender) = sender {
            let _ = sender.send(());
        }
    }

    /// 取消排队项
    pub fn cancel(&self, id: &str) {
        if let Ok(mut queue) = self.inner.queue.lock() {
            queue.retain(|(queued_id, _, _)| queued_id != id);
        }
        if let Ok(mut list) = self.inner.workers.lock() {
            if let Some(worker) = list.iter_mut().find(|worker| worker.id == id) {
                worker.status = Status::Cancelled;
                worker.detail = "已取消".to_string();
            }
        }
    }

    /// 把排队项提到队首
    pub fn promote(&self, id: &str) {
        if let Ok(mut queue) = self.inner.queue.lock() {
            if let Some(index) = queue.iter().position(|(queued_id, _, _)| queued_id == id) {
                let item = queue.remove(index);
                queue.insert(0, item);
            }
        }
    }

    fn next_id(&self) -> String {
        let mut counter = self.inner.counter.lock().unwrap_or_else(|e| e.into_inner());
        *counter += 1;
        // 带时间戳：上一次跑崩留下的分支/目录不会和这次的撞名（踩过一次）
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        format!("w{}-{}", *counter, stamp)
    }

    fn launch(&self, prompt: String, project: PathBuf) -> String {
        let id = self.next_id();
        let worktree = project.join(".worktrees").join(&id);
        if let Ok(mut list) = self.inner.workers.lock() {
            list.insert(
                0,
                Worker {
                    id: id.clone(),
                    prompt: prompt.clone(),
                    worktree: worktree.to_string_lossy().to_string(),
                    project: project.to_string_lossy().to_string(),
                    status: Status::Starting,
                    text: String::new(),
                    detail: String::new(),
                    started: Instant::now(),
                },
            );
        }

        let fleet = self.clone();
        let worker_id = id.clone();
        let _ = std::thread::Builder::new()
            .name(format!("rpiforge-fleet-{id}"))
            .spawn(move || {
                fleet.run_worker(worker_id, prompt, project, worktree);
            });
        id
    }

    fn run_worker(&self, worker_id: String, prompt: String, project: PathBuf, worktree: PathBuf) {
        // 先清残留：同名目录 / 同名分支（上次跑崩留下的）
        let _ = std::process::Command::new("git")
            .arg("-C")
            .arg(&project)
            .args(["worktree", "remove", "--force", worktree.to_string_lossy().as_ref()])
            .output();
        let _ = std::process::Command::new("git")
            .arg("-C")
            .arg(&project)
            .args(["branch", "-D", &worker_id])
            .output();
        let add = std::process::Command::new("git")
            .arg("-C")
            .arg(&project)
            .args(["worktree", "add", worktree.to_string_lossy().as_ref(), "-b"])
            .arg(&worker_id)
            .output();
        match &add {
            Ok(output) if output.status.success() => {}
            Ok(output) => {
                let message = String::from_utf8_lossy(&output.stderr)
                    .lines()
                    .next()
                    .unwrap_or("git 报错")
                    .to_string();
                self.finish(&worker_id, Status::Failed, crate::itext!("worktree 建不出来：{message}", message = message));
                return;
            }
            Err(error) => {
                self.finish(&worker_id, Status::Failed, crate::itext!("起不了 git：{error}", error = error));
                return;
            }
        }

        let session_dir = self.inner.session_root.join(&worker_id);
        let _ = std::fs::create_dir_all(&session_dir);
        let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
            Ok(runtime) => runtime,
            Err(error) => {
                self.finish(&worker_id, Status::Failed, crate::itext!("tokio 起不来：{error}", error = error));
                return;
            }
        };
        let kernel = self.inner.kernel.clone();
        let fleet = self.clone();
        let task_id = worker_id.clone();
        // 注意：先让 async 块返回 (状态, 说明) 并**把 session 丢掉**，再收尾清理 worktree。
        // 否则内核子进程还占着工作目录（Windows 上 remove 会 Permission denied）。
        let outcome: (Status, String) = runtime.block_on(async move {
            let options = LaunchOptions::new(&session_dir, &worktree);
            let session = match RpcSession::spawn(&kernel, &options).await {
                Ok(session) => session,
                Err(error) => return (Status::Failed, format!("{error}")),
            };
            fleet.set_status(&task_id, Status::Running, String::new());
            if let Err(error) = session.call(json!({ "type": "prompt", "message": prompt })).await {
                return (Status::Failed, crate::itext!("发 prompt 失败：{error}", error = error));
            }
            let (stop_tx, mut stop_rx) = tokio::sync::mpsc::unbounded_channel::<()>();
            if let Ok(mut map) = fleet.inner.stops.lock() {
                map.insert(task_id.clone(), stop_tx);
            }
            let mut rx = session.subscribe();
            let outcome = loop {
                tokio::select! {
                    _ = stop_rx.recv() => {
                        let _ = session.call(json!({ "type": "abort" })).await;
                        let _ = session.call(json!({ "type": "stop" })).await;
                        break (Status::Stopped, "已按用户要求停止".to_string());
                    }
                    incoming = rx.recv() => match incoming {
                        Ok(value) => {
                            if let Some(delta) = read_text_delta(&value) {
                                fleet.append_text(&task_id, &delta);
                            }
                            let kind = value.get("type").and_then(|v| v.as_str()).unwrap_or_default();
                            if kind == "agent_settled" || kind == "agent_end" {
                                break (Status::Done, String::new());
                            }
                        }
                        Err(_) => {
                            let tail = session.stderr_tail();
                            let line = tail.lines().last().unwrap_or("内核退出").to_string();
                            break (Status::Failed, line);
                        }
                    },
                }
            };
            // 收尾：让内核子进程先退出（Drop 里的 abort 需要 runtime 还活着才杀得掉进程，
            // 否则 Windows 上它占着 worktree 目录，git worktree remove 会 Permission denied）
            let _ = session.call(json!({ "type": "stop" })).await;
            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
            outcome
        });
        // 这里 session 已经 drop（子进程随之收尾），再清理 worktree 才删得掉
        std::thread::sleep(std::time::Duration::from_millis(150));
        self.finish(&worker_id, outcome.0, outcome.1);
    }

    fn set_status(&self, id: &str, status: Status, detail: String) {
        if let Ok(mut list) = self.inner.workers.lock() {
            if let Some(worker) = list.iter_mut().find(|worker| worker.id == id) {
                worker.status = status;
                if !detail.is_empty() {
                    worker.detail = detail;
                }
            }
        }
    }

    fn append_text(&self, id: &str, delta: &str) {
        if let Ok(mut list) = self.inner.workers.lock() {
            if let Some(worker) = list.iter_mut().find(|worker| worker.id == id) {
                worker.text.push_str(delta);
                if worker.text.chars().count() > 4000 {
                    let chars: Vec<char> = worker.text.chars().collect();
                    worker.text = chars[chars.len() - 4000..].iter().collect();
                }
            }
        }
    }

    /// 在 worker 的 worktree 里把改动提交到它的分支（消息带任务摘要与终态）。
    fn commit_work(&self, worktree: &str, id: &str, status: Status) -> Option<String> {
        let prompt = self
            .inner
            .workers
            .lock()
            .ok()
            .and_then(|list| list.iter().find(|worker| worker.id == id).map(|worker| worker.prompt.clone()))
            .unwrap_or_default();
        let (ok, dirty, stderr) = git_run(worktree, &["status", "--porcelain"]).ok()?;
        if !ok {
            return Some(crate::itext!("提交失败：{}", first_line(&stderr)));
        }
        if dirty.trim().is_empty() {
            return Some("没有改动，分支与主线一致".to_string());
        }
        let _ = git_run(worktree, &["add", "-A"]);
        let summary: String = prompt.lines().next().unwrap_or("").chars().take(60).collect();
        let message = format!("worker {id}（{}）：{summary}", status.label());
        match git_run(worktree, &["commit", "--no-verify", "-m", &message]) {
            Ok((true, _, _)) => Some(crate::itext!("改动已提交到分支 {id}（可合并）", id = id)),
            Ok((false, _, stderr)) => Some(crate::itext!("提交失败：{}", first_line(&stderr))),
            Err(error) => Some(crate::itext!("提交失败：{error}", error = error)),
        }
    }

    /// 收尾：终态 + 自动清理 worktree + 从队列补下一个
    fn finish(&self, id: &str, status: Status, detail: String) {
        let mut cleanup = String::new();
        let worktree = self
            .inner
            .workers
            .lock()
            .ok()
            .and_then(|list| list.iter().find(|worker| worker.id == id).map(|worker| worker.worktree.clone()))
            .unwrap_or_default();
        // 成果不能跟着 worktree 一起删：先把改动提交到 worker 分支，再清目录。
        // 之前直接 remove --force，等于 worker 干完活、成果当场蒸发（分支上没有任何提交）。
        if !worktree.is_empty() && Path::new(&worktree).exists() {
            if let Some(note) = self.commit_work(&worktree, id, status) {
                cleanup = note;
            }
            let removed = std::process::Command::new("git")
                .arg("-C")
                .arg(&self.inner.cwd)
                .args(["worktree", "remove", "--force", &worktree])
                .output();
            let _ = std::process::Command::new("git")
                .arg("-C")
                .arg(&self.inner.cwd)
                .args(["worktree", "prune"])
                .output();
            match removed {
                Ok(output) if output.status.success() => cleanup = "worktree 已清理".to_string(),
                Ok(output) => {
                    cleanup = crate::itext!("worktree 没清掉：{}",
                        String::from_utf8_lossy(&output.stderr).lines().next().unwrap_or("git 报错")
                    )
                }
                Err(error) => cleanup = crate::itext!("worktree 没清掉：{error}", error = error),
            }
        }
        if let Ok(mut map) = self.inner.stops.lock() {
            map.remove(id);
        }
        if let Ok(mut list) = self.inner.workers.lock() {
            if let Some(worker) = list.iter_mut().find(|worker| worker.id == id) {
                worker.status = status;
                worker.detail = match (detail.is_empty(), cleanup.is_empty()) {
                    (true, true) => String::new(),
                    (true, false) => cleanup.clone(),
                    (false, true) => detail.clone(),
                    (false, false) => crate::itext!("{detail}；{cleanup}", detail = detail, cleanup = cleanup),
                };
            }
        }
        self.drain_queue();
    }

    /// 有空位就把队列里的下一个提上来
    fn drain_queue(&self) {
        loop {
            if !has_slot(self.active()) {
                return;
            }
            let next = self.inner.queue.lock().ok().and_then(|mut queue| {
                if queue.is_empty() {
                    None
                } else {
                    Some(queue.remove(0))
                }
            });
            let Some((_queued_id, prompt, project)) = next else { return };
            if let Ok(mut list) = self.inner.workers.lock() {
                list.retain(|worker| worker.status != Status::Queued);
            }
            self.launch(prompt, project);
        }
    }
}

fn set_status(workers: &Arc<Mutex<Vec<Worker>>>, id: &str, status: Status, detail: String) {
    if let Ok(mut list) = workers.lock() {
        if let Some(worker) = list.iter_mut().find(|worker| worker.id == id) {
            worker.status = status;
            if !detail.is_empty() {
                worker.detail = detail;
            }
        }
    }
}

fn append_text(workers: &Arc<Mutex<Vec<Worker>>>, id: &str, delta: &str) {
    if let Ok(mut list) = workers.lock() {
        if let Some(worker) = list.iter_mut().find(|worker| worker.id == id) {
            worker.text.push_str(delta);
            if worker.text.chars().count() > 4000 {
                let chars: Vec<char> = worker.text.chars().collect();
                worker.text = chars[chars.len() - 4000..].iter().collect();
            }
        }
    }
}

pub fn load_projects(file: &Path) -> Vec<PathBuf> {
    std::fs::read_to_string(file)
        .ok()
        .and_then(|text| serde_json::from_str::<Vec<String>>(&text).ok())
        .map(|list| list.into_iter().map(PathBuf::from).collect())
        .unwrap_or_default()
}

pub fn save_projects(file: &Path, list: &[PathBuf]) {
    let values: Vec<String> = list.iter().map(|path| path.to_string_lossy().to_string()).collect();
    if let Ok(text) = serde_json::to_string_pretty(&values) {
        if let Some(parent) = file.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(file, text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn worker(id: &str, status: Status) -> Worker {
        Worker {
            id: id.to_string(),
            prompt: String::new(),
            worktree: String::new(),
            project: String::new(),
            status,
            text: String::new(),
            detail: String::new(),
            started: Instant::now(),
        }
    }

    #[test]
    fn 状态覆盖停止与取消() {
        assert!(Status::Stopped.is_terminal() && Status::Cancelled.is_terminal());
        assert_eq!(Status::Stopped.label(), "已停止");
        assert_eq!(Status::Cancelled.label(), "已取消");
    }

    #[test]
    fn 并发上限判定() {
        assert!(has_slot(0));
        assert!(has_slot(MAX_ACTIVE - 1));
        assert!(!has_slot(MAX_ACTIVE), "到上限就不该再起");
    }

    #[test]
    fn 状态分类() {
        assert!(!Status::Queued.is_active());
        assert!(Status::Running.is_active());
        assert!(Status::Done.is_terminal() && Status::Failed.is_terminal());
        assert!(!Status::Starting.is_terminal());
        assert_eq!(Status::Queued.label(), "排队中");
    }

    #[test]
    fn 状态与文本写入都按_id_定位() {
        let workers: Arc<Mutex<Vec<Worker>>> =
            Arc::new(Mutex::new(vec![worker("w1", Status::Starting), worker("w2", Status::Starting)]));
        append_text(&workers, "w2", "hi");
        set_status(&workers, "w2", Status::Failed, "boom".into());
        let list = workers.lock().unwrap();
        assert_eq!(list[0].text, "", "别的 worker 不能被动到");
        assert_eq!(list[1].text, "hi");
        assert_eq!(list[1].status, Status::Failed);
    }

    #[test]
    fn 文本超长只保留尾部() {
        let workers: Arc<Mutex<Vec<Worker>>> = Arc::new(Mutex::new(vec![worker("w1", Status::Running)]));
        append_text(&workers, "w1", &"x".repeat(5000));
        assert_eq!(workers.lock().unwrap()[0].text.chars().count(), 4000);
    }

    #[test]
    fn 项目登记表能存能读() {
        let dir = std::env::temp_dir().join("rpiforge-projects-test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("projects.json");
        assert!(load_projects(&file).is_empty(), "没有文件时是空表");
        save_projects(&file, &[PathBuf::from("/a"), PathBuf::from("/b")]);
        let loaded = load_projects(&file);
        assert_eq!(loaded, vec![PathBuf::from("/a"), PathBuf::from("/b")]);
        save_projects(&file, &loaded);
        assert_eq!(load_projects(&file).len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod merge_tests {
    use super::merge_branch;

    fn git(dir: &std::path::Path, args: &[&str]) -> (bool, String) {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .output()
            .expect("git 起不来");
        (out.status.success(), String::from_utf8_lossy(&out.stdout).to_string())
    }

    #[test]
    fn 合并要干净工作区_成功与冲突都照实报() {
        let dir = std::env::temp_dir().join(format!("rpiforge-merge-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        git(&dir, &["init", "-q"]);
        git(&dir, &["config", "user.email", "test@example.com"]);
        git(&dir, &["config", "user.name", "test"]);
        std::fs::write(dir.join("a.txt"), "1").unwrap();
        git(&dir, &["add", "-A"]);
        git(&dir, &["commit", "-q", "-m", "base"]);
        let (_, base) = git(&dir, &["rev-parse", "--abbrev-ref", "HEAD"]);
        let base = base.trim().to_string();

        // worker 分支：改 a.txt 并提交（等价于 commit_work 干的事）
        git(&dir, &["checkout", "-q", "-b", "worker"]);
        std::fs::write(dir.join("a.txt"), "2").unwrap();
        git(&dir, &["add", "-A"]);
        git(&dir, &["commit", "-q", "-m", "worker 改动"]);
        git(&dir, &["checkout", "-q", &base]);

        assert!(merge_branch(&dir, "worker").unwrap().contains("worker"));
        assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "2");

        // 脏工作区：直接拒，不动仓库
        std::fs::write(dir.join("a.txt"), "dirty").unwrap();
        let error = merge_branch(&dir, "worker").unwrap_err();
        assert!(error.contains("工作区不干净"), "{error}");
        git(&dir, &["checkout", "-q", "--", "a.txt"]);

        // 冲突：两边都改同一行 → abort 回滚，并列文件
        git(&dir, &["checkout", "-q", "-b", "worker2"]);
        std::fs::write(dir.join("a.txt"), "worker2").unwrap();
        git(&dir, &["add", "-A"]);
        git(&dir, &["commit", "-q", "-m", "w2"]);
        git(&dir, &["checkout", "-q", &base]);
        std::fs::write(dir.join("a.txt"), "main-side").unwrap();
        git(&dir, &["add", "-A"]);
        git(&dir, &["commit", "-q", "-m", "main-side"]);
        let error = merge_branch(&dir, "worker2").unwrap_err();
        assert!(error.contains("冲突") && error.contains("a.txt"), "{error}");
        // 回滚过：文件仍是主线那份，且没有残留 MERGE_HEAD
        assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "main-side");
        assert!(!dir.join(".git").join("MERGE_HEAD").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
