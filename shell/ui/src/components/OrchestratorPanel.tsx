"use client";

import { useI18n } from "./I18nProvider";

import { useCallback, useEffect, useMemo, useState } from "react";
import { GitBranch, GitMerge, Loader2, Network, Square } from "lucide-react";
import type { OrchestratorTaskView } from "@contract/domains/orchestrator";
import { ErrorNotice } from "./ErrorNotice";
import { AgentSpawnTrigger, type AgentSpawnDraft } from "./AgentSpawnTrigger";

const STATUS_COLOR: Record<string, string> = {
  starting: "#9A6B1F",
  running: "#2F7A55",
  stopping: "#9A6B1F",
  stopped: "#9CA3AF",
  crashed: "#B0443C",
  exited: "#6B7280",
};

interface TreeNode {
  task: OrchestratorTaskView;
  children: TreeNode[];
}

function duration(task: OrchestratorTaskView): string {
  const ms = task.finishedAt ? task.durationMs : Date.now() - task.startedAt;
  const seconds = Math.max(0, Math.round(ms / 1000));
  return seconds < 60 ? `${seconds}s` : `${Math.floor(seconds / 60)}m ${seconds % 60}s`;
}

/** Build a parent/child tree; roots are tasks directly owned by a main session. */
function buildTree(tasks: OrchestratorTaskView[]): TreeNode[] {
  const byId = new Map(tasks.map((task) => [task.id, { task, children: [] as TreeNode[] }]));
  const roots: TreeNode[] = [];
  for (const node of byId.values()) {
    if (node.task.parentTaskId && byId.has(node.task.parentTaskId)) {
      byId.get(node.task.parentTaskId)!.children.push(node);
    } else {
      roots.push(node);
    }
  }
  const sort = (nodes: TreeNode[]) => {
    nodes.sort((a, b) => a.task.startedAt - b.task.startedAt);
    for (const node of nodes) sort(node.children);
  };
  sort(roots);
  return roots;
}

/** worker 已经结束、但分支还没合回主干 —— 成果还留在它的 worktree 里。 */
function canMerge(task: OrchestratorTaskView): boolean {
  return !task.mergedAt && Boolean(task.branchName) && ["exited", "stopped", "crashed"].includes(task.status);
}

function Node({ node, depth, stopping, merging, onStop, onMerge }: {
  node: TreeNode;
  depth: number;
  stopping: string | null;
  merging: string | null;
  onStop: (id: string) => void;
  onMerge: (id: string) => void;
}) {
  const { t } = useI18n();
  const { task } = node;
  const [expanded, setExpanded] = useState(true);
  return (
    <div style={{ marginLeft: depth * 12 }} data-testid={`orchestrator-node-${task.id}`}>
      <div className="rounded-lg border border-[#E7E9EE] bg-white px-2.5 py-2">
        <div className="flex items-center gap-1.5">
          {node.children.length > 0 ? (
            <button type="button" onClick={() => setExpanded((value) => !value)} aria-label={expanded ? t("orch.collapse") : t("orch.expand")} className="flex h-4 w-4 items-center justify-center rounded text-[10px] text-ink-faint hover:bg-[#F1F3F7]">
              {expanded ? "▾" : "▸"}
            </button>
          ) : (
            <span className="h-4 w-4" />
          )}
          <span className="h-1.5 w-1.5 shrink-0 rounded-full" style={{ background: STATUS_COLOR[task.status] ?? "var(--text-dim)" }} />
          <span className="min-w-0 flex-1 truncate text-[12px] font-medium text-ink" title={task.task}>{task.name}</span>
          {task.verification.verified ? (
            <span title={task.verification.reason} className="rounded-full border border-[#CBE6D5] bg-[#F2FBF5] px-1.5 py-0.5 text-[9.5px] font-medium text-[#2F7A55]">{t("herdr.verified")}</span>
          ) : (
            <span title={task.verification.reason} className="rounded-full border border-[#F0E0C2] bg-[#FFF9EE] px-1.5 py-0.5 text-[9.5px] font-medium text-[#9A6B1F]">{t("agents.unverified")}</span>
          )}
          <span className="shrink-0 text-[10px] tabular-nums text-ink-faint">{duration(task)}</span>
          {!["stopped", "crashed", "exited"].includes(task.status) && (
            <button type="button" onClick={() => onStop(task.id)} disabled={stopping === task.id} title={t("orch.stopTitle")} aria-label={t("agents.stop", { name: task.name })} className="flex h-4 w-4 items-center justify-center rounded text-ink-faint hover:bg-[#FDF6F5] hover:text-[#B0443C]">
              {stopping === task.id ? <Loader2 size={9} className="animate-spin" /> : <Square size={8} strokeWidth={0} fill="currentColor" />}
            </button>
          )}
        </div>
        <div className="mt-1 flex items-center gap-2 pl-5 text-[10px] text-ink-faint">
          <span className="rounded bg-[#F5F5F7] px-1 py-0.5">{task.status}</span>
          {task.branchName && <span className="inline-flex items-center gap-0.5 truncate"><GitBranch size={9} />{task.branchName}</span>}
          {task.allowBash && (
            <span
              title={t("orch.bashGranted")}
              className="rounded-full border border-[#F0D2CC] bg-[#FDF6F5] px-1 py-0.5 text-[9px] font-medium text-[#B0443C]"
            >
              bash
            </span>
          )}
          {task.mergedAt ? (
            <span
              title={
                task.mergedCommit
                  ? t("orch.mergedWith", { hash: task.mergedCommit })
                  : t("orch.merged")
              }
              className="rounded-full border border-[#CBE6D5] bg-[#F2FBF5] px-1 py-0.5 text-[9px] font-medium text-[#2F7A55]"
            >
              {t("orch.mergedShort")}
              {task.mergedCommit ? ` ${task.mergedCommit}` : ""}
            </span>
          ) : canMerge(task) ? (
            <button
              type="button"
              onClick={() => onMerge(task.id)}
              disabled={merging === task.id}
              title={t("orch.mergeHint")}
              aria-label={t("orch.mergeLabel", { name: task.name })}
              className="inline-flex items-center gap-0.5 rounded-full border border-[#D9DEE8] bg-white px-1.5 py-0.5 text-[9px] font-medium text-ink-muted hover:bg-[#F5F7FB] disabled:opacity-60"
            >
              {merging === task.id ? <Loader2 size={8} className="animate-spin" /> : <GitMerge size={8} />}
              {t("orch.mergeAction")}
            </button>
          ) : null}
          {task.filesChanged.length > 0 && <span>{t("orch.filesChanged", { count: task.filesChanged.length })}</span>}
          {task.workerPid && <span>pid {task.workerPid}</span>}
        </div>
        <p className="mt-1 truncate pl-5 font-mono text-[9.5px] text-ink-muted" title={task.cwd}>{task.cwd}</p>
        {task.error && (
          <ErrorNotice
            message={task.error}
            className="mt-1 block pl-5 text-[10px] text-danger"
          />
        )}
        {task.output && <p className="mt-1 line-clamp-2 pl-5 text-[10px] leading-4 text-ink-faint" title={task.output}>{task.output}</p>}
      </div>
      {expanded && node.children.map((child) => (
        <div key={child.task.id} className="mt-1">
          <Node node={child} depth={depth + 1} stopping={stopping} merging={merging} onStop={onStop} onMerge={onMerge} />
        </div>
      ))}
    </div>
  );
}

