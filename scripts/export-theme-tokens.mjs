#!/usr/bin/env node
/**
 * 设计令牌导出器：shell/ui/src/app/globals.css → shell/crates/theme/src/tokens.rs
 *
 * 为什么要有它：原生 UI（egui/Slint/GPUI）与 Web UI 的颜色只要有一处手抄，
 * 「视觉一致」就会随上游改动慢慢漂。这里把 globals.css 当成唯一真相源，
 * 机械导出成 Rust 常量，并用 --check 把「忘了重新生成」变成红灯。
 *
 *   node scripts/export-theme-tokens.mjs           # 重新生成
 *   node scripts/export-theme-tokens.mjs --check    # 只校验是否与源文件同步（CI 用）
 *
 * 提取范围（三个块）：
 *   @theme                          → 浅色权威值（Tailwind 工具类读这一组）
 *   :root                           → 浅色补充值（旧组件令牌、材质、尺度）
 *   :root[data-theme="dark"]        → 深色覆盖值
 *
 * 分类：
 *   颜色（#hex / rgb() / rgba()）  → Palette 字段，light + dark 各一份
 *   px 数值                        → Metrics（圆角、控件高度）
 *   字体栈                         → FONT_SANS / FONT_MONO
 *   其余（阴影、渐变）             → RAW 原样字符串表，不静默丢弃
 */
import { createHash } from "node:crypto";
import { readFileSync, writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { dirname, join, resolve } from "node:path";

const here = dirname(fileURLToPath(import.meta.url));
const root = resolve(here, "..");
const cssPath = join(root, "shell/ui/src/app/globals.css");
const outPath = join(root, "shell/crates/theme/src/tokens.rs");

const args = process.argv.slice(2);
const checkOnly = args.includes("--check");

/** 取某个选择器块的 body：从 header 的 `{` 开始做花括号配平。 */
function blockBody(src, header) {
  const at = src.search(new RegExp("^" + header.replace(/[.*+?^${}()|[\]\\]/g, "\\$&") + "[ \\t]*\\{", "m"));
  if (at < 0) return "";
  const open = src.indexOf("{", at);
  let depth = 0;
  for (let i = open; i < src.length; i++) {
    if (src[i] === "{") depth++;
    else if (src[i] === "}") {
      depth--;
      if (depth === 0) return src.slice(open + 1, i);
    }
  }
  throw new Error("块未闭合：" + header);
}

/** 块内的 `--name: value;` 声明。value 允许跨行（字体栈会折行）。 */
function declarations(body, priority) {
  const out = new Map();
  const re = /--([a-z0-9-]+)\s*:\s*([^;]+);/gi;
  let m;
  while ((m = re.exec(body))) {
    const name = m[1].toLowerCase();
    const value = m[2].replace(/\s+/g, " ").trim();
    if (!value) continue;
    const prev = out.get(name);
    if (prev) console.warn(`  ! 块内重复声明 --${name}，后者生效`);
    out.set(name, { value, priority });
  }
  return out;
}

/** #rgb / #rrggbb / #rrggbbaa / rgb(r g b / a) / rgba(r,g,b,a) → {r,g,b,a} */
function parseColor(value) {
  const hex = /^#([0-9a-f]{3,8})$/i.exec(value);
  if (hex) {
    let h = hex[1];
    if (h.length === 3 || h.length === 4) h = [...h].map((c) => c + c).join("");
    if (h.length !== 6 && h.length !== 8) return null;
    const n = (i) => parseInt(h.slice(i, i + 2), 16);
    return { r: n(0), g: n(2), b: n(4), a: h.length === 8 ? n(6) : 255 };
  }
  const fn = /^rgba?\(([^)]+)\)$/i.exec(value);
  if (fn) {
    const parts = fn[1].split(/[\/,\s]+/).filter(Boolean);
    if (parts.length < 3) return null;
    const num = (s) => (s.endsWith("%") ? Math.round((parseFloat(s) / 100) * 255) : Math.round(parseFloat(s)));
    const alpha = parts[3] === undefined ? 255 : Math.round(parseFloat(parts[3]) * 255);
    const [r, g, b] = parts.slice(0, 3).map(num);
    if ([r, g, b, alpha].some((v) => !Number.isFinite(v))) return null;
    return { r, g, b, a: Math.min(255, Math.max(0, alpha)) };
  }
  return null;
}

