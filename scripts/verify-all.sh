#!/bin/sh
# 一条命令跑完全部门禁。任何一步红就整体红（set -eu）。
#
#   sh scripts/verify-all.sh              # 全跑（需要 node + Chrome，金图抓图用）
#   sh scripts/verify-all.sh --fast       # 跳过金图抓图与 live 冒烟（改代码时的快循环）
#
# 步骤（顺序即依赖顺序）：
#   1. 内核零改动 + 基线契约        scripts/check-core.sh
#   2. 全部 Rust 单测               cargo test --workspace
#   3. 金图门禁（Web 基线 vs 当前）  scripts/golden.sh check
#   4. 原生 vs Web 逐场景比对        scripts/golden.sh compare-native light|dark
#   5. 逐元素审计（缺元素即红）      rpiforge-golden parity --fail-missing
#   6. 真内核控制面探针             rpiforge-core-rpc --example controls
#   7. 真内核协议冒烟               rpiforge-core-rpc --example smoke
#   8. 原生外壳 live 冒烟           scripts/smoke-native-live.sh
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
. scripts/dev-env.sh >/dev/null

fast=0
if [ "$#" -ge 1 ] && [ "$1" = "--fast" ]; then fast=1; fi
step=0
say() { step=$((step+1)); echo; echo "=== [$step] $* ==="; }

say "内核零改动 + 基线契约"
sh scripts/check-core.sh

say "Rust 单测（workspace）"
cargo test --workspace --quiet

if [ "$fast" -eq 0 ]; then
  say "金图门禁（Web 基线）"
  sh scripts/golden.sh check
fi

say "原生 vs Web 逐场景比对"
for theme in light dark; do
  sh scripts/golden.sh compare-native "$theme" | grep -E 'ssim|门禁'
done

say "逐元素审计（parity，缺元素即红）"
for theme in light dark; do
  cargo run -q -p rpiforge-golden --bin parity -- \
    --dom "build/golden/actual/dom-shell-$theme.json" \
    --web "build/golden/actual/shell-$theme.png.b64" \
    --native "build/golden/native/shell-$theme.png.b64" \
    --scene "shell-$theme" \
    --fail-missing | tail -3
done

kernel=""
for candidate in core/pi-rust/target/release/rpi.exe core/pi-rust/target/release/rpi; do
  if [ -x "$candidate" ]; then kernel="$root/$candidate"; fi
done

if [ -n "$kernel" ]; then
  export PI_RPI_BINARY="$kernel"
  say "真内核控制面探针（模型 / 思考档位 / 工具集 / 压缩）"
  cargo run -q -p rpiforge-core-rpc --example controls | tail -6

  say "真内核协议冒烟"
  cargo run -q -p rpiforge-core-rpc --example smoke | tail -6

  if [ "$fast" -eq 0 ]; then
    say "原生外壳 live 冒烟（假模型 → 内核 → 界面）"
    sh scripts/smoke-native-live.sh | tail -4
  fi

  # 多 agent 冒烟只跑二十来秒，--fast 也带（它验证的是进程/worktree 生命周期，最容易被改坏）
  say "多 agent 冒烟（假模型 → 独立 worktree + 独立内核进程 → 终态 + 自动清理）"
  sh scripts/smoke-fleet.sh | tail -3
else
  echo "（跳过真内核探针：没有构建 core/pi-rust/target/release/rpi）"
fi

echo
echo "全部通过：$step 步"
