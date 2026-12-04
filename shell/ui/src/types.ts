/** 与 src-tauri/src/commands.rs、core-rpc、session-store 逐字对应。 */

export interface CoreStatus {
  binary: string;
  pi_baseline: string;
  session_count: number;
}

export interface SessionInfo {
  session_id: string;
  cwd: string;
  session_dir: string;
  pi_baseline: string;
  supported_commands: string[];
  supported_events: string[];
}

export interface SessionMeta {
  session_id: string;
  cwd: string;
  session_dir: string;
  kernel_session_file: string | null;
  pi_baseline: string;
  created_at: number;
  last_seq: number;
}

export interface ToolCall {
  id: string | null;
  name: string;
  arguments: unknown;
}

export type Turn =
  | { kind: "user"; text: string; seq: number }
  | {
      kind: "assistant";
      text: string;
      tool_calls: ToolCall[];
      stop_reason: string | null;
      model: string | null;
      seq: number;
    }
  | { kind: "tool"; name: string | null; call_id: string | null; text: string; is_error: boolean; seq: number }
  | { kind: "run_end"; outcome: string; final_text: string | null; error: string | null; seq: number };

export interface Transcript {
  turns: Turn[];
  last_seq: number;
}

export interface Envelope {
  sessionId: string;
  event: Record<string, unknown>;
}

/** 事件里的文本增量：上游放在 assistantMessageEvent，也在帧顶层重复一份。 */
export function textDelta(event: Record<string, unknown>): string | null {
  const inner = event.assistantMessageEvent as Record<string, unknown> | undefined;
  if (inner?.type === "text_delta" && typeof inner.delta === "string") return inner.delta;
  if (event.eventType === "text_delta" && typeof event.delta === "string") return event.delta;
  return null;
}

interface RawPart {
  type?: string;
  text?: string;
  id?: string;
  name?: string;
  arguments?: unknown;
}

/**
 * 把内核事件折成界面轮次 —— 与 Rust 侧 session-store 的折叠规则逐条对应，
 * 只是这里用内存版：`message_end` 是真相，增量只用于在线显示。
 */
export function eventToTurn(event: Record<string, unknown>): Turn | null {
  const type = event.type;
  if (type === "message_end") {
    const message = (event.message ?? {}) as Record<string, unknown>;
    const role = typeof message.role === "string" ? message.role : "";
    const parts = Array.isArray(message.content) ? (message.content as RawPart[]) : [];
    if (role === "assistant") {
      const text = parts
        .filter((part) => part.type === "text")
        .map((part) => part.text ?? "")
        .join("");
      const toolCalls: ToolCall[] = parts
        .filter((part) => part.type === "toolCall")
        .map((part) => ({ id: part.id ?? null, name: part.name ?? "unknown", arguments: part.arguments ?? null }));
      return {
        kind: "assistant",
        text,
        tool_calls: toolCalls,
        stop_reason: (message.stopReason as string) ?? null,
        model: (message.model as string) ?? (message.modelId as string) ?? null,
        seq: 0,
      };
    }
    if (role === "toolResult") {
      const text = parts
        .filter((part) => part.type === "text")
        .map((part) => part.text ?? "")
        .join("");
      return {
        kind: "tool",
        name: (message.toolName as string) ?? null,
        call_id: (message.toolCallId as string) ?? null,
        text,
        is_error: message.isError === true,
        seq: 0,
      };
    }
    return null;
  }
  if (type === "agent_settled") {
    return {
      kind: "run_end",
      outcome: (event.outcome as string) ?? "unknown",
      final_text: (event.finalText as string) ?? null,
      error: event.error ? JSON.stringify(event.error) : null,
      seq: 0,
    };
  }
  return null;
}
