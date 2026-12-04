#!/bin/sh
# 金图门禁：抓图 → 与基线比对。
#
#   sh scripts/golden.sh capture       抓当前构筑的截图到 build/golden/actual
#   sh scripts/golden.sh update        抓图并刷新基线（提交前必须人眼看过差异图）
#   sh scripts/golden.sh check         抓图 + 比对，超阈值就红（CI 用）
#   sh scripts/golden.sh info <png>    看某张图的尺寸
#
# 门禁的意义：视觉一致性从「我觉得像」变成「SSIM 0.973 ≥ 0.97」。
# 没有基线时 check 会失败并提示跑 update —— 绝不默认放行。
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
. scripts/dev-env.sh >/dev/null

manifest=shell/ui/goldens/manifest.json
golden=shell/ui/goldens/web
actual=build/golden/actual
report=build/golden/report

capture() {
  node scripts/golden/capture.mjs \
    --dist shell/ui/dist \
    --manifest "$manifest" \
    --fixtures shell/ui/goldens/fixtures.json \
    --mock scripts/golden/mock-bridge.js \
    --out "$actual"
}

action="$1"
[ -z "$action" ] && action=check

case "$action" in
  capture) capture ;;
  update)
    capture
    rm -rf "$golden"
    mkdir -p "$golden"
    for f in "$actual"/*.png.b64; do cp "$f" "$golden"/; done
    cp "$actual/capture.json" "$golden/capture.json"
    printf '\n基线已刷新：%s\n' "$golden"
    ;;
  check)
    capture
    cargo run -q -p rpiforge-golden -- compare \
      --manifest "$manifest" \
      --golden "$golden" \
      --actual "$actual" \
      --report "$report"
    ;;
  info)
    if [ -z "$2" ]; then echo "用法：scripts/golden.sh info <png|png.b64>"; exit 2; fi
    cargo run -q -p rpiforge-golden -- info "$2"
    ;;
  show)
    # 把 .b64 解成临时 PNG 打开：仓库里的 .png 会被终端安全软件加密成垃圾，
    # 唯一能长期存活的图片形态是 base64 文本。
    if [ -z "$2" ]; then echo "用法：scripts/golden.sh show <png.b64>"; exit 2; fi
    tmpdir="$TEMP"
    [ -z "$tmpdir" ] && tmpdir=/tmp
    out="$tmpdir/rpiforge-golden-show.png"
    node -e 'const fs=require("fs");fs.writeFileSync(process.argv[2],Buffer.from(fs.readFileSync(process.argv[1],"utf8"),"base64"))' "$2" "$out"
    echo "$out"
    opener="$BROWSER"
    [ -z "$opener" ] && opener=xdg-open
    "$opener" "$out" >/dev/null 2>&1 || true
    ;;
  *)
    sed -n '2,10p' "$0"
    exit 2
    ;;
esac
