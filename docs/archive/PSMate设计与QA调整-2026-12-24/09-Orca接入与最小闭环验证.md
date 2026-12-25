> 历史资料，接任时不读；当前规则见docs/qa/controller.md，状态见docs/qa/status.md。

# Orca 接入与 B00 最小闭环验证

更新日期：2026-12-25；适用本机已核实的Orca 1.4.322。本文是接入和待授权执行方案，不是已完成记录。本轮没有创建Run、Task、worker或修改代码。

## 1. 当前起点和目标

用户昨天交给Codex的第一部分提示词已经完成阶段1，实际交付见[R0001报告](../../qa/协同验收运行/R0001/report.md)。不要重做阶段1、重建R0001或直接执行B01/B02。

本机只读核实：Orca正在运行，runtime ready/reachable；installed列表能识别codex、antigravity和zcode，Codex是默认agent。版本匹配的技能与命令帮助已读取；没有验证账号、模型、实际接单、回传、浏览器和原生权限。安装记录不等于集成通过。

分工固定：Orca管理派发与唤醒；Codex管理复杂QA设计、优先级、Review和验收；Antigravity执行所有正式测试；ZCode/GLM写全部业务、测试和必要脚本。B00先检验最小协作链，不把复杂的进程控制或协议迁移当作接线练习。

## 2. 你在 Orca 界面怎么开始

1. 打开已经安装的Orca，在侧栏选择本机PSMate仓库的当前文档工作区。若还没加入项目，通过界面选择现有仓库目录，不另clone或新建Git仓库。
2. 在该工作区新建一个Codex会话，确认工作目录是PSMate。建议使用Chat便于看到回传；已有终端模式也可以，不要求改全局显示偏好。沿用现有账号和模型，不另配API key。
3. 检查agents能看到Antigravity和ZCode；不要因为有这两个桌面应用就选错可执行文件，也不要从Desktop runtime强拼ZCode CLI路径。本机installed已有三者，无需先重装。
4. 查看该会话和worker将用的权限，采用与任务相符的受限设置；不以全局YOLO或自动批准所有worker请求为前提。首轮不启用自动提交、合并、checkpoint、工作区清理或启动项目setup。
5. 将[03的第一段主控提示词](03-Codex执行提示词.md)完整复制到这个Codex会话。它先读R0001、核对差异、给B00授权卡；首次不会修代码或启动worker。
6. 你确认B00和Orca派单后，由这个Codex会话创建Orca Run并派worker。你不用分别把完整聊天复制到Antigravity和ZCode，也不用自己维护终端句柄。

没有单独的“把默认agent设成Codex就能指挥所有人”的步骤。主控身份来自发起并持有Run的Codex会话；worker完成消息回到这个会话。不要在另一个无关会话假冒`--from`或尝试消费它的收件箱。

若无法在Orca会话读取当前未提交文档或R0001，先补本地文档同步，不从裸main读取旧方案继续跑。项目权限或账号需要用户确认时，主控集中说明原因，不代替点击授权。

## 3. 接入门槛

| 门槛 | 应取得的证据 | 未满足时 |
| --- | --- | --- |
| O-01 运行时 | 实际CLI路径、Orca版本、runtime可达、三个agent可识别 | 报具体错误，不自动安装或重启Orca |
| O-02 主控与工作区 | Codex当前工作区、HEAD、文档修订、R0001承接及Run绑定 | 不创建新产品运行号或借别人句柄 |
| O-03 worker接单 | Antigravity和ZCode各自真实角色、工作目录、可读文档、现有模型配置可用 | 不输出凭据；配置不明或不符合用户指定时询问，不偷偷换模型 |
| O-04 回传唤醒 | 真实Task/Dispatch、一份回执、一次worker_done、主控收到并继续 | 不用status冒充完成，不持续check或重复派单 |
| O-05 代码小闭环 | 同一测试下旧实现RED、新实现GREEN、两文件差异和Codex验收 | 产品/环境/编排分别记录，不伪造闭环通过 |
| O-06 浏览器 | 指定mock页面的实际操作、console和必要截图 | 后续单独验证，B00不能替代 |
| O-07 原生 | Orca Computer Use权限、PSMate真实面板/焦点及隔离目标 | 后续单独验证，未授权不启动或控制真实应用 |

