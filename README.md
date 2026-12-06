# RPiForge

**pi-rust 内核 + Tauri 2 桌面壳。**

内核是 [pi-rust](https://github.com/bigfish1913/pi-rust)（Rust 原生 agent 运行时 `rpi-*`），
零改动、以 submodule 跟随上游发版；壳是 Tauri 2 + React（`shell/ui`），界面就是要复刻的那一份
PiForge 界面本身——没有「原生重绘一套」这条路线了（决策见
`docs/decisions/0006-drop-native-shell.md`）。

## 铁律：内核零改动

`core/pi-rust` 停在上游发布 tag 上。**不 fork、不打补丁、不写一行代码**，也不 link 它的 crate：
壳与内核之间只有 `rpi --mode rpc` 的 JSONL 帧。升级 = 移指针 + 跑契约校验。

```bash
sh scripts/verify-all.sh          # 全部门禁
sh scripts/verify-all.sh --fast   # 快循环：跳过抓图与真内核控制面探针
sh scripts/check-core.sh          # 只做零改动 + 基线校验
sh scripts/upgrade-core.sh <tag>  # 升级内核，校验失败自动退回
```

## 分层

```
shell/ui              React 19 + Vite + Tailwind：界面（对照的基准就是它自己）
      │  @tauri-apps/api invoke
shell/src-tauri       Tauri 2 后端：命令面 api.rs / commands.rs，起内核子进程、转发帧
      │  shell/crates/core-rpc：帧解析 · 启动参数 · 子进程客户端（无 GUI 依赖，可单测）
      │  stdin/stdout，一行一帧
core/pi-rust          pi-rust（submodule，零改动）  agent loop · 工具 · provider · 持久化
```

边界是**进程边界**：壳永远拿不到内核的进程内对象。这也是内核能整块升级的原因。

## 怎么跑

```bash
. scripts/dev-env.sh                # 覆盖全局 CARGO_TARGET_DIR / NODE_OPTIONS / 内核路径
npm --prefix shell/ui install       # 首次
npm --prefix shell/ui run build     # 产出 shell/ui/dist（壳构建时内嵌）
cargo run -p rpiforge-shell
```

细节（HMR、排错、WebView2 调试口）见 `docs/dev/run.md`。

## 门禁

| 门禁 | 内容 |
| --- | --- |
| 内核零改动 | `scripts/check-core.sh`：submodule 指针 + 工作区干净 + 上游契约 |
| Rust 单测 | `cargo test --workspace`（core-rpc 帧协议 / session-store / golden 工具） |
| 前端类型 + 构建 | `npm --prefix shell/ui run build`（tsc --noEmit + vite build） |
| 金图（Web 基线） | `sh scripts/golden.sh check`：用无头 Edge 抓 `shell/ui/dist`，与 `shell/ui/goldens/web` 比 SSIM；自检「浅色 vs 深色必须判红」 |
| 真内核探针 | `rpiforge-core-rpc --example smoke` / `controls` |

## 打包

```bash
sh scripts/package.sh --build     # 前端 + 壳 + 内核 → dist/RPiForge-win64/ + zip
```

包内：`rpiforge-shell.exe`（内嵌前端）、`rpi.exe`（内核）、图标、内核许可证。
壳按「与壳同目录」找内核，不需要配环境变量。运行时依赖 Windows 自带的 WebView2。

## 环境坑（都踩过，`scripts/dev-env.sh` 已兜住前两个）

| 坑 | 症状 |
| --- | --- |
| 全局 `CARGO_TARGET_DIR` 指向别的项目 | 跑的是旧二进制 / 产物写到仓库外 |
| 全局 `NODE_OPTIONS=--max-old-space-size=192` | `npm run build` 在 190MB 处 OOM（exit 134） |
| `tauri.conf.json` 写 `devUrl` | debug 构建永远是一张「127.0.0.1 拒绝连接」 |

## 文档

| 文件 | 内容 |
| --- | --- |
| `docs/contract/kernel-contract.md` | 壳的能力契约 × 内核命令/事件逐项对照 |
| `docs/contract/upstream-pin.md` | 当前 tag、协议基线、升级流程 |
| `docs/dev/run.md` | 本地构建、两种跑法、排错 |
| `docs/dev/release.md` | 打包与内核升级演练 |
| `docs/dev/golden.md` | 金图门禁口径与阈值 |
| `docs/decisions/0002-tauri-shell.md` | 为什么是 Tauri |
| `docs/decisions/0006-drop-native-shell.md` | 为什么下线原生 egui 壳、删了什么、怎么回退 |
| `docs/archive/native-egui/` | 已归档的原生壳文档（含当时的能力边界清单） |

## 目录

```
core/pi-rust              内核 submodule（零改动）
shell/ui                  React 界面（Tauri 前端）
shell/src-tauri           Tauri 后端（命令面 + 内核子进程）
shell/crates/core-rpc     帧协议 / 启动参数 / 子进程客户端
shell/crates/session-store 壳侧会话日志
tools/golden              金图比对器
tools/mock-llm            假模型（冒烟用）
scripts                   门禁 / 打包 / 升级脚本
```
