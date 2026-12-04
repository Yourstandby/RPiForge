# RPiForge

**pi-rust 内核 + Tauri 壳。**

内核是 [pi-rust](https://github.com/bigfish1913/pi-rust)（Rust 原生 agent 运行时 `rpi-*`），
零改动、以 submodule 跟随上游发版。壳是 Tauri 2 桌面应用：Rust 后端 + React/TypeScript 前端，
能力划分参考 [PiForge](https://github.com/Yourstandby/PiForge)，代码重写。

## 铁律：内核零改动

`core/pi-rust` 停在上游发布 tag 上。**不 fork、不打补丁、不写一行代码**，也不 link 它的 crate：
壳与内核之间只有 `rpi --mode rpc` 的 JSONL 帧。升级 = 移指针 + 跑契约校验。

```bash
sh scripts/verify-all.sh          # 全部门禁：零改动 + 单测 + 金图 + parity + 真机冒烟（推荐入口）
sh scripts/verify-all.sh --fast   # 快循环：跳过抓图与 live 冒烟
sh scripts/check-core.sh          # 只做零改动 + 基线校验
sh scripts/upgrade-core.sh <tag>  # 升级内核，校验失败自动退回
```

## 分层

```
shell/ui            React + TS（Vite）       会话视图 · 审批卡片 · 历史
      │  invoke / listen("rpi:event")
shell/src-tauri     Rust 后端               会话注册表 · 事件转发 · 凭据
      │
shell/crates/core-rpc   帧解析 · 启动参数 · 子进程客户端（无 GUI 依赖，可单测）
      │  stdin/stdout，一行一帧
core/pi-rust        pi-rust（submodule，零改动）  agent loop · 工具 · provider · 持久化
```

边界是**进程边界**：壳永远拿不到内核的进程内对象。这也是内核能整块升级的原因。

## 快速开始

```bash
cargo build --release --manifest-path core/pi-rust/Cargo.toml -p rpi-cli
export PI_RPI_BINARY="$PWD/core/pi-rust/target/release/rpi.exe"
npm --prefix shell/ui install && npm --prefix shell/ui run build
cargo run -p rpiforge-shell
```

细节、单测命令、本机环境坑见 `docs/dev/run.md`。

## 文档

| 文件 | 内容 |
| --- | --- |
| `docs/decisions/0001-zero-patch-core.md` | 内核零改动的决定、拦截项、发现缺陷怎么办 |
| `docs/decisions/0002-tauri-shell.md` | 为什么 Tauri + Rust、为什么不 link 内核 crate、命令面、风险 |
| `docs/decisions/0003-no-compromise-gates.md` | 不可妥协的五条约束与对应门禁，以及还没到极致的地方（类型单源、事件落盘、审批、进程预算、性能、打包） |
| `docs/contract/kernel-contract.md` | 壳的能力契约 × 内核命令/事件逐项对照与缺口 |
| `docs/contract/upstream-pin.md` | 当前 tag、协议基线、升级流程、本机加密坑 |
| `docs/plan/migration.md` | P0–P5 落地顺序 |
| `docs/dev/run.md` | 本地构建与运行 |
| `docs/dev/compile-speed.md` | 编译时间实测与省时间手段（前端改动零编译、后端增量 6.5s） |
| `docs/dev/ui-parity.md` | 逐元素一致性审计报告（parity：缺元素 / 多画 / 偏差） |
| `docs/dev/release.md` | 一条命令验完、打包、内核升级演练与回滚 |

## 现状

- P0 锁内核：完成（tag `v0.36.0`，校验全绿）。
- P1 壳骨架：完成。`core-rpc` 12 个单测通过，`cargo check -p rpiforge-shell` 无警告，
  前端 `tsc --noEmit` 与 `vite build` 通过。**尚未真机联调**（还没构建出内核二进制）。
- P2 真机联调：协议层完成。`sh scripts/smoke-core.sh` 真起内核，`ready` 基线 1.2.0、
  52 条命令、9 个事件、7 条依赖命令齐全、`get_state`/`get_messages` 通过。
  模型往返（prompt → 工具 → 回复）需要可用凭据，未做。
