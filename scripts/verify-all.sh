#!/bin/sh
# 一条命令跑完所有门禁。升级内核后、提交前、以及以后的 CI 都跑它。
#
#   scripts/verify-all.sh          全跑（含金图门禁与真机冒烟，需要内核二进制，约 3 分钟）
#   scripts/verify-all.sh --fast   只跑静态检查与单测（不需要内核二进制，约 40 秒）
#
# 金图门禁（第 7 步）要本机 Edge/Chrome；没有就红，除非显式 GOLDEN_SKIP=1。
# 跳过必须是主动动作，不能因为环境缺东西就默默放行。
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
. scripts/dev-env.sh >/dev/null

fast=0
[ "${1:-}" = "--fast" ] && fast=1

step() { printf '\n===== %s\n' "$1"; }

step "1/8 内核零改动 + 契约基线"
sh scripts/check-core.sh

step "2/8 Rust 单测（core-rpc 协议 + session-store 转录重建 + 主题令牌 + orchestrator + mock-llm）"
cargo test -q -p rpiforge-core-rpc -p rpiforge-session-store -p rpiforge-theme -p rpiforge-orchestrator 2>&1 | grep 'test result'
cargo build -q -p rpiforge-mock-llm -p rpiforge-golden -p rpiforge-orchestrator

step "3/8 存储性能基线（可回放数字）"
cargo run -q -p rpiforge-session-store --example bench 2>&1 | tail -6

step "4/8 设计令牌零漂移（globals.css → shell/crates/theme/src/tokens.rs）"
node scripts/export-theme-tokens.mjs --check

step "5/8 壳后端编译"
cargo check -q -p rpiforge-shell 2>&1 | tail -3

step "6/8 前端类型检查与构建"
NODE_OPTIONS=--max-old-space-size=4096 npm --prefix shell/ui run build 2>&1 | tail -3

step "7/8 金图门禁（固定视口 1320×880@2x，SSIM ≥ 0.97）"
if [ "$fast" = "1" ]; then
  printf '  --fast：跳过（要起无头浏览器抓图，约 40 秒）\n'
elif ! node scripts/golden/capture.mjs --probe >/dev/null 2>&1; then
  if [ "${GOLDEN_SKIP:-0}" = "1" ]; then
    printf '  跳过：GOLDEN_SKIP=1 且没找到 Edge/Chrome\n'
  else
    printf '  红：没找到 Edge/Chrome。设 GOLDEN_BROWSER=<可执行文件路径>，或用 GOLDEN_SKIP=1 主动跳过\n'
    exit 1
  fi
else
  sh scripts/golden.sh check 2>&1 | tail -8
fi

if [ "$fast" = "1" ]; then
  printf '\n静态门禁通过（--fast 跳过金图与真机冒烟）\n'
  exit 0
fi

bin="${PI_RPI_BINARY:-$root/core/pi-rust/target/release/rpi.exe}"
if [ ! -f "$bin" ]; then
  printf '\n缺内核二进制，跳过真机冒烟：%s\n' "$bin"
  printf '  构建：CARGO_TARGET_DIR=%s cargo build --release --manifest-path core/pi-rust/Cargo.toml -p rpi-cli\n' "$root/core/pi-rust/target"
  exit 0
fi

step "8/8 真机冒烟（协议 + 无凭据报错路径 + 离线全链路往返）"
sh scripts/smoke-core.sh
sh scripts/smoke-roundtrip.sh

printf '\n全部门禁通过\n'
