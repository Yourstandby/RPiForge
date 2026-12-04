import { Folder, MessageSquarePlus, Search } from "lucide-react";
import { useMemo, useState } from "react";
import { cn } from "../lib/cn";
import type { SessionMeta } from "../types";

interface Props {
  sessions: SessionMeta[];
  activeId: string | null;
  liveId: string | null;
  onOpen: (meta: SessionMeta) => void;
  cwd: string;
  provider: string;
  model: string;
  busy: boolean;
  onCwd: (value: string) => void;
  onProvider: (value: string) => void;
  onModel: (value: string) => void;
  onNewSession: () => void;
}

function projectName(cwd: string): string {
  const trimmed = cwd.replace(/[\\/]+$/, "");
  const parts = trimmed.split(/[\\/]/);
  return parts[parts.length - 1] || cwd;
}

function dayBucket(ms: number): string {
  const now = new Date();
  const then = new Date(ms);
  const sameDay =
    now.getFullYear() === then.getFullYear() &&
    now.getMonth() === then.getMonth() &&
    now.getDate() === then.getDate();
  return sameDay ? "今天" : "更早";
}

/** 左侧会话栏：宽度、分组、选中态对齐 PiForge 的 SessionSidebar（w-[260px]）。 */
export function SessionSidebar(props: Props) {
  const [query, setQuery] = useState("");

  const groups = useMemo(() => {
    const filtered = props.sessions.filter((meta) => {
      if (!query.trim()) return true;
      const needle = query.trim().toLowerCase();
      return (
        meta.session_id.toLowerCase().includes(needle) ||
        meta.cwd.toLowerCase().includes(needle)
      );
    });
    const buckets = new Map<string, SessionMeta[]>();
    for (const meta of filtered) {
      const key = dayBucket(meta.created_at);
      buckets.set(key, [...(buckets.get(key) ?? []), meta]);
    }
    return [...buckets.entries()];
  }, [props.sessions, query]);

  return (
    <aside className="flex w-[260px] shrink-0 flex-col border-r border-[var(--line)] bg-[var(--bg-panel)]">
      <div className="flex items-center justify-between px-3 pt-3 pb-2">
        <span className="text-[11px] font-semibold uppercase tracking-wide text-[var(--text-muted)]">
          会话
        </span>
        <span className="text-[11px] text-[var(--text-dim)]">{props.sessions.length}</span>
      </div>

      <div className="space-y-1.5 px-2 pb-2">
        <div className="flex items-center gap-1.5 rounded-[var(--radius-control)] border border-[var(--line)] bg-[var(--bg-elevated)] px-2">
          <Search size={13} className="text-[var(--text-dim)]" />
          <input
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            placeholder="搜索会话 / 目录"
            className="h-7 w-full bg-transparent text-[12px] outline-none placeholder:text-[var(--text-dim)]"
          />
        </div>

        <div className="rounded-[var(--radius-panel)] border border-[var(--line)] bg-[var(--bg-elevated)] p-2">
          <div className="mb-1.5 text-[11px] font-medium text-[var(--text-muted)]">新会话</div>
          <input
            value={props.cwd}
            onChange={(event) => props.onCwd(event.target.value)}
            placeholder="工作目录（留空 = 内核默认）"
            className="mb-1.5 h-7 w-full rounded-[var(--radius-control)] border border-[var(--line)] px-2 text-[12px] outline-none focus:border-[var(--accent)]"
          />
          <div className="mb-2 flex gap-1.5">
            <input
              value={props.provider}
              onChange={(event) => props.onProvider(event.target.value)}
              placeholder="provider"
              className="h-7 w-1/2 rounded-[var(--radius-control)] border border-[var(--line)] px-2 text-[12px] outline-none focus:border-[var(--accent)]"
            />
            <input
              value={props.model}
              onChange={(event) => props.onModel(event.target.value)}
              placeholder="model"
              className="h-7 w-1/2 rounded-[var(--radius-control)] border border-[var(--line)] px-2 text-[12px] outline-none focus:border-[var(--accent)]"
            />
          </div>
          <button
            onClick={props.onNewSession}
            disabled={props.busy || props.liveId !== null}
            className="flex h-7 w-full items-center justify-center gap-1.5 rounded-[var(--radius-control)] bg-[var(--accent)] text-[12px] font-medium text-[var(--accent-contrast)] disabled:opacity-40"
          >
            <MessageSquarePlus size={13} />
            {props.liveId === null ? "起会话" : "已有运行中会话"}
          </button>
        </div>
      </div>

      <div className="min-h-0 flex-1 overflow-y-auto px-2 pb-3">
        {groups.length === 0 && (
          <div className="px-2 py-6 text-center text-[12px] text-[var(--text-dim)]">还没有会话</div>
        )}
        {groups.map(([label, items]) => (
          <div key={label} className="mb-2">
            <div className="px-1 py-1 text-[11px] font-medium text-[var(--text-dim)]">{label}</div>
            {items.map((meta) => {
              const active = props.activeId === meta.session_id;
              const live = props.liveId === meta.session_id;
              return (
                <button
                  key={meta.session_id}
                  onClick={() => props.onOpen(meta)}
                  className={cn(
                    "mb-0.5 flex w-full flex-col gap-0.5 rounded-[var(--radius-control)] px-2 py-1.5 text-left",
                    active ? "bg-[var(--bg-selected)]" : "hover:bg-[var(--bg-hover)]",
                  )}
                >
                  <div className="flex items-center gap-1.5">
                    <Folder size={12} className="shrink-0 text-[var(--text-dim)]" />
                    <span className="truncate text-[12.5px] font-medium text-[var(--text-strong)]">
                      {projectName(meta.cwd)}
                    </span>
                    {live && (
                      <span className="ml-auto shrink-0 rounded-full bg-[var(--success-bg)] px-1.5 text-[10px] text-[var(--success)]">
                        运行中
                      </span>
                    )}
                  </div>
                  <div className="flex items-center gap-1 text-[11px] text-[var(--text-muted)]">
                    <span className="truncate font-mono">{meta.session_id}</span>
                    <span className="ml-auto shrink-0">{meta.last_seq} 条</span>
                  </div>
                  <div className="truncate text-[10.5px] text-[var(--text-dim)]">{meta.cwd}</div>
                </button>
              );
            })}
          </div>
        ))}
      </div>
    </aside>
  );
}
