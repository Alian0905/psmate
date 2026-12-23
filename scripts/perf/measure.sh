#!/bin/bash
# PSMate 性能测量（G-05，定稿第 9 节）：固定服务集合和日志负载，按场景
# 采样 psmate-daemon 的 RSS 和 CPU，结果追加到 docs/perf/ 下的结果文件。
#
# 用法：scripts/perf/measure.sh [--services 10] [--minutes 10] [--repeat 3]
#                               [--scenario all|idle_watch|idle_alone|many|flood|reconnect]
#                               [--app]
#
# 口径（写结果文件抬头，与 docs/perf/README.md 一致）：
# - 只测发布构建（target/release）的 psmate-daemon；被管服务单独一行报告，
#   不计入后台预算。
# - RSS 是 ps 的 rss（含共享页，近似值）；CPU 用 ps 的 %cpu（macOS 是衰减
#   平均、单核口径 ≤100%）。主机口径不适用本脚本（还没有多进程应用壳）。
# - 五个场景（应用壳落地前，"窗口可见/隐藏"以是否连着 Watch 对应）：
#   idle_watch  空闲 + 一个 psmate logs -f 长连接（守护进程 2 秒采样档）
#   idle_alone  空闲无任何客户端（10 秒采样档）
#   many        30 个托管服务空闲
#   flood       一个托管服务持续刷 stdout 日志洪水
#   reconnect   每 2 秒建断一条 logs -f 连接
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"

services=10 minutes=10 repeat=3 scenario=all
while [[ $# -gt 0 ]]; do
  case $1 in
    --services) services=$2; shift 2 ;;
    --minutes)  minutes=$2;  shift 2 ;;
    --repeat)   repeat=$2;   shift 2 ;;
    --scenario) scenario=$2; shift 2 ;;
    --app) echo "--app 预留：桌面壳是计划③的 Task 1，当前只测守护进程" >&2; shift ;;
    *) echo "未知参数 $1" >&2; exit 2 ;;
  esac
done

PSMATE_BIN="$PWD/target/release/psmate"
DAEMON_BIN="$PWD/target/release/psmate-daemon"
[[ -x $PSMATE_BIN && -x $DAEMON_BIN ]] || { echo "先 cargo build --release -p psmate-cli -p psmate-daemon" >&2; exit 2; }

results="docs/perf/results-$(date +%Y%m%d).csv"
mkdir -p docs/perf
header="时间,场景,重复,服务数,观察秒,RSS最小MiB,RSS平均MiB,RSS最大MiB,CPU平均%,CPU峰值%,采样点"
[[ -f $results ]] || echo "$header" > "$results"

perf_home=$(mktemp -d "/tmp/psmate-perf-home-$(date +%s)-XXXX")
export PSMATE_HOME="$perf_home"

cleanup() {
  bash scripts/perf/workload.sh down "perf-" >/dev/null 2>&1 || true
  pkill -TERM -f "psmate-daemon" 2>/dev/null || true
  sleep 1
  pkill -KILL -f "psmate-perf-" 2>/dev/null || true
  pkill -KILL -f "psmate-daemon" 2>/dev/null || true
  rm -rf "$perf_home"
}
trap cleanup EXIT

# 采样：每隔 5 秒记一次 daemon 的 RSS/CPU，跑满观察窗口，输出 min/avg/max。
sample() { # sample <场景> <重复> <观察秒>
  local scen=$1 rep=$2 secs=$3 actual_services=${4:-?} port=18000
  local daemon_pid
  daemon_pid=$(find_daemon_pid)
  [[ -n $daemon_pid ]] || { echo "采样不到守护进程" >&2; return 1; }
  local n=$((secs / 5)) sum=0 min="" max="" cpu_sum=0 cpu_max=0 points=0
  for _ in $(seq 1 "$n"); do
    read -r rss cpu < <(ps -o rss=,pcpu= -p "$daemon_pid")
    [[ -n ${rss:-} ]] || break
    rss=$((rss / 1024))
    sum=$((sum + rss)); points=$((points + 1))
    [[ -z $min || rss -lt $min ]] && min=$rss
    [[ -z $max || rss -gt $max ]] && max=$rss
    cpu_sum=$(python3 -c "print($cpu_sum + $cpu)")
    cpu_max=$(python3 -c "print(max($cpu_max, $cpu))")
    sleep 5
  done
  [[ $points -gt 0 ]] || { echo "采样不到 daemon（pid $daemon_pid）" >&2; return 1; }
  echo "$(date +%H:%M:%S),$scen,$rep,$actual_services,$((secs)),$min,$(python3 -c "print(round($sum / $points, 1))"),$max,$(python3 -c "print(round($cpu_sum / $points, 2))"),$(python3 -c "print(round($cpu_max, 2))"),$points" >> "$results"
  echo "  [$scen #$rep] RSS ${min}–${max} MiB，CPU 平均 $(python3 -c "print(round($cpu_sum / $points, 2))")%"
}

