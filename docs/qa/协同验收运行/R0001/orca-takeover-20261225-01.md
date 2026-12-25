# R0001 Orca 首次主控接管核对

记录日期：2026-12-25；记录时间：2026-12-25T07:08:32.110142+00:00。本文件只追加接管事实与待授权方案，不是运行报告或实施批准。原 [阶段1报告](report.md)、manifest、cases、issues、T0001～T0005、phase1证据及既有接管记录均不覆盖。

## 1. 接管结论

已承接阶段1，B00/B01/B02仍待授权。业务运行号保持R0001，候选为null。16条分类登记、0个已复现产品缺陷；50条产品用例全部未执行，执行/通过/失败/阻塞执行/跳过/范围外计数均为0。历史文档自检不计为产品通过。

本轮用户明确授权首次只读接管与必要接管文档；未授权Orca派单或B00实施。截图里的“建议批准”、09的参考回复、旧任务描述都不是批准依据。

完整阅读07、R0001报告、manifest、issues、T0001～T0005，再阅读当前设计01、QA计划02、流程06、接入09及既有接管说明；按B00查阅08的ID-01项目区分条目。未通读旧开发计划、历史日志、其他角色提示词或全量原始阶段1证据。

## 2. 仓库与历史基线

| 核对项 | 实际 |
| --- | --- |
| 当前分支 | `feat/docs-design-qa-20261224` |
| HEAD、本地main | `4e2695ff219a9cde85515b34bb3ac334ab963d84` |
| 继承差异 | 8份tracked文档修改、2处旧QA删除；当前设计目录与R0001为untracked文档 |
| 非docs基线 | 旧清单175个文件逐个匹配，源码/测试/配置/锁/工作流均无变化 |
| 源码总指纹 | `618c36a08efa2454cc3371ccd9c2e419f699e4e48fd239ca91d8af8dd6233f2a`，与旧manifest一致 |
| 锁文件 | Cargo.lock、pnpm-lock.yaml、spikes/collect/Cargo.lock全部与旧manifest一致 |
| 历史authority | 对照phase1/baseline/design核验5份，全部匹配旧manifest；不以当前修订文件反填旧哈希 |
| 旧运行记录 | 26份文件登记本轮接管前哈希；旧接管说明另保留 |
| 原有删除 | docs/qa/gates.md、docs/qa/native-smoke.md仍不存在，不恢复、不纳入未来修复补丁 |

原始只读CLI结果、当前文档哈希、B00文件哈希、旧26文件哈希及本轮核对证据见[接管核对数据](orca-takeover-20261225-01.json)。它是本次观察记录，不冒充2026-12-24未提供的历史总校验值。

## 3. Orca接入与缺口

使用orca-cli和orchestration技能。本会话ORCA_CLI_COMMAND明确为 `/Applications/Orca.app/Contents/Resources/bin/orca`，固定使用该可执行文件；不沿用旧交接的Homebrew路径。两份版本匹配运行指南各加载一次，输出截断只补读orchestration缺失尾段。

| 门槛 | 本次状态 |
| --- | --- |
| O-01 | Orca 1.4.322，app running，runtime ready/reachable，连接connected；codex、antigravity、zcode均可识别 |
| O-02 | 当前PSMate目录、HEAD、文档和R0001已核对；caller.live=true，实际会话ID来自CLI；尚未创建或绑定Run |
| O-03/O-04 | 登录、ZCode当前GLM配置可用性、两种worker身份/目录/权限、实际接单及一次回传唤醒均未实测 |
| O-05 | B00未执行，无RED/GREEN证据 |
| O-06/O-07 | 浏览器与原生未验证，不属于B00结论范围 |

实际caller为 `orca_session_id:10e6009a-d385-4f52-b81e-a846aaecaae9`。这证明CLI识别本会话，不代表它已持有Run。Codex为默认agent也不代表主控绑定完成。installed还列有其他agent，本轮不使用。

Orca run_id、task_id、dispatch_id均未创建，映射为空；未读取他人收件箱或伪造句柄。未改Orca设置、模型、effort、账号、权限或YOLO；未安装/升级、创建worker、启动项目setup或操作真实服务。

## 4. B00具体授权卡（待确认）

