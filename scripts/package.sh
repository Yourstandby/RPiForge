#!/bin/sh
# 打可分发包（Tauri 壳 + 内核）：dist/RPiForge-win64/ + zip。
#
#   sh scripts/package.sh            # 用已建好的 release 产物
#   sh scripts/package.sh --build    # 先建前端 + 壳 + 内核（LTO 全量约数分钟）
#
# 2026-12：原生 egui 壳下线后，交付物是 Tauri 壳（rpiforge-shell.exe）。
# 与内核的边界没变：内核仍是 submodule 里的 rpi.exe，只当外部进程用。
#
# 自检（不开窗口）：
#   1. 壳里内嵌了前端产物（assets 大小 > 0，说明没退化成「去连 dev server」）
#   2. 包内 rpi.exe 与壳同目录 —— 壳按「与壳同目录」找内核
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
. scripts/dev-env.sh >/dev/null

build=0
[ "${1:-}" = "--build" ] && build=1

shell=target/release/rpiforge-shell.exe
kernel=core/pi-rust/target/release/rpi.exe

if [ "$build" = 1 ]; then
  echo "== 建前端（内嵌进壳）"
  npm --prefix shell/ui run build
  echo "== 建壳（Tauri）"
  cargo build --release -p rpiforge-shell
  echo "== 建内核（零改动 submodule）"
  cargo build --release --manifest-path core/pi-rust/Cargo.toml -p rpi-cli
fi

[ -f "$shell" ] || { echo "缺少 $shell（先 sh scripts/package.sh --build）" >&2; exit 1; }
[ -f "$kernel" ] || { echo "缺少 $kernel（先 sh scripts/package.sh --build）" >&2; exit 1; }

out="dist/RPiForge-win64"
rm -rf "$out"
mkdir -p "$out"
cp "$shell" "$out/rpiforge-shell.exe"
cp "$kernel" "$out/rpi.exe"
cp core/pi-rust/LICENSE "$out/LICENSE-core.txt"
icon=RPiForge.ico
[ -f "$icon" ] || icon=RPiForge.ico/RPiForge.ico
cp "$icon" "$out/RPiForge.ico"

cat > "$out/README.txt" <<'EOF'
RPiForge（Tauri 壳 + pi-rust 内核）

怎么跑
  1. 解压到任意目录（路径里有空格没问题）
  2. 双击 rpiforge-shell.exe
  3. 内核按「与壳同目录」自动找到，不需要配 PI_RPI_BINARY

目录
  rpiforge-shell.exe  壳（Tauri 2 + WebView2，界面是 shell/ui 的产物，已内嵌）
  rpi.exe             pi-rust 内核（未做任何改动，submodule 跟随上游 tag）
  RPiForge.ico        图标
  LICENSE-core.txt    内核许可证

依赖
  Windows 10/11 自带 WebView2 Runtime；老系统需要先装
  https://developer.microsoft.com/microsoft-edge/webview2/

凭据
  壳不改内核的配置读取：模型凭据仍由内核自己找（用户目录下的 pi 配置）。
EOF

echo "== 自检：前端产物内嵌（不是去连 dev server）"
size=$(wc -c < "$out/rpiforge-shell.exe")
[ "$size" -gt 3000000 ] || { echo "自检失败：壳只有 ${size} 字节，像没内嵌前端" >&2; exit 1; }
echo "  壳 ${size} 字节"

echo "== 自检：内核与壳同目录"
[ -f "$out/rpi.exe" ] || { echo "自检失败：包内没有 rpi.exe" >&2; exit 1; }
echo "  $(ls -l "$out" | tr -s ' ' | cut -d' ' -f5,9 | tr '\n' ' ')"

if command -v powershell >/dev/null 2>&1; then
  echo "== 压 zip"
  rm -f dist/RPiForge-win64.zip
  powershell -NoProfile -Command "Compress-Archive -Path dist\RPiForge-win64 -DestinationPath dist\RPiForge-win64.zip -Force" || {
    echo "压包失败（$out 已就绪，可手工打包）" >&2
    exit 1
  }
  ls -lh dist/RPiForge-win64.zip
else
  echo "（没有 powershell，跳过 zip：$out 已就绪）"
fi

echo "== 完成：$out"
