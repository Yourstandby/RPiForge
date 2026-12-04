# 编译时间：现状、实测、怎么省

结论先给：**Rust 改动要编，但这件事在实际开发里很少发生**。壳的后端刻意做薄，
日常迭代基本都在前端（零 Rust 编译），真改后端时增量重编约 **6.5 秒**。

## 实测（本机，Rust 1.99，x86_64-pc-windows-msvc，target 在仓库内）

| 场景 | 耗时 |
| --- | --- |
| 首次全量 `cargo build`（tauri 家族 400+ 依赖） | **143 s** |
| 改一行 `shell/src-tauri` 后 `cargo build` | **6.5 s** |
| 改一行 `shell/crates/core-rpc`（下游两个 crate 重编） | **7.0 s** |
| 无改动 `cargo build`（只校验指纹） | 3.1 s |
| 改一行 `cargo check` | 2.4 s |
| `cargo test -p rpiforge-core-rpc`（增删一行） | 2.9 s |
| 改前端 `.tsx` / `.css` | **0**（Vite HMR） |

首次 143 s 是唯一一次性的成本，之后就是秒级。已应用的优化把它从 156 s / 12.3 s
降到 143 s / 6.5 s（见 `Cargo.toml` 的 `[profile.dev]` 与 `.cargo/config.toml`）。

## 按性价比排序的省时间手段

### 1. 架构上就别让前端改动碰 Rust（收益最大，已经做了）

- 后端命令面固定 9 条，冷门能力走 `rpc_call` 通用通道 —— 加一个内核命令不用改 Rust。
- 协议语义、消息拼装全在内核；壳只做展示。所以「加个工具卡片」「改布局」都是纯前端。
- 反过来：**不要**为了省事把业务逻辑写进 `src-tauri`，那会把 0 秒变成 6.5 秒。

### 2. 类型检查用 `cargo check`，要跑才 `build`

```bash
cargo check -p rpiforge-shell     # 2.4s，查类型/借用，不产可执行文件
cargo build -p rpiforge-shell     # 6.5s，要真点界面时再编
```

### 3. 别反复起停：挂住 `tauri dev`

```bash
npx --prefix shell/ui tauri dev
```

改 Rust → 自动增量重编并重启窗口（一次约 6.5 s）；改前端 → HMR 毫秒级。
比「改一次 / 手动 build 一次 / 手动点开一次」省掉绝大部分等待。

### 4. 已应用的 profile 调优（不要再往回改）

```toml
[profile.dev]
debug = 1                      # 行号表够调试，PDB 体积与链接时间大幅下降
[profile.dev.package."*"]
debug = false                  # 依赖不改，不需要调试信息
```
配 `.cargo/config.toml` 的 `link-arg=/DEBUG:NONE`。代价：用 WinDbg 做深度调试时看不到局部变量，
需要临时改回。

### 5. Windows Defender 排除 target 目录（本机还没做，需管理员）

实测收益通常是 20–40%，是这台机器上最大的单点提升：

```powershell
# 管理员 PowerShell
Add-MpPreference -ExclusionPath "D:\Pi\RPiForge\target"
```

### 6. sccache：跨 `clean` / 多分支 / 多项目复用（可选）

```bash
winget install Mozilla.sccache      # 或 cargo install sccache（要编几分钟）
export RUSTC_WRAPPER=sccache
export SCCACHE_DIR="$PWD/.sccache"  # 别放系统盘默认目录，太大
```

注意：sccache 只缓存「编译」，不缓存「链接」。首次仍是 143 s，之后 `cargo clean` 后的重建
能降到十几秒。

### 7. 不要做的事

- 不要为了省编译把逻辑塞进 `build.rs` 或宏：build script 一改就全量重跑。
- 不要在壳里 `use rpi_*`：那会把内核 800+ 个源文件拖进同一个依赖图，每次内核升级都要重编内核。
- 别关 `incremental`（dev profile 默认开）。关掉后每改一行都是十几秒。

## 一句话建议

日常：`npx tauri dev` 挂着，前端随便改。改后端前先 `cargo check` 过类型，确认逻辑对了再让它重编。
把「需要重编 Rust」当成一种设计信号：如果一个需求逼你频繁改 `src-tauri`，说明那个能力本该在内核侧或前端侧。
