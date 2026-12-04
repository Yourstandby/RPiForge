import type { AgentMessage } from "@/lib/types";
import type { NeedsTrustPayload } from "@/lib/trust-types";

/**
 * Events pushed from server to client via SSE. Each variant is discriminated
 * by `type`, so `switch (event.type)` narrows automatically — no `as` casts
 * needed at call sites.
 *
 * Note: the server-side `AgentEvent` in `agent-host/rpc-manager.ts` is intentionally
 * a separate, broader type — the server only forwards pi's events without
 * narrowing, and the two runtimes should not share a type.
 */
export type ExtensionUiRequestEvent = {
  type: "extension_ui_request";
  id: string;
  method: "confirm" | "select" | "input" | "editor";
  title: string;
  message?: string;
  options?: string[];
  placeholder?: string;
  prefill?: string;
  timeout?: number;
};

export type ExtensionUiNotifyEvent = {
  type: "extension_ui_notify";
  message: string;
  notifyType?: "info" | "warning" | "error";
};

export type AgentEvent =
  | { type: "connected"; sessionId: string }
  | { type: "agent_start" }
  | { type: "agent_end" }
  | { type: "agent_settled" }
  | { type: "agent_error"; errorMessage: string }
  | { type: "message_start"; message: Partial<AgentMessage> }
  | { type: "message_update"; message: Partial<AgentMessage> }
  | { type: "message_end"; message: AgentMessage }
  | {
      type: "tool_execution_start";
      toolCallId: string;
      toolName: string;
      parentToolCallId?: string;
      args?: unknown;
    }
  | {
      /** 执行中的增量输出（bash 边跑边吐日志）：用于工具卡实时渲染。 */
      type: "tool_execution_update";
      toolCallId: string;
      toolName: string;
      args?: unknown;
      partialResult?: unknown;
    }
  | {
      type: "tool_execution_end";
      toolCallId: string;
      toolName?: string;
      parentToolCallId?: string;
      isError?: boolean;
      durationMs?: number;
      result?: unknown;
    }
  | { type: "auto_retry_start"; attempt: number; maxAttempts: number; errorMessage?: string }
  | { type: "auto_retry_end" }
  | { type: "auto_compaction_start" }
  | { type: "compaction_start" }
  | {
      type: "auto_compaction_end";
      errorMessage?: string;
      aborted?: boolean;
      reason?: CompactionTriggerReason;
      result?: CompactionResultView;
    }
  | {
      type: "compaction_end";
      errorMessage?: string;
      aborted?: boolean;
      reason?: CompactionTriggerReason;
      result?: CompactionResultView;
    }
  | { type: "queue_update"; steering: readonly string[]; followUp: readonly string[] }
  | { type: "session_info_changed"; name?: string }
  | {
      type: "follow_up_queue_update";
      revision: number;
      items: Array<{ id: string; message: string; attachmentCount: number; createdAt: number }>;
    }
  | ExtensionUiRequestEvent
  | ExtensionUiNotifyEvent;

export type ConnectionStatus = "disconnected" | "connecting" | "connected" | "failed";

export type CompactionTriggerReason = "manual" | "threshold" | "overflow";

/**
 * pi 在 `compaction_end.result` 里给出的两个数字（Host 原样转发）。
 * 只取「压前 / 压后估算」用于提示，其它字段不参与前端逻辑。
 */
export interface CompactionResultView {
  tokensBefore?: number;
  estimatedTokensAfter?: number;
}
/**
 * 快速重连阶段的上限。超过之后不再"放弃"，而是把状态标成 failed 并继续以 30s
 * 上限重连 —— 放弃重连等于把"流断了"变成"永远静默"：界面停在「正在思考…」，
 * 用户只能靠点停止触发 agent_end→reloadSession 才看见已经产出的内容。
 */
const MAX_FAST_RECONNECT_ATTEMPTS = 5;
const MAX_RECONNECT_DELAY_MS = 30_000;

