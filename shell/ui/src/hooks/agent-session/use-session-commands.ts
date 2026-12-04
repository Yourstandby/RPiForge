"use client";

import { useCallback, useEffect, useRef, type Dispatch, type MutableRefObject, type SetStateAction } from "react";
import type { AgentMessage, SessionInfo, CustomMessage, Skill, UserMessage } from "@/lib/types";
import { sendAgentCommand } from "@/lib/agent-client";
import { switchBranchApi } from "./session-loader-api.ts";
import { PRESET_NONE, PRESET_DEFAULT, PRESET_FULL } from "@/lib/tool-presets";
import type { FollowUpQueueSnapshot } from "@/lib/follow-up-queue";
import type { StreamAction } from "./stream-state";
import type { AgentPhase } from "./agent-phase";
import type { ThinkingLevelOption } from "./session-lifecycle-reset";
import type { AgentMode } from "@/lib/approval-policy";
import { EXECUTE_PLAN_PROMPT } from "@/lib/approval-policy";
import { ensureTrustThenFetch } from "@/lib/trust-fetch";
import type { NeedsTrustPayload } from "@/lib/trust-types";
import type { AttachedImage } from "@/components/chat-input/types";
import { resolveSessionCommandTarget } from "./session-command-target";
import {
  finishPromptDispatch,
  tryStartPromptDispatch,
  type PromptDispatchState,
} from "./prompt-dispatch-gate";
import { isSessionBusyError } from "./session-busy";

export type { AttachedImage };

/** Result handed back to the UI so it can toast the reclaimed token count. */
export type CompactOutcome =
  | { ok: true; skipped?: false; tokensBefore: number | null; tokensAfter: number | null }
  /** 无可压缩内容（刚压过 / 历史还太短）：不是失败，用中性提示。 */
  | { ok: true; skipped: true; message: string }
  | { ok: false; error: string };

/**
 * Host 返回 `{ skipped: true, reason }` 时的用户话术。
 * 旧行为是把 pi 的内部判断抛成 `Conversation too short to compact`，
 * 于是「会话刚自动压缩过」再点压缩就会显示成刺眼的「压缩失败」。
 */
const COMPACT_SKIP_TEXT: Record<string, string> = {
  already_compacted: "这个会话刚压缩过，暂无新的历史可压缩（继续几轮后再压）",
  too_short: "可压缩的历史还不够（最近几轮原文要留着），继续几轮后再压",
};

/**
 * Extra guidance for pi's own compaction prompt (we do not summarise history
 * ourselves — this only tells the summariser what must survive).
 */
const COMPACT_INSTRUCTIONS = [
  "Summarise this session for an engineer taking over.",
  "Keep: files created or modified (with paths), the user's core requirements,",
  "key decisions, current progress, and the next concrete steps.",
  "Drop greetings, repeated tool output, and abandoned attempts.",
].join(" ");

