//! 真机冒烟：起真的 `rpi --mode rpc`，验协议、验能力、验两条只读命令。
//!
//! 用途：内核升级后（`scripts/upgrade-core.sh`）跑一遍，确认壳依赖的东西还在。
//! 不需要真模型：默认给内核一个占位 `--api-key`，只跑握手与只读命令。
//!
//! 用法：
//!   PI_RPI_BINARY=/path/to/rpi cargo run -p rpiforge-core-rpc --example smoke
//!   RPI_SMOKE_API_KEY=... （不给就用占位 key）

use std::path::PathBuf;

use rpiforge_core_rpc::{LaunchOptions, RpcSession, PI_BASELINE};
use serde_json::json;

/// 壳真正依赖的命令。与 `scripts/check-core.sh` 里的静态清单同源。
const REQUIRED_COMMANDS: &[&str] = &[
    "prompt",
    "abort",
    "stop_run",
    "get_state",
    "set_model",
    "get_messages",
    "get_message_window",
];

/// 找最新的会话文件：`<session_dir>/<escaped-cwd>/<ts>_<id>.jsonl`。
/// 跳过 `.lock` 与 `.progress.jsonl`，内核的 v4 正文只在主文件里。
fn newest_session_file(dir: &std::path::Path) -> Option<PathBuf> {
    fn walk(dir: &std::path::Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, out);
            } else if path.extension().and_then(|value| value.to_str()) == Some("jsonl")
                && !path.to_string_lossy().ends_with(".progress.jsonl")
            {
                out.push(path);
            }
        }
    }
    let mut files = Vec::new();
    walk(dir, &mut files);
    files.sort();
    files.pop()
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let binary = std::env::var("PI_RPI_BINARY")
        .or_else(|_| std::env::var("RPI_BINARY_PATH"))
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(if cfg!(windows) { "rpi.exe" } else { "rpi" }));
    if !binary.is_file() {
        return Err(format!(
            "找不到内核二进制 {}。先构建：cargo build --release --manifest-path core/pi-rust/Cargo.toml -p rpi-cli",
            binary.display()
        )
        .into());
    }

    // 冒烟专用目录：都在仓库的 build/ 下，不碰用户目录。
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../build");
    let session_dir = root.join("smoke-sessions");
    let work_dir = root.join("smoke-work");
    std::fs::create_dir_all(&session_dir)?;
    std::fs::create_dir_all(&work_dir)?;

    // 默认给占位 key，只为让内核启动；不跑模型调用。
    // RPI_SMOKE_API_KEY=none 时不传 key —— 用来验证「没凭据时壳能否把 stderr 带出来」。
    let api_key = std::env::var("RPI_SMOKE_API_KEY").unwrap_or_else(|_| "sk-smoke-placeholder".into());
    let mut options = LaunchOptions::new(&session_dir, &work_dir).with_session_id("smoke");
    if api_key != "none" {
        options = options.with_extra_args(["--api-key".to_string(), api_key.clone()]);
    }

    println!("内核: {}", binary.display());
    let session = RpcSession::spawn(&binary, &options).await?;

    let handshake = session.handshake();
    println!(
        "ready: 基线={} 命令={} 事件={}",
        handshake.pi_baseline,
        handshake.supported_commands.len(),
        handshake.supported_events.len()
    );

    let mut failures: Vec<String> = Vec::new();
    if handshake.pi_baseline != PI_BASELINE {
        failures.push(format!(
            "基线漂移：壳期望 {PI_BASELINE}，内核自报 {}",
            handshake.pi_baseline
        ));
    }
    for command in REQUIRED_COMMANDS {
        if !session.supports_command(command) {
            failures.push(format!("内核没有壳依赖的命令：{command}"));
        }
    }
    if !handshake.supports_event("message_update") && !handshake.supports_event("session_entry_committed")
    {
        println!("注意：ready 帧没自报 message_update/session_entry_committed，壳按事件帧透传，不影响");
    }

    let state = session.call(json!({ "type": "get_state" })).await?;
    let model = state.get("modelId").and_then(|value| value.as_str()).unwrap_or("(unknown)");
    let thinking = state
        .get("thinkingLevel")
        .and_then(|value| value.as_str())
        .unwrap_or("(unknown)");
    println!("get_state: model={model} thinking={thinking}");

    let messages = session
        .call(json!({ "type": "get_messages", "limit": 5 }))
        .await?;
    let total = messages.get("total").and_then(|value| value.as_i64()).unwrap_or(-1);
    println!("get_messages: total={total}");

    drop(session);

    // v4 落盘文件 → --session 接回。这一步不需要模型，只验证壳的接回路径与内核的格式。
    match newest_session_file(&session_dir) {
        None => failures.push(format!("没找到落盘会话文件：{}", session_dir.display())),
        Some(path) => {
            println!("落盘文件: {}", path.display());
            if let Err(error) = rpiforge_core_rpc::check_resume(&session_dir, &path) {
                failures.push(error);
            }
            let resume_options = LaunchOptions::new(&session_dir, &work_dir)
                .with_extra_args(["--api-key".to_string(), api_key.clone()])
                .with_resume(path.clone());
            // key 为 none 时这条测不了（内核起不来），跳过而不是假通过。
            if api_key == "none" {
                println!("跳过接回测试（无凭据启动不了内核）");
            } else {
                match RpcSession::spawn(&binary, &resume_options).await {
                    Ok(resumed) => {
                        let again = resumed.call(json!({ "type": "get_messages", "limit": 5 })).await?;
                        let total = again.get("total").and_then(|value| value.as_i64()).unwrap_or(-1);
                        println!("接回成功: 基线={} total={total}", resumed.handshake().pi_baseline);
                    }
                    Err(error) => failures.push(format!("--session 接回失败：{error}")),
                }
            }
        }
    }

    if failures.is_empty() {
        println!("冒烟通过：基线一致，{} 条依赖命令齐全", REQUIRED_COMMANDS.len());
        Ok(())
    } else {
        for failure in &failures {
            eprintln!("失败：{failure}");
        }
        Err(format!("{} 项不通过", failures.len()).into())
    }
}
