"use client";

/**
 * 跨机机器面板（Fabric）：连线视图。
 *
 * 交互只有三步：点自己的头像 -> 看到局域网里的机器 -> 点其中一台。
 * 面板里没有任何文本输入：地址/端口/公钥/SAS 全部消失，鉴权靠「两端头像必须是同一张图」。
 * 手动填地址只在「扫了 8 秒什么都没扫到」时折出来，是兜底而不是主路径。
 *
 * 所有业务判断（在线阈值、档位措辞、剩余时间）都在服务端的 fabric-view 里算好，
 * 这里只负责画 —— 组件自己再算一遍，就会和调度看到不一样的状态。
 */
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Loader2, Pin, PinOff, RefreshCw, Radar, Trash2, Wifi, WifiOff, X } from "lucide-react";
import { avatarForNodeId } from "../contract/fabric-avatar";
import { useI18n } from "./I18nProvider";
import {
  FabricInboundCard,
  FabricTaskCard,
  type FabricInboundRow,
  type FabricTaskRow,
} from "./FabricTaskCard";
import type { TranslationKey } from "../lib/i18n/dictionaries";

interface PeerRow {
  nodeId: string;
  shortId: string;
  name: string;
  endpoint: string;
  grantsLabel: string;
  labels: string[];
  appVersion: string;
  online: boolean;
  queueDepth: number | null;
  lastSeen: string;
}

/** 默认展开几条：一整天的台账全铺开，会把「机器」那段挤到屏幕外。 */
const TASK_PAGE = 5;

const GROUP_KEYS: Record<FabricTaskRow["group"], TranslationKey> = {
  attention: "fabric.groups.attention",
  active: "fabric.groups.active",
  ended: "fabric.groups.ended",
};

/** 计数胶囊：颜色跟着分组的紧急程度走，扫一眼就知道哪组需要人。 */
const GROUP_PILL: Record<FabricTaskRow["group"], string> = {
  attention: "bg-[#FBF1E0] text-[#8A5E17]",
  active: "bg-[#E8EEF9] text-[#26497F]",
  ended: "bg-[#F0F0F3] text-[#5A6070]",
};


interface PairRequestRow {
  nodeId: string;
  name: string;
  address: string;
  port?: number;
  sas: string;
}

interface NearbyRow {
  nodeId: string;
  shortId: string;
  tcpPort: number;
  appVersion: string;
  address: string;
}

interface FabricPayload {
  inboundRequests: PairRequestRow[];
  outboundRequests: PairRequestRow[];
  deniedRequests: string[];
  nodeId: string;
  publicKey: string;
  displayName: string;
  port: number;
  discoverable: boolean;
  discoveryTargets: string[];
  peers: PeerRow[];
  tasks: FabricTaskRow[];
  /** 本机正在替别人跑的任务：单独一段，和「我派的」不混。 */
  inboundTasks: FabricInboundRow[];
  summary: { online: number; peers: number; running: number; needsAttention: number };
}

/** 扫多久还没结果就露出「手动填地址」：4 轮（2 秒一轮）足够把 UDP 丢包排除掉。 */
const SCAN_GIVE_UP_MS = 8_000;
const SCAN_INTERVAL_MS = 2_000;
const PIN_STORAGE_KEY = "piforge.fabric.pin";

/**
 * 头像：nodeId 派生的确定性图形，圆内 5×5 点阵。
 * 分量大小两个尺寸都画同一份 cells —— 两端比图就是比指纹。
 */
function AvatarBubble({ nodeId, size = 24 }: { nodeId: string; size?: number }) {
  const avatar = avatarForNodeId(nodeId);
  const color = `hsl(${avatar.hue} 58% 42%)`;
  return (
    <span
      className="inline-flex shrink-0 overflow-hidden rounded-full ring-1 ring-black/10"
      style={{ width: size, height: size, backgroundColor: `hsl(${avatar.hue} 60% 95%)` }}
      aria-hidden="true"
    >
      <svg width={size} height={size} viewBox="0 0 5 5">
        {avatar.cells.map((on, index) =>
          on ? (
            <rect
              key={index}
              x={index % 5}
              y={Math.floor(index / 5)}
              width={1}
              height={1}
              fill={color}
            />
          ) : null,
        )}
      </svg>
    </span>
  );
}

