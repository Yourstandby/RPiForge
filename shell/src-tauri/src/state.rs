//! 壳的会话注册表 + 会话日志。
//!
//! 只用 `std::sync::Mutex`：临界区永远是「取一个 Arc / 插一条 / 追加一行」，不跨 await。

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use rpiforge_core_rpc::RpcSession;
use rpiforge_session_store::{SessionJournal, SessionMeta, SessionStore, Transcript};

pub struct LiveSession {
    pub rpc: Arc<RpcSession>,
    pub cwd: String,
    pub session_dir: String,
}

pub struct AppState {
    sessions: Mutex<HashMap<String, LiveSession>>,
    journals: Mutex<HashMap<String, Arc<Mutex<SessionJournal>>>>,
    store: Arc<SessionStore>,
    // ---- 读缓存 ----
    //
    // 界面按 2 秒级轮询 /api/sessions。没有缓存时每次轮询都要 read_dir + 逐个读
    // meta.json（实测 0.6ms/会话，200 会话约 117ms），transcript 还要把整份
    // events.jsonl 重新解析一遍。
    // 缓存键选「可校验的版本号」（last_seq），不是纯时间：时间只能挡住高频重复，
    // 挡不住「刚写完就读到旧值」。
    meta_cache: Mutex<Option<(std::time::Instant, Vec<SessionMeta>)>>,
    transcript_cache: Mutex<HashMap<String, (u64, Arc<Transcript>)>>,
    /// 内核内置模型目录（spawn 一次约 40ms，缓存 10 分钟）。
    models_cache: Mutex<Option<(std::time::Instant, Vec<(String, String)>)>>,
    /// 预热内核（最多一条）
    warm: Mutex<Option<WarmKernel>>,
    /// 正在预热中：新建会话时宁可等它，也不要再起第二个内核（两个内核抢 IO 实测 1.6s）
    pub warm_pending: std::sync::atomic::AtomicBool,
    /// 进程面板订阅过的 cwd：事件监听按这个集合盯 .pi-tasks（最多记 8 个）
    pub process_watch: Mutex<Vec<String>>,
}

/// 一条已经起好、等被接管的会话内核
pub struct WarmKernel {
    pub id: String,
    pub cwd: String,
    pub rpc: Arc<RpcSession>,
    pub at: std::time::Instant,
}

impl AppState {
    pub fn new(store: Arc<SessionStore>) -> Self {
        Self {
            sessions: Mutex::new(HashMap::new()),
            journals: Mutex::new(HashMap::new()),
            store,
            meta_cache: Mutex::new(None),
            transcript_cache: Mutex::new(HashMap::new()),
            models_cache: Mutex::new(None),
            warm: Mutex::new(None),
            warm_pending: std::sync::atomic::AtomicBool::new(false),
            process_watch: Mutex::new(Vec::new()),
        }
    }

    pub fn store(&self) -> &Arc<SessionStore> {
        &self.store
    }

    /// 预热好的内核（起进程 + 握手约 520–830ms，见 docs/dev/perf-tauri.md）。
    /// 只放一条：新建会话时直接接管，用户不用等内核启动。
    pub fn warm_slot(&self) -> std::sync::MutexGuard<'_, Option<WarmKernel>> {
        self.warm.lock().expect("预热槽锁中毒")
    }

    pub fn insert(&self, id: String, session: LiveSession) {
        self.sessions
            .lock()
            .expect("会话表锁中毒")
            .insert(id, session);
    }

    /// 取出可用的 RPC 句柄。Arc 克隆后锁就放了，之后 await 期间不持锁。
    pub fn rpc(&self, id: &str) -> Option<Arc<RpcSession>> {
        self.sessions
            .lock()
            .expect("会话表锁中毒")
            .get(id)
            .map(|entry| Arc::clone(&entry.rpc))
    }

    pub fn ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = self
            .sessions
            .lock()
            .expect("会话表锁中毒")
            .keys()
            .cloned()
            .collect();
        ids.sort();
        ids
    }

    pub fn remove(&self, id: &str) -> bool {
        let removed = self
            .sessions
            .lock()
            .expect("会话表锁中毒")
            .remove(id)
            .is_some();
        // 日志句柄一起放掉：会话关了就不该再有人往里写。
        self.journals.lock().expect("日志表锁中毒").remove(id);
        removed
    }

    pub fn attach_journal(&self, id: String, journal: Arc<Mutex<SessionJournal>>) {
        self.journals
            .lock()
            .expect("日志表锁中毒")
            .insert(id, journal);
    }

    pub fn journal(&self, id: &str) -> Option<Arc<Mutex<SessionJournal>>> {
        self.journals
            .lock()
            .expect("日志表锁中毒")
            .get(id)
            .map(Arc::clone)
    }

    /// 当前可用工作目录：最近一条会话的 cwd；没有就退回进程 cwd。
    pub fn default_cwd(&self) -> Option<String> {
        let recent = self
            .sessions
            .lock()
            .expect("会话表锁中毒")
            .values()
            .next()
            .map(|entry| entry.cwd.clone());
        recent.or_else(|| std::env::current_dir().ok().map(|dir| dir.display().to_string()))
    }

    /// 只读快照：cwd 与落盘目录，给前端列表用。
    pub fn snapshot(&self, id: &str) -> Option<(String, String)> {
        self.sessions
            .lock()
            .expect("会话表锁中毒")
            .get(id)
            .map(|entry| (entry.cwd.clone(), entry.session_dir.clone()))
    }
}


