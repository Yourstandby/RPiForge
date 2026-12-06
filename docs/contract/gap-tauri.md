# Tauri 壳 × 内核：已接 / 空答复 / 未接（2026-12 实测）

这份是**量出来的**，不是估的：数字来自 `shell/ui/src` 的 `/api/...` 字面量、
`shell/src-tauri/src/api.rs` 的 match 臂、以及内核
`core/pi-rust/crates/rpi-cli/src/rpc/protocol.rs::SUPPORTED_COMMANDS`。

## 链路

```
shell/ui  fetch("/api/…")   →  bridge.ts  →  invoke("api_request")  →  api.rs::handle
                                                                        │
                                                    所需会话的 core-rpc RpcSession
                                                                        │ JSONL 帧
                                                                  rpi --mode rpc
```

内核命令不是硬编码白名单：`POST /api/agent/:id` 只校验
`rpc.supports_command(kind)`（ready 帧自报的 52 条），通过就原样转发。
所以**壳侧通道对 52 条命令全通**，缺的永远是「界面/脚本有没有去用」。

## 数字

| 轴 | 数字 |
| --- | --- |
| 前端用到的 `/api/` 路由前缀 | 76 |
| `api.rs` 里出现的路由前缀 | 41 |
| **前端在调、后端完全没有入口** | **22 个前缀**（2026-12 三批补掉，含 MCP 宿主与 auth-api-key；`git/diff`+`git/commit`、`file-index`、`bg-tasks`、`search/sessions`、`tool-outputs`、`trust`、`projects/create`、`mcp` 写与 `mcp/toggle`） |
| 空答复（形状合法、无数据源） | 5 组 |
| 明确 501 | 扩展的写操作、`/api/files` 的 raw/上传 |
| 内核命令 | 52 条，壳通道全通 |
| **其中被壳真正驱动的** | **19 条**（2026-12 加了队列/停止/统计/模型档位的显式路由） |

## 前端在调、后端完全没有入口（501）

`/api/agent/`（子路由）· `/api/auth/api-key` · `/api/auth/login` · `/api/auth/logout` ·
`/api/config/events` · `/api/core` · `/api/event` · `/api/fabric` ·
`/api/files/apply.`（带点路径）· `/api/fleet` ·
`/api/herdr` · `/api/mcp/auth`（501，写清要浏览器回跳）·
`/api/memory/` · `/api/models-config/test` · `/api/oauth/usage` ·
`/api/orchestrator` · `/api/processes/events` · `/api/search` ·
`/api/skills/install` · `/api/skills/search` · `/api/subagents` ·
`/api/terminal/events` · `/api/v1/auth`

按能力归类（这是真正的缺口清单）：

| 类 | 缺的路由 | 需要什么 |
| --- | --- | --- |
| Git | **2026-12 已接**：`status`（porcelain v1 `-z` 解析，含重命名跳过原路径）+ `diff`（工作区 → 暂存区 → 未跟踪现造，`path` 限定仓库内相对路径）+ `commit`（`add -A` + `commit -m`，失败带 git 原文） | 只有这三条：切分支、单 hunk 暂存、force push 都不做 |
| 搜索 | `/api/search` · `/api/search/sessions` · `/api/file-index` | 文件枚举 + 内容搜索（`git grep` 或自遍历，尊重 .gitignore），后台线程 |
| 后台任务 / 进程 | `/api/bg-tasks` · `/api/processes/events` · `/api/terminal/events` | 受管子进程表 + 事件流（PTY/终端是独立子系统） |
| MCP | **2026-12 已接**：壳侧 MCP 客户端 `shell/src-tauri/src/mcp.rs`（stdio 子进程 + streamable HTTP，JSON/SSE 响应都认，`Mcp-Session-Id` 会带上）→ `/api/mcp/test`、`/api/mcp/{resources,resources/read}`、`/api/mcp` 写与 `toggle`、`/api/auth/api-key`（转发内核 `set_api_key`） | **未接**：老式 `GET /sse` 传输（要常驻读取线程 + 消息队列，`Connection::from_json` 里明确报错）、`/api/mcp/auth`（OAuth 要浏览器回跳 + token 存储）、工具调用转发（内核有自己的 external tools 通道，壳再实现一套会分叉） |
| 技能 | `/api/skills` 只读，`install/search` 缺 | 目录写操作 + 市场检索 |
| 多会话协作 | `/api/fleet` · `/api/fabric` · `/api/subagents` · `/api/orchestrator` | worker 生命周期（worktree + 独立内核进程）+ 结果合并 |
| 认证 | `/api/auth/{api-key,login,logout}` · 各 `/api/oauth/*` · `/api/v1/auth` | 凭据写入内核 agent 目录；oauth 流程要浏览器回跳 |
| 杂项 | **2026-12 已接**：`/api/tool-outputs`（工具日志分页，限制在工作目录/会话目录内）、`/api/trust`（决策落 app_data/trust.json，壳不返回 409 needsTrust，卡片平时不出现）、`/api/projects/create`（父目录下建项目，项目名过白名单） · 仍缺：`/api/herdr` · `/api/memory/` · `/api/core` · `/api/event` · `/api/config/events`（EventSource 垫片只映射 agent 流） |

## 空答复（面板显示空状态，不是 501）

