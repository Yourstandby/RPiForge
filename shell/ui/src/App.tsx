import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

// 与 src-tauri/src/commands.rs、core-rpc、session-store 逐字对应。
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

interface SessionMeta {
  session_id: string;
  cwd: string;
  session_dir: string;
  kernel_session_file: string | null;
  pi_baseline: string;
  created_at: number;
  last_seq: number;
}

type Turn =
  | { kind: "user"; text: string; seq: number }
  | { kind: "assistant"; text: string; tool_calls: { id: string | null; name: string; arguments: unknown }[]; stop_reason: string | null; model: string | null; seq: number }
  | { kind: "tool"; name: string | null; call_id: string | null; text: string; is_error: boolean; seq: number }
  | { kind: "run_end"; outcome: string; final_text: string | null; error: string | null; seq: number };

interface Transcript {
  turns: Turn[];
  last_seq: number;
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
    .filter(([key]) => !["type", "assistantMessageEvent", "eventType", "delta", "message", "messages"].includes(key))
    .map(([key, value]) => `${key}=${JSON.stringify(value)}`)
    .join(" ");
  return rest ? `${type} ${rest}` : type;
}

function turnLabel(turn: Turn): string {
  switch (turn.kind) {
    case "user":
      return "你";
    case "assistant":
      return turn.text.trim() === "" && turn.tool_calls.length > 0
        ? `模型 → 调用 ${turn.tool_calls.map((call) => call.name).join(", ")}`
        : "模型";
    case "tool":
      return `工具 ${turn.name ?? "?"}${turn.is_error ? "（失败）" : ""}`;
    default:
      return `回合结束：${turn.outcome}`;
  }
}

export default function App() {
  const [cwd, setCwd] = useState("");
  const [provider, setProvider] = useState("");
  const [model, setModel] = useState("");
  const [status, setStatus] = useState<string>("未起内核");
  const [session, setSession] = useState<SessionInfo | null>(null);
  const [log, setLog] = useState<string[]>([]);
  const [stream, setStream] = useState("");
  const [prompt, setPrompt] = useState("");
  const [busy, setBusy] = useState(false);
  const [history, setHistory] = useState<SessionMeta[]>([]);
  const [viewing, setViewing] = useState<{ meta: SessionMeta; transcript: Transcript } | null>(null);
  const bottom = useRef<HTMLDivElement>(null);

  const pushLog = useCallback((line: string) => {
    setLog((previous) => [...previous.slice(-499), line]);
  }, []);

  const refreshHistory = useCallback(() => {
    invoke<SessionMeta[]>("list_history")
      .then(setHistory)
      .catch((error) => pushLog(`读历史失败：${error}`));
  }, [pushLog]);

  useEffect(() => {
    invoke<CoreStatus>("core_status")
      .then((info) => setStatus(`内核基线 ${info.pi_baseline} · ${info.binary}`))
      .catch((error) => setStatus(`取内核状态失败：${error}`));
    refreshHistory();
  }, [refreshHistory]);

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
  }, [stream, log, viewing]);

  async function start() {
    setBusy(true);
    try {
      const info = await invoke<SessionInfo>("start_session", {
        cwd: cwd.trim() === "" ? null : cwd.trim(),
        sessionId: null,
        provider: provider.trim() === "" ? null : provider.trim(),
        model: model.trim() === "" ? null : model.trim(),
      });
      setSession(info);
      setViewing(null);
      setStatus(`会话 ${info.session_id} 就绪 · 命令 ${info.supported_commands.length} 条`);
      setLog([`ready baseline=${info.pi_baseline} cwd=${info.cwd}`]);
      setStream("");
      refreshHistory();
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

  async function openHistory(meta: SessionMeta) {
    try {
      const transcript = await invoke<Transcript>("load_transcript", { sessionId: meta.session_id });
      setViewing({ meta, transcript });
    } catch (error) {
      pushLog(`重建转录失败：${error}`);
    }
  }

  return (
    <div className="app">
      <header>
        <strong>RPiForge</strong>
        <span className="muted">{status}</span>
        <button className="ghost small" onClick={refreshHistory}>
          刷新历史
        </button>
      </header>

      <div className="body">
        <aside className="history">
          <div className="history-title">会话（磁盘重建，内核不在也能看）</div>
          {history.length === 0 && <div className="muted small">还没有会话</div>}
          {history.map((meta) => (
            <button
              key={meta.session_id}
              className={`history-item${viewing?.meta.session_id === meta.session_id ? " active" : ""}`}
              onClick={() => void openHistory(meta)}
            >
              <div className="history-id">{meta.session_id}</div>
              <div className="muted small">
                {new Date(meta.created_at).toLocaleString()} · {meta.last_seq} 条事件
              </div>
              <div className="muted small ellipsis">{meta.cwd}</div>
            </button>
          ))}
        </aside>

        <main>
          {viewing ? (
            <div className="transcript">
              <div className="row">
                历史会话 {viewing.meta.session_id} · 从 events.jsonl 重建 · 共{" "}
                {viewing.transcript.turns.length} 轮
              </div>
              {viewing.transcript.turns.map((turn) => (
                <div className={`turn ${turn.kind}`} key={`${turn.seq}-${turn.kind}`}>
                  <div className="turn-label">{turnLabel(turn)}</div>
                  <div className="turn-text">
                    {turn.kind === "tool" || turn.kind === "assistant" ? turn.text : ""}
                    {turn.kind === "user" ? turn.text : ""}
                    {turn.kind === "run_end" ? turn.error ?? "" : ""}
                  </div>
                </div>
              ))}
            </div>
          ) : (
            <div className="transcript">
              {log.map((line, index) => (
                <div className="row" key={index}>
                  {line}
                </div>
              ))}
              {stream !== "" && <div className="row stream">{stream}</div>}
            </div>
          )}
          <div ref={bottom} />
        </main>
      </div>

      <footer>
        <section className="bar">
          <input
            value={cwd}
            onChange={(event) => setCwd(event.target.value)}
            placeholder="工作目录（留空 = 内核默认）"
          />
          <input
            className="narrow"
            value={provider}
            onChange={(event) => setProvider(event.target.value)}
            placeholder="provider"
          />
          <input
            className="narrow"
            value={model}
            onChange={(event) => setModel(event.target.value)}
            placeholder="model"
          />
          <button onClick={start} disabled={busy || session !== null}>
            起会话
          </button>
          <button className="ghost" onClick={stopRun} disabled={!session}>
            中断
          </button>
          {viewing && (
            <button className="ghost" onClick={() => setViewing(null)}>
              回到当前会话
            </button>
          )}
        </section>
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
