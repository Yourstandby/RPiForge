#!/bin/sh
# 本地开发环境默认值。用：. scripts/dev-env.sh   （必须在仓库里 source）
#
# 本机有三个全局设置会坏事，这里兜住：
#   1. 全局 CARGO_TARGET_DIR 指向别的项目 —— 不覆盖会把产物写到仓库外面
#   2. schannel 吊销检查离线 —— 不关掉连不上 crates 镜像
#   3. 全局 NODE_OPTIONS 把 V8 堆压到 192MB —— tsc 直接 OOM
#
# 注意：被 source 时 $0 是 shell 自己，拿不到脚本路径。所以从当前目录往上找
# 「同时有 Cargo.toml 和 core/pi-rust」的那一层当仓库根。

find_root() {
  dir=$(pwd)
  while [ "$dir" != "/" ] && [ -n "$dir" ]; do
    if [ -f "$dir/Cargo.toml" ] && [ -d "$dir/core/pi-rust" ]; then
      printf '%s' "$dir"
      return 0
    fi
    dir=$(dirname "$dir")
  done
  return 1
}

RPI_ROOT="${RPI_ROOT:-$(find_root)}"
if [ -z "$RPI_ROOT" ]; then
  echo "找不到仓库根（要同时有 Cargo.toml 和 core/pi-rust）。请 cd 到仓库里再 source。" >&2
  return 1 2>/dev/null || exit 1
fi

export CARGO_TARGET_DIR="$RPI_ROOT/target"
export CARGO_HTTP_CHECK_REVOKE=false

# 本机全局 NODE_OPTIONS 是 --max-old-space-size=192（别处遗留），tsc --noEmit 会在
# 190MB 处直接 OOM（FATAL ERROR: Reached heap limit）。前端构建必须自己撑开。
# 踩坑记录：exit=134 + "JavaScript heap out of memory"，不是代码错。
export NODE_OPTIONS="--max-old-space-size=4096 --max-semi-space-size=16"

# 内核二进制：建过就用建好的那个
for candidate in "$RPI_ROOT/core/pi-rust/target/release/rpi.exe" "$RPI_ROOT/core/pi-rust/target/release/rpi"; do
  if [ -f "$candidate" ]; then
    export PI_RPI_BINARY="$candidate"
    break
  fi
done

echo "RPI_ROOT=$RPI_ROOT"
echo "CARGO_TARGET_DIR=$CARGO_TARGET_DIR"
echo "PI_RPI_BINARY=${PI_RPI_BINARY:-（未构建内核，先 cargo build --release -p rpi-cli）}"
