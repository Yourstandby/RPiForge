#!/bin/sh
# 本地开发环境默认值。用：. scripts/dev-env.sh
#
# 本机有两个全局设置会坏事，这里兜住：
#   1. 全局 CARGO_TARGET_DIR 指向别的项目 —— 不覆盖会把产物写到仓库外面
#   2. schannel 吊销检查离线 —— 不关掉连不上 crates 镜像

root=$(cd "$(dirname "$0")/.." 2>/dev/null && pwd || pwd)
RPI_ROOT="${RPI_ROOT:-$root}"

export CARGO_TARGET_DIR="$RPI_ROOT/target"
export CARGO_HTTP_CHECK_REVOKE=false

# 内核二进制：建过就用建好的那个
if [ -f "$RPI_ROOT/core/pi-rust/target/release/rpi.exe" ]; then
  export PI_RPI_BINARY="$RPI_ROOT/core/pi-rust/target/release/rpi.exe"
elif [ -f "$RPI_ROOT/core/pi-rust/target/release/rpi" ]; then
  export PI_RPI_BINARY="$RPI_ROOT/core/pi-rust/target/release/rpi"
fi

echo "RPI_ROOT=$RPI_ROOT"
echo "CARGO_TARGET_DIR=$CARGO_TARGET_DIR"
echo "PI_RPI_BINARY=${PI_RPI_BINARY:-（未构建内核，先 cargo build --release -p rpi-cli）}"
