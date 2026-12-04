# 迁移计划

前置事实：PiForge 已经有两个底座（`pi`、`rpi`）跑在同一个
`AgentRuntimeHost` 抽象下，rpi 底座已有 RPC 客户端、凭据、模型、会话解析。
所以这不是「从零接内核」，而是「把 rpi 从可选底座提为唯一底座，并补齐缺口」。

## P0 锁内核（本仓库）

- 把 pi-rust fork 到自有账号，按 `docs/contract/upstream-pin.md` 的 commit 固定。
- RPiForge 用 submodule（`core/pi-rust`）引入，不打补丁优先：先确认缺口能否在壳侧解决。

## P1 冻结契约

- 把 `agent-runtime.ts` 的能力枚举与 `rpi-protocol.ts` 的帧描述搬进 `shell/host/runtime/`，
  作为 RPiForge 自己的契约文件（不再跨仓库 import）。
- 加协议兼容测试：起真 `rpi --mode rpc`，断言 `ready` 帧的 `piCompatibilityTarget` == 期望基线，
  且壳依赖的命令都在 `supportedCommands` 里。

## P2 切默认底座

- 设置默认值 `runtime = "rpi"`，保留 pi 作为回退观察一个版本。
- 把 `session.sdk` 的所有分支显式处理：rpi 下 `null`，不允许隐式降级。

## P3 补审批桥

- `external_tool_request` / `file_io_request` → `authorization-ledger` 裁决 → 应答帧。
- `extension_ui_request` → 壳的 UI 弹窗（这是壳唯一该处理的扩展事件）。

## P4 打包

- `build:rpi`（`cargo build --release`）产物进 electron-builder `extraResources`。
- 开发态用 `PI_RPI_BINARY` / `RPI_BINARY_PATH` 指向 `target/release/rpi`。
- 版本自检：`rpi --version` 与 `ready` 帧基线同时校验，任一不符就拒启。

## P5 下线 pi(TS) 底座

- 删除 `runtimes/pi-runtime.ts`、`rpc-manager` 里的 `AgentSessionWrapper` 依赖、
  v3 写入路径（v3 只保留只读转交）。
- 删之前确认 `sdk-session` 能力没有任何调用方残留。
