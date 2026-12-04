# 打包与内核升级演练

## 一条命令验完

    sh scripts/verify-all.sh          # 全量：内核零改动 → 单测 → 金图 → parity → 真内核探针 → live 冒烟
    sh scripts/verify-all.sh --fast   # 快循环：跳过金图抓图与 live 冒烟（改代码时用）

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
