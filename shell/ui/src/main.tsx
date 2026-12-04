import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "./app/globals.css";
import "katex/dist/katex.min.css";
import { invoke } from "@tauri-apps/api/core";
import { installBridges } from "./rpiforge/bridge";
import { sseStats } from "./rpiforge/event-source";
import { Workbench } from "./components/Workbench";
import { I18nProvider } from "./components/I18nProvider";
import { ThemeBoot } from "./components/ThemeBoot";
import { ErrorBoundary, reportFatal } from "./rpiforge/diagnostics";

/**
 * 与 PiForge 的 app/layout.tsx 等价：
 * 1. React 之前先按 localStorage 的 pi-theme 写 <html data-theme>，防首屏闪白
 * 2. 装上 Electron / fetch 两座桥（Tauri 实现），组件源码一行不改
 * 3. 外层套 I18nProvider + ThemeBoot，与 PiForge 的 provider 顺序一致
 *
 * diagnostics 是移植期加的：窗口白屏时，错误必须能出现在「窗口标题」和页面上，
 * 否则在 WebView 里既没控制台也看不到堆栈，排障只能靠猜。
 */
const THEME_BOOT = `(function(){try{var p=localStorage.getItem("pi-theme");if(p!=="light"&&p!=="dark")p="system";var d=p==="dark"||(p==="system"&&window.matchMedia&&window.matchMedia("(prefers-color-scheme: dark)").matches);var r=document.documentElement;r.dataset.theme=d?"dark":"light";r.style.colorScheme=d?"dark":"light";}catch(e){}})();`;

try {
  (0, eval)(THEME_BOOT);
} catch {
  // 主题脚本失败不该阻断启动
}

installBridges();

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <ErrorBoundary>
      <ThemeBoot />
      <I18nProvider>
        <Workbench />
      </I18nProvider>
    </ErrorBoundary>
  </StrictMode>,
);

// 兜底：写一行便于远程确认「React 到底挂载了没有」。
document.documentElement.dataset.rpiforgeMounted = "1";
reportFatal;

// ---- 移植期自检：把首屏真实状态写进文件，供外部读 ----
setTimeout(() => {
  void (async () => {
    try {
      const root = document.getElementById("root");
      const describe = (node: Element | null, depth: number): string => {
        if (!node || depth < 0) return "";
        const rect = node.getBoundingClientRect();
        const kids = [...node.children].slice(0, 6).map((child) => describe(child, depth - 1)).filter(Boolean);
        return `${node.tagName.toLowerCase()}${node.id ? "#" + node.id : ""}${node.className && typeof node.className === "string" ? "." + node.className.split(/\s+/).slice(0, 3).join(".") : ""}[${Math.round(rect.width)}x${Math.round(rect.height)}]${kids.length ? "{" + kids.join(",") + "}" : ""}`;
      };
      const payload = [
        `mounted=${document.documentElement.dataset.rpiforgeMounted ?? "?"} title=${document.title}`,
        `elements=${document.querySelectorAll("*").length} body=${document.body.scrollWidth}x${document.body.scrollHeight} innerText=${document.body.innerText.length}`,
        `tree=${describe(root, 3)}`,
        `text=${document.body.innerText.replace(/\s+/g, " ").slice(0, 600)}`,
      ].join("\n");
      await invoke("debug_log", { line: `--- ${new Date().toISOString()} ---\n${payload}` });
    } catch (error) {
      try {
        await invoke("debug_log", { line: `诊断自身失败：${String(error)}` });
      } catch {
        /* 桥都没了就只能算了 */
      }
    }
  })();
}, 3000);


// 移植期：每 5 秒把「焦点在哪、输入框里有什么」写进日志，用于验证 UI 驱动是否到位。
setInterval(() => {
  const active = document.activeElement as HTMLElement | null;
  const areas = [...document.querySelectorAll("textarea, input[type=text]")]
    .slice(0, 3)
    .map((node) => {
      const el = node as HTMLTextAreaElement;
      return `${el.tagName.toLowerCase()}[${el.value ? el.value.slice(0, 40) : ""}]`;
    })
    .join(",");
  const label = active ? `${active.tagName.toLowerCase()}${active.className && typeof active.className === "string" ? "." + active.className.split(/\s+/)[0] : ""}` : "none";
  void invoke("debug_log", { line: `tick active=${label} inputs=${areas || "-"} textLen=${document.body.innerText.length} sse=${sseStats.delivered}/${sseStats.opened}` }).catch(() => {});
}, 5000);

// 逐个输入框的几何：用于把 CSS 坐标换算成屏幕物理坐标（我这边看不到窗口，只能靠它）。
setInterval(() => {
  const rects = [...document.querySelectorAll("textarea")]
    .slice(0, 2)
    .map((node) => {
      const r = (node as HTMLElement).getBoundingClientRect();
      return `${Math.round(r.x)},${Math.round(r.y)},${Math.round(r.width)}x${Math.round(r.height)}`;
    })
    .join(" | ");
  void invoke("debug_log", {
    line: `rect textareas=${rects || "-"} dpr=${window.devicePixelRatio} inner=${window.innerWidth}x${window.innerHeight}`,
  }).catch(() => {});
}, 6000);

// 回归自检：嵌套命名空间必须可用（踩过：api.piCore.onProgress 是 undefined，
// 设置面板的版本选择器直接抛 TypeError 把整个弹窗清空）。
setTimeout(() => {
  const api = (window as unknown as { electronAPI?: Record<string, unknown> }).electronAPI;
  const piCore = api?.piCore as Record<string, unknown> | undefined;
  const onProgress = piCore?.onProgress as ((cb: unknown) => unknown) | undefined;
  let unsubscribe: unknown;
  try {
    unsubscribe = typeof onProgress === "function" ? onProgress(() => {}) : "not-a-function";
  } catch (error) {
    unsubscribe = "threw:" + String(error);
  }
  void invoke("debug_log", {
    line: [
      "electronBridge",
      "piCore=" + typeof piCore,
      "onProgress=" + typeof onProgress,
      "unsubscribe=" + typeof unsubscribe,
      "install=" + typeof piCore?.install,
    ].join(" "),
  }).catch(() => {});
}, 2500);

// 启动耗时埋点：模块求值 → 首帧 → 首次可交互（Workbench 挂载后 DOM 有内容）。
{
  const t0 = performance.now();
  requestAnimationFrame(() => {
    const firstFrame = performance.now() - t0;
    setTimeout(() => {
      const ready = performance.now() - t0;
      void invoke("debug_log", {
        line:
          "perf ui_first_frame " + firstFrame.toFixed(1) + "ms " +
          "ui_ready " + ready.toFixed(1) + "ms " +
          "elements " + document.querySelectorAll("*").length,
      }).catch(() => {});
    }, 1200);
  });
}
