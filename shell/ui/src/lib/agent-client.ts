// Client-side helper for POST /api/agent/[id].
//
// Every /api/agent/[id] route returns one of:
//   { success: true, data: <result> }
//   { error: string }              (non-2xx)
//
// Call sites previously repeated the same 5-line fetch block 13× in
// hooks/useAgentSession.ts. This helper collapses that down to one line.

import { ensureTrustThenFetch } from "./trust-fetch.ts";
import type { NeedsTrustPayload } from "./trust-types.ts";

/**
 * @param promptTrust 需要启动会话的调用（冷路径）会先撞 trust 闸门并拿 409。
 *   传了它，409 就升成信任卡片；不传则退回 `HTTP 409` —— 用户看不到框，也无从信任。
 */
export async function sendAgentCommand<T = unknown>(
  sessionId: string,
  command: Record<string, unknown>,
  promptTrust?: (payload: NeedsTrustPayload) => Promise<string | null>,
): Promise<T> {
  const url = `/api/agent/${encodeURIComponent(sessionId)}`;
  const init: RequestInit = {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(command),
  };
  const res = promptTrust
    ? await ensureTrustThenFetch(url, init, promptTrust)
    : await fetch(url, init);
  let body: { success?: boolean; data?: T; error?: string };
  try {
    body = await res.json();
  } catch {
    throw new Error(`Invalid JSON response (HTTP ${res.status})`);
  }
  if (!res.ok || body.error) {
    throw new Error(body.error ?? `HTTP ${res.status}`);
  }
  return body.data as T;
}
