//! 合回主线：只在干净 checkout 上合，冲突立刻 abort 并列出冲突文件。
//!
//! 绝不自动解决冲突。冲突意味着两个任务动了同一块代码——那是任务划分错了，
//! 该回去改 brief / paths，而不是让工具猜。

use std::path::Path;
use std::process::Command;

use crate::{Error, Result};

fn git(repo: &Path, args: &[&str]) -> Result<(bool, String, String)> {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .map_err(|e| Error::io(repo, e))?;
    Ok((
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).trim().to_string(),
        String::from_utf8_lossy(&out.stderr).trim().to_string(),
    ))
}

#[derive(Debug, Clone)]
pub struct MergeOutcome {
    pub branch: String,
    pub commit: Option<String>,
    pub changed_files: Vec<String>,
}

/// 主线 checkout 必须干净：有未提交改动时合分支会把两件事搅在一起。
pub fn require_clean(repo: &Path) -> Result<()> {
    let (_, stdout, stderr) = git(repo, &["status", "--porcelain"])?;
    if stdout.trim().is_empty() && !stderr.is_empty() {
        return Err(Error::Git { cmd: "git status --porcelain".into(), detail: stderr });
    }
    if !stdout.trim().is_empty() {
        let head: Vec<&str> = stdout.lines().take(10).collect();
        return Err(Error::Other(format!(
            "主线 checkout 不干净，先提交或 stash：\n{}",
            head.join("\n")
        )));
    }
    Ok(())
}

pub fn merge_branch(repo: &Path, branch: &str) -> Result<MergeOutcome> {
    require_clean(repo)?;
    let (ok, _, stderr) = git(repo, &["merge", "--no-ff", "--no-edit", branch])?;
    if !ok {
        // 先收集冲突文件，再回滚到合并前——半合的树比不合更糟
        let (_, conflicted, _) = git(repo, &["diff", "--name-only", "--diff-filter=U"])?;
        let _ = git(repo, &["merge", "--abort"]);
        let files: Vec<&str> = conflicted.lines().collect();
        return Err(Error::Other(if files.is_empty() {
            format!("合并 {branch} 失败并已回滚：{stderr}")
        } else {
            format!(
                "合并 {branch} 冲突并已回滚，冲突文件：\n  {}\n这通常说明两个任务的 paths 划错了。",
                files.join("\n  ")
            )
        }));
    }
    let (_, head, _) = git(repo, &["rev-parse", "--short", "HEAD"])?;
    let (_, files, _) = git(repo, &["diff", "--name-only", "HEAD^", "HEAD"])?;
    Ok(MergeOutcome {
        branch: branch.to_string(),
        commit: Some(head),
        changed_files: files.lines().map(|s| s.to_string()).collect(),
    })
}
