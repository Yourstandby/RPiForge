/**
 * 项目信任的两块客户端积木：
 *
 * 1. `applyTrustDecision` —— 把用户在信任卡片上的选择交给 /api/trust；
 * 2. `ensureTrustThenFetch` —— 请求撞上 409 needsTrust 时弹卡片、落决策、重试。
 *
 * 只在**会启动会话**的调用前面用它。读接口（/api/sessions/*）不需要闸门。
 */
import type { NeedsTrustPayload } from "@/lib/trust-types";

/** 落一次信任决策。失败由调用方决定怎么报（不要在这里吞掉）。 */
export async function applyTrustDecision(
  cwd: string,
  optionId: string,
  fetchImpl: typeof fetch = fetch,
): Promise<Response> {
  return fetchImpl("/api/trust", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ cwd, optionId }),
  });
}

export async function ensureTrustThenFetch(
  input: RequestInfo | URL,
  init: RequestInit | undefined,
  promptTrust: (payload: NeedsTrustPayload) => Promise<string | null>,
  fetchImpl: typeof fetch = fetch,
): Promise<Response> {
  // Avoid infinite loops if trust keep failing
  for (let attempt = 0; attempt < 4; attempt++) {
    const res = await fetchImpl(input, init);
    if (res.status !== 409) return res;
    let body: NeedsTrustPayload;
    try {
      body = (await res.json()) as NeedsTrustPayload;
    } catch {
      return res;
    }
    if (!body?.needsTrust || !body.cwd) return res;
    const optionId = await promptTrust(body);
    if (!optionId) {
      // cancelled
      return new Response(JSON.stringify({ error: "Trust cancelled" }), {
        status: 499,
        headers: { "Content-Type": "application/json" },
      });
    }
    const trustRes = await applyTrustDecision(body.cwd, optionId, fetchImpl);
    if (!trustRes.ok) {
      return trustRes;
    }
  }
  return fetchImpl(input, init);
}
