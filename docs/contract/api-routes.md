# API 路由：Tauri 垫片实现说明

> 逐条对照与缺口清单见 [`gap-tauri.md`](gap-tauri.md)（2026-12 实测）。
> 这份只讲**实现约定**：为什么有的路由给空答复、有的给 501。

PiForge 界面的 `fetch("/api/...")` 由 `shell/ui/src/rpiforge/bridge.ts` 转成 Tauri 命令
`api_request`，落到 `shell/src-tauri/src/api.rs::handle`。策略只有三档，**没有第四档**：

1. **已接**：返回真实数据。
2. **空答复**：没有数据源，但返回形状合法的空值 → 界面显示空状态。
3. **未接**：501 + `{ code: "unimplemented", route, hint }` → 界面显示一条错误，这是可见的待办。

不允许「静默成功」：返回 `{ok:true}` 却没有数据，会让面板假装已经好了。

## 已接（真实数据）

| 路由 | 数据来源 |
| --- | --- |
| `GET /api/health` | 壳自身（必须带 `host: "ok"`，少这个字段界面会永远停在「启动中」） |
| `GET /api/sessions` | `session-store` 的 meta（分页 sessions/total/hasMore/nextOffset） |
| `GET /api/sessions/:id` | 从 events.jsonl 折叠出的转录 |
| `DELETE /api/sessions/:id` | 删壳日志目录（内核会话文件只在路径落在允许范围内时删） |
| `POST /api/agent/new` | 起内核子进程 + 落日志 + 首条 prompt |
| `GET /api/agent/:id` | 内核 `get_state` |
| `POST /api/agent/:id` | 原样转发内核命令（按 ready 帧 `supports_command` 校验，无硬编码白名单；`prompt` 会把 `text` 补成 `message`） |
| `GET /api/agent/:id/events` | trust 探针（事件流走 Tauri `agent:event` + EventSource 垫片） |
| `POST /api/agent/:id/intervene` | 转发成同一通道的内核命令 |
| `GET|PUT|POST|PATCH /api/files/<path>` | 目录列举 / 文本预览 / 保存 |
| `POST /api/files/apply` | 补丁应用 |
| `GET|POST /api/files/scope` | 默认 cwd 作为允许根 |
| `GET|POST /api/desktop-settings` | `app_data/desktop-settings.json`（按 key 合并 + 原子写） |
| `GET|POST /api/settings` | `app_data/settings.json`（同上） |
| `GET|POST /api/project-settings` | 项目级设置 |
| `GET /api/models` | 内核内置模型目录（`rpi --list-models`，缓存 10 分钟）+ `models.json` 自定义 provider，合并去重 |
| `GET|PUT /api/models-config` | 读/原子写 agent 目录下的 `models.json` |
| `GET /api/models/auxiliary` | 辅助模型通道 |
| `GET /api/skills` | agent 目录与项目 `.rpi` 下的 `skills/*/SKILL.md`（解析 frontmatter） |
| `GET /api/mcp` | agent 目录与项目 `.rpi` 的 `mcp.json` 的 mcpServers |
| `GET /api/providers` · `/api/auth/providers` · `/api/auth/all-providers` | provider 表与 oauth 能力 |
| `GET /api/environment` · `/api/upstream/versions` · `/api/scene` | 环境探测 / 上游版本 / 场景 |
| `GET /api/extensions` | 内核扩展目录的真实内容（写操作 501） |
| `GET /api/git/status?cwd=` | `git status --porcelain=v1 -z` + `rev-parse`（形状按前端 `StatusBody`：files/repoRoot/branch/notGitRepo） |
| `GET /api/git/diff?cwd=&path=` | 工作区 diff → 暂存区 diff → 未跟踪文件现造统一 diff；`path` 只接受仓库内相对路径 |
| `POST /api/git/commit` | `git add -A` + `git commit -m`，返回 `{hash, output}`；失败把 git 的 stderr 原样带回 |
| `GET /api/file-index?cwd=&q=` | `git ls-files`（含未跟踪、尊重 .gitignore）缓存 5s；空 q 给根目录一栏，否则文件名优先命中，上限 50 |
| `GET /api/bg-tasks?cwd=[&id=&tail=]` | 直读 `.pi-tasks/<id>.meta.json` + `.log`（id 过白名单，日志只取尾部） |
| `POST /api/search/sessions` | 扫壳自己的 `events.jsonl`，返回 `{matches:[{sessionId,cwd,role,text,column}], sessionsScanned}` |
| `POST /api/tool-outputs` | 工具日志分页 `{text,offset,limit,totalLines,hasMore}`；只允许工作目录/会话目录内的文件 |
| `POST /api/trust` | 信任决策写 `app_data/trust.json`（壳目前不返回 409 needsTrust，卡片平时不出现） |
| `POST /api/projects/create` | 在 parentDir 下建项目目录；项目名过白名单（拒绝分隔符/盘符/`..`） |
| `POST|PUT|DELETE /api/mcp` · `POST /api/mcp/toggle` | 增删改 `mcp.json` 的 mcpServers（project scope 落项目 `.rpi/`，其余落内核 agent 目录）；原子写 |
| `POST /api/mcp/test` | **真连**一次 MCP server：stdio（spawn 子进程）或 streamable HTTP（POST，JSON 或 SSE 响应都认），返回 `{success,message,toolsCount,tools}` |
| `GET /api/mcp/resources` · `POST /api/mcp/resources/read` | 同一套 MCP 客户端：`resources/list` + `resources/templates/list`、`resources/read` |
| `POST /api/auth/api-key/:provider` | 转发内核 `set_api_key`（壳不自己写 auth store，避免第二份配置）；没有活着的内核进程时 503 明说 |
| `GET /api/__wired` | 已接路由清单，排障入口 |

