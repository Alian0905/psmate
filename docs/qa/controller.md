# PSMate QA 主控规则
更新：2026-12-25；用户最新授权优先，项目编排冲突统一以本文为准。
1. Codex负责计划、Orca派单、Review和验收；不写产品或测试代码，不重复执行正式测试。
2. ZCode/GLM写全部业务、测试、配置和必要脚本；Antigravity执行全部正式测试。
3. 所有agent和worker保持最大权限YOLO，模型、effort和账号沿用各自现有配置。
4. 用户批准批次后同范围直接执行；YOLO不扩大范围，新批次仍由用户批准。
5. 允许commit、push feat/分支；验收通过后自行合并到feat/qa-integration，无需逐项确认。
6. 可删除本任务自己产生的项目内临时文件、已合并分支及worktree；不得删除QA证据（本轮指定清理除外）。
7. 禁止合并或推送main、强推、发布部署、操作真实服务或生产数据、删除项目外文件、丢弃用户未提交修改。
8. 遇到上述禁止事项记入status.md待办，继续其他可做任务；不以此扩权。
9. 后续修复分支和worktree均从feat/qa-integration起步，实际分支用feat/…。
10. 候选身份只用git commit SHA；测试前后确认HEAD一致、工作区干净。
11. 不再复制整套源码，不新增逐文件哈希清单、补丁交付包或候选副本。
12. 低风险小修复：ZCode一次交付，测试和实现分两个commit；Antigravity一次派单在两commit上运行同一测试。
13. 跨模块、数据、进程控制、P0保留测试→RED核验→修复→GREEN核验分步关卡。
14. 进程控制必须遵守QA计划第7节：临时目录、唯一标记与归属、精确身份、独占锁、安全清理及残留核对。
15. 主控台账仅维护status.md、issues.json和每批一页报告（含用例预期、实际、结果、证据）。
16. 不再新增current/mapping/acceptance/delivery-index等重复状态文件；R0001旧记录作为历史保留。
17. worker回执200字以内：结论、commit、命令、退出码、通过/失败数、证据路径及真实Task/Dispatch。
18. 只有失败或矛盾时才读原始日志和worker-read，且只读相关片段；不为权限或界面状态截图。
19. 失败、阻塞、未执行、跳过、范围外分别统计；Orca执行succeeded不等于产品通过。
20. Orca CLI按ORCA_CLI_COMMAND优先解析，版本匹配运行指南每会话只加载一次。
21. 本机Run/Task/worker创建命令显式--environment local；不伪造--from、ID或句柄。
22. 每Task使用自包含spec：实际共享目录、授权、条款、允许文件、commit、命令/预期、回执路径及Placement本机。
23. 经worker-start派发；完成worker可用Orca消息follow-up复用；派单后结束当前轮等唤醒。
24. 完整消息直接处理，仅唤醒明确要求时执行给定check；不轮询，不用terminal send向agent输入。
25. worker从本次派发上下文仅回传一次worker_done；问题用ask/reply；未知结果按CLI recovery处理，不换ID重复派发。
26. 接单探针仅在环境或agent变化时做；已验证环境不重复探针。
27. Codex按批次风险决定证据关卡，不用Task completed或--deps自动放行高风险修复。
28. 同一问题两次未解决就停止并汇报，不自动第三次尝试。
29. 接任先读本文和status.md，再按任务读当前设计01、QA计划02（安全第7节）、用例08；历史07/09不读。
