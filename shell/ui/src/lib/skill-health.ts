/**
 * Skill 健康度：把客观记录折算成状态，避免「感觉这个 skill 不好用」。
 *
 *   stale   正文引用的仓库路径全部不存在（可机械判定）
 *   dormant 从没有被读过，或距上次被读超过阈值（可机械判定）
 *   suspect 被用过但归因失败占比高（概率归因，会误伤，靠面板一键恢复兜底）
 *   conflict 两条 skill 指令矛盾 —— 需要人工仲裁，本模块只保留状态位
 *   active  兜底
 *
 * 判定顺序即上面的顺序：越靠前越确定。数据来源只有一个 append-only 的
 * 读日志（.pi/skill-reads.jsonl），所以这里的函数全是纯函数，可测。
 */

export type SkillHealthState = "active" | "dormant" | "suspect" | "stale";

/** 距上次被读超过这么久即判 dormant。 */
export const DORMANT_AFTER_DAYS = 30;
/** 归因失败率至少要有这么多次使用才判定，避免 1/1 误杀。 */
export const SUSPECT_MIN_USES = 3;
export const SUSPECT_FAILURE_RATIO = 0.3;
/** description 进系统提示，是常驻成本。 */
export const DESCRIPTION_MAX_CHARS = 200;
/** 准入第三条：skill 必须自带可判定的验证方式。 */
export const ADMISSION_VERIFY_HEADING = "## 验证";

const DAY_MS = 24 * 60 * 60 * 1000;

export interface SkillStat {
  reads: number;
  uses: number;
  failures: number;
  lastReadAt: number;
  lastOutcomeAt: number;
}

export interface SkillStatsFile {
  version: number;
  skills: Record<string, SkillStat>;
}

export interface SkillReadEvent {
  kind: "read";
  name: string;
  /** 产生这次读取的 worker/任务 id；空串表示普通会话。 */
  task: string;
  /** 读取发生时的仓库根，用于按项目过滤全局日志。 */
  cwd: string;
  at: number;
}

export interface SkillOutcomeEvent {
  kind: "outcome";
  task: string;
  cwd: string;
  ok: boolean;
  at: number;
}

export type SkillLogEvent = SkillReadEvent | SkillOutcomeEvent;

function normalizeCwd(value: unknown): string {
  return String(value ?? "").replace(/\\/g, "/").replace(/\/+$/, "").toLowerCase();
}

export interface SkillMeta {
  name: string;
  description: string;
  body?: string;
  /** skill 文件 mtime；没读过时用它算「存在了多久」。 */
  modifiedAt?: number;
}

export interface SkillHealth {
  state: SkillHealthState;
  reasons: string[];
}

export const EMPTY_SKILL_STAT: SkillStat = {
  reads: 0,
  uses: 0,
  failures: 0,
  lastReadAt: 0,
  lastOutcomeAt: 0,
};

function toCount(value: unknown): number {
  const number = Number(value);
  return Number.isFinite(number) && number > 0 ? Math.floor(number) : 0;
}

export function emptyStats(): SkillStatsFile {
  return { version: 1, skills: {} };
}

/** 从 SKILL.md 的路径里取 skill 名：.pi/skills/<name>/SKILL.md */
export function skillNameFromPath(target: unknown): string | null {
  const normalized = String(target ?? "").replace(/\\/g, "/").trim();
  const match = normalized.match(/(?:^|\/)\.pi\/skills\/([^/]+)\/SKILL\.md$/);
  return match ? match[1] : null;
}

/**
 * 解析 append-only 统计日志（每行一个事件）。
 * 缺 kind 的旧行按 read 处理；坏行直接跳过 —— 这是统计，不值得为一行坏数据让面板报错。
 */
export function parseSkillLog(raw: string | null | undefined): SkillLogEvent[] {
  const events: SkillLogEvent[] = [];
  for (const line of String(raw ?? "").split("\n")) {
    const trimmed = line.trim();
    if (!trimmed) continue;
    try {
      const parsed = JSON.parse(trimmed) as Record<string, unknown>;
      const at = toCount(parsed.at);
      const cwd = String(parsed.cwd ?? "");
      const task = String(parsed.task ?? "");
      if (parsed.kind === "outcome") {
        if (!task) continue;
        events.push({ kind: "outcome", task, cwd, ok: parsed.ok === true, at });
        continue;
      }
      const name = String(parsed.name ?? "").trim();
      if (!name) continue;
      events.push({ kind: "read", name, task, cwd, at });
    } catch {
      continue;
    }
  }
  return events;
}

/**
 * 聚合读 + 归因。
 *
 * 归因规则：同一次任务（task id 相同）里被读过的 skill，在该任务的 outcome 上各记一次
 * 使用；outcome.ok 为 false 记一次失败。同一任务读同一个 skill 多次只算一次使用
 * （读三遍不说明它有用，只说明它难读）。
 *
 * 没有 outcome 的读取只累计 reads —— 宁可在 UI 上显示 0/7，也不假装 3/7。
 */
