/**
 * Agent 事件订阅体检（纯函数）。
 *
 * 故障形态（用户视角）：消息发出去后界面一直「PiForge 正在思考… / 等待首个
 * token…」，但 Ctrl+R 一刷新就看见 host 其实一直在跑。也就是说 host 有事件、
 * 磁盘上有 transcript，唯独这条 SSE 连接一个增量都没拿到。
 *
 * 根因是一类"订阅以为还在、其实已经没了"的错位：
 *
 *  1. host 侧 `writeFrame` 失败会把订阅从 stream 上摘掉，但客户端仍然握着
 *     那个 `hostSubscriptionId`，`ensureAgentSubscription` 见它非空就早退，
 *     于是永远不重建订阅 —— 定向永久静默，刷新页面也不管用（client 是单例）。
 *  2. host 的 `lastDeliveredSeq` 是"投给任意订阅就算送达"，一旦被死 socket
 *     推进到虚高位置，新订阅从它 +1 续发，中间那段就被永久跳过。
 *
 * 两种都表现为同一件事：host 的流序号已经跑到 listenerSeq 前面去了，而浏览器
 * 手里的最后一条没动。这里的判定只依赖这三个数字，所以能在 keepAlive 心跳上
 * 顺带完成，不需要额外的探测协议。
 */

/**
 * 同一个会话两次重建之间的最小间隔。
 *
 * 重建本身是安全的（显式 fromSeq 续发，不丢事件），但 SSE 正常流式时
 * keepAlive 可能刚好落在"host 产生事件"和"字节到达浏览器"之间的几毫秒里，
 * 没有冷却会让这种情况反复重建订阅。15s 足够长，又不至于让用户多等一轮心跳。
 */
export const AGENT_RESYNC_COOLDOWN_MS = 15_000;

export interface AgentResumePlan {
  /** 重建订阅时应该从哪一条开始（含）。 */
  fromSeq: number;
  /**
   * - `behind`：host 还在产出，但本地一条都没跟上（订阅已死）。
   * - `watermark`：host 认为已经送达过，本地却没收着（水位虚高 / 死 socket）。
   */
  reason: "behind" | "watermark";
}

/**
 * 判断是否需要用显式 `fromSeq` 重建订阅。
 *
 * 返回 null 表示"健康或无法判断"——尤其是 host 明确说流里还没有任何事件
 * （`streamSeq <= 0`）时绝不重建：那时候"没收到"是正常的开局。
 */
export function evaluateAgentResume(input: {
  /** host 侧流已产生的事件总数（最后一条的序号）。 */
  hostStreamSeq?: number;
  /** host 认为已经交给某个订阅的最后一条序号。 */
  hostDeliveredSeq?: number;
  /** 浏览器/本进程真的收到过的最后一条序号。 */
  listenerSeq: number;
  /** 上一次重建的时刻（0/undefined 表示还没重建过）。 */
  lastResyncAt?: number;
  now: number;
  cooldownMs?: number;
}): AgentResumePlan | null {
  const cooldownMs = input.cooldownMs ?? AGENT_RESYNC_COOLDOWN_MS;
  const lastResyncAt = input.lastResyncAt ?? 0;
  if (lastResyncAt > 0 && input.now - lastResyncAt < cooldownMs) return null;

  const streamSeq = input.hostStreamSeq;
  if (typeof streamSeq !== "number" || !Number.isFinite(streamSeq) || streamSeq <= 0) {
    return null;
  }
  if (streamSeq <= input.listenerSeq) return null;

  const delivered = input.hostDeliveredSeq ?? 0;
  return {
    fromSeq: Math.max(1, input.listenerSeq + 1),
    reason: delivered > input.listenerSeq ? "watermark" : "behind",
  };
}
