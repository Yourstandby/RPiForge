#!/bin/sh
# 打可分发包：壳 + 内核 + 许可证装进 dist/RPiForge-win64/，再压成 zip。
#
#   sh scripts/package.sh            # 用已建好的 release 产物
#   sh scripts/package.sh --build    # 先重建壳与内核（LTO 全量约 4 分钟起）
#
# 自检两条（都不开窗口、不需要凭据）：
#   1. 从包外目录跑 --where-kernel，必须解析到包内 rpi.exe（证明双击即跑，不靠环境变量）
#   2. 跑 --journal，证明 exe 能起来并写出命令统计
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
. scripts/dev-env.sh >/dev/null

build=0
[ "${1:-}" = "--build" ] && build=1

ui="target/release/rpiforge-ui.exe"
kernel="core/pi-rust/target/release/rpi.exe"

if [ "$build" = 1 ]; then
  echo "== 建内核（零改动 submodule）"
  cargo build --release --manifest-path core/pi-rust/Cargo.toml -p rpi-cli
  echo "== 建壳"
  cargo build --release -p rpiforge-ui
fi

[ -f "$ui" ] || { echo "缺少 $ui（先 sh scripts/package.sh --build）" >&2; exit 1; }
[ -f "$kernel" ] || { echo "缺少 $kernel（先 sh scripts/package.sh --build）" >&2; exit 1; }

out="dist/RPiForge-win64"
rm -rf "$out"
mkdir -p "$out"
cp "$ui" "$out/rpiforge-ui.exe"
cp "$kernel" "$out/rpi.exe"
cp core/pi-rust/LICENSE "$out/LICENSE-core.txt"
icon=RPiForge.ico
# 仓库里的 RPiForge.ico 是个目录（实际图标在里面一层），两种形态都认
[ -f "$icon" ] || icon=RPiForge.ico/RPiForge.ico
cp "$icon" "$out/RPiForge.ico"

cat > "$out/README.txt" <<'EOF'
RPiForge（原生外壳 + pi-rust 内核）

怎么跑
  1. 解压到任意目录（路径里有空格没问题）
  2. 双击 rpiforge-ui.exe
  3. 内核按「与壳同目录」自动找到，不需要配 PI_RPI_BINARY

目录
  rpiforge-ui.exe   壳（egui/eframe 原生界面）
  rpi.exe           pi-rust 内核（未做任何改动，submodule 跟随上游 tag）
  RPiForge.ico      图标
  LICENSE-core.txt  内核许可证

凭据
  壳不改内核的配置读取：模型凭据仍由内核自己找（用户目录下的 pi 配置）。
  想确认壳会拉起哪个内核：rpiforge-ui.exe --where-kernel

排障（都不开窗口）
  rpiforge-ui.exe --list-sessions                      扫到哪些内核会话
  rpiforge-ui.exe --replay <events.jsonl>              离线重建转录
  rpiforge-ui.exe --journal --session-dir <dir>        这次下发过哪些命令
EOF

echo "== 自检：包外目录解析内核"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
# dev-env.sh 导出了 PI_RPI_BINARY（开发用），自检要屏蔽它——包必须靠「与壳同目录」找到内核
line=$(cd "$tmp" && env -u PI_RPI_BINARY -u RPI_BINARY_PATH "$root/$out/rpiforge-ui.exe" --where-kernel)
echo "  $line"
case "$line" in
  *RPiForge-win64*rpi.exe*) ;;
  *) echo "自检失败：内核没解析到包内（$line）" >&2; exit 1;;
esac

echo "== 自检：exe 能起来"
( cd "$tmp" && env -u PI_RPI_BINARY -u RPI_BINARY_PATH "$root/$out/rpiforge-ui.exe" --journal --session-dir "$tmp/session" >/dev/null )

if command -v powershell >/dev/null 2>&1; then
  echo "== 压 zip"
  rm -f dist/RPiForge-win64.zip
  powershell -NoProfile -Command "Compress-Archive -Path dist\RPiForge-win64 -DestinationPath dist\RPiForge-win64.zip -Force" || {
    echo "压包失败（dist/RPiForge-win64 已就绪，可手工打包）" >&2
    exit 1
  }
  ls -lh dist/RPiForge-win64.zip
else
  echo "（没有 powershell，跳过 zip：$out 已就绪）"
fi

echo "== 完成：$out"
ls -lh "$out"
