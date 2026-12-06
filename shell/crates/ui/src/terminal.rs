//! 壳侧终端：一个**持久**的交互式 shell 子进程（不是内核的 bash 工具）。
//!
//! 边界（写清楚，不然界面就是在撒谎）：
//! * 本机 cargo 缓存里没有 portable-pty（离线环境拉不到依赖），所以没有真 PTY。
//!   Windows 走 cmd.exe /D /Q /K + 持久 stdin/stdout 的退化方案，Unix 走 sh。
//!   同一个进程 = 同一份状态：cd 与 set / export 的环境变量跨命令保持。
//! * 没有 TTY 能力：全屏交互程序（vim / top / ssh 密码提示）会退化或直接失败。
//! * 没有 SIGINT 通道：面板上的「中断」= 杀掉这个 shell 进程并重建
//!   （目录尽量保留，正在跑的命令输出与未写进配置的临时变量会丢）。
//!
//! 为什么不用 bg::Job：一条命令一个 job 每次都是新进程，cd 就没了。
//! 这里的活线程只做「读行 + 回填」，绘制线程只读快照（std::thread + Arc<Mutex>，
//! 与 mcp.rs / browser.rs / envprobe.rs 同一套做法）。
//!
//! 完成判定靠哨兵行：每条命令后面追加一行
//! echo __RPIFORGE_END__<exit>__<cwd>（Windows 用 %errorlevel% / %CD%），
//! 读到它就算这条命令结束，顺手把退出码与工作目录回填进状态。

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};

/// 输出环形缓冲上限（行）
pub const MAX_LINES: usize = 2000;
/// 哨兵前缀
pub const MARKER: &str = "__RPIFORGE_END__";

#[derive(Clone, Debug, Default)]
pub struct TermState {
    pub lines: Vec<String>,
    /// 正在跑的命令（None = 空闲）
    pub busy: Option<String>,
    pub cwd: String,
    pub exit: Option<i32>,
    pub history: Vec<String>,
    /// 最近一次出错 / 提示（中断、shell 退出、启动失败）
    pub error: Option<String>,
    /// 进程已起（banner 已入缓冲）
    pub started: bool,
    /// 启动中（子进程还没就绪）
    pub starting: bool,
}

struct Inner {
    child: Option<Child>,
    stdin: Option<ChildStdin>,
    cwd: PathBuf,
}

pub struct Shell {
    state: Mutex<TermState>,
    inner: Mutex<Inner>,
    ctx: Mutex<Option<egui::Context>>,
}

static SHELL: OnceLock<Arc<Shell>> = OnceLock::new();

/// 全局唯一的持久 shell（一次会话一个）
pub fn global() -> Arc<Shell> {
    SHELL
        .get_or_init(|| {
            Arc::new(Shell {
                state: Mutex::new(TermState::default()),
                inner: Mutex::new(Inner { child: None, stdin: None, cwd: PathBuf::new() }),
                ctx: Mutex::new(None),
            })
        })
        .clone()
}

/// 绘制线程每帧调：记下 egui 上下文（后台线程用它唤醒重绘），没有就起进程。
pub fn ensure(ctx: &egui::Context, cwd: &Path) -> Arc<Shell> {
    let shell = global();
    shell.attach(ctx);
    shell.ensure_started(cwd);
    shell
}

impl Shell {
    fn attach(&self, ctx: &egui::Context) {
        let mut guard = match self.ctx.lock() {
            Ok(guard) => guard,
            Err(_) => return,
        };
        let same = guard.as_ref().map(|c| c == ctx).unwrap_or(false);
        if !same {
            *guard = Some(ctx.clone());
        }
    }

    fn repaint(&self) {
        if let Ok(guard) = self.ctx.lock() {
            if let Some(ctx) = guard.as_ref() {
                ctx.request_repaint();
            }
        }
    }

    pub fn snapshot(&self) -> TermState {
        self.state.lock().map(|guard| guard.clone()).unwrap_or_default()
    }

    /// 子进程还活着吗（顺便回收已退出的进程）
    fn alive(&self) -> bool {
        let mut guard = match self.inner.lock() {
            Ok(guard) => guard,
            Err(_) => return false,
        };
        let exited = match guard.child.as_mut() {
            Some(child) => match child.try_wait() {
                Ok(Some(status)) => Some(status.code().unwrap_or(-1)),
                Ok(None) => return true,
                Err(_) => None,
            },
            None => return false,
        };
        guard.child = None;
        guard.stdin = None;
        drop(guard);
        if let (Some(code), Ok(mut state)) = (exited, self.state.lock()) {
            state.error = Some(crate::itext!("shell 已退出（{code}）：下一次输入会重起一个"));
            state.started = false;
            state.busy = None;
        }
        false
    }

