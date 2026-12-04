/**
 * 「这条乐观气泡对应 pi 的哪条 user 消息」—— 回显对账队列。
 *
 * 界面先画一条 `你`（带 clientMessageId），pi 落盘后才回 `message_end(role: "user")`。
 * 两者必须合成一条，否则同一句话出现两次。
 *
 * 以前只有**文本**这一个凭据，而且客户端那条队列会被会话重载/切换清空（新会话首发的
 * 必经路径），于是回显一到就被当成新消息追加。现在两条腿走路：
 *   1. Host 在 prompt/steer 时记住 clientMessageId，回显事件里原样带回（主凭据，
 *      与文本规范化、重载时机都无关）；
 *   2. 文本匹配只在 id 丢了时兜底（老 Host / 已被 TTL 清理）。
 *
 * 队列带 TTL：被 backstop 拒收或用户中途 abort 的发送永远不会有回显，不清就会
 * 拿过期 id 去对账后来的同文本消息。
 */
import { normalizeUserTextForMatch } from "./image-dimension-note.ts";

export interface PendingUserEcho {
  id: string;
  message: string;
  sentAt: number;
}

/** 一条 prompt/steer 从发出到回显最多等这么久（队列/长回合都要算进去）。 */
export const PENDING_USER_ECHO_TTL_MS = 10 * 60_000;

/** 用户消息的纯文本部分（图片块没有文本，pi 的坐标说明在 text 块里）。 */
export function userContentText(content: unknown): string {
  if (typeof content === "string") return content;
  if (!Array.isArray(content)) return "";
  return content
    .filter(
      (block): block is { type: "text"; text: string } =>
        !!block &&
        typeof block === "object" &&
        (block as { type?: unknown }).type === "text" &&
        typeof (block as { text?: unknown }).text === "string"
    )
    .map((block) => block.text)
    .join("\n");
}

/** 丢掉过期条目（没有回显的发送不会永远占位）。 */
export function prunePendingUserEchoes<T extends PendingUserEcho>(
  queue: readonly T[],
  now: number = Date.now(),
  ttlMs: number = PENDING_USER_ECHO_TTL_MS
): T[] {
  return queue.filter((item) => now - item.sentAt < ttlMs);
}

/** 记一条待对账的发送（同 id 重复登记视为同一条）。 */
export function addPendingUserEcho(
  queue: readonly PendingUserEcho[],
  item: { id: string; message: string },
  now: number = Date.now()
): PendingUserEcho[] {
  const next = prunePendingUserEchoes(queue, now).filter((entry) => entry.id !== item.id);
  next.push({ id: item.id, message: item.message, sentAt: now });
  return next;
}

/**
 * 找这条回显对应的待对账条目：**id 优先**，文本兜底（先把图片坐标说明抹掉再比）。
 * 返回 index = -1 表示这条回显不属于任何乐观气泡。
 */
export function matchPendingUserEcho(
  queue: readonly PendingUserEcho[],
  input: { id?: string | null; text?: string | null }
): { id: string | null; index: number } {
  if (input.id) {
    const index = queue.findIndex((entry) => entry.id === input.id);
    if (index !== -1) return { id: queue[index].id, index };
  }
  const text = normalizeUserTextForMatch(input.text ?? "");
  if (!text) return { id: null, index: -1 };
  const index = queue.findIndex(
    (entry) => normalizeUserTextForMatch(entry.message) === text
  );
  return index === -1 ? { id: null, index: -1 } : { id: queue[index].id, index };
}