## 真接入（2026-12 第三批）

| 路由 | 实现 |
| --- | --- |
| `POST /api/models-config/test` | 真发一次请求：有模型走 `POST <baseUrl>/chat/completions`（max_tokens=1），否则 `GET <baseUrl>/models`；凭据 models.json → 环境变量兜底；回 `{ok,status,latencyMs,responseText}` |
| `POST /api/skills/search` | 代理 `skills.sh/api/search`（`SKILLS_API_URL` 可覆盖），映射成 `{results:[{package,installs,url}]}`；失败把 HTTP 状态带回，不返回空列表装作没搜到 |

## 空答复（面板显示空状态 + note，不是 501）

`/api/processes` · `/api/herdr` · `/api/fleet` · `/api/fabric` · `/api/subagents` · `/api/orchestrator` · `/api/memory/*`

这些是 PiForge **宿主服务**提供的能力，壳里没有对应子系统 —— 空值是真的（没有 worker / 没有记忆库），
每个答复都带 `note` 说明「数据源不存在，不是读取失败」。

## 明确未接（501 + 原因）

| 路由 | 为什么 |
| --- | --- |
| `/api/skills/install` | skills.sh 的包下载格式没有公开规范；目前只能手装目录 |
| `/api/auth/{login,logout}` · `/api/v1/auth` | OAuth 要开浏览器、接回跳、写内核 auth store；壳只支持 `/api/auth/api-key` 写静态 key |
| `/api/mcp/auth` | 同上（MCP OAuth） |
| `/api/{processes,terminal,config}/events` | EventSource 垫片只映射 agent 事件流；这三条要各自的 SSE 源 |

## 旧的空答复

`/api/watchdog` · `/api/model-pricing` · `/api/fx` · `/api/usage/upstream` ·
`/api/{fleet,fabric,subagents}/events` · `/api/processes`

## 模型配置从哪来（重要）

壳与内核只认**内核自己的** agent 目录：`RPI_CODING_AGENT_DIR` → `$HOME/.rpi/agent`。
早先壳错用了 `%APPDATA%/rpi/agent`，界面里模型列表永远是空的（key 在内核那侧）。

迁移既有 PiForge 配置：`scripts/import-pi-config.sh`（`--force` 先备份再覆盖）。
