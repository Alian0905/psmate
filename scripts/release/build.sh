#!/bin/bash
# PSMate 发布构建：release 二进制 + Tauri 打包 + SHA256。
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"
cargo build --release -p psmate-cli -p psmate-daemon --target aarch64-apple-darwin
mkdir -p src-tauri/binaries
cp target/aarch64-apple-darwin/release/psmate src-tauri/binaries/psmate-aarch64-apple-darwin
cp target/aarch64-apple-darwin/release/psmate-daemon src-tauri/binaries/psmate-daemon-aarch64-apple-darwin
pnpm build
pnpm tauri build --target aarch64-apple-darwin 2>&1 | tail -5
DMG_DIR=target/aarch64-apple-darwin/release/bundle/dmg
if [[ -d $DMG_DIR ]]; then cd "$DMG_DIR" && shasum -a 256 *.dmg *.app.tar.gz > SHA256SUMS; fi
echo "产物在 target/aarch64-apple-darwin/release/bundle/"
