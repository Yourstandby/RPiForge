import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { AlertTriangle, Loader2 } from "lucide-react";
import { TitleBar } from "./components/TitleBar";
import { SessionSidebar } from "./components/SessionSidebar";
import { Transcript } from "./components/Transcript";
import { Composer } from "./components/Composer";
import { eventToTurn, textDelta } from "./types";
import type { CoreStatus, Envelope, SessionInfo, SessionMeta, Turn } from "./types";

const EVENT_CHANNEL = "rpi:event";

export default function App() {
  const [status, setStatus] = useState("连接内核中…");
  const [baseline, setBaseline] = useState("1.2.0");
  const [online, setOnline] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const [sessions, setSessions] = useState<SessionMeta[]>([]);
  const [activeId, setActiveId] = useState<string | null>(null);

  const [live, setLive] = useState<SessionInfo | null>(null);
  const [turns, setTurns] = useState<Turn[]>([]);
  const [streaming, setStreaming] = useState("");
  const [running, setRunning] = useState(false);
  const [prompt, setPrompt] = useState("");
  const [busy, setBusy] = useState(false);

  const [cwd, setCwd] = useState("");
  const [provider, setProvider] = useState("");
  const [model, setModel] = useState("");

  const bottom = useRef<HTMLDivElement>(null);
  const liveRef = useRef<SessionInfo | null>(null);
  liveRef.current = live;

  const refreshHistory = useCallback(() => {
    invoke<SessionMeta[]>("list_history")
      .then(setSessions)
      .catch((reason) => setError(`读会话列表失败：${reason}`));
  }, []);

  useEffect(() => {
    invoke<CoreStatus>("core_status")
      .then((info) => {
        setBaseline(info.pi_baseline);
        setStatus(info.binary);
        setOnline(true);
      })
      .catch((reason) => {
        setOnline(false);
        setError(`取内核状态失败：${reason}`);
      });
    refreshHistory();
  }, [refreshHistory]);

  // 内核事件：完整消息折成轮次（与 Rust 侧 fold 同规则），增量只用于在线显示。
  useEffect(() => {
    const stop = listen<Envelope>(EVENT_CHANNEL, (payload) => {
      const { sessionId, event } = payload.payload;
      if (liveRef.current && sessionId !== liveRef.current.session_id) return;

      if (event.type === "shell_lagged") {
        setError(`事件积压，跳过 ${String(event.skipped)} 条`);
        return;
      }

      const delta = textDelta(event);
      if (delta) {
        setStreaming((previous) => previous + delta);
        return;
      }

      if (event.type === "agent_start") setRunning(true);
      if (event.type === "agent_settled") {
        setRunning(false);
        setStreaming("");
      }

      const turn = eventToTurn(event);
      if (turn) {
        if (turn.kind === "assistant") setStreaming("");
        setTurns((previous) => [...previous, turn]);
      }
    });
    return () => {
      stop.then((off) => off());
    };
  }, []);

  useEffect(() => {
    bottom.current?.scrollIntoView({ behavior: "smooth", block: "end" });
  }, [turns, streaming, running]);

  async function startSession() {
    setBusy(true);
    setError(null);
    try {
      const info = await invoke<SessionInfo>("start_session", {
        cwd: cwd.trim() === "" ? null : cwd.trim(),
        sessionId: null,
        provider: provider.trim() === "" ? null : provider.trim(),
        model: model.trim() === "" ? null : model.trim(),
      });
      setLive(info);
      setActiveId(info.session_id);
      setTurns([]);
      setStreaming("");
      setRunning(false);
      setStatus(info.cwd);
      setOnline(true);
      refreshHistory();
    } catch (reason) {
      setError(String(reason));
    } finally {
      setBusy(false);
    }
  }

  async function send() {
    if (!live || prompt.trim() === "") return;
    const text = prompt;
    setPrompt("");
    setTurns((previous) => [...previous, { kind: "user", text, seq: 0 }]);
    setRunning(true);
    try {
      await invoke("send_prompt", { sessionId: live.session_id, text });
    } catch (reason) {
      setRunning(false);
      setError(`发送失败：${reason}`);
    }
  }

  async function stop() {
    if (!live) return;
    try {
      await invoke("abort", { sessionId: live.session_id });
    } catch (reason) {
      setError(`中断失败：${reason}`);
    }
  }

  async function openHistory(meta: SessionMeta) {
    setError(null);
    try {
      const transcript = await invoke<{ turns: Turn[]; last_seq: number }>("load_transcript", {
        sessionId: meta.session_id,
      });
      // 历史视图复用同一套渲染：把状态切到「只读回放」。
      setLive(null);
      setActiveId(meta.session_id);
      setTurns(transcript.turns);
      setStreaming("");
      setRunning(false);
      setStatus(`历史 ${meta.session_id} · 从磁盘重建`);
    } catch (reason) {
      setError(`重建转录失败：${reason}`);
    }
  }

  return (
    <div className="flex h-full flex-col">
      <TitleBar status={status} baseline={baseline} online={online} onRefresh={refreshHistory} />

      <div className="flex min-h-0 flex-1">
        <SessionSidebar
          sessions={sessions}
          activeId={activeId}
          liveId={live?.session_id ?? null}
          onOpen={(meta) => void openHistory(meta)}
          cwd={cwd}
          provider={provider}
          model={model}
          busy={busy}
          onCwd={setCwd}
          onProvider={setProvider}
          onModel={setModel}
          onNewSession={() => void startSession()}
        />

        <main className="flex min-w-0 flex-1 flex-col bg-[var(--bg)]">
          {error && (
            <div className="mx-6 mt-3 flex items-start gap-2 rounded-[var(--radius-panel)] border border-[var(--danger-border)] bg-[var(--danger-bg)] px-3 py-2 text-[12px] text-[var(--danger)]">
              <AlertTriangle size={14} className="mt-0.5 shrink-0" />
              <span className="whitespace-pre-wrap break-words">{error}</span>
              <button className="ml-auto shrink-0 underline" onClick={() => setError(null)}>
                关闭
              </button>
            </div>
          )}

          <div className="min-h-0 flex-1 overflow-y-auto">
            {busy && turns.length === 0 ? (
              <div className="flex h-full items-center justify-center gap-2 text-[13px] text-[var(--text-muted)]">
                <Loader2 size={15} className="animate-spin" /> 正在起内核会话…
              </div>
            ) : (
              <Transcript
                turns={turns}
                streaming={streaming}
                running={running}
                emptyHint={
                  <div className="space-y-1">
                    <div className="text-[13px] text-[var(--text-muted)]">
                      在左侧填工作目录，点「起会话」
                    </div>
                    <div className="text-[11.5px] text-[var(--text-dim)]">
                      离线试跑：provider 填 mock，model 填 smoke-model
                    </div>
                  </div>
                }
              />
            )}
            <div ref={bottom} />
          </div>

          <Composer
            value={prompt}
            running={running}
            disabled={!live}
            onChange={setPrompt}
            onSend={() => void send()}
            onStop={() => void stop()}
          />
        </main>
      </div>
    </div>
  );
}
