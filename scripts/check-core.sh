#!/bin/sh
# 校验内核零改动：submodule 干净、指针在某个上游 tag 上、无本地提交、origin 是上游、契约基线未漂移。
#
# 设计约束：本仓库不放「单独的数据文件」当事实来源（含 40 位十六进制的文件在本机
# 会被端点软件加密成 %TSD-Header-###% 的 8KB 垃圾，实测 15 秒内发生）。
# 所以 pin 一律从 git 现场推导，期望值写在本脚本里。
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"

core=core/pi-rust
[ -d "$core" ] || { echo "缺少内核目录 $core（git submodule update --init）"; exit 1; }

# 本脚本内联的契约期望：改这里等于冻结一次契约，必须人工确认。
EXPECT_PI_BASELINE=1.2.0
EXPECT_MAX_FRAME_EXPR='4*1024*1024'
# 壳真正依赖的内核命令（docs/contract/kernel-contract.md 第 2 节）。
REQUIRED_COMMANDS="prompt abort stop_run get_state set_model get_messages get_message_window"

head_sha=$(git -C "$core" rev-parse HEAD)
tag=$(git -C "$core" describe --tags --exact-match 2>/dev/null || true)
if [ -z "$tag" ]; then
  echo "指针不在任何 tag 上：$head_sha。内核只能停在发布 tag 上。"
  exit 1
fi
echo "ok 指针 = $tag"

dirty=$(git -C "$core" status --porcelain)
if [ -n "$dirty" ]; then
  echo "内核有改动，违反零改动原则（docs/decisions/0001-zero-patch-core.md）："
  echo "$dirty"
  exit 1
fi
echo "ok 内核工作区干净"

origin=$(git -C "$core" config --get remote.origin.url || true)
case "$origin" in
  *bigfish1913/pi-rust*) echo "ok origin = $origin" ;;
  *) echo "origin 不是上游：$origin"; exit 1 ;;
esac

ahead=$(git -C "$core" rev-list --count "$tag..HEAD" 2>/dev/null || echo 0)
if [ "$ahead" != "0" ]; then
  echo "内核在上游 $tag 之上有 $ahead 个本地提交"
  exit 1
fi
echo "ok 无本地提交"

proto=$core/crates/rpi-cli/src/rpc/protocol.rs
[ -f "$proto" ] || { echo "缺少 $proto"; exit 1; }
baseline=$(grep -o 'PI_BASELINE: &str = "[^"]*"' "$proto" | sed 's/.*"\(.*\)"/\1/')
# 上游写的是表达式（4 * 1024 * 1024），归一化后比对，别假装能算它。
frame=$(grep -o 'MAX_FRAME_BYTES: usize = [0-9][0-9]* *\* *[0-9][0-9]* *\* *[0-9][0-9]*' "$proto" | sed 's/.*= *//' | tr -d ' ')
echo "内核自报：PI_BASELINE=$baseline MAX_FRAME_BYTES=$frame"
[ "$baseline" = "$EXPECT_PI_BASELINE" ] || { echo "PI_BASELINE 漂移：期望 $EXPECT_PI_BASELINE 实际 $baseline"; exit 1; }
[ "$frame" = "$EXPECT_MAX_FRAME_EXPR" ] || { echo "MAX_FRAME_BYTES 漂移：期望 $EXPECT_MAX_FRAME_EXPR 实际 $frame"; exit 1; }
echo "ok 契约基线未漂移"

missing=""
for cmd in $REQUIRED_COMMANDS; do
  grep -q "\"$cmd\"" "$proto" || missing="$missing $cmd"
done
if [ -n "$missing" ]; then
  echo "内核缺少壳依赖的命令:$missing"
  exit 1
fi
echo "ok 壳依赖的命令齐全"

echo "内核零改动校验通过（$tag）"
