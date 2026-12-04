"use client";

import { useCallback, useEffect, useMemo, useState } from "react";
import type {
  CustomProviderInput,
  CustomProviderView,
  HostTransportInfo,
} from "@/contract/domains/providers";
import { ErrorNotice } from "./ErrorNotice";
import { useI18n } from "./I18nProvider";
import type { TranslationKey } from "@/lib/i18n";

interface ProvidersResponse {
  providers?: CustomProviderView[];
  transport?: HostTransportInfo;
  error?: string;
}

interface Draft {
  id: string;
  name: string;
  baseUrl: string;
  api: string;
  apiKey: string;
  models: string;
}

const EMPTY_DRAFT: Draft = {
  id: "",
  name: "",
  baseUrl: "http://127.0.0.1:11434/v1",
  api: "openai-completions",
  apiKey: "",
  models: "",
};

const API_OPTIONS: ReadonlyArray<readonly [string, TranslationKey]> = [
  ["openai-completions", "settings.provider.api.openaiCompletions"],
  ["openai-responses", "settings.provider.api.openaiResponses"],
  ["anthropic-messages", "settings.provider.api.anthropicMessages"],
];

function parseModels(text: string): { id: string; name?: string }[] {
  return text
    .split("\n")
    .map((line) => line.trim())
    .filter(Boolean)
    .map((line) => {
      const [id, ...name] = line.split("|");
      const cleanId = id.trim();
      const cleanName = name.join("|").trim();
      return { id: cleanId, ...(cleanName ? { name: cleanName } : {}) };
    })
    .filter((model) => model.id.length > 0);
}

function draftFor(provider: CustomProviderView): Draft {
  return {
    id: provider.id,
    name: provider.name,
    baseUrl: provider.baseUrl,
    api: provider.api,
    apiKey: "",
    models: provider.models.map((model) => model.name ? `${model.id}|${model.name}` : model.id).join("\n"),
  };
}