export type UseSessionCommandsOptions = {
  session: SessionInfo | null;
  newSessionCwd: string | null;
  isNew: boolean;
  agentRunning: boolean;
  isCompacting: boolean;
  /** "Auto" model routing is enabled for this desktop session. */
  autoRouting: boolean;
  resolveAutoModelForPrompt: (
    message: string,
    hasImages: boolean,
    contextChars?: number,
  ) => { provider: string; modelId: string } | null;
  /** Characters already in the transcript, used for the Auto complexity tier. */
  contextChars: number;
  toolPreset: "none" | "default" | "full";
  agentMode: AgentMode;
  setAgentMode: (mode: AgentMode) => void;
  thinkingLevel: ThinkingLevelOption;
  newSessionModel: { provider: string; modelId: string } | null;
  sessionIdRef: MutableRefObject<string | null>;
  /** Canonical session file, used when branch switching hits a cold session. */
  sessionFilePath?: string | null;
  pendingScrollToUserRef: MutableRefObject<boolean>;
  setMessages: Dispatch<SetStateAction<AgentMessage[]>>;
  setEntryIds: Dispatch<SetStateAction<Array<string | undefined>>>;
  setAgentRunning: (v: boolean) => void;
  setAgentPhase: Dispatch<SetStateAction<AgentPhase>>;
  dispatch: Dispatch<StreamAction>;
  setPendingModel: (m: { provider: string; modelId: string } | null) => void;
  setIsCompacting: (v: boolean) => void;
  setCompactError: (v: string | null) => void;
  setForkingEntryId: (v: string | null) => void;
  setActiveLeafId: (v: string | null) => void;
  setCanExecutePlan: (v: boolean) => void;
  promptTrust: (payload: NeedsTrustPayload) => Promise<string | null>;
  loadSession: (sid: string, showLoading?: boolean, includeState?: boolean) => Promise<unknown>;
  loadContext: (sid: string, leafId: string | null) => Promise<unknown>;
  connectEvents: (sid: string) => void;
  onSessionCreated?: (session: SessionInfo) => void;
  /**
   * 登记「这个 id 是本次发送自己建出来的」。会话 id 换人时 useAgentSession 的
   * 作用域 effect 靠它区分「切会话」和「同一个回合换 id」，避免把还在飞的气泡
   * 和 running 状态一起清空（见 shouldResetForSessionChange）。
   */
  markSessionAdopted?: (sessionId: string) => void;
  onSessionForked?: (newSessionId: string) => void;
  onNewSession?: () => void;
  onFollowUpQueueSnapshot: (snapshot: FollowUpQueueSnapshot) => void;
  onPendingSteerQueued: (item: { id: string; message: string }) => void;
  onPendingSteerFailed: (id: string) => void;
  onPendingPromptQueued: (item: { id: string; message: string }) => void;
  onPendingPromptFailed: (id: string) => void;
  /** 发送失败时的提示（宿主 / 网络错误），避免“输入没反应”。 */
  onPromptError?: (message: string, context?: PromptErrorContext) => void;
};

/**
 * 发送失败时回给界面的上下文：原文（含图片）留在手里，才能就地「重试」，
 * 而不是让用户把整条消息重打一遍。
 */
export type PromptErrorContext = {
  /** 失败那条乐观气泡的 clientMessageId —— 重试前先撤掉它，免得出现两条。 */
  clientMessageId?: string;
  text: string;
  images?: AttachedImage[];
};

/**
 * 分支 / 派生失败时宿主抛的是英文原文（有的还带错误码），直接丢给用户看不懂，
 * 而只 console.error 又等于「点了没反应」。这里统一翻成一句能懂的提示。
 */
function branchActionErrorMessage(error: unknown, action: "branch" | "fork"): string {
  const raw = error instanceof Error ? error.message : String(error);
  if (/SESSION_BUSY|Session is streaming|Wait for the current response/i.test(raw)) {
    return action === "branch"
      ? "本轮回复还没结束，等它跑完再切分支。"
      : "本轮回复还没结束，等它跑完再派生新会话。";
  }
  if (/Invalid entry ID/i.test(raw)) {
    return "这条消息在会话文件里已经找不到了（可能刚被别的分支改写过）。";
  }
  if (/not found|ENOENT/i.test(raw)) {
    return "会话文件已失效，刷新后重试。";
  }
  return (action === "branch" ? "切分支失败：" : "派生失败：") + raw;
}

