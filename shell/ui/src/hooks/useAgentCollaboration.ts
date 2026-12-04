"use client";

/**
 * 会话头「单 Agent / 协作」的状态。
 *
 * 只按**标签**（tab key）存：这是人看一眼就想切、切完立刻忘的开关，写进
 * localStorage 反而会在下次启动时给一个没人记得自己开过的协作模式。
 * 未创建会话的「新会话」标签同样有 key，所以它也能在本运行期内保持选择。
 *
 * 模块级 Map + useSyncExternalStore：标签栏（右侧分段控件）和会话面板
 * （发送时读状态）都能订阅同一份数据，不需要把它们塞进同一个组件树。
 */
import { useCallback, useSyncExternalStore } from "react";

/** 默认「单 Agent」：与引入这个开关之前的行为完全一致。 */
export const DEFAULT_COLLABORATION = false;

const state = new Map<string, boolean>();
const listeners = new Set<() => void>();

function emit(): void {
  for (const listener of listeners) listener();
}

export function getTabCollaboration(tabKey: string | null | undefined): boolean {
  if (!tabKey) return DEFAULT_COLLABORATION;
  return state.get(tabKey) ?? DEFAULT_COLLABORATION;
}

export function setTabCollaboration(tabKey: string | null | undefined, enabled: boolean): void {
  if (!tabKey) return;
  if (getTabCollaboration(tabKey) === enabled) return;
  state.set(tabKey, enabled);
  emit();
}

/** 标签关掉后清掉状态，避免 Map 随开关标签无限增长。 */
export function forgetTabCollaboration(tabKey: string): void {
  if (state.delete(tabKey)) emit();
}

export function subscribeCollaboration(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

/** 读当前标签的协作模式，返回 [值, 切换函数]。 */
export function useTabCollaboration(tabKey: string | null | undefined): [boolean, (next: boolean) => void] {
  const value = useSyncExternalStore(
    subscribeCollaboration,
    () => getTabCollaboration(tabKey),
    () => DEFAULT_COLLABORATION,
  );
  const set = useCallback((next: boolean) => setTabCollaboration(tabKey, next), [tabKey]);
  return [value, set];
}