export class AgentEventsManager {
  private eventSource: EventSource | null = null;
  private reconnectTimer: ReturnType<typeof setTimeout> | null = null;
  private agentRunning = false;
  private handleAgentEvent: ((event: AgentEvent) => void) | null = null;
  private statusChangeHandler:
    | ((status: ConnectionStatus, reconnectAttempts: number) => void)
    | null = null;
  /**
   * 断流时发现是 trust 闸门挡住（409）→ 把 payload 交给 UI 弹信任卡片。
   * EventSource 拿不到 409 的响应体，所以只能靠一次额外的探针请求判断。
   */
  private needsTrustHandler: ((payload: NeedsTrustPayload) => void) | null = null;
  private sid: string | null = null;
  private reconnectDelay: number;
  private reconnectAttempts = 0;
  private status: ConnectionStatus = "disconnected";
  /** 最近一次真正收到事件的时间戳；heartbeat 注释帧不更新它。 */
  private lastEventAt = 0;
  /**
   * 最近一次**真正投递到界面**的增量时间戳。
   *
   * 与 lastEventAt 的区别：connect()/retryNow() 会把 lastEventAt 手动重置成"现在"
   * （免得刚重连就弹卡死提示），于是它无法分辨"连上了但一个字节都没来"。卡死自愈
   * 必须靠这个只由 onmessage 更新的时间戳。
   */
  private lastRealEventAt = 0;
  /**
   * 已经收到的最后一个事件序号（SSE 的 id:）。
   *
   * 重连时把它带给服务端，host 就从「浏览器真正拿到的那一条」之后续发。
   * 不带的话 host 会从「它自己最后投递的序号」续发——两者在断流瞬间并不相等，
   * 中间那几条会永久消失（界面少一段内容，刷新一下才又出现）。
   */
  private lastSeq = 0;
  /** lastSeq 属于哪个会话；换会话必须清零，序号是按会话递增的。 */
  private lastSeqSid: string | null = null;

  constructor(reconnectDelay = 1000) {
    this.reconnectDelay = reconnectDelay;
  }

  private setStatus(newStatus: ConnectionStatus) {
    this.status = newStatus;
    this.statusChangeHandler?.(newStatus, this.reconnectAttempts);
  }

  setStatusChangeHandler(
    handler: ((status: ConnectionStatus, reconnectAttempts: number) => void) | null
  ) {
    this.statusChangeHandler = handler;
  }

  setNeedsTrustHandler(handler: ((payload: NeedsTrustPayload) => void) | null) {
    this.needsTrustHandler = handler;
  }

  /**
   * 探一次 trust 闸门（`?probe=trust` 不会启会话）。
   *
   * 为什么不直接用 EventSource 的响应：SSE 走的是 EventSource，409 只会变成
   * onerror，body 永远读不到 —— 界面就停在「断流重连」，用户既看不到框也无从信任。
   */
  private probeTrust() {
    const sid = this.sid;
    if (!sid || !this.needsTrustHandler) return;
    void fetch(`/api/agent/${encodeURIComponent(sid)}/events?probe=trust`)
      .then(async (res) => {
        if (res.status !== 409) return;
        const payload = (await res.json()) as NeedsTrustPayload;
        if (payload?.needsTrust && payload.cwd) this.needsTrustHandler?.(payload);
      })
      .catch(() => {
        // 探针失败不影响重连：下一轮 onerror 会再探。
      });
  }

  /** 最近一次收到真实增量事件的时间戳（用于"连上了但一个字节都没来"的卡死判定）。 */
  getLastEventAt() {
    return this.lastEventAt;
  }

  /** 最近一次真实增量到达的时间（未被 connect 的重连簿记污染）。 */
  getLastRealEventAt() {
    return this.lastRealEventAt;
  }

  /**
   * 立刻重连并清零退避计数。断流提示上的「立即重连」按钮、以及 agentRunning
   * 期间的外部看护都会调它。重连后 host 会从自己最后投递的序号续发，不丢增量。
   */
  retryNow() {
    if (!this.sid) return;
    if (this.reconnectTimer) {
      clearTimeout(this.reconnectTimer);
      this.reconnectTimer = null;
    }
    this.lastEventAt = Date.now();
    this.connect(this.sid, true, this.agentRunning);
  }

  getStatus(): ConnectionStatus {
    return this.status;
  }

  getReconnectAttempts(): number {
    return this.reconnectAttempts;
  }

  setAgentRunning(running: boolean) {
    this.agentRunning = running;
    if (!running) {
      this.disconnect();
      // 本轮结束：退避计数属于「上一轮的断流」，带进下一轮会让新一轮刚发出的
      // 那次 connect 之前的间隙（status 还停在 disconnected）被判成「正在重连」，
      // 于是每次发消息都闪一下断流提示。
      this.reconnectAttempts = 0;
      this.setStatus("disconnected");
    }
  }

