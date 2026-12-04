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
