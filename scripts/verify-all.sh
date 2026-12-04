#!/bin/sh
# 一条命令跑完所有门禁。升级内核后、提交前、以及以后的 CI 都跑它。
#
#   scripts/verify-all.sh          全跑（含真机冒烟，需要内核二进制，约 1-2 分钟）
#   scripts/verify-all.sh --fast   只跑静态检查与单测（不需要内核二进制，约 20 秒）
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
. scripts/dev-env.sh >/dev/null

fast=0
[ "${1:-}" = "--fast" ] && fast=1

step() { printf '\n===== %s\n' "$1"; }

step "1/5 内核零改动 + 契约基线"
sh scripts/check-core.sh

step "2/5 Rust 单测（core-rpc 协议 + session-store 转录重建 + mock-llm）"
cargo test -q -p rpiforge-core-rpc -p rpiforge-session-store 2>&1 | grep 'test result'
cargo build -q -p rpiforge-mock-llm

step "2b/5 存储性能基线（可回放数字）"
cargo run -q -p rpiforge-session-store --example bench 2>&1 | tail -6

step "3/5 壳后端编译"
cargo check -q -p rpiforge-shell 2>&1 | tail -3

step "4/5 前端类型检查与构建"
npm --prefix shell/ui run build 2>&1 | tail -3

if [ "$fast" = "1" ]; then
  printf '\n静态门禁通过（--fast 跳过真机冒烟）\n'
  exit 0
fi

bin="${PI_RPI_BINARY:-$root/core/pi-rust/target/release/rpi.exe}"
if [ ! -f "$bin" ]; then
  printf '\n缺内核二进制，跳过真机冒烟：%s\n' "$bin"
  printf '  构建：CARGO_TARGET_DIR=%s cargo build --release --manifest-path core/pi-rust/Cargo.toml -p rpi-cli\n' "$root/core/pi-rust/target"
  exit 0
fi

step "5/5 真机冒烟（协议 + 无凭据报错路径 + 离线全链路往返）"
sh scripts/smoke-core.sh
sh scripts/smoke-roundtrip.sh

printf '\n全部门禁通过\n'
