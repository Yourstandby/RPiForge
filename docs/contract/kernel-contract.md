# 内核契约对照

对照的两份源码：

- 壳侧：`PiForge/agent-host/runtimes/agent-runtime.ts`（抽象）+ `rpi-protocol.ts` / `rpi-client.ts` / `rpi-runtime.ts`（rpi 适配）
- 内核侧：`pi-rust/crates/rpi-cli/src/rpc/protocol.rs`（帧与命令集）+ `modes.rs`（命令分发）

## 1. 壳定义的会话契约

`AgentRuntimeSession`：`runtimeId` · `sessionId` · `capabilities` · `sdk` ·
`sendPrompt` · `abort` · `onEvent` · `getMessages?` · `getState?` · `setModel?` · `dispose`
`AgentRuntimeHost`：`id` · `start` · `createSession` · `dispose`
能力枚举：`sdk-session | prompt | abort | events | model`

## 2. 逐项对照

| 壳的能力/方法 | 内核侧等价物 | 结论 |
| --- | --- | --- |
| `sdk-session` | 无。rpi 没有进程内会话对象，壳侧 `sdk` 恒为 `null` | **结构性缺失**，只有 pi(TS) 底座有 |
| `prompt` | `{"type":"prompt"}` | 通 |
| `abort` | `{"type":"abort"}` / `{"type":"stop_run"}` | 通（两档语义要区分：中断一轮 vs 停整条 run） |
| `events` | stdout 事件帧，`ready` 自报 `supportedEvents` | 通，取 `--rpc-message-updates snapshot` |
| `model` | `{"type":"set_model","provider":…,"modelId":…}` | 通，provider 由内核归一化后回传 |
| `getMessages?` | `get_messages` / `get_message_summaries` / `get_message_window` / `get_history` | 通，且内核更强（分页 + 窗口） |
| `getState?` | `get_state` | 通（当前模型、思考档位、叶子、队列） |

结论：**五个能力里四个可直接映射，`sdk-session` 永久缺口**。壳里所有
`session.sdk` 分支都必须在切到 rpi 时走 `null` 路径，不能留「拿到 sdk 就当 pi 用」的假设。

## 3. 内核提供、壳还没用上的

`protocol.rs` 的命令集远大于壳当前调用的三条：

- 持久化：`get_durable_state` `durable_mutate` `get_durable_request` `get_durable_runs`
- 历史：`get_session_branch` `get_session_branch` `get_tool_program_branch`
- 队列：`get_queue` `queue_message` `cancel_queued` `clear_queue`
- 工具程序：`get_tool_program_children` `get_tool_program_child_phases` `get_tool_program_child_body`
- 包命令：`list_package_commands` `invoke_package_command` `execute_command`
- 资源：`get_resource_state` `get_stats`

外部工具帧的壳侧策略（原生外壳）：收到 external_tool_request 立刻回
{"type":"external_tool_response","requestId":…,"cancelled":true}，并写状态行说明原因——
原生壳没有浏览器/桌面等宿主实现，「允许」等于要壳自己执行该工具，所以先只做拒绝，
不让内核等到超时。frame 形状来自 rpc/external_tools.rs::respond（requestId + result/error/cancelled 三选一）。

外部工具的壳侧能力（2026-12 起原生外壳）：用 `configure_external_tools` 注册四个桌面工具
（desktop_open_url / desktop_clipboard_read / desktop_clipboard_write / desktop_notify），
内核接受后会把它们并进 activeTools（探针实测回包里有这四个名字）。
请求 `external_tool_request` 的执行结果按 `validate_result` 的形状回包：
`{"result":{"content":[{"type":"text","text":…}]}}`；失败回 `{"error":"…"}`；拒绝回 `{"cancelled":true}`。
只读档一律拒绝，可写档直接执行，询问档先入审批队列。

控制面（2026-12 起原生壳已用上）：`set_model` · `get_available_thinking_levels` ·
`set_thinking_level` · `get_available_models`，形状由 `core-rpc` 的控制面探针固化
（`cargo run -p rpiforge-core-rpc --example controls`，实机回读模型与档位）。

事件侧（`SUPPORTED_EVENTS`）：`extension_ui_request` · `session_entry_committed` ·
`external_tool_request`(+closed) · `file_io_request`(+closed) · `tool_program_child_*`。

## 4. 壳有、内核需要对接的四处

| 缺口 | 壳现状 | 内核侧接口 | 动作 |
| --- | --- | --- | --- |
| 审批 / 权限 | `authorization-ledger.ts`、`agent-guards.ts` 在壳里裁决 | `external_tool_request` / `file_io_request` 帧 | 把壳的裁决改成应答这两类帧，而不是拦 SDK 回调 |
| 扩展 | 进程内 SDK 扩展（`desktop-rust-core-guidance-extension.ts`） | `rpi-plugin-sdk` cdylib + `extension_ui_request` | 壳只处理 `extension_ui_request` 的 UI 部分，扩展逻辑下沉到内核侧 |
| 会话文件 | `session-handoff.ts` 双读 v3/v4 | 内核 `--session <path>` 只认 v4 | 转交方向锁定 v4→v4；v3 只作只读源 |
| 凭据 | `rpi-credentials.ts` 已按 rpi 写 | 内核 provider 包机制 | 对齐 provider 命名，避免壳/内核各存一份 |

## 5. 不能跨过去的三条红线

1. 壳不链接 `rpi-tui`：TUI 是内核自带的另一个前端，不是宿主的一部分。
2. 壳不解析 `message_update` 的增量语义：必须 `snapshot` 模式，让内核给完整消息，
   否则壳等于重写一遍内核的消息拼装。
