"use client";

import type { TranslationKey } from "@/lib/i18n";
import { useI18n } from "./I18nProvider";

import { useCallback, useEffect, useRef, useState } from "react";
import {
  Bot,
  ChevronLeft,
  FileCode,
  GitBranch,
  Globe,
  Network,
  PanelRightClose,
  Puzzle,
  Radar,
  Server,
  SquareTerminal,
  Terminal,
  Users,
} from "lucide-react";
import { FileExplorer } from "./FileExplorer";
import { BrowserPanel } from "./BrowserPanel";
import { FloatingFileViewer, type FloatingFileTarget } from "./FloatingFileViewer";
import { GitPanel } from "./GitPanel";
import { ProcessPanel } from "./ProcessPanel";
import { BgTaskPanel } from "./BgTaskPanel";
import { TerminalPanel } from "./TerminalPanel";
import { AgentRailPanel, type AgentRailDoneEvent } from "./AgentRailPanel";
import { HerdrPanel } from "./HerdrPanel";
import { FabricPanel } from "./FabricPanel";
import { PluginPanel } from "./PluginPanel";
import { OrchestratorPanel } from "./OrchestratorPanel";
import { WatchdogPanel, WatchdogTabBadge } from "./watchdog/WatchdogPanel";


type PanelTab =
  | "files"
  | "git"
  | "browser"
  | "processes"
  | "terminal"
  | "monitor"
  | "agents"
  | "fleet"
  | "fabric"
  | "orchestrator"
  | "plugins";

/** 主标签：文件 / Git / 浏览器 / 进程 / 终端 / 舰队 / 编排。
 *  「插件」与「Agents」已迁移到左侧边栏底部工具栏，但仍然通过
 *  `piforge:panel-tab` 事件在此面板渲染（见 HIDDEN_TAB_LABELS）。 */
const PANEL_TABS = [
  { id: "files" as const, labelKey: "tab.files" as const, Icon: FileCode },
  { id: "git" as const, labelKey: "tab.git" as const, Icon: GitBranch },
  { id: "browser" as const, labelKey: "tab.browser" as const, Icon: Globe },
  { id: "processes" as const, labelKey: "tab.processes" as const, Icon: Terminal },
  { id: "terminal" as const, labelKey: "tab.terminal" as const, Icon: SquareTerminal },
  { id: "monitor" as const, labelKey: "tab.monitor" as const, Icon: Radar },
  { id: "fleet" as const, labelKey: "tab.fleet" as const, Icon: Users },
  { id: "fabric" as const, labelKey: "tab.fabric" as const, Icon: Server },
  { id: "orchestrator" as const, labelKey: "tab.orchestrator" as const, Icon: Network },
];

/** 从侧边栏进入、但不在标签栏常驻的视图。 */
const HIDDEN_TAB_LABELS: Partial<Record<PanelTab, { labelKey: TranslationKey; Icon: typeof Bot }>> = {
  agents: { labelKey: "tab.agents", Icon: Bot },
  plugins: { labelKey: "tab.plugins", Icon: Puzzle },
};

