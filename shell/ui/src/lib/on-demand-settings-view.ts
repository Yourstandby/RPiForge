/**
 * 按需工具域的「设置页视图」：纯函数，UI 与单测共用。
 *
 * 为什么要单独一层：设置页要显示的是**实际生效的列表**（环境变量 > 设置项 > 默认），
 * 不是配置文件里那行字。把格式化/提示文案抽出来，才能在单测里断言 UI 文案而不渲染 React。
 *
 * 文案走 i18n 词典：函数接收 locale（默认 zh-CN，保持旧断言不变）。
 */
import type { OnDemandSource } from "./domain-tools.ts";
import { translate, type Locale, type TranslationKey } from "./i18n/index.ts";

export const ON_DEMAND_DOMAIN_OPTIONS = [
  { value: "shell", labelKey: "settings.onDemand.domain.shell" },
  { value: "browser", labelKey: "settings.onDemand.domain.browser" },
  { value: "fleet", labelKey: "settings.onDemand.domain.fleet" },
  { value: "orchestrator", labelKey: "settings.onDemand.domain.orchestrator" },
  { value: "memory", labelKey: "settings.onDemand.domain.memory" },
  { value: "plugin", labelKey: "settings.onDemand.domain.plugin" },
] as const satisfies ReadonlyArray<{ value: string; labelKey: TranslationKey }>;

/** 实测按需为负收益的域：可以勾，但要提示。 */
export const ON_DEMAND_NEGATIVE_HINT_DOMAINS = ["memory", "orchestrator"] as const;

const SOURCE_KEY: Record<OnDemandSource, TranslationKey> = {
  env: "settings.onDemand.source.env",
  settings: "settings.onDemand.source.settings",
  default: "settings.onDemand.source.default",
};

export interface OnDemandViewInput {
  domains: readonly string[];
  source: OnDemandSource;
}

/** 一句话说清「实际生效的是哪些域、来自哪里」。 */
export function formatOnDemandSummary(
  input: OnDemandViewInput,
  locale: Locale = "zh-CN",
): string {
  const source = SOURCE_KEY[input.source]
    ? translate(locale, SOURCE_KEY[input.source])
    : input.source;
  const list = input.domains.length > 0
    ? input.domains.join(", ")
    : translate(locale, "settings.onDemand.none");
  return translate(locale, "settings.onDemand.summary", { list, source });
}

/**
 * 勾选 memory/orchestrator 时的提示（不禁止，只提醒）。返回 null 表示不需要提示。
 */
export function onDemandWarning(
  domains: readonly string[],
  locale: Locale = "zh-CN",
): string | null {
  const risky = domains.filter((domain) =>
    (ON_DEMAND_NEGATIVE_HINT_DOMAINS as readonly string[]).includes(domain)
  );
  if (risky.length === 0) return null;
  return translate(locale, "settings.onDemand.warning", {
    domains: risky.join(" / "),
  });
}

/** 环境变量生效时，设置项被覆盖（UI 据此禁用勾选并解释原因）。 */
export function isSettingsOverriddenByEnv(source: OnDemandSource): boolean {
  return source === "env";
}

/** 勾选 → 写回设置项的顺序（固定顺序，避免数组顺序抖动）。 */
export function normalizeOnDemandSelection(selected: readonly string[]): string[] {
  const wanted = new Set(selected);
  return ON_DEMAND_DOMAIN_OPTIONS.map((option) => option.value).filter((value) => wanted.has(value));
}
