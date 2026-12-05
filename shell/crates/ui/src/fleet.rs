//! 壳侧多 agent（fleet / agents / fabric 面板的后端）。
//!
//! 内核没有「子 Agent」命令，但**不需要**：多 agent = 多个 rpi --mode rpc 子进程，
//! 每个跑在自己的 git worktree 里，互不干扰。壳本来就有 core-rpc 客户端，
//! 所以这件事完全可以在壳侧做成真的，而不是画个空壳面板。
//!
//! 一个 worker 的生命周期：
//!   1. git worktree add .worktrees/<id> -b <id>（隔离工作区）
//!   2. spawn rpi（独立 session 目录，不 resume）
//!   3. 发 prompt，收事件，把文本增量拼起来
//!   4. agent_end / 进程退出 → Done / Failed
//!
//! 线程模型与 runtime.rs 一致：每个 worker 一个 std 线程跑 current_thread tokio，
//! 共享状态用 Arc<Mutex<Vec<Worker>>>，绘制线程只读快照。

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use rpiforge_core_rpc::{read_text_delta, LaunchOptions, RpcSession};
use serde_json::json;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Starting,
    Running,
    Done,
    Failed,
}

impl Status {
    pub fn label(self) -> &'static str {
        match self {
            Status::Starting => "启动中",
            Status::Running => "运行中",
            Status::Done => "完成",
            Status::Failed => "失败",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Worker {
    pub id: String,
    pub prompt: String,
    pub worktree: String,
    pub status: Status,
    pub text: String,
    /// 跑完时记一句（失败原因 / 完成提示）
    pub detail: String,
    pub started: Instant,
}

pub fn view_id() -> egui::Id {
    egui::Id::new("rpiforge-fleet-view")
}

/// 面板请求派发 worker（写进临时数据，main 统一执行）
pub fn spawn_id() -> egui::Id {
    egui::Id::new("rpiforge-fleet-spawn")
}

pub struct Fleet {
    workers: Arc<Mutex<Vec<Worker>>>,
    kernel: PathBuf,
    session_root: PathBuf,
    cwd: PathBuf,
    counter: Arc<Mutex<u32>>,
}

impl Fleet {
    pub fn new(kernel: PathBuf, session_root: PathBuf, cwd: PathBuf) -> Self {
        Self {
            workers: Arc::new(Mutex::new(Vec::new())),
            kernel,
            session_root,
            cwd,
            counter: Arc::new(Mutex::new(0)),
        }
    }

    pub fn snapshot(&self) -> Vec<Worker> {
        self.workers.lock().map(|list| list.clone()).unwrap_or_default()
    }

    /// 派一个新 worker。返回 id（失败也在列表里留一条 Failed，方便看原因）。
    pub fn spawn(&self, prompt: String) -> String {
        let index = {
            let mut counter = self.counter.lock().unwrap_or_else(|e| e.into_inner());
            *counter += 1;
            *counter
        };
        let id = format!("w{index}");
        let worktree = self.cwd.join(".worktrees").join(&id);
        if let Ok(mut list) = self.workers.lock() {
            list.insert(
                0,
                Worker {
                    id: id.clone(),
                    prompt: prompt.clone(),
                    worktree: worktree.to_string_lossy().to_string(),
                    status: Status::Starting,
                    text: String::new(),
                    detail: String::new(),
                    started: Instant::now(),
                },
            );
        }

        let workers = self.workers.clone();
        let kernel = self.kernel.clone();
        let session_root = self.session_root.clone();
        let cwd = self.cwd.clone();
        let worker_id = id.clone();
        let _ = std::thread::Builder::new()
            .name(format!("rpiforge-fleet-{id}"))
            .spawn(move || {
                // 1) 独立 worktree（失败就直接 Failed，不要起内核）
                let worktree_add = std::process::Command::new("git")
                    .arg("-C")
                    .arg(&cwd)
                    .args(["worktree", "add", worktree.to_string_lossy().as_ref(), "-b"])
                    .arg(&worker_id)
                    .output();
                match &worktree_add {
                    Ok(output) if output.status.success() => {}
                    Ok(output) => {
                        set_status(
                            &workers,
                            &worker_id,
                            Status::Failed,
                            format!(
                                "worktree 建不出来：{}",
                                String::from_utf8_lossy(&output.stderr).lines().next().unwrap_or("git 报错")
                            ),
                        );
                        return;
                    }
                    Err(error) => {
                        set_status(&workers, &worker_id, Status::Failed, format!("起不了 git：{error}"));
                        return;
                    }
                }

                // 2) 每个 worker 独立 session 目录（互不干扰，也方便单独回放）
                let session_dir = session_root.join("fleet").join(&worker_id);
                let _ = std::fs::create_dir_all(&session_dir);
                let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
                    Ok(runtime) => runtime,
                    Err(error) => {
                        set_status(&workers, &worker_id, Status::Failed, format!("tokio 起不来：{error}"));
                        return;
                    }
                };
                runtime.block_on(async move {
                    let options = LaunchOptions::new(&session_dir, &worktree);
                    let session = match RpcSession::spawn(&kernel, &options).await {
                        Ok(session) => session,
                        Err(error) => {
                            set_status(&workers, &worker_id, Status::Failed, format!("{error}"));
                            return;
                        }
                    };
                    set_status(&workers, &worker_id, Status::Running, String::new());
                    if let Err(error) = session.call(json!({ "type": "prompt", "message": prompt })).await {
                        set_status(&workers, &worker_id, Status::Failed, format!("发 prompt 失败：{error}"));
                        return;
                    }
                    let mut rx = session.subscribe();
                    loop {
                        match rx.recv().await {
                            Ok(value) => {
                                if let Some(delta) = read_text_delta(&value) {
                                    append_text(&workers, &worker_id, &delta);
                                }
                                let kind = value.get("type").and_then(|v| v.as_str()).unwrap_or_default();
                                if kind == "agent_settled" || kind == "agent_end" {
                                    set_status(&workers, &worker_id, Status::Done, String::new());
                                    return;
                                }
                            }
                            Err(_) => {
                                let tail = session.stderr_tail();
                                let line = tail.lines().last().unwrap_or("内核退出").to_string();
                                set_status(&workers, &worker_id, Status::Failed, line);
                                return;
                            }
                        }
                    }
                });
            });
        id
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

#[cfg(test)]
mod tests {
    use super::*;

    fn worker(id: &str) -> Worker {
        Worker {
            id: id.to_string(),
            prompt: String::new(),
            worktree: String::new(),
            status: Status::Starting,
            text: String::new(),
            detail: String::new(),
            started: Instant::now(),
        }
    }

    #[test]
    fn 状态与文本写入都按_id_定位() {
        let workers: Arc<Mutex<Vec<Worker>>> = Arc::new(Mutex::new(vec![worker("w1"), worker("w2")]));
        append_text(&workers, "w2", "hi");
        set_status(&workers, "w2", Status::Failed, "boom".into());
        let list = workers.lock().unwrap();
        assert_eq!(list[0].text, "", "别的 worker 不能被动到");
        assert_eq!(list[1].text, "hi");
        assert_eq!(list[1].status, Status::Failed);
        assert_eq!(list[1].detail, "boom");
    }

    #[test]
    fn 文本超长只保留尾部() {
        let workers: Arc<Mutex<Vec<Worker>>> = Arc::new(Mutex::new(vec![worker("w1")]));
        append_text(&workers, "w1", &"x".repeat(5000));
        let text = workers.lock().unwrap()[0].text.clone();
        assert_eq!(text.chars().count(), 4000);
    }

    #[test]
    fn 状态标签可读() {
        assert_eq!(Status::Running.label(), "运行中");
        assert_eq!(Status::Failed.label(), "失败");
    }
}
