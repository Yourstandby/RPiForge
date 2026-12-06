# 0006 · 下线原生 egui 壳，回到 Tauri

日期：2026-12　状态：已执行

## 决定

删掉 `shell/crates/ui`（egui/eframe 原生外壳，19863 行）、`shell/crates/theme`、
`shell/crates/orchestrator`（壳侧 fleet mini-orchestrator）与配套的原生专用脚本/文档。
交付物回到 `shell/ui`（React）+ `shell/src-tauri`（Tauri 2）这套，也就是 0002 选的那条路。

## 为什么

| 项 | 原生 egui | Tauri |
| --- | --- | --- |
| 富内容（Markdown / KaTeX / mermaid / 代码高亮 / 图片） | 全部自己实现，逐项补 | 浏览器白送，现在就全有 |
| 功能面（设置 11 分区、右栏 11 标签、命令面板、多会话） | 追着 Web 复刻，缺口清单越列越长 | 本来就是要复刻的那一份 |
| 一致性代价 | 每加一个界面元素都要做金图逐像素比对 | 没有「复刻」问题，基线就是它自己 |
| 依赖 | 单 exe，但要重写一切 | 依赖 WebView2 Runtime（Win10/11 自带） |

判断依据是实际投入产出：egui 那条路缺的从来不是「画得像」，而是**已经有的能力要重写一遍**
（图片渲染、富文本、内嵌网页、图表），而且每补一块都要额外造门禁。

## 这次删了什么

- 三个 crate：`shell/crates/ui`、`shell/crates/theme`、`shell/crates/orchestrator`
- 原生专用脚本：`smoke-native-live.sh`、`smoke-fleet.sh`、`export-fonts.mjs`、`export-icons.mjs`
- `scripts/golden.sh` 的 `compare-native` 与 parity 审计（没有原生窗口就没有被比的一方）
- `scripts/package.sh` 改为打 Tauri 壳；`scripts/verify-all.sh` 改为「Rust 单测 + 前端构建 + 金图（Web） + 真内核探针」
- egui 专属文档移到 `docs/archive/native-egui/`（`perf.md`、`compile-speed.md`、`runtime-perf.md`、
  `ui-parity.md`、`settings-wiring.md`、`handoff-missing.md`、`plan-remaining.json`、
  `0004-ui-scope.md`、`0005-multi-tab.md`）

## 保留了什么

- **内核零改动**这条边界没变：`core/pi-rust` 仍是 submodule，只当 `rpi --mode rpc` 外部进程。
- `shell/crates/core-rpc`（帧协议 / 启动参数 / 子进程客户端）与 `shell/crates/session-store`：
  Tauri 壳用的就是这两个，代码一行没动。
- 金图门禁（Web 基线）与 `tools/golden`：现在锁的是「前端产物不许漂」。

## 怎么回退

egui 那套在本地 tag `archive/egui-native`（**没有推远端**）。要看就：

```bash
git checkout archive/egui-native -- shell/crates/ui shell/crates/theme shell/crates/orchestrator
```

## 顺手记下的两个坑

1. `tauri.conf.json` 里的 `devUrl` 会让 **debug 构建**永远去连 `127.0.0.1:5273`，
   Vite 没起就只剩「ERR_CONNECTION_REFUSED」错误页。默认配置只留 `frontendDist`，
   HMR 用 `tauri.dev.conf.json` 覆盖。
2. 本机全局 `NODE_OPTIONS=--max-old-space-size=192`，`tsc --noEmit` 会 OOM（exit 134）。
   `scripts/dev-env.sh` 里撑到 4GB。
