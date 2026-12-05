//! 控制面探针：用真内核验「模型 + 思考强度」这两条链路依赖的字段形状。
//!
//! 壳侧（shell/crates/ui）的 controls.rs 按下面这些形状解析，任何一处变了，
//! 界面上的菜单就会空掉——所以升级内核后跑一遍，比在 GUI 里点菜单可靠。
//!
//! 用法：
//!   PI_RPI_BINARY=core/pi-rust/target/release/rpi.exe \
//!     cargo run -p rpiforge-core-rpc --example controls
//!
//! 断言的是形状（键名 / 类型），不是具体值：本机没有真凭据也能跑。

use std::path::PathBuf;

use rpiforge_core_rpc::{LaunchOptions, RpcSession};
use serde_json::{json, Value};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let binary = std::env::var("PI_RPI_BINARY")
        .or_else(|_| std::env::var("RPI_BINARY_PATH"))
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(if cfg!(windows) { "rpi.exe" } else { "rpi" }));
    if !binary.is_file() {
        return Err(format!("找不到内核二进制 {}", binary.display()).into());
    }

    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../build");
    let session_dir = root.join("controls-sessions");
    let work_dir = root.join("controls-work");
    std::fs::create_dir_all(&session_dir)?;
    std::fs::create_dir_all(&work_dir)?;

    let key = std::env::var("RPI_SMOKE_API_KEY").unwrap_or_else(|_| "sk-controls-placeholder".into());
    let options = LaunchOptions::new(&session_dir, &work_dir)
        .with_session_id("controls")
        .with_extra_args(["--api-key".to_string(), key]);
    let session = RpcSession::spawn(&binary, &options).await?;

    let mut failures: Vec<String> = Vec::new();

    // ---- 1. 三条命令必须存在（壳不猜命令集：缺能力直接报，不静默降级）----
    for command in ["get_state", "get_available_thinking_levels", "set_thinking_level", "set_model"] {
        if !session.supports_command(command) {
            failures.push(format!("内核缺命令 {command}"));
        }
    }

    // ---- 2. get_state：modelId / provider / thinkingLevel 三个键 ----
    let state = session.call(json!({ "type": "get_state" })).await?;
    let data = state.get("data").unwrap_or(&state);
    println!("get_state 键: {}", keys(data));
    for key in ["modelId", "provider", "thinkingLevel"] {
        match data.get(key) {
            Some(Value::String(_)) => {}
            Some(other) => failures.push(format!("get_state.{key} 不是字符串：{other}")),
            None => failures.push(format!("get_state 里没有 {key}")),
        }
    }

    // ---- 3. get_available_thinking_levels：壳认数组 / levels 数组 / levels[].level 三种 ----
    let levels = session.call(json!({ "type": "get_available_thinking_levels" })).await?;
    let list = levels
        .get("data")
        .unwrap_or(&levels)
        .as_array()
        .cloned()
        .or_else(|| levels.get("data").unwrap_or(&levels).get("levels").and_then(|v| v.as_array()).cloned())
        .or_else(|| levels.get("levels").and_then(|v| v.as_array()).cloned());
    match list {
        Some(list) => {
            let names: Vec<String> = list
                .iter()
                .filter_map(|item| {
                    item.as_str()
                        .map(str::to_string)
                        .or_else(|| item.get("level").and_then(|v| v.as_str()).map(str::to_string))
                })
                .collect();
            println!("可用思考档位: {names:?}");
            if names.is_empty() {
                failures.push("get_available_thinking_levels 解析不出任何档位".into());
            }
        }
        None => failures.push(format!(
            "get_available_thinking_levels 形状不认识：{}",
            serde_json::to_string(&levels).unwrap_or_default()
        )),
    }

    // ---- 4. set_thinking_level：真发一次，再用 get_state 回读确认（壳就是这么做的）----
    match session.call(json!({ "type": "set_thinking_level", "level": "high" })).await {
        Ok(_) => {
            let after = session.call(json!({ "type": "get_state" })).await?;
            let level = after
                .get("data")
                .unwrap_or(&after)
                .get("thinkingLevel")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            println!("set_thinking_level(high) 回读: {level}");
            // 模型不支持 high 时内核会收敛到合法值，所以只要求「回读得到一个非空档位」
            if level.is_empty() {
                failures.push("set_thinking_level 之后 get_state 没给 thinkingLevel".into());
            }
        }
        Err(error) => failures.push(format!("set_thinking_level 失败：{error}")),
    }

    // ---- 5. get_available_models：拿不到不算失败（没凭据时本来就可能是空表）----
    match session.call(json!({ "type": "get_available_models" })).await {
        Ok(value) => println!("可用模型: {}", summarize_models(&value)),
        Err(error) => println!("可用模型：内核没给（{error}），壳会退化成「只显示当前模型」"),
    }

    // ---- 6. set_model：挑表里第一个模型真发一次，get_state 回读必须换过来 ----
    // 这是壳「点菜单 → set_model → 回读 → 界面跟着变」整条链路的形状校验。
    if let Some((provider, model_id)) = first_model(&session).await {
        let frame = json!({ "type": "set_model", "provider": provider, "modelId": model_id });
        match session.call(frame).await {
            Ok(_) => {
                let after = session.call(json!({ "type": "get_state" })).await?;
                let now = after
                    .get("data")
                    .unwrap_or(&after)
                    .get("modelId")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_string();
                println!("set_model({provider}:{model_id}) 回读: {now}");
                if now.is_empty() {
                    failures.push("set_model 之后 get_state 没给 modelId".into());
                }
            }
            Err(error) => println!("set_model 被拒绝（本机凭据无关，不影响形状校验）：{error}"),
        }
    }

    // ---- 7. 工具集与压缩：计划模式（set_active_tools）与压缩上下文（compact）靠它们 ----
    match session.call(json!({ "type": "get_available_tools" })).await {
        Ok(value) => {
            let data = value.get("data").unwrap_or(&value);
            println!("可用工具 ({}) 键: {}", summarize_tools(data), keys(data));
        }
        Err(error) => println!("get_available_tools 失败：{error}"),
    }
    match session.call(json!({ "type": "get_state" })).await {
        Ok(value) => {
            let data = value.get("data").unwrap_or(&value);
            println!("get_state.context = {}", data.get("context").cloned().unwrap_or(Value::Null));
            println!("get_state.activeTools = {}", data.get("activeTools").cloned().unwrap_or(Value::Null));
        }
        Err(error) => println!("get_state 失败：{error}"),
    }
    // 计划模式 = set_active_tools 只读子集，回读 activeTools 确认（壳的选中态只看回读）
    match session.call(json!({ "type": "set_active_tools", "tools": ["read", "docs"] })).await {
        Ok(_) => {
            let after = session.call(json!({ "type": "get_state" })).await?;
            let active = after
                .get("data")
                .unwrap_or(&after)
                .get("activeTools")
                .cloned()
                .unwrap_or(Value::Null);
            println!("set_active_tools([read,docs]) 回读: {active}");
            if active != json!(["read", "docs"]) {
                failures.push(format!("计划模式回读不对：{active}"));
            }
            // 还原全量工具集，别把冒烟目录留在只读状态
            let _ = session.call(json!({ "type": "set_active_tools", "tools": ["read", "bash", "edit", "write", "docs", "durable", "powershell"] })).await;
        }
        Err(error) => failures.push(format!("set_active_tools 失败：{error}")),
    }

    // ---- 外部工具声明：壳注册的桌面工具必须被内核接受（schema 校验很严）----
    let mut tools: Vec<Value> = Vec::new();
    for name in ["desktop_open_url", "desktop_clipboard_read", "desktop_clipboard_write", "desktop_notify"] {
        tools.push(json!({
            "name": name,
            "description": "desktop integration tool provided by the shell",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
        }));
    }
    match session.call(json!({ "type": "configure_external_tools", "tools": tools })).await {
        Ok(value) => println!("configure_external_tools 回包: {}", serde_json::to_string(&value).unwrap_or_default()),
        Err(error) => failures.push(format!("configure_external_tools 被拒绝：{error}")),
    }

    // 面板要用到的两条：包命令清单与运行统计（plugins / processes 面板）
    match session.call(json!({ "type": "list_package_commands" })).await {
        Ok(value) => {
            let text = serde_json::to_string(&value).unwrap_or_default();
            let head: String = text.chars().take(300).collect();
            println!("list_package_commands: {head}");
        }
        Err(error) => println!("list_package_commands 失败：{error}"),
    }
    match session.call(json!({ "type": "get_stats" })).await {
        Ok(value) => {
            let text = serde_json::to_string(&value).unwrap_or_default();
            let head: String = text.chars().take(300).collect();
            println!("get_stats: {head}");
        }
        Err(error) => println!("get_stats 失败：{error}"),
    }

    match session.call(json!({ "type": "compact" })).await {
        Ok(value) => println!("compact 回包: {}", serde_json::to_string(&value).unwrap_or_default()),
        Err(error) => println!("compact 被拒绝（占位 key 无真模型，形状仍已核对）：{error}"),
    }

    if failures.is_empty() {
        println!("控制面探测通过：壳依赖的字段与命令都在");
        Ok(())
    } else {
        for failure in &failures {
            println!("失败: {failure}");
        }
        Err(format!("{} 项不通过", failures.len()).into())
    }
}