/**
 * 编排面板：worker 仍在 Host 的独立进程 + worktree 里跑，这里补一个
 * 「手动派生」入口（否则只能等主 Agent 调 orchestrator_spawn）。
 */
export function OrchestratorPanel({ cwd = null }: { cwd?: string | null }) {
  const { t } = useI18n();
  const [tasks, setTasks] = useState<OrchestratorTaskView[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [stopping, setStopping] = useState<string | null>(null);
  const [merging, setMerging] = useState<string | null>(null);

  const load = useCallback(async () => {
    try {
      const response = await fetch("/api/orchestrator", { cache: "no-store" });
      const data = (await response.json()) as { tasks?: OrchestratorTaskView[]; error?: string };
      if (!response.ok) throw new Error(data.error ?? `HTTP ${response.status}`);
      setTasks(data.tasks ?? []);
      setError(null);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  }, []);

  useEffect(() => {
    void load();
    const timer = window.setInterval(() => void load(), 2_000);
    const onVisible = () => { if (document.visibilityState === "visible") void load(); };
    document.addEventListener("visibilitychange", onVisible);
    window.addEventListener("focus", load);
    return () => {
      window.clearInterval(timer);
      document.removeEventListener("visibilitychange", onVisible);
      window.removeEventListener("focus", load);
    };
  }, [load]);

  const stop = useCallback(async (id: string) => {
    setStopping(id);
    try {
      await fetch("/api/orchestrator", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ action: "stop", id }),
      });
      await load();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setStopping(null);
    }
  }, [load]);

  const merge = useCallback(async (id: string) => {
    setMerging(id);
    try {
      const response = await fetch("/api/orchestrator", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ action: "merge", id }),
      });
      const data = (await response.json()) as { error?: string };
      if (!response.ok || data.error) throw new Error(data.error ?? `HTTP ${response.status}`);
      setError(null);
      await load();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setMerging(null);
    }
  }, [load]);

  const spawn = useCallback(async ({ name, task }: AgentSpawnDraft) => {
    const response = await fetch("/api/orchestrator", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ action: "spawn", name, task, cwd, parentSessionId: "desktop" }),
    });
    const data = (await response.json()) as { error?: string };
    if (!response.ok || data.error) throw new Error(data.error ?? `HTTP ${response.status}`);
    await load();
  }, [cwd, load]);

  const roots = useMemo(() => buildTree(tasks), [tasks]);

  return (
    <div className="flex flex-col gap-1 px-1.5 py-1" data-testid="orchestrator-panel">
      {error && (
        <ErrorNotice
          message={error}
          className="block px-1.5 text-[11px] text-danger"
          fallback={<span className="block px-1.5 py-1 text-[11px] text-ink-faint">{t("settings.dev.waitingEngine")}</span>}
        />
      )}
      <AgentSpawnTrigger
        label={t("orch.newWorker")}
        placeholder={t("orch.taskPlaceholder")}
        submitLabel={t("herdr.submit")}
        hint={t("orch.hint")}
        disabledReason={cwd ? null : t("orch.noCwd")}
        onSubmit={spawn}
      />
      {tasks.length === 0 ? (
        <p className="px-1.5 py-2 text-[11px] leading-5 text-ink-faint">
          <Network size={12} className="mr-1 inline" aria-hidden="true" />
          {t("orch.emptyPrefix")}
          <code className="font-mono text-[10.5px]">orchestrator_spawn</code>
          {t("orch.emptySuffix")}
        </p>
      ) : roots.map((root) => (
        <Node key={root.task.id} node={root} depth={0} stopping={stopping} merging={merging} onStop={(id) => void stop(id)} onMerge={(id) => void merge(id)} />
      ))}
    </div>
  );
}

export default OrchestratorPanel;
