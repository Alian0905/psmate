#!/usr/bin/env bash
# 核对仓库的开源社区文件是否齐全、文档里有没有残留占位符。
# 用途：Task 1 产出，后续任务和 CI 都用它核对社区文件。
# 用法：bash scripts/check-repo.sh（在仓库任意目录下都可以）
set -u

cd "$(dirname "$0")/.."

problems=0

# ---- 第一件事：任务书 Task 1 列出的全部文件，缺一个就失败 ----
echo "== 检查文件齐全 =="
required=(
  LICENSE
  README.md
  README.zh-CN.md
  CONTRIBUTING.md
  CONTRIBUTING.zh-CN.md
  SECURITY.md
  SECURITY.zh-CN.md
  CODE_OF_CONDUCT.md
  CHANGELOG.md
  AGENTS.md
  CLAUDE.md
  .gitignore
  .editorconfig
  .github/ISSUE_TEMPLATE/bug_report.yml
  .github/ISSUE_TEMPLATE/feature_request.yml
  .github/ISSUE_TEMPLATE/config.yml
  .github/PULL_REQUEST_TEMPLATE.md
  .github/dependabot.yml
  scripts/check-repo.sh
)
for f in "${required[@]}"; do
  if [ ! -f "$f" ]; then
    echo "缺失: $f"
    problems=1
  fi
done
if [ ! -d design/prototype ]; then
  echo "缺失: design/prototype/"
  problems=1
fi

# ---- 第二件事：文档里出现占位符就失败，打印文件和行号 ----
echo "== 检查文档占位符 =="
# 占位符关键字；四个关键字都用拼接写法，避免脚本文件里出现字面量
pattern="TO""DO|TB""D|REPLACE""_|<owne""r>"
for f in README*.md CONTRIBUTING*.md SECURITY*.md AGENTS.md; do
  [ -f "$f" ] || continue
  hits=$(grep -nE -- "$pattern" "$f") || true
  if [ -n "$hits" ]; then
    echo "发现占位符，文件: $f"
    echo "$hits"
    problems=1
  fi
done

# ---- 结论 ----
if [ "$problems" -ne 0 ]; then
  echo "check-repo: 未通过"
  exit 1
fi
echo "check-repo: 通过，社区文件齐全，文档无占位符"
