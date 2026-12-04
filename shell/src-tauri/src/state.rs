//! 壳的会话注册表。一条会话 = 一个内核子进程 + 它落在哪个目录。
//!
//! 只用 `std::sync::Mutex`：临界区永远是「取一个 Arc / 插一条」，不跨 await。

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use rpiforge_core_rpc::RpcSession;

pub struct LiveSession {
    pub rpc: Arc<RpcSession>,
    pub cwd: String,
    pub session_dir: String,
}

#[derive(Default)]
pub struct AppState {
    sessions: Mutex<HashMap<String, LiveSession>>,
}

impl AppState {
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
        self.sessions
            .lock()
            .expect("会话表锁中毒")
            .remove(id)
            .is_some()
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