export function FilePanel({
  cwd,
  openFile,
  gitOpenSignal = 0,
  explorerRefreshKey = 0,
  viewerRefreshKey = 0,
  fileReveal = null,
  onRevealInTree,
  onOpenFile,
  onOpenDiff,
  onCloseFile,
  onCollapse,
  sessionId,
  onOpenSession,
  onAgentDone,
}: {
  cwd: string | null;
  openFile: FloatingFileTarget | null;
  /** Incremented by the chat status bar to reveal the Git tab. */
  gitOpenSignal?: number;
  /** Bumped on every active-tab change so the file tree re-reads its cwd. */
  explorerRefreshKey?: number;
  /** Bumped after an external write so the floating viewer refetches. */
  viewerRefreshKey?: number;
  /** 聊天里的文件链接：把文件树展开到该文件（nonce 保证重复点击也生效）。 */
  fileReveal?: { path: string; nonce: number } | null;
  /** 浮层「在树中定位」：收起浮层，只保留树里的定位。 */
  onRevealInTree?: (filePath: string) => void;
  onOpenFile?: (filePath: string, fileName: string, line?: number) => void;
  onOpenDiff?: (filePath: string, fileName: string) => void;
  onCloseFile?: () => void;
  onCollapse?: () => void;
  /** 当前会话 id：Agents 面板只显示本会话派生的临时子 Agent。 */
  sessionId?: string | null;
  /** 点 Agents 卡片：切到派生它的那个会话。 */
  onOpenSession?: (sessionId: string) => void;
  /** 子 Agent 进入终态：交给 Workbench 弹右下角完成卡片。 */
  onAgentDone?: (event: AgentRailDoneEvent) => void;
}) {
  const { t } = useI18n();
  const [tab, setTab] = useState<PanelTab>("files");
  /** setTab 的最新值（事件回调里读，避免闭包里的旧 tab）。 */
  const tabRef = useRef<PanelTab>("files");
  tabRef.current = tab;
  /** 用户正在看的文件：它比 Agent 的自动揭示（浏览器/插件）优先。 */
  const openFileRef = useRef<FloatingFileTarget | null>(openFile);
  openFileRef.current = openFile;
  /**
   * Agent 调浏览器会把面板顶到 browser 视图：这里记住「用户原来的视图」，
   * 等这轮任务结束（piforge:agent-idle）再还回去，别让文件树/已打开文件凭空消失。
   */
  const agentRevealRef = useRef<{ previous: PanelTab; userTookOver: boolean } | null>(null);
  /** bash 正在执行：只在终端图标上亮一个小绿点，不抢当前视图。 */
  const [terminalRunning, setTerminalRunning] = useState(false);
  // 内容区极窄时给一个折叠提示（垂直图标栏永远保留）
  const contentRef = useRef<HTMLDivElement>(null);
  const [contentWidth, setContentWidth] = useState(0);
  useEffect(() => {
    const el = contentRef.current;
    if (!el || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver((entries) => {
      setContentWidth(entries[0]?.contentRect.width ?? el.clientWidth);
    });
    observer.observe(el);
    return () => observer.disconnect();
  }, []);
  const contentTooNarrow = contentWidth > 0 && contentWidth < 180;

  /** 用户亲手点的标签：浏览器一旦被手动打开，就不再自动还回去。 */
  const selectTab = useCallback((next: PanelTab) => {
    if (next === "browser" && agentRevealRef.current) {
      agentRevealRef.current.userTookOver = true;
    }
    setTab(next);
  }, []);

  // 「插件 / Agents」是二级视图：进入时隐藏 Tab 栏，返回时回到进来之前的标签。
  const hiddenView = HIDDEN_TAB_LABELS[tab] ?? null;
  const lastPrimaryTabRef = useRef<PanelTab>("files");
  useEffect(() => {
    // 只在主标签上记录落点；进入二级视图时保持「从哪里来」
    if (!hiddenView) lastPrimaryTabRef.current = tab;
  }, [tab, hiddenView]);

  // Chat file links and tree clicks must always surface in the Files tab,
  // without touching the chat surface. 打开文件同时清掉「Agent 揭示」记录，
  // 否则任务结束时 restoreAfterAgent 可能把用户刚打开的视图又还回去。
  useEffect(() => {
    if (!openFile) return;
    agentRevealRef.current = null;
    setTab("files");
  }, [openFile]);

  // The chat status bar's "Git Diff" button focuses the dedicated Git tab.
  useEffect(() => {
    if (gitOpenSignal > 0) setTab("git");
  }, [gitOpenSignal]);

  // 文件链接定位：先把视图切到「文件」，定位本身由 FileExplorer 完成。
  const fileRevealNonce = fileReveal?.nonce ?? 0;
  useEffect(() => {
    if (fileRevealNonce > 0) setTab("files");
  }, [fileRevealNonce]);

  // The agent navigating the built-in browser should be visible, not hidden
  // behind whichever tab the user is currently on.
  useEffect(() => {
    const revealBrowser = () => {
      // 用户已经点开了文件：文件优先，别在对话过程中把视图抢走。
      if (openFileRef.current) return;
      if (tabRef.current === "browser") return;
      agentRevealRef.current = { previous: tabRef.current, userTookOver: false };
      setTab("browser");
    };
    // 任务结束：Agent 用完浏览器就把视图还给用户，不长期霸占右栏。
    const restoreAfterAgent = () => {
      const saved = agentRevealRef.current;
      agentRevealRef.current = null;
      if (!saved || saved.userTookOver) return;
      if (tabRef.current !== "browser") return;
      setTab(saved.previous);
    };
    window.addEventListener("piforge:browser-open", revealBrowser);
    window.addEventListener("piforge:agent-idle", restoreAfterAgent);
    return () => {
      window.removeEventListener("piforge:browser-open", revealBrowser);
      window.removeEventListener("piforge:agent-idle", restoreAfterAgent);
    };
  }, []);

  // The spawn_agent tool card links here.
  useEffect(() => {
    const revealAgents = () => setTab("agents");
    window.addEventListener("piforge:agents-open", revealAgents);
    return () => window.removeEventListener("piforge:agents-open", revealAgents);
  }, []);

  // 左侧边栏底部工具栏（插件 / Agents）通过这个事件切换面板标签。
  useEffect(() => {
    const onPanelTab = (event: Event) => {
      const detail = (event as CustomEvent<PanelTab>).detail;
      const all: string[] = [...PANEL_TABS.map((t) => t.id), ...Object.keys(HIDDEN_TAB_LABELS)];
      if (typeof detail === "string" && all.includes(detail)) setTab(detail as PanelTab);
    };
    window.addEventListener("piforge:panel-tab", onPanelTab);
    return () => window.removeEventListener("piforge:panel-tab", onPanelTab);
  }, []);

  // bash 执行中：终端图标右上角常驻小绿点（不自动切 Tab）。
  useEffect(() => {
    const onTerminalRunning = (event: Event) => {
      setTerminalRunning(Boolean((event as CustomEvent).detail));
    };
    window.addEventListener("piforge:terminal-running", onTerminalRunning);
    return () => window.removeEventListener("piforge:terminal-running", onTerminalRunning);
  }, []);

  const handleOpenFile = useCallback(
    (filePath: string, fileName: string, line?: number) => {
      setTab("files");
      onOpenFile?.(filePath, fileName, line);
    },
    [onOpenFile],
  );

  const handleOpenDiff = useCallback(
    (filePath: string, fileName: string) => {
      setTab("files");
      onOpenDiff?.(filePath, fileName);
    },
    [onOpenDiff],
  );

  // A screenshot needs the guest surface painted. When the agent asks for one
  // from another tab, briefly switch to the Browser tab and restore afterwards.
  const revealForCapture = useCallback(async (): Promise<(() => void) | undefined> => {
    if (tab === "browser") return undefined;
    const previous = tab;
    setTab("browser");
    // Give the webview a couple of frames to lay out and repaint.
    await new Promise((resolve) => setTimeout(resolve, 260));
    return () => setTab(previous);
  }, [tab]);


  return (
    <aside className="flex h-full min-h-0 w-full shrink-0 border-l border-gray-200/60 bg-[#F5F5F7]">
      {/* ---- 垂直活动栏（Activity Bar）：固定 44px，永不随内容滚动 ---- */}
      <nav
        aria-label={t("panel.label")}
        className="flex h-full w-11 shrink-0 flex-col items-center gap-0.5 border-r border-gray-200/60 bg-[#F5F5F7] py-1"
      >
        {/* 收起面板：固定在活动栏最顶端，样式/尺寸与其它图标一致 */}
        <button
          type="button"
          onClick={onCollapse}
          aria-label={t("panel.collapse")}
          title={t("panel.collapse")}
          className="mb-1 flex h-8 w-8 shrink-0 items-center justify-center rounded-md text-ink-faint transition-colors duration-150 hover:bg-[#ECECEF] hover:text-ink"
        >
          <PanelRightClose size={13} strokeWidth={1.75} aria-hidden="true" />
        </button>
        <div className="mb-0.5 w-7 border-t border-gray-200/70" aria-hidden="true" />

        {PANEL_TABS.map(({ id, labelKey, Icon }) => {
          const selected = tab === id;
          return (
            <button
              key={id}
              type="button"
              title={t(labelKey)}
              aria-label={t(labelKey)}
              aria-current={selected ? "page" : undefined}
              onClick={() => selectTab(id)}
              className={`relative flex h-9 w-9 shrink-0 items-center justify-center rounded-md transition-colors duration-150 ${
                selected
                  ? "bg-[#E8EFFB] text-accent-strong"
                  : "text-ink-muted hover:bg-[#ECECEF] hover:text-ink"
              }`}
            >
              {/* 激活指示：图标左侧蓝色竖条 */}
              {selected && (
                <span
                  aria-hidden="true"
                  className="absolute -left-1 top-1.5 bottom-1.5 w-[2px] rounded-full bg-accent"
                />
              )}
              {id === "terminal" && terminalRunning && (
                <span
                  aria-hidden="true"
                  /* 静态绿点：`animate-pulse` 是无限循环动画，只要终端在跑，
                     合成器就要一直重绘这个 tab（tab 栏常驻）。用静态点 + 颜色
                     表达"有进程在跑"，零动画开销。 */
                  className="absolute right-0.5 top-0.5 h-1.5 w-1.5 rounded-full bg-[#22c55e]"
                />
              )}
              {id === "monitor" && <WatchdogTabBadge sessionId={sessionId ?? null} />}
              <Icon size={15} strokeWidth={1.9} aria-hidden="true" />
            </button>
          );
        })}

        {/* 次要视图（插件 / Agents）：同样只占图标栏宽度，内容在右侧区域渲染 */}
        <div className="mt-1 w-7 border-t border-gray-200/70" aria-hidden="true" />
        {(["plugins", "agents"] as const).map((id) => {
          const { labelKey, Icon } = HIDDEN_TAB_LABELS[id]!;
          const selected = tab === id;
          return (
            <button
              key={id}
              type="button"
              title={t(labelKey)}
              aria-label={t(labelKey)}
              aria-current={selected ? "page" : undefined}
              onClick={() => selectTab(id)}
              className={`relative flex h-9 w-9 shrink-0 items-center justify-center rounded-md transition-colors duration-150 ${
                selected
                  ? "bg-[#E8EFFB] text-accent-strong"
                  : "text-ink-muted hover:bg-[#ECECEF] hover:text-ink"
              }`}
            >
              {selected && (
                <span
                  aria-hidden="true"
                  className="absolute -left-1 top-1.5 bottom-1.5 w-[2px] rounded-full bg-accent"
                />
              )}
              <Icon size={15} strokeWidth={1.9} aria-hidden="true" />
            </button>
          );
        })}

      </nav>

      {/* ---- 内容区 ---- */}
      <div ref={contentRef} className="flex min-h-0 min-w-0 flex-1 flex-col">
        {hiddenView && (
          <div className="flex h-9 shrink-0 items-center justify-between border-b border-gray-200/60 px-2">
            <div className="flex min-w-0 items-center gap-1.5 text-[11px] font-medium text-ink">
              <hiddenView.Icon size={13} strokeWidth={1.9} aria-hidden="true" className="shrink-0 text-accent-strong" />
              <span className="truncate">{t(hiddenView.labelKey)}</span>
            </div>
            <button
              type="button"
              onClick={() => setTab(lastPrimaryTabRef.current)}
              title={t("panel.back")}
              aria-label={t("panel.back")}
              className="flex shrink-0 items-center gap-1 rounded-md px-1.5 py-0.5 text-[11px] text-ink-muted transition-colors duration-150 hover:bg-[#ECECEF] hover:text-ink"
            >
              <ChevronLeft size={12} strokeWidth={2} aria-hidden="true" />
              {t("panel.backShort")}
            </button>
          </div>
        )}

        {contentTooNarrow && (
          <div className="shrink-0 border-b border-gray-200/60 bg-white/70 px-2 py-1 text-[10.5px] leading-relaxed text-ink-faint">
            {t("panel.narrowHint")}
            <button
              type="button"
              onClick={onCollapse}
              className="ml-0.5 underline decoration-dotted underline-offset-2 hover:text-ink"
            >
              {t("panel.collapseAction")}
            </button>
          </div>
        )}

      <div className="relative min-h-0 flex-1 overflow-hidden">
        {/* Files 也必须常驻（和 Git 一样）：Agent 调浏览器会切走 tab，
            卸载就会丢掉已打开的文件、树的滚动位置等状态。 */}
        <div className={tab === "files" ? "relative h-full" : "hidden"}>
          <>
            <div className="h-full overflow-y-auto py-1">
              {cwd ? (
                <FileExplorer
                  key={cwd}
                  cwd={cwd}
                  refreshKey={explorerRefreshKey}
                  reveal={fileReveal}
                  onOpenFile={handleOpenFile}
                  onOpenDiff={handleOpenDiff}
                />
              ) : (
                <p className="px-3 py-2 text-[11px] text-ink-faint">{t("panel.noProject")}</p>
              )}
            </div>
            {openFile ? (
              <FloatingFileViewer
                target={openFile}
                cwd={cwd}
                refreshKey={viewerRefreshKey}
                onRevealInTree={onRevealInTree}
                onClose={() => onCloseFile?.()}
              />
            ) : null}
          </>
        </div>

        {/* Git stays mounted so its list/diff state survives tab switches. */}
        <div className={tab === "git" ? "h-full" : "hidden"}>
          <GitPanel cwd={cwd} active={tab === "git"} refreshKey={explorerRefreshKey} />
        </div>

        {/*
          The browser panel stays mounted so Main can position its
          WebContentsView from the placeholder rect; visibility is switched by
          the active tab, and the view itself lives in Electron Main.
        */}
        <div className={tab === "browser" ? "h-full" : "hidden"}>
          <BrowserPanel
            active={tab === "browser"}
            onBeforeCapture={revealForCapture}
          />
        </div>

        {tab === "processes" && (
          <div className="h-full overflow-y-auto py-1">
            {/* 后台任务（bg_task）在上：agent 派的活比长驻进程更常看。 */}
            <BgTaskPanel
              cwd={cwd}
              active={tab === "processes"}
              {...(onOpenFile ? { onOpenFile } : {})}
            />
            <ProcessPanel />
          </div>
        )}

        {tab === "agents" && (
          <div className="h-full overflow-hidden">
            <AgentRailPanel
              activeCwd={cwd}
              activeSessionId={sessionId ?? null}
              onOpenSession={onOpenSession ?? (() => undefined)}
              {...(onAgentDone ? { onAgentDone } : {})}
            />
          </div>
        )}

        {tab === "fleet" && (
          <div className="h-full overflow-y-auto py-1">
            <HerdrPanel cwd={cwd} />
          </div>
        )}

        {tab === "fabric" && (
          <div className="h-full min-h-0">
            <FabricPanel />
          </div>
        )}

        {tab === "orchestrator" && (
          <div className="h-full overflow-y-auto py-1">
            <OrchestratorPanel cwd={cwd} />
          </div>
        )}

        {tab === "plugins" && (
          <div className="h-full">
            <PluginPanel />
          </div>
        )}

        {tab === "terminal" && (
          <div className="h-full">
            <TerminalPanel />
          </div>
        )}

        {tab === "monitor" && (
          <div className="h-full">
            <WatchdogPanel sessionId={sessionId ?? null} />
          </div>
        )}
        </div>
      </div>
    </aside>
  );
}

export default FilePanel;
