import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "./app/globals.css";
import "katex/dist/katex.min.css";
import { installElectronBridge, installFetchBridge } from "./rpiforge/bridge";
import { Workbench } from "./components/Workbench";
import { I18nProvider } from "./components/I18nProvider";
import { ThemeBoot } from "./components/ThemeBoot";

/**
 * 与 PiForge 的 app/layout.tsx 等价：
 * 1. React 之前先按 localStorage 的 pi-theme 写 <html data-theme>，防首屏闪白
 * 2. 装上 Electron / fetch 两座桥（Tauri 实现），组件源码一行不改
 * 3. 外层套 I18nProvider + ThemeBoot，与 PiForge 的 provider 顺序一致
 */
const THEME_BOOT = `(function(){try{var p=localStorage.getItem("pi-theme");if(p!=="light"&&p!=="dark")p="system";var d=p==="dark"||(p==="system"&&window.matchMedia&&window.matchMedia("(prefers-color-scheme: dark)").matches);var r=document.documentElement;r.dataset.theme=d?"dark":"light";r.style.colorScheme=d?"dark":"light";}catch(e){}})();`;

try {
  // eslint-disable-next-line no-eval
  (0, eval)(THEME_BOOT);
} catch {
  // 主题脚本失败不该阻断启动
}

installElectronBridge();
installFetchBridge();

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <ThemeBoot />
    <I18nProvider>
      <Workbench />
    </I18nProvider>
  </StrictMode>,
);
