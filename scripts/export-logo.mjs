#!/usr/bin/env node
/**
 * logo.svg → 原生侧的位图资产（base64 文本）。
 *
 * 为什么要有它：原生 UI 要画和 Web 同一个 logo（标题栏 22×22、空态 hero 64×64），
 * 而 egui 不吃 SVG。这里用 sharp 的 librsvg 在构建前栅格化成 128×128（2x 余量），
 * 存成 .png.b64 —— 仓库里的裸 PNG 会被终端安全软件加密成垃圾（见 docs/dev/golden.md）。
 *
 *   node scripts/export-logo.mjs
 */
import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import sharp from "sharp";

const here = dirname(fileURLToPath(import.meta.url));
const root = resolve(here, "..");
const svg = join(root, "shell/ui/public/logo.svg");
const out = join(root, "shell/crates/ui/assets/logo-128.png.b64");

import { existsSync } from "node:fs";
if (!existsSync(svg)) {
  // 现状：上游 vendoring 把 shell/ui/public/ 整个丢了，Web 侧两个 <img src="/logo.svg">
  // 都是破图。补回 logo.svg 之后重跑这个脚本，原生侧就能吃到同一份位图。
  console.log("缺 " + svg + "（Web 侧同样是破图），跳过。");
  process.exit(0);
}

const png = await sharp(readFileSync(svg), { density: 384 })
  .resize(128, 128, { fit: "contain", background: { r: 0, g: 0, b: 0, alpha: 0 } })
  .png()
  .toBuffer();

writeFileSync(out, png.toString("base64"));
console.log(out, png.length, "bytes png →", Math.ceil(png.length / 4) * 3, "bytes base64");
