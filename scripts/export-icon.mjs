#!/usr/bin/env node
/**
 * 2026-12 注意：原生 egui 壳已下线（docs/decisions/0006-drop-native-shell.md），
 * 本脚本里「→ 原生位图资产（shell/crates/ui/assets/icon.png.b64）」那部分输出已无消费者。
 * 现在仍然使用的是「→ Web 的 logo.svg」与 Tauri 的 icons/ 那一套。
 */
/**
 * RPiForge 品牌图标 → 原生位图资产 + Web 的 logo.svg。
 *
 * 源：RPiForge.ico/RPiForge.ico（实际是 1376×1696 的无 alpha PNG，扩展名不准）。
 *
 * 为什么要裁切 + 补正方形：图标要同时用在标题栏 22×22、空态 hero 64×64、窗口图标
 * 32×32，而源图是竖版。直接拉伸会变形，所以先用「与角落像素比色」的办法找出内容包围盒，
 * 裁掉多余留白，再把内容居中放进正方形画布（补透明边），Web 与原生拿到同一张方图。
 *
 * 产物：
 *   shell/crates/ui/assets/icon.png.b64   原生侧纹理（include_str! 嵌入）
 *   shell/ui/public/logo.svg              Web 侧 <img src="/logo.svg"> 用（内嵌同一张 PNG）
 *
 *   node scripts/export-icon.mjs
 */
import { readFileSync, writeFileSync, mkdirSync, existsSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { createRequire } from "node:module";

const here = dirname(fileURLToPath(import.meta.url));
const root = resolve(here, "..");
// sharp 装在 shell/ui/node_modules 里：从那个 package.json 解析，别指望仓库根有 node_modules
const requireFromUi = createRequire(join(root, "shell/ui/package.json"));
const sharp = requireFromUi("sharp");
const src = join(root, "RPiForge.ico/RPiForge.ico");
const outAsset = join(root, "shell/crates/ui/assets/icon.png.b64");
const outSvg = join(root, "shell/ui/public/logo.svg");

if (!existsSync(src)) {
  console.error("缺源图标：" + src);
  process.exit(1);
}

const img = sharp(src);
const meta = await img.metadata();
const { data, info } = await img.ensureAlpha().raw().toBuffer({ resolveWithObject: true });
const { width: w, height: h, channels: ch } = info;

// 以四角像素的众数当背景色，找出「非背景」的内容包围盒
const corner = (x, y) => {
  const i = (y * w + x) * ch;
  return [data[i], data[i + 1], data[i + 2]];
};
const bg = corner(0, 0);
const tol = 12;
let x0 = w, y0 = h, x1 = 0, y1 = 0;
for (let y = 0; y < h; y++) {
  for (let x = 0; x < w; x++) {
    const i = (y * w + x) * ch;
    const d = Math.max(
      Math.abs(data[i] - bg[0]),
      Math.abs(data[i + 1] - bg[1]),
      Math.abs(data[i + 2] - bg[2]),
    );
    if (d <= tol) continue;
    if (x < x0) x0 = x;
    if (x > x1) x1 = x;
    if (y < y0) y0 = y;
    if (y > y1) y1 = y;
  }
}
if (x1 <= x0 || y1 <= y0) {
  x0 = 0; y0 = 0; x1 = w - 1; y1 = h - 1;
}
const cw = x1 - x0 + 1;
const chh = y1 - y0 + 1;
const side = Math.max(cw, chh);
const padX = Math.round((side - cw) / 2);
const padY = Math.round((side - chh) / 2);

// 裁到内容（单独一次管道：sharp 内部操作顺序固定，extend 会排在 resize 之后，
// 所以补边不能和 resize 写在同一个管道里）
const cropped = await sharp(src)
  .ensureAlpha()
  .extract({ left: x0, top: y0, width: cw, height: chh })
  .png()
  .toBuffer();
// 等比放进 256×256 正方画布（透明补边，绝不拉伸变形）
const png = await sharp(cropped)
  .resize(256, 256, { fit: "contain", background: { r: 0, g: 0, b: 0, alpha: 0 } })
  .png()
  .toBuffer();

mkdirSync(dirname(outAsset), { recursive: true });
writeFileSync(outAsset, png.toString("base64"));

const svg = [
  '<svg xmlns="http://www.w3.org/2000/svg" width="256" height="256" viewBox="0 0 256 256">',
  '  <image width="256" height="256" href="data:image/png;base64,' + png.toString("base64") + '"/>',
  '</svg>',
  '',
].join("\n");
writeFileSync(outSvg, svg);

console.log(
  "源 " + meta.width + "×" + meta.height +
  "，内容包围盒 " + cw + "×" + chh + " @(" + x0 + "," + y0 + ")" +
  "，正方形边 " + side + " → 256×256，" + png.length + " bytes",
);
console.log(outAsset);
console.log(outSvg);
