#!/bin/sh
# 原生外壳接内核事件的端到端冒烟：
#   起假模型 → 内核用假模型 → 原生界面连内核 → 自动发一条 prompt → 等到 6 条事件 → 截图
#
#   sh scripts/smoke-native-live.sh
#
# 不需要真凭据。产物：
#   build/golden/live/shell-live.png.b64   带转录内容的一帧（不是金图基线，只用来验证链路）
#   .pi/native-session/events.jsonl        内核事件原始帧（排 schema 用）
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
. scripts/dev-env.sh >/dev/null

mkdir -p build/mock-agent build/mock-requests build/golden/live
rm -f build/mock-port.txt
RPI_MOCK_PORT=0 RPI_MOCK_PORT_FILE="$PWD/build/mock-port.txt" \
RPI_MOCK_REQUEST_DIR="$PWD/build/mock-requests" \
  cargo run -q -p rpiforge-mock-llm > build/mock-llm.log 2>&1 &
mock_pid=$!
trap 'kill $mock_pid 2>/dev/null || true' EXIT

i=0
while [ ! -s build/mock-port.txt ] && [ $i -lt 60 ]; do sleep 0.5; i=$((i+1)); done
port=$(head -1 build/mock-port.txt 2>/dev/null || true)
[ -n "$port" ] || { echo "假模型没起来，看 build/mock-llm.log"; tail -5 build/mock-llm.log; exit 1; }
echo "假模型端口 $port"

cat > build/mock-agent/models.json <<EOF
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

cargo build -q -p rpiforge-ui
RPI_CODING_AGENT_DIR="$PWD/build/mock-agent" \
RPI_MOCK_REQUEST_DIR="$PWD/build/mock-requests" \
  timeout 180 ./target/debug/rpiforge-ui.exe \
    --shot build/golden/live/shell-live \
    --live --wait-events 6 --model smoke-model \
    --prompt "你好，介绍一下你自己"
