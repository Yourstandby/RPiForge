# RPiForge

**pi-rust 内核 + PiForge 壳。**

RPiForge 把 [pi-rust](https://github.com/bigfish1913/pi-rust) 的 Rust 原生 agent 运行时
（`rpi-*` crates）当作唯一内核，把 [PiForge](https://github.com/Yourstandby/PiForge)
的 Electron 宿主壳套在它外面。壳不实现 agent 逻辑，只负责：会话管理、UI、审批、
文件投递、模型凭据。

## 分层

```
┌─────────────────────────────────────────────┐
│ shell/    PiForge 壳（Electron + TS host）    │  UI · 审批 · 会话注册表 · 凭据
├─────────────────────────────────────────────┤
│ 契约层     AgentRuntimeHost over JSONL RPC    │  5 个能力 + 帧协议（本仓库冻结）
├─────────────────────────────────────────────┤
│ core/     pi-rust（rpi-* crates）             │  agent loop · 工具 · provider · 持久化
└─────────────────────────────────────────────┘
```

边界是**进程边界 + JSONL 帧**，不是进程内对象边界：壳永远拿不到 `AgentSession`。
这条约束是设计前提（见 `docs/contract/kernel-contract.md`），因为唯一不支持的能力
`sdk-session` 就是进程内对象，而它只存在于即将下线的 pi(TS) 底座。

## 文档

| 文件 | 内容 |
| --- | --- |
| `docs/contract/kernel-contract.md` | 壳的能力契约 × 内核实际提供的命令/事件，逐项对照与缺口 |
| `docs/contract/upstream-pin.md` | 锁定的上游 commit / 版本 / 协议基线，升级流程 |
| `docs/plan/migration.md` | 分阶段落地计划（P0–P5） |

## 现状

契约对照已完成（P0–P1 的设计部分）；代码导入未开始。仓库只含文档，
避免在对照结论定稿前先把两个代码库搬进来。
