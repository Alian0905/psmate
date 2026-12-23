# PSMate 性能测量方法

对应定稿第 9 节的预算和测量要求。预算是待验证的目标，不是宣传数字；每次测量的原始结果落在本目录（CSV 是脚本原始输出，`<日期>-<版本>.md` 是当次的结论）。

## 固定条件

- 同一台机器、同一系统版本；结果文件抬头逐项记录：机器型号、系统版本、应用版本（发布构建）、服务数量、采样间隔。
- **发布构建**（`cargo build --release -p psmate-cli -p psmate-daemon`），不测 debug。
- 预热后观察（脚本先起负载等 3 秒再采样），每场景至少 10 分钟、重复 3 次（`measure.sh` 默认值；冒烟可以用 `--minutes/--repeat` 缩短，缩短的数字只作开发参考不作结论）。

## 口径

- **分开测**：守护进程（本目录当前所有数字）、被管服务（单独一行，不计入后台预算）。桌面壳（应用主进程 + WebView）是计划③ Task 1 之后再补的另一半。
- **RSS**：`ps -o rss` 的值，含共享页，是近似口径；报告里写明。
- **CPU**：`ps -o pcpu`，macOS 的衰减平均、**单核口径**（100% = 一个逻辑核跑满）。多进程的主机口径在应用壳落地后单独记。
- **采样间隔**：5 秒一点。

## 场景（五个必测负载）

| 场景 | 对应定稿 | 当前实现的对应物 |
| --- | --- | --- |
| idle_watch（空闲且界面连着） | 窗口可见 | 一个 `psmate logs -f` 长连接（守护进程 2 秒采样档） |
| idle_alone（空闲无人看） | 界面隐藏无订阅者 | 无任何客户端（10 秒采样档） |
| many（30 个服务） | 30 个服务 | `psmate run` 起的 30 个 `python3 -m http.server` |
| flood（日志洪水） | 日志洪水 | 一个托管 `sh` 持续往 stdout 写行 |
| reconnect（断开重连） | 断流重连 | 每 2 秒建断一条 `logs -f` 连接 |

「窗口可见/隐藏」在只有守护进程的阶段，以「有没有客户端连接」对应（连接数决定采样间隔）。

## 预算（daemon 侧这一半）

- 守护进程 RSS ≤ 40 MiB（定稿第 7 节；应用壳落地后：主进程 + WebView 合计 ≤ 120 MiB 另测）。
- 空闲 CPU 平均低于单核 1%。

## 运行

```bash
cargo build --release -p psmate-cli -p psmate-daemon
scripts/perf/measure.sh                      # 全部场景，默认 10 服务 × 10 分钟 × 3 遍
scripts/perf/measure.sh --services 3 --minutes 1 --repeat 1 --scenario idle_alone   # 冒烟
```

结果追加进 `results-<日期>.csv`；当次结论写成 `<日期>-<版本>.md`，超预算的调整和复测记录在里面。
