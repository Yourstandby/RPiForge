/**
 * Session bundle：把「一次会话」压成**一个文件**，别人拿到就能复现。
 *
 * 为什么不是 Markdown 导出（`lib/session-export.ts`）：那份是给人读的，丢了环境与复现命令。
 * 这里是一条 JSON 容器：manifest（会话/工作区/环境/复现命令/授权账本）+ base64 内容。
 * 刻意不用 zip：纯 node 可读写、可以直接 diff、任何语言都能解析。
 *
 * 出口一律过 `redactDeep`：bundle 会被分享、推仓库、发给别人，不能带真密钥。
 */
import { createHash } from "node:crypto";
import { redactDeep, type SecretFinding } from "./secret-redaction.ts";

export const BUNDLE_FORMAT = "piforge-session-bundle/1";

export interface BundleFile {
  path: string;
  bytes: number;
  sha256: string;
}

export interface BundleManifest {
  format: typeof BUNDLE_FORMAT;
  createdAt: string;
  app?: { name?: string; version?: string };
  env?: { node?: string; platform?: string; arch?: string };
  session?: { title?: string; sourceFile?: string; sha256?: string };
  workspace?: { root?: string; branch?: string; head?: string; dirtyFiles?: string[] };
  /** 会话被授予的东西（路径/网络/凭据/桌面动作），由 authorization-ledger 汇总。 */
  grants?: Record<string, string[] | boolean>;
  /** 拿这个 bundle 复现问题要跑的命令，按顺序。 */
  reproduce?: string[];
  files: BundleFile[];
}

export interface SessionBundle {
  manifest: BundleManifest;
  contents: Map<string, Buffer>;
}

export function sha256(input: string | Buffer): string {
  return createHash("sha256").update(input).digest("hex");
}

export function buildBundle(input: {
  manifest: Omit<BundleManifest, "format" | "files">;
  contents: Record<string, string | Buffer>;
  secrets?: SecretFinding[];
}): string {
  const secrets = input.secrets ?? [];
  const files: BundleFile[] = [];
  const encoded: Record<string, string> = {};
  for (const [rawPath, value] of Object.entries(input.contents)) {
    const text = typeof value === "string" ? value : value.toString("utf8");
    const redacted = redactDeep(text, secrets);
    const buffer = Buffer.from(redacted, "utf8");
    files.push({ path: rawPath, bytes: buffer.byteLength, sha256: sha256(buffer) });
    encoded[rawPath] = buffer.toString("base64");
  }
  files.sort((a, b) => a.path.localeCompare(b.path));
  const manifest: BundleManifest = {
    ...input.manifest,
    format: BUNDLE_FORMAT,
    files,
  };
  return `${JSON.stringify({ manifest, contents: encoded }, null, 2)}\n`;
}

export function parseBundle(text: string): SessionBundle {
  const parsed = JSON.parse(text) as { manifest?: BundleManifest; contents?: Record<string, string> };
  const manifest = parsed.manifest;
  if (!manifest || manifest.format !== BUNDLE_FORMAT) {
    throw new Error(`不是 ${BUNDLE_FORMAT} 文件（format=${String(manifest?.format)}）`);
  }
  if (!Array.isArray(manifest.files)) throw new Error("manifest.files 缺失");
  const contents = new Map<string, Buffer>();
  for (const file of manifest.files) {
    const base64 = parsed.contents?.[file.path];
    if (typeof base64 !== "string") throw new Error(`contents 里缺少 ${file.path}`);
    const buffer = Buffer.from(base64, "base64");
    if (buffer.byteLength !== file.bytes) {
      throw new Error(`${file.path} 字节数不符（manifest ${file.bytes}，实际 ${buffer.byteLength}）`);
    }
    const actual = sha256(buffer);
    if (actual !== file.sha256) throw new Error(`${file.path} 校验失败（sha256 不符）`);
    contents.set(file.path, buffer);
  }
  return { manifest, contents };
}

/** 人类可读摘要：给别人看「这个 bundle 里有什么、怎么复现」。 */
export function bundleSummary(manifest: BundleManifest): string[] {
  const lines: string[] = [];
  lines.push(`bundle ${manifest.format} · ${manifest.createdAt}`);
  if (manifest.app?.version) lines.push(`app: ${manifest.app.name ?? "piforge"} ${manifest.app.version}`);
  if (manifest.env) {
    const { node, platform, arch } = manifest.env;
    lines.push(`env: node ${node ?? "?"} · ${platform ?? "?"}/${arch ?? "?"}`);
  }
  if (manifest.session?.title) lines.push(`session: ${manifest.session.title}`);
  if (manifest.workspace?.head) {
    const dirty = manifest.workspace.dirtyFiles?.length ?? 0;
    lines.push(`workspace: ${manifest.workspace.branch ?? "(detached)"} @ ${manifest.workspace.head.slice(0, 12)} · ${dirty} 个改动文件`);
  }
  for (const file of manifest.files) lines.push(`file: ${file.path} (${file.bytes}B)`);
  const grants = manifest.grants ?? {};
  for (const [key, value] of Object.entries(grants)) {
    if (Array.isArray(value) && value.length > 0) lines.push(`grant ${key}: ${value.join(", ")}`);
    else if (value === true) lines.push(`grant ${key}: yes`);
  }
  for (const command of manifest.reproduce ?? []) lines.push(`reproduce: ${command}`);
  return lines;
}