const px = (value) => {
  const m = /^(-?[0-9.]+)px$/.exec(value);
  return m ? Number(m[1]) : null;
};

/** 令牌名归一：去掉 -- 与 color-/text- 前缀噪音，统一成 Rust 字段名。 */
function normName(raw) {
  return raw.replace(/^color-/, "").replace(/-/g, "_");
}

const css = readFileSync(cssPath, "utf8");
const light = new Map([
  ...declarations(blockBody(css, ":root"), 2),
  ...declarations(blockBody(css, "@theme"), 3),
]);
const dark = new Map([
  ...declarations(blockBody(css, ':root[data-theme="dark"]'), 2),
]);

// 归一 + 去重（--color-bg 与旧别名 --bg 撞名时，@theme 的颜色组优先）
const colors = new Map();
const collisions = [];
for (const [raw, { value }] of light) {
  const c = parseColor(value);
  if (!c) continue;
  const name = normName(raw);
  const prev = colors.get(name);
  if (prev) {
    const same = prev.value.r === c.r && prev.value.g === c.g && prev.value.b === c.b && prev.value.a === c.a;
    if (!same) collisions.push(`light ${name}: ${prev.raw} vs ${raw}`);
    // @theme 组优先：priority 更高者留下
    if (prev.priority > 2) continue;
  }
  colors.set(name, { value: c, raw, priority: light.get(raw).priority });
}
if (collisions.length) {
  console.warn("  ! 令牌撞名且取值不同，取 @theme 组：\n    " + collisions.join("\n    "));
}

const missingDark = [...colors.keys()].filter((name) => {
  const raw = colors.get(name).raw;
  return !dark.has(raw);
});
const darkColors = new Map();
for (const [raw, { value }] of dark) {
  const c = parseColor(value);
  if (!c) continue;
  const name = normName(raw);
  if (!colors.has(name)) continue; // 深色块里的旧别名重复项，丢弃
  darkColors.set(name, c);
}
for (const name of missingDark) {
  console.warn(`  ! 深色主题缺 ${name}，沿用浅色值（上游可能只定义了浅色）`);
  // 名字对不上时按归一后的名字再找一次原始键
  const raw = colors.get(name).raw;
  const alt = [...dark.entries()].find(([r]) => normName(r) === name);
  if (alt) {
    const c = parseColor(alt[1].value);
    if (c) darkColors.set(name, c);
    else darkColors.set(name, colors.get(name).value);
  } else {
    console.warn(`    → 深色块里连 ${raw} 都没有`);
    darkColors.set(name, colors.get(name).value);
  }
}

// 尺度与字体从浅色块取（深色块不覆盖尺度，覆盖了也按浅色走，避免布局因主题抖动）
const metrics = new Map();
const fonts = new Map();
const raw = new Map();
for (const [name, { value }] of light) {
  const p = px(value);
  if (p !== null && /^(radius-|control-height)/.test(name)) {
    metrics.set(normName(name), p);
    continue;
  }
  if (name.startsWith("font-")) {
    // :root 里的 --font-mono 与 @theme 的不完全一样，字体只用 @theme 的
    if (light.get(name).priority === 3) fonts.set(normName(name), value);
    continue;
  }
  if (!parseColor(value)) raw.set(name, value);
}

const themeOnly = new Map();
for (const [name, v] of fonts) themeOnly.set(name, v);
for (const [name, v] of light) {
  if (parseColor(v.value)) continue;
  if (px(v.value) !== null && /^(radius-|control-height)/.test(name)) continue;
  if (name.startsWith("font-")) continue;
  themeOnly.set(name, v.value);
}

const metricOrder = ["radius-control", "radius-panel", "radius-overlay", "control-height"];
const missingMetrics = metricOrder.filter((n) => !metrics.has(normName(n)));
if (missingMetrics.length) throw new Error("globals.css 缺少尺度令牌：" + missingMetrics.join(", "));

