//! 内核子进程客户端：一行命令写 stdin，一行帧读 stdout。
//!
//! 不变量：
//! - 壳永不拿到内核的进程内对象，只有帧。这条边界让内核可以整块升级。
//! - 子进程随会话一起死：`Drop` 发 abort，读任务 kill 子进程，另加 `kill_on_drop` 兜底。
//! - 未决命令在内核退出时统一失败，调用方不会永久挂起。
//! - stderr 一直留最近 32 行：内核**没凭据时直接退出、连 ready 都不发**，
//!   只报「30 秒超时」等于把真正原因藏起来。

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
const STDERR_LINES: usize = 32;

#[derive(Debug, thiserror::Error)]
pub enum RpcError {
    #[error("启动内核失败：{0}")]
    Spawn(#[source] std::io::Error),
    #[error("内核 {}s 内没有回 ready 帧。stderr 末尾：\n{detail}", READY_TIMEOUT.as_secs())]
    NotReady { detail: String },
    #[error("命令 {command} 失败：{detail}")]
    Command { command: String, detail: String },
    #[error("内核进程已退出。stderr 末尾：\n{detail}")]
    Exited { detail: String },
    #[error("命令超过 {}s 没有回应", COMMAND_TIMEOUT.as_secs())]
    Timeout,
    #[error("命令必须是 JSON 对象")]
    NotAnObject,
}

/// 一条活着的内核会话。
pub struct RpcSession {
    outgoing: mpsc::UnboundedSender<Value>,
    pending: Arc<Mutex<HashMap<String, oneshot::Sender<Response>>>>,
    events: broadcast::Sender<Value>,
    handshake: Ready,
    stderr_tail: Arc<Mutex<Vec<String>>>,
    next_id: AtomicU64,
    abort: Mutex<Option<oneshot::Sender<()>>>,
}

impl Drop for RpcSession {
    fn drop(&mut self) {
        // 显式收尾：不等最后一个 channel 引用消失，直接让读任务 kill 子进程。
        if let Some(tx) = self.abort.lock().expect("abort 锁中毒").take() {
            let _ = tx.send(());
        }
    }
}

impl RpcSession {
    /// 起内核，等 ready 帧。提前退出会带上 stderr，超时会带上 stderr。
    pub async fn spawn(binary: &Path, options: &LaunchOptions) -> Result<Self, RpcError> {
        let mut child = Command::new(binary)
            .args(build_args(options))
            .current_dir(&options.cwd)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(RpcError::Spawn)?;

        let pipe_missing = || RpcError::NotReady {
            detail: "内核没有提供 stdin/stdout 管道".to_string(),
        };
        let mut stdin = child.stdin.take().ok_or_else(pipe_missing)?;
        let stdout = child.stdout.take().ok_or_else(pipe_missing)?;

        // stderr 尾部：只留最近 32 行，避免内核刷日志把内存吃掉。
        let stderr_tail: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        if let Some(stderr) = child.stderr.take() {
            let tail = Arc::clone(&stderr_tail);
            tokio::spawn(async move {
                let mut lines = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    let mut guard = tail.lock().expect("stderr 锁中毒");
                    guard.push(line);
                    if guard.len() > STDERR_LINES {
                        guard.remove(0);
                    }
                }
            });
        }

        let (outgoing, mut outbox) = mpsc::unbounded_channel::<Value>();
        let (events, _) = broadcast::channel::<Value>(EVENT_BUFFER);
        let pending: Arc<Mutex<HashMap<String, oneshot::Sender<Response>>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let (ready_tx, ready_rx) = oneshot::channel::<Ready>();
        let (abort_tx, mut abort_rx) = oneshot::channel::<()>();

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

        // 读侧：解析帧，回填 pending，其余广播成事件；收到 abort 或 EOF 就 kill 子进程。
        let pending_reader = Arc::clone(&pending);
        let events_reader = events.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(stdout).lines();
            let mut ready_tx = Some(ready_tx);
            let mut child: Child = child;
            loop {
                tokio::select! {
                    _ = &mut abort_rx => {
                        let _ = child.kill().await;
                        break;
                    }
                    line = lines.next_line() => {
                        match line {
                            Ok(Some(line)) => {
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
                                        // 没有订阅者不是错误。
                                        let _ = events_reader.send(event);
                                    }
                                    // 杂音（日志、半写入行）：跳过。
                                    None => {}
                                }
                            }
                            // EOF 或读错误：内核没了。
                            _ => break,
                        }
                    }
                }
            }
            let _ = child.kill().await;
            pending_reader.lock().expect("pending 锁中毒").clear();
        });

        let handshake = match tokio::time::timeout(READY_TIMEOUT, ready_rx).await {
            Ok(Ok(ready)) => ready,
            Ok(Err(_)) => {
                return Err(RpcError::Exited {
                    detail: stderr_snapshot(&stderr_tail),
                })
            }
            Err(_) => {
                return Err(RpcError::NotReady {
                    detail: stderr_snapshot(&stderr_tail),
                })
            }
        };

        Ok(Self {
            outgoing,
            pending,
            events,
            handshake,
            stderr_tail,
            next_id: AtomicU64::new(0),
            abort: Mutex::new(Some(abort_tx)),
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

    /// 内核最近输出的 32 行 stderr。界面报错时附上，省一轮排障。
    pub fn stderr_tail(&self) -> String {
        stderr_snapshot(&self.stderr_tail)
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
            return Err(RpcError::Exited {
                detail: stderr_snapshot(&self.stderr_tail),
            });
        }

        let response = match tokio::time::timeout(COMMAND_TIMEOUT, rx).await {
            Ok(Ok(response)) => response,
            Ok(Err(_)) => {
                return Err(RpcError::Exited {
                    detail: stderr_snapshot(&self.stderr_tail),
                })
            }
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

fn stderr_snapshot(tail: &Arc<Mutex<Vec<String>>>) -> String {
    let guard = tail.lock().expect("stderr 锁中毒");
    if guard.is_empty() {
        return "(stderr 为空)".to_string();
    }
    guard.join("
")
}

fn response_key(response: &Response) -> String {
    match &response.id {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Number(number)) => number.to_string(),
        _ => String::new(),
    }
}