find_daemon_pid() {
  pgrep -x psmate-daemon | head -1
}

ensure_daemon_and_workload() {
  ensure_daemon_and_workload_at "$services"
}
ensure_daemon_and_workload_at() {
  local count=$1
  "$PSMATE_BIN" ls >/dev/null 2>&1   # 顺带把 daemon 拉起来
  sleep 1
  bash scripts/perf/workload.sh up "$count" "perf-svc" 18000
  sleep 3                            # 等服务被采集入快照
}

run_scenario() {
  local scen=$1 actual_services=$2
  case $scen in
    idle_watch)
      "$PSMATE_BIN" ls >/dev/null 2>&1; sleep 1
      local first_id
      first_id=$("$PSMATE_BIN" ls --json | python3 -c 'import json,sys; print(json.load(sys.stdin)["services"][0]["id"])')
      for rep in $(seq 1 "$repeat"); do
        "$PSMATE_BIN" logs "$first_id" -f >/dev/null 2>&1 &
        local watcher=$!
        sleep 2
        sample "$scen" "$rep" $((minutes * 60)) "$actual_services"
        kill "$watcher" 2>/dev/null || true
      done ;;
    idle_alone)
      for rep in $(seq 1 "$repeat"); do sample "$scen" "$rep" $((minutes * 60)) "$actual_services"; done ;;
    many)
      for rep in $(seq 1 "$repeat"); do sample "$scen" "$rep" $((minutes * 60)) "$actual_services"; done ;;
    flood)
      for rep in $(seq 1 "$repeat"); do
        bash scripts/perf/workload.sh flood "perf-flood-$rep"
        sleep 2
        sample "$scen" "$rep" $((minutes * 60)) "$actual_services"
        bash scripts/perf/workload.sh down "perf-flood-$rep"
      done ;;
    reconnect)
      local first_id
      first_id=$("$PSMATE_BIN" ls --json | python3 -c 'import json,sys; print(json.load(sys.stdin)["services"][0]["id"])')
      for rep in $(seq 1 "$repeat"); do
        (
          local end=$((SECONDS + minutes * 60))
          while (( SECONDS < end )); do
            # macOS 没有 timeout(1)：起 logs -f，2 秒后杀掉，等价一条短连接。
            "$PSMATE_BIN" logs "$first_id" -f >/dev/null 2>&1 &
            local one=$!
            sleep 2
            kill "$one" 2>/dev/null || true
            wait "$one" 2>/dev/null || true
          done
        ) &
        local churn=$!
        sample "$scen" "$rep" $((minutes * 60)) "$actual_services"
        kill "$churn" 2>/dev/null || true
        wait "$churn" 2>/dev/null || true
      done ;;
  esac
}

for scen in idle_watch idle_alone many flood reconnect; do
  [[ $scenario == all || $scenario == $scen ]] || continue
  echo "== 场景 $scen =="
  # many 用 30 个服务（定稿必测负载），其余用 --services 给的数量。
  # 标签里记录实际起的服务数（之前先起 30 个又把计数器改回去，CSV 标签
  # 写成 10，数据没错但标签骗人）。
  actual_services=$services
  if [[ $scen == many && $services -lt 30 ]]; then
    actual_services=30
    ensure_daemon_and_workload_at "$actual_services"
  else
    ensure_daemon_and_workload
  fi
  run_scenario "$scen" "$actual_services"
  bash scripts/perf/workload.sh down "perf-" >/dev/null
  sleep 2
done

echo "完成。结果在 $results"
