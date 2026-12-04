"use client";

/**
 * 会话内容搜索：「在历史对话里找这句话」。
 *
 * 侧栏现有的搜索只过滤标题，用户真正记得的往往是对话内容。这里把查询发给
 * /api/search/sessions（Host → MCP 侧件 piforge-core 的 session_search，Rust
 * 逐行扫 JSONL），再把命中项渲染出来，点一条就跳到那个会话。
 *
 * 只在查询 >= 2 个字符时才发请求：单字会把几乎所有会话都命中，白烧一次全盘扫描。
 */
import { useEffect, useMemo, useRef, useState } from "react";
import type { SessionInfo } from "@/lib/types";
import { projectNameFromCwd } from "@/lib/project-name";
import { groupHitsBySession, type GroupedSessionHits, type SessionSearchHit } from "@/lib/search-sessions";
import { useI18n } from "../I18nProvider";

interface Props {
  query: string;
  onOpen: (session: SessionInfo) => void;
}

const MIN_QUERY_CHARS = 2;
const DEBOUNCE_MS = 350;

/** 归并后的命中 → 最小可用的 SessionInfo（下游按 id 重新读 header，不依赖这里补全）。 */
function toSessionInfo(hit: GroupedSessionHits): SessionInfo {
  const now = new Date().toISOString();
  return {
    id: hit.sessionId,
    path: hit.path,
    cwd: hit.cwd,
    name: undefined,
    created: now,
    modified: now,
    messageCount: 0,
    // 侧栏列表用它做"没有标题时显示第一句"的兜底；命中项本身就有可展示的片段。
    firstMessage: hit.snippet.slice(0, 120),
  };
}

export function ContentMatches({ query, onOpen }: Props) {
  const { t } = useI18n();
  const [hits, setHits] = useState<SessionSearchHit[]>([]);
  const [sessionsScanned, setSessionsScanned] = useState(0);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const abortRef = useRef<AbortController | null>(null);

  useEffect(() => {
    const trimmed = query.trim();
    setError(null);
    if (trimmed.length < MIN_QUERY_CHARS) {
      setHits([]);
      setSessionsScanned(0);
      return;
    }
    const timer = setTimeout(() => {
      abortRef.current?.abort();
      const controller = new AbortController();
      abortRef.current = controller;
      setLoading(true);
      fetch("/api/search/sessions", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ pattern: trimmed, maxResults: 20 }),
        signal: controller.signal,
      })
        .then((response) => {
          if (!response.ok) throw new Error("HTTP " + response.status);
          return response.json() as Promise<{ matches?: SessionSearchHit[]; sessionsScanned?: number }>;
        })
        .then((payload) => {
          setHits(payload.matches ?? []);
          setSessionsScanned(payload.sessionsScanned ?? 0);
        })
        .catch((cause: unknown) => {
          if (cause instanceof DOMException && cause.name === "AbortError") return;
          setError(cause instanceof Error ? cause.message : String(cause));
          setHits([]);
        })
        .finally(() => setLoading(false));
    }, DEBOUNCE_MS);
    return () => clearTimeout(timer);
  }, [query]);

  useEffect(() => () => abortRef.current?.abort(), []);

  // 一个会话命中多次只占一行：侧栏是"去哪"，不是"命中了几处"。
  const grouped = useMemo(() => groupHitsBySession(hits), [hits]);
  const trimmed = query.trim();
  if (trimmed.length < MIN_QUERY_CHARS) return null;

  return (
    <section className="sidebar-content-search" aria-label={t("sidebar.search.content")}>
      <div className="sidebar-date-group" style={{ paddingInline: 8 }}>
        <span>{t("sidebar.search.content")}</span>
        <span className="sidebar-date-group-count">{loading ? "…" : grouped.length}</span>
      </div>
      {error && <div className="sidebar-empty">{t("sidebar.search.failed")}：{error}</div>}
      {!error && !loading && grouped.length === 0 && (
        <div className="sidebar-empty">{t("sidebar.search.none", { count: sessionsScanned })}</div>
      )}
      {grouped.map((hit) => {
        const project = projectNameFromCwd(hit.cwd) || hit.cwd;
        return (
          <button
            key={hit.sessionId}
            type="button"
            className="sidebar-content-hit"
            onClick={() => onOpen(toSessionInfo(hit))}
            title={hit.path}
          >
            <span className="sidebar-content-hit-role">{hit.hits > 1 ? "×" + hit.hits : hit.role || "?"}</span>
            <span className="sidebar-content-hit-text">
              <span className="sidebar-content-hit-project">{project}</span>
              {hit.snippet.slice(0, 160)}
            </span>
          </button>
        );
      })}
    </section>
  );
}
