import { Boxes, History, RefreshCw } from "lucide-react";
import { cn } from "../lib/cn";

interface Props {
  status: string;
  baseline: string;
  online: boolean;
  onRefresh: () => void;
}

/** 顶部标题栏：应用标识 + 内核状态 + 刷新。风格对齐 PiForge 的 TitleBar（h-11、底边 1px）。 */
export function TitleBar({ status, baseline, online, onRefresh }: Props) {
  return (
    <header className="flex h-11 shrink-0 items-center gap-2 border-b border-[var(--line)] bg-[var(--bg-elevated)] px-3">
      <div className="flex items-center gap-2">
        <span className="grid size-6 place-items-center rounded-[var(--radius-control)] bg-[var(--accent)] text-[var(--accent-contrast)]">
          <Boxes size={14} />
        </span>
        <span className="text-[13px] font-semibold text-[var(--text-strong)]">RPiForge</span>
      </div>

      <div className="ml-2 flex items-center gap-1.5 text-[11px] text-[var(--text-muted)]">
        <span
          className={cn(
            "inline-block size-1.5 rounded-full",
            online ? "bg-[var(--success)]" : "bg-[var(--text-dim)]",
          )}
        />
        <span className="truncate max-w-[420px]">{status}</span>
        <span className="rounded-[var(--radius-control)] bg-[var(--bg-subtle)] px-1.5 py-0.5 font-mono">
          pi {baseline}
        </span>
      </div>

      <div className="ml-auto flex items-center gap-1">
        <button
          title="刷新会话列表"
          onClick={onRefresh}
          className="grid size-7 place-items-center rounded-[var(--radius-control)] text-[var(--text-muted)] hover:bg-[var(--bg-hover)] hover:text-[var(--text)]"
        >
          <RefreshCw size={14} />
        </button>
        <button
          title="历史（从磁盘重建，内核不在也能看）"
          className="grid size-7 place-items-center rounded-[var(--radius-control)] text-[var(--text-muted)] hover:bg-[var(--bg-hover)] hover:text-[var(--text)]"
        >
          <History size={14} />
        </button>
      </div>
    </header>
  );
}
