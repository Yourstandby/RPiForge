//! 壳自己的会话存储：事件日志（追加写）+ 转录重建（只读）。
//!
//! 与内核的分工：内核的 v4 会话文件是**内核的**真相，壳不解析；壳的日志是**界面的**真相，
//! 内核不在也能重建。两者只通过 `kernel_session_file` 这个路径互相指认。

pub mod journal;
pub mod transcript;

use std::fs;
use std::path::{Path, PathBuf};

pub use journal::{validate_session_id, AppendMeta, Entry, SessionJournal, SessionMeta, Source, StoreError, JOURNAL_FILE, META_FILE};
pub use transcript::{fold, ToolCall, Transcript, Turn};

/// 一个会话根目录下的所有会话。目录结构：
///
/// ```text
/// <root>/<session-id>/events.jsonl   事件日志
/// <root>/<session-id>/meta.json      元数据（cwd、内核会话文件、基线）
/// ```
pub struct SessionStore {
    root: PathBuf,
}

impl SessionStore {
    pub fn new(root: impl Into<PathBuf>) -> Result<Self, StoreError> {
        let root = root.into();
        fs::create_dir_all(&root)?;
        Ok(Self { root })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn session_dir(&self, session_id: &str) -> Result<PathBuf, StoreError> {
        validate_session_id(session_id)?;
        Ok(self.root.join(session_id))
    }

    pub fn open_journal(&self, session_id: &str) -> Result<SessionJournal, StoreError> {
        SessionJournal::open(&self.session_dir(session_id)?)
    }

    pub fn write_meta(&self, meta: &SessionMeta) -> Result<(), StoreError> {
        let dir = self.session_dir(&meta.session_id)?;
        fs::create_dir_all(&dir)?;
        let path = dir.join(META_FILE);
        let body = serde_json::to_vec_pretty(meta)?;
        // 先写临时文件再改名：崩溃时不会留下半截 meta。
        let tmp = dir.join(format!("{META_FILE}.tmp"));
        fs::write(&tmp, body)?;
        fs::rename(&tmp, &path)?;
        Ok(())
    }

    pub fn read_meta(&self, session_id: &str) -> Result<SessionMeta, StoreError> {
        let path = self.session_dir(session_id)?.join(META_FILE);
        if !path.exists() {
            return Err(StoreError::NotFound(session_id.to_string()));
        }
        let body = fs::read(path)?;
        Ok(serde_json::from_slice(&body)?)
    }

    pub fn entries(&self, session_id: &str) -> Result<Vec<Entry>, StoreError> {
        let dir = self.session_dir(session_id)?;
        journal::read_entries(&dir.join(JOURNAL_FILE))
    }

    /// 从磁盘重建转录。不碰内核、不需要内核在线。
    pub fn transcript(&self, session_id: &str) -> Result<Transcript, StoreError> {
        Ok(fold(&self.entries(session_id)?))
    }

    /// 列会话，按创建时间倒序。meta 坏掉的目录跳过（不是致命错误）。
    pub fn list(&self) -> Result<Vec<SessionMeta>, StoreError> {
        let mut metas = Vec::new();
        let Ok(dirs) = fs::read_dir(&self.root) else {
            return Ok(metas);
        };
        for entry in dirs.flatten() {
            if !entry.path().is_dir() {
                continue;
            }
            let Ok(body) = fs::read(entry.path().join(META_FILE)) else {
                continue;
            };
            if let Ok(meta) = serde_json::from_slice::<SessionMeta>(&body) {
                metas.push(meta);
            }
        }
        metas.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        Ok(metas)
    }

    /// 更新最后序号（会话结束时调一次，列表页不必去读每个 events.jsonl）。
    pub fn touch_last_seq(&self, session_id: &str, last_seq: u64) -> Result<(), StoreError> {
        let mut meta = self.read_meta(session_id)?;
        if meta.last_seq >= last_seq {
            return Ok(());
        }
        meta.last_seq = last_seq;
        self.write_meta(&meta)
    }

    /// 更新派生统计（轮数 / 首条消息 / 最后序号）。写入侧在提交点调用，
    /// 结果是 /api/sessions 直接读 meta，O(1)/会话，不再逐条解析 events.jsonl。
    pub fn touch_progress(
        &self,
        session_id: &str,
        last_seq: u64,
        message_count: u64,
        first_message: Option<&str>,
    ) -> Result<(), StoreError> {
        let mut meta = self.read_meta(session_id)?;
        meta.last_seq = meta.last_seq.max(last_seq);
        meta.message_count = message_count;
        if meta.first_message.is_empty() {
            if let Some(text) = first_message {
                meta.first_message = text.chars().take(160).collect();
            }
        }
        self.write_meta(&meta)
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn temp_root(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rpiforge-store-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    fn kernel(event: serde_json::Value) -> serde_json::Value {
        event
    }

    #[test]
    fn append_and_read_keeps_sequence() {
        let root = temp_root("append");
        let store = SessionStore::new(&root).unwrap();
        let mut journal = store.open_journal("s1").unwrap();
        assert_eq!(journal.append(Source::Shell, json!({"type":"prompt","text":"hi"})).unwrap(), 1);
        assert_eq!(journal.append(Source::Kernel, json!({"type":"agent_start"})).unwrap(), 2);
        drop(journal);

        // 重开接着写：序号从磁盘续，不从头来。
        let mut journal = store.open_journal("s1").unwrap();
        assert_eq!(journal.last_seq(), 2);
        assert_eq!(journal.append(Source::Kernel, json!({"type":"turn_start"})).unwrap(), 3);

        let entries = store.entries("s1").unwrap();
        assert_eq!(entries.iter().map(|e| e.seq).collect::<Vec<_>>(), vec![1, 2, 3]);
        assert_eq!(entries[0].source, Source::Shell);
    }

    #[test]
    fn half_written_tail_is_skipped_not_fatal() {
        let root = temp_root("halfwrite");
        let store = SessionStore::new(&root).unwrap();
        let mut journal = store.open_journal("s1").unwrap();
        journal.append(Source::Kernel, json!({"type":"agent_start"})).unwrap();
        let path = journal.path().to_path_buf();
        drop(journal);
        // 模拟断电：最后一行只有半截。
        let mut text = fs::read_to_string(&path).unwrap();
        text.push_str("{\"seq\":2,\"ts\":1,\"source\":\"kernel\",\"payl");
        fs::write(&path, text).unwrap();

        let entries = store.entries("s1").unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(store.transcript("s1").unwrap().last_seq, 1);
    }

    #[test]
    fn fold_rebuilds_real_event_shapes() {
        let root = temp_root("fold");
        let store = SessionStore::new(&root).unwrap();
        let mut journal = store.open_journal("smoke").unwrap();
        journal.append(Source::Shell, json!({"type":"prompt","text":"读一下 smoke.txt"})).unwrap();
        journal.append(Source::Kernel, kernel(json!({"type":"agent_start"}))).unwrap();
        journal
            .append(Source::Kernel, kernel(json!({
                "type": "message_end",
                "message": {
                    "role": "assistant",
                    "kind": "assistant",
                    "model": "smoke-model",
                    "stopReason": "tooluse",
                    "content": [{
                        "type": "toolCall",
                        "id": "call_smoke_1",
                        "name": "read",
                        "arguments": {"path": "smoke.txt"}
                    }]
                }
            })))
            .unwrap();
        journal
            .append(Source::Kernel, kernel(json!({
                "type": "message_end",
                "message": {
                    "role": "toolResult",
                    "kind": "tool_result",
                    "toolName": "read",
                    "toolCallId": "call_smoke_1",
                    "isError": false,
                    "content": [{"type": "text", "text": "rpi-smoke-ok\n"}]
                }
            })))
            .unwrap();
        journal
            .append(Source::Kernel, kernel(json!({
                "type": "message_end",
                "message": {
                    "role": "assistant",
                    "kind": "assistant",
                    "model": "smoke-model",
                    "stopReason": "stop",
                    "content": [{"type": "text", "text": "smoke-done"}]
                }
            })))
            .unwrap();
        journal
            .append(Source::Kernel, kernel(json!({
                "type": "agent_settled",
                "outcome": "completed",
                "finalText": "smoke-done",
                "error": null
            })))
            .unwrap();
        drop(journal);

        let transcript = store.transcript("smoke").unwrap();
        assert_eq!(transcript.turns.len(), 5);
        let Turn::User { text, .. } = &transcript.turns[0] else { panic!("首条应是用户消息") };
        assert_eq!(text, "读一下 smoke.txt");
        let Turn::Assistant { tool_calls, stop_reason, .. } = &transcript.turns[1] else { panic!() };
        assert_eq!(tool_calls[0].name, "read");
        assert_eq!(stop_reason.as_deref(), Some("tooluse"));
        let Turn::Tool { name, text, is_error, .. } = &transcript.turns[2] else { panic!() };
        assert_eq!(name.as_deref(), Some("read"));
        assert_eq!(text, "rpi-smoke-ok\n");
        assert!(!is_error);
        let Turn::Assistant { text, .. } = &transcript.turns[3] else { panic!() };
        assert_eq!(text, "smoke-done");
        let Turn::RunEnd { outcome, .. } = &transcript.turns[4] else { panic!() };
        assert_eq!(outcome, "completed");

        // 重建必须是幂等的：同一份日志两次折叠，序列化结果逐字节一致。
        let again = store.transcript("smoke").unwrap();
        assert_eq!(
            serde_json::to_vec(&transcript).unwrap(),
            serde_json::to_vec(&again).unwrap()
        );
        // 6 条日志条目（含不折叠的 agent_start），转录 5 轮。
        assert_eq!(transcript.last_seq, 6);
    }

    #[test]
    fn deltas_never_leak_into_transcript() {
        let root = temp_root("deltas");
        let store = SessionStore::new(&root).unwrap();
        let mut journal = store.open_journal("s1").unwrap();
        // 只收到增量、没收到完整消息：转录里不该出现半截文本。
        journal
            .append(Source::Kernel, json!({
                "type": "message_update",
                "eventType": "text_delta",
                "delta": "smoke-"
            }))
            .unwrap();
        drop(journal);
        assert!(store.transcript("s1").unwrap().turns.is_empty());
    }

    #[test]
    fn meta_roundtrip_and_list_order() {
        let root = temp_root("meta");
        let store = SessionStore::new(&root).unwrap();
        for (id, created) in [("a", 10), ("b", 20)] {
            store
                .write_meta(&SessionMeta {
                    session_id: id.to_string(),
                    cwd: "D:/work".to_string(),
                    session_dir: "D:/sessions".to_string(),
                    kernel_session_file: Some("D:/sessions/x.jsonl".to_string()),
                    pi_baseline: "1.2.0".to_string(),
                    created_at: created,
                    last_seq: 0,
                    message_count: 0,
                    first_message: String::new(),
                })
                .unwrap();
        }
        let listed = store.list().unwrap();
        assert_eq!(listed.iter().map(|m| m.session_id.as_str()).collect::<Vec<_>>(), vec!["b", "a"]);
        store.touch_last_seq("a", 7).unwrap();
        assert_eq!(store.read_meta("a").unwrap().last_seq, 7);
    }

    #[test]
    fn session_id_cannot_escape_root() {
        let root = temp_root("escape");
        let store = SessionStore::new(&root).unwrap();
        assert!(matches!(store.open_journal("../evil"), Err(StoreError::InvalidSessionId(_))));
        assert!(matches!(store.open_journal(""), Err(StoreError::InvalidSessionId(_))));
    }
}

