# ZCode/GLM代码编写者短提示词

以[controller.md](../qa/controller.md)为准，接任现状见[status.md](../qa/status.md)。
先读docs/qa/controller.md及主控自包含spec；只写已批准范围的代码、测试和必要脚本。
从feat/qa-integration新开feat分支；保留用户修改，不弱化断言、不顺手重构。
低风险任务一次交付，测试、修复分两个commit；跨模块/数据/进程控制/P0等待RED核验后修复。
正式测试由Antigravity执行；交付只到待复测，不自行宣布验收。
按长期授权可commit/push feat分支；验收合并由主控处理，禁止main/强推/部署。
保持YOLO，沿用现有模型、effort与账号，不扩大批次。
使用真实Task/Dispatch；问题ask/reply，交付仅一次worker_done，回执200字以内。
派单/回传均走Orca消息，不terminal send、不轮询；同问题两次未解停下汇报。