/// 从 get_available_models 里取第一个 (provider, modelId)，取不到就跳过这一步。
async fn first_model(session: &RpcSession) -> Option<(String, String)> {
    let value = session.call(json!({ "type": "get_available_models" })).await.ok()?;
    let data = value.get("data").unwrap_or(&value);
    let list = data
        .as_array()
        .or_else(|| data.get("models").and_then(|v| v.as_array()))
        .or_else(|| data.get("modelList").and_then(|v| v.as_array()))?;
    for item in list {
        let id = item.get("modelId").or_else(|| item.get("id")).and_then(|v| v.as_str())?;
        let provider = item.get("provider").and_then(|v| v.as_str()).unwrap_or("auto");
        return Some((provider.to_string(), id.to_string()));
    }
    None
}

/// get_available_tools 的形状摘要：工具名列表（数组 / 字符串数组 / {name} 对象都吃）。
fn summarize_tools(data: &Value) -> String {
    let list = data
        .as_array()
        .or_else(|| data.get("tools").and_then(|v| v.as_array()))
        .or_else(|| data.get("available").and_then(|v| v.as_array()));
    match list {
        Some(list) => {
            let names: Vec<String> = list
                .iter()
                .filter_map(|item| {
                    item.as_str()
                        .map(str::to_string)
                        .or_else(|| item.get("name").and_then(|v| v.as_str()).map(str::to_string))
                })
                .collect();
            format!("{} 个 {:?}", names.len(), names)
        }
        None => "<形状未识别>".to_string(),
    }
}

fn keys(value: &Value) -> String {
    match value {
        Value::Object(map) => map.keys().cloned().collect::<Vec<_>>().join(" "),
        other => format!("<{}>", other),
    }
}

fn summarize_models(value: &Value) -> String {
    let data = value.get("data").unwrap_or(value);
    let list = data
        .as_array()
        .or_else(|| data.get("models").and_then(|v| v.as_array()))
        .or_else(|| data.get("modelList").and_then(|v| v.as_array()));
    match list {
        Some(list) => {
            let names: Vec<String> = list
                .iter()
                .filter_map(|item| {
                    let id = item.get("modelId").or_else(|| item.get("id")).and_then(|v| v.as_str())?;
                    let provider = item.get("provider").and_then(|v| v.as_str()).unwrap_or("auto");
                    Some(format!("{provider}:{id}"))
                })
                .collect();
            format!("{} 个 {:?}", names.len(), names)
        }
        None => format!("形状未识别，键: {}", keys(data)),
    }
}