const colorNames = [...colors.keys()].sort();
const hex = (c) => `Rgba::new(0x${c.r.toString(16).padStart(2, "0")}, 0x${c.g.toString(16).padStart(2, "0")}, 0x${c.b.toString(16).padStart(2, "0")}, ${c.a})`;
const width = Math.max(...colorNames.map((n) => n.length));
const pad = (n) => n.padEnd(width);
const esc = (s) => s.replace(/\\/g, "\\\\").replace(/"/g, '\\"');
const rawPairs = [...themeOnly.entries()].map(([name, lightValue]) => {
  const darkValue = dark.get(name)?.value ?? lightValue;
  return `    ("${name}", "${esc(lightValue)}", "${esc(darkValue)}"),`;
});

const hash = createHash("sha256").update(css).digest("hex");

const generated = `// @generated 由 scripts/export-theme-tokens.mjs 从 shell/ui/src/app/globals.css 生成。
//
// 不要手改这个文件：改 globals.css，然后跑 node scripts/export-theme-tokens.mjs。
// 忘了重新生成会被 --check 拦下（scripts/verify-all.sh 的令牌零漂移门禁）。
//
// 源文件 sha256：${hash}
// 颜色总数：${colorNames.length}（浅深各一份，字段一一对应）

use crate::{Metrics, Rgba};

/// 一套配色。浅深两套共用这个类型，字段必须一一对应——少一个就编译不过，
/// 这是「深色模式漏改某个令牌」的编译期护栏。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
${colorNames.map((n) => `    pub ${n}: Rgba,`).join("\n")}
}

impl Palette {
    /// 按令牌名取值（名字与 globals.css 去掉 color- 前缀后一致，连字符换下划线）。
    pub fn get(&self, name: &str) -> Option<Rgba> {
        Some(match name {
${colorNames.map((n) => `            "${n}" => self.${n},`).join("\n")}
            _ => return None,
        })
    }

    /// 全部令牌名，顺序与结构体字段一致。
    pub const NAMES: &'static [&'static str] = &[
${colorNames.map((n) => `        "${n}",`).join("\n")}
    ];
}

pub const LIGHT: Palette = Palette {
${colorNames.map((n) => `    ${pad(n)}: ${hex(colors.get(n).value)},`).join("\n")}
};

pub const DARK: Palette = Palette {
${colorNames.map((n) => `    ${pad(n)}: ${hex(darkColors.get(n) ?? colors.get(n).value)},`).join("\n")}
};

/// 尺度令牌（px）。原生布局只许用这里的数字，不许写字面量。
pub const METRICS: Metrics = Metrics {
    radius_control: ${metrics.get("radius_control")}.0,
    radius_panel: ${metrics.get("radius_panel")}.0,
    radius_overlay: ${metrics.get("radius_overlay")}.0,
    control_height: ${metrics.get("control_height")}.0,
};

pub const FONT_SANS: &str = "${esc(fonts.get("font_sans") ?? "")}";
pub const FONT_MONO: &str = "${esc(fonts.get("font_mono") ?? "")}";

/// 无法机械映射成颜色的令牌（阴影、渐变）。原样保留：原生实现要复刻这些时
/// 从这里出发，而不是回头翻 CSS。
pub const RAW: &[(&str, &str, &str)] = &[
${rawPairs.join("\n")}
];
`;

if (checkOnly) {
  const current = readFileSync(outPath, "utf8");
  if (current !== generated) {
    console.error("设计令牌已漂移：tokens.rs 与 globals.css 不一致。");
    console.error("  修：node scripts/export-theme-tokens.mjs && git add shell/crates/theme/src/tokens.rs");
    process.exit(1);
  }
  console.log(`设计令牌零漂移（${colorNames.length} 个颜色，sha256 ${hash.slice(0, 12)}）`);
  process.exit(0);
}

writeFileSync(outPath, generated);
console.log(`已生成 ${outPath}`);
console.log(`  ${colorNames.length} 个颜色 × 浅/深，${metricOrder.length} 个尺度，${themeOnly.size} 个原样字符串`);
