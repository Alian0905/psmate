# PSMate 项目约定

PSMate 是 macOS 菜单栏小工具：自动发现 AI、IDE、终端启动的本地开发服务，一眼看清谁在跑、占多少内存，一键停止、重启、看日志。人用界面，AI 用 `psmate` 命令，两边看到同一份状态。

人和 AI 都看这一份约定，没有别的单独规则。

## 目录结构

```text
.                                  仓库根目录
├─ AGENTS.md CLAUDE.md             项目约定（本文件）
├─ LICENSE README.md README.zh-CN.md CONTRIBUTING*.md SECURITY*.md CODE_OF_CONDUCT.md CHANGELOG.md
├─ Cargo.toml Cargo.lock rust-toolchain.toml rustfmt.toml deny.toml
├─ crates/
│  ├─ psmate-proto/                协议：数据类型、错误码、JSON 行编解码、Unix socket 客户端、拉起守护进程、目录
│  ├─ psmate-core/                 纯逻辑，不碰系统：进程表、识别归类、谁起的、孤儿、告警、格式化、状态文件
│  ├─ psmate-daemon/               守护进程：单实例、socket 服务、采集、组装快照、托管子进程、日志、控制操作
│  └─ psmate-cli/                  `psmate` 命令
├─ spikes/collect/                 探测实验，不进工作区，不发布
├─ scripts/                        check-repo.sh、性能测量脚本
├─ schemas/                        state.json 的 schema，由测试生成
├─ docs/                           adr/ 决策记录、qa/ 验证数据、perf/ 性能数据、开发文档
└─ design/prototype/               设计稿
```

## 常用命令

工作区骨架落地后生效；都在仓库根目录执行。

| 命令 | 用途 |
| --- | --- |
| `cargo build --workspace` | 构建全部 crate |
| `cargo test --workspace` | 跑全部测试 |
| `cargo clippy --workspace --all-targets -- -D warnings` | 静态检查，有警告即失败 |
| `cargo fmt --check` | 检查格式 |
| `bash scripts/check-repo.sh` | 核对仓库文件和内容规则 |

QA接任先读 [长期规则](docs/qa/controller.md) 和 [当前状态](docs/qa/status.md)；编排冲突以长期规则为准。

## 分支与提交

- QA修复从 `feat/qa-integration` 新开 `feat/…` 分支；其他任务按用户指定。
- 提交信息用 Conventional Commits 类型加中文描述，模块取 core、proto、daemon、cli、docs、ci，例如 `feat(core): 进程表、项目根目录和服务键`。
- QA授权、提交推送与验收合并按 [主控规则](docs/qa/controller.md)；新批次仍需用户批准。

## 架构边界

1. `crates/psmate-core` 是纯逻辑：不做系统调用，不碰进程、端口和文件系统；项目文件的读取通过接口注入，采集和进程操作都在 daemon。
2. `crates/psmate-proto` 只做协议和传输，不依赖其他自有 crate。
3. 界面和命令行不直接杀进程，只向守护进程发请求；停、启、重启都由 daemon 执行。

## 测试安全线

测试只用临时目录和带 `PSMATE_TEST_ID=psmate-test-` 标记的一次性进程，不碰真实的数据库和真实的服务，不按端口或程序名批量杀进程，每个测试结束时核对没有残留。仓库里不出现用户项目路径、密钥、真实日志。
