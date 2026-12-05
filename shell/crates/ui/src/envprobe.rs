//! 设置面板要显示、而不是编出来的三样真实数据：provider 表 / 技能库 / 工具链。
//!
//! 为什么单独一个模块：这三样都属于「壳自己看得见、内核不告诉壳」的东西。
//!   - provider 表：内核的 \`~/.rpi/agent/models.json\`（v0.36.0 实测路径）。壳只读，不改。
//!   - 技能库：与内核 / agent-host 同源的四个目录，读 \`SKILL.md\` 的 head 取名字与描述。
//!   - 工具链：\`node --version\` 这种一行输出。**会起进程**，所以只放在后台线程里跑一次，
//!     结果放静态槽位（见 \`toolchain_cached\`），绘制线程永远不等进程。
//!
//! 私密场景的端点判定照抄 PiForge 的 \`lib/scene-profiles.ts\`：先看 provider 标识
//! （ollama / lmstudio 这种天然本地；deepseek / openai 这种天然出网），再看 baseUrl
//! 是不是 loopback 或 RFC1918 内网。判定结果直接用来当**闸门**（runtime 切模型时拦），
//! 不是给界面画着看的。

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::Value;

/// 天然就落在本机的 provider 标识（没配 baseUrl 也认）
const LOCAL_PROVIDER_IDS: [&str; 9] = [
    "ollama",
    "ollama-local",
    "lmstudio",
    "lm-studio",
    "llamacpp",
    "llama-cpp",
    "vllm",
    "local",
    "localai",
];

/// 天然出网的 provider 标识：一律算会发请求出去，不看地址
const CLOUD_PROVIDER_IDS: [&str; 14] = [
    "deepseek",
    "openai",
    "anthropic",
    "google",
    "gemini",
    "groq",
    "mistral",
    "moonshot",
    "kimi",
    "zhipu",
    "glm",
    "openrouter",
    "azure",
    "bedrock",
];

