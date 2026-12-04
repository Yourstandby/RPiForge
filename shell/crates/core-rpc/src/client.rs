//! 内核子进程客户端：一行命令写 stdin，一行帧读 stdout。
//!
//! 不变量：
//! - 壳永不拿到内核的进程内对象，只有帧。这条边界让内核可以整块升级。
//! - 子进程随客户端一起死（`kill_on_drop`），不留孤儿。
//! - 未决命令在内核退出时统一失败，不让调用方永久挂起。

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::{broadcast, mpsc, oneshot};

use crate::args::{build_args, LaunchOptions};
use crate::protocol::{describe_error, parse_frame, Frame, Ready, Response};

const READY_TIMEOUT: Duration = Duration::from_secs(30);
const COMMAND_TIMEOUT: Duration = Duration::from_secs(120);
const EVENT_BUFFER: usize = 512;

#[derive(Debug, thiserror::Error)]
pub enum RpcError {
    #[error("启动内核失败：{0}")]
    Spawn(#[source] std::io::Error),
    #[error("内核没有在 {}s 内回 ready 帧", READY_TIMEOUT.as_secs())]
    NotReady,
    #[error("命令 {command} 失败：{detail}")]
    Command { command: String, detail: String },
    #[error("内核已退出，命令没有回应")]
    Exited,
    #[error("命令超过 {}s 没有回应", COMMAND_TIMEOUT.as_secs())]
    Timeout,
    #[error("命令必须是 JSON 对象")]
    NotAnObject,
}

/// 一条活着的内核会话。clone 共享同一条通道（内部是 Arc 语义）。
pub struct RpcSession {
    outgoing: mpsc::UnboundedSender<Value>,
    pending: Arc<Mutex<HashMap<String, oneshot::Sender<Response>>>>,
    events: broadcast::Sender<Value>,
    handshake: Ready,
    next_id: AtomicU64,
}

impl RpcSession {
    /// 起内核，等 ready 帧。ready 超时或子进程提前退出都算失败。
    pub async fn spawn(binary: &Path, options: &LaunchOptions) -> Result<Self, RpcError> {
        let mut child = Command::new(binary)
            .args(build_args(options))
            .current_dir(&options.cwd)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(RpcError::Spawn)?;

        let mut stdin = child.stdin.take().ok_or(RpcError::NotReady)?;
        let stdout = child.stdout.take().ok_or(RpcError::NotReady)?;

        let (outgoing, mut outbox) = mpsc::unbounded_channel::<Value>();
        let (events, _) = broadcast::channel::<Value>(EVENT_BUFFER);
        let pending: Arc<Mutex<HashMap<String, oneshot::Sender<Response>>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let (ready_tx, ready_rx) = oneshot::channel::<Ready>();

        // 写侧：串行化所有命令帧。
        tokio::spawn(async move {
            while let Some(command) = outbox.recv().await {
                let mut line = command.to_string();
                line.push('\n');
                if stdin.write_all(line.as_bytes()).await.is_err() || stdin.flush().await.is_err() {
                    break;
                }
            }
        });

        // 读侧：解析帧，回填 pending，其余广播成事件；子进程退出时收尾。
        let pending_reader = Arc::clone(&pending);
        let events_reader = events.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(stdout).lines();
            let mut ready_tx = Some(ready_tx);
            let mut child: Child = child;
            while let Ok(Some(line)) = lines.next_line().await {
                match parse_frame(&line) {
                    Some(Frame::Ready(ready)) => {
                        if let Some(tx) = ready_tx.take() {
                            let _ = tx.send(ready);
                        }
                    }
                    Some(Frame::Response(response)) => {
                        let key = response_key(&response);
                        let waiter = pending_reader
                            .lock()
                            .expect("pending 锁中毒")
                            .remove(&key);
                        if let Some(tx) = waiter {
                            let _ = tx.send(response);
                        }
                    }
                    Some(Frame::Event(event)) => {
                        // 没有订阅者不是错误：事件照样丢，界面自己决定要不要听。
                        let _ = events_reader.send(event);
                    }
                    // 杂音（日志、半写入行）：跳过。
                    None => {}
                }
            }
            let _ = child.kill().await;
            pending_reader.lock().expect("pending 锁中毒").clear();
        });

        let handshake = tokio::time::timeout(READY_TIMEOUT, ready_rx)
            .await
            .map_err(|_| RpcError::NotReady)?
            .map_err(|_| RpcError::Exited)?;

        Ok(Self {
            outgoing,
            pending,
            events,
            handshake,
            next_id: AtomicU64::new(0),
        })
    }

    pub fn handshake(&self) -> &Ready {
        &self.handshake
    }

    /// 能力判定以 ready 帧自报为准：缺命令就明确失败，不静默降级。
    pub fn supports_command(&self, name: &str) -> bool {
        self.handshake.supports_command(name)
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Value> {
        self.events.subscribe()
    }

    /// 发一条命令，等它自己的 response。返回 `result`，失败带上游原因。
    pub async fn call(&self, mut command: Value) -> Result<Value, RpcError> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        let Value::Object(object) = &mut command else {
            return Err(RpcError::NotAnObject);
        };
        object.insert("id".to_string(), json!(id));

        let key = id.to_string();
        let (tx, rx) = oneshot::channel();
        self.pending
            .lock()
            .expect("pending 锁中毒")
            .insert(key.clone(), tx);

        if self.outgoing.send(command).is_err() {
            self.pending.lock().expect("pending 锁中毒").remove(&key);
            return Err(RpcError::Exited);
        }

        let response = match tokio::time::timeout(COMMAND_TIMEOUT, rx).await {
            Ok(Ok(response)) => response,
            Ok(Err(_)) => return Err(RpcError::Exited),
            Err(_) => {
                self.pending.lock().expect("pending 锁中毒").remove(&key);
                return Err(RpcError::Timeout);
            }
        };

        if response.ok {
            Ok(response.result)
        } else {
            Err(RpcError::Command {
                command: response
                    .command
                    .clone()
                    .unwrap_or_else(|| "unknown".to_string()),
                detail: describe_error(&response.error),
            })
        }
    }
}

fn response_key(response: &Response) -> String {
    match &response.id {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Number(number)) => number.to_string(),
        _ => String::new(),
    }
}
