# 本地怎么跑

## 一句话

```bash
. scripts/dev-env.sh                 # 必须：覆盖全局 CARGO_TARGET_DIR / NODE_OPTIONS / 内核路径
npm --prefix shell/ui install        # 首次
npm --prefix shell/ui run build      # 产出 shell/ui/dist（壳内嵌它）
cargo build -p rpiforge-shell        # 或 cargo run -p rpiforge-shell
```

壳是 Tauri 2：窗口里跑的是 WebView2，加载 `shell/ui/dist`（构建时内嵌）。
**不需要起任何 dev server。**

## 三个必须兜住的环境坑

| 坑 | 症状 | 兜法 |
| --- | --- | --- |
| 全局 `CARGO_TARGET_DIR` 指向别的项目 | 跑的是旧二进制 / 产物写到仓库外 | `export CARGO_TARGET_DIR="$PWD/target"` |
| 全局 `NODE_OPTIONS=--max-old-space-size=192` | `npm run build` 在 190MB 处 OOM（exit 134） | dev-env.sh 撑到 4GB |
| `tauri.conf.json` 里的 `devUrl` | debug 构建永远是一张「127.0.0.1 拒绝连接」 | 默认配置只留 `frontendDist`；HMR 用 `tauri.dev.conf.json` |

## 两种跑法

| 场景 | 命令 | 页面从哪来 |
| --- | --- | --- |
| 只是想看 / 验收（默认） | `cargo run -p rpiforge-shell` | 内嵌 `shell/ui/dist` |
| 改前端要 HMR | `cd shell/src-tauri && cargo tauri dev --config tauri.dev.conf.json` | `http://127.0.0.1:5273`（`beforeDevCommand` 自己起 Vite） |

改了前端源码要重编壳才会更新内嵌产物：`npm --prefix shell/ui run build` → `cargo build -p rpiforge-shell`。

## 排错：别靠截图猜，直接读页面

给 WebView2 开调试口再启动：

```bash
WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS="--remote-debugging-port=9222" \
  ./target/debug/rpiforge-shell.exe &
curl -s http://127.0.0.1:9222/json | head -c 200     # 看 url / title
```

判据：`url` 应为 `http://tauri.localhost/`（内嵌产物）。若是 `http://127.0.0.1:5273`，
说明这次构建还在按 devUrl 走 —— 检查 `tauri.conf.json` 是不是又被加回了 `devUrl`。

再进一步可以取页面真实文本（CDP `Runtime.evaluate` 读 `document.body.innerText`），
这比截图比对快，也不会被「渲染炸了但图还在」骗到。

## 全部门禁

```bash
sh scripts/verify-all.sh          # 内核零改动 → Rust 单测 → 前端构建 → 金图（Web）→ 真内核探针
sh scripts/verify-all.sh --fast   # 跳过抓图与真内核控制面探针
```

## 窗口边框：Tauri 是 `decorations: false`（页面自己画标题栏）

PiForge 的页面本身有一条 36px 标题栏（`components/TitleBar.tsx`，Electron 版靠
`titleBarStyle: "hidden"` + overlay 按钮）。Tauri 这边如果保留系统边框，就会出现
**系统标题栏「RPiForge」压着页面标题栏「PiForge」两层品牌**——就是那个「重复」。

现在的做法：

| 部分 | 谁负责 |
| --- | --- |
| 窗口边框 | 无（`tauri.conf.json` → `app.windows[0].decorations: false`） |
| 拖动 | 页面标题栏的 `data-tauri-drag-region` |
| 最小化 / 最大化 / 关闭 | `components/WindowControls.tsx`（右上角，3×46px，桌面版才有） |
| 标题栏右侧留白 | `globals.css` → `html[data-shell="tauri"] .app-titlebar-inner { padding-right: 138px }` |

**权限**（踩过：按钮画出来了但点了没反应）：

```
Tauri 2 的 core:default 只带 core:window:default —— 那是读类命令（is_maximized / title …）。
minimize / toggle_maximize / close / start_dragging 这些「写操作」必须逐条 allow，
否则 invoke 直接回 "window.minimize not allowed"，前端不接住就是「点了没反应」。
```

`capabilities/default.json` 里现在显式列了：allow-minimize / allow-unminimize /
allow-toggle-maximize / allow-maximize / allow-unmaximize / allow-close /
allow-start-dragging / allow-set-focus。**改窗口行为前先看这个文件。**

判据（排障时按这个查）：页面里 `document.documentElement.dataset.shell === "tauri"`、
`[data-window-control]` 有 3 个、`is_decorated` 为 `false`，且
`plugin:window|minimize` 这类 invoke 回 OK 而不是 "not allowed"。

注意：金图基线是在无头 Edge 里抓的，而抓图用的 `scripts/golden/mock-bridge.js`
**会**注入 `__TAURI_INTERNALS__` 替身（否则 `@tauri-apps/api` 一 import 就炸），
所以三个窗口按钮在基线里是**真的画出来的**，`html[data-shell="tauri"]` 的 138px 留白也生效。

这条踩过一次：加按钮后 ssim 从 1.0000 掉到 0.9997（最大差 145，脏像素 0.01%），
一开始以为「无头环境不渲染」。连跑三次同值 → 是稳定差异而不是竞态，
于是按规矩刷新基线，复核回到 1.0000。**下次再改标题栏，先连跑三次再判断。**