    /// 需要就起进程（后台线程里起，绘制线程不等）
    fn ensure_started(self: &Arc<Self>, cwd: &Path) {
        if self.alive() {
            return;
        }
        {
            let guard = match self.state.lock() {
                Ok(guard) => guard,
                Err(_) => return,
            };
            if guard.starting {
                return;
            }
        }
        let target = if cwd.is_dir() { cwd.to_path_buf() } else { PathBuf::from(".") };
        self.spawn(target);
    }

    /// 在 cwd 里起一个新 shell
    fn spawn(self: &Arc<Self>, cwd: PathBuf) {
        if let Ok(mut state) = self.state.lock() {
            state.starting = true;
            state.error = None;
        }
        let weak = Arc::downgrade(self);
        std::thread::spawn(move || {
            let result = spawn_process(&cwd);
            let Some(shell) = weak.upgrade() else { return };
            match result {
                Ok((child, stdin, stdout, stderr, label)) => {
                    if let Ok(mut guard) = shell.inner.lock() {
                        guard.child = Some(child);
                        guard.stdin = Some(stdin);
                        guard.cwd = cwd.clone();
                    }
                    if let Ok(mut state) = shell.state.lock() {
                        state.starting = false;
                        state.started = true;
                        state.cwd = cwd.display().to_string();
                        push_line(&mut state.lines, format!("会话已起：{label} · {}", cwd.display()));
                    }
                    // 交互提示符压成空白，免得每次都往输出里塞一行路径
                    shell.write_raw(prompt_init());
                    let readers = [Box::new(stdout) as Box<dyn Read + Send>, Box::new(stderr)];
                    for stream in readers {
                        let weak = Arc::downgrade(&shell);
                        std::thread::spawn(move || pump(weak, stream));
                    }
                }
                Err(error) => {
                    if let Ok(mut state) = shell.state.lock() {
                        state.starting = false;
                        state.started = false;
                        state.error = Some(crate::itext!("起 shell 失败：{error}"));
                    }
                }
            }
            shell.repaint();
        });
    }

    fn write_raw(&self, text: &str) {
        let mut guard = match self.inner.lock() {
            Ok(guard) => guard,
            Err(_) => return,
        };
        if let Some(stdin) = guard.stdin.as_mut() {
            let _ = stdin.write_all(text.as_bytes());
            let _ = stdin.flush();
        }
    }

    /// 发一条命令（同一进程里执行，状态跨命令保持）
    pub fn run(self: &Arc<Self>, command: &str) {
        let trimmed = command.trim();
        if trimmed.is_empty() {
            return;
        }
        if !self.alive() {
            let cwd = self.snapshot().cwd;
            self.ensure_started(Path::new(&cwd));
            if !self.state.lock().map(|state| state.started).unwrap_or(false) {
                return;
            }
        }
        {
            let mut guard = match self.state.lock() {
                Ok(guard) => guard,
                Err(_) => return,
            };
            push_line(&mut guard.lines, format!("› {trimmed}"));
            guard.busy = Some(trimmed.to_string());
            guard.exit = None;
            guard.error = None;
            remember(&mut guard.history, trimmed);
        }
        self.write_raw(&format!("{trimmed}{}{}", newline(), marker_line()));
        self.repaint();
    }

    /// 中断 = 杀掉 shell 并重建（无 PTY，发不出 SIGINT；写进文档与界面文案）
    pub fn interrupt(self: &Arc<Self>) {
        let cwd = {
            let mut guard = match self.inner.lock() {
                Ok(guard) => guard,
                Err(_) => return,
            };
            let cwd = guard.cwd.clone();
            if let Some(mut child) = guard.child.take() {
                kill_tree(&mut child);
            }
            guard.stdin = None;
            cwd
        };
        if let Ok(mut state) = self.state.lock() {
            state.busy = None;
            state.started = false;
            state.error = Some(crate::itext!("已中断：shell 进程被终止并重建（无 PTY，发不出 SIGINT）"));
        }
        let target = if cwd.as_os_str().is_empty() { PathBuf::from(".") } else { cwd };
        self.spawn(target);
        self.repaint();
    }

    /// 清空输出（面板「清空」用）
    pub fn clear(&self) {
        if let Ok(mut state) = self.state.lock() {
            state.lines.clear();
            state.error = None;
            state.exit = None;
        }
        self.repaint();
    }

