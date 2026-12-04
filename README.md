# RPiForge

**pi-rust 内核 + PiForge 壳。**

RPiForge 把 [pi-rust](https://github.com/bigfish1913/pi-rust) 的 Rust 原生 agent 运行时
（`rpi-*` crates）当作唯一内核，把 [PiForge](https://github.com/Yourstandby/PiForge)
的 Electron 宿主壳套在它外面。壳不实现 agent 逻辑，只负责：会话管理、UI、审批、
文件投递、模型凭据。

## 铁律：内核零改动

`core/pi-rust` 是 submodule，停在上游发布 tag 上。**不 fork、不打补丁、不写一行代码。**
升级 = `sh scripts/upgrade-core.sh <新tag>`，移指针 + 跑契约校验，失败自动退回。
所有缺口在壳侧解决。理由与代价见 `docs/decisions/0001-zero-patch-core.md`。

```
sh scripts/check-core.sh          # 内核是否干净、是否停在 tag、基线是否漂移
sh scripts/upgrade-core.sh <tag>  # 升级内核
```

## 分层

```
┌─────────────────────────────────────────────┐
│ shell/    PiForge 壳（Electron + TS host）    │  UI · 审批 · 会话注册表 · 凭据
├─────────────────────────────────────────────┤
│ 契约层     AgentRuntimeHost over JSONL RPC    │  5 个能力 + 帧协议（本仓库冻结）
├─────────────────────────────────────────────┤
│ core/     pi-rust（submodule，零改动）        │  agent loop · 工具 · provider · 持久化
└─────────────────────────────────────────────┘
```

边界是**进程边界 + JSONL 帧**，不是进程内对象边界：壳永远拿不到 `AgentSession`。
唯一不支持的能力 `sdk-session` 就是进程内对象，而它只存在于即将下线的 pi(TS) 底座。

## 文档

| 文件 | 内容 |
| --- | --- |
| `docs/decisions/0001-zero-patch-core.md` | 内核零改动的决定、拦截项、发现缺陷怎么办 |
| `docs/contract/kernel-contract.md` | 壳的能力契约 × 内核实际提供的命令/事件，逐项对照与缺口 |
| `docs/contract/upstream-pin.md` | 当前 tag、协议基线、启动形态、升级流程、本机加密坑 |
| `docs/plan/migration.md` | 分阶段落地计划（P0–P5） |
| `scripts/check-core.sh` | 零改动 + 契约一致性校验（期望值内联在脚本里） |

## 现状

- P0 完成：内核已挂上（tag `v0.36.0`），`sh scripts/check-core.sh` 全绿。
- P1 起未做：壳侧契约文件、协议兼容测试、切默认底座。

仓库暂不含壳代码，避免在契约冻结前搬两个代码库。