O-01部分已由本轮只读核实，仍需在执行会话核对。O-03/O-04在明确派单授权后，用无产品副作用的只读小任务验证，不提前写代码。Orca可能在正常启动中需要工作区信任或hook许可，交用户确认，不编辑全局配置绕过。

## 4. B00：先修一个纯展示小问题

### 4.1 为什么选它

候选问题：跨项目同名服务的项目标签被提前省略。`src/lib/labels.ts`目前先判断服务名是否以项目名开头并直接返回空，再检查跨项目同名冲突。

这与文件注释中“别的项目有同名服务时都亮出来”的展示意图有冲突。此处作为待验证线索，尚未运行复现；用B00验收卡确认优先级，不把新小问题混进控制安全或身份迁移批次。

函数是纯展示逻辑，已有`src/__tests__/labels.spec.ts`和Vitest本地依赖线索；不需要启动PSMate、Vite、daemon、端口服务，也不操作系统进程。它不证明真实页面入口已接好，只用于低风险验证派单、测试、修复和验收是否能串起来。

### 4.2 具体授权卡

| 项目 | 内容 |
| --- | --- |
| 批次 | B00，先于B01/B02，单独授权 |
| 现状/假设 | 前缀省略分支早于跨项目同名冲突判断；导致一行缺少项目区分 |
| 产品验收约定 | 有跨项目同名冲突时，所有相关行显示各自项目；无冲突且名称已有项目前缀时仍可省略；无项目仍为空 |
| 允许产品/测试文件 | 仅`src/lib/labels.ts`与`src/__tests__/labels.spec.ts` |
| ZCode第一步 | 只在测试文件补回归和边界，不改实现 |
| ZCode第二步 | Codex核实RED后，只修labels.ts；不再改已锁定测试 |
| 影响面 | 项目标签展示，不改身份、控制、协议、持久化和页面结构 |
| 风险 | 本地Vitest/依赖可能不能运行；若需安装或改测试配置，则停止并报告，不扩大B00 |
| 禁止 | 不改依赖、锁、CI、配置和其他源码；不新增文件来绕过测试；不提交、推送、合并或发布 |
| 当前状态 | 待授权、未复现、未修复 |

如果Codex认为展示规则依据不足，先把它作为B00预期集中确认，不直接改代码；如果旧实现实际已通过，结束缺陷验证并报告，不故意制造一个bug。

### 4.3 最小用例

使用合成服务对象，不引用真实用户项目或路径。

| 编号 | 输入 | 预期 |
| --- | --- | --- |
| B00-L01 | 两个服务都叫alpha-api，分别属于alpha和beta | 第一行标签alpha，第二行标签beta |
| B00-L02 | 只有alpha项目的alpha-api，无跨项目冲突 | 标签可为空，保留前缀省略规则 |
| B00-L03 | 服务没有project | 标签为空 |
| B00-L04 | 服务名api，项目beta，无前缀重复 | 标签beta |
| B00-L05 | 原有labels测试 | 不回归 |

B00关联原AC-04的项目区分，但不把纯函数通过当作ID-01或其他完整验收用例通过；原50例仍按实际分层覆盖登记，不批量改成PASS。

### 4.4 按顺序派发，不自动越过关卡

| 业务卡 | worker | 唯一交付 | Codex放行条件 |
| --- | --- | --- | --- |
| B00-TESTS | ZCode | 仅测试文件修改，候选和差异 | 测试符合已确认预期，不提前修实现，不弱化原断言 |
| B00-RED | Antigravity | 旧实现加新测试的原始运行报告 | B00-L01目标断言确实失败；导入/配置错误只能算阻塞 |
| B00-FIX | ZCode | 仅labels.ts最小修改 | RED已核实；测试内容、依赖与配置完全不变 |
| B00-GREEN | Antigravity | 同一测试在新实现及原有labels用例上的报告 | 目标和关联用例通过，源码前后指纹一致，无skip或越界 |
| B00-ACCEPT | Codex主控 | 差异Review、证据验收和闭环报告 | 角色、版本、消息、RED/GREEN和权限均满足，明确未测范围 |

ZCode不承担正式RED/GREEN执行；Antigravity不写测试或修代码；Codex可以写spec、JSON和报告、做文件复制及Review，但不编辑项目代码或临时补一个测试驱动。

