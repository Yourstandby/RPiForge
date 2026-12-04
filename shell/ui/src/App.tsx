import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

// 与 src-tauri/src/commands.rs 里的结构体逐字对应（Rust 侧不做 rename_all）。
interface SessionInfo {
  session_id: string;
  cwd: string;
  session_dir: string;
  pi_baseline: string;
  supported_commands: string[];
  supported_events: string[];
}

interface CoreStatus {
  binary: string;
  pi_baseline: string;
  session_count: number;
}

interface Envelope {
  sessionId: string;
  event: Record<string, unknown>;
}

/** 事件里的文本增量：上游放在 assistantMessageEvent，也在帧顶层重复一份。 */
function textDelta(event: Record<string, unknown>): string | null {
  const inner = event.assistantMessageEvent as Record<string, unknown> | undefined;
  if (inner?.type === "text_delta" && typeof inner.delta === "string") return inner.delta;
  if (event.eventType === "text_delta" && typeof event.delta === "string") return event.delta;
  return null;
}

function asLine(event: Record<string, unknown>): string {
  const type = typeof event.type === "string" ? event.type : "?";
  const rest = Object.entries(event)
    .filter(([key]) => !["type", "assistantMessageEvent", "eventType", "delta"].includes(key))
    .map(([key, value]) => `${key}=${JSON.stringify(value)}`)
    .join(" ");
  return rest ? `${type} ${rest}` : type;
}

export default function App() {
  const [cwd, setCwd] = useState("");
  const [status, setStatus] = useState<string>("未起内核");
  const [session, setSession] = useState<SessionInfo | null>(null);
  const [log, setLog] = useState<string[]>([]);
  const [stream, setStream] = useState("");
  const [prompt, setPrompt] = useState("");
  const [busy, setBusy] = useState(false);
  const bottom = useRef<HTMLDivElement>(null);

  const pushLog = useCallback((line: string) => {
    setLog((previous) => [...previous.slice(-499), line]);
  }, []);

  useEffect(() => {
    invoke<CoreStatus>("core_status")
      .then((info) => setStatus(`内核基线 ${info.pi_baseline} · ${info.binary}`))
      .catch((error) => setStatus(`取内核状态失败：${error}`));
  }, []);

  useEffect(() => {
    const stop = listen<Envelope>("rpi:event", (payload) => {
      const { sessionId, event } = payload.payload;
      if (session && sessionId !== session.session_id) return;
      if (event.type === "shell_lagged") {
        pushLog(`丢帧 ${String(event.skipped)} 条`);
        return;
      }
      const delta = textDelta(event);
      if (delta) {
        setStream((previous) => previous + delta);
        return;
      }
      pushLog(asLine(event));
    });
    return () => {
      stop.then((off) => off());
    };
  }, [session, pushLog]);

  useEffect(() => {
    bottom.current?.scrollIntoView({ behavior: "smooth" });
  }, [stream, log]);

  async function start() {
    setBusy(true);
    try {
      const info = await invoke<SessionInfo>("start_session", {
        cwd: cwd.trim() === "" ? null : cwd.trim(),
        sessionId: null,
      });
      setSession(info);
      setStatus(`会话 ${info.session_id} 就绪 · 命令 ${info.supported_commands.length} 条`);
      setLog([`ready baseline=${info.pi_baseline} cwd=${info.cwd}`]);
      setStream("");
    } catch (error) {
      setStatus(`起会话失败：${error}`);
    } finally {
      setBusy(false);
    }
  }

  async function send() {
    if (!session || prompt.trim() === "") return;
    const text = prompt;
    setPrompt("");
    setStream("");
    setLog((previous) => [...previous, `用户：${text}`]);
    try {
      await invoke("send_prompt", { sessionId: session.session_id, text });
    } catch (error) {
      pushLog(`发送失败：${error}`);
    }
  }

  async function stopRun() {
    if (!session) return;
    try {
      await invoke("abort", { sessionId: session.session_id });
      pushLog("已请求中断");
    } catch (error) {
      pushLog(`中断失败：${error}`);
    }
  }

  return (
    <div className="app">
      <header>
        <strong>RPiForge</strong>
        <span className="muted">{status}</span>
      </header>

      <section className="bar">
        <input
          value={cwd}
          onChange={(event) => setCwd(event.target.value)}
          placeholder="内核工作目录（留空 = 内核默认 cwd）"
        />
        <button onClick={start} disabled={busy || session !== null}>
          起会话
        </button>
        <button className="ghost" onClick={stopRun} disabled={!session}>
          中断
        </button>
      </section>

      <main>
        <div className="transcript">
          {log.map((line, index) => (
            <div className="row" key={index}>
              {line}
            </div>
          ))}
          {stream !== "" && <div className="row stream">{stream}</div>}
          <div ref={bottom} />
        </div>
      </main>

      <footer>
        <textarea
          value={prompt}
          onChange={(event) => setPrompt(event.target.value)}
          onKeyDown={(event) => {
            if (event.key === "Enter" && !event.shiftKey) {
              event.preventDefault();
              void send();
            }
          }}
          placeholder="Enter 发送，Shift+Enter 换行"
          rows={3}
        />
        <button onClick={() => void send()} disabled={!session || prompt.trim() === ""}>
          发送
        </button>
      </footer>
    </div>
  );
}
