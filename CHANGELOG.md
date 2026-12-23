# Changelog

## [Unreleased]

### Added
- 自动发现 Java、Node、Python、Docker、Homebrew/launchd 服务
- 按启动时间平铺列表，带端口、项目名、启动者、内存
- 停止、启动、重启（托管服务）；多选批量操作
- 日志查看（托管 / 文件 / docker logs 三种来源）
- 分类自动识别（前端/后端/常驻/其他），可手动改
- 手动分组（只做筛选标签）
- 孤儿进程检测和一键回收
- 行上告警：同键多实例、孤儿、退出码、端口被占
- 菜单栏常驻项 + 弹窗
- `psmate` 命令行（run/ls/stop/start/restart/logs/cleanup/daemon）
- AI 接入（`psmate run` 包一层）
- 系统通知（发现新服务时）
