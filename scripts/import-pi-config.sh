#!/bin/sh
# 把 PiForge（pi 类型底座）的模型配置迁移到内核（rpi）的 agent 目录。
#
# 为什么需要：壳与内核都只认内核自己的 ~/.rpi/agent/models.json；PiForge 原来的
# 密钥与 provider 在 ~/.pi/agent/models.json，两边目录不同 —— 不迁移的话界面里
# 模型列表是空的、发消息会报 No API key。
#
# 规则：目标不存在才复制；存在时先备份再覆盖（--force）。不回显任何密钥。
set -eu

pi_dir="${PI_AGENT_DIR:-$HOME/.pi/agent}"
rpi_dir="${RPI_CODING_AGENT_DIR:-$HOME/.rpi/agent}"
force=0
if [ "${1:-}" = "--force" ]; then force=1; fi

if [ ! -f "$pi_dir/models.json" ]; then
  echo "没有找到 $pi_dir/models.json，无需迁移"
  exit 0
fi

mkdir -p "$rpi_dir"
if [ -f "$rpi_dir/models.json" ]; then
  if [ "$force" = "0" ]; then
    echo "目标已存在：$rpi_dir/models.json（要覆盖用 --force）"
    exit 0
  fi
  backup="$rpi_dir/models.json.bak-$(date +%Y%m%d-%H%M%S)"
  cp "$rpi_dir/models.json" "$backup"
  echo "已备份旧配置：$backup"
fi

cp "$pi_dir/models.json" "$rpi_dir/models.json"
chmod 600 "$rpi_dir/models.json" 2>/dev/null || true
echo "已迁移：$pi_dir/models.json → $rpi_dir/models.json"

# 只报告 provider / model 数量与凭据来源，绝不回显密钥。
node "$(dirname "$0")/import-pi-config.mjs" "$rpi_dir/models.json" 2>/dev/null || true
