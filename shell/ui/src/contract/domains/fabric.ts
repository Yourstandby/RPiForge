/**
 * Fabric：多台已安装 PiForge 的机器互相配对、派活、取产物的线上契约。
 *
 * 传输不新开协议——复用 Agent Host 的 NDJSON 字节流（见 contract/protocol.ts），
 * 只在这里定义帧类型、授权档位、错误码和 deadline 分档，作为全仓唯一真源。
 */

/** 共享上下文名最大长度（落在发现包与 arena 名里）。 */
export const FABRIC_CTX_MAX_CHARS = 64;
/** 默认 TCP 端口（同一份配置两台机器都用它，由 is_hub 决定谁是监听方）。 */
export const FABRIC_DEFAULT_PORT = 7788;

/** hello 里声明的能力；两端取交集决定可用方法（主版本相等即可连）。 */
export const FABRIC_FEATURES = [
  "fabric.pair.v1",
  "fabric.task.v1",
  "fabric.artifact.v1",
  /**
   * 续跑：同一个远端会话可以接第二次 prompt（跨平台复杂任务全靠它）。
   *
   * 单独一个能力位而不是塞进 task.v1：老对端收到 task.followup 会回 E_PROTOCOL，
   * 发起方必须能在**派活之前**就知道「这台机器续不了」，而不是派完才发现。
   */
  "fabric.continue.v1",
] as const;

export type FabricFeature = (typeof FABRIC_FEATURES)[number];

/** 配对时定档，之后每次远程任务按档位放行（不弹窗）。 */
export type FabricGrant = "read-only" | "workspace-rw" | "workspace-rw+bash";

export const FABRIC_GRANTS: readonly FabricGrant[] = [
  "read-only",
  "workspace-rw",
  "workspace-rw+bash",
];

/**
 * 每个档位可用的工具。
 *
 * 与 FLEET_ALLOWED_TOOLS 同名同义，但少了 bash 的档位是真的没有 bash——
 * 远程越权必须由这张静态表拦，不能靠人肉审批（无人值守的机器上审批等于拒绝）。
 */
export const FABRIC_TOOLS_BY_GRANT: Record<FabricGrant, readonly string[]> = {
  "read-only": ["find", "grep", "ls", "read"],
  "workspace-rw": ["edit", "find", "grep", "ls", "read", "write"],
  "workspace-rw+bash": ["bash", "edit", "find", "grep", "ls", "read", "write"],
};

export function grantAllows(grant: FabricGrant, tool: string): boolean {
  return FABRIC_TOOLS_BY_GRANT[grant].includes(tool);
}

/** 派活兜底时长：统一值必然在「短任务等太久」和「长任务被误杀」之间二选一。 */
export type FabricDeadlineClass = "quick" | "build" | "long";

export const FABRIC_DEADLINE_MS: Record<FabricDeadlineClass, number> = {
  quick: 60_000,
  build: 600_000,
  long: 1_800_000,
};

/**
 * 续跑会话的空闲回收时间：发起方 15 分钟没再发 followup 就清掉工作区。
 *
 * 为什么必须有 TTL：续跑意味着 B 侧不再「跑完即回收」，没有上限的话
 * 每一次远程任务都会在对方磁盘上留一个 worktree，几天后就是几百个。
 */
export const FABRIC_SESSION_TTL_MS = 15 * 60_000;

/** 单会话最多续跑轮数：发起方不能把对端当无限算力用。 */
export const FABRIC_MAX_FOLLOWUPS = 20;

/**
 * 续跑时重放的历史条数上限（只取最近 N 条消息）。
 *
 * 重放是为了让第二轮「记得」第一轮看到的代码；但历史无限长会把对端上下文撑爆，
 * 所以只带最近一段——更早的结论应该由发起方写进新的 prompt。
 */
export const FABRIC_SESSION_MAX_MESSAGES = 120;

/**
 * 跨机子会话的上下文熔断阈值（token）。
 *
 * 默认 10k 是给「一次性子 Agent」的省钱阀门；续跑任务天然带历史，
 * 用同一个阈值会在第二轮就把正常工作打断，所以放宽到这个值。
 */
export const FABRIC_SESSION_CONTEXT_TOKENS = 60_000;

/** 已配对机器（也是 $HOME/.pi/agent/fabric/peers.json 的落盘形状）。 */
export interface FabricPeer {
  /** sha256(身份公钥 SPKI) 前 16 位十六进制。 */
  nodeId: string;
  name: string;
  /** 对端可达地址（主机名 / 内网 IP / MagicDNS 名）。 */
  address: string;
  port: number;
  grants: FabricGrant;
  features: FabricFeature[];
  appVersion: string;
  pairedAt: number;
  createdAt: number;
  updatedAt: number;
  lastSeenAt: number | null;
}


/**
 * 进度note：机器可读的代码 + 参数，附带一句本机语言的兜底文案。
 *
 * 为什么不是纯字符串：进度是在**对端机器**上产生的，纯字符串会把那台机器的语言
 * 一成不变地显示到我这边的面板上（英文 UI 里冒出中文进度）。结构化之后，
 * 文案由接收方按自己的 locale 渲染，兜底 text 只用于日志与未知代码。
 */
export type FabricProgressCode =
  | "workspace_ready"
  | "session_started"
  | "session_resumed"
  | "session_closed"
  | "turn_start"
  | "turn_text"
  | "tool_running"
  | "tool_emit"
  | "tool_done"
  | "tool_failed"
  | "collecting";

export interface FabricProgressNote {
  code: FabricProgressCode;
  params?: Record<string, string | number>;
  /** 兜底文案（产生方的语言），接收方认识 code 时不会用它。 */
  text: string;
}

export function progressNote(
  code: FabricProgressCode,
  params: Record<string, string | number> | undefined,
  text: string,
): FabricProgressNote {
  return params ? { code, params, text } : { code, text };
}

export type FabricPairRejectCode =
  | "E_PAIR_WINDOW_CLOSED"
  | "E_PAIR_LOCKED"
  | "E_PAIR_SAS_MISMATCH"
  | "E_PAIR_USED"
  | "E_PAIR_UNSUPPORTED";

export type FabricErrorCode =
  | FabricPairRejectCode
  | "E_FORBIDDEN"
  | "E_PEER_UNKNOWN"
  | "E_PEER_LIMIT"
  | "E_INVALID_PARAMS"
  /** 续跑会话不存在 / 已过期 / 对端重启丢了状态：发起方应改派新任务。 */
  | "E_NO_SESSION"
  /** 续跑轮数到顶。 */
  | "E_SESSION_LIMIT"
  /** 对端不支持这项能力（老版本，或没有 remote runner）。 */
  | "E_UNSUPPORTED";
