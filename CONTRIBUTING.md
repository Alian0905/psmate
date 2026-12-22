# Contributing to PSMate

Thanks for your interest in contributing. This document describes the tools,
commands, and rules you need to work on PSMate.

简体中文版见 [CONTRIBUTING.zh-CN.md](CONTRIBUTING.zh-CN.md)。

## Toolchain

- **Rust**: the exact version is pinned in `rust-toolchain.toml`. Until that
  file lands in the repository, any current stable toolchain installed via
  `rustup` works.
- **Node.js 22** and **pnpm 10**: only needed for the desktop UI part of the
  project. Not required for command-line and daemon work. Once the frontend
  lands, the baseline will be pinned by `.nvmrc` and the `packageManager`
  field in `package.json`.

## Common commands

The workspace skeleton is not in the repository yet; the `cargo` commands
below take effect once it lands (planned as the next task). Run them from the
repository root:

| Command | Purpose |
| --- | --- |
| `cargo build --workspace` | Build all crates |
| `cargo test --workspace` | Run all tests |
| `cargo clippy --workspace --all-targets -- -D warnings` | Lint; any warning fails the build |
| `cargo fmt --check` | Check formatting |
| `bash scripts/check-repo.sh` | Verify repository files and content rules |

## Test safety rules

Tests must only use temporary directories and one-shot processes marked with
`PSMATE_TEST_ID=psmate-test-`. Never touch real databases or real services,
never bulk-kill by port or by program name, and verify at the end of each test
that nothing was left behind. User project paths, secrets, and real logs never
appear in the repository.

## Pull requests

- Keep PRs small. One change per PR.
- The PR description must state: the purpose, what behavior changes, and the
  verification results (commands you ran and their outcome).
- The repository does not require any specific AI tool. The shared conventions
  live in [AGENTS.md](AGENTS.md) and apply to both human and AI contributors.

## License

By contributing, you agree that your contributions are licensed under the
[Apache-2.0 License](LICENSE).
