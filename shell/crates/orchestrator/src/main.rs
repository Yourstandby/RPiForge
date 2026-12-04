//! 命令行入口。刻意用最小参数解析（不引 clap）：子命令就五个，依赖越少越好。
//!
//!   rpiforge-orchestrator plan   --tasks plan.json
//!   rpiforge-orchestrator spawn  --name toolbar --tasks plan.json [--idle-sec 90] [--max-min 30] [--stop-on agent_end]
//!   rpiforge-orchestrator spawn  --name toolbar --paths shell/crates/ui --brief brief.md
//!   rpiforge-orchestrator status
//!   rpiforge-orchestrator merge  toolbar
//!   rpiforge-orchestrator clean  toolbar

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use rpiforge_orchestrator::merge::merge_branch;
use rpiforge_orchestrator::task::Task;
use rpiforge_orchestrator::worker::{run_worker, WorkerOptions};
use rpiforge_orchestrator::{find_kernel, find_repo_root, worktree};

struct Args {
    flags: HashMap<String, String>,
    positional: Vec<String>,
    /// 子命令名，load_task 用它区分「要不要任务定义」
    mode: String,
}

impl Args {
    fn parse(argv: &[String]) -> Self {
        let mut flags = HashMap::new();
        let mut positional = Vec::new();
        let mut i = 0;
        while i < argv.len() {
            let arg = &argv[i];
            if let Some(key) = arg.strip_prefix("--") {
                match argv.get(i + 1) {
                    Some(value) if !value.starts_with("--") => {
                        flags.insert(key.to_string(), value.clone());
                        i += 2;
                    }
                    _ => {
                        flags.insert(key.to_string(), "1".to_string());
                        i += 1;
                    }
                }
            } else {
                positional.push(arg.clone());
                i += 1;
            }
        }
        Self { flags, positional, mode: String::new() }
    }

    fn get(&self, key: &str) -> Option<&str> {
        self.flags.get(key).map(|s| s.as_str())
    }

    fn num(&self, key: &str, default: u64) -> u64 {
        self.get(key).and_then(|v| v.parse().ok()).unwrap_or(default)
    }

    fn list(&self, key: &str) -> Vec<String> {
        self.get(key)
            .map(|v| v.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect())
            .unwrap_or_default()
    }
}

fn repo(args: &Args) -> Result<PathBuf, String> {
    if let Some(path) = args.get("repo") {
        return Ok(PathBuf::from(path));
    }
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    find_repo_root(&cwd).ok_or_else(|| "找不到仓库根（要有 Cargo.toml 与 core/pi-rust）。用 --repo 指定。".to_string())
}

fn load_task(repo: &std::path::Path, args: &Args, name: &str) -> Result<Task, String> {
    if let Some(plan) = args.get("tasks") {
        let tasks = Task::load_plan(&PathBuf::from(plan)).map_err(|e| e.to_string())?;
        return tasks
            .into_iter()
            .find(|t| t.slug() == name || t.name == name)
            .ok_or_else(|| format!("任务计划里没有 {name}"));
    }
    // 没有计划文件：优先读已经落盘的任务定义（merge/clean 用得到）
    let saved = repo.join(rpiforge_orchestrator::TASKS_DIR).join(name).join("task.json");
    if saved.is_file() && args.get("paths").is_none() {
        return Task::load(&saved).map_err(|e| e.to_string());
    }
    // merge/clean 只需要 slug 与分支名：任务定义没落盘时按默认分支推出来，别硬要求 --paths
    if matches!(args.mode.as_str(), "merge" | "clean") {
        return Ok(Task::new(name, ["."]));
    }
    let paths = args.list("paths");
    if paths.is_empty() {
        return Err("缺 --paths（这个任务允许改哪些路径）".into());
    }
    let brief = match args.get("brief") {
        Some(path) => std::fs::read_to_string(path)
            .map_err(|e| format!("读不到 brief 文件 {path}：{e}（要直接给文字用 --brief-text）"))?,
        None => args.get("brief-text").unwrap_or("").to_string(),
    };
    let mut task = Task::new(name, paths).with_brief(brief);
    task.verify = args.list("verify-cmd");
    Ok(task)
}

#[tokio::main]
async fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let Some(command) = argv.first().cloned() else {
        usage();
        return ExitCode::from(2);
    };
    let mut args = Args::parse(&argv[1..]);
    args.mode = command.clone();
    match run(&command, &args).await {
        Ok(code) => code,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}

