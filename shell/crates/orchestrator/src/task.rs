//! 任务定义：一个任务 = 一棵 worktree + 一段自包含 brief + 一组允许改的路径。

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

use crate::{Error, Result, TASKS_DIR};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Task {
    pub name: String,
    /// 分支名，默认 `worker/<slug>`
    #[serde(default)]
    pub branch: Option<String>,
    /// 这个任务允许改的路径（相对仓库根）。两个任务重叠就拒绝启动——
    /// 这是 mini-orchestrator 唯一的硬约束：不重叠才谈得上并行。
    pub paths: Vec<String>,
    /// 给 agent 的完整任务说明。agent 看不到主会话，所以必须自包含。
    #[serde(default)]
    pub brief: String,
    /// 完成后的验证命令。只写进 report 供人执行，不自动跑（避免子 agent 自己给自己打分）。
    #[serde(default)]
    pub verify: Vec<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum TaskError {
    #[error("任务名不能为空")]
    EmptyName,
    #[error("任务 {0} 没有声明 paths：不知道它允许改哪，拒绝启动")]
    NoPaths(String),
    #[error("任务 {left} 与 {right} 的路径重叠：{path}")]
    Overlap { left: String, right: String, path: String },
    #[error("读不到任务文件 {path}：{source}")]
    Read {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("任务文件 {path} 解析失败：{source}")]
    Parse {
        path: String,
        #[source]
        source: serde_json::Error,
    },
}

impl Task {
    pub fn new(name: impl Into<String>, paths: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Self {
            name: name.into(),
            branch: None,
            paths: paths.into_iter().map(Into::into).collect(),
            brief: String::new(),
            verify: Vec::new(),
        }
    }

    pub fn with_brief(mut self, brief: impl Into<String>) -> Self {
        self.brief = brief.into();
        self
    }

    /// 目录名/分支名用：小写、非字母数字折成 `-`、去首尾与连续连字符。
    pub fn slug(&self) -> String {
        let mut out = String::with_capacity(self.name.len());
        let mut last_dash = false;
        for ch in self.name.chars() {
            if ch.is_ascii_alphanumeric() {
                out.push(ch.to_ascii_lowercase());
                last_dash = false;
            } else if !last_dash && !out.is_empty() {
                out.push('-');
                last_dash = true;
            }
        }
        while out.ends_with('-') {
            out.pop();
        }
        if out.is_empty() {
            "task".to_string()
        } else {
            out
        }
    }

    pub fn branch(&self) -> String {
        self.branch.clone().unwrap_or_else(|| format!("worker/{}", self.slug()))
    }

    pub fn validate(&self) -> std::result::Result<(), TaskError> {
        if self.name.trim().is_empty() {
            return Err(TaskError::EmptyName);
        }
        if self.paths.is_empty() {
            return Err(TaskError::NoPaths(self.name.clone()));
        }
        Ok(())
    }

    /// 两个任务的路径集合必须不相交（也不许一个包住另一个）。
    pub fn check_disjoint(tasks: &[Task]) -> std::result::Result<(), TaskError> {
        for (i, left) in tasks.iter().enumerate() {
            left.validate()?;
            for right in tasks.iter().skip(i + 1) {
                for a in &left.paths {
                    for b in &right.paths {
                        if overlaps(a, b) {
                            return Err(TaskError::Overlap {
                                left: left.name.clone(),
                                right: right.name.clone(),
                                path: format!("{a} ∩ {b}"),
                            });
                        }
                    }
                }
            }
        }
        Ok(())
    }

    pub fn dir(&self, repo: &Path) -> PathBuf {
        repo.join(TASKS_DIR).join(self.slug())
    }

    pub fn save(&self, repo: &Path) -> Result<PathBuf> {
        let dir = self.dir(repo);
        std::fs::create_dir_all(&dir).map_err(|e| Error::io(&dir, e))?;
        let path = dir.join("task.json");
        let text = serde_json::to_string_pretty(self).map_err(|e| Error::Other(e.to_string()))?;
        std::fs::write(&path, text + "\n").map_err(|e| Error::io(&path, e))?;
        Ok(path)
    }

    pub fn load(path: &Path) -> std::result::Result<Task, TaskError> {
        let text = std::fs::read_to_string(path).map_err(|source| TaskError::Read {
            path: path.display().to_string(),
            source,
        })?;
        serde_json::from_str(&text).map_err(|source| TaskError::Parse {
            path: path.display().to_string(),
            source,
        })
    }

    /// 任务计划文件：`{"tasks":[...]}` 或直接一个数组。
    pub fn load_plan(path: &Path) -> std::result::Result<Vec<Task>, TaskError> {
        let text = std::fs::read_to_string(path).map_err(|source| TaskError::Read {
            path: path.display().to_string(),
            source,
        })?;
        let value: serde_json::Value = serde_json::from_str(&text).map_err(|source| TaskError::Parse {
            path: path.display().to_string(),
            source,
        })?;
        let array = match value {
            serde_json::Value::Array(items) => items,
            serde_json::Value::Object(mut map) => map
                .remove("tasks")
                .and_then(|v| v.as_array().cloned())
                .ok_or_else(|| TaskError::Parse {
                    path: path.display().to_string(),
                    source: serde_json::Error::io(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "缺少 tasks 数组",
                    )),
                })?,
            _ => {
                return Err(TaskError::Parse {
                    path: path.display().to_string(),
                    source: serde_json::Error::io(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "顶层必须是数组或含 tasks 的对象",
                    )),
                })
            }
        };
        let mut tasks = Vec::with_capacity(array.len());
        for item in array {
            tasks.push(serde_json::from_value(item).map_err(|source| TaskError::Parse {
                path: path.display().to_string(),
                source,
            })?);
        }
        Ok(tasks)
    }
}

fn norm(path: &str) -> String {
    path.trim().trim_end_matches('/').replace('\\', "/")
}

/// 路径重叠：相等，或一个在另一个下面（按路径段比较，避免 `a/bc` 误撞 `a/b`）。
pub fn overlaps(a: &str, b: &str) -> bool {
    let (a, b) = (norm(a), norm(b));
    if a == b {
        return true;
    }
    a.starts_with(&(b.clone() + "/")) || b.starts_with(&(a + "/"))
}