  getAgentRunning() {
    return this.agentRunning;
  }

  setEventHandler(handler: (event: AgentEvent) => void) {
    this.handleAgentEvent = handler;
  }

  getEventSource() {
    return this.eventSource;
  }

  connect(sid: string, resetAttempts = true, expectRunning?: boolean) {
    this.sid = sid;
    if (resetAttempts) {
      this.reconnectAttempts = 0;
    }
    // Callers (use-agent-events.connectEvents) may fire connect() before the
    // React [agentRunning] effect has propagated setAgentRunning(true). Pass
    // expectRunning to express intent synchronously so an early onerror takes
    // the reconnect path instead of silently disconnecting (which left the UI
    // stuck on "Waiting for model…").
    if (expectRunning !== undefined) this.agentRunning = expectRunning;
    this.disconnect();
    this.setStatus("connecting");
    this.lastEventAt = Date.now();

    if (this.lastSeqSid !== sid) {
      this.lastSeq = 0;
      this.lastSeqSid = sid;
    }
    const base = `/api/agent/${encodeURIComponent(sid)}/events`;
    const es = new EventSource(
      this.lastSeq > 0 ? `${base}?lastEventId=${this.lastSeq}` : base
    );
    this.eventSource = es;

    es.onopen = () => {
      if (this.eventSource === es) {
        this.reconnectAttempts = 0;
        this.setStatus("connected");
      }
    };

    es.onmessage = (e) => {
      try {
        const event = JSON.parse(e.data) as AgentEvent;
        this.lastEventAt = Date.now();
        this.lastRealEventAt = Date.now();
        const seq = Number(e.lastEventId);
        if (Number.isFinite(seq) && seq > 0) this.lastSeq = seq;
        // 开发期流式诊断：确认 SSE 是"一小块一小块"到达的。
        // F12 → Network → EventStream 应能与这里的日志一一对应。
        if (process.env.NODE_ENV !== "production" && event.type === "message_update") {
          const content = (event.message as { content?: unknown } | undefined)?.content;
          const text = Array.isArray(content)
            ? content
                .map((block) => (block as { text?: string })?.text ?? "")
                .join("")
            : "";
          console.debug("[sse] message_update", {
            at: Math.round(performance.now()),
            chars: text.length,
            tail: text.slice(-24),
          });
        }
        this.handleAgentEvent?.(event);
      } catch (err) {
        console.error("Failed to parse agent event", { data: e.data, error: err });
      }
    };

    es.onerror = () => {
      if (this.eventSource !== es) return;
      if (!this.agentRunning) {
        this.disconnect();
        this.setStatus("disconnected");
        return;
      }

      this.disconnect();
      this.reconnectAttempts++;
      // 断流最常见的原因之一就是 trust 闸门 409：探一次，是它就把信任卡片弹出来。
      this.probeTrust();
      // 超过快速阶段后状态标 failed（UI 会提示可点「立即重连」），但后台继续重连。
      this.setStatus(
        this.reconnectAttempts > MAX_FAST_RECONNECT_ATTEMPTS ? "failed" : "connecting"
      );
      // Exponential backoff: 1s, 2s, 4s, 8s, 16s, 之后固定 30s。
      const delay = Math.min(
        MAX_RECONNECT_DELAY_MS,
        this.reconnectDelay * Math.pow(2, this.reconnectAttempts - 1)
      );
      this.reconnectTimer = setTimeout(() => {
        this.reconnectTimer = null;
        if (this.agentRunning && this.sid) {
          this.connect(this.sid, false);
        }
      }, delay);
    };
  }

  disconnect() {
    if (this.reconnectTimer) {
      clearTimeout(this.reconnectTimer);
      this.reconnectTimer = null;
    }
    if (this.eventSource) {
      this.eventSource.close();
      this.eventSource = null;
    }
  }

  cleanup() {
    this.needsTrustHandler = null;
    this.disconnect();
    this.sid = null;
    this.lastSeq = 0;
    this.lastSeqSid = null;
    this.handleAgentEvent = null;
    this.lastRealEventAt = 0;
    this.setStatus("disconnected");
  }}