async fn run(command: &str, args: &Args) -> Result<ExitCode, String> {
    let repo = repo(args)?;
    match command {
        "plan" => {
            let path = args.get("tasks").ok_or("plan 需要 --tasks <plan.json>")?;
            let tasks = Task::load_plan(&PathBuf::from(path)).map_err(|e| e.to_string())?;
            Task::check_disjoint(&tasks).map_err(|e| e.to_string())?;
            println!("计划通过：{} 个任务，路径互不重叠", tasks.len());
            for task in &tasks {
                println!(
                    "  {:<20} 分支 {:<28} 路径 {}",
                    task.slug(),
                    task.branch(),
                    task.paths.join("、")
                );
            }
            Ok(ExitCode::SUCCESS)
        }
        "spawn" => {
            let name = args.get("name").ok_or("spawn 需要 --name")?;
            let task = load_task(&repo, args, name)?;
            task.validate().map_err(|e| e.to_string())?;
            let kernel = match args.get("kernel") {
                Some(path) => PathBuf::from(path),
                None => find_kernel(&repo).ok_or(
                    "找不到内核二进制：设 PI_RPI_BINARY，或先 cargo build --release -p rpi-cli",
                )?,
            };
            let mut options = WorkerOptions::new(&repo, &kernel, task);
            options.idle = Duration::from_secs(args.num("idle-sec", 90));
            options.max_wall = Duration::from_secs(args.num("max-min", 30) * 60);
            options.stop_on = args.list("stop-on");
            let report = run_worker(options).await.map_err(|e| e.to_string())?;
            println!(
                "任务 {} 结束：{} 条事件，{:.1}s，停止原因 {}",
                report.task,
                report.events,
                report.elapsed.as_secs_f64(),
                report.stop.as_str()
            );
            println!("  分支 {}  worktree {}", report.branch, report.worktree.display());
            println!("  报告 {}", report.report_path.display());
            Ok(ExitCode::SUCCESS)
        }
        "status" => {
            let entries = worktree::list(&repo).map_err(|e| e.to_string())?;
            println!("worktree（{} 棵）：", entries.len());
            for (path, branch) in entries {
                let name = branch.strip_prefix("worker/").unwrap_or(&branch);
                let ahead = if branch.starts_with("worker/") {
                    worktree::ahead(&repo, &branch).unwrap_or(0)
                } else {
                    0
                };
                let report = repo.join(rpiforge_orchestrator::TASKS_DIR).join(name).join("report.md");
                println!(
                    "  {:<28} {:<12} 领先主线 {} 个提交  报告 {}",
                    path.display().to_string(),
                    if branch.is_empty() { "-" } else { &branch },
                    ahead,
                    if report.is_file() { "有" } else { "无" }
                );
            }
            Ok(ExitCode::SUCCESS)
        }
        "merge" => {
            let name = args.positional.first().ok_or("merge 需要任务名")?;
            let task = load_task(&repo, args, name)?;
            let outcome = merge_branch(&repo, &task.branch()).map_err(|e| e.to_string())?;
            println!(
                "已合并 {} → {}（{} 个文件）",
                outcome.branch,
                outcome.commit.unwrap_or_default(),
                outcome.changed_files.len()
            );
            for file in outcome.changed_files.iter().take(20) {
                println!("  {file}");
            }
            Ok(ExitCode::SUCCESS)
        }
        "clean" => {
            let name = args.positional.first().ok_or("clean 需要任务名")?;
            let task = load_task(&repo, args, name)?;
            worktree::remove(&repo, &task).map_err(|e| e.to_string())?;
            if args.get("drop-branch").is_some() {
                match worktree::delete_branch(&repo, &task.branch()) {
                    Ok(()) => println!("已删除分支 {}", task.branch()),
                    Err(e) => eprintln!("删分支失败（worktree 已移除）：{e}"),
                }
            }
            println!("已移除 worktree：{}", repo.join(rpiforge_orchestrator::WORKTREES_DIR).join(task.slug()).display());
            Ok(ExitCode::SUCCESS)
        }
        other => {
            eprintln!("未知子命令 {other}");
            usage();
            Ok(ExitCode::from(2))
        }
    }
}

fn usage() {
    let lines = [
        "rpiforge-orchestrator <plan|spawn|status|merge|clean> [选项]",
        "",
        "一个任务 = 一棵 git worktree + 一个 rpi 子 agent + 一份 report.md。",
        "硬约束：并行任务的 paths 不许重叠（plan 子命令先验证）。",
        "",
        "plan   --tasks <plan.json>                       校验路径不重叠并打印计划",
        "spawn  --name <n> (--tasks <plan.json> | --paths a,b --brief f.md)",
        "         [--idle-sec 90] [--max-min 30] [--stop-on eventType,...]",
        "status                                           列出 worktree 与领先提交数",
        "merge  <name>                                    合回主线，冲突即 abort",
        "clean  <name>                                    移除 worktree",
        "",
        "通用：--repo <仓库根> --kernel <rpi 可执行文件>",
    ];
    for line in lines {
        eprintln!("{line}");
    }
}
