#!/usr/bin/env node
/**
 * 把 Web 用的 Inter 从 woff 解包成 ttf，供原生侧 ab_glyph 使用。
 *
 * 为什么需要：@fontsource 只发 woff/woff2，egui 只吃 ttf/otf。不转换的话原生侧
 * 只能退到 Segoe UI，字形宽度、字重、字距都和 Web 不一样——金图上每个文字块都会偏。
 *
 * Inter 是 OFL 许可，允许随仓库分发，所以产物（base64 文本）直接提交。
 * CJK（Microsoft YaHei）不能分发，运行时从系统 ttc 里抽，见 shell/crates/ui/src/fonts.rs。
 *
 *   node scripts/export-fonts.mjs
 */
import { createHash } from "node:crypto";
import { readFileSync, writeFileSync, existsSync, mkdirSync } from "node:fs";
import { inflateSync } from "node:zlib";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const root = resolve(here, "..");
const src = join(root, "shell/ui/node_modules/@fontsource/inter/files");
const outDir = join(root, "shell/crates/ui/assets");

const u16 = (b, o) => b.readUInt16BE(o);
const u32 = (b, o) => b.readUInt32BE(o);

/** woff → sfnt(ttf)。规范：header 44 字节 + 每表 20 字节目录 + (可能压缩的)表数据。 */
function woffToTtf(woff) {
  if (woff.toString("ascii", 0, 4) !== "wOFF") throw new Error("不是 woff");
  const flavor = u32(woff, 4);
  const numTables = u16(woff, 12);
  const tables = [];
  for (let i = 0; i < numTables; i++) {
    const p = 44 + i * 20;
    const tag = woff.toString("ascii", p, p + 4);
    const off = u32(woff, p + 4);
    const compLen = u32(woff, p + 8);
    const origLen = u32(woff, p + 12);
    const checksum = u32(woff, p + 16);
    const raw = woff.subarray(off, off + compLen);
    tables.push({ tag, data: compLen < origLen ? inflateSync(raw) : Buffer.from(raw), checksum });
  }
  // sfnt：12 字节头 + numTables×16 目录 + 4 字节对齐的表数据
  const entrySelector = Math.floor(Math.log2(numTables));
  const searchRange = 16 * 2 ** entrySelector;
  const head = Buffer.alloc(12);
  head.writeUInt32BE(flavor, 0);
  head.writeUInt16BE(numTables, 4);
  head.writeUInt16BE(searchRange, 6);
  head.writeUInt16BE(entrySelector, 8);
  head.writeUInt16BE(16 * numTables - searchRange, 10);
  const dir = Buffer.alloc(numTables * 16);
  const bodies = [];
  let offset = 12 + numTables * 16;
  tables.forEach((t, i) => {
    const p = i * 16;
    dir.write(t.tag, p, 4, "ascii");
    dir.writeUInt32BE(t.checksum >>> 0, p + 4);
    dir.writeUInt32BE(offset, p + 8);
    dir.writeUInt32BE(t.data.length, p + 12);
    const padded = Buffer.alloc((t.data.length + 3) & ~3);
    t.data.copy(padded);
    bodies.push(padded);
    offset += padded.length;
  });
  return Buffer.concat([head, dir, ...bodies]);
}

mkdirSync(outDir, { recursive: true });
const wanted = [[400, "inter-400"], [600, "inter-600"]];
const report = [];
for (const [weight, name] of wanted) {
  const woff = join(src, "inter-latin-" + weight + "-normal.woff");
  if (!existsSync(woff)) throw new Error("缺源文件：" + woff);
  const ttf = woffToTtf(readFileSync(woff));
  const target = join(outDir, name + ".ttf.b64");
  writeFileSync(target, ttf.toString("base64"));
  report.push(name + ": " + ttf.length + " bytes ttf, sha256 " + createHash("sha256").update(ttf).digest("hex").slice(0, 12));
}
console.log(report.join("\n"));
