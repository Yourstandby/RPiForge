"use client";

/**
 * 后台任务面板（`bg_task` 的只读视图）。
 *
 * 数据来自 `/api/bg-tasks`（直接读 `.pi-tasks/*.meta.json`），没有 SSE：
 * 任务的生命周期由扩展自己的 runner 管，面板只需要"3 秒看一眼磁盘"。
 * 展开一条 = 读它日志的最后 60 行；完整日志用「打开日志」交给文件面板。
 */
import { useCallback, useEffect, useState } from "react";
import { ChevronDown, ChevronRight, Copy, FileText, Loader2, Timer } from "lucide-react";
import type { BgTaskLogTail, BgTaskState, BgTaskView } from "@/lib/bg-tasks";
import type { TranslationKey } from "@/lib/i18n";
import { useI18n } from "./I18nProvider";

/** 七种状态归成四种展示语气（卡片上没必要让用户分辨 timeout 与 conflict）。 */
const STATE_STYLE: Record<BgTaskState, { key: TranslationKey; dot: string; text: string; pulse: boolean }> = {
  queued: { key: "bgTask.state.running", dot: "#B7791F", text: "text-[#9A5B13]", pulse: true },
  running: { key: "bgTask.state.running", dot: "#3E8A63", text: "text-[#2F7A55]", pulse: true },
  done: { key: "bgTask.state.done", dot: "#3E8A63", text: "text-[#2F7A55]", pulse: false },
  failed: { key: "bgTask.state.failed", dot: "#C2554E", text: "text-[#B0443C]", pulse: false },
  timeout: { key: "bgTask.state.failed", dot: "#C2554E", text: "text-[#B0443C]", pulse: false },
  conflict: { key: "bgTask.state.failed", dot: "#C2554E", text: "text-[#B0443C]", pulse: false },
  cancelled: { key: "bgTask.state.cancelled", dot: "#9CA3AF", text: "text-ink-faint", pulse: false },
};

const POLL_MS = 3000;

function formatMs(ms: number | null): string {
  if (ms === null || !Number.isFinite(ms)) return "—";
  const seconds = ms / 1000;
  if (seconds < 10) return `${seconds.toFixed(1)}s`;
  if (seconds < 60) return `${Math.round(seconds)}s`;
  const minutes = Math.floor(seconds / 60);
  if (minutes < 60) return `${minutes}m ${Math.round(seconds % 60)}s`;
  return `${Math.floor(minutes / 60)}h ${minutes % 60}m`;
}