B00可串行复用一个Orca修复worktree：每阶段交付后冻结、Antigravity执行期间ZCode无写入任务，回执收齐再交还修改权。每个阶段另存原字节候选快照、文件清单和指纹，RED与GREEN为不同候选。正式并行QA仍使用独立冻结候选，不能拿一个持续变化的路径冒充永久不可变版本。

依赖优先复用已存在本地内容，缓存与报告放隔离目录，锁文件不得变更。不自动`pnpm install`；新worktree无法在允许范围内运行Vitest时，登记环境阻塞。最小目标命令是`pnpm exec vitest run src/__tests__/labels.spec.ts`，实际工作目录和可用报告参数先由Antigravity核对帮助后记录。不跑全workspace或无关useActions测试，不把不安全集成测试带进B00。

## 5. 主控实际怎样用 Orca 派单

以下是给Codex的逐步参考，不是现在要执行的整段脚本。示例`orca`必须替换为本会话技能解析的那个CLI；若ORCA_CLI_COMMAND存在则优先使用，选定后不换版本。本机当前解析为`/opt/homebrew/bin/orca`。尖括号里的ID必须来自真实回执，不能原样执行。

### 5.1 只读核对

```text
orca skills get orca-cli
orca skills get orchestration
orca status --json
orca agent installed --json
```

技能只加载一次；若版本变化再重新读取。帮助和installed不证明worker能生成回答。不要调用`orca open`抢焦点，也不需要运行旧的`orchestration run`或`coordinator-start`。

### 5.2 用户批准后，主控创建自己的 Run

```text
orca orchestration run-create --environment local --objective 'PSMate R0001 B00 小闭环验证' --json
```

记录真实run_id到R0001/orca/mapping.json；业务运行号R0001保持不变。Run不是自动调度器，仍由Codex选择何时派下一任务。不得reset其他Run或消费其他主控收件箱。

### 5.3 写 spec，再创建任务和 worker

主控先用文件工具写自包含spec：实际任务卡、相关设计、允许文件、共享资料定位、候选、验证命令和预期、回执路径、代码/派单授权、worker回传规则，最后一行写`Placement: this machine (local), the user named it.`。长提示词不要拼进shell，也不用heredoc。

先按相同方式完成只读接单探针，以下以B00-TESTS为例：

```text
orca orchestration task-create --environment local --run '<ORCA_RUN_ID>' --task-title 'B00 仅编写标签回归测试' --spec-file 'docs/qa/协同验收运行/R0001/orca/specs/B00-TESTS.md' --json
orca orchestration worker-start --environment local --run '<ORCA_RUN_ID>' --task '<ORCA_TASK_ID>' --worktree new-child --base-branch main --name 'feat/qa-orca-b00' --setup skip --agent zcode --json
```

以实际回执核对工作区地址、分支是否为feat/…、基线、worker模式、真实Task/Dispatch和prompt交付。名称不保证分支已满足约定，不符就停止写入并按当前帮助处理。首次skip项目setup，避免引入未授权安装或启动服务。

新worktree不会自动包含未提交docs和R0001。spec提供只读共享资料定位；主控把已批准文档按原字节同步并核对哈希，作为上下文覆盖层，不带入用户其他修改或历史删除。产品/测试允许变更仍仅两文件。worker在上下文和候选未齐全前只报告阻塞，不能按旧main文档推断。

主控保留actual workspace selector。测试任务创建后，在已经冻结的同一工作区启动Antigravity：

```text
orca orchestration task-create --environment local --run '<ORCA_RUN_ID>' --task-title 'B00 旧实现RED验证' --spec-file 'docs/qa/协同验收运行/R0001/orca/specs/B00-RED.md' --json
orca orchestration worker-start --environment local --run '<ORCA_RUN_ID>' --task '<ORCA_TASK_ID>' --worktree '<实际工作区selector>' --agent antigravity --json
```

existing/current工作区不加name、base-branch或setup这些创建参数。只用已核实的agent ID，不额外传model/effort，沿用ZCode当前GLM和Antigravity现有配置。

### 5.4 派发后等待回传

派单后结束主控当前轮，Orca负责唤醒。完整消息直接处理；若唤醒明确给出check命令，才执行该命令。不跑watch脚本、while check或定时轮询，不向worker终端打字。

