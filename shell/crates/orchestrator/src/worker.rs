//! 一个任务一个子 agent：在它自己的 worktree 里 spawn 一个 rpi，把 brief 发过去，
//! 事件落 transcript，结束后写 report.md。
//!
//! 完成判定刻意保守：**默认靠「安静了」**（idle 超时），而不是靠某个 end 事件——
//! 猜错事件名会提前收工，留下一半的活。要精确判定就用 --stop-on <eventType> 显式指定。

use std::io::Write;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use rpiforge_core_rpc::{read_text_delta, LaunchOptions, RpcSession};
use serde_json::{json, Value};

use crate::task::Task;
use crate::{worktree, Error, Result};

/// markdown 代码围栏（三个反引号）。用转义写，省得源码里出现裸反引号。
const FENCE: &str = "\u{60}\u{60}\u{60}";

#[derive(Debug, Clone)]
pub struct WorkerOptions {
    pub repo: PathBuf,
    pub kernel: PathBuf,
    pub task: Task,
    /// 多久没有事件就算它干完了
    pub idle: Duration,
    /// 硬上限
    pub max_wall: Duration,
    /// 命中这些事件类型就收工（默认空：只用 idle 超时）
    pub stop_on: Vec<String>,
}

impl WorkerOptions {
    pub fn new(repo: impl Into<PathBuf>, kernel: impl Into<PathBuf>, task: Task) -> Self {
        Self {
            repo: repo.into(),
            kernel: kernel.into(),
            task,
            idle: Duration::from_secs(90),
            max_wall: Duration::from_secs(30 * 60),
            stop_on: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopReason {
    /// 安静了 idle 秒
    Idle,
    /// 撞到 max_wall
    MaxWall,
    /// 命中 stop_on 里的事件
    Event,
    /// 内核进程退出（事件通道关闭）
    SessionClosed,
}

impl StopReason {
    pub fn as_str(self) -> &'static str {
        match self {
            StopReason::Idle => "idle",
            StopReason::MaxWall => "max_wall",
            StopReason::Event => "event",
            StopReason::SessionClosed => "session_closed",
        }
    }
}

#[derive(Debug, Clone)]
pub struct RunReport {
    pub task: String,
    pub branch: String,
    pub worktree: PathBuf,
    pub report_path: PathBuf,
    pub transcript_path: PathBuf,
    pub events: usize,
    pub elapsed: Duration,
    pub stop: StopReason,
    pub answer: String,
}

/// 跑一个任务。worktree 留在原地不动：人要自己看 diff、自己 merge。
pub async fn run_worker(opts: WorkerOptions) -> Result<RunReport> {
    let task = opts.task.clone();
    task.validate()?;
    let dir = task.dir(&opts.repo);
    std::fs::create_dir_all(&dir).map_err(|e| Error::io(&dir, e))?;
    task.save(&opts.repo)?;
    let brief_path = dir.join("brief.md");
    std::fs::write(&brief_path, &task.brief).map_err(|e| Error::io(&brief_path, e))?;

    let worktree = worktree::add(&opts.repo, &task)?;
    let branch = task.branch();

    let session_dir = dir.join("session");
    std::fs::create_dir_all(&session_dir).map_err(|e| Error::io(&session_dir, e))?;
    let launch = LaunchOptions::new(&session_dir, &worktree);

    let started = Instant::now();
    let session = RpcSession::spawn(&opts.kernel, &launch)
        .await
        .map_err(|e| Error::Rpc(e.to_string()))?;
    if !session.supports_command("prompt") {
        return Err(Error::Rpc("内核没自报 prompt 能力".into()));
    }

    let mut rx = session.subscribe();
    let transcript_path = dir.join("transcript.jsonl");
    let mut transcript = std::fs::File::create(&transcript_path).map_err(|e| Error::io(&transcript_path, e))?;

    // brief 必须自包含：agent 看不到主会话，路径、目标、验收标准都得在里边。
    // prompt 被拒（没凭据、内核崩）也要留一份报告——否则 worktree 建了、人却不知道为什么停。
    if let Err(error) = session.call(json!({ "type": "prompt", "message": task.brief })).await {
        let report_path = dir.join("report.md");
        let text = format!(
            "# 任务报告：{}\n\n内核拒绝了 prompt：{error}\n\n内核 stderr 尾部：\n{}\n",
            task.name,
            session.stderr_tail()
        );
        let _ = std::fs::write(&report_path, text);
        return Err(Error::Rpc(error.to_string()));
    }

    let mut events = 0usize;
    let mut answer = String::new();
    let stop = loop {
        if started.elapsed() > opts.max_wall {
            break StopReason::MaxWall;
        }
        match tokio::time::timeout(opts.idle, rx.recv()).await {
            Ok(Ok(value)) => {
                events += 1;
                let _ = writeln!(transcript, "{value}");
                if let Some(delta) = read_text_delta(&value) {
                    answer.push_str(&delta);
                }
                if hits(&value, &opts.stop_on) {
                    break StopReason::Event;
                }
            }
            Ok(Err(_)) => break StopReason::SessionClosed,
            Err(_) => break StopReason::Idle,
        }
    };
    let elapsed = started.elapsed();
    let stderr_tail = session.stderr_tail();

    let report_path = dir.join("report.md");
    let report = render_report(&task, &branch, &worktree, stop, elapsed, events, &answer, &stderr_tail);
    std::fs::write(&report_path, report).map_err(|e| Error::io(&report_path, e))?;

    Ok(RunReport {
        task: task.name.clone(),
        branch,
        worktree,
        report_path,
        transcript_path,
        events,
        elapsed,
        stop,
        answer,
    })
}

fn hits(value: &Value, stop_on: &[String]) -> bool {
    if stop_on.is_empty() {
        return false;
    }
    let kind = value
        .get("type")
        .or_else(|| value.get("eventType"))
        .and_then(|v| v.as_str())
        .unwrap_or_default();
    stop_on.iter().any(|want| want == kind)
}

fn tail(text: &str, max: usize) -> &str {
    if text.len() <= max {
        return text;
    }
    let mut cut = text.len() - max;
    while cut < text.len() && !text.is_char_boundary(cut) {
        cut += 1;
    }
    &text[cut..]
}

#[allow(clippy::too_many_arguments)]
fn render_report(
    task: &Task,
    branch: &str,
    worktree: &std::path::Path,
    stop: StopReason,
    elapsed: Duration,
    events: usize,
    answer: &str,
    stderr_tail: &str,
) -> String {
    let mut out = String::new();
    out.push_str(&format!("# 任务报告：{}\n\n", task.name));
    out.push_str(&format!("- 分支：{branch}\n"));
    out.push_str(&format!("- worktree：{}\n", worktree.display()));
    out.push_str(&format!("- 允许改的路径：{}\n", task.paths.join("、")));
    out.push_str(&format!(
        "- 耗时：{:.1}s，事件 {} 条，停止原因：**{}**\n",
        elapsed.as_secs_f64(),
        events,
        stop.as_str()
    ));
    if !task.verify.is_empty() {
        out.push_str("\n## 待人工执行的验证\n\n");
        for cmd in &task.verify {
            out.push_str(&format!("    {cmd}\n"));
        }
    }
    out.push_str(&format!("\n## agent 最后输出（尾部 4k）\n\n{FENCE}\n"));
    out.push_str(tail(answer, 4000));
    out.push_str(&format!("\n{FENCE}\n"));
    if !stderr_tail.is_empty() {
        out.push_str(&format!("\n## 内核 stderr 尾部\n\n{FENCE}\n"));
        out.push_str(tail(stderr_tail, 2000));
        out.push_str(&format!("\n{FENCE}\n"));
    }
    out.push_str(&format!(
        "\n## 下一步\n\n    git -C . diff HEAD...{branch} --stat\n    rpiforge-orchestrator merge {}\n",
        task.slug()
    ));
    out
}
