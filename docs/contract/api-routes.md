# API 路由：已接 / 空答复 / 未接

PiForge UI 的 133 个 `fetch("/api/...")` 由 `src/rpiforge/bridge.ts` 转成 Tauri 命令
`api_request`，落到 `shell/src-tauri/src/api.rs`。策略是三档，**没有第四档**（不允许静默成功）：

1. **已接**：返回真实数据。
2. **空答复**：该功能还没有数据源，但返回形状合法的空值，界面渲染空状态而不是报错。
3. **未接**：返回 501 + `{ code: "unimplemented", route }`，界面会显示成一条错误——这是可见的待办。

## 已接（真实数据）

| 路由 | 数据来源 |
| --- | --- |
| `GET /api/health` | 壳自身（`host: "ok"` + 内核基线 + 会话数 + pid） |
| `GET /api/sessions` | `session-store` 的 meta（分页：sessions/total/hasMore/nextOffset） |
| `GET /api/sessions/:id` | 从 events.jsonl 折叠出的转录 |
| `DELETE /api/sessions/:id` | 删壳日志目录（内核会话文件仅在其路径落在允许范围内时删） |
| `POST /api/agent/new` | 起内核子进程 + 落日志 + 首条 prompt |
| `GET /api/agent/:id` | 内核 `get_state`（running / alive / state） |
| `POST /api/agent/:id` | 命令白名单 → 内核帧 |
| `GET /api/agent/:id/events` | trust 探针（事件流走 Tauri `agent:event` + EventSource 垫片） |
| `GET\|PUT\|POST /api/files/<path>` | 目录列举 / 文本预览 / 保存（`{content}` 或裸文本） |
| `GET\|POST /api/files/scope` | 当前 cwd 作为允许根 |
| `GET\|POST /api/desktop-settings` | `app_data/desktop-settings.json`（按 key 合并 + 原子写） |
| `GET\|POST /api/settings` | `app_data/settings.json`（同上） |
| `GET /api/models` | 内核的 `models.json`（`RPI_CODING_AGENT_DIR`）拍平成 modelList |
| `GET /api/skills` | 空列表（技能发现尚未实现） |
| `GET /api/__wired` | 已接路由清单，排障入口 |

## 空答复（有形状、无数据源）

`/api/watchdog` · `/api/git/status` · `/api/model-pricing` · `/api/fx` ·
`/api/usage/upstream` · `/api/fleet/events` · `/api/fabric/events` · `/api/subagents/events` ·
`/api/processes`

理由：这些是首屏就会调的面板数据。给空值 = 面板显示空状态；给 501 = 满屏红条，
把真正缺的东西淹没。做这几块功能时逐条替换成真实实现。

## 未接（还缺的能力）

- `/api/models-config`、`/api/models/auxiliary`：模型配置的读写（需要先有 provider 包管理）
- `/api/mcp`、`/api/extensions`、`/api/plugins`：扩展体系
- `/api/files/apply`、`/api/files/<path>?type=raw`：Diff 应用与二进制流
  （后者需要 Tauri 自定义协议，不是 fetch 垫片能做的）
- `/api/sessions/:id/{branch,clone,export,context}`：分支 / 克隆 / 导出 / 上下文编辑
- `/api/agent/:id/intervene`：watchdog 人工介入
- `/api/collab/*`、`/api/fleet/*`：多会话协作

## 排障办法

界面调了什么、我们回了什么，全都在 tauri dev 的日志里（每行 `api <METHOD> <route>`）。
想知道当前接了哪些：`GET /api/__wired`。

## 模型配置从哪来（重要）

壳与内核只认**内核自己的** agent 目录：RPI_CODING_AGENT_DIR → $HOME/.rpi/agent。
早先壳错用了 %APPDATA%/rpi/agent，导致界面里模型列表永远是空的（key 在内核那侧）。

| 路由 | 行为 |
| --- | --- |
| GET /api/models | 内核内置目录（rpi --list-models，缓存 10 分钟）+ models.json 的自定义 provider，合并去重 |
| GET /api/models-config | 读 agent 目录下的 models.json（缺 providers 时补空对象） |
| PUT /api/models-config | 原子写整份 models.json 并让模型缓存失效 |
| GET /api/skills | 扫 agent 目录与项目 .rpi 的 skills/*/SKILL.md，解析 frontmatter 的 name/description |
| GET /api/mcp | 读 agent 目录与项目 .rpi 的 mcp.json 的 mcpServers |

从 PiForge 迁移既有配置：

    scripts/import-pi-config.sh          # ~/.pi/agent/models.json → ~/.rpi/agent/
    scripts/import-pi-config.sh --force  # 目标已存在时先备份再覆盖