export function aggregateUsage(events: SkillLogEvent[], options: { cwd?: string } = {}): SkillStatsFile {
  const target = options.cwd ? normalizeCwd(options.cwd) : "";
  const scoped = target
    ? events.filter((event) => !event.cwd || normalizeCwd(event.cwd) === target)
    : events;

  const skills: Record<string, SkillStat> = {};
  const byTask = new Map<string, string[]>();
  for (const event of scoped) {
    if (event.kind !== "read") continue;
    const current = skills[event.name] ?? EMPTY_SKILL_STAT;
    skills[event.name] = {
      ...current,
      reads: current.reads + 1,
      lastReadAt: Math.max(current.lastReadAt, event.at),
    };
    if (event.task) {
      const names = byTask.get(event.task) ?? [];
      if (!names.includes(event.name)) names.push(event.name);
      byTask.set(event.task, names);
    }
  }

  for (const event of scoped) {
    if (event.kind !== "outcome") continue;
    for (const name of byTask.get(event.task) ?? []) {
      const current = skills[name] ?? EMPTY_SKILL_STAT;
      skills[name] = {
        ...current,
        uses: current.uses + 1,
        failures: current.failures + (event.ok ? 0 : 1),
        lastOutcomeAt: Math.max(current.lastOutcomeAt, event.at),
      };
    }
  }

  return { version: 1, skills };
}

/**
 * 提取 skill 正文里引用的仓库路径。保守策略：必须带 /，且要么有扩展名、
 * 要么以上述顶层目录开头 —— 宁可漏判也不要因为一句话里的 1/2 判成 stale。
 */
export function extractReferencedPaths(body: string | undefined): string[] {
  const found = new Set<string>();
  const tokens = String(body ?? "").split(/[\s\x60"'()（）\[\]，。；、,:;<>]+/);
  for (const raw of tokens) {
    if (!raw || /^https?:\/\//i.test(raw)) continue;
    const token = raw.replace(/^[./]+/, "").replace(/[,，。]+$/, "");
    if (!token.includes("/")) continue;
    if (token.startsWith("node_modules/")) continue;
    const looksLikePath =
      /\.[A-Za-z0-9]{1,6}$/.test(token) ||
      /^(lib|scripts|app|components|agent-host|docs|contract|packages|electron|public)\//.test(token);
    if (!looksLikePath) continue;
    found.add(token.replace(/\/+$/, ""));
  }
  return [...found];
}

export interface ClassifyOptions {
  now?: number;
  /** 默认认为都存在（UI 侧传入真实的 fs 检查）。 */
  exists?: (target: string) => boolean;
}

export function classifySkillHealth(
  meta: SkillMeta,
  stat: SkillStat | undefined,
  options: ClassifyOptions = {},
): SkillHealth {
  const reasons: string[] = [];
  const exists = options.exists ?? (() => true);
  const now = Number.isFinite(options.now) ? Number(options.now) : Date.now();
  const current = stat ?? EMPTY_SKILL_STAT;

  const referenced = extractReferencedPaths(meta.body);
  const missing = referenced.filter((target) => !exists(target));
  if (referenced.length > 0 && missing.length === referenced.length) {
    reasons.push("引用的路径全部不存在：" + missing.slice(0, 3).join(", "));
    return { state: "stale", reasons };
  }
  if (missing.length > 0) reasons.push("部分引用已不存在：" + missing.slice(0, 3).join(", "));

  if (current.uses >= SUSPECT_MIN_USES && current.failures / current.uses >= SUSPECT_FAILURE_RATIO) {
    reasons.push("归因失败 " + current.failures + "/" + current.uses);
    return { state: "suspect", reasons };
  }

  const since = current.lastReadAt || meta.modifiedAt || 0;
  const idleMs = since > 0 ? now - since : 0;
  if (current.reads === 0 && idleMs >= DORMANT_AFTER_DAYS * DAY_MS) {
    reasons.push("从未被读过，已存在 " + Math.round(idleMs / DAY_MS) + " 天");
    return { state: "dormant", reasons };
  }
  if (current.reads > 0 && idleMs >= DORMANT_AFTER_DAYS * DAY_MS) {
    reasons.push("已 " + Math.round(idleMs / DAY_MS) + " 天没被召回");
    return { state: "dormant", reasons };
  }

  return { state: "active", reasons };
}

export interface AdmissionResult {
  ok: boolean;
  errors: string[];
  warnings: string[];
}

/**
 * 三条硬准入：只有同时满足才值得写进 .pi/skills。
 * 「复用概率 >= 2」和「非常识」无法机械判定，留给写的人自己回答；
 * 这里挡住的是能机械判定的部分（名字、description 成本、可判定性）。
 */
export function checkSkillAdmission(meta: SkillMeta): AdmissionResult {
  const errors: string[] = [];
  const warnings: string[] = [];
  if (!String(meta.name ?? "").trim()) errors.push("缺少 name（frontmatter）");
  const description = String(meta.description ?? "").trim();
  if (!description) errors.push("缺少 description：模型靠它决定要不要读");
  else if (description.length > DESCRIPTION_MAX_CHARS) {
    errors.push("description " + description.length + " 字符 > " + DESCRIPTION_MAX_CHARS + "（它进系统提示，是常驻成本）");
  }
  if (!String(meta.body ?? "").includes(ADMISSION_VERIFY_HEADING)) {
    errors.push("缺少 " + ADMISSION_VERIFY_HEADING + " 段：无法判定对错的 skill 也无法淘汰");
  }
  return { ok: errors.length === 0, errors, warnings };
}

/** UI 展示成 3/7（用成 3 次 / 读 7 次），避免「读了没用」被当成热门。 */
export function formatUsage(stat: SkillStat | undefined): string {
  const current = stat ?? EMPTY_SKILL_STAT;
  return current.uses + "/" + current.reads;
}