/// 某个 provider 的 baseUrl + apiKey（辅助模型请求用）。只读，不外传。
pub fn provider_auth(id: &str) -> Option<(String, String)> {
    let text = std::fs::read_to_string(models_json_path()?).ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    let entry = value.get("providers")?.get(id)?;
    let base = entry.get("baseUrl").or_else(|| entry.get("base_url"))?.as_str()?.to_string();
    let key = entry.get("apiKey").and_then(|v| v.as_str()).unwrap_or("").to_string();
    Some((base, key))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProviderInfo {
    pub id: String,
    /// models.json 里的 baseUrl（没配就是空串）
    pub base_url: String,
    /// 本地 / 内网：私密模式只允许这些（等于 Web 的 localProviders）
    pub local: bool,
    /// 该 provider 声明的模型条数（models 数组或对象都算）
    pub models: usize,
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
}

/// 内核自己读的那份配置。找不到就是 None —— 界面上照实写「没有 models.json」。
pub fn models_json_path() -> Option<PathBuf> {
    let path = home_dir()?.join(".rpi").join("agent").join("models.json");
    path.is_file().then_some(path)
}

pub fn providers() -> Vec<ProviderInfo> {
    let Some(path) = models_json_path() else {
        return Vec::new();
    };
    std::fs::read_to_string(path)
        .map(|text| providers_from(&text))
        .unwrap_or_default()
}

/// 解析 models.json。形状按实测：\`{ providers: { <id>: { baseUrl, models: [...] } } }\`，
/// 也吃直接给 provider 表的写法（没 providers 键时按顶层 map 读）。
pub fn providers_from(text: &str) -> Vec<ProviderInfo> {
    let Ok(value) = serde_json::from_str::<Value>(text) else {
        return Vec::new();
    };
    let table = value.get("providers").unwrap_or(&value);
    let Some(map) = table.as_object() else {
        return Vec::new();
    };
    let mut out: Vec<ProviderInfo> = map
        .iter()
        .map(|(id, entry)| {
            let base_url = entry
                .get("baseUrl")
                .or_else(|| entry.get("base_url"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            ProviderInfo {
                id: id.clone(),
                local: provider_is_local(id, &base_url),
                models: entry.get("models").map(count_models).unwrap_or(0),
                base_url,
            }
        })
        .collect();
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

fn count_models(value: &Value) -> usize {
    match value {
        Value::Array(items) => items.len(),
        Value::Object(map) => map.len(),
        _ => 0,
    }
}

/// provider 标识 + 地址一起判定（顺序与 Web 一致：已知本地标识 → 已知云端标识 → 看地址）
pub fn provider_is_local(id: &str, base_url: &str) -> bool {
    let id = id.to_ascii_lowercase();
    if LOCAL_PROVIDER_IDS.contains(&id.as_str()) {
        return true;
    }
    if CLOUD_PROVIDER_IDS.contains(&id.as_str()) {
        return false;
    }
    local_url(base_url)
}

/// baseUrl 是不是 loopback / RFC1918 内网 / .local。空串一律不算本地。
pub fn local_url(url: &str) -> bool {
    let host = host_of(url);
    if host.is_empty() {
        return false;
    }
    if host == "localhost" || host == "::1" || host == "[::1]" || host.ends_with(".local") {
        return true;
    }
    if let Ok(ip) = host.parse::<std::net::Ipv4Addr>() {
        let octets = ip.octets();
        return ip.is_loopback()
            || octets[0] == 10
            || (octets[0] == 192 && octets[1] == 168)
            || (octets[0] == 172 && (16..=31).contains(&octets[1]));
    }
    false
}

/// 从 URL 里取主机名：去 scheme、去 userinfo、去端口、去路径。
fn host_of(url: &str) -> String {
    let rest = url
        .trim()
        .trim_start_matches("http://")
        .trim_start_matches("https://")
        .trim_start_matches("ws://")
        .trim_start_matches("wss://");
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let authority = authority.rsplit('@').next().unwrap_or(authority);
    let host = if authority.starts_with('[') {
        // IPv6 字面量：[::1]:8080
        authority.split(']').next().unwrap_or(authority).to_string() + "]"
    } else {
        authority.split(':').next().unwrap_or("").to_string()
    };
    host.to_ascii_lowercase()
}

/// 私密模式的闸门：这次切模型该不该拒。None = 放行，Some(原因) = 拒绝并写进状态行。
///
/// 判定用的是 models.json 里**真实**的 provider 表，不是界面上的开关：
/// 表里没有的 provider 一律拒（无法证明不出网），公网 provider 拒，本地/内网放行。
pub fn private_block(private: bool, provider: Option<&str>, known: &[ProviderInfo]) -> Option<String> {
    if !private {
        return None;
    }
    let Some(provider) = provider else {
        return Some("私密模式：这次切模型没带 provider，无法确认落点，已拒绝".to_string());
    };
    match known.iter().find(|info| info.id == provider) {
        Some(info) if info.local => None,
        Some(info) => Some(format!(
            "私密模式：{} 指向公网（{}），已拒绝切换",
            info.id,
            if info.base_url.is_empty() { "无 baseUrl" } else { info.base_url.as_str() }
        )),
        None => Some(format!(
            "私密模式：{provider} 不在 models.json 的 provider 表里，无法确认不出网，已拒绝"
        )),
    }
}


// ---- provider 连通性（真连一次，不猜） ----

use std::collections::{HashMap, HashSet};

static PROBES: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);
static PROBE_BUSY: Mutex<Option<HashSet<String>>> = Mutex::new(None);

/// 最近一次探测结果（"可达：N 个模型" / "不可达：具体原因"）
pub fn probe_result(id: &str) -> Option<String> {
    PROBES.lock().ok()?.as_ref()?.get(id).cloned()
}

/// 后台线程真连一次；同一个 provider 已有探测在跑就不重复起
pub fn probe_async(id: String) -> bool {
    {
        let Ok(mut busy) = PROBE_BUSY.lock() else {
            return false;
        };
        let set = busy.get_or_insert_with(HashSet::new);
        if !set.insert(id.clone()) {
            return false;
        }
    }
    if let Ok(mut slot) = PROBES.lock() {
        slot.get_or_insert_with(HashMap::new).remove(&id);
    }
    let task_id = id.clone();
    let spawned = std::thread::Builder::new()
        .name("rpiforge-provider-probe".into())
        .spawn(move || {
            let result = match probe(&task_id) {
                Ok(text) => text,
                Err(error) => format!("不可达：{error}"),
            };
            if let Ok(mut slot) = PROBES.lock() {
                slot.get_or_insert_with(HashMap::new).insert(task_id.clone(), result);
            }
            if let Ok(mut busy) = PROBE_BUSY.lock() {
                if let Some(set) = busy.as_mut() {
                    set.remove(&task_id);
                }
            }
        });
    if spawned.is_err() {
        if let Ok(mut busy) = PROBE_BUSY.lock() {
            if let Some(set) = busy.as_mut() {
                set.remove(&id);
            }
        }
        return false;
    }
    true
}

/// 真连一次：GET <baseUrl>/models（http / https 都行）。3 秒连接超时、8 秒读超时。
pub fn probe(id: &str) -> Result<String, String> {
    let (base, key) =
        provider_auth(id).ok_or_else(|| format!("{id} 不在 models.json 的 provider 表里"))?;
    if base.trim().is_empty() {
        return Err("provider 没有 baseUrl".to_string());
    }
    let url = format!("{}/models", base.trim().trim_end_matches('/'));
    // 同上：探测本地 / 内网 provider 不能走系统代理
    let client = reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_secs(3))
        .timeout(Duration::from_secs(8))
        .no_proxy()
        .build()
        .map_err(|error| error.to_string())?;
    let mut request = client.get(&url);
    if !key.is_empty() {
        request = request.bearer_auth(&key);
    }
    let response = request.send().map_err(|error| crate::auxmodel::friendly(&error))?;
    let status = response.status();
    let body = response.text().map_err(|error| crate::auxmodel::friendly(&error))?;
    if !status.is_success() {
        return Err(format!("HTTP {}", status.as_u16()));
    }
    parse_models_body(&body)
}

/// 从 /models 的响应体里数模型条数（data / models 两种形状都吃）
pub fn parse_models_body(body: &str) -> Result<String, String> {
    let start = body.find('{').ok_or_else(|| "回包里没有 JSON".to_string())?;
    let value: Value =
        serde_json::from_str(&body[start..]).map_err(|error| format!("回包解析失败：{error}"))?;
    let count = value
        .get("data")
        .and_then(|v| v.as_array())
        .map(|list| list.len())
        .or_else(|| value.get("models").and_then(|v| v.as_array()).map(|list| list.len()))
        .unwrap_or(0);
    Ok(format!("可达：{count} 个模型"))
}

// ---- 技能库 ----

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkillInfo {
    pub name: String,
    pub description: String,
    /// global | project（与 Web /api/skills 的 scope 同义）
    pub scope: &'static str,
    pub dir: PathBuf,
    /// SKILL.md 在 = 启用；只剩 SKILL.md.disabled = 停用
    pub enabled: bool,
}

/// 与内核同源的四个技能根目录：全局两份、项目两份。
pub fn skill_roots(cwd: &Path) -> Vec<(&'static str, PathBuf)> {
    let mut roots = Vec::new();
    if let Some(home) = home_dir() {
        roots.push(("global", home.join(".agents").join("skills")));
        roots.push(("global", home.join(".rpi").join("skills")));
    }
    roots.push(("project", cwd.join(".agents").join("skills")));
    roots.push(("project", cwd.join(".rpi").join("skills")));
    roots
}

/// 扫技能目录。只认带 \`SKILL.md\` 的子目录（内核也是这么找的）。
pub fn skills(cwd: &Path) -> Vec<SkillInfo> {
    let mut out: Vec<SkillInfo> = Vec::new();
    for (scope, root) in skill_roots(cwd) {
        let Ok(entries) = std::fs::read_dir(&root) else {
            continue;
        };
        for entry in entries.flatten() {
            let dir = entry.path();
            if !dir.is_dir() {
                continue;
            }
            let live = dir.join("SKILL.md");
            let parked = dir.join("SKILL.md.disabled");
            let enabled = live.is_file();
            let Ok(text) = std::fs::read_to_string(if enabled { &live } else { &parked }) else {
                continue;
            };
            let (name, description) = parse_skill_md(&text);
            let name = name.unwrap_or_else(|| entry.file_name().to_string_lossy().to_string());
            out.push(SkillInfo {
                name,
                description: description.unwrap_or_default(),
                scope,
                dir,
                enabled,
            });
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name).then(a.scope.cmp(b.scope)));
    // 同名的手册项目级覆盖全局：排序后全局在前，保留项目那条（后出现）
    let mut deduped: Vec<SkillInfo> = Vec::new();
    for skill in out {
        match deduped.iter_mut().find(|kept| kept.name == skill.name) {
            Some(kept) => *kept = skill,
            None => deduped.push(skill),
        }
    }
    deduped
}

/// 从 SKILL.md 里取 name / description：优先 YAML head（\`---\` 之间），退化成首个一级标题。
pub fn parse_skill_md(text: &str) -> (Option<String>, Option<String>) {
    let mut name = None;
    let mut description = None;
    let mut lines = text.lines();
    if let Some(first) = lines.next() {
        if first.trim() == "---" {
            for line in lines.by_ref() {
                let line = line.trim();
                if line == "---" {
                    break;
                }
                if let Some(value) = line.strip_prefix("name:") {
                    name = Some(unquote(value));
                } else if let Some(value) = line.strip_prefix("description:") {
                    description = Some(unquote(value));
                }
            }
        }
    }
    if name.is_none() {
        name = text
            .lines()
            .find_map(|line| line.trim().strip_prefix("# ").map(|s| s.trim().to_string()))
            .filter(|s| !s.is_empty());
    }
    if description.is_none() {
        // 没有 head 就取第一个非标题非空行当描述（够用，不做 markdown 解析）
        description = text
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty() && !line.starts_with('-') && !line.starts_with('#') && *line != "---")
            .map(|s| s.to_string());
    }
    (name, description)
}

fn unquote(value: &str) -> String {
    let value = value.trim();
    let value = value.strip_prefix('"').and_then(|s| s.strip_suffix('"')).unwrap_or(value);
    let value = value.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')).unwrap_or(value);
    value.trim().to_string()
}


/// 停用 / 启用：把 SKILL.md 改成 SKILL.md.disabled（内核按 SKILL.md 找技能，改名它就看不见了）。
/// 这不是「假装停用」——文件真的换了名字，内核下次加载技能表就不会带上它。
pub fn set_skill_enabled(dir: &Path, enabled: bool) -> Result<(), String> {
    let live = dir.join("SKILL.md");
    let parked = dir.join("SKILL.md.disabled");
    if enabled {
        if live.is_file() {
            return Ok(());
        }
        if !parked.is_file() {
            return Err(format!("{} 里既没有 SKILL.md 也没有 SKILL.md.disabled", dir.display()));
        }
        std::fs::rename(&parked, &live).map_err(|error| format!("改名失败：{error}"))
    } else {
        if parked.is_file() {
            return Ok(());
        }
        if !live.is_file() {
            return Err(format!("{} 里没有 SKILL.md", dir.display()));
        }
        std::fs::rename(&live, &parked).map_err(|error| format!("改名失败：{error}"))
    }
}

/// 安装：把一个本地技能目录（必须带 SKILL.md）复制到技能根。
///
/// scope = "global" → ~/.agents/skills；scope = "project" → <cwd>/.agents/skills（要给 cwd）。
/// 同名已存在就拒——不静默覆盖别人的技能。
pub fn install_skill(src: &Path, scope: &str, cwd: Option<&Path>) -> Result<PathBuf, String> {
    if !src.join("SKILL.md").is_file() {
        return Err(format!("{} 里没有 SKILL.md，不是技能目录", src.display()));
    }
    let root = match scope {
        "project" => cwd
            .ok_or_else(|| "项目级安装要知道项目目录".to_string())?
            .join(".agents")
            .join("skills"),
        _ => home_dir()
            .ok_or_else(|| "找不到用户目录".to_string())?
            .join(".agents")
            .join("skills"),
    };
    let name = src
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .filter(|name| !name.is_empty())
        .ok_or_else(|| "源目录没有名字".to_string())?;
    let target = root.join(&name);
    if target.exists() {
        return Err(format!("{} 已存在，先删掉或换个名字", target.display()));
    }
    copy_dir(src, &target)?;
    Ok(target)
}

fn copy_dir(src: &Path, dst: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dst).map_err(|error| format!("建目录失败：{error}"))?;
    for entry in std::fs::read_dir(src).map_err(|error| format!("读目录失败：{error}"))?.flatten() {
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if from.is_dir() {
            copy_dir(&from, &to)?;
        } else {
            std::fs::copy(&from, &to).map_err(|error| format!("复制 {} 失败：{error}", from.display()))?;
        }
    }
    Ok(())
}