    /// 收一行输出 / 一条哨兵（读者线程调用）
    fn feed(&self, line: &str) {
        let mut guard = match self.state.lock() {
            Ok(guard) => guard,
            Err(_) => return,
        };
        if let Some((code, cwd)) = parse_marker(line) {
            guard.busy = None;
            guard.exit = Some(code);
            if !cwd.is_empty() && Path::new(&cwd).is_dir() {
                guard.cwd = cwd.clone();
                if let Ok(mut inner) = self.inner.lock() {
                    inner.cwd = PathBuf::from(&cwd);
                }
            }
            return;
        }
        if line.trim().is_empty() {
            // cmd.exe 的空白提示符：不留空行噪音
            return;
        }
        push_line(&mut guard.lines, line.trim_end().to_string());
    }
}

fn pump(shell: std::sync::Weak<Shell>, stream: Box<dyn Read + Send>) {
    let mut reader = BufReader::new(stream);
    let mut buffer: Vec<u8> = Vec::new();
    loop {
        buffer.clear();
        match reader.read_until(b'\n', &mut buffer) {
            Ok(0) => break,
            Ok(_) => {
                let Some(shell) = shell.upgrade() else { return };
                let raw = String::from_utf8_lossy(&buffer).to_string();
                for piece in raw.split('\n') {
                    let piece = piece.trim_end_matches('\r');
                    if piece.is_empty() {
                        continue;
                    }
                    shell.feed(piece);
                }
                shell.repaint();
            }
            Err(_) => break,
        }
    }
}

/// 解析哨兵行 → (退出码, 目录)。不是哨兵返回 None。
pub fn parse_marker(line: &str) -> Option<(i32, String)> {
    let index = line.find(MARKER)?;
    let rest = line[index + MARKER.len()..].trim();
    let mut parts = rest.splitn(2, "__");
    let code = parts.next().unwrap_or("").trim().to_string();
    let cwd = parts.next().unwrap_or("").trim().to_string();
    // 命令把 %errorlevel% 弄成非数字（例如被引号包住）时不判失败
    let code = code.parse::<i32>().unwrap_or(-1);
    Some((code, cwd))
}

/// 缓冲追加：超过上限从头部丢
pub fn push_line(lines: &mut Vec<String>, line: String) {
    lines.push(line);
    if lines.len() > MAX_LINES {
        let surplus = lines.len() - MAX_LINES;
        lines.drain(0..surplus);
    }
}

/// 历史：同一条不连续记两次，上限 100 条
pub fn remember(history: &mut Vec<String>, command: &str) {
    if history.last().map(|last| last.as_str()) == Some(command) {
        return;
    }
    history.push(command.to_string());
    if history.len() > 100 {
        history.remove(0);
    }
}

#[cfg(windows)]
fn prompt_init() -> &'static str {
    // 提示符压成一个空格：不占行、也不干扰解析
    "prompt $S\r\n"
}

#[cfg(not(windows))]
fn prompt_init() -> &'static str {
    "PS1='' ; export PS1\n"
}

#[cfg(windows)]
fn newline() -> &'static str {
    "\r\n"
}

#[cfg(not(windows))]
fn newline() -> &'static str {
    "\n"
}

#[cfg(windows)]
fn marker_line() -> &'static str {
    "echo __RPIFORGE_END__%errorlevel%__%CD%\r\n"
}

#[cfg(not(windows))]
fn marker_line() -> &'static str {
    "echo \"__RPIFORGE_END__$?__$(pwd)\"\n"
}

