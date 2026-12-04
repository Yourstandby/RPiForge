# 上游锁定

| 项 | 值 |
| --- | --- |
| 上游仓库 | `github.com/bigfish1913/pi-rust` |
| 本地基线 | `/d/Pi/pi-rust-mirror/pi-rust-main`（解包镜像，无 .git） |
| commit | `534bcbffb7e1e7551d9ee3572dfeb278e203e493` |
| 版本 | rpi 0.36.0 |
| 协议基线 | `PI_BASELINE = "1.2.0"`（`crates/rpi-cli/src/rpc/protocol.rs`） |
| 帧上限 | `MAX_FRAME_BYTES = 4 MiB` |
| MSRV | 1.88 |
| 规模 | 11 个 crate，867 个 `.rs`，`crates/` 19 MB |

## 启动形态（壳侧唯一入口）

```
rpi --mode rpc --rpc-message-updates snapshot --session-dir <dir> [--session-id <id>] [--session <path>]
```

`--session-dir` 必须显式给：缺省值是 `<cwd>/.rpi/sessions`，等于往用户项目里塞运行时数据。
`--session` 只接受 `--session-dir` 之下、v4 格式的文件。

## 帧形态

```
{"type":"ready","piCompatibilityTarget":"1.2.0","supportedCommands":[…],"supportedEvents":[…]}
{"type":"response","id":…,"status":"ok"|"error","command":…,"result"|"data":…,"error":…}
{"type":"<event>", …}      // message_update、tool_*、extension_ui_request 等
```

## 升级流程

1. 改 `docs/contract/upstream-pin.md` 的 commit 与基线版本。
2. 重跑契约对照（`docs/contract/kernel-contract.md` 的命令/事件表）。
3. 若 `PI_BASELINE` 变了：壳侧 `RPI_PI_BASELINE` 同步，并核对 `SUPPORTED_COMMANDS` 差异。
4. 只允许向前兼容升级：内核新增命令/事件可以直接用，删除或改语义必须先改壳。
