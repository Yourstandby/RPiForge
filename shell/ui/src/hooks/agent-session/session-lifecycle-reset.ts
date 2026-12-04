/**
 * Pure helpers for session-switch reset and applying loaded agent state.
 * Keeps the session-id effect in useAgentSession thin and testable.
 */

import { DEFAULT_THINKING_LEVEL, type ThinkingLevelOption } from "../../lib/thinking-level.ts";

export type { ThinkingLevelOption };

export type SessionScopedResetPatch = {
  toolPreset: "default";
  thinkingLevel: ThinkingLevelOption;
  agentRunning: false;
  agentPhase: null;
  retryInfo: null;
  contextUsage: null;
  systemPrompt: null;
  forkingEntryId: null;
  isCompacting: false;
  compactError: null;
  currentModelOverride: null;
  pendingModel: null;
};

/** Values to apply when switching to another session id (bleed prevention). */
export function sessionScopedResetPatch(): SessionScopedResetPatch {
  return {
    toolPreset: "default",
    thinkingLevel: DEFAULT_THINKING_LEVEL,
    agentRunning: false,
    agentPhase: null,
    retryInfo: null,
    contextUsage: null,
    systemPrompt: null,
    forkingEntryId: null,
    isCompacting: false,
    compactError: null,
    currentModelOverride: null,
    pendingModel: null,
  };
}

/**
 * 会话 id 变了，要不要走「切会话」的全量重置？
 *
 * 新对话的首发消息会让会话 id 从「临时态（null）」换成宿主建出来的真实 id，
 * 这条路径**不是**切换会话：乐观气泡、running 状态、reducer 里刚到的首批 delta
 * 都属于同一个回合。在 id 换人那一刻重置，界面会先被清成一片空白（发送时
 * 「白一下」的卡顿），而且 running=false 会让宿主明明还在跑、前端却当成空闲。
 * 所以由发送方在接管宿主 id 时登记一次，effect 见到同一个 id 就只登记不重置。
 */
export function shouldResetForSessionChange(input: {
  nextSessionId: string;
  /** 本次会话 id 是自己刚发出的那条消息建出来的（发送方登记）。 */
  adoptedSessionId: string | null;
}): boolean {
  return input.adoptedSessionId !== input.nextSessionId;
}

export type LoadedAgentStateInput = {
  agentState?: {
    running?: boolean;
    state?: {
      isStreaming?: boolean;
      isCompacting?: boolean;
      contextUsage?: {
        percent: number | null;
        contextWindow: number;
        tokens: number | null;
      } | null;
      systemPrompt?: string;
      thinkingLevel?: string;
    } | null;
  } | null;
  contextThinkingLevel?: string | null;
};

export type LoadedAgentStatePatch = {
  thinkingLevel?: ThinkingLevelOption;
  agentRunning?: boolean;
  agentPhaseWaitingModel?: boolean;
  connectEvents?: boolean;
  loadTools?: boolean;
  isCompacting?: boolean;
  contextUsage?: {
    percent: number | null;
    contextWindow: number;
    tokens: number | null;
  } | null;
  systemPrompt?: string | null;
};

/**
 * Derive UI patches from a session load payload (includeState path).
 */
export function loadedAgentStatePatch(input: LoadedAgentStateInput): LoadedAgentStatePatch {
  const patch: LoadedAgentStatePatch = {};
  const agentState = input.agentState ?? null;

  if (
    !agentState?.state?.thinkingLevel &&
    input.contextThinkingLevel &&
    input.contextThinkingLevel !== "off"
  ) {
    patch.thinkingLevel = input.contextThinkingLevel as ThinkingLevelOption;
  }

  if (agentState?.running) {
    patch.loadTools = true;
    if (agentState.state?.isStreaming) {
      patch.agentRunning = true;
      patch.agentPhaseWaitingModel = true;
      patch.connectEvents = true;
    }
  }

  if (agentState?.state) {
    if (agentState.state.isCompacting !== undefined) {
      patch.isCompacting = agentState.state.isCompacting;
    }
    if (agentState.state.contextUsage !== undefined) {
      patch.contextUsage = agentState.state.contextUsage ?? null;
    }
    if (agentState.state.systemPrompt !== undefined) {
      patch.systemPrompt = agentState.state.systemPrompt ?? null;
    }
    if (agentState.state.thinkingLevel !== undefined) {
      patch.thinkingLevel =
        (agentState.state.thinkingLevel as ThinkingLevelOption) ?? DEFAULT_THINKING_LEVEL;
    }
  }

  return patch;
}
