#!/bin/sh
# 金图门禁：抓图 → 与基线比对，顺带自检「门禁本身还灵不灵」。
#
#   sh scripts/golden.sh capture       抓当前构筑的截图到 build/golden/actual
#   sh scripts/golden.sh update        抓图并刷新基线（提交前必须人眼看过差异图）
#   sh scripts/golden.sh check         自检 + 抓图 + 比对，超阈值就红（CI 用）
#   sh scripts/golden.sh selfcheck     只跑自检：浅色 vs 深色必须判红
#   sh scripts/golden.sh show <b64>    把 .png.b64 解成临时 PNG 打开
#   sh scripts/golden.sh info <b64>    看某张图的尺寸
#   sh scripts/golden.sh compare-native [light|dark]  原生一帧 vs Web 基线 + 最差区块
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

# 自检：浅色基线当 golden、深色基线当 actual，必须判红。
# 少了这一步，阈值被谁放宽到「什么都放过」也没人发现，金图就退化成摆设。
selfcheck() {
  tmp=build/golden/selfcheck
  rm -rf "$tmp"
  mkdir -p "$tmp/golden" "$tmp/actual"
  cp "$golden/shell-light.png.b64" "$tmp/golden/shell-light.png.b64"
  cp "$golden/shell-dark.png.b64" "$tmp/actual/shell-light.png.b64"
  if cargo run -q -p rpiforge-golden -- compare --manifest shell/ui/goldens/selfcheck.json --golden "$tmp/golden" --actual "$tmp/actual" --report "$tmp/report" >/dev/null 2>&1; then
    echo "金图自检失败：浅色 vs 深色被判通过 —— 阈值宽到无意义"
    exit 1
  fi
  echo "金图自检通过：浅色 vs 深色按预期判红"
}

action="$1"
[ -z "$action" ] && action=check

case "$action" in
  capture) capture ;;
  selfcheck) selfcheck ;;
  update)
    capture
    rm -rf "$golden"
    mkdir -p "$golden"
    for f in "$actual"/*.png.b64; do cp "$f" "$golden"/; done
    cp "$actual/capture.json" "$golden/capture.json"
    printf '\n基线已刷新：%s\n' "$golden"
    ;;
  check)
    selfcheck
    capture
    cargo run -q -p rpiforge-golden -- compare \
      --strict \
      --manifest "$manifest" \
      --golden "$golden" \
      --actual "$actual" \
      --report "$report"
    ;;
  # 原生对照：抓原生一帧 → 与 Web 基线比 → 打出最差区块
  # 这是「复刻进度」的唯一数字来源：ssim 越高越像，hotspots 告诉你下一步改哪。
  compare-native)
    mode="$2"
    [ -z "$mode" ] && mode=light
    mf=shell/ui/goldens/selfcheck.json
    [ "$mode" = "dark" ] && mf=shell/ui/goldens/selfcheck-dark.json
    cargo run -q -p rpiforge-ui -- --shot build/golden/native/shell-$mode --theme "$mode"
    rm -rf build/golden/cross
    mkdir -p build/golden/cross/golden build/golden/cross/actual
    cp "shell/ui/goldens/web/shell-$mode.png.b64" build/golden/cross/golden/
    cp "build/golden/native/shell-$mode.png.b64" build/golden/cross/actual/
    cargo run -q -p rpiforge-golden -- compare --strict --manifest "$mf" --golden build/golden/cross/golden --actual build/golden/cross/actual --report build/golden/cross/report || true
    cargo run -q -p rpiforge-golden -- hotspots --manifest "$mf" --golden build/golden/cross/golden --actual build/golden/cross/actual --cols 16 --rows 12 --top 10
    ;;  info)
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
    sed -n '2,9p' "$0"
    exit 2
    ;;
esac
