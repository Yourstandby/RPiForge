# RPiForge

**pi-rust 内核 + 原生桌面外壳。**

内核是 [pi-rust](https://github.com/bigfish1913/pi-rust)（Rust 原生 agent 运行时 `rpi-*`），
零改动、以 submodule 跟随上游发版；外壳是 egui/eframe 0.38 画的**原生**界面（不是 webview），
视觉与交互以 Web 版 PiForge 为基准逐像素复刻，一致性由金图门禁度量。

## 铁律：内核零改动

`core/pi-rust` 停在上游发布 tag 上。**不 fork、不打补丁、不写一行代码**，也不 link 它的 crate：
壳与内核之间只有 `rpi --mode rpc` 的 JSONL 帧。升级 = 移指针 + 跑契约校验。

```bash
sh scripts/verify-all.sh          # 全部门禁（推荐入口）：内核零改动 → 单测 → 金图 → parity → 真内核探针 → live 冒烟
sh scripts/verify-all.sh --fast   # 快循环：跳过抓图与 live 冒烟
sh scripts/check-core.sh          # 只做零改动 + 基线校验
sh scripts/upgrade-core.sh <tag>  # 升级内核，校验失败自动退回
```

## 分层

```
shell/crates/ui        原生外壳（egui/eframe）   转录 · 输入卡 · 控制面 · 右栏 · 审批卡片
      │  同一个进程内：runtime 线程跑 current_thread tokio
shell/crates/core-rpc  帧解析 · 启动参数 · 子进程客户端（无 GUI 依赖，可单测）
      │  stdin/stdout，一行一帧
core/pi-rust           pi-rust（submodule，零改动）  agent loop · 工具 · provider · 持久化

shell/ui + shell/src-tauri   Web 版（React + Tauri）：设计参照 + 金图基线来源，也是能力对照表
```

边界是**进程边界**：壳永远拿不到内核的进程内对象。这也是内核能整块升级的原因。

## 快速开始

```bash
# 1. 内核（submodule，零改动）
cargo build --release --manifest-path core/pi-rust/Cargo.toml -p rpi-cli

# 2. 原生外壳：连内核开窗口
export PI_RPI_BINARY="$PWD/core/pi-rust/target/release/rpi.exe"
cargo run -p rpiforge-ui

# 3. 只看一帧（金图基线的状态，不连内核）
cargo run -p rpiforge-ui -- --shot build/golden/native/shell-light --theme light

# 4. 端到端冒烟（假模型 → 内核 → 界面，不需要真凭据）
sh scripts/smoke-native-live.sh
```

排障入口（都不开窗口、不需要内核）：

```bash
cargo run -p rpiforge-ui -- --list-sessions                 # 扫到哪些内核会话
cargo run -p rpiforge-ui -- --replay .pi/native-session/events.jsonl   # 离线重建转录
cargo run -p rpiforge-ui -- --journal --session-dir .pi/native-session  # 这次下发过哪些命令
```

## 已实现（原生外壳）

| 面 | 内容 |
| --- | --- |
| 转录 | markdown（标题/列表/引用/粗体/行内代码）、代码高亮 8 类 token、代码块「复制」写系统剪贴板、工具调用结构化存储（按 toolCallId 把结果配回调用）+ 点行展开参数与结果、虚拟化 + 排版缓存 |
| 控制面 | 模型（set_model）· 思考强度（get_available_thinking_levels / set_thinking_level）· 计划模式（set_active_tools 只读子集）· 压缩上下文（compact）· 协作分段控件（内核无此命令，按能力写缺口） |
| 权限 | 文件 IO 三档：只读 / 可写 / 询问（询问档弹审批卡片，允许才执行）；外部工具同样走这条队列 |
| 桌面工具 | 壳向内核注册并执行 `desktop_open_url` · `desktop_clipboard_read` · `desktop_clipboard_write` · `desktop_notify` |
| 右栏 | Git 改动清单（status + numstat）→ 点行展开 diff，列表与 diff 独立滚动；工具条 Git 按钮在「文件 / Git」面板间切换 |
| 会话 | 列表滚动 / 悬停删除 / 双击重命名（壳侧 `titles.json` 覆盖，不动内核会话文件）/ 带 `--resume` 切内核 |
| 输入 | Enter 发送、Shift+Enter 换行、IME、多行向上长（≤4 行）、`@` 引用补全、拖拽文件 |
| 可观测 | `journal/commands.jsonl` 记录壳下发命令；`--replay` 用实时同一条解析路径离线重建

## 性能与一致性（实测）

| 指标 | 值 |
| --- | --- |
| 转录渲染（只量 `shell::draw` 的 CPU） | 800 条 p50 0.39ms / 4000 条 p50 0.44ms（关缓存与裁剪的基线：8.90ms / 38.68ms，23× / 88×） |
| 金图 SSIM（原生 vs Web，阈值 0.97） | 浅色 0.9760 · 深色 0.9723 |
| 逐元素审计（parity） | 20 个有内容节点：缺元素 0 · 多画 0 · 偏差 5（浅色）/ 4（深色） |
| 单测 | 95 个（含跨行三引号、base64 向量、标题覆盖、时钟无关的纯函数、SVG path 连写数字） |

一致性怎么度量：DOM 快照当清单，逐节点比「对比像素占比」；整体用 SSIM 兜底。
口径与踩过的坑写在 `docs/dev/golden.md`（含两条：容器不参与比对、阈值取 18）。

## 文档

| 文件 | 内容 |
| --- | --- |
| `docs/decisions/0001-zero-patch-core.md` | 内核零改动的决定、拦截项、发现缺陷怎么办 |
| `docs/decisions/0002-tauri-shell.md` | 为什么 Tauri + Rust、为什么不 link 内核 crate、命令面、风险 |
| `docs/decisions/0003-no-compromise-gates.md` | 不可妥协的五条约束与对应门禁 |
| `docs/decisions/0004-ui-scope.md` | 界面范围：哪些明确不做、哪些做了一半边界在哪、新增缺口的三个判据 |
| `docs/decisions/0005-multi-tab.md` | 多标签页的设计稿与代价：为什么暂不做、做的时候分两步 |
| `docs/contract/kernel-contract.md` | 壳的能力契约 × 内核命令/事件逐项对照与缺口 |
| `docs/contract/upstream-pin.md` | 当前 tag、协议基线、升级流程、本机加密坑 |
| `docs/dev/run.md` | 本地构建与运行 |
| `docs/dev/golden.md` | 金图门禁口径、位移扫描方法、parity 审计 |
| `docs/dev/ui-parity.md` | 逐元素一致性审计报告（缺元素 / 多画 / 偏差） |
| `docs/dev/release.md` | 一条命令验完、打包、内核升级演练与回滚 |
| `docs/dev/perf.md` · `docs/dev/runtime-perf.md` · `docs/dev/compile-speed.md` | 渲染/运行时/编译的性能记录 |

## 还没有的（诚实清单）

- 外部工具只有桌面集成那四个；浏览器自动化、多机协作没有宿主实现
- 协作模式的内核侧命令不存在（v0.36.0），开关只到「标签状态 + 状态行提示」
- 可分发包有了（`sh scripts/package.sh` 出 `dist/RPiForge-win64/` 与 zip，壳与内核并排、双击即跑）；安装包/签名/自动更新还没做
- 会话删除是不可撤销的磁盘删除（没有回收站）

## 目录

```
core/pi-rust          内核 submodule（零改动）
shell/crates/ui       原生外壳（主线）
shell/crates/core-rpc 帧协议 / 子进程客户端
shell/crates/theme    设计令牌（浅/深两套一一对应）
shell/crates/{orchestrator,session-store}  多机 worker / 壳侧日志（备用）
shell/ui + shell/src-tauri   Web 版（参照与基线）
tools/golden          金图门禁（compare / hotspots / ink / parity）
scripts               门禁与冒烟脚本（verify-all 是入口）
```
