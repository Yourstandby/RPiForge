"use client";

/**
 * 派活结果的卡片：一个任务一张，出站（我派的）与入站（替人跑的）共用同一套时间/状态措辞。
 *
 * 这里只画视图模型已经算好的东西：状态分组、时长、报告解析都在 agent-host/fabric/fabric-view.ts
 * 定死。组件自己再判断一次，就会和调度侧显示成两种样子。
 *
 * 视觉上有意做成「一张卡一条记录」：左侧色条标状态，结论是卡片主体，
 * 机器/时间/操作沉到页脚用一条细线隔开——扫一眼先看到结论，要细看再往下。
 */
import { useState } from "react";
import { Ban, Check, Loader2, RotateCcw, ShieldAlert, Terminal } from "lucide-react";
import { useI18n } from "./I18nProvider";
import type { TranslationKey } from "../lib/i18n/dictionaries";

export interface FabricTaskReport {
  verdict: "success" | "failed" | "need_help" | null;
  conclusion: string;
  keyChanges: string[];
  nextSteps: string;
  errorTrace: string;
  verified: boolean | null;
  raw: string;
}

export interface FabricTaskTiming {
  kind: "submitted" | "running" | "finished";
  at: number;
  durationMs: number | null;
}

export interface FabricTaskRow {
  taskId: string;
  peerId: string;
  shortPeerId: string;
  state: string;
  stateLabel: string;
  group: "attention" | "active" | "ended";
  deadlineLabel: string;
  remainingMs: number | null;
  overdue: boolean;
  summary: string;
  report: FabricTaskReport;
  error: string;
  prompt: string;
  progress: string;
  progressCode: string;
  progressParams: Record<string, string | number> | null;
  progressLabel: string;
  files: string[];
  hasDiff: boolean;
  timing: FabricTaskTiming;
  updatedAt: number;
  updatedLabel: string;
}

export interface FabricInboundRow {
  taskId: string;
  shortPeerId: string;
  peerName: string;
  state: string;
  stateLabel: string;
  workspaceCwd: string;
  progress: string;
  progressCode: string;
  progressParams: Record<string, string | number> | null;
  files: string[];
  error: string;
  timing: FabricTaskTiming;
  cancellable: boolean;
}

/** 进度文案来自远端：只认识本地有翻译的 code，其余退回远端原话。 */
const PROGRESS_KEYS: Record<string, TranslationKey> = {
  workspace_ready: "fabric.progress.workspace_ready",
  session_started: "fabric.progress.session_started",
  turn_start: "fabric.progress.turn_start",
  turn_text: "fabric.progress.turn_text",
  tool_running: "fabric.progress.tool_running",
  tool_emit: "fabric.progress.tool_emit",
  tool_done: "fabric.progress.tool_done",
  tool_failed: "fabric.progress.tool_failed",
  collecting: "fabric.progress.collecting",
};

type Translate = (key: TranslationKey, values?: Record<string, string | number>) => string;

function progressText(
  t: Translate,
  note: { progressCode: string; progressParams: Record<string, string | number> | null; progress: string },
): string {
  const key = PROGRESS_KEYS[note.progressCode];
  if (!key) return note.progress;
  const detailed =
    note.progressCode === "tool_running" && note.progressParams?.detail
      ? "fabric.progress.tool_running_detail"
      : key;
  return t(detailed as TranslationKey, note.progressParams ?? {});
}

function clock(ms: number): string {
  try {
    return new Date(ms).toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit" });
  } catch {
    return "—";
  }
}

/** 时长用 h/m/s 这种跨语言都能读的形状：加一个「耗时 1 分」的本地化不值得多两条 key。 */
function duration(ms: number): string {
  const total = Math.max(0, Math.round(ms / 1000));
  const hours = Math.floor(total / 3600);
  const minutes = Math.floor((total % 3600) / 60);
  const seconds = total % 60;
  if (hours > 0) return `${hours}h ${minutes}m`;
  if (minutes > 0) return `${minutes}m ${seconds}s`;
  return `${seconds}s`;
}

