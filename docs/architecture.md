# PSMate 架构

```text
PSMate.app（Tauri 壳 + Vue 界面）──┐
psmate 命令行 ────────────────────┼──▶ psmate-daemon ──▶ 采样进程、端口、Docker、brew
                                  │               └─▶ 托管子进程、日志、state.json
                            Unix socket，JSON 行协议 v1
```

- `psmate-daemon`：常驻进程。按周期采样（有界面 2 秒/无界面 10 秒），组装快照，管托管的子进程和日志，保存设置。无客户端无托管 60 秒后自己退出。
- `psmate`：命令行。`run/ls/stop/start/restart/logs/cleanup/daemon`。连不上守护进程时自动拉起。
- `PSMate.app`：Tauri 2 壳 + Vue 3 界面。托盘常驻、弹窗、主窗口。启动时确保守护进程在跑。

## 协议

JSON 行协议 v1，Unix socket。请求带 id，守护进程按 id 回应答。事件（快照、日志、输出）无 id 推送。详见 `crates/psmate-proto/src/wire.rs` 和 wire.rs 快照测试。

## 数据

- `~/Library/Application Support/PSMate/state.json`：设置、分组、改名/分类/忽略、托管记录。带版本号，不认就只读。
- `~/Library/Logs/PSMate/`：托管服务日志（5 MiB 轮转留 1）+ daemon 自身诊断。
