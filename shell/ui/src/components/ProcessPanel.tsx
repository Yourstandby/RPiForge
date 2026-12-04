"use client";

import { useCallback, useEffect, useState } from "react";
import {
  ChevronDown,
  Copy,
  Download,
  ExternalLink,
  RotateCw,
  Send,
  ShieldAlert,
  Square,
  Terminal,
  Timer,
  Trash2,
  Zap,
} from "lucide-react";
import type {
  ManagedProcessExitReason,
  ManagedProcessStatus,
  ManagedProcessView,
} from "@contract/domains/processes";
import { ErrorNotice } from "./ErrorNotice";
import type { TranslationKey } from "@/lib/i18n";
import { useI18n } from "./I18nProvider";

const STATUS_DOT: Record<ManagedProcessStatus, string> = {
  starting: "#B7791F",
  running: "#3E8A63",
  stopping: "#2563EB",
  stopped: "#9CA3AF",
  exited: "#6B7280",
  crashed: "#C2554E",
};

const STATUS_LABEL_KEYS: Record<ManagedProcessStatus, TranslationKey> = {
  starting: "process.status.starting",
  running: "process.status.running",
  stopping: "process.status.stopping",
  stopped: "process.status.stopped",
  exited: "process.status.exited",
  crashed: "process.status.crashed",
};

const STATUS_STYLE: Record<ManagedProcessStatus, string> = {
  starting: "border-[#F3E3C3] bg-[#FCF7EC] text-[#9A5B13]",
  running: "border-[#CBE6D5] bg-[#F2FBF5] text-[#2F7A55]",
  stopping: "border-[#D9E5FB] bg-[#F5F9FF] text-accent-strong",
  stopped: "border-[#E3E8F2] bg-white text-ink-faint",
  exited: "border-[#E3E8F2] bg-white text-ink-muted",
  crashed: "border-[#F0D5D2] bg-[#FDF6F5] text-[#B0443C]",
};

const EXIT_REASON_LABEL_KEYS: Record<ManagedProcessExitReason, TranslationKey> = {
  natural: "process.exitReason.natural",
  stopped: "process.exitReason.stopped",
  crashed: "process.exitReason.crashed",
  killed: "process.exitReason.killed",
  "cleanup-failed": "process.exitReason.cleanupFailed",
};

const RUNNING_STATUSES: ManagedProcessStatus[] = ["starting", "running", "stopping"];

function formatDuration(ms: number): string {
  if (!Number.isFinite(ms) || ms < 0) return "0s";
  const seconds = Math.floor(ms / 1000);
  if (seconds < 60) return `${seconds}s`;
  const minutes = Math.floor(seconds / 60);
  if (minutes < 60) return `${minutes}m ${seconds % 60}s`;
  return `${Math.floor(minutes / 60)}h ${minutes % 60}m`;
}

type Action = "stop" | "force-stop" | "restart" | "remove";