export function CustomProvidersConfig({ onClose }: { onClose: () => void }) {
  const [providers, setProviders] = useState<CustomProviderView[]>([]);
  const [transport, setTransport] = useState<HostTransportInfo | null>(null);
  const [draft, setDraft] = useState<Draft>(EMPTY_DRAFT);
  const [editing, setEditing] = useState(false);
  const [loading, setLoading] = useState(true);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const { t } = useI18n();

  const load = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      const response = await fetch("/api/providers", { cache: "no-store" });
      const data = (await response.json()) as ProvidersResponse;
      if (!response.ok) throw new Error(data.error ?? `HTTP ${response.status}`);
      setProviders(data.providers ?? []);
      setTransport(data.transport ?? null);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  const modelCount = useMemo(() => parseModels(draft.models).length, [draft.models]);

  const save = useCallback(async () => {
    setSaving(true);
    setError(null);
    setNotice(null);
    try {
      const input: CustomProviderInput = {
        id: draft.id.trim(),
        name: draft.name.trim() || draft.id.trim(),
        baseUrl: draft.baseUrl.trim(),
        api: draft.api,
        models: parseModels(draft.models),
        ...(draft.apiKey.trim() ? { apiKey: draft.apiKey.trim() } : {}),
      };
      const response = await fetch("/api/providers", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(input),
      });
      const data = (await response.json()) as { provider?: CustomProviderView; error?: string };
      if (!response.ok || !data.provider) throw new Error(data.error ?? `HTTP ${response.status}`);
      setNotice(t("settings.provider.savedNotice", { name: data.provider.name }));
      setEditing(false);
      setDraft(EMPTY_DRAFT);
      await load();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setSaving(false);
    }
  }, [draft, load, t]);

  const remove = useCallback(async (provider: CustomProviderView) => {
    if (!window.confirm(t("settings.provider.confirmDelete", { name: provider.name }))) return;
    setError(null);
    try {
      const response = await fetch(`/api/providers?id=${encodeURIComponent(provider.id)}`, {
        method: "DELETE",
      });
      const data = (await response.json()) as { error?: string };
      if (!response.ok) throw new Error(data.error ?? `HTTP ${response.status}`);
      setNotice(t("settings.provider.deletedNotice", { name: provider.name }));
      if (draft.id === provider.id) {
        setDraft(EMPTY_DRAFT);
        setEditing(false);
      }
      await load();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  }, [draft.id, load, t]);

  return (
    <div className="ui-dialog-backdrop" style={{ position: "fixed", inset: 0, zIndex: 1000, background: "rgba(0,0,0,0.42)", display: "flex", alignItems: "center", justifyContent: "center" }} onClick={(event) => { if (event.target === event.currentTarget) onClose(); }}>
      <div className="ui-dialog-surface" style={{ width: "min(920px, 94vw)", maxHeight: "84vh", overflow: "auto", background: "var(--material-popover, var(--bg-elevated))", border: "1px solid var(--border, var(--border))", borderRadius: 14, boxShadow: "0 18px 60px rgba(15,23,42,0.18)" }}>
        <header style={{ display: "flex", alignItems: "center", justifyContent: "space-between", padding: "14px 18px", borderBottom: "1px solid var(--border, var(--border))" }}>
          <div>
            <div style={{ fontSize: 15, fontWeight: 700 }}>{t("settings.provider.title")}</div>
            <div style={{ fontSize: 11, color: "var(--text-muted, var(--text-muted))", marginTop: 3 }}>
              {t("settings.provider.subtitle")}
            </div>
          </div>
          <button onClick={onClose} aria-label={t("common.close")} style={{ border: 0, background: "none", fontSize: 22, cursor: "pointer", color: "var(--text-muted, var(--text-muted))" }}>×</button>
        </header>

        <div style={{ display: "grid", gridTemplateColumns: "300px 1fr", gap: 0 }}>
          <aside style={{ borderRight: "1px solid var(--border, var(--border))", padding: 14, minHeight: 360 }}>
            <button
              onClick={() => { setEditing(true); setDraft(EMPTY_DRAFT); setError(null); setNotice(null); }}
              style={{ width: "100%", padding: "8px 10px", borderRadius: 8, border: "1px solid #bfdbfe", background: "var(--bg-selected)", color: "#1d4ed8", fontWeight: 600, cursor: "pointer" }}
            >
              {t("settings.provider.new")}
            </button>
            <div style={{ marginTop: 12, display: "grid", gap: 6 }}>
              {loading && <div style={{ fontSize: 12, color: "var(--text-muted)" }}>{t("settings.provider.loading")}</div>}
              {!loading && providers.length === 0 && <div style={{ fontSize: 12, color: "var(--text-muted)" }}>{t("settings.provider.empty")}</div>}
              {providers.map((provider) => (
                <button
                  key={provider.id}
                  onClick={() => { setEditing(true); setDraft(draftFor(provider)); setError(null); setNotice(null); }}
                  style={{
                    textAlign: "left", padding: "9px 10px", borderRadius: 8, cursor: "pointer",
                    border: draft.id === provider.id && editing ? "1px solid #93c5fd" : "1px solid transparent",
                    background: draft.id === provider.id && editing ? "var(--bg-selected)" : "transparent",
                  }}
                >
                  <div style={{ fontSize: 13, fontWeight: 600, color: "var(--text)" }}>{provider.name}</div>
                  <div style={{ fontSize: 11, color: "var(--text-muted)", overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>{provider.baseUrl}</div>
                  <div style={{ fontSize: 10, color: "var(--text-dim)" }}>
                    {t("settings.provider.summary", {
                      count: provider.models.length,
                      key: provider.hasApiKey
                        ? t("settings.provider.keySet")
                        : t("settings.provider.keyMissing"),
                    })}
                  </div>
                </button>
              ))}
            </div>
            {transport && (
              <div style={{ marginTop: 18, paddingTop: 12, borderTop: "1px solid #eef2f7", fontSize: 10, color: "var(--text-muted)", lineHeight: 1.6 }}>
                <div style={{ fontWeight: 700, color: "var(--text)" }}>{t("settings.provider.bus")}</div>
                <div>{transport.wsUrl ?? t("settings.provider.notStarted")}</div>
                <div>{t("settings.provider.clients", { count: transport.wsClients })}</div>
              </div>
            )}
          </aside>

          <section style={{ padding: 18 }}>
            {!editing && (
              <div style={{ color: "var(--text-muted)", fontSize: 13, lineHeight: 1.8 }}>
                {t("settings.provider.emptyDetail")}
              </div>
            )}
            {editing && (
              <div style={{ display: "grid", gap: 12 }}>
                <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 10 }}>
                  <label style={labelStyle}>Provider ID
                    <input value={draft.id} onChange={(e) => setDraft({ ...draft, id: e.target.value })} placeholder="ollama-local" style={inputStyle} />
                  </label>
                  <label style={labelStyle}>{t("settings.provider.displayName")}
                    <input value={draft.name} onChange={(e) => setDraft({ ...draft, name: e.target.value })} placeholder={t("settings.provider.placeholderName")} style={inputStyle} />
                  </label>
                </div>
                <label style={labelStyle}>Base URL
                  <input value={draft.baseUrl} onChange={(e) => setDraft({ ...draft, baseUrl: e.target.value })} placeholder="http://127.0.0.1:11434/v1" style={inputStyle} />
                </label>
                <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 10 }}>
                  <label style={labelStyle}>{t("settings.provider.apiLabel")}
                    <select value={draft.api} onChange={(e) => setDraft({ ...draft, api: e.target.value })} style={inputStyle}>
                      {API_OPTIONS.map(([value, labelKey]) => <option key={value} value={value}>{t(labelKey)}</option>)}
                    </select>
                  </label>
                  <label style={labelStyle}>{t("settings.provider.apiKey")}
                    <input type="password" value={draft.apiKey} onChange={(e) => setDraft({ ...draft, apiKey: e.target.value })} placeholder={t("settings.provider.placeholderKey")} style={inputStyle} autoComplete="off" />
                  </label>
                </div>
                <label style={labelStyle}>{t("settings.provider.modelsField", { count: modelCount })}
                  <textarea value={draft.models} onChange={(e) => setDraft({ ...draft, models: e.target.value })} placeholder={"qwen2.5-coder:7b\nllama3.3:70b|Llama 3.3"} rows={8} style={{ ...inputStyle, fontFamily: "var(--font-mono, monospace)", resize: "vertical" }} />
                </label>
                <div style={{ fontSize: 11, color: "var(--text-muted)", lineHeight: 1.6 }}>
                  {t("settings.provider.keyHint")}
                </div>
                {error && (
                  <ErrorNotice
                    message={error}
                    style={{ display: "block", color: "#b91c1c", fontSize: 12 }}
                  />
                )}
                {notice && <div style={{ color: "#047857", fontSize: 12 }}>{notice}</div>}
                <div style={{ display: "flex", gap: 8, justifyContent: "flex-end" }}>
                  {providers.some((provider) => provider.id === draft.id) && (
                    <button onClick={() => { const found = providers.find((provider) => provider.id === draft.id); if (found) void remove(found); }} style={{ ...buttonStyle, color: "#b91c1c", borderColor: "#fecaca" }}>{t("common.delete")}</button>
                  )}
                  <button onClick={() => { setEditing(false); setDraft(EMPTY_DRAFT); setError(null); }} style={buttonStyle}>{t("common.cancel")}</button>
                  <button onClick={() => void save()} disabled={saving || !draft.id.trim() || !draft.baseUrl.trim()} style={{ ...buttonStyle, background: "var(--accent)", color: "var(--accent-contrast, #fff)", borderColor: "var(--accent)", opacity: saving ? 0.7 : 1 }}>
                    {saving
                      ? t("settings.provider.saving")
                      : t("settings.provider.saveAndApply")}
                  </button>
                </div>
              </div>
            )}
            {!editing && error && (
              <ErrorNotice
                message={error}
                style={{ display: "block", color: "#b91c1c", fontSize: 12, marginTop: 12 }}
              />
            )}
            {!editing && notice && <div style={{ color: "#047857", fontSize: 12, marginTop: 12 }}>{notice}</div>}
          </section>
        </div>
      </div>
    </div>
  );
}

const labelStyle: React.CSSProperties = { display: "grid", gap: 5, fontSize: 11, fontWeight: 600, color: "var(--text-muted)" };
const inputStyle: React.CSSProperties = { width: "100%", padding: "8px 9px", border: "1px solid var(--border)", borderRadius: 7, background: "var(--bg-elevated)", color: "var(--text-strong)", fontSize: 12, fontWeight: 400, outline: "none" };
const buttonStyle: React.CSSProperties = { padding: "7px 12px", borderRadius: 7, border: "1px solid var(--border)", background: "var(--bg-elevated)", color: "var(--text)", fontSize: 12, cursor: "pointer" };
