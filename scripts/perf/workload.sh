#!/bin/bash
# PSMate 性能测量的负载脚本：用 psmate run 起指定数量的轻量托管服务，
# 或构造日志洪水。只被 measure.sh 调用；单独使用时子命令见 usage。
#
# 用法：
#   workload.sh up <数量> <基名> <起始端口>     起 N 个 python3 -m http.server
#   workload.sh flood <名字>                    起一个往 stdout 洪水输出的 sh
#   workload.sh down <基名>                     停掉 up 起的全部服务
set -euo pipefail

# 找到本仓库刚构建出来的 psmate 二进制（测量要求用 release 构建来测）。
PSMATE_BIN="${PSMATE_BIN:-$(git rev-parse --show-toplevel)/target/release/psmate}"

case "${1:-}" in
  up)
    count=$2 base=$3 port0=$4
    for i in $(seq 1 "$count"); do
      port=$((port0 + i))
      dir=$(mktemp -d "/tmp/psmate-perf-$(date +%s)-$i-XXXX")
      mkdir -p "$dir"
      nohup "$PSMATE_BIN" run --name "$base-$i" --cwd "$dir" -- \
        python3 -m http.server "$port" >/dev/null 2>&1 &
    done
    ;;
  flood)
    name=$2
    dir=$(mktemp -d "/tmp/psmate-perf-flood-$(date +%s)-XXXX")
    nohup "$PSMATE_BIN" run --name "$name" --cwd "$dir" -- \
      sh -c 'while true; do echo "spam line for flood testing 0123456789"; done' >/dev/null 2>&1 &
    ;;
  down)
    base=$2
    # 精确按服务名逐个停；找不到的忽略（可能已被停掉）。
    "$PSMATE_BIN" ls --all --json 2>/dev/null | python3 -c '
import json, sys
doc = json.load(sys.stdin)
for s in doc.get("services", []):
    n = s.get("name", "")
    if n.startswith(sys.argv[1]):
        print(s["id"])
' "$base" | while IFS= read -r id; do
      "$PSMATE_BIN" stop "$id" >/dev/null 2>&1 || true
    done
    ;;
  *)
    echo "usage: workload.sh up <数量> <基名> <起始端口> | flood <名字> | down <基名>" >&2
    exit 2
    ;;
esac
