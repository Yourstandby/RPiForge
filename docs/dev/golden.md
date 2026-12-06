# 金图门禁

## 它锁什么

锁 **前端产物不许漂**：`shell/ui/dist` 在固定视口（1320×880，dpr 2）下的每个场景，
逐像素与 `shell/ui/goldens/web` 里的基线比。

2026-12 之后没有「原生 vs Web」这条比对了：原生 egui 壳已下线
（`docs/decisions/0006-drop-native-shell.md`），`golden.sh compare-native` 与 parity
逐元素审计随之删除——没有原生窗口，就没有被比的一方。

## 怎么跑

```bash
sh scripts/golden.sh check      # 自检 + 抓图 + 比对（CI 用）
sh scripts/golden.sh capture    # 只抓图到 build/golden/actual
sh scripts/golden.sh update     # 刷新基线（先人眼看差异图）
sh scripts/golden.sh selfcheck  # 只跑自检：浅色基线 vs 深色图必须判红
sh scripts/golden.sh show <png.b64>   # 把 base64 基线解成临时 PNG 打开
```

抓图链路：`scripts/golden/capture.mjs` 起一个静态 server 服务 `dist`，用本机 Edge 的
无头模式 + CDP 截图，`scripts/golden/mock-bridge.js` 在最早期注入替身 Tauri 桥
（`Page.addScriptToEvaluateOnNewDocument`，早于 app import `@tauri-apps/api`）。

## 阈值与判据

见 `shell/ui/goldens/manifest.json`：`ssim` 卡结构、`mean_delta` 卡整体偏色、
`bad_pixel_ratio` 卡局部错位/缺组件。**放宽任何阈值都要写在提交信息里。**

## 两条踩过的坑

1. 抓图必须等静帧：连抓两次不一致就再等，否则金图随机红（`capture.mjs` 里的 retry）。
2. 图片在仓库里只能存 `.png.b64`：本机安全软件会把 `.png` 改写成密文。

## 刷新基线的规矩

连跑三次 `check` 确认是**稳定差异**（而不是动画/字体竞态）再 `update`，
提交信息里写清「为什么这次的视觉变化是对的」。
