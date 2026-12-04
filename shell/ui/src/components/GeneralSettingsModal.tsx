"use client";

import { useCallback, useEffect, useState } from "react";
import {
  ON_DEMAND_DOMAIN_OPTIONS,
  formatOnDemandSummary,
  isSettingsOverriddenByEnv,
  normalizeOnDemandSelection,
  onDemandWarning,
} from "@/lib/on-demand-settings-view";
import type { OnDemandSource } from "@/lib/domain-tools";
import { Settings2 } from "lucide-react";
import { ModalSurface } from "./ModalSurface";
import { useI18n } from "./I18nProvider";
import type { LocalePreference, TranslationKey } from "@/lib/i18n";
import type { UpstreamVersionStatus } from "@/lib/upstream-version";
import { PiCoreVersionPicker } from "./PiCoreVersionPicker";
import {
  UI_SCALE_STORAGE_KEY,
  applyUiScale,
  readStoredUiScale,
} from "@/lib/ui-scale";
import {
  THEME_OPTIONS,
  applyTheme,
  readStoredTheme,
  saveThemePreference,
  type ThemePreference,
} from "@/lib/theme";

export { UI_SCALE_STORAGE_KEY, applyUiScale, readStoredUiScale };

const UI_SCALE_OPTIONS: ReadonlyArray<{ labelKey: TranslationKey; value: number }> = [
  { labelKey: "settings.uiScale.small", value: 0.9 },
  { labelKey: "settings.uiScale.standard", value: 1 },
  { labelKey: "settings.uiScale.large", value: 1.1 },
];

const LOCALE_OPTIONS: ReadonlyArray<{
  labelKey: TranslationKey;
  value: LocalePreference;
}> = [
  { labelKey: "language.system", value: "system" },
  { labelKey: "language.chineseSimplified", value: "zh-CN" },
  { labelKey: "language.english", value: "en" },
];

const THINKING_OPTIONS: ReadonlyArray<{ labelKey: TranslationKey; value: string }> = [
  { labelKey: "settings.thinking.off", value: "off" },
  { labelKey: "settings.thinking.low", value: "low" },
  { labelKey: "settings.thinking.medium", value: "medium" },
  { labelKey: "settings.thinking.high", value: "high" },
];

const ENTER_OPTIONS: ReadonlyArray<{ labelKey: TranslationKey; value: string }> = [
  { labelKey: "settings.enter.interrupt", value: "one-at-a-time" },
  { labelKey: "settings.enter.queue", value: "all" },
];

type ProjectSwitchValue = "inherit" | "on" | "off";

const PROJECT_SWITCH_OPTIONS: ReadonlyArray<{
  labelKey: TranslationKey;
  value: ProjectSwitchValue;
}> = [
  { labelKey: "settings.override.inherit", value: "inherit" },
  { labelKey: "settings.override.on", value: "on" },
  { labelKey: "settings.override.off", value: "off" },
];

/** 项目级三态覆盖行：null = 跟随全局。 */
function ProjectOverrideRow({
  label,
  value,
  disabled,
  onChange,
}: {
  label: string;
  value: boolean | null;
  disabled?: boolean;
  onChange: (next: boolean | null) => void;
}) {
  const { t } = useI18n();
  return (
    <Row
      label={label}
      hint={
        disabled
          ? t("settings.override.unavailable")
          : t("settings.override.hint")
      }
    >
      <Segmented<ProjectSwitchValue>
        value={value === null ? "inherit" : value ? "on" : "off"}
        options={PROJECT_SWITCH_OPTIONS.map((option) => ({
          label: t(option.labelKey),
          value: option.value,
        }))}
        disabled={disabled}
        onChange={(next) => onChange(next === "inherit" ? null : next === "on")}
      />
    </Row>
  );
}

const CACHE_WARMING_OPTIONS: ReadonlyArray<{ labelKey: TranslationKey; value: string }> = [
  { labelKey: "settings.cacheWarming.off", value: "off" },
  { labelKey: "settings.cacheWarming.streaming", value: "streaming" },
  { labelKey: "settings.cacheWarming.idle", value: "idle" },
];