worker交付实际回执后，从自己被派发的会话发送：

```text
orca orchestration send --type worker_done --subject 'B00 任务执行完成' --body-file '<本任务摘要文件>' --task-id '<真实TASK_ID>' --dispatch-id '<真实DISPATCH_ID>' --outcome succeeded --report-path '<实际回执路径>' --json
```

不要伪造--from或从主控代发worker_done。RED成功找出bug并交报告时，执行outcome是succeeded，产品结果是FAIL；这是正常流程。工具或账号阻塞导致任务无法完成时outcome为failed，并写清阻塞。

普通status不唤醒，不可用来通知完成。worker问题用ask，主控用reply回答；需要用户拍板时主控集中询问，不能绕过授权。

### 5.5 看完证据后，复用自己的 worker

RED通过主控核验后，再给自己已完成的ZCode worker发送下一张卡；不要只是因为Task completed就让DAG自动触发。

```text
orca orchestration send --to 'dispatch:<ZCODE_TESTS_DISPATCH_ID>' --type handoff --subject 'B00-FIX 仅修项目标签显示' --body-file 'docs/qa/协同验收运行/R0001/orca/specs/B00-FIX.md' --json
```

对自己的已完成worker发后续任务可恢复会话或形成新的Task/Dispatch；以回执为准更新映射，不能继续拿旧ID报告新任务。随后冻结新候选，按相同方式给Antigravity发B00-GREEN。会话不能复用时，先核实旧worker已经结束及CLI恢复指引，不重复启动两个写入者。

worker无论Chat还是终端，均用worker-read读取、send通信。启动失败、结果未知、回执丢失时仅按错误中的recovery执行，不自创新ID、跨主机重试或使用terminal send兜底。不清理或强制关闭用户工作区。

## 6. B00 的通过标准

必须同时具备：

- Orca内Codex是实际Run持有者，两个指定worker实际接单并按真实Task/Dispatch回传；主控能收到结果并继续下一步。
- ZCode先只写测试，Antigravity复现目标断言失败；然后ZCode只修实现，Antigravity用完全相同测试验证通过。
- 同一运行环境、依赖、测试内容和锁文件；候选有指纹，测试前后源码一致；无安装、跳过、放宽断言或其他文件改动。
- Codex审查两文件差异、原始报告和角色边界，给出B00产品与编排两个独立结论。
- 没有启动Vite、PSMate、daemon或控制真实服务；没有提交、推送、合并、发布、自动checkpoint或工作区删除。

只拿到一份agent“完成了”的摘要不算通过。若只有接单回传正常但依赖阻塞，结论应为“O-03/O-04通过，B00未完成”，不能宣称小bug修好。B00通过仍不代表浏览器、原生、进程控制、打包、性能或50例通过。

## 7. 一次集中授权的参考回复

在Orca主控已经展示具体B00卡，且内容仍符合本文件时，用户可回复：

```text
只批准B00及其Orca派单验证：在本机从main新建feat分支的隔离工作区，仅允许ZCode修改src/lib/labels.ts和src/__tests__/labels.spec.ts；Antigravity执行指定纯展示测试，Codex主控Review和验收。允许只读接单探针和必要文档/回执，不安装或升级依赖，不改配置/锁，不启动PSMate/Vite/daemon，不操作真实服务，不提交推送合并或发布。B01/B02仍不批准。按测试先行、RED、最小修复、同测试GREEN的顺序继续，同范围子步骤不重复确认。
```

这段是将来的授权示例，本文件存在不等于用户已经发出授权。如果任务实际需要额外文件、依赖或权限，主控先汇总新增影响再问。

## 8. 后续安排

B00通过后，Codex只汇报证据并给B01/B02新版建议：原T0001的测试/脚本代码改由ZCode，执行改由Antigravity；原T0005从页面角色扩为按任务kind分配的测试worker。旧卡保留，新卡关联父任务及批准依据，不直接改false为true。

浏览器接入、原生权限、控制安全门和正式50例分别安排；不因接入成功放宽原QA。无需先搭第三方pipeline或自建常驻调度脚本；先用已安装Orca的受监督任务闭环。

2026-12-25：根据用户截图和R0001实物，建立Orca主控接入步骤、版本匹配命令、B00两文件方案和验收关卡。本次仅文档与只读能力核对，未执行接入或修复。