export function useSessionCommands(opts: UseSessionCommandsOptions) {
  const {
    session,
    newSessionCwd,
    isNew,
    agentRunning,
    isCompacting,
    autoRouting,
    resolveAutoModelForPrompt,
    contextChars,
    toolPreset,
    agentMode,
    setAgentMode,
    thinkingLevel,
    newSessionModel,
    sessionIdRef,
    sessionFilePath = null,
    pendingScrollToUserRef,
    setMessages,
    setEntryIds,
    setAgentRunning,
    setAgentPhase,
    dispatch,
    setPendingModel,
    setIsCompacting,
    setCompactError,
    setForkingEntryId,
    setActiveLeafId,
    setCanExecutePlan,
    promptTrust,
    loadSession,
    loadContext,
    connectEvents,
    onSessionCreated,
    markSessionAdopted,
    onSessionForked,
    onNewSession,
    onFollowUpQueueSnapshot,
    onPendingSteerQueued,
    onPendingSteerFailed,
    onPendingPromptQueued,
    onPendingPromptFailed,
    onPromptError,
  } = opts;
  const promptDispatchStateRef = useRef<PromptDispatchState>({ current: false });
  /**
   * 运行中再次发送的去处。`handleFollowUp` 定义在下面（它要读排队快照），
   * 这里用 ref 转一手：撞上「还在跑」时把消息排进队列，而不是静默丢弃。
   */
  const followUpHandlerRef = useRef<
    ((message: string, images?: AttachedImage[]) => Promise<void>) | null
  >(null);

  useEffect(() => {
    if (!agentRunning) finishPromptDispatch(promptDispatchStateRef.current);
  }, [agentRunning]);

  const handleCompact = useCallback(async (): Promise<CompactOutcome> => {
    const sid = sessionIdRef.current;
    if (!sid) return { ok: false, error: "没有可压缩的会话" };
    if (isCompacting) return { ok: false, error: "正在压缩中，请稍候" };
    setIsCompacting(true);
    setCompactError(null);
    try {
      const result = await sendAgentCommand<
        | {
            tokensBefore?: number;
            estimatedTokensAfter?: number;
            skipped?: boolean;
            reason?: string;
          }
        | null
      >(sid, { type: "compact", customInstructions: COMPACT_INSTRUCTIONS });
      if (result?.skipped) {
        return {
          ok: true,
          skipped: true,
          message: COMPACT_SKIP_TEXT[result.reason ?? ""] ?? "暂无新的历史可压缩",
        };
      }
      // 压缩成功后刷新失败（大会话的 loadSession 有 15s deadline）不能算压缩失败：
      // 上下文已经在 Host 侧压完了，compaction_end 事件还会再触发 reloadSession。
      await loadSession(sid, true).catch(() => {});
      return {
        ok: true,
        tokensBefore: typeof result?.tokensBefore === "number" ? result.tokensBefore : null,
        tokensAfter:
          typeof result?.estimatedTokensAfter === "number" ? result.estimatedTokensAfter : null,
      };
    } catch (e) {
      const message = e instanceof Error ? e.message : String(e);
      setCompactError(message);
      return { ok: false, error: message };
    } finally {
      setIsCompacting(false);
    }
  }, [isCompacting, loadSession, sessionIdRef, setCompactError, setIsCompacting]);

  const handleSend = useCallback(
    async (message: string, images?: AttachedImage[]) => {
      const msgTrimmed = message.trim();
      if (!msgTrimmed && !images?.length) return;
      if (agentRunning) {
        // 以前这里直接 return：上一轮的 agent_end 丢了、或前端 agentRunning 比宿主
        // 滞后时，用户按发送一个字都不发、界面也不报错 —— 就是「发出去了但没有
        // 下一步动作」。现在一律进排队：宿主真的空闲会立刻开新一轮，忙就等这一轮
        // 收尾，消息在队列里可见、可编辑、可立即发送，绝不丢。
        const enqueue = followUpHandlerRef.current;
        if (!enqueue) {
          onPromptError?.("上一轮还没结束，稍后再发一次。", { text: message, images });
          return;
        }
        try {
          await enqueue(message, images);
        } catch (e) {
          console.error("Failed to queue while running:", e);
          onPromptError?.(e instanceof Error ? e.message : String(e), {
            text: message,
            images,
          });
        }
        return;
      }

      if (!images?.length && msgTrimmed.startsWith("/")) {
        const parts = msgTrimmed.slice(1).split(/\s+/);
        const cmd = parts[0].toLowerCase();
        let handled = false;
        switch (cmd) {
          case "clear":
            setMessages([]);
            setEntryIds([]);
            setAgentPhase(null);
            setCanExecutePlan(false);
            dispatch({ type: "reset" });
            handled = true;
            break;
          case "new":
            onNewSession?.();
            handled = true;
            break;
          case "compact":
            handleCompact();
            handled = true;
            break;
          case "tools":
            setMessages((prev) => [
              ...prev,
              {
                role: "custom",
                customType: "tools_info",
                content: `### Tool Presets\n\n- **Off**: No tools\n- **Low**: \`read\`, \`bash\`, \`edit\`, \`write\`\n- **High**: \`read\`, \`bash\`, \`edit\`, \`write\`, \`grep\`, \`find\`, \`ls\`\n\n*Note: To change tool presets, use the **Tools** button in the chat input.*`,
                display: true,
                timestamp: Date.now(),
              } as CustomMessage,
            ]);
            handled = true;
            break;
          case "skills": {
            const cwd = newSessionCwd ?? session?.cwd ?? "";
            fetch(`/api/skills?cwd=${encodeURIComponent(cwd)}`)
              .then((res) => res.json())
              .then((d) => {
                if (d.error) {
                  setMessages((prev) => [
                    ...prev,
                    {
                      role: "custom",
                      customType: "skills_error",
                      content: `Failed to load skills: ${d.error}`,
                      display: true,
                      timestamp: Date.now(),
                    } as CustomMessage,
                  ]);
                  return;
                }
                const skillsList =
                  d.skills
                    ?.map(
                      (s: Skill) =>
                        `- **\`${s.name}\`**: ${s.description || "No description"}`
                    )
                    .join("\n") || "No skills found.";
                setMessages((prev) => [
                  ...prev,
                  {
                    role: "custom",
                    customType: "skills_info",
                    content: `### Available Skills\n\n${skillsList}\n\n*Note: To install new skills, use the **Skills** button in the sidebar.*`,
                    display: true,
                    timestamp: Date.now(),
                  } as CustomMessage,
                ]);
              })
              .catch((e) => console.error("Failed to fetch skills:", e));
            handled = true;
            break;
          }
        }
        if (handled) return;
      }

      const commandTarget = resolveSessionCommandTarget({
        sessionId: sessionIdRef.current,
        isNew,
        newSessionCwd,
      });
      if (!commandTarget) return;
      if (!tryStartPromptDispatch(promptDispatchStateRef.current)) return;

      // Auto routing: classify this prompt and pick fast/strong before dispatch.
      const routedModel = autoRouting
        ? resolveAutoModelForPrompt(message, Boolean(images?.length), contextChars)
        : null;

      const clientMessageId = globalThis.crypto.randomUUID();
      onPendingPromptQueued({ id: clientMessageId, message });

      const imageBlocks = images?.map((img) => ({
        type: "image" as const,
        source: { type: "base64" as const, media_type: img.mimeType, data: img.data },
      }));
      const userMsg: AgentMessage = {
        role: "user",
        content: imageBlocks?.length
          ? [...(message.trim() ? [{ type: "text" as const, text: message }] : []), ...imageBlocks]
          : message,
        timestamp: Date.now(),
        clientMessageId,
        deliveryState: "pending",
      };
      setMessages((prev) => [...prev, userMsg]);
      setAgentRunning(true);
      setAgentPhase({ kind: "waiting_model" });
      dispatch({ type: "start" });
      pendingScrollToUserRef.current = true;

      const piImages = images?.map((img) => ({
        type: "image" as const,
        data: img.data,
        mimeType: img.mimeType,
      }));

      try {
        if (commandTarget.kind === "new") {
          const selectedModel = routedModel ?? newSessionModel;
          if (selectedModel) setPendingModel(selectedModel);
          const toolNames =
            toolPreset === "none"
              ? PRESET_NONE
              : toolPreset === "default"
                ? PRESET_DEFAULT
                : PRESET_FULL;
          const res = await ensureTrustThenFetch(
            "/api/agent/new",
            {
              method: "POST",
              headers: { "Content-Type": "application/json" },
              body: JSON.stringify({
                cwd: commandTarget.cwd,
                type: "prompt",
                message,
                // Host 记下它，回显的 user 消息会原样带回 —— 前端按 id 对账，
                // 不再依赖文本/重载时机（见 lib/pending-user-echo.ts）。
                clientMessageId,
                toolNames,
                agentMode,
                toolPreset,
                ...(piImages?.length ? { images: piImages } : {}),
                ...(selectedModel
                  ? { provider: selectedModel.provider, modelId: selectedModel.modelId }
                  : {}),
                ...(thinkingLevel !== "auto" ? { thinkingLevel } : {}),
              }),
            },
            promptTrust
          );
          if (!res.ok) {
            let errMsg = `HTTP ${res.status}`;
            try {
              const j = (await res.json()) as { error?: string };
              if (j.error) errMsg = j.error;
            } catch { /* ignore */ }
            throw new Error(errMsg);
          }
          const result = (await res.json()) as { sessionId: string };
          const realId = result.sessionId;
          sessionIdRef.current = realId;
          connectEvents(realId);
          // 先登记再回调：onSessionCreated 会让 session prop 立刻换 id，
          // 顺序反了 effect 就当成「切会话」把这一轮清掉。
          markSessionAdopted?.(realId);
          onSessionCreated?.({
            id: realId,
            path: "",
            cwd: commandTarget.cwd,
            name: undefined,
            created: new Date().toISOString(),
            modified: new Date().toISOString(),
            messageCount: 1,
            firstMessage: message,
          });
        } else {
          // Switch model first when Auto picked a different tier. A failed
          // switch must not swallow the user's prompt — pi keeps the current
          // model and the transcript shows the error only in the console.
          if (routedModel) {
            try {
              await sendAgentCommand(commandTarget.sessionId, {
                type: "set_model",
                provider: routedModel.provider,
                modelId: routedModel.modelId,
              });
            } catch (e) {
              console.error("Auto model switch failed:", e);
            }
          }
          connectEvents(commandTarget.sessionId);
          // 旧会话在宿主里没有活进程 → 这次 prompt 会走冷路径，先撞 trust 闸门。
          // 必须把 409 交给信任卡片，否则用户只看到一句 "HTTP 409"。
          await sendAgentCommand(
            commandTarget.sessionId,
            {
              type: "prompt",
              message,
              clientMessageId,
              ...(piImages?.length ? { images: piImages } : {}),
            },
            promptTrust,
          );
        }
      } catch (e) {
        console.error("Failed to send message:", e);
        onPromptError?.(e instanceof Error ? e.message : String(e), {
          clientMessageId,
          text: message,
          images,
        });
        finishPromptDispatch(promptDispatchStateRef.current);
        onPendingPromptFailed(clientMessageId);
        setAgentRunning(false);
        setAgentPhase(null);
        dispatch({ type: "end" });
      }
    },
    [
      isNew,
      newSessionCwd,
      newSessionModel,
      toolPreset,
      agentMode,
      thinkingLevel,
      session,
      agentRunning,
      autoRouting,
      resolveAutoModelForPrompt,
      contextChars,
      connectEvents,
      onSessionCreated,
      markSessionAdopted,
      onNewSession,
      pendingScrollToUserRef,
      setMessages,
      setEntryIds,
      setAgentPhase,
      setCanExecutePlan,
      handleCompact,
      setAgentRunning,
      dispatch,
      setPendingModel,
      sessionIdRef,
      promptTrust,
      onPendingPromptQueued,
      onPendingPromptFailed,
      onPromptError,
    ]
  );

  const handleAgentModeChange = useCallback(
    async (mode: AgentMode) => {
      const prevMode = agentMode;
      // Optimistic update; roll back to the previous mode if the server call
      // fails so the UI never diverges from the server's agent mode.
      setAgentMode(mode);
      setCanExecutePlan(false);
      const sid = sessionIdRef.current;
      if (!sid) return;
      try {
        await sendAgentCommand(sid, { type: "set_agent_mode", mode });
      } catch (e) {
        console.error("Failed to set agent mode:", e);
        setAgentMode(prevMode);
      }
    },
    [agentMode, sessionIdRef, setAgentMode, setCanExecutePlan]
  );

  const handleExecutePlan = useCallback(async () => {
    const sid = sessionIdRef.current;
    if (!sid || agentRunning) return;
    setCanExecutePlan(false);
    // Approving leaves plan mode (ask mode keeps a confirm before each write).
    setAgentMode("ask");
    try {
      await sendAgentCommand(sid, { type: "set_agent_mode", mode: "ask" });
    } catch (e) {
      console.error("Failed to switch to ask for execute plan:", e);
    }
    await handleSend(EXECUTE_PLAN_PROMPT);
  }, [agentRunning, handleSend, sessionIdRef, setAgentMode, setCanExecutePlan]);

  /** "拒绝": hide the approval bar and stay in plan mode for another pass. */
  const dismissPlan = useCallback(() => setCanExecutePlan(false), [setCanExecutePlan]);

  const handleAbort = useCallback(async () => {
    const sid = sessionIdRef.current;
    if (!sid) return;
    // Optimistically reflect the abort so agentRunning isn't stuck true if the
    // agent_end SSE event is lost; roll back + reconnect if the abort command
    // itself fails.
    setAgentRunning(false);
    try {
      await sendAgentCommand(sid, { type: "abort" });
      // agentRunning=false tears down the SSE stream (see useAgentEvents), so
      // agent_end won't arrive — end streaming state now and reload the
      // transcript below to sync the final (aborted) message state.
      dispatch({ type: "end" });
      setAgentPhase(null);
    } catch (e) {
      console.error("Failed to abort:", e);
      setAgentRunning(true);
      connectEvents(sid);
      return;
    }
    // The abort succeeded. A reload failure (e.g. a network blip on the GET)
    // must NOT be treated as an abort failure — the agent is already stopped,
    // so restoring agentRunning here would leave it stuck true forever (no
    // agent_end will ever arrive).
    try {
      await loadSession(sid);
    } catch (e) {
      console.error("Failed to reload session after abort:", e);
    }
  }, [connectEvents, dispatch, loadSession, sessionIdRef, setAgentPhase, setAgentRunning]);

  /**
   * 强制结束这一轮，并等宿主真的不再流式。
   *
   * `abort` 只是给 SDK 发信号，`isStreaming` 是之后才异步复位的；紧接着发
   * prompt 仍会撞上同一堵 "Session is streaming" 墙。所以 abort 之后轮询
   * `get_state`，等 Host 说 isStreaming=false 再放行。超时也放行：让这次发送
   * 自己去暴露真失败，而不是把用户卡在按钮上。
   */
  const forceStopStream = useCallback(async (sid: string): Promise<void> => {
    try {
      await sendAgentCommand(sid, { type: "abort" });
    } catch (e) {
      console.error("Force stop failed:", e);
      return;
    }
    const deadline = Date.now() + 6000;
    for (;;) {
      try {
        const state = await sendAgentCommand<{ isStreaming?: boolean }>(sid, { type: "get_state" });
        if (!state?.isStreaming) return;
      } catch {
        return;
      }
      if (Date.now() >= deadline) return;
      await new Promise((resolve) => setTimeout(resolve, 250));
    }
  }, []);

  const handleFork = useCallback(
    async (entryId: string) => {
      const sid = sessionIdRef.current;
      // entryId can be undefined/empty while a message is streaming (SSE events
      // don't carry the session entry id until the transcript is reloaded).
      // Never send an empty fork entryId to the server.
      if (!sid || !entryId) return;
      setForkingEntryId(entryId);
      try {
        const result = await sendAgentCommand<{ cancelled?: boolean; newSessionId?: string }>(sid, {
          type: "fork",
          entryId,
        });
        const { cancelled, newSessionId } = result ?? {};
        if (!cancelled && newSessionId) {
          onSessionForked?.(newSessionId);
        }
      } catch (e) {
        console.error("Fork failed:", e);
        onPromptError?.(branchActionErrorMessage(e, "fork"));
      } finally {
        setForkingEntryId(null);
      }
    },
    [onPromptError, onSessionForked, sessionIdRef, setForkingEntryId]
  );

  /**
   * Move the active leaf. The Host switches the live AgentSession (pi's
   * navigateTree semantics: a user message moves to its parent and returns the
   * text for the composer); cold sessions remember the leaf for their next
   * start. Only the transcript is reloaded — drafts and streaming state stay.
   */
  const navigateToLeaf = useCallback(
    async (
      leafId: string | null,
      options: { summarize?: boolean } = {},
    ): Promise<{
      editorText?: string;
      summarized?: boolean;
      summarySkipped?: "not-live" | "nothing-to-summarize";
    } | null> => {
      const sid = sessionIdRef.current;
      if (!sid) return null;
      try {
        const result = await switchBranchApi(sid, leafId, sessionFilePath, options);
        if (result.cancelled) return null;
        setActiveLeafId(result.leafId);
        await loadContext(sid, result.leafId);
        return {
          ...(result.editorText ? { editorText: result.editorText } : {}),
          ...(result.summarized !== undefined ? { summarized: result.summarized } : {}),
          ...(result.summarizeSkipped ? { summarySkipped: result.summarizeSkipped } : {}),
        };
      } catch (e) {
        console.error("switch branch failed:", e);
        onPromptError?.(branchActionErrorMessage(e, "branch"));
        return null;
      }
    },
    [loadContext, onPromptError, sessionIdRef, sessionFilePath, setActiveLeafId]
  );

  const handleNavigate = useCallback(
    (entryId: string) => {
      void navigateToLeaf(entryId);
    },
    [navigateToLeaf]
  );

  /** 蒸馏开关打开时，切走的分支会先被摘要成 `branch_summary` 再落回目标位置。 */
  const handleLeafChange = useCallback(
    (leafId: string | null, options: { summarize?: boolean } = {}) =>
      navigateToLeaf(leafId, options),
    [navigateToLeaf]
  );

  /** Fork button: switch to the message, returning the composer text pi hands back. */
  const handleBranchAt = useCallback(
    async (entryId: string): Promise<string | null> => {
      const result = await navigateToLeaf(entryId);
      return result?.editorText ?? null;
    },
    [navigateToLeaf]
  );

  const handleSteer = useCallback(
    async (message: string, images?: AttachedImage[]) => {
      const sid = sessionIdRef.current;
      if (!sid) return;
      const clientMessageId = globalThis.crypto.randomUUID();
      const imageBlocks = images?.map((img) => ({
        type: "image" as const,
        source: { type: "base64" as const, media_type: img.mimeType, data: img.data },
      }));
      onPendingSteerQueued({ id: clientMessageId, message });
      setMessages((prev) => [
        ...prev,
        {
          role: "user",
          content: imageBlocks?.length
            ? [...(message.trim() ? [{ type: "text" as const, text: message }] : []), ...imageBlocks]
            : message,
          timestamp: Date.now(),
          clientMessageId,
          deliveryState: "pending",
        } satisfies UserMessage,
      ]);
      const piImages = images?.map((img) => ({
        type: "image" as const,
        data: img.data,
        mimeType: img.mimeType,
      }));
      try {
        await sendAgentCommand(sid, {
          type: "steer",
          message,
          clientMessageId,
          ...(piImages?.length ? { images: piImages } : {}),
        });
      } catch (e) {
        console.error("Failed to steer:", e);
        onPendingSteerFailed(clientMessageId);
        throw e;
      }
    },
    [onPendingSteerFailed, onPendingSteerQueued, setMessages, sessionIdRef]
  );

  const handleFollowUp = useCallback(
    async (message: string, images?: AttachedImage[]) => {
      const sid = sessionIdRef.current;
      if (!sid) return;
      const piImages = images?.map((img) => ({
        type: "image" as const,
        data: img.data,
        mimeType: img.mimeType,
      }));
      try {
        const snapshot = await sendAgentCommand<FollowUpQueueSnapshot>(sid, {
          type: "follow_up",
          message,
          ...(piImages?.length ? { images: piImages } : {}),
        });
        onFollowUpQueueSnapshot(snapshot);
      } catch (e) {
        console.error("Failed to follow up:", e);
        throw e;
      }
    },
    [onFollowUpQueueSnapshot, sessionIdRef]
  );
  followUpHandlerRef.current = handleFollowUp;

  /**
   * 失败气泡上的「重试」：先撤掉那条没送到的乐观气泡（它从没进过会话，
   * 留着只会和重试出来的新气泡撞成两条），再走一次正常发送。
   */
  const handleRetryDelivery = useCallback(
    async (
      clientMessageId: string,
      message: string,
      images?: AttachedImage[],
      lastError?: string,
    ) => {
      setMessages((prev) =>
        prev.filter(
          (item) =>
            item.role !== "user" ||
            (item as UserMessage).clientMessageId !== clientMessageId,
        ),
      );
      // 上次是被「还在跑」挡回来的：原样重发只会再撞一次同一堵墙。
      // 先把这一轮强制结束掉（含僵尸流），等 Host 确认空闲再发。
      const sid = sessionIdRef.current;
      if (sid && isSessionBusyError(lastError)) await forceStopStream(sid);
      await handleSend(message, images);
    },
    [forceStopStream, handleSend, sessionIdRef, setMessages]
  );

  const handleAbortCompaction = useCallback(async () => {
    const sid = sessionIdRef.current;
    if (!sid) return;
    try {
      await sendAgentCommand(sid, { type: "abort_compaction" });
    } catch (e) {
      console.error("Failed to abort compaction:", e);
    }
  }, [sessionIdRef]);

  return {
    handleSend,
    handleRetryDelivery,
    handleAbort,
    handleFork,
    handleBranchAt,
    handleNavigate,
    handleLeafChange,
    handleCompact,
    handleSteer,
    handleFollowUp,
    handleAbortCompaction,
    handleAgentModeChange,
    handleExecutePlan,
    dismissPlan,
  };
}
