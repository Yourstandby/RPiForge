# 0002 壳用 Tauri + Rust 重写，内核保持子进程

- 状态：已定
- 日期：2026-12-05
- 取代：PiForge 的 Electron + TS agent-host 形态（参考实现，不继承）

## 决定

1. 壳 = **Tauri 2**：前端 React + TypeScript（Vite），后端 Rust（`shell/src-tauri`）。
2. 内核 = 子进程：壳只跟 `rpi --mode rpc` 交换 JSONL 帧，**不 link 任何 `rpi-*` crate**。
3. 协议层独立成 `shell/crates/core-rpc`，不依赖 Tauri、不依赖内核源码，单测可跑。
4. 不继承 Electron / Next.js / `agent-host` 的 Node 侧实现：参考它的能力划分
   （`AgentRuntimeHost` 的 5 项能力、会话注册表、审批账本、断点转交），代码重写。

## 为什么不在 Rust 里直接 link `rpi-*`

Rust 侧确实可以 link（`rpi-runtime` 就是为嵌入设计的），但会破坏铁律 0001 的核心收益：

| 维度 | 子进程 + 帧 | link crates |
| --- | --- | --- |
| 内核升级 | 移 submodule 指针，跑协议校验 | 每次上游改 API 都要改壳，可能要跟着改 tokio/serde 版本 |
| 编译耦合 | 无 | 壳与内核同一 workspace 的依赖图，锁步编译 |
| 能力判定 | `ready` 帧自报 `supportedCommands` | 编译期就知道，但编译不过就整体挂 |
| 崩溃隔离 | 内核 panic 只死一个会话进程 | 内核 panic 打死整个应用 |
| 代价 | 序列化开销、每会话一个进程 | — |

当前规模（单机桌面、几到几十个会话）子进程成本可接受。**改判触发条件**写在这里：
若要同时跑上百个 agent、或需要内核的模型目录/凭据解析 API（`rpi-runtime` 的
`catalog`/`auth_status`/`resolve`），再单独引入 `rpi-runtime`（只依赖它，不依赖
`rpi-cli`/`rpi-tui`），并另写 ADR 说明怎么在零改动前提下锁版本。

## 为什么不用 Electron

- 少一层 Node：壳的后端逻辑本来就要碰进程、文件、凭据，Rust 一次写完，不用 TS/Rust 双份。
- 打包体积与内存：Tauri 用系统 WebView2，不随包带 Chromium。
- 与内核同语言：审批、路径规范化、进程监管这些活可以抄内核侧的写法，少一处语义分叉。

代价，接受：Windows 依赖 WebView2 运行时（Win10+ 通常自带）；Tauri 生态插件不如 Electron 丰富，
需要插件时优先自己写 Rust 命令，而不是引入权限面更大的插件。

## 前端形态

- 参考 PiForge 的组件栈（React + Radix/shadcn + Tailwind），但**先纯 CSS**：
  UI 还没定形，先别引设计系统。等会话列表/工具卡片/差异视图成形再上 Tailwind。
- 不做 SSR（PiForge 用 Next）：桌面壳不需要服务端渲染，也不需要 Node 侧路由。
- 前端只做两件事：`invoke` 调命令、`listen("rpi:event")` 收事件。不解析协议语义，
  增量拼装只在 `App.tsx` 的展示层做（`snapshot` 模式给的是完整消息，壳不重写内核拼装）。

## 命令面

| 前端命令 | 内核帧 | 备注 |
| --- | --- | --- |
| `start_session` | 起进程 + 等 `ready` | 会话目录由壳给（`app_data_dir/sessions`），不污染用户项目 |
| `send_prompt` | `{"type":"prompt","message":…}` | 上游 PromptPayload 认 message/content/prompt 三个字符串键 |
| `abort` | `{"type":"abort"}` | 另有 `stop_run`：中断一轮 vs 停整条 run，语义不同 |
| `get_state` | `{"type":"get_state"}` | 当前模型、思考档位、叶子、队列 |
| `set_model` | `{"type":"set_model","provider","modelId"}` | provider 由内核归一化后回传 |
| `rpc_call` | 任意帧 | 兜底：内核有 40+ 命令，不逐个包成类型化命令 |

所有命令先做能力判定（`ready` 帧的 `supportedCommands`），缺能力就报错，不静默降级。

## 风险

1. **每会话一个进程**：几十个会话时内存随会话线性增长。缓解：会话闲置即关（`close_session`），
   真要保活再看内核的 shared host。
2. **Tauri 2 版本演进**：`tauri.conf.json` schema 与 capabilities 随大版本变。缓解：锁 2.x，
   升级前先跑 `cargo check -p rpiforge-shell` 与 `npx tauri dev` 一次。
3. **WebView2 缺省**：老系统上装不上。缓解：安装包里带 WebView2 bootstrapper（P5 做）。
