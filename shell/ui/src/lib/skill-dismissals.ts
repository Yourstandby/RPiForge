/**
 * Skill 的「忽略」记录：人工判断覆盖机器判定，直到 skill 内容改变。
 *
 * 为什么用 content hash 而不是 mtime：mtime 在 clone / checkout 后必然变化，
 * 那 dismiss 会在每台新机器上立刻失效 —— 这功能对「团队共享判断」就等于不存在。
 * 项目里 skills-lock.json 已经在用 content hash，同一个概念不该有两套算法。
 *
 * 只允许忽略 dormant / suspect（概率判定）。stale（引用的路径全不存在）和
 * admission 失败（description 超长、没有 ## 验证）是确定性错误，只能改或删 ——
 * 允许忽略它们会让库里积累一批指向已删除路径、却不再被提醒的 skill。
 */
import { createHash } from "node:crypto";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

export const DISMISSALS_FILE = join(".pi", "skill-dismissals.json");
export const DISMISSAL_VERSION = 1;
export const DISMISSABLE_STATES = ["dormant", "suspect"] as const;

export type DismissableState = (typeof DISMISSABLE_STATES)[number];

export interface SkillDismissal {
  name: string;
  /** skill 正文的 content hash，用来判断「内容有没有变」。 */
  hash: string;
  at: number;
}

export interface SkillDismissals {
  version: number;
  skills: Record<string, SkillDismissal>;
}

export function emptyDismissals(): SkillDismissals {
  return { version: DISMISSAL_VERSION, skills: {} };
}

export function contentHashOf(body: string): string {
  return createHash("sha256").update(String(body ?? ""), "utf8").digest("hex").slice(0, 16);
}

export function dismissalsPath(cwd: string): string {
  return join(cwd, DISMISSALS_FILE);
}

export function parseDismissals(raw: string | null | undefined): SkillDismissals {
  if (!raw) return emptyDismissals();
  let parsed: unknown;
  try {
    parsed = JSON.parse(raw);
  } catch {
    return emptyDismissals();
  }
  const record = parsed && typeof parsed === "object" && !Array.isArray(parsed) ? (parsed as Record<string, unknown>) : {};
  const source = record.skills && typeof record.skills === "object" ? (record.skills as Record<string, unknown>) : {};
  const skills: Record<string, SkillDismissal> = {};
  for (const [name, value] of Object.entries(source)) {
    const entry = value && typeof value === "object" ? (value as Record<string, unknown>) : {};
    const hash = String(entry.hash ?? "").trim();
    if (!name || !hash) continue;
    skills[name] = { name, hash, at: Number(entry.at) || 0 };
  }
  return { version: DISMISSAL_VERSION, skills };
}

export function withDismissal(state: SkillDismissals, name: string, hash: string, at: number): SkillDismissals {
  if (!name || !hash) return state;
  return { ...state, skills: { ...state.skills, [name]: { name, hash, at } } };
}

export function withoutDismissal(state: SkillDismissals, name: string): SkillDismissals {
  if (!name || !(name in state.skills)) return state;
  const skills = { ...state.skills };
  delete skills[name];
  return { ...state, skills };
}

/** 内容 hash 一致才算「忽略仍然有效」；skill 一改，机器判定自动恢复。 */
export function isDismissed(state: SkillDismissals, name: string, hash: string): boolean {
  const entry = state.skills[name];
  return Boolean(entry && hash && entry.hash === hash);
}

/** 只有概率判定的两态可忽略；stale / admission 失败永远算「需要处理」。 */
export function isDismissable(state: string): state is DismissableState {
  return (DISMISSABLE_STATES as readonly string[]).includes(state);
}

export function readDismissals(cwd: string): SkillDismissals {
  try {
    return parseDismissals(readFileSync(dismissalsPath(cwd), "utf8"));
  } catch {
    return emptyDismissals();
  }
}

export function writeDismissals(cwd: string, state: SkillDismissals): void {
  const target = dismissalsPath(cwd);
  mkdirSync(dirname(target), { recursive: true });
  writeFileSync(target, JSON.stringify(state, null, 2) + "\n", "utf8");
}