export function timingText(t: Translate, timing: FabricTaskTiming): string {
  if (timing.kind === "finished") {
    return t("fabric.timing.finished", {
      time: clock(timing.at),
      elapsed: duration(timing.durationMs ?? 0),
    });
  }
  if (timing.kind === "running") {
    return t("fabric.timing.running", {
      time: clock(timing.at),
      elapsed: duration(Math.max(0, Date.now() - timing.at)),
    });
  }
  return t("fabric.timing.submitted", { time: clock(timing.at) });
}

/** 状态 → 色条 + 徽章。色条比文字先被眼睛看到，所以它标的是「要不要管」。 */
const TONE: Record<string, { badge: string; rail: string }> = {
  failed: { badge: "bg-[#FDECEA] text-[#A23A31]", rail: "#D0605A" },
  lost: { badge: "bg-[#FDECEA] text-[#A23A31]", rail: "#D0605A" },
  done: { badge: "bg-[#E9F3ED] text-[#2B6B4B]", rail: "#3F8F66" },
  running: { badge: "bg-[#E8EEF9] text-[#26497F]", rail: "#3B82F6" },
  accepted: { badge: "bg-[#E8EEF9] text-[#26497F]", rail: "#3B82F6" },
  submitted: { badge: "bg-[#F0F0F3] text-[#5A6070]", rail: "#BEC2CB" },
  cancelled: { badge: "bg-[#F0F0F3] text-[#5A6070]", rail: "#BEC2CB" },
};

const OVERDUE_TONE = { badge: "bg-[#FBF1E0] text-[#8A5E17]", rail: "#C08A2E" };

function toneFor(state: string, overdue: boolean) {
  return overdue ? OVERDUE_TONE : (TONE[state] ?? TONE.submitted);
}

/** 文字按钮：面板里操作很多，带边框的按钮一多就变成「按钮墙」。 */
const TEXT_BUTTON =
  "flex cursor-pointer items-center gap-1 rounded-md px-1.5 py-1 text-[11px] text-ink-muted transition-colors duration-150 hover:bg-[#EFEFF3] hover:text-ink focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[#3B82F6]/40 disabled:cursor-not-allowed disabled:opacity-50";

const CARD =
  "group relative overflow-hidden rounded-xl border border-[#E6E6EA] bg-white shadow-[0_1px_2px_rgba(16,24,40,0.05)] transition-shadow duration-150 hover:shadow-[0_3px_12px_rgba(16,24,40,0.08)]";