function ProcessCard({
  process,
  busy,
  onAction,
  onStdin,
}: {
  process: ManagedProcessView;
  busy: boolean;
  onAction: (action: Action, id: string) => void;
  onStdin: (id: string, input: string) => Promise<boolean>;
}) {
  const { t } = useI18n();
  const [logsOpen, setLogsOpen] = useState(process.status === "running" && process.logs.length > 0);
  const [stdin, setStdin] = useState("");
  const [notice, setNotice] = useState<string | null>(null);

  const flash = (message: string) => {
    setNotice(message);
    setTimeout(() => setNotice(null), 1600);
  };

  const copyLogs = async () => {
    try {
      await navigator.clipboard.writeText(process.logs.join("\n"));
      flash(t("process.copied"));
    } catch {
      flash(t("process.copyFailed"));
    }
  };

  const exportLogs = () => {
    const blob = new Blob([process.logs.join("\n")], { type: "text/plain" });
    const url = URL.createObjectURL(blob);
    const anchor = document.createElement("a");
    anchor.href = url;
    anchor.download = `${process.name.replace(/[^\w.-]+/g, "_")}.log`;
    anchor.click();
    setTimeout(() => URL.revokeObjectURL(url), 1000);
  };

  const active = RUNNING_STATUSES.includes(process.status);
  const retryCleanup = process.cleanup?.ok === false;
  const readiness =
    process.readiness === "ready"
      ? t("process.ready")
      : process.readiness === "failed"
        ? t("process.notReady")
        : t("process.waitingReady");

  return (
    <div className="mx-1.5 mb-1.5 rounded-lg border border-[#E7E9EE] bg-white px-2.5 py-2 shadow-[0_1px_2px_rgba(17,17,17,0.03)]">
      <div className="flex items-center gap-1.5">
        <span
          className={`h-1.5 w-1.5 shrink-0 rounded-full ${active ? "animate-pulse" : ""}`}
          style={{ background: STATUS_DOT[process.status] }}
          aria-hidden="true"
        />
        <span className="min-w-0 flex-1 truncate text-[12px] font-medium text-ink" title={process.command}>
          {process.name}
        </span>
        <span className="shrink-0 rounded border border-[#E3E8F2] bg-[#F7F8FA] px-1 py-0.5 text-[9px] text-ink-faint">
          {process.owner === "agent" ? "Agent" : t("process.ownerUser")}
        </span>
        <span
          className={`shrink-0 rounded-full border px-1.5 py-0.5 text-[9.5px] font-medium ${STATUS_STYLE[process.status]}`}
        >
          {t(STATUS_LABEL_KEYS[process.status])}
        </span>
        {active && (
          <span className="shrink-0 text-[9.5px] text-ink-faint" title={`readiness: ${process.readiness}`}>
            {readiness}
          </span>
        )}
      </div>
      <p className="mt-0.5 truncate font-mono text-[10.5px] text-ink-faint" title={process.command}>
        {process.command}
      </p>

      <div className="mt-1 flex flex-wrap items-center gap-x-2 gap-y-0.5 text-[10px] text-ink-faint">
        <span className="flex items-center gap-0.5">
          <Timer size={9} strokeWidth={2} aria-hidden="true" />
          {formatDuration(process.durationMs)}
        </span>
        {process.pid !== null && <span>PID {process.pid}</span>}
        {process.restartCount > 0 && (
          <span>{t("process.restarted", { count: process.restartCount })}</span>
        )}
        {process.exitReason && (
          <span
            className={
              process.exitReason === "crashed" || process.exitReason === "cleanup-failed"
                ? "text-[#B0443C]"
                : undefined
            }
          >
            {t(EXIT_REASON_LABEL_KEYS[process.exitReason])}
            {process.exitCode !== null && process.exitReason !== "stopped"
              ? ` · code ${process.exitCode}`
              : ""}
          </span>
        )}
        {process.endpoint && (
          <a
            href={process.endpoint.url}
            target="_blank"
            rel="noreferrer"
            className="flex min-w-0 items-center gap-0.5 truncate text-accent-strong hover:underline"
            title={process.endpoint.url}
          >
            <ExternalLink size={9} strokeWidth={2} aria-hidden="true" />
            {process.endpoint.url.replace(/^https?:\/\//, "")}
            {process.endpoint.port ? ` · :${process.endpoint.port}` : ""}
          </a>
        )}
      </div>

      {process.cleanup && !process.cleanup.ok && (
        <p className="mt-1 flex items-start gap-1 rounded bg-[#FDF6F5] px-1.5 py-1 text-[10px] text-[#B0443C]">
          <ShieldAlert size={10} strokeWidth={2} className="mt-0.5 shrink-0" aria-hidden="true" />
          <span className="min-w-0">
            {t("process.cleanupFailed", {
              strategy: process.cleanup.strategy,
              attempts: process.cleanup.attempts,
            })}
            {process.cleanup.error ?? t("process.stillRunning")}
          </span>
        </p>
      )}

      <div className="mt-1.5 flex flex-wrap items-center gap-1">
        {active && (
          <button
            type="button"
            onClick={() => onAction("stop", process.id)}
            disabled={busy || process.status === "stopping"}
            title={t("process.stopHint")}
            aria-label={t("process.stopLabel", { name: process.name })}
            className="flex h-6 items-center gap-1 rounded-md px-1.5 text-[10.5px] text-ink-muted transition-colors hover:bg-[#FBEDEC] hover:text-[#B0443C] disabled:opacity-40"
          >
            <Square size={9} strokeWidth={1.5} fill="currentColor" aria-hidden="true" />
            {t("process.stop")}
          </button>
        )}
        {(active || retryCleanup) && (
          <button
            type="button"
            onClick={() => onAction("force-stop", process.id)}
            disabled={busy}
            title={
              retryCleanup && !active
                ? t("process.forceStopRetryHint")
                : t("process.forceStopHint")
            }
            aria-label={t("process.forceStopLabel", { name: process.name })}
            className="flex h-6 items-center gap-1 rounded-md px-1.5 text-[10.5px] text-ink-muted transition-colors hover:bg-[#FBEDEC] hover:text-[#B0443C] disabled:opacity-40"
          >
            <Zap size={10} strokeWidth={2} aria-hidden="true" />
            {retryCleanup && !active
              ? t("process.retryCleanup")
              : t("process.forceStop")}
          </button>
        )}
        {!active && !retryCleanup && (
          <button
            type="button"
            onClick={() => onAction("remove", process.id)}
            disabled={busy}
            title={t("process.removeHint")}
            aria-label={t("process.removeLabel", { name: process.name })}
            className="flex h-6 w-6 items-center justify-center rounded-md text-ink-faint transition-colors hover:bg-[#ECECEF] hover:text-ink disabled:opacity-40"
          >
            <Trash2 size={11} strokeWidth={1.75} aria-hidden="true" />
          </button>
        )}
        <button
          type="button"
          onClick={() => onAction("restart", process.id)}
          disabled={busy || process.status === "stopping"}
          title={t("process.restartHint")}
          aria-label={t("process.restartLabel", { name: process.name })}
          className="flex h-6 items-center gap-1 rounded-md px-1.5 text-[10.5px] text-ink-muted transition-colors hover:bg-[#ECECEF] hover:text-ink disabled:opacity-40"
        >
          <RotateCw size={10} strokeWidth={2} aria-hidden="true" />
          {t("process.restart")}
        </button>
      </div>

      {process.logs.length > 0 && (
        <div className="mt-1.5">
          <div className="flex items-center gap-1">
            <button
              type="button"
              onClick={() => setLogsOpen((value) => !value)}
              aria-expanded={logsOpen}
              className="flex items-center gap-1 rounded text-[10px] text-ink-faint hover:text-ink-muted"
            >
              <ChevronDown
                size={10}
                strokeWidth={2}
                aria-hidden="true"
                className={logsOpen ? "rotate-180" : ""}
              />
              {t("process.outputTitle", {
                total: process.logLineCount,
                shown: Math.min(process.logs.length, 80),
              })}
            </button>
            <span className="flex-1" />
            <button
              type="button"
              onClick={() => void copyLogs()}
              title={t("process.copyHint")}
              aria-label={t("process.copyLabel", { name: process.name })}
              className="flex h-5 w-5 items-center justify-center rounded text-ink-faint hover:bg-[#ECECEF] hover:text-ink"
            >
              <Copy size={10} strokeWidth={1.75} />
            </button>
            <button
              type="button"
              onClick={exportLogs}
              title={t("process.exportHint")}
              aria-label={t("process.exportLabel", { name: process.name })}
              className="flex h-5 w-5 items-center justify-center rounded text-ink-faint hover:bg-[#ECECEF] hover:text-ink"
            >
              <Download size={10} strokeWidth={1.75} />
            </button>
          </div>
          {logsOpen && (
            <pre className="mt-1 max-h-52 overflow-auto rounded-md bg-[#F7F8FA] px-2 py-1.5 font-mono text-[10px] leading-4 text-ink-soft">
              {process.logs.slice(-80).join("\n")}
            </pre>
          )}
        </div>
      )}
      {process.status === "running" && (
        <form
          className="mt-1.5 flex items-center gap-1"
          onSubmit={async (event) => {
            event.preventDefault();
            if (!stdin.trim()) return;
            const ok = await onStdin(process.id, stdin);
            flash(ok ? t("process.sent") : t("process.stdinClosed"));
            if (ok) setStdin("");
          }}
        >
          <input
            value={stdin}
            onChange={(event) => setStdin(event.target.value)}
            placeholder={t("process.stdinPlaceholder")}
            aria-label={t("process.stdinLabel", { name: process.name })}
            className="h-6 min-w-0 flex-1 rounded-md border border-[#E7E9EE] bg-white px-1.5 font-mono text-[10.5px] text-ink outline-none focus:border-accent/50"
          />
          <button
            type="submit"
            disabled={busy || !stdin.trim()}
            title={t("process.stdinSubmit")}
            aria-label={t("process.stdinSubmit")}
            className="flex h-6 w-6 shrink-0 items-center justify-center rounded-md text-ink-faint hover:bg-[#ECECEF] hover:text-ink disabled:opacity-40"
          >
            <Send size={10} strokeWidth={1.75} />
          </button>
        </form>
      )}
      {notice && <p className="mt-1 text-[10px] text-ink-faint">{notice}</p>}
    </div>
  );
}

export function ProcessPanel() {
  const { t } = useI18n();
  const [processes, setProcesses] = useState<ManagedProcessView[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [busyId, setBusyId] = useState<string | null>(null);

  const load = useCallback(async () => {
    try {
      const res = await fetch("/api/processes");
      if (!res.ok) return;
      const data = (await res.json()) as { processes?: ManagedProcessView[] };
      setProcesses(data.processes ?? []);
      setError(null);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    }
  }, []);

  useEffect(() => {
    void load();
    // Live list + stdout via SSE; a slow poll remains as a safety net if the
    // proxy/browser drops the event stream.
    const source = new EventSource("/api/processes/events");
    source.onmessage = (event) => {
      try {
        const data = JSON.parse(event.data) as { type?: string; processes?: ManagedProcessView[] };
        if (data.type === "processes" && data.processes) {
          setProcesses(data.processes);
          setError(null);
        }
      } catch {
        /* ignore malformed frame */
      }
    };
    const fallback = setInterval(() => void load(), 10_000);
    return () => {
      source.close();
      clearInterval(fallback);
    };
  }, [load]);

  const handleStdin = useCallback(async (id: string, input: string) => {
    try {
      const res = await fetch("/api/processes", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ action: "stdin", id, input }),
      });
      await load();
      return res.ok;
    } catch {
      return false;
    }
  }, [load]);

  const handleAction = useCallback(
    async (action: Action, id: string) => {
      setBusyId(id);
      try {
        await fetch("/api/processes", {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ action, id }),
        });
        await load();
      } catch (e) {
        setError(e instanceof Error ? e.message : String(e));
      } finally {
        setBusyId(null);
      }
    },
    [load],
  );

  if (error) {
    return (
      <ErrorNotice
        message={error}
        className="block px-3 py-2 text-[11px] text-danger"
        fallback={<span className="block px-3 py-2 text-[11px] text-ink-faint">{t("settings.dev.waitingEngine")}</span>}
      />
    );
  }

  return (
    <div className="flex flex-col pt-1">
      {processes.length === 0 ? (
        <div className="px-3 py-3 text-[11px] text-ink-faint">
          <p className="flex items-center gap-1">
            <Terminal size={12} strokeWidth={1.75} aria-hidden="true" />
            {t("process.emptyTitle")}
          </p>
          <p className="mt-1 leading-5">
            {t("process.emptyPrefix")}
            <code className="font-mono text-[10.5px]">run_bg</code>
            {t("process.emptySuffix")}
          </p>
        </div>
      ) : (
        processes.map((process) => (
          <ProcessCard
            key={process.id}
            process={process}
            busy={busyId === process.id}
            onAction={handleAction}
            onStdin={handleStdin}
          />
        ))
      )}
    </div>
  );
}

export default ProcessPanel;
