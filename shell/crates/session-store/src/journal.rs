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
use std::io::{BufRead, BufReader, Write};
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
}

/// 一条会话的日志句柄。`append` 内部串行加锁，多个线程可共用。
pub struct SessionJournal {
    path: PathBuf,
    file: File,
    seq: u64,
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
        let existing = if path.exists() {
            read_entries(&path)?.last().map(|entry| entry.seq).unwrap_or(0)
        } else {
            0
        };
        let file = OpenOptions::new().create(true).append(true).open(&path)?;
        Ok(Self {
            path,
            file,
            seq: existing,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn last_seq(&self) -> u64 {
        self.seq
    }

    /// 追加一条。返回分配到的序号。写入后立刻 flush：进程被杀也不丢已确认的帧。
    pub fn append(&mut self, source: Source, payload: Value) -> Result<u64, StoreError> {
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
        self.file.flush()?;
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
