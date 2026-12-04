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
