/**
 * `/api/search/sessions` 的纯逻辑：把 MCP 的 CallToolResult 解成前端要的形状。
 *
 * 单独放出来是因为这条链路的坑都在"信封"上：MCP 的正文藏在 content[0].text
 * 里，而 text 又是一段 JSON 字符串；解析失败必须报错而不是返回空列表
 * （空列表会被 UI 当成"没搜到"，掩盖真正的故障）。
 */

export interface SessionSearchHit {
  sessionId?: string | null;
  cwd?: string | null;
  role?: string;
  timestamp?: unknown;
  text?: string;
  column?: number;
  path?: string;
}

export interface SessionSearchPayload {
  matches: SessionSearchHit[];
  sessionsScanned: number;
  truncated: boolean;
}

export type ParseOutcome =
  | { ok: true; payload: SessionSearchPayload }
  | { ok: false; reason: string };

/** 从 MCP 的 content 数组里取第一段 text（其它类型忽略）。 */
export function mcpTextOf(content: unknown): string | null {
  if (!Array.isArray(content)) return null;
  for (const block of content) {
    if (!block || typeof block !== "object") continue;
    const record = block as { type?: unknown; text?: unknown };
    if (record.type === "text" && typeof record.text === "string") return record.text;
  }
  return null;
}

export interface GroupedSessionHits {
  sessionId: string;
  cwd: string;
  path: string;
  /** 命中条数（同一会话可能命中多次）。 */
  hits: number;
  /** 第一条命中的片段，用于一行展示。 */
  snippet: string;
  /** 第一条命中的角色，UI 用它做标签。 */
  role: string;
}

/**
 * 按会话归并：一个会话命中 5 次不该在侧栏占 5 行 —— 用户要的是"去那个会话"。
 * 没有 sessionId 或 path 的命中直接丢掉（点了也打不开）。
 */
export function groupHitsBySession(hits: SessionSearchHit[]): GroupedSessionHits[] {
  const order: string[] = [];
  const grouped = new Map<string, GroupedSessionHits>();
  for (const hit of hits) {
    const sessionId = typeof hit.sessionId === "string" ? hit.sessionId.trim() : "";
    const path = typeof hit.path === "string" ? hit.path.trim() : "";
    if (!sessionId || !path) continue;
    const existing = grouped.get(sessionId);
    if (existing) {
      existing.hits += 1;
      continue;
    }
    order.push(sessionId);
    grouped.set(sessionId, {
      sessionId,
      cwd: typeof hit.cwd === "string" ? hit.cwd : "",
      path,
      hits: 1,
      snippet: (hit.text ?? "").replace(/\s+/g, " ").trim(),
      role: typeof hit.role === "string" ? hit.role : "",
    });
  }
  return order.map((id) => grouped.get(id) as GroupedSessionHits);
}

export function parseSessionSearchResult(content: unknown): ParseOutcome {
  const text = mcpTextOf(content);
  if (text === null) return { ok: false, reason: "MCP 结果里没有 text 内容" };
  let parsed: unknown;
  try {
    parsed = JSON.parse(text);
  } catch {
    return { ok: false, reason: "session_search 返回的不是 JSON" };
  }
  if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
    return { ok: false, reason: "session_search 返回结构不对" };
  }
  const record = parsed as Record<string, unknown>;
  const matches = Array.isArray(record.matches)
    ? (record.matches.filter((entry) => entry && typeof entry === "object") as SessionSearchHit[])
    : [];
  return {
    ok: true,
    payload: {
      matches,
      sessionsScanned: typeof record.sessionsScanned === "number" ? record.sessionsScanned : 0,
      truncated: record.truncated === true,
    },
  };
}
