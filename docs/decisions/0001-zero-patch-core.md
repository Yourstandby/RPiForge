# 0001 内核零改动（zero-patch core）

- 状态：已定
- 日期：2026-12-05

## 决定

pi-rust 是 RPiForge 的内核，**本仓库永远不改它的任何一行代码**。内核以 git submodule
形式挂在 `core/pi-rust`，指向上游 `github.com/bigfish1913/pi-rust` 的一个 release tag。
升级内核 = 把 submodule 指针移到新 tag，跑一遍契约校验，提交这次指针变更。

## 理由

1. 用户的核心诉求是「内核每次更新我跟着升」，不是「把内核改成我要的样子」。
   一旦允许打补丁，每次升级都变成 rebase 战争，升级会从分钟级退化到天级。
2. 所有已知缺口（见 `docs/contract/kernel-contract.md` 第 4 节）都能在壳侧解决：
   审批、扩展 UI、会话格式、凭据命名都在壳的权利范围内。
3. 上游协议本身带自描述：`ready` 帧会给 `piCompatibilityTarget` / `supportedCommands` /
   `supportedEvents`。壳按帧能力运行，比按源码打补丁更能容忍上游演进。

## 禁止项（check-core.sh 会拦）

- `core/pi-rust` 工作区有任何未提交改动。
- `core/pi-rust` 的 HEAD 与 `scripts/core-pin.txt` 记录不一致。
- `core/pi-rust` 里存在任何不在上游 tag 上的本地提交。
- `core/pi-rust` 的 origin 指向自己的 fork 而不是上游。

## 发现内核缺陷怎么办

1. 先确认能否在壳侧绕过（记录到对照文档的缺口表）。
2. 不能绕过 → 去上游提 issue / PR，在上游修。
3. 上游暂不修 → 在壳侧做兼容分支，并把「等上游哪个版本可以删掉这段兼容」写进代码注释。
   **不在 `core/` 目录里写任何东西。**

## 升级时的兼容判断

只允许「内核向前兼容」方向的升级：

| 内核对壳 | 处置 |
| --- | --- |
| 新增命令 / 事件 | 直接用，壳无需改 |
| `ready` 帧新增字段 | 忽略即可 |
| 命令语义变化 | 壳必须同步改，且需真机联调 |
| 删除命令 / 事件 | 壳必须先改再用新内核 |
| `PI_BASELINE` 变化 | 壳侧基线的期望值同步，重跑契约校验 |

## 代价

已知代价，接受：拿不到内核侧的 bug 修复速度优势（要等上游发版），
以及部分壳功能只能以「帧代理」形式实现（例如审批不能拦 SDK 回调，只能应答
`external_tool_request` 帧）。
