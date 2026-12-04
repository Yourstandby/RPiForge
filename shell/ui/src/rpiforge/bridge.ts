/**
 * 两座桥，让 PiForge 的 UI 源码一行不改地跑在 Tauri 里。
 *
 * 1. `window.electronAPI`：PiForge 的渲染进程通过 preload 暴露的这组方法访问主进程。
 *    这里用一个 Proxy 把任意方法名转发给 Rust 的 `electron_call` 命令；Rust 侧没实现的
 *    方法会返回明确的错误（"未接"），而不是假装成功。
 * 2. `window.fetch`：UI 的 133 个调用全是相对路径 `/api/...`。转发给 Rust 的
 *    `api_request`，按 (method, path, body) 分派，返回合成 Response。
 *
 * 这样 78 条 HTTP 路由可以在 Rust 里一条条点亮，UI 侧零改动。
 */
import { invoke } from "@tauri-apps/api/core";
import { installEventSourceBridge } from "./event-source";

interface ApiResponse {
  status: number;
  body: unknown;
  headers?: Record<string, string>;
}

export function installElectronBridge(): void {
  if (typeof window === "undefined") return;
  const target = window as unknown as { electronAPI?: unknown };
  target.electronAPI = new Proxy(
    {},
    {
      get(_target, property) {
        if (typeof property === "symbol") return undefined;
        if (property === "then" || property === "toJSON") return undefined;
        const name = String(property);

        // 订阅类方法（onHostState / onBrowserState / …）PiForge 期望**同步**返回退订函数：
        // 直接返回 invoke 的 Promise 会让 `unsubscribe?.()` 抛 "is not a function"，
        // 而那句话发生在 effect cleanup 里，整棵 React 树会被错误边界清空（白屏）。
        if (/^on[A-Z]/.test(name) || /^subscribe/.test(name)) {
          return (_callback?: unknown) => {
            void invoke("electron_call", { method: name, args: [] }).catch((error) => {
              console.warn(`electronAPI.${name} 订阅未实现：`, error);
            });
            return () => {};
          };
        }

        return (...args: unknown[]) => invoke("electron_call", { method: name, args });
      },
    },
  );
}

/** 三座桥一起装：electronAPI、fetch、EventSource。入口只调这一个。 */
export function installBridges(): void {
  installElectronBridge();
  installFetchBridge();
  installEventSourceBridge();
}

export function installFetchBridge(): void {
  if (typeof window === "undefined") return;
  const original = window.fetch.bind(window);

  window.fetch = async (input: RequestInfo | URL, init?: RequestInit): Promise<Response> => {
    const url =
      typeof input === "string"
        ? input
        : input instanceof URL
          ? input.toString()
          : input.url;

    // 只接管本机 API；外部 URL 保持原样。
    if (!url.startsWith("/api/") && !url.startsWith("api/")) {
      return original(input as RequestInfo, init);
    }

    const method = (init?.method ?? (typeof input === "object" && "method" in input ? input.method : "GET") ?? "GET").toUpperCase();
    const body = typeof init?.body === "string" ? init.body : null;

    try {
      const result = await invoke<ApiResponse>("api_request", { method, path: url, body });
      const payload =
        result.body === null || result.body === undefined ? null : JSON.stringify(result.body);
      return new Response(payload, {
        status: result.status,
        headers: { "content-type": "application/json", ...(result.headers ?? {}) },
      });
    } catch (error) {
      // 桥本身失败（命令不存在、序列化失败）：给一个可读的 503，而不是让 UI 静默挂住。
      return new Response(JSON.stringify({ error: String(error), bridged: true }), {
        status: 503,
        headers: { "content-type": "application/json" },
      });
    }
  };
}
