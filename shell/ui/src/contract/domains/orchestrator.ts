/** Process-isolated orchestration workers (v0.7.0 module 3). */
import type { ManagedProcessStatus } from "./processes.ts";
import type { SubagentToolCallView, SubagentVerification } from "./subagents.ts";

export type OrchestratorActivity = "working" | "idle";

/**
 * 一个 worker 的用量。
 *
 * 没有它，项目级的 `tokenCap` 就是一个永远不触发的数字 —— 熔断器装了但不接线。
 * 老版本 worker 不回传时整体是 undefined，消费方必须容忍"这活花了多少不知道"，
 * 而不是把它当 0（当 0 会让预算永远不耗，比没有更糟）。
 */
export interface OrchestratorUsage {
  input: number;
  cacheRead: number;
  output: number;
  /** 美元成本，由模型定价算出来的合计。 */
  cost: number;
}

export interface OrchestratorTaskView {
  id: string;
  name: string;
  task: string;
  /** Main session that requested this worker, or a parent worker task id. */
  parentSessionId: string;
  parentTaskId: string | null;
  status: ManagedProcessStatus;
  activity: OrchestratorActivity;
  /** Independent Git worktree assigned to this worker. */
  cwd: string;
  branchName: string | null;
  repoRoot: string | null;
  workerPid: number | null;
  startedAt: number;
  finishedAt: number | null;
  durationMs: number;
  verified: boolean;
  output: string;
  toolCalls: SubagentToolCallView[];
  filesChanged: string[];
  verification: SubagentVerification;
  /** 是否授予 worker `bash`。默认 false：命令没有路径围栏。 */
  allowBash: boolean;
  /** 该 worker 的分支被合回主干的时刻，未合并为 null。 */
  mergedAt: number | null;
  /** 合并产生的提交（短哈希），未合并为 null。 */
  mergedCommit: string | null;
  /** 本轮用量；worker 没回传时为 undefined（别当 0）。 */
  usage?: OrchestratorUsage;
  error?: string;
}

export interface OrchestratorSpawnInput {
  cwd: string;
  task: string;
  name?: string;
  parentSessionId: string;
  parentTaskId?: string | null;
  targetCwd?: string;
  branchName?: string;
  /**
   * 任务契约 id。给了就能按契约解析分支名（切片归属），
   * 也顺便让 spawn 闸门和分支命名看同一份事实。
   */
  taskId?: string;
  /** 显式申请 `bash`。默认不给：命令执行没有路径围栏。 */
  allowBash?: boolean;
}
