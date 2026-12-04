# rpiforge-orchestrator

让多个 agent 在**互不重叠的 worktree** 里并行改代码，改完安全合回主线。

一句话定性：这是壳侧的 **mini**-orchestrator。只解决「并行 + 隔离 + 合并」，不做调度器。

## 为什么不用 Pi 自带的 orchestrator

Pi 的 `orchestrator-worker.js`（193 行）+ `orchestrator.js`（561 行）跑在 Pi 的 agent-host 里，
说的是 Pi 自己的 `orchestrator-protocol` 和 TypeScript `agent-runtime`。RPiForge 的壳对内核对的是
pi-rust 的 JSONL RPC（`docs/contract/kernel-contract.md`，52 条命令）。

硬接等于给 Tauri 壳再挂一个 Node 运行时——和「降内存」的目标正好相反。
所以这里借的是**设计**（worktree 隔离 / 自包含 brief / 合并不自动解冲突），不是代码。

## 心智模型

```
plan  →  spawn  →  status  →  merge  →  clean
校验路径   起树+起agent   看进度     合回主线   删树
```

一个任务 = 一棵 `git worktree` + 一个分支（`worker/<slug>`）+ 一个 `rpi` 子进程 + 一份 `report.md`。

## 任务定义

`plan.json`（`plan` 子命令会先验证路径不重叠，红了就不许开工）：

```json
{
  "tasks": [
    {
      "name": "ui-toolbar",
      "paths": ["shell/crates/ui/src"],
      "brief": "把底部工具条补齐，颜色只用 rpiforge_theme ...",
      "verify": ["cargo build -p rpiforge-ui", "sh scripts/golden.sh compare-native light"]
    },
    {
      "name": "tauri-icon",
      "paths": ["shell/src-tauri/icons", "shell/src-tauri/tauri.conf.json"],
      "brief": "换 exe 图标 ..."
    }
  ]
}
```

字段说明：

| 字段 | 作用 |
| --- | --- |
| `name` | 任务名，`slug()` 后当目录名与分支名（`Tool Bar` → `tool-bar`） |
| `paths` | **允许改的路径**（相对仓库根）。两个任务重叠 → 拒绝启动 |
| `brief` | 给 agent 的完整说明。agent 看不到主会话，必须自包含 |
| `verify` | 完成后要人执行的验证命令，只写进报告，工具不代跑 |

## 用法

```bash
# 1. 先验证分工（不碰 git、不起进程）
rpiforge-orchestrator plan --tasks plan.json

# 2. 起 worker：建 worktree + 起 rpi + 发 brief
rpiforge-orchestrator spawn --name ui-toolbar --tasks plan.json
# 也可以直接给定义：
rpiforge-orchestrator spawn --name fix --paths shell/crates/ui --brief-text "把 X 改成 Y"

# 3. 看进度
rpiforge-orchestrator status

# 4. 合回主线（要求主线干净；冲突立刻 abort 并列出文件）
rpiforge-orchestrator merge ui-toolbar

# 5. 删 worktree（分支默认保留，方便你还在看 diff）
rpiforge-orchestrator clean ui-toolbar [--drop-branch]
```

通用参数：`--repo <仓库根>`（默认往上找同时有 `Cargo.toml` 与 `core/pi-rust` 的目录）、
`--kernel <rpi 可执行文件>`（默认 `PI_RPI_BINARY` → 仓库内 release 产物）。

`spawn` 的完成判定：

- `--idle-sec 90`（默认）：多久没有事件就算它干完了。**这是主判据**——猜事件名容易提前收工。
- `--max-min 30`：硬上限。
- `--stop-on agent_end,turn_end`：命中这些事件类型就收工（要精确判定时用）。

## 产物

```
.pi/tasks/<slug>/
  ├─ task.json        任务定义（落盘，merge/clean 靠它找回分支名）
  ├─ brief.md         发出去的 brief
  ├─ transcript.jsonl 内核事件原样一行一条
  ├─ report.md        分支 / 耗时 / 停止原因 / agent 尾部输出 / 待人工执行的验证
  └─ session/         内核会话目录（每次都是干净的，避免 prompt 命中历史）
.pi/worktrees/<slug>/ 工作树（两个目录都在 .gitignore 里）
```

## 安全规则（这几条是硬约束，不是建议）

1. **paths 不许重叠**：`plan` 与 `spawn` 都会校验。重叠意味着两个 agent 会改同一块代码，
   后面必然冲突——那是分工错了，该回去改任务划分。
2. **主线必须干净才能 merge**：有未提交改动时合并会把两件事搅在一起。
3. **冲突即 abort**：收集冲突文件后 `git merge --abort`，绝不自动解冲突。半合的树比不合更糟。
4. **不自动删 worktree、不自动改代码**：agent 干完就停，人看 diff 再决定。
5. **不代跑验证**：`verify` 里的命令只写进报告。让子 agent 给自己打分没有意义。

## 和门禁的关系

子 agent 在自己的 worktree 里干活，门禁照常跑：`cargo test`、`scripts/verify-all.sh --fast`、
`scripts/golden.sh compare-native light`。因为 worktree 是完整仓库副本，这些脚本直接可用。
主 Agent 合并前建议再跑一次 `scripts/verify-all.sh --fast`——合并后主线才是真相。

## 已知边界

- **无调度器**：一次一个任务一个 worker，不排队、不做依赖排序、不动态分配。
- **无预算/重试**：内核报错就停，写报告，交给人。
- **报告只留尾部 4k**：全文在 `transcript.jsonl`。
- **无凭据时**会以 `idle` 停下并留报告（内核拒绝 prompt 时也是留报告再报错）。
- 非阻塞式进度需要人看 `status`；没有事件订阅回调。