/// 删除：整个技能目录一起删（递归）。调用方负责二次确认。
pub fn remove_skill(dir: &Path) -> Result<(), String> {
    if !dir.is_dir() {
        return Err(format!("{} 不是目录", dir.display()));
    }
    let has_marker = dir.join("SKILL.md").is_file() || dir.join("SKILL.md.disabled").is_file();
    if !has_marker {
        return Err("这个目录里没有 SKILL.md，不敢删".to_string());
    }
    std::fs::remove_dir_all(dir).map_err(|error| format!("删除失败：{error}"))
}

// ---- 扩展目录 ----

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExtensionRoot {
    /// global | project
    pub scope: &'static str,
    pub path: PathBuf,
    /// 目录里真实存在的条目名（扩展目录 / 单文件扩展都算）
    pub entries: Vec<String>,
}

/// 内核加载扩展的两个位置（cwd 警告里提到的就是 `<cwd>/.rpi/extensions`）。
pub fn extension_dirs(cwd: &Path) -> Vec<ExtensionRoot> {
    let mut roots: Vec<(&'static str, PathBuf)> = Vec::new();
    if let Some(home) = home_dir() {
        roots.push(("global", home.join(".rpi").join("agent").join("extensions")));
    }
    roots.push(("project", cwd.join(".rpi").join("extensions")));
    let mut out = Vec::new();
    for (scope, path) in roots {
        let Ok(entries) = std::fs::read_dir(&path) else {
            continue;
        };
        let mut names: Vec<String> = entries
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().to_string())
            .collect();
        names.sort();
        out.push(ExtensionRoot { scope, path, entries: names });
    }
    out
}