export function BgTaskPanel({
  cwd,
  active,
  onOpenFile,
}: {
  cwd: string | null;
  /** 面板可见时才轮询，切到别的 tab 就停。 */
  active: boolean;
  onOpenFile?: (filePath: string, fileName: string, line?: number) => void;
}) {
  const { t } = useI18n();
  const [tasks, setTasks] = useState<BgTaskView[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [openId, setOpenId] = useState<string | null>(null);
  const [tail, setTail] = useState<BgTaskLogTail | null>(null);
  const [tailBusy, setTailBusy] = useState(false);
  const [copied, setCopied] = useState<string | null>(null);

  const load = useCallback(async () => {
    if (!cwd) {
      setTasks([]);
      return;
    }
    try {
      const response = await fetch(`/api/bg-tasks?cwd=${encodeURIComponent(cwd)}`);
      if (!response.ok) throw new Error(`HTTP ${response.status}`);
      const data = (await response.json()) as { tasks?: BgTaskView[] };
      setTasks(data.tasks ?? []);
      setError(null);
    } catch {
      setTasks((current) => current ?? []);
      setError(t("bgTask.error"));
    }
  }, [cwd, t]);

  useEffect(() => {
    void load();
  }, [load]);

  useEffect(() => {
    if (!active || !cwd) return;
    const timer = setInterval(() => void load(), POLL_MS);
    return () => clearInterval(timer);
  }, [active, cwd, load]);

  const openTail = async (task: BgTaskView) => {
    if (openId === task.id) {
      setOpenId(null);
      setTail(null);
      return;
    }
    setOpenId(task.id);
    setTail(null);
    setTailBusy(true);
    try {
      const response = await fetch(
        `/api/bg-tasks?cwd=${encodeURIComponent(cwd ?? "")}&id=${encodeURIComponent(task.id)}&tail=60`,
      );
      const data = response.ok ? ((await response.json()) as { tail?: BgTaskLogTail }) : null;
      setTail(data?.tail ?? null);
    } catch {
      setTail(null);
    } finally {
      setTailBusy(false);
    }
  };

  const copyPath = async (task: BgTaskView) => {
    try {
      await navigator.clipboard.writeText(task.logPath);
      setCopied(task.id);
      setTimeout(() => setCopied(null), 1200);
    } catch {
      /* 剪贴板不可用时静默：路径在卡片上本来就可见 */
    }
  };

  return (
    <section className="mx-1.5 mb-2">
      <div className="flex items-center gap-1.5 px-1 py-1">
        <FileText size={12} strokeWidth={2} aria-hidden="true" className="text-ink-faint" />
        <span className="text-[11px] font-medium text-ink-muted">{t("bgTask.title")}</span>
        {tasks && tasks.length > 0 && (
          <span className="rounded border border-[#E3E8F2] bg-[#F7F8FA] px-1 text-[9px] text-ink-faint">
            {tasks.length}
          </span>
        )}
        {error && <span className="truncate text-[9.5px] text-[#B0443C]">{error}</span>}
      </div>

      {tasks === null && (
        <p className="px-1 py-1 text-[10px] text-ink-faint">{t("bgTask.loading")}</p>
      )}
      {tasks !== null && tasks.length === 0 && (
        <p className="px-1 py-1 text-[10px] text-ink-faint">{t("bgTask.empty")}</p>
      )}

      {tasks?.map((task) => {
        const style = STATE_STYLE[task.state];
        const open = openId === task.id;
        return (
          <div
            key={task.id}
            className="mb-1.5 rounded-lg border border-[#E7E9EE] bg-white px-2.5 py-2 shadow-[0_1px_2px_rgba(17,17,17,0.03)]"
          >
            <div className="flex items-center gap-1.5">
              <span
                className={`h-1.5 w-1.5 shrink-0 rounded-full ${style.pulse ? "animate-pulse" : ""}`}
                style={{ background: style.dot }}
                aria-hidden="true"
              />
              <span className="shrink-0 font-mono text-[10px] text-ink-faint">#{task.id}</span>
              <span className="min-w-0 flex-1 truncate text-[12px] font-medium text-ink" title={task.cmd}>
                {task.label}
              </span>
              <span className="shrink-0 rounded border border-[#E3E8F2] bg-[#F7F8FA] px-1 py-0.5 text-[9px] uppercase text-ink-faint">
                {task.mode}
              </span>
              <span className={`shrink-0 text-[9.5px] font-medium ${style.text}`}>{t(style.key)}</span>
            </div>

            <p className="mt-0.5 truncate font-mono text-[10.5px] text-ink-faint" title={task.cmd}>
              {task.cmd}
            </p>

            <div className="mt-1 flex flex-wrap items-center gap-x-2 gap-y-0.5 text-[10px] text-ink-faint">
              <span className="flex items-center gap-0.5">
                <Timer size={9} strokeWidth={2} aria-hidden="true" />
                {formatMs(task.ms)}
              </span>
              {task.exit !== null && <span>exit {task.exit}</span>}
              {task.attempts > 1 && <span>×{task.attempts}</span>}
              {task.branch && (
                <span className="truncate" title={task.branch}>
                  {task.branch}
                </span>
              )}
              {task.note && (
                <span className="truncate text-[#B0443C]" title={task.note}>
                  {task.note}
                </span>
              )}
              <button
                type="button"
                onClick={() => onOpenFile?.(task.logPath, `${task.id}.log`)}
                disabled={!onOpenFile}
                className="flex items-center gap-0.5 text-accent-strong hover:underline disabled:opacity-50"
              >
                <FileText size={9} strokeWidth={2} aria-hidden="true" />
                {t("bgTask.openLog")}
              </button>
              <button
                type="button"
                onClick={() => void copyPath(task)}
                className="flex items-center gap-0.5 hover:text-ink-muted"
              >
                <Copy size={9} strokeWidth={2} aria-hidden="true" />
                {copied === task.id ? t("bgTask.copied") : t("bgTask.copyPath")}
              </button>
              <button
                type="button"
                onClick={() => void openTail(task)}
                className="flex items-center gap-0.5 hover:text-ink-muted"
              >
                {open ? (
                  <ChevronDown size={9} strokeWidth={2} aria-hidden="true" />
                ) : (
                  <ChevronRight size={9} strokeWidth={2} aria-hidden="true" />
                )}
                {open ? t("bgTask.hideTail") : t("bgTask.showTail")}
              </button>
            </div>

            {open && (
              <div className="mt-1 rounded border border-[#EEF1F6] bg-[#FAFBFC] px-2 py-1">
                {tailBusy && (
                  <span className="flex items-center gap-1 text-[10px] text-ink-faint">
                    <Loader2 size={9} className="animate-spin" aria-hidden="true" />
                    {t("bgTask.loading")}
                  </span>
                )}
                {!tailBusy && tail && (
                  <pre className="max-h-40 overflow-auto whitespace-pre-wrap break-words font-mono text-[10px] leading-4 text-ink-muted">
                    {tail.text || t("bgTask.emptyTail")}
                  </pre>
                )}
                {!tailBusy && !tail && (
                  <span className="text-[10px] text-ink-faint">{t("bgTask.emptyTail")}</span>
                )}
              </div>
            )}
          </div>
        );
      })}
    </section>
  );
}
