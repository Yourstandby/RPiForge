import { ArrowUp, Square } from "lucide-react";
import { useEffect, useRef } from "react";
import { cn } from "../lib/cn";

interface Props {
  value: string;
  running: boolean;
  disabled: boolean;
  onChange: (value: string) => void;
  onSend: () => void;
  onStop: () => void;
}

/** 输入区：自动长高到 200px、Enter 发送 / Shift+Enter 换行、运行中显示方形停止键。 */
export function Composer({ value, running, disabled, onChange, onSend, onStop }: Props) {
  const ref = useRef<HTMLTextAreaElement>(null);

  useEffect(() => {
    const node = ref.current;
    if (!node) return;
    node.style.height = "auto";
    node.style.height = `${Math.min(node.scrollHeight, 200)}px`;
  }, [value]);

  return (
    <div className="border-t border-[var(--line)] bg-[var(--bg)] px-4 py-3">
      <div className="mx-auto w-full max-w-[820px]">
        <div
          className={cn(
            "rounded-[var(--radius-overlay)] border bg-[var(--bg-elevated)] shadow-[0_1px_2px_rgb(17_17_17/0.04)] transition-colors",
            disabled ? "border-[var(--line)]" : "border-[var(--line)] focus-within:border-[var(--accent)]",
          )}
        >
          <textarea
            ref={ref}
            value={value}
            rows={1}
            disabled={disabled}
            onChange={(event) => onChange(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === "Enter" && !event.shiftKey) {
                event.preventDefault();
                if (!running) onSend();
              }
            }}
            placeholder={disabled ? "先在左侧起一个会话" : "问点什么… Enter 发送，Shift+Enter 换行"}
            className="max-h-[200px] w-full resize-none bg-transparent px-3.5 pt-3 pb-1 text-[13.5px] leading-relaxed outline-none placeholder:text-[var(--text-dim)] disabled:cursor-not-allowed"
          />
          <div className="flex items-center gap-2 px-2.5 pb-2">
            <span className="text-[11px] text-[var(--text-dim)]">
              {running ? "停止前不会再发新消息" : "Enter 发送"}
            </span>
            <div className="ml-auto flex items-center gap-1.5">
              {running && (
                <button
                  onClick={onStop}
                  title="中断当前回合"
                  className="grid size-8 place-items-center rounded-[var(--radius-control)] border border-[var(--line)] text-[var(--text)] hover:bg-[var(--bg-hover)]"
                >
                  <Square size={13} />
                </button>
              )}
              <button
                onClick={onSend}
                disabled={disabled || running || value.trim() === ""}
                title="发送"
                className="grid size-8 place-items-center rounded-[var(--radius-control)] bg-[var(--accent)] text-[var(--accent-contrast)] disabled:opacity-40"
              >
                <ArrowUp size={15} />
              </button>
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}
