#!/bin/sh
# 全链路离线冒烟：假模型（真 HTTP/SSE）↔ 真内核 ↔ 真工具。
# 不需要任何 API key。用法：scripts/smoke-roundtrip.sh
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
. scripts/dev-env.sh >/dev/null

BIN="${PI_RPI_BINARY:-$root/core/pi-rust/target/release/rpi.exe}"
[ -f "$BIN" ] || { echo "缺内核二进制：$BIN（先 cargo build --release -p rpi-cli）"; exit 1; }

AGENT_DIR="$root/build/mock-agent"
REQ_DIR="$root/build/mock-requests"
TOOL_FILE="$root/build/smoke-work/smoke.txt"
PORT_FILE="$root/build/mock-port.txt"

rm -rf "$AGENT_DIR" "$REQ_DIR" "$PORT_FILE"
mkdir -p "$AGENT_DIR" "$root/build/smoke-work"
printf '%s\n' 'rpi-smoke-ok' > "$TOOL_FILE"

echo "=== 起假模型（系统分配端口）"
RPI_MOCK_PORT=0 RPI_MOCK_PORT_FILE="$PORT_FILE" RPI_MOCK_TOOL_PATH="$TOOL_FILE" \
  RPI_MOCK_REQUEST_DIR="$REQ_DIR" \
  cargo run -q -p rpiforge-mock-llm > "$root/build/mock-llm.log" 2>&1 &
MOCK_PID=$!
cleanup() { kill "$MOCK_PID" 2>/dev/null || true; }
trap cleanup EXIT

port=""
for _ in $(seq 1 120); do
  if [ -s "$PORT_FILE" ]; then port=$(cat "$PORT_FILE"); break; fi
  sleep 0.5
done
[ -n "$port" ] || { echo "假模型没起来，看 build/mock-llm.log"; tail -5 "$root/build/mock-llm.log"; exit 1; }
curl -sf "http://127.0.0.1:$port/health" >/dev/null || { echo "假模型健康检查失败"; exit 1; }
echo "假模型端口 $port"

# 假模型地址写进内核自己的 models.json（用 RPI_CODING_AGENT_DIR 隔离，不碰 ~/.rpi）。
cat > "$AGENT_DIR/models.json" <<EOF
{
  "providers": {
    "mock": {
      "api": "openai-completions",
      "baseUrl": "http://127.0.0.1:$port/v1",
      "apiKey": "mock-key-not-a-secret",
      "models": [{ "id": "smoke-model", "name": "Smoke Model" }]
    }
  }
}
EOF

echo "=== 往返冒烟（内核配置目录：$AGENT_DIR）"
RPI_CODING_AGENT_DIR="$AGENT_DIR" \
RPI_MOCK_REQUEST_DIR="$REQ_DIR" \
RPI_MOCK_TOOL_PATH="$TOOL_FILE" \
PI_RPI_BINARY="$BIN" \
  timeout 180 cargo run -q -p rpiforge-core-rpc --example roundtrip
