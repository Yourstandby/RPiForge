#!/bin/sh
# 真机冒烟：起内核、验 ready 帧基线、验壳依赖的命令、跑两条只读命令。
# 用法：scripts/smoke-core.sh
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
. scripts/dev-env.sh >/dev/null

BIN="${PI_RPI_BINARY:-$root/core/pi-rust/target/release/rpi.exe}"
if [ ! -f "$BIN" ]; then
  echo "找不到内核二进制：$BIN"
  echo "先构建（首次约 9 分钟）："
  echo "  CARGO_TARGET_DIR=\"$root/core/pi-rust/target\" cargo build --release \\"
  echo "    --manifest-path core/pi-rust/Cargo.toml -p rpi-cli"
  exit 1
fi

echo "=== 内核版本"; "$BIN" --version
echo "=== 协议冒烟"
PI_RPI_BINARY="$BIN" cargo run -q -p rpiforge-core-rpc --example smoke
echo "=== 无凭据路径（应报 No API key，且不是 30 秒超时）"
if RPI_SMOKE_API_KEY=none PI_RPI_BINARY="$BIN" cargo run -q -p rpiforge-core-rpc --example smoke 2>&1 | grep -q "No API key"; then
  echo "ok 没凭据时错误原因来自内核 stderr，不是干等超时"
else
  echo "失败：没凭据时的报错没有带出内核 stderr"
  exit 1
fi
