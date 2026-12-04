# 迁移计划

目标形态：Tauri 壳（Rust 后端 + React 前端）+ pi-rust 内核（子进程，零改动）。
PiForge 是**参考**，不是要搬的代码库：能力划分照抄，实现重写。

## P0 锁内核（完成）

- `core/pi-rust` submodule 停在 tag `v0.36.0`，浅克隆。
- `scripts/check-core.sh` 校验零改动 + 协议基线；`scripts/upgrade-core.sh` 一条命令升级。

## P1 壳骨架（本次完成）

- `shell/crates/core-rpc`：帧解析、启动参数、子进程客户端。12 个单测，不依赖 GUI 与内核二进制。
- `shell/src-tauri`：`core_status` / `start_session` / `list_sessions` / `close_session` /
  `send_prompt` / `abort` / `get_state` / `set_model` / `rpc_call`，事件走 `rpi:event` 通道。
- `shell/ui`：起会话、发话、流式文本、事件日志、中断。Vite + React + TS，`tsc --noEmit` 与构建通过。

## P2 真机联调（下一步）

- `cargo build --release -p rpi-cli`（在 `core/pi-rust` 里），拿 `PI_RPI_BINARY` 指过去。
- 冒烟：起会话 → `ready` 帧基线是否为 1.2.0 → 一条 prompt 走完模型 + 一次工具往返 →
  落盘会话文件能被 `--session` 接回。
- 把冒烟脚本化（`scripts/smoke-core.sh`），接进升级流程末尾。

## P3 会话与历史

- 会话列表持久化（壳自己的 `sessions.json`，只存元数据，正文归内核）。
- 历史：`get_message_summaries` + `get_message_window` 分页，代替「整段拉回内存」。
- 分支：`get_session_branch` / `get_history`，UI 上做叶子切换。

## P4 审批与扩展 UI

- `external_tool_request` / `file_io_request` → 壳的审批卡片 → 应答帧（参考 PiForge 的
  `authorization-ledger` 语义：一次授权、按项目、按工具）。
- `extension_ui_request` → 通用表单弹窗（壳只渲染，语义归内核扩展）。
- 这两个是「内核零改动」下壳必须自己扛的部分，优先级高于任何外观工作。

## P5 打包

- `tauri build`，`beforeBuildCommand` 已接 vite 构建。
- `rpi.exe` 作为 resource 随包：`bundle.resources`，运行时按 `resources/rpi/rpi.exe` 找。
- WebView2 bootstrapper、图标（现在是占位 ico）、自动更新留到最后。

## 不做的事

- 不 fork / 不 patch 内核（见 0001）。
- 不搬 PiForge 的 Electron 主进程与 `agent-host`（Node 侧逻辑整体作废，只保留能力清单）。
- 不在壳里重写内核的消息拼装：一律 `--rpc-message-updates snapshot`。
