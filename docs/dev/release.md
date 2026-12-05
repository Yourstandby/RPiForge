# 打包与内核升级演练

## 一条命令验完

    sh scripts/verify-all.sh          # 全量：内核零改动 → 单测 → 金图 → parity → 真内核探针 → live 冒烟
    sh scripts/verify-all.sh --fast   # 快循环：跳过金图抓图与 live 冒烟（多 agent 冒烟仍跑，二十来秒）

任何一步红就整体红。实测（本次）：6 步全绿，
浅色 ssim 0.9760 / 深色 0.9723，parity 双主题缺元素 0。

## 打包

    # 1. 内核（submodule，零改动）
    cargo build --release --manifest-path core/pi-rust/Cargo.toml -p rpi-cli

    # 2. 壳
    cargo build --release -p rpiforge-ui

    # 3. 跑一遍打包产物的冒烟（连真内核）
    PI_RPI_BINARY="$PWD/core/pi-rust/target/release/rpi.exe" \
      cargo run -p rpiforge-ui -- --journal

产物路径：`target/release/rpiforge-ui.exe`（Windows）。

## 可分发包（一条命令）

    sh scripts/package.sh            # 用已建好的 release 产物
    sh scripts/package.sh --build    # 先重建壳与内核

装配结果 `dist/RPiForge-win64/`：`rpiforge-ui.exe` + `rpi.exe` + `RPiForge.ico` +
`LICENSE-core.txt` + `README.txt`（怎么跑、凭据归谁、三条排障入口），再用 PowerShell
`Compress-Archive` 压成 `dist/RPiForge-win64.zip`。

自检有两条，都不开窗口、不需要凭据：

1. **从包外目录**跑 `--where-kernel`，输出必须指向包内 `rpi.exe`（证明双击即跑，
   不依赖 `PI_RPI_BINARY`；这条同时看住 `resolve_kernel` 的「与壳同目录」回退）；
2. 跑 `--journal`，证明 exe 在干净目录里能起来。

没做安装包与签名：不出 MSI/NSIS，也不签 exe，所以首次运行 Windows 会拦一次
（「更多信息 → 仍要运行」）。自动更新同样没做。

**必须先 `. scripts/dev-env.sh`**：本机环境里有一个全局 `CARGO_TARGET_DIR` 指向别的项目，
不先 source 的话 cargo 照样打印 `Finished release`，但产物落在仓库外，
`target/release` 里看不到新 exe。本次演练第一次就是这么「成功」的（踩坑记录）。

release profile 的三个选择（见根 Cargo.toml）：

- `lto = "fat"` + `codegen-units = 1`：体积与运行速度都要，不换 `opt-level="z"`；
- `strip = true`：发布二进制去符号，体积小一截；
- dev profile 里依赖 `debug = false`、自己的代码 `debug = 1`：依赖不改，省 PDB 时间。

## 内核升级演练

    sh scripts/upgrade-core.sh <tag>   # 移 submodule 指针 + 跑 check-core，失败自动退回
    sh scripts/verify-all.sh           # 升级后必须再全跑一遍

为什么要连着跑 verify-all：升级风险不在「能不能编译」，而在三处契约：

1. **协议基线**：ready 帧的 `piBaseline` 变了 → `check-core.sh` 直接红；
2. **命令集**：壳依赖的 52 条命令少一条 → 探针 `examples/smoke` 红；
3. **字段形状**：`get_state` / `get_available_thinking_levels` / `get_available_models`
   / `file_io_request` 的键名变了 → 探针 `examples/controls` 红，界面菜单会空。

## 回滚

submodule 指针与壳是分开的两件事，回滚只要移指针：

    cd core/pi-rust && git checkout <上一个 tag> && cd ../..
    sh scripts/verify-all.sh

壳侧的回滚就是 `git revert`（每个功能一个提交，没有大杂烩提交）。

## 演练记录（本次实跑）

| 项目 | 结果 |
| --- | --- |
| `scripts/verify-all.sh --fast` | 6 步全绿：内核零改动 v0.36.0 · workspace 单测 · 原生 0.9760/0.9723 · parity 双主题缺元素 0 · controls 探针 · smoke 探针 |
| `cargo build --release -p rpiforge-ui` | 4 分 11 秒（LTO fat + codegen-units=1 + strip） |
| 产物自检 | `target/release/rpiforge-ui.exe --journal --session-dir .pi/native-session` 正常输出 |
| `scripts/upgrade-core.sh v0.36.0`（同 tag 演练） | 拉 tag → checkout → 契约校验全绿（指针/干净/无本地提交/基线 1.2.0/命令齐全）→ 指针未变、仓库仍干净 |

升级演练只做「同 tag 往返」，是因为跨 tag 会真的把指针移到上游新版本，
必须有人读 CHANGELOG 并决定是否适配——那是发布动作，不是门禁。
