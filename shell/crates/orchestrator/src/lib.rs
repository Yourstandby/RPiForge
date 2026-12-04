//! 壳侧 mini-orchestrator。
//!
//! 只解决一件事：让多个 agent 在**互不重叠的工作区**里同时改代码，改完能安全合回主线。
//!
//! 刻意不做的事（Pi 那 561 行 orchestrator 做的事，等真有需要再加）：
//! 调度器、预算控制、失败重试、依赖排序、动态再分配。
//!
//! 三层结构：
//! - [`worktree`]：`git worktree` 隔离。一个任务一棵树、一个分支（`worker/<name>`）
//! - [`worker`]：spawn 一个 `rpi` 子进程（用 core-rpc 的协议层），把 brief 发过去，
//!   事件落 transcript，结束后写 report.md
//! - [`merge`]：`git merge --no-ff`；冲突就 abort 并列出冲突文件——绝不自动解决
//!
//! 为什么是 Rust 而不是搬 Pi 的 JS：壳对内核对的是 pi-rust 的 JSONL RPC
//! （见 docs/contract/kernel-contract.md），Pi 的 orchestrator 说的是另一套协议，
//! 硬接等于给 Tauri 壳再挂一个 Node 运行时。

pub mod merge;
pub mod task;
pub mod worker;
pub mod worktree;

pub use merge::{merge_branch, require_clean};
pub use task::{Task, TaskError};
pub use worker::{run_worker, RunReport, WorkerOptions};

/// 任务根目录（相对仓库根）：`.pi/tasks/<name>/` 放 brief、transcript、report、会话目录。
pub const TASKS_DIR: &str = ".pi/tasks";
/// worktree 根目录：`.pi/worktrees/<name>`（已在 .gitignore 里，不污染工作区）。
pub const WORKTREES_DIR: &str = ".pi/worktrees";

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("任务定义有误：{0}")]
    Task(#[from] TaskError),
    #[error("git 失败（{cmd}）：{detail}")]
    Git { cmd: String, detail: String },
    #[error("内核会话失败：{0}")]
    Rpc(String),
    #[error("io 失败（{path}）：{source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("{0}")]
    Other(String),
}

impl Error {
    pub fn io(path: impl AsRef<std::path::Path>, source: std::io::Error) -> Self {
        Self::Io { path: path.as_ref().display().to_string(), source }
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// 从当前目录往上找仓库根：同时有 Cargo.toml 与 core/pi-rust 的那一层。
pub fn find_repo_root(start: impl AsRef<std::path::Path>) -> Option<std::path::PathBuf> {
    let mut dir = start.as_ref().to_path_buf();
    loop {
        if dir.join("Cargo.toml").is_file() && dir.join("core/pi-rust").is_dir() {
            return Some(dir);
        }
        if !dir.pop() {
            return None;
        }
    }
}

/// 内核二进制：环境变量优先，其次仓库里的 release 产物。
pub fn find_kernel(repo: &std::path::Path) -> Option<std::path::PathBuf> {
    for key in ["PI_RPI_BINARY", "RPI_BINARY_PATH"] {
        if let Ok(value) = std::env::var(key) {
            let path = std::path::PathBuf::from(value);
            if path.is_file() {
                return Some(path);
            }
        }
    }
    for rel in ["core/pi-rust/target/release/rpi.exe", "core/pi-rust/target/release/rpi"] {
        let path = repo.join(rel);
        if path.is_file() {
            return Some(path);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 任务里声明的路径不许重叠() {
        let a = Task::new("a", ["shell/crates/ui"]);
        let b = Task::new("b", ["shell/ui"]);
        assert!(Task::check_disjoint(&[a.clone(), b.clone()]).is_ok());

        let c = Task::new("c", ["shell/crates/ui/src"]);
        let err = Task::check_disjoint(&[a.clone(), c]).unwrap_err();
        assert!(err.to_string().contains("重叠"), "实际：{err}");
    }

    #[test]
    fn 名字会被规整成安全的目录与分支名() {
        let t = Task::new("Tool Bar/Fix #1", ["a"]);
        assert_eq!(t.slug(), "tool-bar-fix-1");
        assert_eq!(t.branch(), "worker/tool-bar-fix-1");
    }

    #[test]
    fn 空路径列表被拒绝() {
        let t = Task::new("x", Vec::<String>::new());
        assert!(t.validate().is_err());
    }

    #[test]
    fn 仓库根能找到自己() {
        let here = std::env::current_dir().expect("cwd");
        let root = find_repo_root(&here).expect("仓库根");
        assert!(root.join("core/pi-rust").is_dir());
    }
}
