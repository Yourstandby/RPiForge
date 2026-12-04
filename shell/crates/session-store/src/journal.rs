//! 追加式会话日志。
//!
//! 为什么壳要自己存一份：内核的 v4 会话文件是**内核的**格式与所有权，用来做 UI 的
//! 转录来源等于把渲染逻辑绑死在别人的文件布局上。壳需要的是「事件流 + 自己记的用户意图」，
//! 冷启动时据此重建界面 —— 内核不在也能看历史。
//!
//! 格式：每行一个 JSON 对象，追加写，永不改行。
//! ```json
//! {"seq":1,"ts":1796368550034,"source":"kernel","event":{"type":"message_end", …}}
//! {"seq":2,"ts":1796368550100,"source":"shell","action":{"type":"prompt","text":"…"}}
//! ```
//! 一行写坏（断电、并发写）只丢那一行：读取时跳过解析失败的尾行，其余照常。

use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const JOURNAL_FILE: &str = "events.jsonl";
pub const META_FILE: &str = "meta.json";

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("读写会话日志失败：{0}")]
    Io(#[from] std::io::Error),
    #[error("序列化失败：{0}")]
    Json(#[from] serde_json::Error),
    #[error("会话 id 非法（不能为空、不能含路径分隔符）：{0}")]
    InvalidSessionId(String),
    #[error("没有这条会话：{0}")]
    NotFound(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    /// 内核推来的帧。
    Kernel,
    /// 壳自己发起、内核不会回显的动作（用户 prompt、壳的关闭意图）。
    Shell,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub seq: u64,
    /// 毫秒时间戳（写入侧取一次，不在读取侧猜）。
    pub ts: i64,
    pub source: Source,
    /// 内核事件帧（source=kernel）或壳动作（source=shell）。原样存，不改写字段。
    pub payload: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionMeta {
    pub session_id: String,
    pub cwd: String,
    pub session_dir: String,
    /// 内核会话文件（v4）。壳只记路径，不解析。
    pub kernel_session_file: Option<String>,
    pub pi_baseline: String,
    pub created_at: i64,
    pub last_seq: u64,
    /// 轮数（用户 + 助手 + 工具）。写入侧在提交点更新，会话列表因此不必解析日志。
    #[serde(default)]
    pub message_count: u64,
    /// 首条用户消息（截断 160 字符），同上，供列表页显示。
    #[serde(default)]
    pub first_message: String,
}

/// 一条会话的日志句柄。`append` 内部串行加锁，多个线程可共用。
pub struct SessionJournal {
    path: PathBuf,
    // BufWriter 是这里的性能关键：Windows 上每次 write 都过一遍实时防病毒扫描，
    // 逐条 write 的热路径实测 27µs/条；缓冲后只在提交点落一次盘。
    file: BufWriter<File>,
    seq: u64,
    /// 轮数（prompt / assistant message_end / toolResult message_end）。
    message_count: u64,
    /// 首条用户消息（截断 160 字符）。
    first_message: String,
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|value| value.as_millis() as i64)
        .unwrap_or(0)
}

pub fn validate_session_id(session_id: &str) -> Result<(), StoreError> {
    if session_id.is_empty()
        || session_id.contains('/')
        || session_id.contains('\\')
        || session_id.contains("..")
    {
        return Err(StoreError::InvalidSessionId(session_id.to_string()));
    }
    Ok(())
}

impl SessionJournal {
    /// 打开（或创建）一条会话的日志，接着已有序号继续写。
    pub fn open(dir: &Path) -> Result<Self, StoreError> {
        fs::create_dir_all(dir)?;
        let path = dir.join(JOURNAL_FILE);
        let (existing, message_count, first_message) = if path.exists() {
            let entries = read_entries(&path)?;
            let mut count = 0u64;
            let mut first = String::new();
            for entry in &entries {
                if let Some((is_turn, text)) = classify(entry) {
                    if is_turn {
                        count += 1;
                    }
                    if first.is_empty() && is_prompt(entry) {
                        if let Some(text) = text {
                            first = text.chars().take(160).collect();
                        }
                    }
                }
            }
            (entries.last().map(|entry| entry.seq).unwrap_or(0), count, first)
        } else {
            (0, 0, String::new())
        };
        let file = OpenOptions::new().create(true).append(true).open(&path)?;
        Ok(Self {
            path,
            file: BufWriter::with_capacity(64 * 1024, file),
            seq: existing,
            message_count,
            first_message,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn last_seq(&self) -> u64 {
        self.seq
    }

    pub fn message_count(&self) -> u64 {
        self.message_count
    }

    pub fn first_message(&self) -> &str {
        &self.first_message
    }

    /// 追加一条并立刻落盘（flush）。用在高价值点上（message_end / agent_settled），
    /// 保证「已确认的轮次」不丢。
    pub fn append(&mut self, source: Source, payload: Value) -> Result<u64, StoreError> {
        self.append_with(source, payload, true)
    }

    /// 追加一条；durable=false 时只写进页缓存，不立刻 flush。
    ///
    /// 流式增量帧一秒可能几十上百条，每条一次 flush 等于把磁盘写次数当成主循环节拍。
    /// 转录的真相来自 message_end 的完整消息，丢几条增量不影响重建 —— 所以增量走快路，
    /// 提交点仍走 append。
    pub fn append_with(
        &mut self,
        source: Source,
        payload: Value,
        durable: bool,
    ) -> Result<u64, StoreError> {
        let seq = self.seq + 1;
        let entry = Entry {
            seq,
            ts: now_ms(),
            source,
            payload,
        };
        let mut line = serde_json::to_string(&entry)?;
        line.push('\n');
        self.file.write_all(line.as_bytes())?;
        if let Some((is_turn, text)) = classify(&entry) {
            if is_turn {
                self.message_count += 1;
            }
            if self.first_message.is_empty() && is_prompt(&entry) {
                if let Some(text) = text {
                    self.first_message = text.chars().take(160).collect();
                }
            }
        }
        if durable {
            // 提交点：把缓冲区交给操作系统。
            //
            // 刻意不做 sync_data()：实测一次 fsync 在这个卷上要 2ms（2000 条 = 4 秒），
            // 而它买到的是「断电不丢最后一条消息」——这不是我们的契约。我们保的是
            // 「进程崩溃/被杀不丢已确认的轮次」，flush 足够。
            self.file.flush()?;
        }
        self.seq = seq;
        Ok(seq)
    }
}

/// 读全部可解析的行。坏行（半写入、断电）跳过，不因为一行坏掉丢掉整段历史。
pub fn read_entries(path: &Path) -> Result<Vec<Entry>, StoreError> {
    if !path.exists() {
        return Ok(Vec::new());
    }
    let file = File::open(path)?;
    let mut entries = Vec::new();
    let mut expected = 1u64;
    for line in BufReader::new(file).lines() {
        let Ok(line) = line else { continue };
        if line.trim().is_empty() {
            continue;
        }
        let Ok(entry) = serde_json::from_str::<Entry>(&line) else {
            continue;
        };
        // 序号必须连续：乱序说明文件被外部改过，宁可在断点截断也不出错误转录。
        if entry.seq != expected {
            break;
        }
        expected += 1;
        entries.push(entry);
    }
    Ok(entries)
}


/// 一条日志条目算不算「一轮」，以及它的消息正文。
/// 与转录折叠的判定保持一致（见 transcript.rs）：用户 prompt、助手回复、工具结果各算一轮。
fn classify(entry: &Entry) -> Option<(bool, Option<&str>)> {
    let kind = entry.payload.get("type").and_then(Value::as_str)?;
    if entry.source == Source::Shell && kind == "prompt" {
        let text = entry.payload.get("text").and_then(Value::as_str);
        return Some((true, text));
    }
    if kind != "message_end" {
        return Some((false, None));
    }
    let role = entry
        .payload
        .get("message")
        .and_then(|message| message.get("role"))
        .and_then(Value::as_str)
        .unwrap_or("");
    Some((role == "assistant" || role == "toolResult", None))
}

fn is_prompt(entry: &Entry) -> bool {
    entry.source == Source::Shell
        && entry.payload.get("type").and_then(Value::as_str) == Some("prompt")
}


/// 一次追加附带的元信息：写入侧已经从事件里看出来了，不必让日志层再解析一遍。
pub struct AppendMeta<'a> {
    pub durable: bool,
    /// 这条事件算不算「一轮」（用户 prompt / 助手消息 / 工具结果）。
    pub is_turn: bool,
    /// 用户 prompt 的正文（只有 prompt 事件才给）。
    pub prompt_text: Option<&'a str>,
}

impl SessionJournal {
    /// 直接写入**已经序列化好**的 payload。
    ///
    /// 为什么需要它：转发路径上每条内核帧本来就要序列化一次发给前端。如果日志层
    /// 再 `serde_json::to_string(&Value)` 一遍，同一份帧就被序列化了两次；
    /// 大消息（`message_end` 带整段内容）时这笔开销很实在。
    /// 这里按 "\{"seq":…,"ts":…,"source":…,"payload":<raw>}" 拼一行，只解析一次、写一次。
    pub fn append_raw(
        &mut self,
        source: Source,
        payload_json: &str,
        meta: AppendMeta<'_>,
    ) -> Result<u64, StoreError> {
        let seq = self.seq + 1;
        let ts = now_ms();
        let source_tag = match source {
            Source::Kernel => "kernel",
            Source::Shell => "shell",
        };
        let mut line = String::with_capacity(payload_json.len() + 64);
        line.push_str("{\"seq\":");
        line.push_str(&seq.to_string());
        line.push_str(",\"ts\":");
        line.push_str(&ts.to_string());
        line.push_str(",\"source\":\"");
        line.push_str(source_tag);
        line.push_str("\",\"payload\":");
        line.push_str(payload_json);
        line.push_str("}\n");

        self.file.write_all(line.as_bytes())?;
        if meta.is_turn {
            self.message_count += 1;
        }
        if self.first_message.is_empty() {
            if let Some(text) = meta.prompt_text {
                self.first_message = text.chars().take(160).collect();
            }
        }
        if meta.durable {
            self.file.flush()?;
        }
        self.seq = seq;
        Ok(seq)
    }
}
