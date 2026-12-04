"use client";

import { useCallback, useEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
import { AlertTriangle, Bell, Check, ChevronRight, CircleAlert, Info, X } from "lucide-react";
import { useI18n } from "./I18nProvider";
import { useDismissOnOutsideClick } from "../hooks/useDismissOnOutsideClick";
import {
  dismissExtensionNotification,
  getExtensionNotifications,
  getServerExtensionNotifications,
  subscribeExtensionNotifications,
} from "../lib/extension-notifications";

export interface DoneTaskItem {
  /** Session-tab key. */
  key: string;
  title: string;
  doneAt: number;
  summary?: string;
}

interface Props {
  /** 会话 / 子 agent 跑完的卡片（Workbench 传入）。 */
  doneItems: DoneTaskItem[];
  onOpenDone: (key: string) => void;
  onReadDone: (key: string) => void;
}

/**
 * 右下角通知中心：**一个**栈，两种条目。
 *
 * 之前有两套并存的东西：会话完成卡片（右下）+ 扩展通知（顶部居中单槽）。
 * 同一个屏幕上两个方向的提示，用户得同时盯两处，而且扩展通知会互相顶掉。
 * 现在合成一条时间轴：新的在下面，最多 4 条，超出的折成「还有 N 条」。
 *   - 完成卡：点一下跳会话，12s 没人理自动淡出
 *   - 扩展通知：严重度决定图标/色条/停留时长（info 5s，warning·error 8s），
 *     悬停暂停计时，可点 × 关闭
 */

const VISIBLE_MAX = 4;
const DONE_AUTO_HIDE_MS = 12_000;
const DONE_FADE_MS = 700;

const SEVERITY = {
  info: { Icon: Info, accent: "#CBD5E1", icon: "#5B7089", ms: 5000 },
  warning: { Icon: AlertTriangle, accent: "#F3D3A8", icon: "#C2831F", ms: 8000 },
  error: { Icon: CircleAlert, accent: "#F0C9C4", icon: "#B42318", ms: 8000 },
} as const;

const CARD =
  "pointer-events-auto group relative w-[272px] origin-bottom-right overflow-hidden rounded-xl border border-[#E3E6EB] bg-white text-left " +
  "shadow-[0_10px_30px_-10px_rgba(15,23,42,0.22),0_1px_2px_rgba(15,23,42,0.06)] transition-all ease-out";

function enterClass(shown: boolean, hoverable: boolean): string {
  const base = shown
    ? "translate-x-0 translate-y-0 scale-100 opacity-100 duration-300"
    : "translate-x-2 translate-y-2 scale-95 opacity-0 duration-500";
  return hoverable
    ? `${base} hover:-translate-y-0.5 hover:border-[#CADCF7] hover:shadow-[0_16px_36px_-12px_rgba(15,23,42,0.3)]`
    : base;
}

function useEntered(): boolean {
  const [entered, setEntered] = useState(false);
  useEffect(() => {
    const raf = window.requestAnimationFrame(() => setEntered(true));
    return () => window.cancelAnimationFrame(raf);
  }, []);
  return entered;
}

function formatTime(ts: number): string {
  const d = new Date(ts);
  return `${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}`;
}

function DoneCard({ item, fading, onSelect }: { item: DoneTaskItem; fading: boolean; onSelect: (item: DoneTaskItem) => void }) {
  const { t } = useI18n();
  const entered = useEntered();
  return (
    <button
      type="button"
      onClick={() => onSelect(item)}
      title={t("taskDone.openHint", { title: item.title })}
      className={[CARD, "px-3 py-2.5", enterClass(entered && !fading, true)].join(" ")}
    >
      <div className="flex items-center gap-2">
        <span className="flex h-5 w-5 shrink-0 items-center justify-center rounded-md bg-[#E9F7EF] text-[#15803D]">
          <Check size={11} strokeWidth={3} aria-hidden="true" />
        </span>
        <span className="text-[11px] font-semibold tracking-[0.01em] text-[#15803D]">{t("taskDone.title")}</span>
        <span className="ml-auto shrink-0 font-mono text-[10px] tabular-nums text-[#9AA1AC]">
          {formatTime(item.doneAt)}
        </span>
      </div>
      <div className="mt-1.5 truncate text-[12.5px] font-semibold leading-[18px] text-[#1F2937]">{item.title}</div>
      <div className="mt-1 flex items-center gap-1 text-[11px] leading-4 text-[#8B93A1]">
        <span className="min-w-0 flex-1 truncate">{t("taskDone.openSession")}</span>
        <ChevronRight
          size={11}
          strokeWidth={2.2}
          aria-hidden="true"
          className="shrink-0 text-[#B4BAC5] transition-transform duration-200 group-hover:translate-x-0.5 group-hover:text-[#2563EB]"
        />
      </div>
    </button>
  );
}

function NotifyCard({ item, onDismiss }: { item: { id: string; message: string; notifyType: "info" | "warning" | "error" }; onDismiss: (id: string) => void }) {
  const { t } = useI18n();
  const view = SEVERITY[item.notifyType] ?? SEVERITY.info;
  const { Icon } = view;
  const entered = useEntered();
  const [leaving, setLeaving] = useState(false);
  const leavingRef = useRef(false);
  const timerRef = useRef<number | null>(null);

  const clearTimer = useCallback(() => {
    if (timerRef.current !== null) {
      window.clearTimeout(timerRef.current);
      timerRef.current = null;
    }
  }, []);

  const close = useCallback(() => {
    if (leavingRef.current) return;
    leavingRef.current = true;
    clearTimer();
    setLeaving(true);
    window.setTimeout(() => onDismiss(item.id), 180);
  }, [clearTimer, item.id, onDismiss]);

  const arm = useCallback(
    (ms: number) => {
      clearTimer();
      timerRef.current = window.setTimeout(() => {
        timerRef.current = null;
        close();
      }, ms);
    },
    [clearTimer, close],
  );

  useEffect(() => {
    arm(view.ms);
    return clearTimer;
    // 只在挂载时启动一次计时；悬停/离开由事件重新计时。
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const [head, ...rest] = item.message.split(/\r?\n/).filter((line, i) => i === 0 || line.trim());

  return (
    <div
      role="status"
      className={[CARD, "py-2.5 pl-3.5 pr-2.5", enterClass(entered && !leaving, false)].join(" ")}
      onMouseEnter={clearTimer}
      onMouseLeave={() => arm(2500)}
    >
      <span aria-hidden="true" className="absolute inset-y-0 left-0 w-[3px]" style={{ background: view.accent }} />
      <div className="flex items-start gap-2.5">
        <Icon size={13} strokeWidth={2.1} aria-hidden="true" className="mt-[3px] shrink-0" style={{ color: view.icon }} />
        <div className="min-w-0 flex-1">
          <div className="text-[12.5px] font-medium leading-[18px] text-ink [overflow-wrap:anywhere]">{head}</div>
          {rest.length > 0 && (
            <div className="mt-1 space-y-0.5">
              {rest.map((line, i) => (
                <div key={i} className="font-mono text-[11px] leading-[16px] text-[#8B93A1] [overflow-wrap:anywhere]">
                  {line}
                </div>
              ))}
            </div>
          )}
        </div>
        <button
          type="button"
          onClick={close}
          aria-label={t("extToast.dismiss")}
          className="-mr-0.5 -mt-0.5 shrink-0 rounded-md p-1 text-[#9AA1AC] opacity-0 transition-opacity hover:bg-[#F1F3F6] hover:text-[#4B5563] focus-visible:opacity-100 group-hover:opacity-100"
        >
          <X size={12} strokeWidth={2.4} aria-hidden="true" />
        </button>
      </div>
    </div>
  );
}

/**
 * 窄窗口下（<900px）右下角会被输入框和内容挤满，常驻栈挡视线，
 * 所以默认收成一个铃铛：未读数在徽标上，点开才铺开。
 * 用 null 表示「跟随断点」——用户手动展开/收起过就记他的选择，
 * 不再被后续断点变化覆盖（拖动窗口时不该自己乱开乱关）。
 */
function useNarrowViewport(maxWidth = 900): boolean {
  const subscribe = useCallback(
    (onChange: () => void) => {
      if (typeof window === "undefined" || typeof window.matchMedia !== "function") return () => {};
      const media = window.matchMedia(`(max-width: ${maxWidth}px)`);
      media.addEventListener("change", onChange);
      return () => media.removeEventListener("change", onChange);
    },
    [maxWidth],
  );
  const getSnapshot = useCallback(() => {
    if (typeof window === "undefined" || typeof window.matchMedia !== "function") return false;
    return window.matchMedia(`(max-width: ${maxWidth}px)`).matches;
  }, [maxWidth]);
  return useSyncExternalStore(subscribe, getSnapshot, () => false);
}

export function NotificationCenter({ doneItems, onOpenDone, onReadDone }: Props) {
  const { t } = useI18n();
  const narrow = useNarrowViewport();
  const [userExpanded, setUserExpanded] = useState<boolean | null>(null);
  const open = userExpanded ?? !narrow;
  const rootRef = useRef<HTMLDivElement>(null);
  // 窄屏才需要「点外面/Esc 收起」；宽屏是常驻面板，不该被一次误点清空。
  useDismissOnOutsideClick(rootRef, narrow && open, () => setUserExpanded(false));
  const notifications = useSyncExternalStore(
    subscribeExtensionNotifications,
    getExtensionNotifications,
    getServerExtensionNotifications,
  );

  const doneOrdered = useMemo(() => [...doneItems].sort((a, b) => a.doneAt - b.doneAt), [doneItems]);

  const [fading, setFading] = useState<string[]>([]);
  const timersRef = useRef(new Map<string, number>());
  const onReadRef = useRef(onReadDone);
  onReadRef.current = onReadDone;

  const visibleDone = useMemo(() => doneOrdered.slice(-VISIBLE_MAX), [doneOrdered]);
  const doneSignature = visibleDone.map((item) => item.key).join("|");

  // 完成卡：进来就开始计时，到点变淡。
  // 收起时（窄屏铃铛态）不计时：没人看得见的卡片不该被悄悄标成已读。
  useEffect(() => {
    if (!open) {
      for (const timer of timersRef.current.values()) window.clearTimeout(timer);
      timersRef.current.clear();
      return;
    }
    const live = new Map(timersRef.current);
    for (const item of visibleDone) {
      if (live.has(item.key)) continue;
      live.set(
        item.key,
        window.setTimeout(() => {
          setFading((prev) => (prev.includes(item.key) ? prev : [...prev, item.key]));
        }, DONE_AUTO_HIDE_MS),
      );
    }
    const ids = new Set(visibleDone.map((item) => item.key));
    for (const [key, timer] of live) {
      if (ids.has(key)) continue;
      window.clearTimeout(timer);
      live.delete(key);
    }
    timersRef.current = live;
    // signature 变化才重新对账；数组本身每次都新建。
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [doneSignature, open]);

  const fadingSignature = fading.join("|");
  useEffect(() => {
    if (fading.length === 0) return;
    const ids = new Set(visibleDone.map((item) => item.key));
    const timers = fading
      .filter((key) => ids.has(key))
      .map((key) =>
        window.setTimeout(() => {
          onReadRef.current(key);
          setFading((prev) => prev.filter((item) => item !== key));
        }, DONE_FADE_MS),
      );
    return () => timers.forEach((timer) => window.clearTimeout(timer));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [fadingSignature]);

  useEffect(() => {
    const ids = new Set(doneItems.map((item) => item.key));
    setFading((prev) => {
      const next = prev.filter((key) => ids.has(key));
      return next.length === prev.length ? prev : next;
    });
  }, [doneItems]);

  useEffect(() => () => {
    for (const timer of timersRef.current.values()) window.clearTimeout(timer);
    timersRef.current.clear();
  }, []);

  const handleSelect = useCallback(
    (item: DoneTaskItem) => {
      onOpenDone(item.key);
      onReadDone(item.key);
    },
    [onOpenDone, onReadDone],
  );

  const handleDismissNotify = useCallback((id: string) => dismissExtensionNotification(id), []);

  // 一条时间轴：完成卡与扩展通知按时间混排，新的在下面。
  const entries = useMemo(() => {
    const merged: Array<{ id: string; at: number; done?: DoneTaskItem; notify?: (typeof notifications)[number] }> = [
      ...doneOrdered.map((item) => ({ id: `done:${item.key}`, at: item.doneAt, done: item })),
      ...notifications.map((item) => ({ id: `notify:${item.id}`, at: item.at, notify: item })),
    ];
    merged.sort((a, b) => a.at - b.at);
    return merged;
  }, [doneOrdered, notifications]);

  const count = entries.length;
  if (count === 0) return null;

  const limit = open ? (narrow ? 2 : VISIBLE_MAX) : 0;
  const visible = entries.slice(-limit);
  const hidden = count - visible.length;
  const badge = count > 9 ? "9+" : String(count);

  return (
    <div
      aria-live="polite"
      ref={rootRef}
      className="pointer-events-none fixed bottom-12 right-4 z-40 flex flex-col items-end gap-2"
    >
      {open && hidden > 0 && (
        <div className="pointer-events-auto rounded-full border border-[#E3E6EB] bg-white/95 px-2.5 py-1 font-mono text-[10.5px] text-[#8B93A1] shadow-[0_6px_18px_-8px_rgba(15,23,42,0.25)]">
          {t("notifyCenter.more", { count: hidden })}
        </div>
      )}
      {visible.map((entry) =>
        entry.done ? (
          <DoneCard key={entry.id} item={entry.done} fading={fading.includes(entry.done.key)} onSelect={handleSelect} />
        ) : (
          <NotifyCard key={entry.id} item={entry.notify!} onDismiss={handleDismissNotify} />
        ),
      )}
      {narrow && (
        <button
          type="button"
          onClick={() => setUserExpanded(!open)}
          aria-expanded={open}
          aria-label={t("notifyCenter.toggle", { count })}
          title={t("notifyCenter.toggle", { count })}
          className="pointer-events-auto relative flex h-10 w-10 items-center justify-center rounded-full border border-[#E3E6EB] bg-white text-[#5B7089] shadow-[0_10px_26px_-12px_rgba(15,23,42,0.35)] transition-all duration-200 hover:border-[#CADCF7] hover:text-[#2563EB] active:scale-95 motion-reduce:transition-none"
        >
          <Bell size={16} strokeWidth={2.1} aria-hidden="true" />
          {count > 0 && !open && (
            <span className="absolute -right-1 -top-1 flex h-[18px] min-w-[18px] items-center justify-center rounded-full bg-[#2563EB] px-1 font-mono text-[10px] font-semibold tabular-nums text-white">
              {badge}
            </span>
          )}
        </button>
      )}
    </div>
  );
}

export default NotificationCenter;
