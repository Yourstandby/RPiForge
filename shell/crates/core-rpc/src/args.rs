//! 内核启动参数。壳只有这一个入口：`rpi --mode rpc --rpc-message-updates snapshot …`。

use std::path::{Component, Path, PathBuf};

/// 实测（rpi 0.36.0）：`--rpc-message-updates` 默认 `compact-deltas`，帧里只有 delta；
/// `snapshot` 才带完整消息。壳要的是后者 —— 前端 reducer 吃完整消息，
/// 让客户端自己累加等于在壳里重写一遍上游的拼装，一旦丢帧就永久错位。
pub const MESSAGE_UPDATES_SNAPSHOT: &str = "snapshot";

#[derive(Debug, Clone)]
pub struct LaunchOptions {
    /// 会话落盘目录。必须显式给：内核缺省是 `<cwd>/.rpi/sessions`，
    /// 等于往用户项目里塞运行时数据。
    pub session_dir: PathBuf,
    /// 固定会话 id：重新打开时靠它找回落盘文件。
    pub session_id: Option<String>,
    /// 接回已有会话：必须位于 `session_dir` 之下，且只认内核自己的 v4 格式。
    pub resume: Option<PathBuf>,
    /// 内核工作目录（用户的被操作项目）。
    pub cwd: PathBuf,
    /// 透传给内核的额外参数。只给冒烟/调试用（例如离线冒烟的 `--api-key`）。
    /// 生产路径别用它塞凭据：命令行参数在进程列表里是明文。
    pub extra_args: Vec<String>,
}

impl LaunchOptions {
    pub fn new(session_dir: impl Into<PathBuf>, cwd: impl Into<PathBuf>) -> Self {
        Self {
            session_dir: session_dir.into(),
            session_id: None,
            resume: None,
            cwd: cwd.into(),
            extra_args: Vec::new(),
        }
    }

    pub fn with_extra_args(mut self, args: impl IntoIterator<Item = String>) -> Self {
        self.extra_args.extend(args);
        self
    }

    pub fn with_session_id(mut self, id: impl Into<String>) -> Self {
        self.session_id = Some(id.into());
        self
    }

    pub fn with_resume(mut self, path: impl Into<PathBuf>) -> Self {
        self.resume = Some(path.into());
        self
    }
}

/// 校验接回路径：`--session` 只认 `--session-dir` 下面的文件。
/// 越界不是「大概不行」，是内核会拒，壳提前说清楚比让用户看内核报错好。
pub fn check_resume(session_dir: &Path, resume: &Path) -> Result<(), String> {
    let normalized = normalize(resume);
    let root = normalize(session_dir);
    if normalized.starts_with(&root) {
        return Ok(());
    }
    Err(format!(
        "接回的会话文件不在会话目录下：{} 不在 {} 之下",
        normalized.display(),
        root.display()
    ))
}

/// 逐段化简 `.` 与 `..`，不做符号链接解析（路径可能还不存在）。
fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

pub fn build_args(options: &LaunchOptions) -> Vec<String> {
    let mut args: Vec<String> = vec![
        "--rpc-message-updates".into(),
        MESSAGE_UPDATES_SNAPSHOT.into(),
        "--mode".into(),
        "rpc".into(),
        "--session-dir".into(),
        options.session_dir.display().to_string(),
    ];
    if let Some(id) = &options.session_id {
        args.push("--session-id".into());
        args.push(id.clone());
    }
    if let Some(path) = &options.resume {
        args.push("--session".into());
        args.push(path.display().to_string());
    }
    args.extend(options.extra_args.iter().cloned());
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options() -> LaunchOptions {
        LaunchOptions::new("/sessions", "/work")
    }

    #[test]
    fn always_rpc_snapshot_with_explicit_session_dir() {
        let args = build_args(&options());
        assert_eq!(
            args,
            vec![
                "--rpc-message-updates",
                "snapshot",
                "--mode",
                "rpc",
                "--session-dir",
                "/sessions"
            ]
        );
    }

    #[test]
    fn session_id_and_resume_are_appended() {
        let options = options()
            .with_session_id("abc")
            .with_resume("/sessions/abc/session.jsonl");
        let args = build_args(&options);
        assert_eq!(&args[args.len() - 4..], &["--session-id", "abc", "--session", "/sessions/abc/session.jsonl"]);
    }

    #[test]
    fn resume_outside_session_dir_is_rejected() {
        let error = check_resume(Path::new("/sessions"), Path::new("/elsewhere/a.jsonl"));
        assert!(error.is_err());
    }

    #[test]
    fn resume_inside_session_dir_is_accepted_even_with_parent_segments() {
        let result = check_resume(
            Path::new("/sessions"),
            Path::new("/sessions/abc/../abc/session.jsonl"),
        );
        assert!(result.is_ok());
    }
}