export function FabricPanel() {
  const { t } = useI18n();
  const [data, setData] = useState<FabricPayload | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [open, setOpen] = useState(false);
  const [nearby, setNearby] = useState<NearbyRow[]>([]);
  const [scanning, setScanning] = useState(false);
  const [scanElapsed, setScanElapsed] = useState(0);
  const [manual, setManual] = useState({ address: "", port: "7788" });
  const [targetInput, setTargetInput] = useState("");
  const [pin, setPin] = useState<string | null>(null);
  /** 取消配对要按两次：这是面板里唯一不可撤销的动作（撤销 = 重新配对）。 */
  const [armedUnpair, setArmedUnpair] = useState<string | null>(null);
  const dialogRef = useRef<HTMLDivElement | null>(null);
  /** 「手动填地址」默认收起；扫不到时就替用户展开。 */
  const [manualOpen, setManualOpen] = useState(false);

  const scanStartedAt = useRef<number>(0);
  const [showAllTasks, setShowAllTasks] = useState(false);

  /** 排序在视图模型里定死，这里只做截断与分组标题。 */
  const visibleGroups = useMemo(() => {
    const tasks = data?.tasks ?? [];
    const limited = showAllTasks ? tasks : tasks.slice(0, TASK_PAGE);
    const groups: { group: FabricTaskRow["group"]; rows: FabricTaskRow[] }[] = [];
    for (const task of limited) {
      const last = groups[groups.length - 1];
      if (last && last.group === task.group) last.rows.push(task);
      else groups.push({ group: task.group, rows: [task] });
    }
    return groups;
  }, [data, showAllTasks]);

  const load = useCallback(async () => {
    try {
      const res = await fetch("/api/fabric", { cache: "no-store" });
      // GET /api/fabric 直接返回快照本身（不是 { fabric } 信封），见 app/api/fabric/route.ts。
      const json = (await res.json()) as FabricPayload;
      if (!res.ok || typeof json.nodeId !== "string" || !Array.isArray(json.peers)) {
        throw new Error(t("fabric.loadFailed"));
      }
      setData(json);
      setError(null);
    } catch (caught) {
      setError(caught instanceof Error ? caught.message : String(caught));
    }
  }, [t]);

  useEffect(() => {
    void load();
    // 兜底轮询：SSE 断了也不至于看不到对端状态。
    const timer = setInterval(() => void load(), 15_000);
    return () => clearInterval(timer);
  }, [load]);

  useEffect(() => {
    // 有人敲门要配对时后端会推 fleet.changed：收到就立刻刷新，不等轮询。
    if (typeof EventSource === "undefined") return;
    const source = new EventSource("/api/fleet/events");
    const refresh = () => void load();
    source.addEventListener("message", refresh);
    return () => {
      source.removeEventListener("message", refresh);
      source.close();
    };
  }, [load]);

  useEffect(() => {
    // 台账一变就推 fabric.changed：点完「派出」，右侧立刻出现一行，不靠 15 秒轮询。
    if (typeof EventSource === "undefined") return;
    const source = new EventSource("/api/fabric/events");
    const refresh = () => void load();
    source.addEventListener("message", refresh);
    return () => {
      source.removeEventListener("message", refresh);
      source.close();
    };
  }, [load]);

  useEffect(() => {
    // 「钉住」是人对机器的判断，机器看不到，所以存在本地、跨会话记住。
    try {
      setPin(window.localStorage.getItem(PIN_STORAGE_KEY));
    } catch {
      setPin(null);
    }
  }, []);

  const act = useCallback(
    async (action: string, body: Record<string, unknown> = {}) => {
      setBusy(action);
      setError(null);
      try {
        const res = await fetch("/api/fabric", {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ action, ...body }),
        });
        if (!res.ok) {
          const detail = (await res.json().catch(() => ({}))) as { error?: unknown };
          throw new Error(typeof detail.error === "string" ? detail.error : `${action} failed`);
        }
        await load();
        return true;
      } catch (caught) {
        setError(caught instanceof Error ? caught.message : String(caught));
        return false;
      } finally {
        setBusy(null);
      }
    },
    [load],
  );

  /** 扫一圈：开浮层时立刻扫，之后每 2 秒一轮；关掉浮层就停（不常驻广播）。 */
  const scan = useCallback(async () => {
    setScanning(true);
    try {
      const res = await fetch("/api/fabric", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ action: "fabric.scan", force: true }),
      });
      if (!res.ok) return;
      const payload = (await res.json()) as { devices?: NearbyRow[] };
      const paired = new Set((data?.peers ?? []).map((peer) => peer.nodeId));
      setNearby((payload.devices ?? []).filter((device) => !paired.has(device.nodeId)));
    } catch {
      // 扫描失败不弹错：UI 上有「扫不到」的兜底文案，比一个红条更有用。
    } finally {
      setScanning(false);
    }
  }, [data?.peers]);

  useEffect(() => {
    // 浮层是模态的：Esc 与点遮罩都要能关，否则「关即停扫描」就没法验证。
    if (!open) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") setOpen(false);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [open]);

  useEffect(() => {
    if (!open) return;
    scanStartedAt.current = Date.now();
    setScanElapsed(0);
    void scan();
    const scanTimer = setInterval(() => void scan(), SCAN_INTERVAL_MS);
    const clock = setInterval(() => setScanElapsed(Date.now() - scanStartedAt.current), 1_000);
    return () => {
      clearInterval(scanTimer);
      clearInterval(clock);
      setNearby([]);
      setScanning(false);
    };
  }, [open, scan]);

  // 弹窗开着时：Esc 能关，焦点要收进来。遮罩挡住了后面的面板，但键盘焦点还留在
  // 触发按钮上，Tab 会一个个跑到遮罩底下那些看不见的控件里去。
  useEffect(() => {
    if (!open) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") setOpen(false);
    };
    window.addEventListener("keydown", onKeyDown);
    dialogRef.current?.focus();
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [open]);

  /** 扫了 8 秒还没结果才露出手动填地址：这是兜底，不是主路径。 */
  const showManual = open && nearby.length === 0 && scanElapsed >= SCAN_GIVE_UP_MS;

  useEffect(() => {
    if (showManual) setManualOpen(true);
  }, [showManual]);

  const togglePin = useCallback((nodeId: string) => {
    setPin((current) => {
      const next = current === nodeId ? null : nodeId;
      try {
        if (next) window.localStorage.setItem(PIN_STORAGE_KEY, next);
        else window.localStorage.removeItem(PIN_STORAGE_KEY);
      } catch {
        // 存不下就只在本会话里钉住，不影响派活。
      }
      return next;
    });
  }, []);

  /**
   * 机器状态的文案与配色只在这里定义。
   *
   * 面板卡片和浮层摘要渲染的是同一份 peers，字段顺序也固定为
   * 「头像 → 名称 → #短id → 状态 → 地址 → 档位 → 标签 → 版本 → 上次在线」，
   * 各写一套的结果就是过两个月两处对不上。
   */
  const peerStatus = (peer: PeerRow): { label: string; tone: string } => ({
    label: peer.online ? t("fabric.online") : t("fabric.offline"),
    tone: peer.online ? "text-[#2F7A55]" : "text-ink-faint",
  });

  const summary = data?.summary;

  return (
    <div className="relative flex h-full min-h-0 flex-col gap-3 overflow-auto p-3 text-[12px]">
      <header className="flex flex-wrap items-center gap-2">
        <button
          type="button"
          onClick={() => setOpen((current) => !current)}
          aria-label={t("fabric.connect")}
          title={t("fabric.connect")}
          className="flex items-center gap-1.5 rounded-full border border-gray-200 px-1.5 py-0.5 hover:bg-[#ECECEF]"
        >
          {data ? <AvatarBubble nodeId={data.nodeId} size={22} /> : <Radar size={16} />}
          <span className="text-ink">#{data ? data.nodeId.slice(0, 6) : "------"}</span>
          <Radar size={13} className="text-accent" />
        </button>
        {summary && (
          <span className="text-ink-muted">
            {t("fabric.summary")
              .replace("{online}", String(summary.online))
              .replace("{peers}", String(summary.peers))
              .replace("{running}", String(summary.running))
              .replace("{attention}", String(summary.needsAttention))}
          </span>
        )}
        <span className="ml-auto flex items-center gap-1">
          <label
            className="flex items-center gap-1 text-ink-muted"
            title={t("fabric.discoverableHint")}
          >
            <input
              type="checkbox"
              // 快照没拿到时不猜：绝不能显示「已开」。默认勾上会让用户以为开着，
              // 一次点击反而把真正的开关推成关闭（SBF3 不再应答）。
              checked={data?.discoverable === true}
              onChange={(event) => void act("fabric.setDiscoverable", { enabled: event.target.checked })}
              disabled={busy !== null || !data}
            />
            {t("fabric.discoverable")}
          </label>
          <button
            type="button"
            onClick={() => void act("fabric.reconcile")}
            disabled={busy !== null}
            className="flex items-center gap-1 rounded border border-gray-200 px-2 py-1 hover:bg-[#ECECEF] disabled:opacity-50"
          >
            {busy === "fabric.reconcile" ? <Loader2 size={12} className="animate-spin" /> : <RefreshCw size={12} />}
            {t("fabric.reconcile")}
          </button>
          <button
            type="button"
            onClick={() => void act("fabric.sweep")}
            disabled={busy !== null}
            className="flex items-center gap-1 rounded border border-gray-200 px-2 py-1 hover:bg-[#ECECEF] disabled:opacity-50"
          >
            {t("fabric.sweep")}
          </button>
        </span>
      </header>

      {error && <div className="rounded border border-[#B0443C]/40 bg-[#B0443C]/5 px-2 py-1 text-[#B0443C]">{error}</div>}

      {open && (
        <>
          <div
            className="fixed inset-0 z-40 bg-black/30"
            onClick={() => setOpen(false)}
            aria-hidden="true"
          />
          <div
            ref={dialogRef}
            role="dialog"
            // aria-modal 缺了它，这个 div 在无障碍树里被暴露成 window，读屏不会当对话框播报
            aria-modal="true"
            aria-label={t("fabric.connect")}
            tabIndex={-1}
            className="fixed left-1/2 top-[12%] z-50 flex max-h-[76vh] w-[24rem] max-w-[calc(100vw-1.5rem)] -translate-x-1/2 flex-col gap-2 overflow-auto rounded-lg border border-gray-200 bg-white p-3 text-[12px] shadow-xl outline-none"
          >
          <div className="flex items-center gap-2">
            <span className="font-medium text-ink">{t("fabric.nearby")}</span>
            <span className="flex items-center gap-1 text-ink-faint">
              {scanning && <Loader2 size={12} className="animate-spin" />}
              {scanning
                ? t("fabric.scanning")
                : t("fabric.nearbyCount").replace("{n}", String(nearby.length))}
            </span>
            <button
              type="button"
              onClick={() => setOpen(false)}
              className="ml-auto flex items-center gap-1 text-ink-faint hover:text-ink"
              aria-label={t("fabric.close")}
            >
              <X size={12} />
              {t("fabric.close")}
            </button>
          </div>
          {/* 两段式：已配对的永远在上面（离线也占位，灰掉且不可点），附近设备在下面。 */}
          <div className="mt-1 border-t border-gray-100 pt-1">
            <span className="font-medium text-ink">{t("fabric.title")}</span>
            {(data?.peers ?? []).length === 0 ? (
              <p className="text-ink-muted">{t("fabric.emptyHint")}</p>
            ) : (
              // 这里只做摘要：管理（钉住 / 取消配对 / 派活）都在右侧面板，两处都带按钮只会互相打架。
              <ul className="mt-1 flex flex-col gap-0.5">
                {data?.peers.map((peer) => (
                  <li key={peer.nodeId} className="flex items-center gap-1.5 text-ink-muted">
                    <AvatarBubble nodeId={peer.nodeId} size={16} />
                    <span className="text-ink">{peer.name}</span>
                    <span className="text-ink-faint">#{peer.shortId}</span>
                    <span className={peerStatus(peer).tone}>{peerStatus(peer).label}</span>
                    <span className="ml-auto truncate" title={peer.endpoint}>
                      {peer.endpoint}
                    </span>
                  </li>
                ))}
              </ul>
            )}
          </div>

          {nearby.length > 0 ? (
            <ul className="mt-1 flex flex-col gap-1">
              {nearby.map((device) => (
                <li key={device.nodeId}>
                  <button
                    type="button"
                    disabled={busy !== null}
                    onClick={() => void act("fabric.pairNearby", { nodeId: device.nodeId })}
                    className="flex w-full items-center gap-2 rounded border border-gray-200 bg-white px-2 py-1 text-left hover:bg-[#ECECEF] disabled:opacity-50"
                  >
                    <AvatarBubble nodeId={device.nodeId} size={24} />
                    <span className="text-ink-faint">#{device.shortId}</span>
                    <span className="text-ink-muted">
                      {device.address}:{device.tcpPort}
                    </span>
                    {device.appVersion && <span className="text-ink-faint">v{device.appVersion}</span>}
                    <span className="ml-auto text-accent">
                      {busy === "fabric.pairNearby" ? t("fabric.pairing") : t("fabric.pairRequest")}
                    </span>
                  </button>
                </li>
              ))}
            </ul>
          ) : (
            <p className="mt-1 text-ink-muted">{showManual ? t("fabric.scanEmpty") : t("fabric.scanning")}</p>
          )}
          {showManual && (
            <details className="mt-1" open={manualOpen} onToggle={(event) => setManualOpen(event.currentTarget.open)}>
              <summary className="cursor-pointer text-ink-faint">{t("fabric.manualFallback")}</summary>
              <div className="mt-1 flex flex-wrap items-center gap-1">
                <input
                  value={manual.address}
                  onChange={(event) => setManual({ ...manual, address: event.target.value })}
                  placeholder={t("fabric.pairAddress")}
                  className="min-w-[9rem] flex-1 rounded border border-gray-200 px-1.5 py-1"
                />
                <input
                  value={manual.port}
                  onChange={(event) => setManual({ ...manual, port: event.target.value })}
                  placeholder={t("fabric.port")}
                  className="w-16 rounded border border-gray-200 px-1.5 py-1"
                />
                <button
                  type="button"
                  disabled={busy !== null || !manual.address}
                  onClick={() =>
                    void act("fabric.requestPair", {
                      address: manual.address,
                      port: Number(manual.port),
                    })
                  }
                  className="rounded bg-accent px-2 py-1 text-white disabled:opacity-50"
                >
                  {busy === "fabric.requestPair" ? t("fabric.pairing") : t("fabric.pairRequest")}
                </button>
              </div>
            </details>
          )}
          {/* 跨网段/跨网：广播出不了路由器，这里填一次对方地址，扫描时单播点名。 */}
          <div className="mt-1 border-t border-gray-100 pt-1">
            <p className="mb-1 text-ink-muted">{t("fabric.discoveryTargetsHint")}</p>
            <div className="flex flex-wrap items-center gap-1">
              <input
                value={targetInput}
                onChange={(event) => setTargetInput(event.target.value)}
                placeholder={t("fabric.discoveryTargetPlaceholder")}
                title={t("fabric.discoveryTargetsHint")}
                className="min-w-[9rem] flex-1 rounded border border-gray-200 px-1.5 py-1"
              />
              <button
                type="button"
                disabled={busy !== null || !targetInput.trim()}
                onClick={async () => {
                  const next = [...(data?.discoveryTargets ?? []), targetInput.trim()];
                  if (await act("fabric.setDiscoveryTargets", { targets: next })) setTargetInput("");
                }}
                className="rounded border border-gray-200 px-2 py-1 hover:bg-[#ECECEF] disabled:opacity-50"
              >
                {t("fabric.discoveryTargetAdd")}
              </button>
            </div>
            {(data?.discoveryTargets.length ?? 0) > 0 && (
              <ul className="mt-1 flex flex-wrap gap-1">
                {(data?.discoveryTargets ?? []).map((target) => (
                  <li
                    key={target}
                    className="flex items-center gap-1 rounded-full border border-gray-200 px-1.5 py-0.5 text-ink-muted"
                  >
                    <span>{target}</span>
                    <button
                      type="button"
                      aria-label={`${t("fabric.discoveryTargetRemove")} ${target}`}
                      title={t("fabric.discoveryTargetRemove")}
                      disabled={busy !== null}
                      onClick={() =>
                        void act("fabric.setDiscoveryTargets", {
                          targets: (data?.discoveryTargets ?? []).filter((item) => item !== target),
                        })
                      }
                      className="text-ink-faint hover:text-[#B0443C] disabled:opacity-50"
                    >
                      ×
                    </button>
                  </li>
                ))}
              </ul>
            )}
          </div>
          {/* 等对方点允许的状态必须在浮层里可见：遮罩挡住了下面那排请求卡。 */}
          {(data?.outboundRequests.length ?? 0) > 0 && (
            <div className="mt-1 border-t border-gray-100 pt-1">
              {data?.outboundRequests.map((outgoing) => (
                <div key={outgoing.nodeId} className="flex items-center gap-2 py-0.5">
                  <AvatarBubble nodeId={outgoing.nodeId} size={20} />
                  <span className="text-ink">
                    {t("fabric.waitingApproval").replace("{shortId}", outgoing.nodeId.slice(0, 6))}
                  </span>
                </div>
              ))}
            </div>
          )}
          </div>
        </>
      )}

      {data && data.peers.length === 0 && !open && (
        <div className="rounded border border-dashed border-gray-200 px-2 py-3 text-center">
          <p className="text-ink-muted">{t("fabric.empty")}</p>
          <button
            type="button"
            onClick={() => setOpen(true)}
            className="mt-1.5 rounded bg-accent px-2.5 py-1 text-white hover:opacity-90"
          >
            {t("fabric.connect")}
          </button>
        </div>
      )}

      {data?.inboundRequests.map((incoming) => (
        <div
          key={incoming.nodeId}
          className="rounded border border-[#2F7A55]/40 bg-[#2F7A55]/5 px-2 py-1.5"
        >
          <div className="flex flex-wrap items-center gap-2">
            <AvatarBubble nodeId={incoming.nodeId} size={80} />
            <AvatarBubble nodeId={data.nodeId} size={80} />
            <span className="font-medium text-ink">
              {t("fabric.pairIncoming").replace("{name}", `#${incoming.nodeId.slice(0, 6)}`)}
            </span>
            <span className="text-ink-faint">{t("fabric.avatarCheckHint")}</span>
          </div>
          <div className="mt-1 flex flex-wrap items-center gap-1">
            <button
              type="button"
              onClick={() =>
                void act("fabric.confirmPair", {
                  nodeId: incoming.nodeId,
                  accept: true,
                  grants: "read-only",
                })
              }
              disabled={busy !== null}
              className="rounded bg-[#2F7A55] px-2 py-0.5 text-white disabled:opacity-50"
            >
              {t("fabric.allowReadOnly")}
            </button>
            <button
              type="button"
              onClick={() =>
                void act("fabric.confirmPair", {
                  nodeId: incoming.nodeId,
                  accept: true,
                  grants: "workspace-rw",
                })
              }
              disabled={busy !== null}
              className="rounded border border-[#2F7A55]/50 px-2 py-0.5 text-[#2F7A55] disabled:opacity-50"
            >
              {t("fabric.allowWrite")}
            </button>
            <button
              type="button"
              onClick={() => void act("fabric.confirmPair", { nodeId: incoming.nodeId, accept: false })}
              disabled={busy !== null}
              className="rounded border border-gray-200 px-2 py-0.5 disabled:opacity-50"
            >
              {t("fabric.pairDeny")}
            </button>
          </div>
        </div>
      ))}

      {(data?.deniedRequests ?? []).map((nodeId) => (
        <div key={`denied-${nodeId}`} className="rounded border border-[#B0443C]/40 bg-[#B0443C]/5 px-2 py-1.5 text-[#B0443C]">
          {t("fabric.pairDenied").replace("{id}", nodeId.slice(0, 6))}
        </div>
      ))}

      {data?.outboundRequests.map((outgoing) => (
        <div key={outgoing.nodeId} className="flex flex-wrap items-center gap-2 rounded border border-gray-200 bg-white/50 px-2 py-1.5">
          <AvatarBubble nodeId={outgoing.nodeId} size={24} />
          <span className="font-medium text-ink">
            {t("fabric.waitingApproval").replace("{shortId}", outgoing.nodeId.slice(0, 6))}
          </span>
          <span className="text-ink-muted">
            {outgoing.address}
            {outgoing.port ? `:${outgoing.port}` : ""}
          </span>
        </div>
      ))}

      {data?.peers.map((peer) => (
        <div key={peer.nodeId} className="rounded border border-gray-200 bg-white/60 px-2 py-1.5">
          <div className="flex flex-wrap items-center gap-2">
            <AvatarBubble nodeId={peer.nodeId} size={24} />
            {peer.online ? (
              <Wifi size={13} className="text-[#2F7A55]" aria-hidden="true" />
            ) : (
              <WifiOff size={13} className="text-[#9CA3AF]" aria-hidden="true" />
            )}
            <span className="font-medium">{peer.name}</span>
            <span className="text-ink-faint">#{peer.shortId}</span>
            {peer.queueDepth !== null && peer.queueDepth > 0 && (
              <span className="text-[#9A6B1F]">{t("fabric.busy").replace("{n}", String(peer.queueDepth))}</span>
            )}
            <button
              type="button"
              onClick={() => togglePin(peer.nodeId)}
              title={t("fabric.pinHint")}
              aria-label={pin === peer.nodeId ? t("fabric.unpin") : t("fabric.pin")}
              className={`ml-auto flex h-6 w-6 items-center justify-center rounded ${
                pin === peer.nodeId ? "text-accent" : "text-ink-faint hover:text-ink"
              }`}
            >
              {pin === peer.nodeId ? <Pin size={12} /> : <PinOff size={12} />}
            </button>
            <button
              type="button"
              // 第一次只「武装」按钮，第二次才真断：误点一下就得重新配对，代价太大。
              onClick={() => {
                if (armedUnpair === peer.nodeId) {
                  setArmedUnpair(null);
                  void act("fabric.unpair", { nodeId: peer.nodeId });
                  return;
                }
                setArmedUnpair(peer.nodeId);
              }}
              disabled={busy !== null}
              title={armedUnpair === peer.nodeId ? t("fabric.confirmUnpair") : t("fabric.unpairHint")}
              aria-label={t("fabric.unpair")}
              className={`flex h-6 items-center justify-center gap-1 rounded px-1 disabled:opacity-50 ${
                armedUnpair === peer.nodeId ? "bg-[#B0443C] text-white" : "text-ink-faint hover:text-[#B0443C]"
              }`}
            >
              <Trash2 size={12} />
              {armedUnpair === peer.nodeId ? t("fabric.confirmUnpair") : null}
            </button>
          </div>
          <div className="mt-0.5 flex flex-wrap gap-x-3 text-ink-muted">
            <span className={peerStatus(peer).tone}>{peerStatus(peer).label}</span>
            <span title={peer.endpoint}>{peer.endpoint}</span>
            <span>{peer.grantsLabel}</span>
            {peer.labels.length > 0 && <span>{t("fabric.labels")}: {peer.labels.join(", ")}</span>}
            {peer.appVersion && <span>v{peer.appVersion}</span>}
            {!peer.online && <span>{`${t("fabric.lastSeen")}: ${peer.lastSeen}`}</span>}
          </div>
        </div>
      ))}

      <section className="flex flex-col gap-1.5">
        <span className="text-[12px] font-semibold text-ink-soft">{t("fabric.inbound")}</span>
        {data && data.inboundTasks.length === 0 && (
          <p className="text-ink-muted">{t("fabric.inboundEmpty")}</p>
        )}
        {data?.inboundTasks.map((task) => (
          <FabricInboundCard key={task.taskId} task={task} />
        ))}
      </section>

      <section className="flex flex-col gap-1.5">
        <div className="flex items-center gap-2">
          <span className="text-[12px] font-semibold text-ink-soft">{t("fabric.tasks")}</span>
          {data && data.tasks.length > TASK_PAGE && (
            <button
              type="button"
              onClick={() => setShowAllTasks((current) => !current)}
              className="ml-auto text-ink-muted hover:text-ink"
            >
              {showAllTasks
                ? t("fabric.collapse")
                : t("fabric.expandAll").replace("{n}", String(data.tasks.length))}
            </button>
          )}
        </div>
        {data && data.tasks.length === 0 && <p className="text-ink-muted">{t("fabric.noTasks")}</p>}
        {visibleGroups.map(({ group, rows }) => (
          <div key={group} className="mt-1 flex flex-col gap-2">
            <div className="flex items-center gap-1.5">
              <span className="text-[11px] font-medium text-ink-muted">{t(GROUP_KEYS[group])}</span>
              <span className={`rounded-full px-1.5 py-0.5 text-[10px] font-semibold ${GROUP_PILL[group]}`}>
                {rows.length}
              </span>
            </div>
            {rows.map((task) => (
              <FabricTaskCard key={task.taskId} task={task} />
            ))}
          </div>
        ))}
      </section>

      {data && (
        <footer className="mt-auto flex items-center gap-1 text-ink-faint">
          <AvatarBubble nodeId={data.nodeId} size={14} />
          <span>
            {`${t("fabric.self")}: ${data.displayName} · #${data.nodeId.slice(0, 6)} · ${t("fabric.portWithValue").replace("{port}", String(data.port))}`}
          </span>
        </footer>
      )}
    </div>
  );
}

export default FabricPanel;