`/api/watchdog` · `/api/model-pricing` · `/api/fx` · `/api/usage/upstream` ·
`/api/{fleet,fabric,subagents}/events`

理由：这些是首屏就会调的面板数据；给 501 会满屏红条，把真缺口淹没。做功能时逐条换成真实实现。

## 内核命令：52 条里只驱动了 10 条

**被驱动**（19 条）：`get_state` `get_history` `get_stats` `get_queue` `queue_message`
`cancel_queued` `clear_queue` `navigate` `prompt` `compact` `abort` `stop_run`
`get_available_models` `get_available_thinking_levels` `oauth` `set_model`
`set_thinking_level` `ping` `stop`

显式路由（前端不必自己拼内核帧）：

| 路由 | 内核命令 |
| --- | --- |
| `GET /api/agent/:id/queue` | `get_queue`（只留 status=queued，形状三种都认，认不出就把整条塞进 text） |
| `POST /api/agent/:id/queue` | `queue_message`（deliverAs=nextTurn） |
| `DELETE /api/agent/:id/queue[?id=]` | 带 id → `cancel_queued`；不带 → `clear_queue` |
| `POST /api/agent/:id/stop` | `{mode:"turn"}` → `abort`；否则 `stop_run` |
| `GET /api/agent/:id/stats` | `get_stats` |
| `GET /api/agent/:id/models` | `get_available_models` |
| `GET /api/agent/:id/thinking-levels` | `get_available_thinking_levels` |

**没有任何调用者**（33 条），按「要不要补」分三堆：

| 堆 | 命令 | 判断 |
| --- | --- | --- |
| 值得先补（界面已能感知） | `get_queue` `queue_message` `cancel_queued` `clear_queue` `resume_pending` `stop_run` `get_available_models` `get_available_thinking_levels` `get_stats` | 队列 / 停止 / 模型与档位的**回读**都能直接用，路由层已有一半 |
| 审批与工具面 | `configure_file_io` `file_io_response` `configure_external_tools` `external_tool_response` `get_available_tools` `set_active_tools` `ui_dialog_response` | 现在文件 IO 与外部工具走壳自己的路径；要用内核的审批队列就得接这七条 |
| 进阶（内核更强的地方） | `get_messages` `get_message_summaries` `get_message_window` `get_history` `get_session_branch` `append_entry` `navigate` `get_tool_program_*`(4) `get_durable_*`(4) `durable_mutate` `get_resource_state` `execute_command` `get_commands` `list_package_commands` `invoke_package_command` `get_auth_status` `get_provider_models` `test_provider_config` `set_api_key` `set_provider_config` `update_provider_config` `delete_provider_config` | 分页转录 / 分支 / 工具程序树 / 持久化 / provider 包管理——前端目前用 `/api/models*` 这些 HTTP 路由绕开了内核命令 |

## 这次顺手修掉的一个真 bug

`/api/agent/:id/events` 的 trust 探针写在 3 段路由的 `if let` 里（判 `route.ends_with("/events")`），
4 段的 URL 永远匹配不到 → 一直落到末尾 501。已拆成独立的 4 段分支（`api.rs`）。

## 剩下没接的：不是接线活，是缺子系统（2026-12 收口）

盘完这一轮，剩余项没有一条是「壳里加几行转发」就能好的。按缺什么分类：

| 缺的东西 | 涉及路由 | 状态 |
| --- | --- | --- |
| **受管进程表 + 事件流** | `processes`（`/events`）、`terminal/events` | `/api/processes` 给空 + note；事件流 501。真做要一个进程 supervisor（spawn 记账、pid 归属、readiness、退出原因） |
| **worker runner** | `fleet`、`fabric`、`subagents`、`orchestrator` | 空 + note。真做要 worktree 隔离 + 每 worker 一个内核进程 + 合并策略（原 orchestrator crate 已随 egui 壳删除） |
| **OAuth 流程** | `auth/login`、`auth/logout`、`v1/auth`、`mcp/auth` | 501。要浏览器回跳 + token 落盘（内核 auth store 或 MCP 侧） |
| **skills.sh 包格式** | `skills/install` | 501。没有公开下载规范；目前只能手装目录 |
| **SSE 垫片扩展** | `processes/events`、`terminal/events`、`config/events` | 501。事件桥现在只映射 `agent:event`，要按路径分流 |

**已经接真的**（这轮之前之后合计）：health / sessions / agent（含命令透传）/ files / settings / models（含 config 与 auxiliary）/ skills 读 / mcp（读、写、toggle、test、resources、read）/ git（status、diff、commit）/ file-index / bg-tasks / search-sessions / tool-outputs / trust / projects-create / auth-api-key / models-config-test / skills-search，加上内核命令的 7 条显式路由（queue / stop / stats / models / thinking-levels）。

判据：凡是「有真实数据源」的都接了；剩下的是**数据源本身不存在**，用 501 或空 + note 说清楚，不留假成功。

## 排障

- `GET /api/__wired`：当前已接路由清单
- debug 构建每行 `api <METHOD> <route>`，未接的还会打 `UNIMPLEMENTED`
- 看界面到底渲染了什么：`WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9222` + CDP 读 `document.body.innerText`（见 `docs/dev/run.md`）