// ---- 工具链 ----

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolInfo {
    pub name: &'static str,
    pub version: Option<String>,
}

static TOOLCHAIN: Mutex<Option<(Instant, Vec<ToolInfo>)>> = Mutex::new(None);
static TOOLCHAIN_BUSY: AtomicBool = AtomicBool::new(false);

/// 工具链检查结果，永不阻塞绘制线程：
/// - 槽位空 → 起一个后台线程去探，这一帧返回 None（界面写「检测中…」）
/// - 有结果且没过 5 分钟 → 直接给
/// - refresh = true → 重新探（用户点「重新检测」）
pub fn toolchain_cached(refresh: bool) -> Option<Vec<ToolInfo>> {
    let mut slot = TOOLCHAIN.lock().ok()?;
    if !refresh {
        if let Some((at, tools)) = slot.as_ref() {
            if at.elapsed() < Duration::from_secs(300) {
                return Some(tools.clone());
            }
        }
    }
    // BUSY 是「已经有一个探测线程在跑」的唯一凭据：只有抢到它才起线程。
    // 之前这里写成「slot 有值就返回」是错的——首帧 slot 还是空的，于是每帧都起一个新线程，
    // 一帧 6 个 --version 子进程，几十帧就是一串进程风暴（自检那次把整轮卡死）。
    let fresh_spawn = !TOOLCHAIN_BUSY.swap(true, Ordering::SeqCst);
    if fresh_spawn {
        let spawned = std::thread::Builder::new()
            .name("rpiforge-toolchain".into())
            .spawn(|| {
                let tools = toolchain();
                if let Ok(mut slot) = TOOLCHAIN.lock() {
                    *slot = Some((Instant::now(), tools));
                }
                TOOLCHAIN_BUSY.store(false, Ordering::SeqCst);
            });
        if spawned.is_err() {
            TOOLCHAIN_BUSY.store(false, Ordering::SeqCst);
        }
    }
    slot.as_ref().map(|(_, tools)| tools.clone())
}