impl AppState {
    /// 会话列表（500 ms 缓存）。写入侧在提交点/关闭时调 invalidate_meta。
    pub fn list_meta_cached(&self) -> Vec<SessionMeta> {
        if let Some((at, cached)) = self.meta_cache.lock().expect("meta 缓存锁中毒").as_ref() {
            if at.elapsed() < std::time::Duration::from_millis(500) {
                return cached.clone();
            }
        }
        let fresh = self.store.list().unwrap_or_default();
        *self.meta_cache.lock().expect("meta 缓存锁中毒") =
            Some((std::time::Instant::now(), fresh.clone()));
        fresh
    }

    pub fn invalidate_meta(&self) {
        *self.meta_cache.lock().expect("meta 缓存锁中毒") = None;
    }

    /// 转录（按 last_seq 校验的缓存）。
    ///
    /// 缓存键是「这份转录对应的 last_seq」：日志追加、或别的写入方改过，
    /// last_seq 一变就重算。既不会读到旧值，也不必每次解析整份日志。
    pub fn transcript_cached(&self, session_id: &str) -> Option<Arc<Transcript>> {
        let live_seq = self
            .journal(session_id)
            .map(|journal| journal.lock().expect("日志锁中毒").last_seq());
        let seq = match live_seq {
            Some(seq) => seq,
            None => self
                .store
                .read_meta(session_id)
                .map(|meta| meta.last_seq)
                .unwrap_or(0),
        };
        {
            let cache = self.transcript_cache.lock().expect("转录缓存锁中毒");
            if let Some((cached_seq, transcript)) = cache.get(session_id) {
                if *cached_seq == seq {
                    return Some(Arc::clone(transcript));
                }
            }
        }
        let transcript = Arc::new(self.store.transcript(session_id).ok()?);
        let mut cache = self.transcript_cache.lock().expect("转录缓存锁中毒");
        cache.insert(session_id.to_string(), (seq, Arc::clone(&transcript)));
        if cache.len() > 64 {
            // 上界：桌面端会话数有限，超过就整体清掉，避免无界增长。
            cache.clear();
        }
        Some(transcript)
    }

    pub fn forget_session(&self, session_id: &str) {
        self.transcript_cache
            .lock()
            .expect("转录缓存锁中毒")
            .remove(session_id);
        self.invalidate_meta();
    }
}


#[cfg(test)]
mod cache_tests {
    use super::*;
    use rpiforge_session_store::{SessionMeta, Source};
    use serde_json::json;

    fn temp_store(name: &str) -> (std::path::PathBuf, Arc<SessionStore>) {
        let dir = std::env::temp_dir().join(format!("rpiforge-cache-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = Arc::new(SessionStore::new(&dir).unwrap());
        (dir, store)
    }

    fn meta(id: &str, created: i64) -> SessionMeta {
        SessionMeta {
            session_id: id.to_string(),
            cwd: "D:/work".to_string(),
            session_dir: "D:/sessions".to_string(),
            kernel_session_file: None,
            pi_baseline: "1.2.0".to_string(),
            created_at: created,
            last_seq: 0,
            message_count: 0,
            first_message: String::new(),
        }
    }

    #[test]
    fn meta_cache_serves_repeat_calls_until_invalidated() {
        let (dir, store) = temp_store("meta");
        store.write_meta(&meta("a", 1)).unwrap();
        let state = AppState::new(Arc::clone(&store));

        let first = state.list_meta_cached();
        assert_eq!(first.len(), 1);

        // 直接在磁盘上加一个会话：缓存期内看不到（证明真的在缓存，不是每次读盘）。
        store.write_meta(&meta("b", 2)).unwrap();
        assert_eq!(state.list_meta_cached().len(), 1);

        // 失效后立刻看得到（证明缓存能被写入侧打掉，不会读到旧值）。
        state.invalidate_meta();
        assert_eq!(state.list_meta_cached().len(), 2);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn transcript_cache_keys_on_seq() {
        let (dir, store) = temp_store("transcript");
        store.write_meta(&meta("a", 1)).unwrap();
        let mut journal = store.open_journal("a").unwrap();
        journal
            .append(Source::Shell, json!({ "type": "prompt", "text": "第一句" }))
            .unwrap();
        drop(journal);
        store.touch_last_seq("a", 1).unwrap();

        let state = AppState::new(Arc::clone(&store));
        let first = state.transcript_cached("a").expect("首次折叠");
        assert_eq!(first.turns.len(), 1);

        // 只有日志变了、meta 的 last_seq 没变：应该读到旧的（缓存命中）。
        let mut journal = store.open_journal("a").unwrap();
        journal
            .append(Source::Shell, json!({ "type": "prompt", "text": "第二句" }))
            .unwrap();
        drop(journal);
        assert_eq!(state.transcript_cached("a").expect("缓存").turns.len(), 1);

        // meta 跟上之后必须重算（seq 是缓存键）。
        store.touch_last_seq("a", 2).unwrap();
        assert_eq!(state.transcript_cached("a").expect("重算").turns.len(), 2);

        let _ = std::fs::remove_dir_all(&dir);
    }
}


impl AppState {
    /// 内核内置模型目录（缓存 10 分钟）。模型表只在内核升级时变，不必反复 spawn。
    pub fn kernel_models_cached(&self) -> Vec<(String, String)> {
        {
            let cache = self.models_cache.lock().expect("模型缓存锁中毒");
            if let Some((at, models)) = cache.as_ref() {
                if at.elapsed() < std::time::Duration::from_secs(600) {
                    return models.clone();
                }
            }
        }
        let models = crate::api::kernel_models_for_cache();
        *self.models_cache.lock().expect("模型缓存锁中毒") =
            Some((std::time::Instant::now(), models.clone()));
        models
    }

    pub fn invalidate_models(&self) {
        *self.models_cache.lock().expect("模型缓存锁中毒") = None;
    }
}
