/**
 * 后台任务（bg_task）只读视图：直接解析工作目录下的 `.pi-tasks/`。
 *
 * 为什么不走 host RPC：任务产物本来就是磁盘上的 `<id>.meta.json` + `<id>.log`
 * （见 `pi-extensions/bg-task/runner.ts`），面板只要一个只读视图。多开一条 RPC
 * 会把"看一眼磁盘"变成跨进程状态同步，还得处理会话切换时的订阅生命周期。
 *
 * 安全：`id` 由调用方给出，必须过 id 白名单（防目录穿越）；读日志只取尾部，
 * 任务日志上限 2MB，全量读进内存没有意义。
 */
import { existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";

export const BG_TASKS_DIR_NAME = ".pi-tasks";

export type BgTaskState =
  | "queued"
  | "running"
  | "done"
  | "failed"
  | "timeout"
  | "cancelled"
  | "conflict";

export type BgTaskMode = "ro" | "rw";

export interface BgTaskView {
  id: string;
  label: string;
  cmd: string;
  mode: BgTaskMode;
  state: BgTaskState;
  exit: number | null;
  /** 已运行/总耗时（毫秒）。任务还在跑时为 null。 */
  ms: number | null;
  attempts: number;
  timeoutS: number | null;
  /** 绝对路径（打开日志用）。 */
  logPath: string;
  /** 相对会话 cwd 的展示路径，例如 `.pi-tasks/2.log`。 */
  logRel: string;
  branch: string | null;
  note: string | null;
  /** `meta.json` 没写开始时间，用文件 mtime 近似（只用于排序）。 */
  startedAt: number | null;
}

export interface BgTaskLogTail {
  id: string;
  logRel: string;
  text: string;
  /** 尾部是否被截断（只取了最后 N 行 / 最后 64KB）。 */
  truncated: boolean;
}

const META_SUFFIX = ".meta.json";
const MAX_TASKS = 100;
const TAIL_BYTES = 64 * 1024;
const ID_RE = /^[A-Za-z0-9_-]{1,32}$/;
const STATES: ReadonlySet<string> = new Set<BgTaskState>([
  "queued",
  "running",
  "done",
  "failed",
  "timeout",
  "cancelled",
  "conflict",
]);

export function bgTasksDir(cwd: string): string {
  return join(cwd, BG_TASKS_DIR_NAME);
}

/** `id` 必须来自任务文件本身；任何带分隔符/点的输入一律拒绝（目录穿越）。 */
export function isValidBgTaskId(id: string): boolean {
  return ID_RE.test(id);
}

function str(value: unknown): string | null {
  return typeof value === "string" && value.length > 0 ? value : null;
}

function num(value: unknown): number | null {
  return typeof value === "number" && Number.isFinite(value) ? value : null;
}

function toView(cwd: string, raw: unknown, mtimeMs: number | null): BgTaskView | null {
  if (!raw || typeof raw !== "object") return null;
  const data = raw as Record<string, unknown>;
  const id = str(data.id);
  if (!id || !isValidBgTaskId(id)) return null;
  const state = str(data.state);
  if (!state || !STATES.has(state)) return null;
  const mode = data.mode === "rw" ? "rw" : "ro";
  return {
    id,
    label: str(data.label) ?? str(data.cmd) ?? `#${id}`,
    cmd: str(data.cmd) ?? "",
    mode,
    state: state as BgTaskState,
    exit: num(data.exit),
    ms: num(data.ms),
    attempts: num(data.attempts) ?? 0,
    timeoutS: num(data.timeoutS),
    logPath: join(bgTasksDir(cwd), `${id}.log`),
    logRel: `${BG_TASKS_DIR_NAME}/${id}.log`,
    branch: str(data.branch),
    note: str(data.note),
    startedAt: mtimeMs,
  };
}

/** 列出某个工作目录下的后台任务（新的在前）。目录不存在 = 空列表，不是错误。 */
export function listBgTasks(cwd: string): BgTaskView[] {
  const dir = bgTasksDir(cwd);
  let entries: string[] = [];
  try {
    entries = readdirSync(dir);
  } catch {
    return [];
  }
  const views: BgTaskView[] = [];
  for (const entry of entries) {
    if (!entry.endsWith(META_SUFFIX)) continue;
    const full = join(dir, entry);
    let mtimeMs: number | null = null;
    try {
      mtimeMs = statSync(full).mtimeMs;
    } catch {
      continue;
    }
    let parsed: unknown;
    try {
      parsed = JSON.parse(readFileSync(full, "utf8"));
    } catch {
      continue;
    }
    const view = toView(cwd, parsed, mtimeMs);
    if (view) views.push(view);
  }
  views.sort((a, b) => (b.startedAt ?? 0) - (a.startedAt ?? 0));
  return views.slice(0, MAX_TASKS);
}

/**
 * 读某个任务的日志尾部。行数超限时从头截断，并在返回里标注 `truncated`——
 * UI 只需要"最后几十行 + 一个可打开的完整日志路径"。
 */
export function readBgTaskLogTail(
  cwd: string,
  id: string,
  tailLines = 40,
): BgTaskLogTail | null {
  if (!isValidBgTaskId(id)) return null;
  const logPath = join(bgTasksDir(cwd), `${id}.log`);
  if (!existsSync(logPath)) return null;
  const lines = Math.max(1, Math.min(500, Math.floor(tailLines)));
  let buffer: Buffer;
  try {
    const stat = statSync(logPath);
    const start = Math.max(0, stat.size - TAIL_BYTES);
    const fd = readFileSync(logPath);
    buffer = fd.subarray(start);
  } catch {
    return null;
  }
  const all = buffer.toString("utf8").split(/\r?\n/);
  const tail = all.slice(-lines);
  return {
    id,
    logRel: `${BG_TASKS_DIR_NAME}/${id}.log`,
    text: tail.join("\n").trimEnd(),
    truncated: all.length > lines || buffer.length >= TAIL_BYTES,
  };
}