3. 壳不猜命令集：以 `ready` 帧的 `supportedCommands` / `supportedEvents` 为准，
   缺能力就报 `RuntimeCapabilityError`，不静默降级。

## 6. 启动前置条件（真机实测）

`rpi --mode rpc` **在没有任何凭据时直接退出**（exit 2），连 `ready` 帧都不发：

```
error: No API key. Set one of: models.json apiKey, OPENAI_API_KEY / ANTHROPIC_API_KEY /
ANTHROPIC_AUTH_TOKEN env, --api-key, or `rpi auth login`
```

对壳的要求：**「没收到 ready」不能一律当超时**。必须把子进程 stderr 带回来，
否则用户看到的是「30 秒超时」，真正原因被藏起来。`core-rpc` 已按此实现
（`RpcError::Exited { detail }` / `NotReady { detail }` 都附 stderr 末尾 32 行）。

其他实测事实（rpi 0.36.0，真内核）：

| 事实 | 值 |
| --- | --- |
| `ready` 帧 `supportedCommands` | 52 条 |
| `ready` 帧 `supportedEvents` | 9 条 |
| `get_state` 结果键 | `modelId` `model` `provider` `thinkingLevel` `activeTools` `leafId` `context` `sessionId` `activeOperation` `queue` |
| `get_messages` 结果键 | `messages` `total` `truncated` `limit` `firstId` `lastId` `hasMore` `beforeId` `leafId` `pendingResume` |
| 只读命令是否需要模型 | 不需要：`--api-key` 给占位值即可跑通握手、`get_state`、`get_messages` |
| cwd 副作用 | 会警告 `<cwd>/.rpi/extensions` 不存在，不创建，可忽略 |

## 7. 会话落盘布局（v4，实测）

会话目录结构（实测 rpi 0.36.0）：

- `<session-dir>/<转义后的 cwd>/<时间戳>_<session-id>.jsonl` — 正文
- 同前缀 `.jsonl.lock` — 运行期锁
- 同前缀 `.jsonl.progress.jsonl` — 助手进度帧

正文首行是 header：`version: 4`，带 `id` / `createdAt` / `cwd` / `progressFormat`。由此得三条壳侧规则：

1. `--session <path>` 只能接回**主文件**，不能接 `.lock` / `.progress.jsonl`，且必须在 `--session-dir` 之下（`check_resume` 先拦）。
2. `session-dir` 里按 cwd 分一层子目录，所以同一个 session-dir 可以安全服务多个项目。
3. 只有 version 4 的 header 才是内核自己的格式；pi(TS) 的 v3 文件不能喂给它。



4. 只给 --session-id、不给 --session，但 session-dir 里已有同 id 的落盘文件时，内核会**恢复**
   那条会话（工具不再执行、prompt 直接命中历史）。冒烟与测试必须每次用干净的 session-dir，
   否则会出现「假通过」——踩过一次：往返冒烟第二轮拿了上一轮的转录，看起来工具循环没跑。

## 8. 设置项 × 内核能力对照（原生外壳 settings.rs）

Web 的设置菜单有 11 项；原生侧照抄结构与顺序，每一项只有「已接」「未接」两种状态，
未接的在弹窗里写清 Web 侧是什么、这里缺什么。下表是这张对照表的出处：

| # | 设置项 | Web 行为 | 依赖的内核命令 | 原生状态 |
| --- | --- | --- | --- | --- |
| 1 | General | 语言 / 字号 / 主题 / 思考强度 / Enter 策略 / 提示音 / 热加载 | `get_available_thinking_levels` `set_thinking_level` `get_state`；文件权限走 `configure_file_io` | **已接**：主题、缩放（写 `session_dir/ui.json`）、思考强度、提示音、文件权限三档；语言与 Enter 策略写缺口（壳硬编码中文；内核无消息队列命令） |
| 2 | Models | 选模型、登录、上下文窗口 | `get_available_models` `set_model` `get_state` | **已接**：模型表按 provider 分组，点行即切；登录属 agent-host，注明 |
| 3 | Auto | 按难度在快 / 强模型间路由 | 无（52 条命令里没有路由命令） | 未接，写缺口 |
| 4 | Aux | 生图 / 标题 / 决策用的小模型 | 无（内核没有辅助模型概念） | 未接，写缺口 |
| 5 | Scene | 私密场景只用本地模型 | 无 | 未接，写缺口 |
| 6 | Provider | 自定义 Provider / 测连通性 | 只有 `get_available_models`（只读）；写配置属内核配置文件 | 只读展示，写缺口 |
| 7 | Plugins | 启用 / 停用扩展 | 只有 `list_package_commands`（只读） | **已接（只读）**：内核包命令 + 壳侧四个桌面工具 |
| 8 | Dev | 工具链检测、内置浏览器权限 | 无（external_tool_request 只有桌面四件套） | 未接，写缺口 |
| 9 | Extensions | 扩展与集成总览 | 无 | 未接，写缺口 |
| 10 | Skills | 技能安装 / 更新 | 无（装技能要写内核目录，属改动范围） | 未接，写缺口 |
| 11 | Help | 功能总览（四组） | 无（纯前端） | **已接**：照 Web 的 HelpModal 四组重写 |

三条口径：

1. **值只来自回读**。思考强度、模型、权限档都以内核回来为准，点了只写 pending。
2. **没有命令就不摆开关**。未接项只放说明，不做本地假状态——那种开关只会让人以为生效了。
3. **金图基线不参与**。弹窗默认关闭；缩放偏好读 `ui.json`，但 `--shot` 模式不套用，
   否则本机偏好会把 1.0 那一帧的门禁带偏。