export function FabricTaskCard({ task }: { task: FabricTaskRow }) {
  const { t } = useI18n();
  const [diff, setDiff] = useState<{ text: string; truncated: boolean } | null>(null);
  const [diffError, setDiffError] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [applyState, setApplyState] = useState<{
    ready: boolean;
    message: string;
    files: string[];
  } | null>(null);
  const [retryError, setRetryError] = useState<string | null>(null);
  const [retrying, setRetrying] = useState(false);
  const [rawOpen, setRawOpen] = useState(false);

  const tone = toneFor(task.state, task.overdue);
  const conclusion = task.report.conclusion || task.summary;
  const retryable = task.state === "failed" || task.state === "lost";
  const active = task.state === "running" || task.state === "accepted" || task.state === "submitted";
  const attention = task.group === "attention";

  const post = async (body: Record<string, unknown>) => {
    const res = await fetch("/api/fabric", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify(body),
    });
    return (await res.json().catch(() => ({}))) as Record<string, unknown>;
  };

  const retry = async () => {
    setRetrying(true);
    setRetryError(null);
    try {
      const payload = await post({
        action: "fabric.dispatch",
        prompt: task.prompt,
        estimatedMs: 300_000,
        deadlineClass: "build",
        // 上次交给谁，这次还是谁：失败大多是「那台机器上没代码」，不是「选错了机器」。
        pin: task.peerId,
      });
      if (payload.ok === false) {
        setRetryError(
          typeof payload.reason === "string"
            ? payload.reason
            : t("fabric.retryFailed").replace("{reason}", "—"),
        );
      }
    } catch (caught) {
      setRetryError(
        t("fabric.retryFailed").replace(
          "{reason}",
          caught instanceof Error ? caught.message : String(caught),
        ),
      );
    } finally {
      setRetrying(false);
    }
  };

  return (
    <div className={CARD} style={attention ? { backgroundColor: "#FFFCF7" } : undefined}>
      <span aria-hidden className="absolute inset-y-0 left-0 w-[3px]" style={{ backgroundColor: tone.rail }} />

      <div className="px-3 py-2.5 pl-3.5">
        <div className="flex items-start gap-2">
          <span className={`shrink-0 rounded-full px-1.5 py-0.5 text-[10px] font-semibold ${tone.badge}`}>
            {task.stateLabel}
          </span>
          <span className="mt-[3px] shrink-0 text-[11px] text-ink-faint">#{task.taskId.slice(0, 8)}</span>
          {task.overdue && (
            <span className="mt-[2px] shrink-0 rounded-full bg-[#FBF1E0] px-1.5 py-0.5 text-[10px] font-medium text-[#8A5E17]">
              {t("fabric.overdue")}
            </span>
          )}
          <span className="ml-auto shrink-0 text-[11px] text-ink-muted" title={task.updatedLabel}>
            {timingText(t, task.timing)}
          </span>
        </div>

        {conclusion ? (
          <p className="mt-2 text-[13px] leading-relaxed text-ink">{conclusion}</p>
        ) : task.prompt ? (
          <p className="mt-2 line-clamp-2 text-[12px] leading-relaxed text-ink-muted">{task.prompt}</p>
        ) : null}

        {task.error && (
          <p className="mt-1.5 flex items-start gap-1 text-[12px] leading-relaxed text-[#A23A31]">
            <ShieldAlert size={12} className="mt-[3px] shrink-0" />
            <span className="break-words">
              {t("fabric.error")}: {task.error}
            </span>
          </p>
        )}

        {task.report.keyChanges.length > 0 && (
          <details className="mt-1.5">
            <summary className="cursor-pointer text-[11px] text-ink-muted hover:text-ink">
              {t("fabric.report.changes")} · {task.report.keyChanges.length}
            </summary>
            <ul className="mt-1 space-y-0.5 border-l-2 border-[#EFEFF3] pl-2.5 text-[12px] leading-relaxed text-ink-soft">
              {task.report.keyChanges.map((item, index) => (
                <li key={`${task.taskId}-${index}`} className="break-words">
                  {item}
                </li>
              ))}
            </ul>
          </details>
        )}

        {task.report.nextSteps && (
          <p className="mt-1.5 text-[12px] leading-relaxed text-ink-muted">
            <span className="text-ink-faint">{t("fabric.report.next")} · </span>
            {task.report.nextSteps}
          </p>
        )}

        {active && task.progress && (
          <p className="mt-1.5 flex items-center gap-1.5 text-[12px] text-ink-muted">
            <Loader2 size={11} className="shrink-0 animate-spin text-[#3B82F6]" />
            <span className="truncate">{progressText(t, task)}</span>
          </p>
        )}

        {task.files.length > 0 && (
          <p className="mt-1.5 break-words font-mono text-[11px] leading-relaxed text-ink-faint">
            {task.files.join("  ·  ")}
          </p>
        )}

        <div className="mt-2 flex flex-wrap items-center gap-x-2 gap-y-1 border-t border-[#EFEFF3] pt-1.5">
          <span className="text-[11px] text-ink-faint">
            {t("fabric.peer")} #{task.shortPeerId} · {task.deadlineLabel}
          </span>
          {task.report.verified !== null && (
            <span
              className={`flex items-center gap-0.5 rounded-full px-1.5 py-0.5 text-[10px] font-medium ${
                task.report.verified ? "bg-[#E9F3ED] text-[#2B6B4B]" : "bg-[#FBF1E0] text-[#8A5E17]"
              }`}
            >
              {task.report.verified ? <Check size={9} /> : null}
              {task.report.verified ? t("fabric.report.verified") : t("fabric.report.unverified")}
            </span>
          )}
          <span className="ml-auto flex items-center gap-0.5">
            {task.hasDiff && (
              <button
                type="button"
                onClick={() => {
                  setDiffError(null);
                  setBusy("diff");
                  void post({ action: "fabric.diff", taskId: task.taskId })
                    .then((payload) => {
                      const text = typeof payload.text === "string" ? payload.text : "";
                      if (!text) {
                        setDiffError(t("fabric.diffNone"));
                        return;
                      }
                      setDiff({ text, truncated: payload.truncated === true });
                    })
                    .catch((caught: unknown) => {
                      setDiffError(caught instanceof Error ? caught.message : String(caught));
                    })
                    .finally(() => setBusy(null));
                }}
                disabled={busy !== null}
                className={TEXT_BUTTON}
              >
                <Terminal size={11} />
                {busy === "diff" ? t("fabric.diffLoading") : t("fabric.diff")}
              </button>
            )}
            {retryable && task.prompt && (
              <button type="button" onClick={() => void retry()} disabled={retrying} className={TEXT_BUTTON}>
                <RotateCcw size={11} />
                {retrying ? t("fabric.retrying") : t("fabric.retry")}
              </button>
            )}
            {task.report.raw && (
              <button
                type="button"
                onClick={() => setRawOpen((current) => !current)}
                className={TEXT_BUTTON}
                aria-expanded={rawOpen}
              >
                {t("fabric.report.raw")}
              </button>
            )}
          </span>
        </div>

        {diffError && <p className="mt-1 text-[11px] text-[#8A5E17]">{diffError}</p>}
        {retryError && <p className="mt-1 text-[11px] text-[#A23A31]">{retryError}</p>}

        {rawOpen && task.report.raw && (
          <pre className="mt-1.5 max-h-48 overflow-auto whitespace-pre-wrap rounded-lg bg-[#F7F7F9] p-2.5 font-mono text-[11px] leading-5 text-ink-soft">
            {task.report.raw}
          </pre>
        )}

        {diff && (
          <div className="mt-1.5">
            <div className="flex flex-wrap items-center gap-2 text-[11px]">
              {diff.truncated && <span className="text-[#8A5E17]">{t("fabric.diffTruncated")}</span>}
              <a href={`data:text/x-patch;charset=utf-8,${encodeURIComponent(diff.text)}`} download={`${task.taskId}.patch`} className="text-accent-strong underline">
                {t("fabric.diffDownload")}
              </a>
              <button type="button" onClick={() => setDiff(null)} className={`${TEXT_BUTTON} ml-auto`}>
                {t("fabric.diffClose")}
              </button>
            </div>
            <div className="mt-1 flex flex-wrap items-center gap-1.5">
              <button
                type="button"
                disabled={busy !== null}
                onClick={() => {
                  setBusy("apply");
                  setApplyState(null);
                  void post({ action: "fabric.applyDiff", taskId: task.taskId, dryRun: true })
                    .then((payload) => {
                      setApplyState({
                        ready: payload.ok === true,
                        message: typeof payload.message === "string" ? payload.message : "",
                        files: Array.isArray(payload.files) ? (payload.files as string[]) : [],
                      });
                    })
                    .catch((caught: unknown) => {
                      setApplyState({
                        ready: false,
                        message: caught instanceof Error ? caught.message : String(caught),
                        files: [],
                      });
                    })
                    .finally(() => setBusy(null));
                }}
                className={TEXT_BUTTON}
              >
                {busy === "apply" ? t("fabric.applyChecking") : t("fabric.applyCheck")}
              </button>
              {applyState?.ready && (
                <button
                  type="button"
                  disabled={busy !== null}
                  onClick={() => {
                    // 只有用户第二次点击才真正写仓库：这改的是本机文件。
                    setBusy("apply");
                    void post({ action: "fabric.applyDiff", taskId: task.taskId, dryRun: false })
                      .then((payload) => {
                        setApplyState({
                          ready: false,
                          message: typeof payload.message === "string" ? payload.message : "",
                          files: Array.isArray(payload.files) ? (payload.files as string[]) : [],
                        });
                      })
                      .finally(() => setBusy(null));
                  }}
                  className="cursor-pointer rounded-md bg-accent px-2 py-1 text-[11px] font-medium text-white transition-colors duration-150 hover:bg-accent-hover focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[#3B82F6]/40 disabled:opacity-50"
                >
                  {t("fabric.applyConfirm")}
                </button>
              )}
              {applyState?.message && (
                <span className="text-[11px] text-ink-muted">
                  {applyState.message}
                  {applyState.files.length > 0 && (
                    <span className="text-ink-faint"> · {applyState.files.join(", ")}</span>
                  )}
                </span>
              )}
            </div>
            <pre className="mt-1.5 max-h-64 overflow-auto rounded-lg bg-[#F7F7F9] p-2.5 font-mono text-[11px] leading-5 text-ink-soft">
              {diff.text}
            </pre>
          </div>
        )}
      </div>
    </div>
  );
}

