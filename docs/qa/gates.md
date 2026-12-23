# 质量门（G-01 到 G-05）

按定稿第 9 节逐项记录实测数字和结论。每项有结论才往下做；不通过按退路调整并回改定稿。

| 编号 | 要验证的事 | 结论 | 状态 |
| --- | --- | --- | --- |
| G-01 | 采集准不准、快不快；谁起的能不能认出来 | 一轮采集并行口径 p95 0.65 秒 ≤ 1 秒，通过；「三种 AI 都能认出」目前只有 ZCode 有真实数据，部分验证 | 部分验证（速度通过；启动者识别 1/3 实测） |
| G-02 | 托管子进程的生命周期 | 逐条有自动化测试证据（见下方 G-02 小节）；结论：通过 | 通过（测试证据） |
| G-03 | 菜单栏壳 | 计划③ | 待验证 |
| G-04 | 外部来源缺失 | 三种缺失场景并行口径一轮都在 0.65–1.52 秒，< 2 秒，其它来源不受影响 | 通过 |
| G-05 | 性能预算 | daemon 侧五场景全量实测达标（空闲 CPU 最高 0.77% < 1%；RSS 最差均值 29.6 MiB < 40 MiB），重连场景超标已修复并全量复测达标（均值 ≤19.9 / 峰值 ≤22 MiB，CSV 行 16–18）；应用壳的另一半在计划③ | 通过（daemon 侧） |

---

## G-01 采集准确性与启动者识别（Task 3）

### 环境

- 机器：macOS 14.5，Apple Silicon（arm64）。
- 方法：`spikes/collect`（release 构建），每个对象测 5 次取中位数和 p95（nearest-rank）；每次测量都新建 `System` / 重新 spawn 外部命令，对应守护进程每轮采样的真实用法。超时口径：lsof 3 秒、docker 1.5 秒、brew 1.5 秒。
- 本机进程约 550 个；机器上没有 java 在跑、没有 Docker 容器在跑，5 个 lsof_fd 候选为 node、python3 加 3 个系统用户进程（accountsd、AirPlayUIAgent、akd）。

### 各对象耗时（2026-12-23，Docker daemon 未启动状态）

| 对象 | 中位数 | p95 |
| --- | --- | --- |
| sysinfo 全量进程表（550 个进程） | 5.6 ms | 7.1 ms |
| `lsof -nP -iTCP -sTCP:LISTEN -Fpn` | 44.1 ms | 45.9 ms |
| `netstat -anv -p tcp` | 15.8 ms | 15.9 ms |
| `docker ps --format '{{json .}}'`（daemon 未启动，快速失败） | 47.1 ms | 175.2 ms |
| `brew services list --json` | 600.2 ms | 631.5 ms |
| `lsof -a -p <pid> -d 1,2 -Fn` × 5 个候选（各一次） | 26.2–30.9 ms | — |
| **一轮合计（串行口径）** | **858.1 ms** | **1020.9 ms** |
| **一轮合计（并行口径：sysinfo + 外部命令并发）** | **590.6 ms** | **646.7 ms** |

- 结论：一轮采集 p95 0.65 秒 ≤ 1 秒，**速度项通过**。前提是外部命令并行执行（串行口径 p95 约 1.02 秒，贴近 1 秒上限且无余量）。采样间隔不需要放宽到 5 秒，退路不用启用。
- 上表明细数字与合计行来自同一次运行，留档在 `spikes/collect/out/time_main.txt`（2026-12-23 01:34 CST，不入库）。
- spike 进程自身 RSS：起点 3.1 MiB → 全程增量约 3.9 MiB（其中 sysinfo 进程表阶段约 3.0 MiB），对守护进程的 40 MiB 预算不构成压力。
- 注意 brew 是最慢来源（中位 600.2 ms，p95 631.5 ms，含冷启动波动）；并行执行下不拖累其他来源。

### 端口来源选型（详见 ADR-0002）

`lsof -nP -iTCP -sTCP:LISTEN -Fpn` 中位 44.1 ms 且直接带 pid，首选；`netstat -anv -p tcp` 15.8 ms 更快但要自己做 pid→端口关联且字段多、解析面大。定稿的退路（换 netstat 或 libproc）不需要启用。

### 启动者识别（probe）

| 来源 | 拿到数据 | 判定信号（祖先链摘要） |
| --- | --- | --- |
| zcode | 是（2026-12-23，真实输出） | 祖先链 `collect → zsh → ZCode Helper ×2 → ZCode (/Applications/ZCode.app/…) → launchd`；环境变量名命中 ZCODE_*（25 个）；**同时命中 CLAUDE_*（3 个，兼容层）和 IDEA_VM_OPTIONS（环境污染）** |
| codex | 否，本机未安装 | 规则按公开资料写 ADR-0002，标未验证 |
| claude code | 否，本机未安装 | 同上 |
| idea | 否，需用户在 IDEA 内置终端跑 | 同上 |
| terminal (Terminal.app) | 否，需用户在 Terminal 跑 | 同上 |
| iterm | 否，本机未安装 iTerm2 | 同上（无 iTerm 环境可跳过） |