/// 真的起进程探测。只在后台线程里调（\`toolchain_cached\` 已经这么做了）。
pub fn toolchain() -> Vec<ToolInfo> {
    let probes: [(&'static str, &[&str]); 6] = [
        ("node", &["--version"]),
        ("pnpm", &["--version"]),
        ("cargo", &["--version"]),
        ("rustc", &["--version"]),
        ("git", &["--version"]),
        ("python", &["--version"]),
    ];
    probes
        .iter()
        .map(|(name, args)| ToolInfo { name, version: first_line(name, args) })
        .collect()
}

fn first_line(cmd: &str, args: &[&str]) -> Option<String> {
    let mut command = Command::new(cmd);
    command.args(args);
    // Windows：别给每一颗弹一个黑框
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let output = command.output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let text = if text.trim().is_empty() { String::from_utf8_lossy(&output.stderr).to_string() } else { text.to_string() };
    let line = text.lines().next().unwrap_or("").trim().to_string();
    (!line.is_empty()).then_some(line)
}

/// 静态槽位的探针只在后台线程写；这里给测试一个清空入口，避免测试之间互相污染。
#[cfg(test)]
pub fn reset_toolchain_cache() {
    if let Ok(mut slot) = TOOLCHAIN.lock() {
        *slot = None;
    }
}

/// 私密模式下当前模型是否落在本地/内网 provider 上（Scene 分区的闸门表用它）。
pub fn model_provider_local(provider: Option<&str>, known: &[ProviderInfo]) -> Option<bool> {
    let provider = provider?;
    known.iter().find(|info| info.id == provider).map(|info| info.local)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loopback_与内网算本地_公网不算() {
        assert!(local_url("http://127.0.0.1:8081/v1"));
        assert!(local_url("http://localhost:11434/v1"));
        assert!(local_url("https://192.168.1.227:18080/v1"));
        assert!(local_url("http://10.4.0.9/v1"));
        assert!(local_url("http://172.20.1.1:8000"));
        assert!(local_url("http://[::1]:8080/v1"));
        assert!(local_url("http://gpu-box.local/v1"));
        assert!(!local_url("https://api.deepseek.com/v1"));
        assert!(!local_url("https://172.32.0.1/v1"));
        assert!(!local_url(""));
        assert!(!local_url("http://"));
    }

    #[test]
    fn 已知标识优先于地址() {
        assert!(provider_is_local("ollama", ""));
        assert!(!provider_is_local("openai", "http://127.0.0.1:1234/v1"));
        assert!(provider_is_local("qwopus", "http://127.0.0.1:8081/v1"));
        assert!(!provider_is_local("qwopus", "https://api.example.com/v1"));
    }

    #[test]
    fn 解析_models_json_拿到_provider_表() {
        let text = r#"{
            "providers": {
                "ICDeepSeek": { "baseUrl": "http://192.168.1.227:18080/v1", "models": [{ "id": "a" }, { "id": "b" }] },
                "qwopus": { "baseUrl": "http://127.0.0.1:8081/v1", "models": { "qwopus-32b": {} } },
                "cloud": { "api": "openai" }
            }
        }"#;
        let list = providers_from(text);
        let ids: Vec<&str> = list.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids, vec!["ICDeepSeek", "cloud", "qwopus"]);
        assert!(list[0].local && list[0].models == 2);
        assert!(!list[1].local && list[1].models == 0);
        assert!(list[2].local && list[2].models == 1);
    }

    #[test]
    fn 私密闸门只看真实_provider_表() {
        let known = vec![
            ProviderInfo { id: "local".into(), base_url: "http://127.0.0.1:8081/v1".into(), local: true, models: 1 },
            ProviderInfo { id: "cloud".into(), base_url: "https://api.deepseek.com/v1".into(), local: false, models: 3 },
        ];
        assert!(private_block(false, Some("cloud"), &known).is_none());
        assert!(private_block(true, Some("local"), &known).is_none());
        assert!(private_block(true, Some("cloud"), &known).unwrap().contains("公网"));
        assert!(private_block(true, None, &known).unwrap().contains("没带 provider"));
        assert!(private_block(true, Some("ghost"), &known).unwrap().contains("不在 models.json"));
    }

    #[test]
    fn 解析_models_响应体数条数() {
        assert_eq!(
            parse_models_body("{\"data\":[{\"id\":\"a\"},{\"id\":\"b\"}]}").unwrap(),
            "可达：2 个模型"
        );
        assert_eq!(parse_models_body("{\"models\":[{\"id\":\"a\"}]}").unwrap(), "可达：1 个模型");
        assert!(parse_models_body("not json").is_err());
    }

    #[test]
    fn 技能能停用启用安装删除() {
        let root = std::env::temp_dir().join(format!("rpiforge-skill-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let skill = root.join("rpiforge-skill-demo");
        std::fs::create_dir_all(&skill).unwrap();
        std::fs::write(skill.join("SKILL.md"), "---\nname: rpiforge-skill-demo\ndescription: 演示\n---\n")
            .unwrap();
        // 停用 → 只剩 .disabled，扫出来不该再有它
        set_skill_enabled(&skill, false).unwrap();
        assert!(skill.join("SKILL.md.disabled").is_file() && !skill.join("SKILL.md").is_file());
        assert!(!skills(&root).iter().any(|info| info.name == "rpiforge-skill-demo"));
        set_skill_enabled(&skill, true).unwrap();
        assert!(skill.join("SKILL.md").is_file());
        // 安装：成功则复制出 SKILL.md；目标已存在要明确拒
        match install_skill(&skill, "global", None) {
            Ok(path) => {
                assert!(path.join("SKILL.md").is_file());
                assert!(install_skill(&skill, "global", None).is_err());
                remove_skill(&path).unwrap();
            }
            Err(error) => assert!(error.contains("已存在"), "{error}"),
        }
        // 没有 SKILL.md 的目录不敢删
        let empty = root.join("empty");
        std::fs::create_dir_all(&empty).unwrap();
        assert!(remove_skill(&empty).is_err());
        remove_skill(&skill).unwrap();
        assert!(!skill.exists());
        // 项目级安装：装到 <cwd>/.agents/skills（要给 cwd，不给就明确报错）
        let project = root.join("proj");
        std::fs::create_dir_all(&project).unwrap();
        let src2 = project.join("demo2");
        std::fs::create_dir_all(&src2).unwrap();
        std::fs::write(src2.join("SKILL.md"), "# demo2
").unwrap();
        assert!(install_skill(&src2, "project", None).is_err());
        let installed = install_skill(&src2, "project", Some(&project)).unwrap();
        assert!(installed.starts_with(project.join(".agents").join("skills")));
        assert!(installed.join("SKILL.md").is_file());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn 技能描述_优先读_yaml_head() {
        let text = "---\nname: astryx\ndescription: \"设计系统\"\n---\n\n# 标题\n正文";
        let (name, description) = parse_skill_md(text);
        assert_eq!(name.as_deref(), Some("astryx"));
        assert_eq!(description.as_deref(), Some("设计系统"));
    }

    #[test]
    fn 技能描述_没有_head_时退化到标题与首段() {
        let text = "# grill-me\n\n反复追问直到共识。\n";
        let (name, description) = parse_skill_md(text);
        assert_eq!(name.as_deref(), Some("grill-me"));
        assert_eq!(description.as_deref(), Some("反复追问直到共识。"));
    }

    #[test]
    fn 扫本机技能目录拿到真实条目() {
        let cwd = std::env::current_dir().unwrap();
        let list = skills(&cwd);
        // 本机全局技能目录存在时必须有条目；没有目录时只能是空表（不 panic、不编数据）
        let global = skill_roots(&cwd).first().map(|(_, dir)| dir.is_dir()).unwrap_or(false);
        if global {
            assert!(!list.is_empty(), "全局技能目录存在但扫出空表");
            assert!(list.iter().all(|s| !s.name.is_empty()));
        }
    }
}