#[cfg(windows)]
fn kill_tree(child: &mut Child) {
    // 只杀 cmd.exe 会留下子进程（比如 ping），用 taskkill /T 收整棵树
    let _ = Command::new("taskkill")
        .args(["/F", "/T", "/PID", &child.id().to_string()])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(0x0800_0000)
        .status();
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(not(windows))]
fn kill_tree(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
fn spawn_process(
    cwd: &Path,
) -> Result<(Child, ChildStdin, Box<dyn Read + Send>, Box<dyn Read + Send>, String), String> {
    let mut command = Command::new("cmd.exe");
    command
        .args(["/D", "/Q", "/K"])
        .current_dir(cwd)
        .env("TERM", "dumb")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(0x0800_0000);
    finish(command, "cmd.exe")
}

#[cfg(not(windows))]
fn spawn_process(
    cwd: &Path,
) -> Result<(Child, ChildStdin, Box<dyn Read + Send>, Box<dyn Read + Send>, String), String> {
    let mut command = Command::new("sh");
    command
        .current_dir(cwd)
        .env("TERM", "dumb")
        .env("PS1", "")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    finish(command, "sh")
}

fn finish(
    mut command: Command,
    label: &str,
) -> Result<(Child, ChildStdin, Box<dyn Read + Send>, Box<dyn Read + Send>, String), String> {
    let mut child = command.spawn().map_err(|error| error.to_string())?;
    let id = child.id();
    let stdin = child.stdin.take().ok_or_else(|| "拿不到 stdin".to_string())?;
    let stdout = child.stdout.take().ok_or_else(|| "拿不到 stdout".to_string())?;
    let stderr = child.stderr.take().ok_or_else(|| "拿不到 stderr".to_string())?;
    Ok((child, stdin, Box::new(stdout), Box::new(stderr), format!("{label} pid {id}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 哨兵行能拆出退出码与目录() {
        let (code, cwd) = parse_marker("__RPIFORGE_END__0__D:/Pi/RPiForge").unwrap();
        assert_eq!(code, 0);
        assert_eq!(cwd, "D:/Pi/RPiForge");
        let (code, cwd) = parse_marker("__RPIFORGE_END__127__/home/x").unwrap();
        assert_eq!(code, 127);
        assert_eq!(cwd, "/home/x");
    }

    #[test]
    fn 普通输出不是哨兵() {
        assert!(parse_marker("test result: ok. 95 passed").is_none());
        assert!(parse_marker("").is_none());
    }

    #[test]
    fn 缓冲按上限丢头部() {
        let mut lines: Vec<String> = Vec::new();
        for index in 0..(MAX_LINES + 5) {
            push_line(&mut lines, index.to_string());
        }
        assert_eq!(lines.len(), MAX_LINES);
        assert_eq!(lines.first().unwrap(), "5", "老行被丢掉");
    }

    /// 等到空闲（带超时，别让 CI 卡死）
    fn wait_idle(shell: &Shell, timeout: std::time::Duration) -> TermState {
        let start = std::time::Instant::now();
        loop {
            let state = shell.snapshot();
            if state.started && !state.starting && state.busy.is_none() {
                return state;
            }
            if start.elapsed() > timeout {
                return state;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    /// 验收：连续三条命令（cd 子目录 / pwd / echo）在同一个会话里生效。
    /// 这是真进程 + 真管道，不是 mock：跑不通就是持久 shell 不成立。
    #[test]
    fn 三条命令在同一个会话里保持目录() {
        let root = std::env::temp_dir().join("rpiforge-term-session");
        let sub = root.join("sub");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&sub).unwrap();
        let shell = global();
        shell.spawn(root.clone());
        let state = wait_idle(&shell, std::time::Duration::from_secs(20));
        assert!(state.started, "shell 要起得来：{:?}", state.error);
        assert!(state.cwd.ends_with("rpiforge-term-session"), "初始目录 {}", state.cwd);

        let _ = shell.alive(); // 收掉可能已退出的进程，让 run 自己重起
        shell.run("cd sub");
        let state = wait_idle(&shell, std::time::Duration::from_secs(20));
        assert!(state.cwd.ends_with("sub"), "cd 要生效：{}", state.cwd);

        #[cfg(windows)]
        let pwd = "cd";
        #[cfg(not(windows))]
        let pwd = "pwd";
        shell.run(pwd);
        let state = wait_idle(&shell, std::time::Duration::from_secs(20));
        assert!(
            state.lines.iter().any(|line| line.contains("sub")),
            "pwd 要打出子目录：{:?}",
            &state.lines[state.lines.len().saturating_sub(6)..]
        );

        shell.run("echo rpiforge-term-ok");
        let state = wait_idle(&shell, std::time::Duration::from_secs(20));
        assert!(
            state.lines.iter().any(|line| line.contains("rpiforge-term-ok")),
            "echo 的输出要读回来：{:?}",
            &state.lines[state.lines.len().saturating_sub(6)..]
        );
        assert_eq!(state.exit, Some(0), "退出码要回填");
    }

    #[test]
    fn 历史去重且不无界() {
        let mut history: Vec<String> = Vec::new();
        remember(&mut history, "cd sub");
        remember(&mut history, "cd sub");
        assert_eq!(history.len(), 1, "连续重复不记两次");
        remember(&mut history, "pwd");
        assert_eq!(history.len(), 2);
    }
}
