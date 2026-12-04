/**
 * extension-notifications.ts — 扩展通知的进程内抽屉（bottom-right 通知中心的非 UI 部分）。
 *
 * 为什么放在模块里而不是某个组件 state 里：
 *   - 通知由**每个会话各自的** useAgentSession 产生（ChatSurface 一标签一个实例），
 *     但通知中心在 Workbench 上只应该有一份；往上抬 prop 要穿 3 层。
 *   - 通知是全局 UI 事件，跟「哪个标签在跑」无关，本就不该挂在会话上。
 * 订阅走 useSyncExternalStore：快照引用不变，React 不会白重渲染。
 */

export type NotifyKind = "info" | "warning" | "error";

export interface ExtensionNotification {
  id: string;
  message: string;
  notifyType: NotifyKind;
  at: number;
}

/** 只留最近几条：通知中心一屏最多 4 条，再多也没人看。 */
const MAX_KEPT = 6;
const EMPTY: ExtensionNotification[] = [];

let items: ExtensionNotification[] = EMPTY;
let seq = 0;
const listeners = new Set<() => void>();

function emit(): void {
  for (const listener of listeners) listener();
}

/** 推一条通知；同文案视为同一条（刷新时间戳，不重复排队）。 */
export function pushExtensionNotification(message: string, notifyType: NotifyKind = "info"): void {
  const text = message.trim();
  if (!text) return;
  const at = Date.now();
  seq += 1;
  const next = items.filter((item) => item.message !== text);
  next.push({ id: `${at.toString(36)}-${seq.toString(36)}`, message: text, notifyType, at });
  items = next.slice(-MAX_KEPT);
  emit();
}

/** 清空抽屉（测试、以及将来「退出登录 / 切换工作区」这类场景）。 */
export function resetExtensionNotifications(): void {
  if (items.length === 0) return;
  items = EMPTY;
  emit();
}

export function dismissExtensionNotification(id: string): void {
  if (!items.some((item) => item.id === id)) return;
  items = items.filter((item) => item.id !== id);
  emit();
}

export function subscribeExtensionNotifications(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

/** 只在内容变化时换引用，useSyncExternalStore 才不会抖动。 */
export function getExtensionNotifications(): ExtensionNotification[] {
  return items;
}

export function getServerExtensionNotifications(): ExtensionNotification[] {
  return EMPTY;
}
