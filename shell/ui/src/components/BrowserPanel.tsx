"use client";

import { useI18n } from "./I18nProvider";

import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  ArrowLeft,
  ArrowRight,
  CircleDot,
  Globe,
  Loader2,
  RefreshCw,
  SquareArrowOutUpRight,
} from "lucide-react";
import { getElectronApi, type BrowserState } from "@/lib/electron-api";
import { ErrorNotice } from "./ErrorNotice";

/**
 * Built-in browser (right panel).
 *
 * The page itself is a Main-owned WebContentsView. This component draws only
 * the address bar and a DOM placeholder, then reports the placeholder rect over
 * the preload bridge. It never creates a webview, iframe or browser instance.
 */

interface ManagedProcessSummary {
  id: string;
  status: string;
  ready: boolean;
  url: string | null;
  name: string;
}

export function normalizeAddress(input: string): string {
  const value = input.trim();
  if (!value) return "";
  if (/^https?:\/\//i.test(value)) return value;
  if (/^(localhost|127\.0\.0\.1|0\.0\.0\.0|\[::1\])(?::\d+)?(\/|$)/i.test(value)) return `http://${value}`;
  if (/^[\w.-]+:\d+(\/|$)/.test(value)) return `http://${value}`;
  return `https://${value}`;
}

const iconButton =
  "flex h-6 w-6 shrink-0 items-center justify-center rounded-md text-ink-muted transition-colors hover:bg-[#ECECEF] hover:text-ink disabled:opacity-35";

export function BrowserPanel({
  active = true,
}: {
  active?: boolean;
  /** Kept for FilePanel compatibility; Main captures screenshots directly. */
  onBeforeCapture?: () => Promise<(() => void) | undefined>;
}) {
  const { t } = useI18n();
  const api = useMemo(() => getElectronApi(), []);
  /**
   * SSR 时拿不到 preload 的 electron API（`api` 为 null），客户端首帧也可能在
   * preload 之前就渲染 → `disabled` 在两端不一致，React 会报 hydration mismatch。
   * 这里用 mounted 闸门：首帧（服务端 + 客户端首次水合）都按"不支持"渲染，
   * 挂载后再切到真实值，避免属性不一致。
   */
  const [mounted, setMounted] = useState(false);
  useEffect(() => {
    setMounted(true);
  }, []);
  const supported = mounted && Boolean(api?.browserNavigate && api.browserSetBounds);
  const hostRef = useRef<HTMLDivElement | null>(null);

  const [address, setAddress] = useState("");
  const [pageUrl, setPageUrl] = useState("");
  const [pageTitle, setPageTitle] = useState("");
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [navState, setNavState] = useState({ back: false, forward: false });
  const [follow, setFollow] = useState(true);
  const [processes, setProcesses] = useState<ManagedProcessSummary[]>([]);
  const followedUrlRef = useRef("");

  const previewUrl = useMemo(() => {
    const ready = processes.find((item) => item.status === "running" && item.ready && item.url);
    return ready?.url ?? null;
  }, [processes]);

  const applyState = useCallback((state: BrowserState | null) => {
    if (!state) return;
    setPageUrl(state.url);
    setPageTitle(state.title);
    setLoading(state.loading);
    setNavState({ back: state.canGoBack, forward: state.canGoForward });
    if (state.url) setAddress(state.url);
  }, []);

  useEffect(() => {
    if (!api) return;
    let cancelled = false;
    void api.browserGetState?.().then((state) => {
      if (!cancelled) applyState(state);
    });
    const offState = api.onBrowserState?.(applyState);
    const offOpen = api.onBrowserAgentOpen?.(() => {
      window.dispatchEvent(new Event("piforge:browser-open"));
    });
    return () => {
      cancelled = true;
      offState?.();
      offOpen?.();
    };
  }, [api, applyState]);

  // Report the placeholder rect to Main. Only the active tab owns visibility.
  useEffect(() => {
    if (!supported || !api?.browserSetBounds) return;
    const host = hostRef.current;
    if (!host) return;
    /** 上一次已上报的几何；重复值不再跨进程打一遍。 */
    let lastSent = "";
    const push = (bounds: { x: number; y: number; width: number; height: number }, visible: boolean) => {
      const key = `${visible ? 1 : 0}|${bounds.x},${bounds.y},${bounds.width},${bounds.height}`;
      if (key === lastSent) return;
      lastSent = key;
      void api.browserSetBounds!(bounds, visible);
    };
    const apply = () => {
      const rect = host.getBoundingClientRect();
      // 占位区被折叠/隐藏/移出视口（收起右栏、切到文件或 Git 页、窗口太窄）时
      // 必须显式告知 Main 隐藏，**不能直接 return** —— 否则原生视图会停在
      // 上一次的位置，盖在界面上了。这是“收起右栏后浏览器没收回去”的根因。
      const usable =
        rect.width >= 1 && rect.height >= 1 && rect.bottom > 0 && rect.right > 0;
      if (!usable) {
        push({ x: 0, y: 0, width: 0, height: 0 }, false);
        return;
      }
      push(
        { x: Math.round(rect.left), y: Math.round(rect.top), width: Math.round(rect.width), height: Math.round(rect.height) },
        active,
      );
    };
    apply();
    const observer = new ResizeObserver(apply);
    observer.observe(host);
    window.addEventListener("resize", apply);
    // display:none / 父级 overflow 裁剪不会改尺寸时，交叉观察能兜住。
    const intersection = typeof IntersectionObserver === "function"
      ? new IntersectionObserver(() => apply(), { threshold: [0, 1] })
      : null;
    intersection?.observe(host);
    return () => {
      observer.disconnect();
      intersection?.disconnect();
      window.removeEventListener("resize", apply);
      void api.browserSetBounds!({ x: 0, y: 0, width: 0, height: 0 }, false);
    };
  }, [active, api, supported]);

  const navigate = useCallback(async (raw: string) => {
    const url = normalizeAddress(raw);
    if (!url) return;
    setError(null);
    setAddress(url);
    if (!api?.browserNavigate) {
      setError(t("browser.desktopOnly"));
      return;
    }
    setLoading(true);
    try {
      const result = await api.browserNavigate(url);
      if (!result.ok) {
        setError(result.error ?? t("browser.loadFailed"));
        return;
      }
      applyState(result.state ?? null);
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setLoading(false);
    }
  }, [api, applyState, t]);

  const runAction = useCallback(async (action: "back" | "forward" | "reload" | "stop") => {
    if (!api?.browserAction) return;
    setError(null);
    const result = await api.browserAction(action);
    if (!result.ok) setError(result.error ?? t("browser.actionFailed"));
    applyState(result.state ?? null);
  }, [api, applyState, t]);

  useEffect(() => {
    let stopped = false;
    const load = async () => {
      // 隐藏时不起请求：窗口在后台时这份列表没人看（0.9.0 的 4s 轮询是空闲开销之一）。
      if (typeof document !== "undefined" && document.hidden) return;
      try {
        const res = await fetch("/api/processes", { cache: "no-store" });
        if (!res.ok) return;
        const data = (await res.json()) as { processes?: ManagedProcessSummary[] };
        if (!stopped) setProcesses(data.processes ?? []);
      } catch {
        // ignore
      }
    };
    void load();
    // 10s 已能覆盖"开发服务器刚起来"这种真实变化；进程列表本身有
    // /api/processes/events 的 SSE 推送（监控面板用），这里只是取预览地址。
    const id = window.setInterval(() => void load(), 10_000);
    const onVisible = () => {
      if (typeof document !== "undefined" && !document.hidden) void load();
    };
    document.addEventListener("visibilitychange", onVisible);
    return () => {
      stopped = true;
      window.clearInterval(id);
      document.removeEventListener("visibilitychange", onVisible);
    };
  }, []);

  useEffect(() => {
    if (!follow || !previewUrl || followedUrlRef.current === previewUrl) return;
    followedUrlRef.current = previewUrl;
    void navigate(previewUrl);
  }, [follow, previewUrl, navigate]);

  const handleSubmit = (event: React.FormEvent) => {
    event.preventDefault();
    void navigate(address);
  };

  return (
    <div className="flex h-full min-h-0 flex-col bg-white">
      <form
        onSubmit={handleSubmit}
        className="flex h-9 shrink-0 items-center gap-1 border-b border-gray-200/60 bg-[#F5F5F7] px-1.5"
      >
        <button type="button" onClick={() => void runAction("back")} disabled={!navState.back} title={t("browser.back")} aria-label={t("browser.back")} className={iconButton}>
          <ArrowLeft size={13} strokeWidth={2} />
        </button>
        <button type="button" onClick={() => void runAction("forward")} disabled={!navState.forward} title={t("browser.forward")} aria-label={t("browser.forward")} className={iconButton}>
          <ArrowRight size={13} strokeWidth={2} />
        </button>
        <button type="button" onClick={() => void runAction(loading ? "stop" : "reload")} disabled={!pageUrl} title={loading ? t("browser.stop") : t("browser.reload")} aria-label={loading ? t("browser.stop") : t("browser.reload")} className={iconButton}>
          {loading ? <Loader2 size={13} strokeWidth={2} className="animate-spin" /> : <RefreshCw size={12.5} strokeWidth={2} />}
        </button>

        <div className="flex h-6 min-w-0 flex-1 items-center gap-1 rounded-md border border-[#E7E9EE] bg-white px-1.5 focus-within:border-accent/50">
          <Globe size={11} strokeWidth={1.9} className="shrink-0 text-ink-faint" aria-hidden="true" />
          <input
            value={address}
            onChange={(event) => setAddress(event.target.value)}
            placeholder={t("browser.addressPlaceholder")}
            aria-label={t("browser.addressLabel")}
            spellCheck={false}
            disabled={!supported}
            suppressHydrationWarning
            className="min-w-0 flex-1 bg-transparent font-mono text-[11px] text-ink outline-none placeholder:text-ink-faint disabled:opacity-50"
          />
        </div>

        <button type="button" onClick={openExternal(pageUrl)} disabled={!pageUrl} title={t("browser.openExternal")} aria-label={t("browser.openExternal")} className={iconButton}>
          <SquareArrowOutUpRight size={12} strokeWidth={1.9} />
        </button>
      </form>

      {(previewUrl || pageTitle) && (
        <div className="flex h-6 shrink-0 items-center gap-1.5 border-b border-gray-200/50 bg-white px-2 text-[10.5px] text-ink-faint">
          {previewUrl && (
            <button
              type="button"
              onClick={() => void navigate(previewUrl)}
              title={t("browser.previewUrl", { url: previewUrl })}
              className={`flex min-w-0 items-center gap-1 rounded px-1 py-0.5 transition-colors hover:bg-[#ECECEF] ${follow ? "text-accent-strong" : "text-ink-muted"}`}
            >
              <CircleDot size={9} strokeWidth={2.4} aria-hidden="true" />
              <span className="truncate font-mono">{previewUrl}</span>
            </button>
          )}
          {pageTitle && <span className="min-w-0 flex-1 truncate">{pageTitle}</span>}
          <button
            type="button"
            onClick={() => setFollow((value) => !value)}
            title={t("browser.autoPreviewHint")}
            aria-pressed={follow}
            className={`ml-auto shrink-0 rounded px-1.5 py-0.5 transition-colors hover:bg-[#ECECEF] ${follow ? "text-accent-strong" : "text-ink-faint"}`}
          >
            {t("browser.autoPreview", {
              state: follow ? t("browser.on") : t("browser.off"),
            })}
          </button>
        </div>
      )}

      {error && (
        <ErrorNotice
          message={error}
          className="block shrink-0 border-b border-red-100 bg-red-50 px-2 py-1 text-[10.5px] text-red-600"
        />
      )}

      <div ref={hostRef} className="relative min-h-0 flex-1 overflow-hidden bg-white">
        {!supported && (
          <div className="flex h-full flex-col items-center justify-center gap-2 px-4 text-center">
            <Globe size={22} strokeWidth={1.4} className="text-ink-faint" aria-hidden="true" />
            <p className="text-[12px] text-ink-muted">{t("browser.desktopOnly")}</p>
            <p className="text-[11px] leading-5 text-ink-faint">
              {t("browser.mainHolds")}
            </p>
          </div>
        )}
      </div>
    </div>
  );
}

function openExternal(url: string) {
  return () => {
    if (url) window.open(url, "_blank", "noopener,noreferrer");
  };
}

export default BrowserPanel;
