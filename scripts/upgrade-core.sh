#!/bin/sh
# 升级内核到指定上游 tag。只移动 submodule 指针，不改内核代码。
# 用法：scripts/upgrade-core.sh v0.36.1
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"

ref=${1:-}
[ -n "$ref" ] || { echo "用法：scripts/upgrade-core.sh <tag>"; exit 1; }

sh scripts/check-core.sh >/dev/null || { echo "当前内核状态不合法，先跑 scripts/check-core.sh 看清楚"; exit 1; }

core=core/pi-rust
old_tag=$(git -C "$core" describe --tags --exact-match)

echo "=== 拉取 $ref"
git -C "$core" fetch --depth 1 origin tag "$ref" 2>&1 | tail -2
git -C "$core" checkout -q "$ref"

echo "=== 上游变更（$old_tag → $ref）"
git -C "$core" log --oneline "$old_tag..$ref" 2>/dev/null | head -20 || echo "(浅克隆无共同历史，用上游 CHANGELOG 看)"

echo "=== 契约校验"
if ! sh scripts/check-core.sh; then
  echo "校验失败：要么先改壳适配新协议（docs/contract/kernel-contract.md），要么退回 $old_tag。"
  git -C "$core" checkout -q "$old_tag"
  echo "已退回 $old_tag"
  exit 1
fi

cat <<'TIP'

=== 剩下的人工步骤
1. 若上面提示基线/命令表变了：先改 scripts/check-core.sh 里内联的期望值，
   再去壳里真正适配。
2. 重建二进制：cargo build --release --manifest-path core/pi-rust/Cargo.toml -p rpi-cli
3. 真机联调：起 rpi --mode rpc，看 ready 帧，跑一次完整 tool round-trip。
4. 更新 docs/contract/upstream-pin.md 的版本表格（只写 tag，别写完整 commit 哈希：
   本机端点软件会把含 40 位十六进制的文件加密成垃圾）。
5. 提交指针变更：git add core/pi-rust && git commit -m "chore(core): bump pi-rust $old_tag -> <新版本>"
TIP