/** agent.state 上报的真实缓存保活状态（见 agent-host/cache-warming.ts）。 */
interface CacheWarmingStatusView {
  mode: string;
  state: string;
  reason?: string;
  prewarm?: { sent: boolean; reason: string };
}

type NoticeKey = "cacheMisses" | "cacheWarming" | "compactionCosts" | "reasoningDrops";
type NoticeSettings = Record<NoticeKey, boolean>;

const DEFAULT_NOTICES: NoticeSettings = {
  cacheMisses: false,
  cacheWarming: false,
  compactionCosts: false,
  reasoningDrops: false,
};

/** pi 1.6.1 起 Notices 是四条独立开关（设置里能分开控制），不再是单一 showCacheMissNotices。 */
const NOTICE_ROWS: ReadonlyArray<{ key: NoticeKey; labelKey: TranslationKey; hintKey: TranslationKey }> = [
  { key: "cacheMisses", labelKey: "settings.display.cacheMiss", hintKey: "settings.display.cacheMissHint" },
  {
    key: "cacheWarming",
    labelKey: "settings.display.noticeCacheWarming",
    hintKey: "settings.display.noticeCacheWarmingHint",
  },
  {
    key: "compactionCosts",
    labelKey: "settings.display.noticeCompactionCosts",
    hintKey: "settings.display.noticeCompactionCostsHint",
  },
  {
    key: "reasoningDrops",
    labelKey: "settings.display.noticeReasoningDrops",
    hintKey: "settings.display.noticeReasoningDropsHint",
  },
];

export interface SettingsSnapshot {
  defaultThinkingLevel: string;
  steeringMode: string;
  followUpMode: string;
  hideThinkingBlock: boolean;
  notices: NoticeSettings;
  compactionEnabled: boolean;
  retryEnabled: boolean;
  cacheWarming: string;
  showImages: boolean;
  enableSkillCommands: boolean;
}

function SectionTitle({ children }: { children: React.ReactNode }) {
  return <div className="text-[12px] font-semibold text-ink">{children}</div>;
}

function Row({
  label,
  hint,
  children,
}: {
  label: string;
  hint?: string;
  children: React.ReactNode;
}) {
  return (
    <div className="flex items-start justify-between gap-4 py-1.5">
      <div className="min-w-0">
        <div className="text-[12.5px] text-ink">{label}</div>
        {hint && (
          <div className="mt-0.5 text-[11px] text-ink-faint">{hint}</div>
        )}
      </div>
      <div className="shrink-0">{children}</div>
    </div>
  );
}

function Segmented<T extends string>({
  value,
  options,
  onChange,
  disabled,
}: {
  value: T;
  options: ReadonlyArray<{ label: string; value: T }>;
  onChange: (value: T) => void;
  disabled?: boolean;
}) {
  return (
    <div className="flex flex-wrap justify-end gap-1.5">
      {options.map((option) => (
        <button
          key={option.value}
          type="button"
          disabled={disabled}
          onClick={() => onChange(option.value)}
          className={`rounded-lg border px-2.5 py-1 text-[12px] transition-colors disabled:opacity-60 ${
            value === option.value
              ? "border-accent bg-[#E8EFFB] text-[#2563EB]"
              : "border-divider text-ink-muted hover:bg-[#F5F5F7] hover:text-ink"
          }`}
        >
          {option.label}
        </button>
      ))}
    </div>
  );
}

function Toggle({
  checked,
  onChange,
}: {
  checked: boolean;
  onChange: (next: boolean) => void;
}) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      onClick={() => onChange(!checked)}
      className={`relative h-[22px] w-[40px] shrink-0 rounded-full transition-colors ${
        checked ? "bg-[#2563EB]" : "bg-[#D7DBE3]"
      }`}
    >
      <span
        className={`absolute top-[3px] h-4 w-4 rounded-full bg-white shadow-sm transition-all ${
          checked ? "left-[21px]" : "left-[3px]"
        }`}
      />
    </button>
  );
}

interface GeneralSettingsModalProps {
  sessionId?: string | null;
  cwd?: string | null;
  onClose: () => void;
}

