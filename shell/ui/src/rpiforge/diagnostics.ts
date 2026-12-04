/**
 * 移植期的诊断层。WebView 里没有控制台可看，所以：
 * - 未捕获错误 → 写进 `document.title`（窗口标题）与页面上的红色浮层
 * - React 渲染期错误 → ErrorBoundary 接住，同样展示
 * 排障时只要看一眼窗口标题就能知道是不是崩了。
 */
import { Component, type ErrorInfo, type ReactNode } from "react";

let shown = false;

export function reportFatal(source: string, detail: string): void {
  // 标题里只放首行，避免撑爆标题栏；完整内容进浮层。
  const first = detail.split("\n")[0]?.slice(0, 120) ?? "unknown";
  document.title = `ERR[${source}] ${first}`;
  if (shown) return;
  shown = true;
  const host = document.createElement("div");
  host.id = "rpiforge-fatal";
  host.style.cssText = [
    "position:fixed",
    "inset:auto 12px 12px 12px",
    "max-height:55vh",
    "overflow:auto",
    "z-index:2147483647",
    "background:#fdf0ef",
    "border:1px solid #f2d3d0",
    "color:#8a2f28",
    "border-radius:10px",
    "padding:10px 12px",
    "font:12px/1.5 ui-monospace,SFMono-Regular,Menlo,Consolas,monospace",
    "white-space:pre-wrap",
    "box-shadow:0 18px 50px -20px rgb(17 17 17 / .28)",
  ].join(";");
  host.textContent = `[${source}] ${detail}`;
  document.body.appendChild(host);
}

window.addEventListener("error", (event) => {
  reportFatal("window.error", `${event.message}\n${event.error?.stack ?? ""}`);
});

window.addEventListener("unhandledrejection", (event) => {
  const reason = event.reason as { stack?: string; message?: string } | undefined;
  reportFatal("unhandledrejection", reason?.stack ?? reason?.message ?? String(event.reason));
});

interface Props {
  children: ReactNode;
}

interface State {
  error: Error | null;
}

export class ErrorBoundary extends Component<Props, State> {
  state: State = { error: null };

  static getDerivedStateFromError(error: Error): State {
    return { error };
  }

  componentDidCatch(error: Error, info: ErrorInfo): void {
    reportFatal("react", `${error.message}\n${error.stack ?? ""}\n${info.componentStack ?? ""}`);
  }

  render(): ReactNode {
    return this.state.error ? null : this.props.children;
  }
}
