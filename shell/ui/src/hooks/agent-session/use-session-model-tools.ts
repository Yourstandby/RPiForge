"use client";

import { useCallback, useEffect, useRef, useState } from "react";
import { sendAgentCommand } from "@/lib/agent-client";
import {
  getPresetFromTools,
  PRESET_NONE,
  PRESET_DEFAULT,
  PRESET_FULL,
  type ToolEntry,
} from "@/lib/tool-presets";
import type { ThinkingLevelOption } from "./session-lifecycle-reset";
import { DEFAULT_THINKING_LEVEL, isThinkingLevelOption } from "../../lib/thinking-level.ts";
import {
  classifyPromptComplexity,
  resolveAutoModel,
  type AutoRoutingTargets,
} from "@/lib/model-routing";
import type { SceneName } from "@/lib/scene-profiles";

/**
 * Auto 路由的持久化键。
 *
 * 以前是**一个全局键**（piforge.autoModel）：点过一次 Auto，之后每个会话——
 * 包括新开的会话——都跟着 Auto，用户侧看到的就是「模型自己变成 auto 了」。
 * 现在按会话落盘，新会话期间的那次选择在会话真正建出来之后一次性移交过去。
 */
const AUTO_MODEL_STORAGE_PREFIX = "piforge.autoModel";
const PENDING_AUTO_KEY = `${AUTO_MODEL_STORAGE_PREFIX}.pending`;

function autoRoutingKey(sessionId: string | null): string {
  return sessionId ? `${AUTO_MODEL_STORAGE_PREFIX}.${sessionId}` : PENDING_AUTO_KEY;
}

function readAutoRouting(sessionId: string | null): boolean {
  if (typeof window === "undefined") return false;
  try {
    return window.localStorage.getItem(autoRoutingKey(sessionId)) === "1";
  } catch {
    return false;
  }
}

function persistAutoRouting(sessionId: string | null, enabled: boolean): void {
  if (typeof window === "undefined") return;
  try {
    const key = autoRoutingKey(sessionId);
    if (enabled) window.localStorage.setItem(key, "1");
    else window.localStorage.removeItem(key);
  } catch {
    // Private mode / storage disabled: selection still works for this session.
  }
}

/** 新会话期间选的 Auto，等会话 id 出来后移交给它（只做一次）。 */
function promotePendingAutoRouting(sessionId: string): boolean {
  if (!readAutoRouting(null)) return false;
  persistAutoRouting(sessionId, true);
  persistAutoRouting(null, false);
  return true;
}

type ModelListItem = { id: string; name: string; provider: string; input?: string[] };

interface ModelsPayload {
  models: Record<string, string>;
  modelList?: ModelListItem[];
  defaultModel?: { provider: string; modelId: string } | null;
  activeScene?: SceneName;
  thinkingLevels?: Record<string, string[]>;
  thinkingLevelMaps?: Record<string, Record<string, string | null>>;
  autoRouting?: AutoRoutingTargets;
}

/**
 * `/api/models` 是全局数据（与具体会话无关），且每次请求都要穿过
 * Next→Host 命名管道并重建运行时。以前每开一个会话标签就重拉一次，
 * 快速切会话时会排队阻塞在管道上。这里做模块级缓存 + 在途请求去重：
 * 无论同时挂载多少个 ChatSurface，全局只会有一次真实请求。
 */
let modelsCache: ModelsPayload | null = null;
let modelsInFlight: Promise<ModelsPayload | null> | null = null;
let modelsCacheKey: number | undefined;

function invalidateModelsCache(): void {
  modelsCache = null;
}

function fetchModelsPayload(): Promise<ModelsPayload | null> {
  if (modelsCache) return Promise.resolve(modelsCache);
  if (!modelsInFlight) {
    modelsInFlight = fetch("/api/models")
      .then((r) => r.json() as Promise<ModelsPayload>)
      .then((payload) => {
        modelsCache = payload;
        return payload;
      })
      .catch((err) => {
        console.error("Failed to load model list:", err);
        return null;
      })
      .finally(() => {
        modelsInFlight = null;
      });
  }
  return modelsInFlight;
}

