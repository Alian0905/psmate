# R0001 Orca 接管追加记录

记录日期：2026-12-25。本文件是追加说明，不修改或代替2026-12-24的manifest、report、cases、issues、T0001～T0005和phase1证据。

## 1. 已完成与未完成

用户提供的两张截图与本目录实际报告一致：阶段1完成，分支为feat/docs-design-qa-20261224，HEAD/main为4e2695f，尚未冻结候选。已有16条分类登记、50条未执行用例、5张未授权任务草案，0个已复现产品缺陷。历史19项文档自检不是产品测试。

B01、B02与第三方接线探针当时仍待确认；截图中的建议不构成批准。没有因此执行代码修改、安装、真实服务操作或发布。

## 2. 本次用户确认的方向

Orca编排；Codex负责QA设计、Review、验收和节奏；Antigravity执行全部正式测试；ZCode/GLM写全部业务、测试和必要脚本。用户要求先更新docs，代码先不动，后续优先验证一个小bug闭环。

当前只授权文档及只读核对，没有创建Orca Run/Task/worker或修改设置。B00是待单独确认的具体小任务，不等于B01/B02获批。

## 3. 当前能力与建议小闭环

2026-12-25只读核实，本机Orca 1.4.322运行且runtime ready/reachable；installed可识别codex、antigravity、zcode。已读取对应技能和命令帮助。登录、模型、实际接单、回传、浏览器及原生权限未验证。

建议B00只涉及`src/lib/labels.ts`与`src/__tests__/labels.spec.ts`：跨项目同名冲突时项目标签应优先显示，当前前缀省略可能提前返回。尚未运行复现，预期须随B00授权卡确认。由ZCode先写测试，Antigravity测旧实现RED，Codex核实，再由ZCode修实现、Antigravity同测试GREEN、Codex验收。无需端口、daemon或真实控制。

完整步骤、边界和将来授权示例见[Orca接入与B00](../../../PSMate设计与QA调整-2026-12-24/09-Orca接入与最小闭环验证.md)。主控启动提示词见[03](../../../PSMate设计与QA调整-2026-12-24/03-Codex执行提示词.md)。

## 4. 旧草案如何承接

| 原任务 | 原状态 | 新安排 |
| --- | --- | --- |
| T0001 | Codex测试基础设施，DRAFT/未授权 | 如批准B01，另建新卡：ZCode写测试/配置/脚本，Antigravity执行，Codex审核 |
| T0002 | ZCode控制安全，DRAFT/未授权 | 保留问题和文件背景；B00不执行它 |
| T0003 | ZCode身份/协议/schema，DRAFT/未授权 | B00不执行；另行确认必要连带范围 |
| T0004 | 独立Review草案，未派发 | B00先由Codex主控Review，确需时再派独立审查 |
| T0005 | Antigravity页面草案，未派发 | 新任务按测试kind分配，Antigravity不再仅限页面 |

旧卡不改授权字段、不伪造Orca ID、不写成已完成。产品问题沿用I0001～I0016编号和状态；B00若复现新问题，用未占用编号关联原证据，不把原16条重复登记。

## 5. 历史快照与当前修订

旧manifest的authority哈希对应phase1/baseline/design快照。当前QA文档、提示词和用例执行者已经修订，不应回填旧哈希或拿旧哈希校验当前文档。源码基线是否变化单独核对。

用户批准接入后才在本目录orca子目录创建current、mapping、修订用例/台账、spec及回执。业务运行号仍为R0001，Orca run_id来自运行时，两者映射。Orca管理执行状态；Codex管理产品验收，不以Task完成代替用例通过。

本次原始R0001的26个文件保留。追加说明不代表Orca已接通或B00已执行；新验证结果以将来的真实回执为准。
