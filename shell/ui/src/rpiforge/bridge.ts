/**
 * 三座桥，让 PiForge 的 UI 源码一行不改地跑在 Tauri 里。
 *
 * 1. `window.electronAPI`：PiForge 的渲染进程通过 preload 暴露这组方法访问主进程。
 *    这里不是「一层函数」，而是**递归 Proxy**：`api.piCore.onProgress(cb)` 这类
 *    嵌套命名空间也要能取到方法（踩过：只做一层时 `api.piCore.onProgress` 是 undefined，
 *    设置面板的版本选择器直接抛 TypeError 把整个弹窗清空）。
 *    方法名用点号拼接传给 Rust 的 `electron_call`。
 * 2. `window.fetch`：UI 的 133 个调用全是相对路径 `/api/...`，转发给 `api_request`。
 * 3. `EventSource`：聊天流换成订阅 Tauri 事件 `agent:event`（见 event-source.ts）。
 */
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { installEventSourceBridge } from "./event-source";

interface ApiResponse {
  status: number;
  body: unknown;
  headers?: Record<string, string>;
}

/** 这些属性名不能被当成「继续往下走的命名空间」，否则字符串化/序列化会坏掉。 */
const RESERVED = new Set([
  "then",
  "toJSON",
  "toString",
  "valueOf",
  "constructor",
  "prototype",
  "inspect",
  "nodeType",
]);

/** 订阅类方法：必须同步返回退订函数（effect cleanup 会直接调它）。 */
function isSubscription(method: string): boolean {
  const last = method.split(".").pop() ?? method;
  return /^on[A-Z]/.test(last) || /^subscribe/.test(last) || /^unsubscribe/.test(last) || last === "watch";
}

/**
 * 造一个「既是函数、又能继续取属性」的节点。
 * path 累积成方法名：["piCore", "onProgress"] → "piCore.onProgress"。
 */
function makeElectronNode(path: string[]): unknown {
  const call = (...args: unknown[]): unknown => {
    const method = path.join(".");
    if (isSubscription(method)) {
      void invoke("electron_call", { method, args }).catch((error) => {
        console.warn(`electronAPI.${method} 订阅未实现：`, error);
      });
      return () => {};
    }
    return invoke("electron_call", { method, args });
  };

  return new Proxy(call, {
    get(_target, property) {
      if (typeof property === "symbol") return undefined;
      const name = String(property);
      if (RESERVED.has(name)) return undefined;
      return makeElectronNode([...path, name]);
    },
    apply(_target, _thisArg, args: unknown[]) {
      return call(...args);
    },
  });
}

export function installElectronBridge(): void {
  if (typeof window === "undefined") return;
  const target = window as unknown as { electronAPI?: unknown };
  target.electronAPI = makeElectronNode([]);
}

/** 三座桥一起装：electronAPI、fetch、EventSource。入口只调这一个。 */
export function installBridges(): void {
  installElectronBridge();
  installFetchBridge();
  installEventSourceBridge();
  // 开发/自动化：Rust 侧可以请界面把设置面板打开（WebView2 不暴露 DOM ref，点不到按钮）。
  void listen("dev:open-settings", () => {
    window.dispatchEvent(new Event("piforge:open-settings"));
  });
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
