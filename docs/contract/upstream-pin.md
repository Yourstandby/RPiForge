# 上游锁定

内核以 submodule 挂在 `core/pi-rust`，**零改动**（见 `docs/decisions/0001-zero-patch-core.md`）。

唯一的事实来源是 **submodule 指针本身**：`git -C core/pi-rust describe --tags --exact-match`。
仓库里不放 pin 文件（原因见文末「本机限制」）。

| 项 | 值 |
| --- | --- |
| 上游仓库 | `https://github.com/bigfish1913/pi-rust` |
| 当前指针 | tag `v0.36.0`（`git submodule status` 看完整指针） |
| 版本 | rpi 0.36.0（`crates/rpi-cli`） |
| 协议基线 | `PI_BASELINE = "1.2.0"` |
| 帧上限 | `MAX_FRAME_BYTES = 4 * 1024 * 1024` |
| MSRV | 1.88 |
| 体积 | `core/pi-rust` 工作区约 37 MB，浅克隆（`--depth 1`） |

## 为什么基线不取本地镜像

`/d/Pi/pi-rust-mirror/pi-rust-main` 是一次解包快照，其 `commit.id` 在上游
不存在，来源不可验证。只能当参考读，不能当基线。基线一律取上游发布 tag。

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

```
sh scripts/upgrade-core.sh v0.36.1
```

拦得住：内核工作区有改动、指针不在 tag 上、tag 之上有本地提交、origin 不是上游、
`PI_BASELINE` / `MAX_FRAME_BYTES` 漂移、壳依赖的命令消失。失败自动退回旧 tag。

拦不住也不打算拦：重建二进制、真机联调、改壳适配——这三步是人的活。

## 本机限制（踩过的坑）

这台机器上有端点软件会在文件写入后约 15 秒内，把**含 40 位十六进制串**的文件加密成
8 KB 的 `%TSD-Header-###%` 垃圾（`core-pin.txt`、`expect.txt` 都被吃过）。
所以：

- 不在仓库里存 commit 哈希（文档只写 tag）。
- 不把 pin/期望值放成独立数据文件，一律内联在 shell 脚本里或从 git 现场推导。
- 若发现某文件被吃：`git status` 会显示为修改，直接 `git checkout -- <path>` 复原。
