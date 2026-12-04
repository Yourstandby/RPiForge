/**
 * Event topics pushed by the Agent Host.
 *
 * The host multiplexes every subscription over the same pipe connection.
 * Events are ordered per subscription by a monotonically increasing `seq`.
 */
import type { ManagedProcessView } from "./domains/processes.ts";
import type { TerminalBlock } from "./domains/terminal.ts";
import type { SubagentSnapshot } from "./domains/subagents.ts";
import type { HerdrAgentView } from "./domains/herdr.ts";

/** Topics that a client can subscribe to for the whole host lifetime. */
export type GlobalTopic = "processes" | "terminal" | "subagents" | "fleet" | "fabric";

/** Wire topic emitted for each global subscription topic. */
export const GLOBAL_TOPIC_EVENT = {
  processes: "processes.changed",
  terminal: "terminal.changed",
  subagents: "subagents.changed",
  fleet: "fleet.changed",
  fabric: "fabric.changed",
} as const;

export interface HostEventPayloads {
  "host.shuttingDown": {
    reason: string;
    /** Unix epoch ms after which the host process is gone. */
    deadline: number;
  };
  "processes.changed": {
    processes: ManagedProcessView[];
  };
  "terminal.changed": {
    blocks: TerminalBlock[];
  };
  "subagents.changed": SubagentSnapshot;
  /** 常驻舰队（herdr）实时状态：面板靠它做同步，不再轮询。 */
  "fleet.changed": {
    agents: HerdrAgentView[];
  };
  /**
   * 跨机任务台账变了（派出 / 接收 / 进度 / 终态 / 中断）。
   * 只带一个时间戳：面板收到就去拉一次快照，视图模型仍然只在服务端算一次。
   */
  "fabric.changed": {
    at: number;
  };
  "agent.event": {
    sessionId: string;
    event: Record<string, unknown>;
  };
  "agent.lagged": {
    sessionId: string;
    fromSeq: number;
    reason: "slow_subscriber" | "buffer_overflow";
  };
}

export type HostEventTopic = keyof HostEventPayloads;

/**
 * Maps a subscription topic to the payload its listeners receive, so route
 * adapters never have to repeat the topic-to-event mapping.
 */
export type GlobalEventPayloads = {
  [K in GlobalTopic]: HostEventPayloads[(typeof GLOBAL_TOPIC_EVENT)[K]];
};
