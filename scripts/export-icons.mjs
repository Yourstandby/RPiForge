#!/usr/bin/env node
/**
 * 从 Web 侧 DOM 里抽出的 SVG 图标 → 原生侧的图标数据（Rust）。
 *
 * 为什么不是截图：图标是 stroke 描边几何，浏览器里每个 <svg> 的 path 数据都能直接读到。
 * 把它转成「折线 + 描边颜色」，原生侧就能用同一份几何画出来——没有位图、没有缩放模糊，
 * 换颜色/改尺寸都不失真。渲染器在 shell/crates/ui/src/svg.rs。
 *
 * 输入：capture.mjs --js build/probe-icons.js 的产物（每个 svg 的 rect/viewBox/stroke/path）
 *   node scripts/export-icons.mjs build/golden/actual/js-shell-light.json
 */
import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const root = resolve(here, "..");
const src = process.argv[2] || join(root, "build/golden/actual/js-shell-light.json");
const out = join(root, "shell/crates/ui/src/icons.rs");

/** 计算样式给的是 rgb()/oklch()：能对上设计令牌的就用令牌名，对不上的留字面量。 */
const TOKENS = [
  ["ink", [31, 41, 55]],
  ["ink_soft", [55, 65, 81]],
  ["ink_muted", [107, 114, 128]],
  ["ink_faint", [156, 163, 175]],
  ["accent", [59, 130, 246]],
  ["accent_strong", [37, 99, 235]],
  ["danger", [194, 85, 78]],
];
const GRAY_600 = [75, 85, 99]; // oklch(0.551 0.027 264.364) = Tailwind gray-600

function parseColor(css) {
  const m = /rgba?\((\d+),\s*(\d+),\s*(\d+)/.exec(css || "");
  if (m) return [Number(m[1]), Number(m[2]), Number(m[3])];
  if ((css || "").startsWith("oklch")) return GRAY_600;
  return [107, 114, 128];
}

const icons = JSON.parse(readFileSync(src, "utf8")).filter((i) => i.paths.length > 0);
/** Rust 要 f32 字面量：整数得写成 13.0 */
const f = (n) => (Number.isInteger(n) ? n.toFixed(1) : String(n));
const rows = icons.map((i) => {
  const rgb = parseColor(i.stroke);
  const tok = TOKENS.find(([_, c]) => c[0] === rgb[0] && c[1] === rgb[1] && c[2] === rgb[2]);
  const sw = parseFloat(i.sw) || 1.5;
  const shapes = i.paths.map((p) => JSON.stringify(p));
  return (
    "    Icon { x: " + f(i.x) + ", y: " + f(i.y) + ", w: " + f(i.w) + ", h: " + f(i.h) +
    ", stroke: " + f(sw) + ", tok: " + JSON.stringify(tok ? tok[0] : "") +
    ", rgb: [" + rgb.join(", ") + "], shapes: &[" + shapes.join(", ") + "] },"
  );
});

const body = [
  "// @generated 由 scripts/export-icons.mjs 从 Web 侧 DOM 的 <svg> 抽取生成。不要手改。",
  "//",
  "// 每个条目对应 Web 页面上一个图标的真实位置与描边几何（viewBox 一律 0 0 24 24）。",
  "// 渲染在 svg.rs：把 path 折线化后按 rect 缩放描边，颜色优先用设计令牌（tok 非空时）。",
  "",
  "pub struct Icon {",
  "    pub x: f32,",
  "    pub y: f32,",
  "    pub w: f32,",
  "    pub h: f32,",
  "    /// viewBox 单位下的描边宽度（24 单位坐标系）",
  "    pub stroke: f32,",
  "    /// 能对上设计令牌时是令牌名，否则空字符串、用 rgb 字面量",
  "    pub tok: &'static str,",
  "    pub rgb: [u8; 3],",
  "    /// 每个元素一条：path 的 d，或 CIRCLE/RECT/LINE 哨兵（见 svg.rs）",
  "    pub shapes: &'static [&'static str],",
  "}",
  "",
  "pub const ICONS: &[Icon] = &[",
  ...rows,
  "];",
  "",
].join("\n");

writeFileSync(out, body);
console.log("icons.rs: " + rows.length + " 个图标，" + body.length + " 字节");
