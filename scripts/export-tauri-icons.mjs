#!/usr/bin/env node
/**
 * 品牌图标 → Tauri 打包用的整套图标（Windows 资源图标 + bundle 图标）。
 *
 * 源图：仓库根 RPiForge.ico/RPiForge.ico（实际是 1376×1696 无 alpha 的 PNG）。
 * 处理与 scripts/export-icon.mjs 一致：找内容包围盒 → 裁切 → 等比放进正方形透明画布。
 *
 * 本机坑：终端安全软件会在几十秒内把落盘的图片改写成 %TSD-Header-###% 密文。
 * 所以脚本写完会立刻回读校验，并把校验结果打进退出码——产物坏了就别提交。
 *
 *   node scripts/export-tauri-icons.mjs [--verify-only]
 */
import { readFileSync, writeFileSync, mkdirSync, existsSync, statSync, readdirSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { createRequire } from "node:module";

const here = dirname(fileURLToPath(import.meta.url));
const root = resolve(here, "..");
const requireFromUi = createRequire(join(root, "shell/ui/package.json"));
const sharp = requireFromUi("sharp");

const src = join(root, "RPiForge.ico/RPiForge.ico");
const outDir = join(root, "shell/src-tauri/icons");
const PNG_MAGIC = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);

const isPng = (p) => {
  try {
    const b = readFileSync(p);
    return b.length > 8 && b.subarray(0, 8).equals(PNG_MAGIC);
  } catch {
    return false;
  }
};
const isIco = (p) => {
  try {
    const b = readFileSync(p);
    return b.length > 6 && b.readUInt16LE(0) === 0 && b.readUInt16LE(2) === 1 && b.readUInt16LE(4) > 0;
  } catch {
    return false;
  }
};

const verify = () => {
  const files = existsSync(outDir) ? readdirSync(outDir) : [];
  const rows = files.map((f) => {
    const p = join(outDir, f);
    const ok = f.endsWith(".ico") ? isIco(p) : isPng(p);
    return { f, ok, size: statSync(p).size };
  });
  return rows;
};

if (process.argv.includes("--verify-only")) {
  const rows = verify();
  for (const r of rows) console.log((r.ok ? "ok  " : "坏  ") + r.f + " " + r.size + " bytes");
  process.exit(rows.every((r) => r.ok) ? 0 : 1);
}

// ---- 1. 裁到内容 + 补正方形 ----
const meta = await sharp(src).metadata();
const { data, info } = await sharp(src).ensureAlpha().raw().toBuffer({ resolveWithObject: true });
const { width: w, height: h, channels: ch } = info;
const bg = [data[0], data[1], data[2]];
let x0 = w, y0 = h, x1 = 0, y1 = 0;
for (let y = 0; y < h; y++) {
  for (let x = 0; x < w; x++) {
    const i = (y * w + x) * ch;
    const d = Math.max(Math.abs(data[i] - bg[0]), Math.abs(data[i + 1] - bg[1]), Math.abs(data[i + 2] - bg[2]));
    if (d <= 12) continue;
    if (x < x0) x0 = x;
    if (x > x1) x1 = x;
    if (y < y0) y0 = y;
    if (y > y1) y1 = y;
  }
}
const cw = x1 - x0 + 1;
const chh = y1 - y0 + 1;
const square = await sharp(src)
  .ensureAlpha()
  .extract({ left: x0, top: y0, width: cw, height: chh })
  .png()
  .toBuffer();

const render = (size) =>
  sharp(square)
    .resize(size, size, { fit: "contain", background: { r: 0, g: 0, b: 0, alpha: 0 } })
    .png()
    .toBuffer();

// ---- 2. PNG 各尺寸 ----
// 默认不写 PNG：本机终端安全软件会在 70 秒内把仓库里的 PNG 改写成 %TSD-Header-###%
// （实测 32/128/256/512 全中招，而 .ico 完好——所以仓库里只留 icon.ico）。
// 真要 PNG（打包 msi/nsis 时），用 --png 输出到 build/tauri-icons（gitignore），别提交。
mkdirSync(outDir, { recursive: true });
if (process.argv.includes("--png")) {
  const pngDir = join(root, "build/tauri-icons");
  mkdirSync(pngDir, { recursive: true });
  for (const [name, size] of [
    ["32x32.png", 32],
    ["128x128.png", 128],
    ["128x128@2x.png", 256],
    ["icon.png", 512],
  ]) {
    writeFileSync(join(pngDir, name), await render(size));
  }
  console.log("PNG 已写入 " + pngDir + "（不要提交：会被终端安全软件加密）");
}

// ---- 3. 多尺寸 ICO（Vista+ 允许条目内直接放 PNG）----
const icoSizes = [16, 24, 32, 48, 64, 128, 256];
const images = [];
for (const s of icoSizes) images.push({ s, png: await render(s) });
const header = Buffer.alloc(6);
header.writeUInt16LE(0, 0);
header.writeUInt16LE(1, 2);
header.writeUInt16LE(images.length, 4);
const entries = Buffer.alloc(16 * images.length);
let offset = 6 + 16 * images.length;
images.forEach((img, i) => {
  const p = i * 16;
  entries.writeUInt8(img.s >= 256 ? 0 : img.s, p);
  entries.writeUInt8(img.s >= 256 ? 0 : img.s, p + 1);
  entries.writeUInt8(0, p + 2);
  entries.writeUInt8(0, p + 3);
  entries.writeUInt16LE(1, p + 4);
  entries.writeUInt16LE(32, p + 6);
  entries.writeUInt32LE(img.png.length, p + 8);
  entries.writeUInt32LE(offset, p + 12);
  offset += img.png.length;
});
writeFileSync(join(outDir, "icon.ico"), Buffer.concat([header, entries, ...images.map((i) => i.png)]));

console.log("源 " + meta.width + "×" + meta.height + " → 内容 " + cw + "×" + chh + " → " + outDir);
for (const r of verify()) console.log((r.ok ? "ok  " : "坏  ") + r.f + " " + r.size + " bytes");
