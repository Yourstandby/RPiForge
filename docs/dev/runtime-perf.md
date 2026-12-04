# 运行态基线：冷启动、内存、首帧

这三项是「厚重」的真实来源：磁盘体积小（前端产物 6.9 MB，不带 Chromium），
但 WebView2 的渲染进程会吃掉几百 MB。数字如下，方法可复跑。

## 实测（本机 Windows，release 构建，热缓存）

| 指标 | 值 | 说明 |
| --- | --- | --- |
| 后端就绪 `perf backend_ready` | **~2.9 s** | 进程进入到 setup 完成；包含 WebView2 环境初始化 |
| 进程树 RSS | **607 MB** | shell 97 MB + WebView2 6 个进程 510 MB |
| 前端产物 | 6.9 MB / 主包 2.5 MB | 主包 gzip 782 KB |
| release 壳二进制 | 见下 | `target/release/rpiforge-shell.exe` |

结论：**内存大头是 WebView2，不是我们的 Rust 代码**（壳进程 97 MB，含 tokio、会话缓存、
两套 crate）。这也是 Tauri 相对 Electron 的净收益：不打包 Chromium，但渲染进程照样要开。

## 怎么复跑

```bash
npm --prefix shell/ui run build                      # 前端产物（release 用它，不需要 vite）
cargo build --release -p rpiforge-shell
PI_RPI_BINARY=core/pi-rust/target/release/rpi.exe ./target/release/rpiforge-shell.exe &
powershell -File scripts/bench-app.ps1               # 进程树 RSS
grep "perf " "$APPDATA/cn.yourstandby.rpiforge/rpiforge-debug.log"   # 启动/首帧埋点
```

埋点位置：Rust 在 `lib.rs` 的 `run()` 起点与 setup 末尾各记一次；前端在 `main.tsx`
记录 `ui_first_frame`（requestAnimationFrame）与 `ui_ready`（1.2s 后 DOM 稳定）。
两者都写进 `rpiforge-debug.log`，冷启动回归可以直接对比。

## 已知可优化项（按收益排序）

1. **主包 2.5 MB**：Workbench 静态 import 了设置/模型/MCP 等十几个重面板。改成
   `React.lazy` + `Suspense` 后首屏 JS 预计砍半（这些面板只有点开才需要）。
   代价：与 vendored 的 PiForge 源码产生第一处结构差异，需要在
   `scripts/sync-piforge-ui.sh`（待建）里显式保留。
2. **`perf backend_ready` 2.9 s**：主要花在 WebView2 环境初始化，属于 Tauri 固有成本；
   能做的是「窗口先白屏后填充」改成骨架屏，观感更快，实际耗时不变。
3. **WebView2 510 MB**：可尝试关闭 GPU 合成（`--disable-gpu`）换取内存，但滚动/动画
   会变卡；不建议在默认配置里开。

## 第四轮：面板按需加载（2026-12-05）

Workbench 静态 import 了 14 个重面板（设置、模型、MCP、技能、导出、文件面板…）。这些只有
用户点开才需要，却全部进了首屏主包。改成 `React.lazy` + `Suspense` 后：

| 指标 | 之前 | 之后 |
| --- | --- | --- |
| 主包（min） | 2,546 KB | **1,478 KB** |
| 主包（gzip） | 782 KB | **459 KB** |
| 首屏 JS 体积 | 100% | 58% |

这是对 vendored PiForge 源码的**第一处结构性改动**，已记进 `shell/ui/src/rpiforge/VENDORED-PATCHES.md`，
同步上游时必须保留。

## 待修：release 模式白屏（这一轮发现的真问题）

`cargo build --release` 出来的壳窗口是白的：二进制里能找到嵌入的 HTML 与资产（exe 9 MB ≈
2 MB 代码 + 6.9 MB 资产），但 UI 的 JS 完全没执行（诊断日志里只有 Rust 的 `backend_ready`，
没有前端任何一条埋点）。dev 模式同样的代码一切正常。

怀疑方向：Vite 产出的 `<script crossorigin>` 与 Tauri 自定义协议（`tauri://localhost` /
`http://tauri.localhost`）的 CORS 处理冲突。下一步先试 `base: "./"` 与去掉 `crossorigin`，
再不行就在 `tauri build` 的产物上抓 WebView2 的 console（注册 `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS`）。

## 第五轮：分发包 71 MB → 26 MB（-63%），release 白屏修好（2026-12-05）

### 体积

| 组成 | 之前 | 现在 | 做法 |
| --- | --- | --- | --- |
| 内核 `rpi.exe` | 54.5 MB | **14.8 MB** | 构建参数：`lto=fat`、`codegen-units=1`、`opt-level="z"`、`panic="abort"`（**不改内核源码**，只用 `--config`） |
| 壳 `rpiforge-shell.exe` | 9.9 MB | **11.2 MB** | `lto=fat` + `codegen-units=1` + `strip`。变大是因为资产嵌入方式变了（见下），净收益在前端不再单独分发 |
| 前端 `dist` | 6.9 MB | 6.9 MB | 已嵌入壳二进制，不单独分发 |
| **分发包合计** | **71 MB** | **26 MB** | 内置 WebView2 由系统提供，零分发成本 |

`opt-level="z"` 的取舍：内核冒烟（协议握手、get_state、get_messages、v4 接回、无凭据报错）在
14.8 MB 的 slim 二进制上全部通过。若后续发现运行时慢，可换 `opt-level="s"`（约 +2 MB）。

### release 白屏：真因不是 CORS

之前的判断是错的。真因：**`cargo build --release` 不会嵌入前端资产**，Tauri 用 `devUrl`
（`http://127.0.0.1:5273/`）当页面地址；vite 没跑就白屏。

验证方式：`WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9222` 起 release，
读 CDP `/json/list` —— 修之前 URL 是 `http://127.0.0.1:5273/`，修之后是 `http://tauri.localhost/`。

**正确构建命令**（必须走 CLI，它会设置 `TAURI_ENV` 让资产嵌入）：

```bash
cd shell && ../shell/ui/node_modules/.bin/tauri build --no-bundle
```

修好后 release 实测：`perf ui_first_frame 75.6ms / ui_ready 1275.9ms / elements 460`，
前端 JS 正常执行。

顺带加了两处诊断（保留）：`index.html` 内联启动探针（窗口标题变 `BOOT-OK` / `BOOT-ERR <msg>`），
以及 vitest 无关的 `base: "./"` + 去掉 `crossorigin`（对自定义协议更稳妥）。

### 内存（release，private 去重口径）

| 进程 | RSS | Private |
| --- | --- | --- |
| 壳 | 44 MB | **12 MB** |
| WebView2 ×6 | 740 MB | **552 MB** |
| 合计 | 785 MB | **564 MB** |

壳进程只有 12 MB private —— Rust 侧已经没什么可压的。剩余 552 MB 全在 Chromium 渲染进程里，
下一步的内存优化（B 项）只能从「少挂组件 / 限 V8 堆 / 虚拟化长列表」入手。
