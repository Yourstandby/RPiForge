"use client";

/**
 * 窗口按钮（最小化 / 最大化·还原 / 关闭）。
 *
 * 为什么页自己要画：Tauri 窗口设成 `decorations: false`（无边框），系统标题栏没有了，
 * 否则就会出现「系统标题栏 RPiForge」压着「页面标题栏 PiForge」两层品牌——就是这个重复。
 * 去边框之后窗口控制必须由页面提供，位置与尺寸照 Electron 版的约定：
 * 右上角、每个 46px 宽、总宽约 138px（`app-titlebar-inner` 的 padding-right 就按它留）。
 *
 * 只在真的跑在 Tauri 里时渲染（判据 `__TAURI_INTERNALS__`）：浏览器 dev 预览与
 * 无头抓图（金图基线）里没有窗口可控制，多画三个按钮会让基线漂。
 */
import { useEffect, useState } from "react";

type Win = {
  minimize: () => Promise<void>;
  toggleMaximize: () => Promise<void>;
  close: () => Promise<void>;
  isMaximized: () => Promise<boolean>;
};

function inTauri(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

async function currentWindow(): Promise<Win | null> {
  if (!inTauri()) return null;
  try {
    const mod = await import("@tauri-apps/api/window");
    return mod.getCurrentWindow() as unknown as Win;
  } catch {
    return null;
  }
}

export function WindowControls() {
  const [maximized, setMaximized] = useState(false);
  const [ready, setReady] = useState(false);

  useEffect(() => {
    let alive = true;
    void (async () => {
      const win = await currentWindow();
      if (!win || !alive) return;
      // 告诉 CSS「页面自己在承担窗口控制」：标题栏右侧要给按钮留位置
      document.documentElement.setAttribute("data-shell", "tauri");
      setReady(true);
      try {
        setMaximized(await win.isMaximized());
      } catch {
        /* 读不到就按「未最大化」画，不影响点击 */
      }
    })();
    return () => {
      alive = false;
      document.documentElement.removeAttribute("data-shell");
    };
  }, []);

  if (!ready) return null;

  // 失败不能静默：权限没配（Tauri 会回 "window.minimize not allowed"）时按钮会「点了没反应」，
  // 那正是最难查的一类 bug。这里把错误写进 rpiforge-debug.log 并在控制台留痕。
  const press = (action: (win: Win) => Promise<void>) => async () => {
    const win = await currentWindow();
    if (!win) return;
    try {
      await action(win);
    } catch (error) {
      const message = "窗口操作失败：" + String(error);
      console.error(message);
      try {
        const { invoke } = await import("@tauri-apps/api/core");
        await invoke("debug_log", { message });
      } catch {
        /* 连日志都写不进去就算了，控制台那条已经够了 */
      }
    }
  };

  const button = "pointer-events-auto flex h-9 w-[46px] items-center justify-center text-ink-muted transition-colors";
  return (
    <div className="window-controls pointer-events-none absolute inset-y-0 right-0 z-50 flex items-stretch">
      <button
        type="button"
        aria-label="最小化"
        title="最小化"
        data-window-control="minimize"
        className={button + " hover:bg-black/[0.06]"}
        onClick={() => void press((win) => win.minimize())()}
      >
        <svg width="10" height="10" viewBox="0 0 10 10" aria-hidden="true">
          <path d="M1 5h8" stroke="currentColor" strokeWidth="1.1" strokeLinecap="round" />
        </svg>
      </button>
      <button
        type="button"
        aria-label={maximized ? "还原" : "最大化"}
        title={maximized ? "还原" : "最大化"}
        data-window-control="maximize"
        className={button + " hover:bg-black/[0.06]"}
        onClick={() =>
          void press(async (win) => {
            await win.toggleMaximize();
            setMaximized(await win.isMaximized());
          })()
        }
      >
        {maximized ? (
          <svg width="10" height="10" viewBox="0 0 10 10" aria-hidden="true">
            <rect x="1.5" y="3" width="5.5" height="5.5" fill="none" stroke="currentColor" strokeWidth="1.1" />
            <path d="M3.5 3V1.5h5.5V7H7.5" fill="none" stroke="currentColor" strokeWidth="1.1" />
          </svg>
        ) : (
          <svg width="10" height="10" viewBox="0 0 10 10" aria-hidden="true">
            <rect x="1.5" y="1.5" width="7" height="7" fill="none" stroke="currentColor" strokeWidth="1.1" />
          </svg>
        )}
      </button>
      <button
        type="button"
        aria-label="关闭"
        title="关闭"
        data-window-control="close"
        className={button + " hover:bg-[#E81123] hover:text-white"}
        onClick={() => void press((win) => win.close())()}
      >
        <svg width="10" height="10" viewBox="0 0 10 10" aria-hidden="true">
          <path d="M1.5 1.5l7 7M8.5 1.5l-7 7" stroke="currentColor" strokeWidth="1.1" strokeLinecap="round" />
        </svg>
      </button>
    </div>
  );
}

export default WindowControls;
