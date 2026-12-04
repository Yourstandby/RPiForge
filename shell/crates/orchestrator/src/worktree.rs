//! git worktree 隔离：一个任务一棵树、一个分支。
//!
//! 不用 stash / 不用切分支：主线 checkout 全程不动，worker 在自己的树里干活。

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::task::Task;
use crate::{Error, Result, WORKTREES_DIR};

fn git(repo: &Path, args: &[&str]) -> Result<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .map_err(|e| Error::io(repo, e))?;
    if !out.status.success() {
        return Err(Error::Git {
            cmd: format!("git {}", args.join(" ")),
            detail: String::from_utf8_lossy(&out.stderr).trim().to_string(),
        });
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

pub fn has_branch(repo: &Path, branch: &str) -> bool {
    git(repo, &["rev-parse", "--verify", "--quiet", &format!("refs/heads/{branch}")]).is_ok()
}

/// 建树并切出一个 worker 分支。分支已存在时复用它（重跑同一个任务不会炸）。
pub fn add(repo: &Path, task: &Task) -> Result<PathBuf> {
    let path = repo.join(WORKTREES_DIR).join(task.slug());
    let branch = task.branch();
    if path.exists() {
        return Err(Error::Other(format!(
            "worktree 已存在：{}（先 clean {} 或手工 git worktree remove）",
            path.display(),
            task.slug()
        )));
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| Error::io(parent, e))?;
    }
    let path_str = path.display().to_string();
    if has_branch(repo, &branch) {
        git(repo, &["worktree", "add", &path_str, &branch])?;
    } else {
        git(repo, &["worktree", "add", "-b", &branch, &path_str, "HEAD"])?;
    }
    Ok(path)
}

pub fn remove(repo: &Path, task: &Task) -> Result<()> {
    let path = repo.join(WORKTREES_DIR).join(task.slug());
    if path.exists() {
        git(repo, &["worktree", "remove", "--force", &path.display().to_string()])?;
    }
    Ok(())
}

/// `git worktree list --porcelain` → (路径, 分支)
pub fn list(repo: &Path) -> Result<Vec<(PathBuf, String)>> {
    let text = git(repo, &["worktree", "list", "--porcelain"])?;
    let mut out = Vec::new();
    let (mut path, mut branch) = (None::<PathBuf>, String::new());
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("worktree ") {
            if let Some(p) = path.take() {
                out.push((p, branch.clone()));
            }
            path = Some(PathBuf::from(rest));
            branch.clear();
        } else if let Some(rest) = line.strip_prefix("branch ") {
            branch = rest.trim_start_matches("refs/heads/").to_string();
        }
    }
    if let Some(p) = path {
        out.push((p, branch));
    }
    Ok(out)
}

/// 删掉 worker 分支（clean --drop-branch 用）。
pub fn delete_branch(repo: &Path, branch: &str) -> Result<()> {
    git(repo, &["branch", "-D", branch]).map(|_| ())
}

/// 分支上有没有主线还没有的提交。
pub fn ahead(repo: &Path, branch: &str) -> Result<usize> {
    let text = git(repo, &["rev-list", "--count", &format!("HEAD..{branch}")])?;
    Ok(text.trim().parse().unwrap_or(0))
}
