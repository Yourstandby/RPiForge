#!/bin/sh
# 一条命令跑完全部门禁。任何一步红就整体红（set -eu）。
#
#   sh scripts/verify-all.sh              # 全跑（需要 node + Edge，金图抓图用）
#   sh scripts/verify-all.sh --fast       # 跳过金图抓图与真内核探针（改代码时的快循环）
#
# 步骤（顺序即依赖顺序）：
#   1. 内核零改动 + 基线契约        scripts/check-core.sh
#   2. 全部 Rust 单测               cargo test --workspace
#   3. 前端类型检查 + 构建          npm --prefix shell/ui run build
#   4. 金图门禁（Web 基线 vs 当前）  scripts/golden.sh check
#   5. 真内核协议冒烟               rpiforge-core-rpc --example smoke
#   6. 真内核控制面探针             rpiforge-core-rpc --example controls
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
. scripts/dev-env.sh >/dev/null

fast=0
[ "${1:-}" = "--fast" ] && fast=1
step=0
say() { step=$((step+1)); echo; echo "=== [$step] $* ==="; }

say "内核零改动 + 基线契约"
sh scripts/check-core.sh

say "Rust 单测（workspace）"
cargo test --workspace --quiet

say "前端类型检查 + 构建（shell/ui）"
npm --prefix shell/ui run build

if [ "$fast" -eq 0 ]; then
  say "金图门禁（Web 基线）"
  sh scripts/golden.sh check
fi

kernel=""
for candidate in core/pi-rust/target/release/rpi.exe core/pi-rust/target/release/rpi; do
  if [ -x "$candidate" ]; then kernel="$root/$candidate"; fi
done

if [ -n "$kernel" ]; then
  export PI_RPI_BINARY="$kernel"
  say "真内核协议冒烟"
  cargo run -q -p rpiforge-core-rpc --example smoke | tail -6
  if [ "$fast" -eq 0 ]; then
    say "真内核控制面探针（模型 / 思考档位 / 工具集 / 压缩）"
    cargo run -q -p rpiforge-core-rpc --example controls | tail -6
  fi
else
  echo "（跳过真内核探针：没有构建 core/pi-rust/target/release/rpi）"
fi

echo
echo "全部通过：$step 步"