关键发现：**ZCode 会话的环境变量里有 `CLAUDE_*`（ZCode 兼容层设置）和 `IDEA_VM_OPTIONS`（登录环境继承）**。只看环境变量名会把 ZCode 误判成 Claude Code 或 IDEA。因此 `LAUNCHER_RULES` 按"每个启动者一条规则、祖先可执行文件路径优先于环境变量名"组织，ZCode 规则排在 Claude 之前。完整规则和验证状态见 ADR-0002。

G-01 的「在 ZCode、Codex、Claude Code 里各起一个服务，三种都能认出」：ZCode 已有真实 probe 数据，判定可核对；Codex 和 Claude Code 本机未安装，**标部分验证**，补验方式见下。

### 补验方式（拿到对应环境后跑，替换 launcher_probe.json 里的对应条目）

以下命令每个环境一条，复制即用（仓库根目录下）。先构建一次——spike 被 exclude 出工作区，必须进它的目录构建：

```bash
cd spikes/collect && cargo build --release && cd ../..
```

```bash
# 在 Terminal.app 里：
spikes/collect/target/release/collect probe
# 在 iTerm2 里：
spikes/collect/target/release/collect probe
# 在 IntelliJ IDEA 内置终端（View > Tool Windows > Terminal）里：
spikes/collect/target/release/collect probe
# 在装有 Codex CLI 的机器上（普通终端里跑）：
spikes/collect/target/release/collect probe
# 在装有 Claude Code 的机器上（普通终端里跑）：
spikes/collect/target/release/collect probe
```

把输出贴回来（或存进 `crates/psmate-core/tests/fixtures/launcher_probe.json` 对应条目）即可把 G-01 补成全量验证。

## G-02 托管子进程的生命周期（Task 13/14/16，2026-12-23）

按定稿第 9 节逐条，全部有自动化测试长期钉住（`cargo test -p psmate-daemon` / `-p psmate-cli`）：

| 要验证的事实 | 证据（测试名） |
| --- | --- |
| 杀掉 psmate（客户端断开 / 守护进程被 SIGKILL），子进程和它的子孙还在，日志继续 | `child_outlives_client_disconnect`（supervisor）、`daemon_crash_leaves_children_alive`（faults） |
| 停止后整棵树退出（含不理睬 SIGTERM 的） | `terminate_kills_whole_tree`、`terminate_escalates_to_kill_when_term_ignored`（5 秒宽限后升级 KILL，supervisor） |
| 退出码 0、1、137 都拿得到 | `exit_codes_0_1_137`（supervisor）；端到端 `run_forwards_output_and_exit_code`（exit 3，cli） |
| 守护进程重启后能重新认出托管服务（状态对、能停能重启、日志断了有说明） | `daemon_restart_reattaches_managed`（faults）；「已停止」行来自 state 的托管记录（Task 15 补的恢复来源，AC-10） |

结论：**通过**。期间修掉的两个关键缺陷都有回归测试：terminate 的 KILL 升级曾被退出感知的后台锁堵死（Task 14 复审发现）；自然退出的服务曾因活行立刻被删而永远不出现「已停止」行（Task 15 发现）。

## G-04 外部来源缺失（Task 3）

三种情况各跑一次 `time`，核对定稿的通过条件：一轮采集仍在 2 秒内、其它来源不受影响、来源状态可标注为"不可用"。

| 场景 | 一轮合计（串行口径）中位 / p95 | 一轮合计（并行口径）中位 / p95 | docker 来源表现 |
| --- | --- | --- | --- |
| PATH 里没有 docker（spawn 立即失败） | 813.3 / 861.1 ms | 584.9 / 618.7 ms | 0.3 ms 内报 spawn 失败 |
| Docker Desktop 未启动（daemon 拒连） | 858.1 / 1020.9 ms | 590.6 / 646.7 ms | 约 50–190 ms 内报 Cannot connect |
| 假 `docker` 脚本睡 10 秒（命令卡死） | 2336.2 / 2509.8 ms | **1509.3 / 1511.9 ms** | 1.5 秒超时，整组被杀，无残留进程 |

结论：**通过，但有两个前提**，已写进 ADR-0002 作为实现约束：

1. **外部命令必须并行执行。** 串行口径下"假 docker 卡死"场景一轮 2.34 秒，超出 2 秒约束；并行口径 1.51 秒达标。
2. **docker/brew 的超时要收紧到 1.5 秒**（计划 Task 11 原文写 docker 2 秒、brew 3 秒，按 G-04 的 2 秒硬约束修正），超时后杀掉自己 spawn 的整组子进程。
3. 实现细节：子进程要放独立进程组再杀（`process_group(0)` + kill 负 pid）。实测杀单个进程时，其 fork 出来的 `sleep` 孙进程会继承管道写端，EOF 不到、读线程卡满 10 秒——这是假 docker 场景第一次实测 10 秒的根因。
4. 三种场景里 sysinfo、lsof、netstat、lsof_fd 的耗时与正常情况一致，其它来源不受影响；失败时来源状态标注"不可用 + 原因"（daemon 侧 Task 11 的 `SourceStatus::Unavailable`）。

测试方法备注：假 docker 用临时脚本 `#!/bin/sh\nsleep 10` 放进 PATH 前置目录，测完即删，无残留进程（已核对）。

---

维护说明：每项结论随任务滚动更新，改了什么在对应小节注明日期。
