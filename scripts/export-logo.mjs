#!/usr/bin/env node
/**
 * logo.svg → 原生侧的位图资产（base64 文本）。
 *
 * 上游 PiForge 的 public/logo.svg 其实是「SVG 壳 + 内嵌 base64 PNG」，所以不需要 SVG
 * 光栅化器：把 data URI 里的 PNG 原样抽出来即可（280×280），降采样交给 Rust 侧做
 * （shell/crates/ui/src/assets.rs 的盒式缩放）。
 *
 * 为什么存 base64：仓库里的裸 PNG 会在几十秒内被终端安全软件改写成 %TSD-Header-###%
 * 密文（见 docs/dev/golden.md）。
 *
 *   node scripts/export-logo.mjs
 */
import { readFileSync, writeFileSync, existsSync, mkdirSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const root = resolve(here, "..");
const svg = join(root, "shell/ui/public/logo.svg");
const outDir = join(root, "shell/crates/ui/assets");
const out = join(outDir, "logo.png.b64");

if (!existsSync(svg)) {
  console.log("缺 " + svg + "，跳过。");
  process.exit(0);
}

const text = readFileSync(svg, "utf8");
const m = /data:image\/png;base64,([A-Za-z0-9+/=]+)/.exec(text);
if (!m) {
  console.error("logo.svg 里没有内嵌 PNG（上游换成了纯矢量？需要引入 SVG 光栅化）。");
  process.exit(1);
}
const png = Buffer.from(m[1], "base64");
if (png.readUInt32BE(0) !== 0x89504e47) {
  console.error("抽出来的不是 PNG");
  process.exit(1);
}
mkdirSync(outDir, { recursive: true });
writeFileSync(out, png.toString("base64"));
console.log(out, png.length, "bytes png");
