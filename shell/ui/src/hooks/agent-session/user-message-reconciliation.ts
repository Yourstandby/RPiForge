import type { AgentMessage, UserMessage } from "../../lib/types.ts";
import { normalizeUserTextForMatch } from "../../lib/image-dimension-note.ts";
import { userContentText } from "../../lib/pending-user-echo.ts";

/**
 * 落盘回显与界面上那条气泡的时间差容忍度。
 *
 * 只用来判「这两条是不是同一次发送」：会话重载会把客户端 id 洗掉，但时间戳
 * （客户端发时刻 / pi 落盘时刻）都还在，同一次发送必然落在这个窗口里。
 */
export const USER_ECHO_MATCH_WINDOW_MS = 5 * 60_000;

export interface CanonicalUserPlan {
  messages: AgentMessage[];
  /** 真正追加了一条新气泡（entryIds 需要补一个槽）。 */
  appended: boolean;
  /** 命中界面上已有的气泡并**原地替换**，不会多出第二条「你」。 */
  replaced: boolean;
}

/**
 * 把 pi 的权威 user 消息并进界面上的消息流。三种结局：
 *   1. id 对上（Host 带回 clientMessageId）→ 原地替换；
 *   2. 文本 + 时间对得上（重载把 id 洗掉了）→ 原地替换；
 *   3. 都不对上 → 追加。
 *
 * 第 2 条是「严格不准出现两条一样的你」的兜底：只要界面上最后那条用户消息
 * 和这条回显是同一句话、时间又挨着，就认定是同一次发送，替换而不是追加。
 */
export function planCanonicalUserMessage(
  messages: readonly AgentMessage[],
  canonical: UserMessage,
  clientMessageId?: string | null,
  options: { now?: number; windowMs?: number } = {}
): CanonicalUserPlan {
  if (clientMessageId) {
    const byId = messages.findIndex(
      (message) => message.role === "user" && message.clientMessageId === clientMessageId
    );
    if (byId !== -1) return replaceAt(messages, byId, canonical);
  }
  const byText = findEchoTarget(
    messages,
    canonical,
    options.windowMs ?? USER_ECHO_MATCH_WINDOW_MS
  );
  if (byText !== -1) return replaceAt(messages, byText, canonical);
  return { messages: [...messages, canonical], appended: true, replaced: false };
}

function replaceAt(
  messages: readonly AgentMessage[],
  index: number,
  canonical: UserMessage
): CanonicalUserPlan {
  const previous = messages[index];
  const timestamp =
    (previous as UserMessage).timestamp ?? canonical.timestamp;
  const next = [...messages];
  // 只在时间戳缺失时才补回显的：乐观气泡的发送时刻更接近用户的真实动作。
  next[index] = { ...canonical, timestamp } as AgentMessage;
  return { messages: next, appended: false, replaced: true };
}

/**
 * 从尾部往回找「这次回显对应的那条气泡」。中间只允许夹 custom（技能提示之类的
 * 非对话消息）；一旦撞上 assistant / toolResult 或另一条不同的 user，说明是历史
 * 里更早的一轮，绝不能吞。
 */
function findEchoTarget(
  messages: readonly AgentMessage[],
  canonical: UserMessage,
  windowMs: number
): number {
  const text = normalizeUserTextForMatch(userContentText(canonical.content));
  if (!text) return -1;
  for (let index = messages.length - 1; index >= 0; index -= 1) {
    const message = messages[index];
    if (message.role === "custom") continue;
    if (message.role !== "user") return -1;
    const sameText =
      normalizeUserTextForMatch(userContentText(message.content)) === text;
    if (!sameText) return -1;
    const previousTs = (message as UserMessage).timestamp;
    const canonicalTs = canonical.timestamp;
    if (
      typeof previousTs === "number" &&
      typeof canonicalTs === "number" &&
      Math.abs(canonicalTs - previousTs) > windowMs
    ) {
      return -1;
    }
    return index;
  }
  return -1;
}

/** 只按 id 对账（不做文本兜底）：给「这次回显一定属于某个乐观气泡」的调用点用。 */
export function reconcilePendingUserMessage(
  messages: AgentMessage[],
  canonical: UserMessage,
  clientMessageId: string
): { reconciled: boolean; messages: AgentMessage[] } {
  const index = messages.findIndex(
    (message) => message.role === "user" && message.clientMessageId === clientMessageId
  );
  if (index === -1) return { reconciled: false, messages };
  const pending = messages[index] as UserMessage;
  const reconciled = [...messages];
  reconciled[index] = { ...canonical, timestamp: pending.timestamp };
  return { reconciled: true, messages: reconciled };
}

/** 兼容旧调用点：id → 文本+时间兜底，任何情况下都不会多出第二条相同气泡。 */
export function reconcileOrAppendPendingUserMessage(
  messages: AgentMessage[],
  canonical: UserMessage,
  clientMessageId?: string | null
): AgentMessage[] {
  return planCanonicalUserMessage(messages, canonical, clientMessageId).messages;
}