export function GeneralSettingsModal({
  sessionId,
  cwd,
  onClose,
}: GeneralSettingsModalProps) {
  const { t, locale, preference, setPreference } = useI18n();
  const [scale, setScale] = useState(1);
  const [theme, setTheme] = useState<ThemePreference>("system");
  const [settings, setSettings] = useState<SettingsSnapshot | null>(null);
  const [cacheWarming, setCacheWarming] =
    useState<CacheWarmingStatusView | null>(null);
  /** 实际生效的按需域（环境变量 > 设置项 > 默认）与来源。 */
  const [onDemand, setOnDemand] = useState<{
    domains: string[];
    saved: string[];
    source: OnDemandSource;
  } | null>(null);
  // desktop-settings 里的项目隔离（默认关）：开启后一个项目不能随手读别的项目。
  const [projectIsolation, setProjectIsolation] = useState(false);
  // 上下文文件（AGENTS.md / CLAUDE.md）注入：全局开关在 desktop-settings，
  // 项目级覆盖存在 project-settings.json（按 cwd），null = 跟随全局。
  const [contextFilesEnabled, setContextFilesEnabled] = useState(true);
  const [projectContextFiles, setProjectContextFiles] = useState<boolean | null>(null);
  // 会话接续（HANDOFF.md 注入）：同样是全局 + 项目级覆盖，默认关。
  const [handoffEnabled, setHandoffEnabled] = useState(false);
  const [projectHandoff, setProjectHandoff] = useState<boolean | null>(null);
  // 计划进度卡片（默认开）：关掉后输入框上方不再出现进度卡片，
  // 同时新会话也不再向模型声明 plan 工具（那才是真正省 token 的部分）。
  const [planProgressEnabled, setPlanProgressEnabled] = useState(true);
  // 后台任务工具（默认开）：关掉后新会话不再声明 bg_task / bg_status。
  const [bgTaskEnabled, setBgTaskEnabled] = useState(true);
  // 任务契约闸门（默认开）：关掉后 spawn 不再校验 .pi/tasks 里的契约，越界检查照旧。
  const [taskContractGateEnabled, setTaskContractGateEnabled] = useState(true);
  const [saving, setSaving] = useState(false);
  const [reloading, setReloading] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  const [upstream, setUpstream] = useState<UpstreamVersionStatus | null>(null);
  const [checkingUpstream, setCheckingUpstream] = useState(false);

  useEffect(() => {
    setScale(readStoredUiScale());
    setTheme(readStoredTheme());
    fetch("/api/settings")
      .then((response) => (response.ok ? response.json() : null))
      .then((data: SettingsSnapshot | null) => {
        if (data) setSettings(data);
      })
      .catch(() => {});
  }, []);

  const loadUpstream = useCallback(async (force: boolean) => {
    setCheckingUpstream(true);
    try {
      const response = await fetch(`/api/upstream${force ? "?force=1" : ""}`);
      if (response.ok)
        setUpstream((await response.json()) as UpstreamVersionStatus);
    } catch {
      // offline: keep last known
    } finally {
      setCheckingUpstream(false);
    }
  }, []);

  useEffect(() => {
    void loadUpstream(false);
  }, [loadUpstream]);

  useEffect(() => {
    fetch("/api/desktop-settings")
      .then((response) => (response.ok ? response.json() : null))
      .then(
        (
          data: {
            onDemandDomains?: string[] | null;
            onDemandEffective?: { domains: string[]; source: OnDemandSource };
            projectIsolation?: boolean;
            contextFilesEnabled?: boolean;
            handoffEnabled?: boolean;
            planProgressEnabled?: boolean;
            bgTaskEnabled?: boolean;
            taskContractGateEnabled?: boolean;
          } | null,
        ) => {
          if (typeof data?.projectIsolation === "boolean") setProjectIsolation(data.projectIsolation);
          if (typeof data?.contextFilesEnabled === "boolean") setContextFilesEnabled(data.contextFilesEnabled);
          if (typeof data?.handoffEnabled === "boolean") setHandoffEnabled(data.handoffEnabled);
          if (typeof data?.planProgressEnabled === "boolean") {
            setPlanProgressEnabled(data.planProgressEnabled);
          }
          if (typeof data?.bgTaskEnabled === "boolean") {
            setBgTaskEnabled(data.bgTaskEnabled);
          }
          if (typeof data?.taskContractGateEnabled === "boolean") {
            setTaskContractGateEnabled(data.taskContractGateEnabled);
          }
          if (!data?.onDemandEffective) return;
          setOnDemand({
            domains: data.onDemandEffective.domains,
            source: data.onDemandEffective.source,
            saved: data.onDemandDomains ?? [],
          });
        },
      )
      .catch(() => {});
  }, []);

  /** 项目隔离：乐观更新 + PUT desktop-settings（Host 读同一个文件，几秒内生效）。 */
  const saveProjectIsolation = useCallback(async (next: boolean) => {
    setProjectIsolation(next);
    try {
      await fetch("/api/desktop-settings", {
        method: "PUT",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ projectIsolation: next }),
      });
    } catch {
      /* 乐观更新；下次打开重新读 */
    }
  }, []);

  /** 全局：上下文文件注入开关。 */
  const saveContextFilesEnabled = useCallback(async (next: boolean) => {
    setContextFilesEnabled(next);
    try {
      await fetch("/api/desktop-settings", {
        method: "PUT",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ contextFilesEnabled: next }),
      });
    } catch {
      /* 乐观更新；下次打开重新读 */
    }
  }, []);

  /** 项目级覆盖；null = 跟随全局。 */
  const saveProjectContextFiles = useCallback(
    async (next: boolean | null) => {
      if (!cwd) return;
      setProjectContextFiles(next);
      try {
        await fetch("/api/project-settings", {
          method: "PUT",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ cwd, contextFiles: next }),
        });
      } catch {
        /* 乐观更新；下次打开重新读 */
      }
    },
    [cwd],
  );

  /** 全局：HANDOFF.md 接续注入开关。 */
  const saveHandoffEnabled = useCallback(async (next: boolean) => {
    setHandoffEnabled(next);
    try {
      await fetch("/api/desktop-settings", {
        method: "PUT",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ handoffEnabled: next }),
      });
    } catch {
      /* 乐观更新；下次打开重新读 */
    }
  }, []);

  /** 全局：任务契约闸门开关（关掉只影响 spawn 前的契约校验）。 */
  const saveTaskContractGateEnabled = useCallback(async (next: boolean) => {
    setTaskContractGateEnabled(next);
    try {
      await fetch("/api/desktop-settings", {
        method: "PUT",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ taskContractGateEnabled: next }),
      });
    } catch {
      /* 乐观更新；下次打开重新读 */
    }
  }, []);

  /** 全局：计划进度卡片 + plan 工具开关。 */
  const savePlanProgressEnabled = useCallback(async (next: boolean) => {
    setPlanProgressEnabled(next);
    try {
      await fetch("/api/desktop-settings", {
        method: "PUT",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ planProgressEnabled: next }),
      });
    } catch {
      /* 乐观更新；下次打开重新读 */
    }
  }, []);

  /** 全局：后台任务工具（bg_task / bg_status）开关。 */
  const saveBgTaskEnabled = useCallback(async (next: boolean) => {
    setBgTaskEnabled(next);
    try {
      await fetch("/api/desktop-settings", {
        method: "PUT",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ bgTaskEnabled: next }),
      });
    } catch {
      /* 乐观更新；下次打开重新读 */
    }
  }, []);

  const saveProjectHandoff = useCallback(
    async (next: boolean | null) => {
      if (!cwd) return;
      setProjectHandoff(next);
      try {
        await fetch("/api/project-settings", {
          method: "PUT",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({ cwd, handoff: next }),
        });
      } catch {
        /* 乐观更新；下次打开重新读 */
      }
    },
    [cwd],
  );

  useEffect(() => {
    if (!cwd) {
      setProjectContextFiles(null);
      setProjectHandoff(null);
      return;
    }
    let cancelled = false;
    fetch(`/api/project-settings?cwd=${encodeURIComponent(cwd)}`)
      .then((response) => (response.ok ? response.json() : null))
      .then((data: { contextFiles?: boolean | null; handoff?: boolean | null } | null) => {
        if (!cancelled && data) {
          setProjectContextFiles(data.contextFiles ?? null);
          setProjectHandoff(data.handoff ?? null);
        }
      })
      .catch(() => {});
    return () => {
      cancelled = true;
    };
  }, [cwd]);

  const saveOnDemand = useCallback(async (next: string[]) => {
    const normalized = normalizeOnDemandSelection(next);
    setOnDemand((prev) =>
      prev ? { ...prev, saved: normalized, domains: normalized } : prev,
    );
    try {
      const response = await fetch("/api/desktop-settings", {
        method: "PUT",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ onDemandDomains: normalized }),
      });
      if (response.ok) {
        const data = (await response.json()) as {
          onDemandDomains?: string[] | null;
          onDemandEffective?: { domains: string[]; source: OnDemandSource };
        };
        if (data.onDemandEffective) {
          setOnDemand({
            domains: data.onDemandEffective.domains,
            source: data.onDemandEffective.source,
            saved: data.onDemandDomains ?? [],
          });
        }
      }
    } catch {
      /* 乐观更新；下次打开重新读 */
    }
  }, []);

  // 缓存保活的真实状态来自 Host 的 agent.state（不是设置页猜的默认值）。
  useEffect(() => {
    if (!sessionId) {
      setCacheWarming(null);
      return;
    }
    let alive = true;
    fetch(`/api/agent/${encodeURIComponent(sessionId)}`)
      .then((response) => (response.ok ? response.json() : null))
      .then(
        (
          data: { state?: { cacheWarming?: CacheWarmingStatusView } } | null,
        ) => {
          if (alive) setCacheWarming(data?.state?.cacheWarming ?? null);
        },
      )
      .catch(() => {});
    return () => {
      alive = false;
    };
  }, [sessionId]);

  const update = useCallback(async (patch: Partial<SettingsSnapshot>) => {
    setSettings((prev) => (prev ? { ...prev, ...patch } : prev));
    setSaving(true);
    try {
      const response = await fetch("/api/settings", {
        method: "PUT",
        headers: { "content-type": "application/json" },
        body: JSON.stringify(patch),
      });
      if (response.ok) setSettings((await response.json()) as SettingsSnapshot);
    } catch {
      // keep optimistic state; next open re-reads
    } finally {
      setSaving(false);
    }
  }, []);

  function changeScale(value: number) {
    setScale(value);
    applyUiScale(value);
    try {
      window.localStorage.setItem(UI_SCALE_STORAGE_KEY, String(value));
    } catch {
      // private mode / restricted storage
    }
  }

  function changeTheme(value: ThemePreference) {
    setTheme(value);
    saveThemePreference(value);
    applyTheme(value);
  }

  async function reloadResources() {
    setReloading(true);
    setNotice(null);
    try {
      const jobs: Promise<unknown>[] = [];
      if (sessionId) {
        jobs.push(
          fetch(`/api/agent/${encodeURIComponent(sessionId)}`, {
            method: "POST",
            headers: { "content-type": "application/json" },
            body: JSON.stringify({ type: "reload_resources" }),
          }).then((response) => {
            if (!response.ok) throw new Error(`agent ${response.status}`);
          }),
        );
      }
      if (cwd) {
        jobs.push(
          fetch(`/api/skills?cwd=${encodeURIComponent(cwd)}`).then(
            (response) => {
              if (!response.ok) throw new Error(`skills ${response.status}`);
            },
          ),
        );
        jobs.push(
          fetch(`/api/extensions?cwd=${encodeURIComponent(cwd)}`).then(
            (response) => {
              if (!response.ok)
                throw new Error(`extensions ${response.status}`);
            },
          ),
        );
      }
      await Promise.all(jobs);
      setNotice(t("settings.hotReload.done"));
    } catch (error) {
      setNotice(
        t("settings.hotReload.failed", {
          error: error instanceof Error ? error.message : String(error),
        }),
      );
    } finally {
      setReloading(false);
    }
  }

  return (
    <ModalSurface
      panelClassName="t-modal is-open ui-dialog-surface flex max-h-[82vh] w-full max-w-xl flex-col overflow-hidden rounded-[14px]"
      ariaLabelledBy="general-settings-title"
    >
      <div className="flex items-center justify-between border-b border-divider px-4 py-3">
        <h3
          id="general-settings-title"
          className="flex items-center gap-1.5 text-[14px] font-semibold text-ink"
        >
          <Settings2
            size={14}
            strokeWidth={1.8}
            className="text-accent"
            aria-hidden="true"
          />
          {t("settings.general.title")}
        </h3>
        <div className="flex items-center gap-2">
          {saving && (
            <span className="text-[11px] text-ink-faint">{t("settings.general.saving")}</span>
          )}
          <button
            type="button"
            onClick={onClose}
            className="rounded-md px-2 py-1 text-[12px] text-ink-muted transition-colors hover:bg-[#ECECEF] hover:text-ink"
          >
            {t("common.close")}
          </button>
        </div>
      </div>

      <div className="flex min-h-0 flex-1 flex-col gap-5 overflow-y-auto px-4 py-4">
        <section className="flex flex-col gap-2">
          <SectionTitle>{t("language.label")}</SectionTitle>
          <Segmented
            value={preference}
            options={LOCALE_OPTIONS.map((option) => ({
              label: t(option.labelKey),
              value: option.value,
            }))}
            onChange={setPreference}
          />
        </section>

        <section className="flex flex-col gap-2">
          <SectionTitle>{t("settings.uiScale.title")}</SectionTitle>
          <Segmented
            value={String(scale)}
            options={UI_SCALE_OPTIONS.map((option) => ({
              label: t(option.labelKey),
              value: String(option.value),
            }))}
            onChange={(value) => changeScale(Number(value))}
          />
          <p className="text-[11px] text-ink-faint">{t("settings.uiScale.hint")}</p>
        </section>

        <section className="flex flex-col gap-1">
          <SectionTitle>{t("settings.thinking.title")}</SectionTitle>
          <Row
            label={t("settings.thinking.defaultLevel")}
            hint={t("settings.thinking.defaultLevelHint")}
          >
            <Segmented
              value={settings?.defaultThinkingLevel ?? "medium"}
              options={THINKING_OPTIONS.map((option) => ({
                label: t(option.labelKey),
                value: option.value,
              }))}
              disabled={!settings}
              onChange={(value) => void update({ defaultThinkingLevel: value })}
            />
          </Row>
          <Row label={t("settings.enter.label")} hint={t("settings.enter.hint")}>
            <Segmented
              value={settings?.steeringMode ?? "one-at-a-time"}
              options={ENTER_OPTIONS.map((option) => ({
                label: t(option.labelKey),
                value: option.value,
              }))}
              disabled={!settings}
              onChange={(value) => void update({ steeringMode: value })}
            />
          </Row>
        </section>

        <section className="flex flex-col gap-1">
          <SectionTitle>{t("settings.display.title")}</SectionTitle>
          <Row
            label={t("settings.display.theme")}
            hint={t("settings.display.themeHint")}
          >
            <Segmented
              value={theme}
              options={THEME_OPTIONS.map((option) => ({
                label: t(option.labelKey),
                value: option.value,
              }))}
              onChange={changeTheme}
            />
          </Row>
          <Row
            label={t("settings.display.hideThinking")}
            hint={t("settings.display.hideThinkingHint")}
          >
            <Toggle
              checked={settings?.hideThinkingBlock ?? false}
              onChange={(next) => void update({ hideThinkingBlock: next })}
            />
          </Row>
          {NOTICE_ROWS.map(({ key, labelKey, hintKey }) => (
            <Row key={key} label={t(labelKey)} hint={t(hintKey)}>
              <Toggle
                checked={settings?.notices?.[key] ?? DEFAULT_NOTICES[key]}
                onChange={(next) =>
                  void update({
                    notices: { ...(settings?.notices ?? DEFAULT_NOTICES), [key]: next },
                  })
                }
              />
            </Row>
          ))}
          <Row
            label={t("settings.display.images")}
            hint={t("settings.display.imagesHint")}
          >
            <Toggle
              checked={settings?.showImages ?? true}
              onChange={(next) => void update({ showImages: next })}
            />
          </Row>
        </section>

        <section className="flex flex-col gap-1">
          <SectionTitle>{t("settings.runtime.title")}</SectionTitle>
          <Row
            label={t("settings.runtime.compaction")}
            hint={t("settings.runtime.compactionHint")}
          >
            <Toggle
              checked={settings?.compactionEnabled ?? true}
              onChange={(next) => void update({ compactionEnabled: next })}
            />
          </Row>
          <Row
            label={t("settings.runtime.retry")}
            hint={t("settings.runtime.retryHint")}
          >
            <Toggle
              checked={settings?.retryEnabled ?? true}
              onChange={(next) => void update({ retryEnabled: next })}
            />
          </Row>
          <Row
            label={t("settings.runtime.cacheWarming")}
            hint={
              cacheWarming
                ? `${t(
                    cacheWarming.reason
                      ? "settings.runtime.cacheWarmingStatusReason"
                      : "settings.runtime.cacheWarmingStatus",
                    {
                      mode: cacheWarming.mode,
                      state: cacheWarming.state,
                      reason: cacheWarming.reason ?? "",
                    },
                  )}${
                    cacheWarming.prewarm
                      ? t(
                          cacheWarming.prewarm.sent
                            ? "settings.runtime.cacheWarmingPrewarmSent"
                            : "settings.runtime.cacheWarmingPrewarmSkipped",
                        )
                      : ""
                  }`
                : t("settings.runtime.cacheWarmingHint")
            }
          >
            <Segmented
              value={settings?.cacheWarming ?? "idle"}
              options={CACHE_WARMING_OPTIONS.map((option) => ({
                label: t(option.labelKey),
                value: option.value,
              }))}
              disabled={!settings}
              onChange={(value) => void update({ cacheWarming: value })}
            />
          </Row>
          <Row
            label={t("settings.onDemand.label")}
            hint={
              onDemand
                ? `${formatOnDemandSummary(onDemand, locale)}${
                    isSettingsOverriddenByEnv(onDemand.source)
                      ? t("settings.onDemand.overriddenByEnv")
                      : t("settings.onDemand.newSessions")
                  }`
                : t("settings.onDemand.hint")
            }
          >
            <div className="flex flex-wrap gap-1.5">
              {ON_DEMAND_DOMAIN_OPTIONS.map((option) => {
                const checked = (onDemand?.saved ?? []).includes(option.value);
                const disabled = isSettingsOverriddenByEnv(
                  onDemand?.source ?? "default",
                );
                return (
                  <button
                    key={option.value}
                    type="button"
                    aria-pressed={checked}
                    aria-label={t(option.labelKey)}
                    disabled={disabled}
                    onClick={() =>
                      void saveOnDemand(
                        checked
                          ? (onDemand?.saved ?? []).filter(
                              (name) => name !== option.value,
                            )
                          : [...(onDemand?.saved ?? []), option.value],
                      )
                    }
                    className={`rounded-full border px-2 py-0.5 text-[11px] transition-colors ${
                      checked
                        ? "border-[#BFD3F7] bg-[#E8EFFB] text-[#2563EB]"
                        : "border-[#E3E3E7] bg-white text-ink-muted"
                    } ${disabled ? "opacity-50" : "hover:border-[#C9D9F2]"}`}
                  >
                    {option.value}
                  </button>
                );
              })}
            </div>
          </Row>
          {onDemand && onDemandWarning(onDemand.saved, locale) && (
            <p className="px-1 text-[11px] leading-4 text-[#B45309]">
              {onDemandWarning(onDemand.saved, locale)}
            </p>
          )}
          {onDemand &&
            !isSettingsOverriddenByEnv(onDemand.source) &&
            onDemand.saved.length === 0 && (
              <p className="px-1 text-[11px] leading-4 text-ink-muted">
                {t("settings.onDemand.empty")}
              </p>
            )}
          <Row
            label={t("settings.runtime.skillCommands")}
            hint={t("settings.runtime.skillCommandsHint")}
          >
            <Toggle
              checked={settings?.enableSkillCommands ?? false}
              onChange={(next) => void update({ enableSkillCommands: next })}
            />
          </Row>
          <Row
            label={t("settings.runtime.projectIsolation")}
            hint={t("settings.runtime.projectIsolationHint")}
          >
            <Toggle
              checked={projectIsolation}
              onChange={(next) => void saveProjectIsolation(next)}
            />
          </Row>
          <Row
            label={t("settings.runtime.contextFiles")}
            hint={t("settings.runtime.contextFilesHint")}
          >
            <Toggle
              checked={contextFilesEnabled}
              onChange={(next) => void saveContextFilesEnabled(next)}
            />
          </Row>
          <ProjectOverrideRow
            label={t("settings.runtime.projectContextFiles")}
            value={projectContextFiles}
            disabled={!cwd}
            onChange={(next) => void saveProjectContextFiles(next)}
          />
          <Row
            label={t("settings.runtime.handoff")}
            hint={t("settings.runtime.handoffHint")}
          >
            <Toggle
              checked={handoffEnabled}
              onChange={(next) => void saveHandoffEnabled(next)}
            />
          </Row>
          <ProjectOverrideRow
            label={t("settings.runtime.projectHandoff")}
            value={projectHandoff}
            disabled={!cwd}
            onChange={(next) => void saveProjectHandoff(next)}
          />
          <Row
            label={t("settings.runtime.planProgress")}
            hint={t("settings.runtime.planProgressHint")}
          >
            <Toggle
              checked={planProgressEnabled}
              onChange={(next) => void savePlanProgressEnabled(next)}
            />
          </Row>
          <Row
            label={t("settings.runtime.bgTask")}
            hint={t("settings.runtime.bgTaskHint")}
          >
            <Toggle
              checked={bgTaskEnabled}
              onChange={(next) => void saveBgTaskEnabled(next)}
            />
          </Row>
          <Row
            label={t("settings.runtime.taskContractGate")}
            hint={t("settings.runtime.taskContractGateHint")}
          >
            <Toggle
              checked={taskContractGateEnabled}
              onChange={(next) => void saveTaskContractGateEnabled(next)}
            />
          </Row>
          <p className="px-1 text-[11px] leading-4 text-ink-faint">
            {t("settings.runtime.newSessionNote")}
          </p>
        </section>

        <section className="flex flex-col gap-1">
          <SectionTitle>{t("settings.core.title")}</SectionTitle>
          <Row
            label={
              upstream
                ? t("settings.core.current", { version: upstream.local })
                : t("settings.core.loading")
            }
            hint={
              upstream?.hasUpdate && upstream.latest
                ? t("settings.core.updateAvailable", {
                    version: upstream.latest,
                  })
                : upstream?.latest
                  ? t("settings.core.upToDate", { version: upstream.latest })
                  : t("settings.core.offline")
            }
          >
            <span className="text-[11px] text-ink-faint">
              {checkingUpstream
                ? t("settings.core.checking")
                : upstream?.hasUpdate
                  ? t("settings.core.hasUpdate")
                  : ""}
            </span>
          </Row>
          <PiCoreVersionPicker
            local={upstream?.local ?? null}
            latest={upstream?.latest ?? null}
            checking={checkingUpstream}
            onRecheck={() => void loadUpstream(true)}
          />
        </section>

        <section className="flex flex-col gap-2">
          <SectionTitle>{t("settings.hotReload.title")}</SectionTitle>
          <div className="flex flex-wrap items-center gap-2">
            <button
              type="button"
              onClick={() => {
                void reloadResources();
              }}
              disabled={reloading}
              className="rounded-lg border border-divider px-2.5 py-1.5 text-[12px] text-ink-muted transition-colors hover:bg-[#F5F5F7] hover:text-ink disabled:opacity-60"
            >
              {reloading
                ? t("settings.hotReload.reloading")
                : t("settings.hotReload.action")}
            </button>
            {notice && (
              <span className="text-[11px] text-ink-faint">{notice}</span>
            )}
          </div>
          <p className="text-[11px] text-ink-faint">
            {t("settings.hotReload.hint")}
          </p>
        </section>
      </div>
    </ModalSurface>
  );
}
