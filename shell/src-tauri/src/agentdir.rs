//! 内核的 agent 目录解析。
//!
//! 必须与内核一致，否则界面读到的是「另一份配置」：内核 `config.rs` 的规则是
//! `RPI_CODING_AGENT_DIR` → `$HOME/.rpi/agent`。壳早期错用了 `%APPDATA%/rpi/agent`，
//! 结果模型列表永远是空的（用户的 key 在内核那侧，壳看不见）。

use std::path::PathBuf;

pub fn agent_dir() -> Option<PathBuf> {
    if let Ok(value) = std::env::var("RPI_CODING_AGENT_DIR") {
        if !value.trim().is_empty() {
            return Some(PathBuf::from(value));
        }
    }
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)?;
    Some(home.join(".rpi").join("agent"))
}

/// 读一个 JSON 配置；不存在或坏了都返回空对象（界面显示空状态，不报错）。
pub fn read_json(path: &std::path::Path) -> serde_json::Value {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_else(|| serde_json::json!({}))
}

/// 原子写：先写 .tmp 再 rename，读侧永远看不到半截文件。
pub fn write_json_atomic(path: &std::path::Path, value: &serde_json::Value) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.tmp");
    let body = serde_json::to_vec_pretty(value).unwrap_or_else(|_| b"{}".to_vec());
    std::fs::write(&tmp, body)?;
    std::fs::rename(&tmp, path)
}
