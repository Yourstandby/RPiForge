"use client";

/**
 * 主聊天里的「派给另一台机器」按钮。
 *
 * 为什么要人点这一下：选哪台机器是自动的（宿主侧打分），但「把这段对话内容发到别人机器上」
 * 必须是人主动的动作——静默外发是权限事故，事后通知救不回来。
 * 钉住的机器记在 localStorage，和面板里的「钉住」是同一个键，两处一致。
 */
import { useCallback, useState } from "react";
import { Send } from "lucide-react";
import { useI18n } from "./I18nProvider";

const PIN_STORAGE_KEY = "piforge.fabric.pin";
/** 低于 60 秒的活宿主会判定「本地更快」而拒绝派发，所以按构建类给 5 分钟。 */
const REMOTE_ESTIMATE_MS = 300_000;

export function DispatchRemoteButton({ text, disabled = false }: { text: string; disabled?: boolean }) {
  const { t } = useI18n();
  const [busy, setBusy] = useState(false);
  const [note, setNote] = useState<string | null>(null);
  const [failed, setFailed] = useState(false);

  const dispatch = useCallback(async () => {
    const prompt = text.trim();
    if (!prompt) return;
    setBusy(true);
    setNote(null);
    setFailed(false);
    let pin: string | null = null;
    try {
      pin = window.localStorage.getItem(PIN_STORAGE_KEY);
    } catch {
      pin = null;
    }
    try {
      const res = await fetch("/api/fabric", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          action: "fabric.dispatch",
          prompt,
          estimatedMs: REMOTE_ESTIMATE_MS,
          deadlineClass: "build",
          ...(pin ? { pin } : {}),
        }),
      });
      const payload = (await res.json().catch(() => ({}))) as {
        ok?: boolean;
        taskId?: string;
        reason?: string;
        error?: unknown;
      };
      if (!res.ok || payload.ok === false) {
        setFailed(true);
        setNote(
          payload.reason ??
            (typeof payload.error === "string" ? payload.error : t("fabric.sendAwayFailed")),
        );
        return;
      }
      setNote(t("fabric.sendAwayDone").replace("{taskId}", (payload.taskId ?? "").slice(0, 8)));
      // 提示自己消失：这个位置不该长驻信息。
      setTimeout(() => setNote(null), 6_000);
    } catch (caught) {
      setFailed(true);
      setNote(caught instanceof Error ? caught.message : String(caught));
    } finally {
      setBusy(false);
    }
  }, [text, t]);

  return (
    <span className="flex items-center gap-1">
      <button
        type="button"
        onClick={() => void dispatch()}
        disabled={disabled || busy || !text.trim()}
        aria-label={t("fabric.sendAway")}
        title={t("fabric.sendAwayHint")}
        className="flex h-7 w-7 items-center justify-center rounded-md text-ink-faint transition-colors duration-150 hover:bg-[#ECECEF] hover:text-ink disabled:cursor-not-allowed disabled:opacity-50"
      >
        <Send size={15} strokeWidth={1.5} />
      </button>
      {note && (
        <span className={`max-w-[16rem] truncate text-[11px] ${failed ? "text-[#B0443C]" : "text-[#2F7A55]"}`}>
          {note}
        </span>
      )}
    </span>
  );
}

export default DispatchRemoteButton;
