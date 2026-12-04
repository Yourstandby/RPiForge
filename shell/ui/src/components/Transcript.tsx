import { useMemo } from "react";
import Markdown from "react-markdown";
import remarkGfm from "remark-gfm";
import { CheckCircle2, ChevronRight, Wrench, XCircle } from "lucide-react";
import { cn } from "../lib/cn";
import type { Turn } from "../types";

interface Props {
  turns: Turn[];
  streaming: string;
  running: boolean;
  emptyHint?: React.ReactNode;
}

function ToolCard({ turn }: { turn: Extract<Turn, { kind: "tool" }> }) {
  return (
    <details className="group mb-2 rounded-[var(--radius-panel)] border border-[var(--line)] bg-[var(--bg-elevated)]">
      <summary className="flex cursor-pointer list-none items-center gap-2 px-3 py-2">
        <Wrench size={13} className="text-[var(--accent-strong)]" />
        <span className="text-[12.5px] font-medium text-[var(--text-strong)]">
          工具 {turn.name ?? "?"}
        </span>
        {turn.is_error ? (
          <span className="flex items-center gap-1 text-[11px] text-[var(--danger)]">
            <XCircle size={12} /> 失败
          </span>
        ) : (
          <span className="flex items-center gap-1 text-[11px] text-[var(--success)]">
            <CheckCircle2 size={12} /> 完成
          </span>
        )}
        <ChevronRight
          size={13}
          className="ml-auto text-[var(--text-dim)] transition-transform group-open:rotate-90"
        />
      </summary>
      <pre className="max-h-72 overflow-auto border-t border-[var(--border-subtle)] bg-[var(--code-bg)] px-3 py-2 font-mono text-[11.5px] leading-relaxed whitespace-pre-wrap break-words">
        {turn.text || "(无输出)"}
      </pre>
    </details>
  );
}

/** 转录区：用户右、助手左，工具卡片可折叠。渲染口径与 Rust 侧 fold 一致。 */
export function Transcript({ turns, streaming, running, emptyHint }: Props) {
  const rows = useMemo(() => turns, [turns]);

  if (rows.length === 0 && streaming === "" && !running) {
    return (
      <div className="flex h-full items-center justify-center p-8 text-center text-[13px] text-[var(--text-dim)]">
        {emptyHint ?? "在左侧起一个会话，然后在这里提问"}
      </div>
    );
  }

  return (
    <div className="mx-auto flex w-full max-w-[820px] flex-col gap-3 px-6 py-5">
      {rows.map((turn, index) => {
        const key = `${index}-${turn.kind}`;
        switch (turn.kind) {
          case "user":
            return (
              <div key={key} className="flex justify-end">
                <div className="max-w-[85%] rounded-[var(--radius-overlay)] rounded-br-[6px] bg-[var(--accent-soft)] px-3.5 py-2 text-[13.5px] whitespace-pre-wrap break-words text-[var(--text-strong)]">
                  {turn.text}
                </div>
              </div>
            );
          case "assistant":
            return (
              <div key={key} className="flex flex-col gap-1">
                {turn.tool_calls.length > 0 && (
                  <div className="mb-1 flex flex-wrap gap-1">
                    {turn.tool_calls.map((call, callIndex) => (
                      <span
                        key={`${key}-${callIndex}`}
                        className="rounded-full border border-[var(--line)] bg-[var(--bg-elevated)] px-2 py-0.5 font-mono text-[11px] text-[var(--text-muted)]"
                      >
                        → {call.name}
                      </span>
                    ))}
                  </div>
                )}
                {turn.text.trim() !== "" && (
                  <div className="md text-[13.5px] text-[var(--text)]">
                    <Markdown remarkPlugins={[remarkGfm]}>{turn.text}</Markdown>
                  </div>
                )}
                {turn.model && (
                  <div className="text-[10.5px] text-[var(--text-dim)]">
                    {turn.model}
                    {turn.stop_reason ? ` · ${turn.stop_reason}` : ""}
                  </div>
                )}
              </div>
            );
          case "tool":
            return <ToolCard key={key} turn={turn} />;
          case "run_end":
            return (
              <div key={key} className="flex items-center gap-2 py-1 text-[11px] text-[var(--text-dim)]">
                <span className="h-px flex-1 bg-[var(--divider)]" />
                <span
                  className={cn(
                    "rounded-full px-2 py-0.5",
                    turn.outcome === "completed"
                      ? "bg-[var(--success-bg)] text-[var(--success)]"
                      : "bg-[var(--danger-bg)] text-[var(--danger)]",
                  )}
                >
                  {turn.outcome}
                </span>
                {turn.error && <span className="text-[var(--danger)]">{turn.error}</span>}
                <span className="h-px flex-1 bg-[var(--divider)]" />
              </div>
            );
        }
      })}

      {streaming !== "" && (
        <div className="md text-[13.5px] text-[var(--text)]">
          <Markdown remarkPlugins={[remarkGfm]}>{streaming}</Markdown>
        </div>
      )}

      {running && (
        <div className="flex items-center gap-1.5 text-[11.5px] text-[var(--text-muted)]">
          <span className="size-1.5 animate-pulse rounded-full bg-[var(--accent)]" />
          正在运行…
        </div>
      )}
    </div>
  );
}
