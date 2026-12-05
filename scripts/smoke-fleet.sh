#!/bin/sh
# 多 agent 冒烟：假模型 → 派一个 worker（独立 worktree + 独立内核进程）→ 等它进终态。
#
#   sh scripts/smoke-fleet.sh
#
# 与 smoke-native-live.sh 同一套假模型配置（RPI_CODING_AGENT_DIR 指向 build/mock-agent），
# worker 是 rpi 子进程，会继承同一份环境，所以不需要额外参数。
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
. scripts/dev-env.sh >/dev/null

mkdir -p build/mock-agent build/mock-requests build/fleet-sessions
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

kernel="$PI_RPI_BINARY"
if [ -z "$kernel" ]; then
  kernel="$root/core/pi-rust/target/release/rpi.exe"
fi

RPI_CODING_AGENT_DIR="$PWD/build/mock-agent" \
RPI_MOCK_REQUEST_DIR="$PWD/build/mock-requests" \
  timeout 180 ./target/debug/rpiforge-ui.exe \
    --fleet-smoke --model smoke-model \
    --kernel "$kernel" \
    --session-dir "$PWD/build/fleet-sessions" \
    --prompt "用一句话证明你在工作"