/** 入站卡片：本机正在替别人跑什么，以及「我能不能叫停」。 */
export function FabricInboundCard({ task }: { task: FabricInboundRow }) {
  const { t } = useI18n();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const tone = toneFor(task.state, false);

  const cancel = async () => {
    setBusy(true);
    setError(null);
    try {
      const res = await fetch("/api/fabric", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ action: "fabric.cancelInbound", taskId: task.taskId }),
      });
      if (!res.ok) throw new Error(t("fabric.inboundCancelFailed"));
    } catch (caught) {
      setError(caught instanceof Error ? caught.message : String(caught));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className={CARD}>
      <span aria-hidden className="absolute inset-y-0 left-0 w-[3px]" style={{ backgroundColor: tone.rail }} />
      <div className="px-3 py-2.5 pl-3.5">
        <div className="flex items-start gap-2">
          <span className={`shrink-0 rounded-full px-1.5 py-0.5 text-[10px] font-semibold ${tone.badge}`}>
            {task.stateLabel}
          </span>
          <span className="mt-[3px] truncate text-[11px] text-ink-muted">
            {task.peerName || `#${task.shortPeerId}`}
          </span>
          <span className="mt-[3px] shrink-0 text-[11px] text-ink-faint">#{task.taskId.slice(0, 8)}</span>
          <span className="ml-auto shrink-0 text-[11px] text-ink-muted">{timingText(t, task.timing)}</span>
        </div>

        {task.progress && (
          <p className="mt-1.5 flex items-center gap-1.5 text-[12px] text-ink-muted">
            <Loader2 size={11} className="shrink-0 animate-spin text-[#3B82F6]" />
            <span className="truncate">{progressText(t, task)}</span>
          </p>
        )}
        {task.error && (
          <p className="mt-1.5 break-words text-[12px] leading-relaxed text-[#A23A31]">{task.error}</p>
        )}
        {task.workspaceCwd && (
          <p className="mt-1.5 truncate font-mono text-[11px] text-ink-faint" title={task.workspaceCwd}>
            {t("fabric.inboundWorkspace")}: {task.workspaceCwd}
          </p>
        )}

        {task.cancellable && (
          <div className="mt-1.5 border-t border-[#EFEFF3] pt-1.5">
            <button type="button" onClick={() => void cancel()} disabled={busy} className={TEXT_BUTTON}>
              <Ban size={11} />
              {busy ? t("fabric.inboundCancelling") : t("fabric.inboundCancel")}
            </button>
          </div>
        )}
        {error && <p className="mt-1 text-[11px] text-[#A23A31]">{error}</p>}
      </div>
    </div>
  );
}
