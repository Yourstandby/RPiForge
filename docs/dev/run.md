# 本地跑起来

## 0. 前置

- Rust 1.88+（本机 1.99），Node 20+（本机 24）
- Windows 需要 WebView2 运行时（Win10/11 通常自带）

## 1. 建内核二进制

```bash
cargo build --release --manifest-path core/pi-rust/Cargo.toml -p rpi-cli
```

产物在 `core/pi-rust/target/release/rpi.exe`。内核是 submodule，构建它不会污染本项目 workspace。

## 2. 指给壳

```bash
export PI_RPI_BINARY="$PWD/core/pi-rust/target/release/rpi.exe"
```

优先级：`PI_RPI_BINARY` → `RPI_BINARY_PATH` → PATH 里的 `rpi`。

## 3. 前端依赖 + 构建

```bash
npm --prefix shell/ui install
npm --prefix shell/ui run build     # 产出 shell/ui/dist，cargo run 需要它
```

## 4. 起壳

```bash
# 不带 HMR（前端用已构建的 dist）
cargo run -p rpiforge-shell

# 带 HMR（tauri CLI 会拉起 vite）
npx --prefix shell/ui tauri dev
```

## 5. 单测 / 校验

```bash
cargo test -p rpiforge-core-rpc   # 协议与参数，12 个用例，不需要内核二进制
sh scripts/smoke-core.sh          # 真起内核：基线、52 条命令、get_state/get_messages、v4 接回、无凭据报错路径
cargo check -p rpiforge-shell     # 壳后端编译
sh scripts/check-core.sh          # 内核零改动 + 契约基线
```

## 本机环境注意

先 `. scripts/dev-env.sh` 可以一次把下面三项设好。

- `CARGO_HTTP_CHECK_REVOKE=false`：本机 schannel 吊销检查离线，不加这个连不上 crates 镜像。
- `CARGO_TARGET_DIR=$PWD/target`：环境里全局指向了别的项目的 target 目录，不覆盖会把
  本仓库的构建产物写到仓库外面去。
- 含 40 位十六进制串的文件会被端点软件加密成垃圾，见 `docs/contract/upstream-pin.md`。

## 起图形界面（实测过的步骤）

```bash
. scripts/dev-env.sh
# 1) 假模型（不需要真 API key）
RPI_MOCK_PORT=0 RPI_MOCK_PORT_FILE=build/mock-port.txt \
RPI_MOCK_TOOL_PATH="$PWD/build/smoke-work/smoke.txt" \
RPI_MOCK_REQUEST_DIR="$PWD/build/ui-requests" \
  ./target/debug/rpiforge-mock-llm.exe &

# 2) 内核配置目录（models.json 指向假模型）
mkdir -p build/ui-agent   # 内容见 scripts/smoke-roundtrip.sh 里的 models.json

# 3) 前端开发服务器
npm --prefix shell/ui run dev &

# 4) 窗口
PI_RPI_BINARY="$PWD/core/pi-rust/target/release/rpi.exe" \
RPI_CODING_AGENT_DIR="$PWD/build/ui-agent" \
  npx --prefix shell/ui tauri dev
```

窗口里：工作目录填 `build/smoke-work`，provider 填 `mock`，model 填 `smoke-model`，点「起会话」。

### 为什么 tauri.conf.json 没有 beforeDevCommand

实测（tauri-cli 2.13）：`beforeDevCommand` 的工作目录是 `D:\Pi\RPiForge\core`（不是
`shell/` 或仓库根），`npm --prefix ../ui` 于是解析成 `core/ui/package.json` 直接 ENOENT，
`tauri dev` 起不来。改成让调用方自己先起 vite（上面第 3 步），`devUrl` 只做指向。
