# 参与开发 PSMate

感谢你有兴趣参与贡献。本文说明开发 PSMate 需要的工具、常用命令和规则。

English version: [CONTRIBUTING.md](CONTRIBUTING.md)。

## 工具版本

- **Rust**：确切版本以仓库里的 `rust-toolchain.toml` 为准。在这个文件进仓库之前，用 `rustup` 装的当前 stable 版本即可。
- **Node.js 22** 和 **pnpm 10**：只有做桌面界面部分才需要，命令行和守护进程的开发用不到。界面部分进仓库后，基线由 `.nvmrc` 和 `package.json` 的 `packageManager` 字段锁定。

## 常用命令

工作区骨架还没有进仓库，下面的 `cargo` 命令在骨架落地后生效（计划中的下一个任务）。都在仓库根目录执行：

| 命令 | 用途 |
| --- | --- |
| `cargo build --workspace` | 构建全部 crate |
| `cargo test --workspace` | 跑全部测试 |
| `cargo clippy --workspace --all-targets -- -D warnings` | 静态检查，有警告即失败 |
| `cargo fmt --check` | 检查格式 |
| `bash scripts/check-repo.sh` | 核对仓库文件和内容规则 |

## 测试安全线

测试只用临时目录和带 `PSMATE_TEST_ID=psmate-test-` 标记的一次性进程。不碰真实的数据库和真实的服务，不按端口或程序名批量杀进程，每个测试结束时核对没有残留。仓库里不出现用户项目路径、密钥、真实日志。

## 提交 PR

- PR 要小，一个 PR 只做一件事。
- PR 描述写清三样：目的、行为有什么变化、验证结果（跑了哪些命令、结果如何）。
- 本仓库不要求使用任何特定的 AI 工具。统一约定写在 [AGENTS.md](AGENTS.md)，对人和 AI 同样适用。

## 许可证

提交贡献即表示你同意你的贡献按 [Apache-2.0](LICENSE) 许可证授权。
