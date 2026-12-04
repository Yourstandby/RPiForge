//! 壳的会话注册表 + 会话日志。
//!
//! 只用 `std::sync::Mutex`：临界区永远是「取一个 Arc / 插一条 / 追加一行」，不跨 await。

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use rpiforge_core_rpc::RpcSession;
use rpiforge_session_store::{SessionJournal, SessionStore};

pub struct LiveSession {
    pub rpc: Arc<RpcSession>,
    pub cwd: String,
    pub session_dir: String,
}

pub struct AppState {
    sessions: Mutex<HashMap<String, LiveSession>>,
    journals: Mutex<HashMap<String, Arc<Mutex<SessionJournal>>>>,
    store: Arc<SessionStore>,
}

impl AppState {
    pub fn new(store: Arc<SessionStore>) -> Self {
        Self {
            sessions: Mutex::new(HashMap::new()),
            journals: Mutex::new(HashMap::new()),
            store,
        }
    }

    pub fn store(&self) -> &Arc<SessionStore> {
        &self.store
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
