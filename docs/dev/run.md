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