export type UseSessionModelToolsOptions = {
  isNew: boolean;
  modelsRefreshKey?: number;
  sessionIdRef: React.MutableRefObject<string | null>;
  /** 切换模型失败时的可见提示（以前只 console.error，界面毫无反馈）。 */
  onModelChangeError?: (message: string) => void;
};

export function useSessionModelTools(opts: UseSessionModelToolsOptions) {
  const {
    isNew,
    modelsRefreshKey,
    sessionIdRef,
    onModelChangeError,
  } = opts;

  const [modelNames, setModelNames] = useState<Record<string, string>>({});
  const [modelList, setModelList] = useState<ModelListItem[]>([]);
  const [modelThinkingLevels, setModelThinkingLevels] = useState<Record<string, string[]>>({});
  const [modelThinkingLevelMaps, setModelThinkingLevelMaps] = useState<
    Record<string, Record<string, string | null>>
  >({});
  const [newSessionModel, setNewSessionModelState] = useState<{
    provider: string;
    modelId: string;
  } | null>(null);
  const [toolPreset, setToolPreset] = useState<"none" | "default" | "full">("default");
  const [thinkingLevel, setThinkingLevel] = useState<ThinkingLevelOption>(DEFAULT_THINKING_LEVEL);
  const [currentModelOverride, setCurrentModelOverride] = useState<{
    provider: string;
    modelId: string;
  } | null>(null);
  const [pendingModel, setPendingModel] = useState<{
    provider: string;
    modelId: string;
  } | null>(null);
  // 默认关闭：Auto 只能由用户在这一场会话里显式选择，不从存储里「继承」到别的会话。
  const [autoRouting, setAutoRouting] = useState<boolean>(false);
  const [autoTargets, setAutoTargets] = useState<AutoRoutingTargets>({
    fast: null,
    strong: null,
  });
  /**
   * 场景档案的生效状态。私密场景下 `model` 是唯一允许的主模型，ChatSurface 据此
   * 把活跃会话也切过去 —— 只换新会话不换当前会话等于没做私密。
   */
  const [sceneState, setSceneState] = useState<{
    activeScene: SceneName;
    model: { provider: string; modelId: string } | null;
  }>({ activeScene: "normal", model: null });

  const loadTools = useCallback(async (sid: string) => {
    // 这一场会话上次是不是选了 Auto：只认它自己的键，新会话的先补进来。
    setAutoRouting(readAutoRouting(sid) || promotePendingAutoRouting(sid));
    try {
      const tools = await sendAgentCommand<ToolEntry[]>(sid, { type: "get_tools" });
      if (tools && sessionIdRef.current === sid) {
        setToolPreset(getPresetFromTools(tools));
      }
    } catch (e) {
      console.error("Failed to load tools:", e);
    }
  }, [sessionIdRef]);

  const handleModelChange = useCallback(
    async (provider: string, modelId: string) => {
      // "Auto" is a desktop-only pseudo model: routing happens per prompt, so
      // there is no provider/model to send to pi here.
      const sid = sessionIdRef.current;
      if (provider === "auto") {
        setAutoRouting(true);
        persistAutoRouting(sid, true);
        return;
      }
      setAutoRouting(false);
      persistAutoRouting(sid, false);
      if (!sid) {
        setNewSessionModelState({ provider, modelId });
        return;
      }
      try {
        await sendAgentCommand(sid, { type: "set_model", provider, modelId });
        setCurrentModelOverride({ provider, modelId });
      } catch (e) {
        console.error("Failed to set model:", e);
        // 静默失败就是「点了没反应」：必须让用户看到原因（Provider 地址不通、
        // 模型未注册等），否则会一直以为是自己没点中。
        onModelChangeError?.(`切换模型失败：${e instanceof Error ? e.message : String(e)}`);
      }
    },
    [sessionIdRef, onModelChangeError]
  );

  /** Pick fast/strong for one prompt (used by handleSend when Auto is active). */
  const resolveAutoModelForPrompt = useCallback(
    (message: string, hasImages: boolean, contextChars = 0) => {
      const tier = classifyPromptComplexity(message, hasImages, contextChars);
      return resolveAutoModel(autoTargets, tier);
    },
    [autoTargets],
  );

  /** 用户手动改过档位后，异步读回的设置不再覆盖它。 */
  const thinkingTouchedRef = useRef(false);

  const handleThinkingLevelChange = useCallback(async (level: ThinkingLevelOption) => {
    thinkingTouchedRef.current = true;
    setThinkingLevel(level);
    if (level === "auto") return;
    const sid = sessionIdRef.current;
    if (!sid) return;
    try {
      await sendAgentCommand(sid, { type: "set_thinking_level", level });
    } catch (e) {
      console.error("Failed to set thinking level:", e);
    }
  }, [sessionIdRef]);

  const handleToolPresetChange = useCallback(
    async (preset: "none" | "default" | "full") => {
      const toolNames =
        preset === "none" ? PRESET_NONE : preset === "default" ? PRESET_DEFAULT : PRESET_FULL;
      setToolPreset(preset);
      const sid = sessionIdRef.current;
      if (!sid) return;
      try {
        await sendAgentCommand(sid, { type: "set_tools", toolNames });
      } catch (e) {
        console.error("Failed to set tools:", e);
      }
    },
    [sessionIdRef]
  );

  /**
   * 新会话的思考档位跟随「常规设置 · 默认思考等级」（pi settings.json 的
   * defaultThinkingLevel）。不读这一项就会变成：设置里改成高，新会话却按
   * 内置的均衡跑 —— 双源。读取失败保持 DEFAULT_THINKING_LEVEL（均衡）。
   */
  useEffect(() => {
    if (!isNew) return;
    let cancelled = false;
    void fetch("/api/settings")
      .then((res) => (res.ok ? res.json() : null))
      .then((settings: { defaultThinkingLevel?: string } | null) => {
        const level = settings?.defaultThinkingLevel;
        if (cancelled || thinkingTouchedRef.current) return;
        if (isThinkingLevelOption(level)) setThinkingLevel(level);
      })
      .catch(() => {
        // 设置读不到就沿用默认档位，不要因此中断会话。
      });
    return () => {
      cancelled = true;
    };
  }, [isNew]);

  useEffect(() => {
    // 模型配置变更（ModelsConfig / 切 provider）会 bump modelsRefreshKey，
    // 只有这时才丢掉缓存。
    if (modelsCacheKey !== modelsRefreshKey) {
      modelsCacheKey = modelsRefreshKey;
      invalidateModelsCache();
    }
    let cancelled = false;
    void fetchModelsPayload().then((d) => {
      if (cancelled || !d) return;
      setModelNames(d.models);
      if (d.autoRouting) setAutoTargets(d.autoRouting);
      setSceneState({
        activeScene: d.activeScene === "private" ? "private" : "normal",
        model: d.defaultModel ?? null,
      });
      if (d.thinkingLevels) setModelThinkingLevels(d.thinkingLevels);
      if (d.thinkingLevelMaps) setModelThinkingLevelMaps(d.thinkingLevelMaps);
      if (d.modelList) {
        setModelList(d.modelList);
        if (isNew && d.modelList.length > 0) {
          const def = d.defaultModel;
          const match =
            def && d.modelList.find((m) => m.id === def.modelId && m.provider === def.provider);
          const selected = match
            ? { provider: match.provider, modelId: match.id }
            : { provider: d.modelList[0].provider, modelId: d.modelList[0].id };
          setNewSessionModelState(selected);
        }
      }
    });
    return () => {
      cancelled = true;
    };
  }, [isNew, modelsRefreshKey]);

  return {
    modelNames,
    modelList,
    modelThinkingLevels,
    modelThinkingLevelMaps,
    newSessionModel,
    toolPreset,
    setToolPreset,
    thinkingLevel,
    setThinkingLevel,
    currentModelOverride,
    setCurrentModelOverride,
    autoRouting,
    autoTargets,
    sceneState,
    resolveAutoModelForPrompt,
    pendingModel,
    setPendingModel,
    loadTools,
    handleModelChange,
    handleThinkingLevelChange,
    handleToolPresetChange,
  };
}