| 项目 | 方案 |
| --- | --- |
| 现状 | labels.ts先按项目前缀返回空，随后才检查跨项目同名；静态顺序与“冲突时都显示项目”的意图不一致，尚未运行复现 |
| 产品预期 | 同名alpha-api分属alpha/beta时，两行分别显示alpha/beta；无跨项目冲突且名称已有项目前缀时仍可省略；无project为空；普通api/beta显示beta |
| 允许写入 | 仅 `src/lib/labels.ts`、`src/__tests__/labels.spec.ts` |
| 代码角色 | ZCode/GLM先只补labels.spec.ts回归与边界；RED经主控核实后，只最小修labels.ts |
| 测试角色 | Antigravity执行正式RED和GREEN；目标命令 `pnpm exec vitest run src/__tests__/labels.spec.ts`；报告参数按当前帮助核对 |
| 主控职责 | 写文档/JSON/spec、必要文件复制、冻结候选、读原始报告、Review差异及验收；不写代码或执行正式测试 |
| 影响面 | 纯项目标签展示；B00-L01～L05：冲突、无冲突前缀、无project、普通名称、原有labels回归 |
| 风险与停止 | 现有Vitest/依赖可能不可用；导入或配置失败记环境阻塞，不作为RED。需安装、配置或额外文件时停下汇报；同一问题两次未解暂停 |
| 禁止范围 | 不改依赖、锁、CI、配置、协议、进程控制、页面结构或其他文件；不安装/升级，不启动PSMate/Vite/daemon，不控制真实服务，不提交/推送/合并/发布/checkpoint或清理worktree |

批准需同时确认上面的产品预期和两文件范围。旧实现如已通过目标断言，结束缺陷验证，不派修复、不制造失败。原测试断言保留，RED后锁定整个测试文件；GREEN须同一测试、依赖、配置和锁文件。

## 5. 获批后的人工关卡与承接

只有用户明确批准B00及Orca派单后，才按06在R0001/orca追加当前执行修订、权限依据、parent_manifest和实际映射；原26文件、旧卡授权false均保留。业务号仍为R0001，不新建第二个R0001。

1. 本Codex会话以显式 `--environment local` 创建并持有Run，保存真实run_id。
2. 通过worker-start从main创建独立修复工作区，核对实际分支为feat/…，首次setup skip。初始worker只能做无副作用探针，不能抢先写测试。未提交设计资料与允许源码基线由主控显式传递并核对哈希，不能假定worktree自带。
3. 为ZCode和Antigravity各派自包含探针spec，核对身份、目录、权限和各一次worker_done；模型沿用现有配置，不擅自切换。未通过则报告编排阻塞。
4. ZCode只写测试，主控核对差异并冻结“旧产品+新测试”；Antigravity执行RED。只有B00-L01目标断言失败才放行修复；配置/导入失败不放行。
5. 主控核验RED后，ZCode只修labels.ts；测试锁定。冻结修复候选，Antigravity执行相同测试和关联labels回归GREEN。
6. 主控核对两文件差异、源码/测试/锁身份、测试前后指纹和原始报告，分别给编排与B00产品结论。通过也只覆盖文档和单元闭环，不声称页面、原生、ID-01或50例通过。
7. B00通过后，只提出B01/B02新角色和授权建议，不执行。旧T0001写测试/脚本改由ZCode、正式执行改由Antigravity；旧T0005不再限定页面；另建新卡关联旧编号。

每个spec明确实际共享目录、条款、授权、允许文件、候选、命令/预期、回执路径和Placement本机。各本机Run/Task/worker创建命令显式local；真实taskId/dispatchId只取运行时回执。

派单后主控结束当前轮等Orca唤醒；完整消息直接处理，仅唤醒要求时执行指定check。worker-read读输出，send/ask/reply沟通，不向agent terminal send。未知/失败按CLI recovery，不换ID重派；不以Task completed或--deps自动越过关卡。worker只写自身回执/证据并从派发上下文一次worker_done；主控独写正式台账。

## 6. 集中待确认

1. 是否批准B00产品预期和两文件范围，由ZCode写代码、Antigravity执行纯展示单测、Codex Review验收？建议批准。
2. 是否同时批准上述本机Orca Run/Task/worker派单、从main新建feat/…隔离工作区、只读接单探针及必要资料复制/候选冻结？建议一并批准；B01/B02继续暂停。

如仅批准第1项，尚不创建Orca派单对象；如只批准B00及其派单，不扩到B01/B02。登录、工作区信任或系统权限菜单需要用户时另集中说明，不代答。

确认依据来自用户本轮“获得B00与Orca派单的明确授权后”以及AGENTS.md“动代码前……等我确认再实施”，不是技能额外增加的审批。

本轮无产品测试、构建、页面、原生、性能或进程控制执行；仅追加本Markdown与JSON接管证据。

## 7. 本轮文档核验结果

225个接管前文件逐个核对，变化0；其中原R0001的26文件变化0。新增仅本接管Markdown和JSON两文件，本地文档链接无失效。50例仍未执行，16条登记、0个已复现缺陷、5张DRAFT未授权卡、候选null均未改变。以上是文件与文档核验，不是正式产品测试；未调用产品构建或测试命令。

