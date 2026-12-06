/**
 * EventSource 垫片：PiForge 的聊天流是 `new EventSource("/api/agent/:id/events")`。
 * WebView 里的相对 URL 打到 `tauri://localhost`，没有服务端，所以整条流必须换个通道：
 * Rust 侧把内核事件按 seq 广播成 Tauri 事件 `agent:event`，这里还原成标准的
 * EventSource 语义（onopen / onmessage / onerror / close / lastEventId）。
 */
import { listen } from "@tauri-apps/api/event";

interface Envelope {
  sessionId: string;
  seq: number;
  /** 内核帧的原始 JSON 字符串（Rust 侧只序列化一次，前端直接当 e.data 用）。 */
  event: string | Record<string, unknown>;
}

function sessionIdOf(url: string): string | null {
  const match = /\/api\/agent\/([^/?#]+)\/events/.exec(url);
  return match ? decodeURIComponent(match[1]) : null;
}

function lastEventIdOf(url: string): number {
  const match = /[?&]lastEventId=(\d+)/.exec(url);
  return match ? Number(match[1]) : 0;
}

/** 诊断用：桥接一共投递了多少条消息（WebView 里没有控制台，只能靠计数确认链路活着）。 */
export const sseStats = { delivered: 0, opened: 0 };

class BridgedEventSource extends EventTarget {
  static readonly CONNECTING = 0;
  static readonly OPEN = 1;
  static readonly CLOSED = 2;

  readonly url: string;
  readonly withCredentials = false;
  readyState = BridgedEventSource.CONNECTING;
  onopen: ((this: EventSource, event: Event) => unknown) | null = null;
  onmessage: ((this: EventSource, event: MessageEvent) => unknown) | null = null;
  onerror: ((this: EventSource, event: Event) => unknown) | null = null;

  private readonly sessionId: string | null;
  private lastSeq: number;
  private closed = false;
  private unlisten: (() => void) | null = null;

  constructor(url: string | URL) {
    super();
    this.url = String(url);
    this.sessionId = sessionIdOf(this.url);
    this.lastSeq = lastEventIdOf(this.url);
    void this.connect();
  }

  private async connect(): Promise<void> {
    // 配置热加载流：Rust 侧每秒看一眼 models.json / mcp.json / settings.json，
    // 变了就 emit config:changed，这里还原成一条 {type:"config_changed"} 消息。
    if (this.pathname() === "/api/config/events") {
      try {
        this.unlisten = await listen("config:changed", (payload) => {
          this.openOnce();
          const message = new MessageEvent("message", {
            data: JSON.stringify(payload.payload ?? { type: "config_changed" }),
            origin: "tauri://localhost",
          });
          sseStats.delivered += 1;
          this.dispatchEvent(message);
          this.onmessage?.call(this as unknown as EventSource, message);
        });
        queueMicrotask(() => this.openOnce());
      } catch (error) {
        console.warn("config:changed 订阅失败：", error);
        this.fail();
      }
      return;
    }
    // 受管进程面板：Rust 侧每秒看 .pi-tasks，变了就 emit processes:changed
    if (this.pathname() === "/api/processes/events") {
      try {
        this.unlisten = await listen("processes:changed", (payload) => {
          this.openOnce();
          const message = new MessageEvent("message", {
            data: JSON.stringify(payload.payload ?? { type: "processes", processes: [] }),
            origin: "tauri://localhost",
          });
          sseStats.delivered += 1;
          this.dispatchEvent(message);
          this.onmessage?.call(this as unknown as EventSource, message);
        });
        queueMicrotask(() => this.openOnce());
      } catch (error) {
        console.warn("processes:changed 订阅失败：", error);
        this.fail();
      }
      return;
    }
    if (this.sessionId === null) {
      // 不是 agent 事件流（文件监听 ?type=watch、subagents/fleet/fabric 等）。
      // 这些流在 RPiForge 里暂时没有数据源：给一个「连上但永远安静」的假流。
      // 报错会让 UI 进入重连退避循环——每几秒一次的无谓请求比没有功能更糟。
      queueMicrotask(() => {
        if (this.closed) return;
        this.readyState = BridgedEventSource.OPEN;
        sseStats.opened += 1;
        const open = new Event("open");
        this.dispatchEvent(open);
        this.onopen?.call(this as unknown as EventSource, open);
      });
      return;
    }
    try {
      this.unlisten = await listen<Envelope>("agent:event", (payload) => {
        const { sessionId, seq, event } = payload.payload;
        if (sessionId !== this.sessionId) return;
        if (seq > 0 && seq <= this.lastSeq) return;
        if (seq > 0) this.lastSeq = seq;

        if (this.readyState === BridgedEventSource.CONNECTING) {
          this.readyState = BridgedEventSource.OPEN;
          const open = new Event("open");
          this.dispatchEvent(open);
          this.onopen?.call(this as unknown as EventSource, open);
        }

        const message = new MessageEvent("message", {
          // 字符串直接透传：PiForge 的消费方本来就要 JSON.parse(e.data)，
          // 这里再 stringify 一次等于对每条流式帧多一次分配 + 一次解析。
          data: typeof event === "string" ? event : JSON.stringify(event),
          lastEventId: String(this.lastSeq),
          origin: "tauri://localhost",
        });
        sseStats.delivered += 1;
        this.dispatchEvent(message);
        this.onmessage?.call(this as unknown as EventSource, message);
      });
      // 内核事件是持久的广播；onopen 要在下一个微任务里发，避免构造函数内同步回调。
      queueMicrotask(() => {
        if (this.closed || this.readyState !== BridgedEventSource.CONNECTING) return;
        this.readyState = BridgedEventSource.OPEN;
        sseStats.opened += 1;
        const open = new Event("open");
        this.dispatchEvent(open);
        this.onopen?.call(this as unknown as EventSource, open);
      });
    } catch (error) {
      console.warn("EventSource 桥接失败：", error);
      this.fail();
    }
  }

  /** 从 url 里取 pathname（相对 URL 也能处理） */
  private pathname(): string {
    try {
      return new URL(this.url, "http://tauri.localhost").pathname;
    } catch {
      return "";
    }
  }

  /** open 事件只发一次（内核流与配置流共用） */
  private openOnce(): void {
    if (this.closed || this.readyState !== BridgedEventSource.CONNECTING) return;
    this.readyState = BridgedEventSource.OPEN;
    sseStats.opened += 1;
    const open = new Event("open");
    this.dispatchEvent(open);
    this.onopen?.call(this as unknown as EventSource, open);
  }

  private fail(): void {
    if (this.closed) return;
    this.readyState = BridgedEventSource.CLOSED;
    const event = new Event("error");
    this.dispatchEvent(event);
    this.onerror?.call(this as unknown as EventSource, event);
  }

  close(): void {
    this.closed = true;
    this.readyState = BridgedEventSource.CLOSED;
    this.unlisten?.();
    this.unlisten = null;
  }
}

export function installEventSourceBridge(): void {
  if (typeof window === "undefined") return;
  if (!("EventSource" in window)) return;
  (window as unknown as { EventSource: unknown }).EventSource = BridgedEventSource as unknown;
}
