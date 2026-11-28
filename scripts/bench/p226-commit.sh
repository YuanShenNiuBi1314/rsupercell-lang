#!/usr/bin/env bash
# P2-㉖：代码、脚本修正与记账分笔提交，绝不整文件卷走并发 WIP。
set -euo pipefail
REPO="$(cd "$(dirname "$0")/../.." && pwd)"
ROOT="$REPO/target/scratch/batch-p226"
LOG="$REPO/logs/p226_commit.log"
MODE=""
APPLY=0
RESUME=0
while [[ $# -gt 0 ]]; do
  case "$1" in
    --code|--docs|--bench) MODE="$1"; shift ;;
    --apply) APPLY=1; shift ;;
    --resume) RESUME=1; shift ;;
    *) echo "未知参数：$1" >&2; exit 64 ;;
  esac
done
if [[ -z "$MODE" ]]; then
  echo "用法：$0 --code|--bench|--docs [--apply]" >&2
  exit 64
fi
if [[ "$APPLY" != 1 ]]; then
  echo "干跑（零写入）：$MODE；代码笔用 git apply --cached 只暂存 P2-㉖ 补丁，记账笔只提交 docs/05 与 docs/12。"
  echo "不加 --apply 不写日志、不暂存、不提交；意外的非空暂存区一律拒绝，--resume 只接续本脚本已核验的暂存集合。"
  exit 0
fi
[[ ! -f "$REPO/Lock" ]] || { echo "检测到 Lock，本班次放弃，等下一次调度"; exit 10; }
RUNNING=$(powershell -NoProfile -Command '$p=@(Get-Process cargo,rustc,rscel -ErrorAction SilentlyContinue); Write-Output $p.Count' | tr -d '\r')
[[ "$RUNNING" == 0 ]] || { echo "cargo/rustc/rscel 仍在运行（$RUNNING），本班次等它们结束后再跑" >&2; exit 75; }
mkdir -p "$REPO/logs"
log() { printf '%s %s apply %s %s\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$MODE" "$*" "$(git -C "$REPO" rev-parse --short HEAD)" >> "$LOG"; }
log "begin running=$RUNNING"
STAGED_NAMES=$(git -c core.quotePath=false -C "$REPO" diff --cached --name-only | LC_ALL=C sort)
if [[ -n "$STAGED_NAMES" ]]; then
  [[ "$RESUME" == 1 ]] || { echo "暂存区非空，拒绝覆盖别人的暂存内容" >&2; exit 66; }
  if [[ "$MODE" == --code ]]; then
    EXPECTED=$(printf '%s\n' README.md crates/rscel-gen/src/codegen.rs crates/rscel-gen/src/lib.rs crates/rscel-gen/tests/gen_smoke.rs docs/02-Rscel语言规范.md scripts/bench/p226-gates.sh scripts/bench/p226-commit.sh | LC_ALL=C sort)
  elif [[ "$MODE" == --bench ]]; then
    EXPECTED=$(printf '%s\n' scripts/bench/p226-commit.sh scripts/bench/p226-gates.sh | LC_ALL=C sort)
  else
    EXPECTED=$(printf '%s\n' docs/05-迭代待办.md docs/12-经验库.md | LC_ALL=C sort)
  fi
  [[ "$STAGED_NAMES" == "$EXPECTED" ]] || { echo "--resume 的暂存集合不是本脚本的预期文件" >&2; exit 66; }
  log "resume verified_files=$(printf '%s\n' "$STAGED_NAMES" | wc -l)"
fi
[[ -s "$REPO/target/scratch/msg.txt" ]] || { echo "缺少提交信息：target/scratch/msg.txt" >&2; exit 66; }

assert_files() {
  local expected actual
  expected=$(printf '%s\n' "$@" | LC_ALL=C sort)
  actual=$(git -c core.quotePath=false -C "$REPO" diff --cached --name-only | LC_ALL=C sort)
  if [[ "$actual" != "$expected" ]]; then
    echo "暂存文件集合不符" >&2
    echo "期望：" >&2; printf '%s\n' "$expected" >&2
    echo "实际：" >&2; printf '%s\n' "$actual" >&2
    exit 66
  fi
}

if [[ "$MODE" == --code ]]; then
  SUBJECT=$(git -C "$REPO" log -1 --format=%s)
  if git -C "$REPO" show HEAD:crates/rscel-gen/src/codegen.rs | grep -F 'fn keyed_args(' >/dev/null; then
    echo "代码笔已提交（$SUBJECT），零写入跳过"
    exit 0
  fi
  [[ -f "$ROOT/p226.patch" ]] || { echo "缺少已验证补丁：$ROOT/p226.patch" >&2; exit 66; }
  [[ -s "$ROOT/summary.txt" ]] || { echo "缺少隔离门禁汇总：$ROOT/summary.txt" >&2; exit 66; }
  for evidence in \
    'probe red=3 green=1' \
    'probe green=4 red=0' \
    'library before=E0560/_0 after=compile_error' \
    'cmp6 rows=60 diffs=0' \
    'tests passed=901 failed=0 ignored=0 targets=43' \
    'clippy rc=0 warnings=0' \
    'placeholders=0' \
    'factorial_loop=120' \
    'jump_and_worker=total= 12'; do
    grep -Fq "$evidence" "$ROOT/summary.txt" || { echo "门禁证据缺失：$evidence" >&2; exit 66; }
  done
  grep -Eq '^fix\(gen\): ' "$REPO/target/scratch/msg.txt" || { echo "代码提交信息前缀不符" >&2; exit 66; }
  if [[ "$RESUME" == 1 ]]; then
    log "resume skip already-applied patch"
  else
    git -C "$REPO" apply --cached "$ROOT/p226.patch"
  fi
  git -C "$REPO" add -- scripts/bench/p226-gates.sh scripts/bench/p226-commit.sh
  assert_files \
    README.md \
    crates/rscel-gen/src/codegen.rs \
    crates/rscel-gen/src/lib.rs \
    crates/rscel-gen/tests/gen_smoke.rs \
    docs/02-Rscel语言规范.md \
    scripts/bench/p226-gates.sh \
    scripts/bench/p226-commit.sh
  git -C "$REPO" diff --cached --check
  STAGED=$(git -C "$REPO" diff --cached --unified=0 -- crates/rscel-gen/src/codegen.rs crates/rscel-gen/tests/gen_smoke.rs)
  for wip in expansion_tail_ok expansion_part_is_inert expansion_stmt_count block_tail_hot_cell_is_expanded nested_block_tail_hot_cell_is_expanded; do
    if grep -Fq "$wip" <<< "$STAGED"; then
      echo "产品代码或测试的暂存增删行混入 P1-38③ WIP：$wip" >&2
      exit 66
    fi
  done
  ADDED_TESTS=$(grep -c '^+fn library_exit_contract_' <<< "$STAGED")
  [[ "$ADDED_TESTS" == 4 ]] || { echo "新增库面测试数=$ADDED_TESTS，期望 4" >&2; exit 66; }
  git -C "$REPO" commit -F "$REPO/target/scratch/msg.txt" >> "$LOG" 2>&1
  HASH=$(git -C "$REPO" rev-parse HEAD)
  for rel in crates/rscel-gen/src/codegen.rs crates/rscel-gen/tests/gen_smoke.rs; do
    if git -C "$REPO" show "HEAD:$rel" | grep -E 'expansion_tail_ok|expansion_part_is_inert|expansion_stmt_count|block_tail_hot_cell_is_expanded|nested_block_tail_hot_cell_is_expanded' >/dev/null; then
      echo "提交仍含 P1-38③ WIP：$rel" >&2
      exit 1
    fi
  done
  for wip in expansion_tail_ok expansion_part_is_inert expansion_stmt_count block_tail_hot_cell_is_expanded nested_block_tail_hot_cell_is_expanded; do
    if ! grep -Fq "$wip" "$REPO/crates/rscel-gen/src/codegen.rs" && ! grep -Fq "$wip" "$REPO/crates/rscel-gen/tests/gen_smoke.rs"; then
      echo "工作树丢失 P1-38③ WIP：$wip" >&2
      exit 1
    fi
  done
  log "committed hash=$HASH staged_files=7 added_tests=4 wip_retained=1"
  echo "代码提交完成：$HASH"
elif [[ "$MODE" == --bench ]]; then
  SUBJECT=$(git -C "$REPO" log -1 --format=%s)
  if [[ "$SUBJECT" == 'fix(bench): 让 P2-㉖ 门禁重复运行零写入' ]]; then
    echo "脚本修正已提交（$SUBJECT），零写入跳过"
    exit 0
  fi
  grep -Eq '^fix\(bench\): ' "$REPO/target/scratch/msg.txt" || { echo "脚本修正提交信息前缀不符" >&2; exit 66; }
  git -C "$REPO" add -- scripts/bench/p226-commit.sh scripts/bench/p226-gates.sh
  assert_files scripts/bench/p226-commit.sh scripts/bench/p226-gates.sh
  git -C "$REPO" diff --cached --check
  git -C "$REPO" commit -F "$REPO/target/scratch/msg.txt" >> "$LOG" 2>&1
  log "committed hash=$(git -C "$REPO" rev-parse HEAD) staged_files=2"
  echo "脚本修正提交完成：$(git -C "$REPO" rev-parse HEAD)"
elif [[ "$MODE" == --docs ]]; then
  SUBJECT=$(git -C "$REPO" log -1 --format=%s)
  if [[ "$SUBJECT" == 'docs(05,12): 记账 P2-㉖ 库面契约闸门关闭' ]]; then
    echo "记账笔已提交（$SUBJECT），零写入跳过"
    exit 0
  fi
  grep -Eq '^docs\(05,12\): ' "$REPO/target/scratch/msg.txt" || { echo "记账提交信息前缀不符" >&2; exit 66; }
  CODE_HASH=$(git -C "$REPO" log --grep='^fix(gen): 为库面 Exit 实参补齐键名契约闸门$' -1 --format=%h)
  [[ -n "$CODE_HASH" ]] || { echo "找不到 P2-㉖ 代码提交" >&2; exit 66; }
  python - "$CODE_HASH" "$REPO" <<'PY'
from pathlib import Path
import sys
code_hash, repo = sys.argv[1], Path(sys.argv[2])
docs05 = next(repo.glob('docs/05-*.md')).read_text(encoding='utf-8')
docs12 = next(repo.glob('docs/12-*.md')).read_text(encoding='utf-8')
marker = 'P2-\u3256'
assert f'commit `{code_hash}`){marker}' in docs05, f'docs/05 missing code commit {code_hash}'
assert marker in docs12, 'docs/12 missing batch marker'
PY
  git -C "$REPO" add -- docs/05-迭代待办.md docs/12-经验库.md
  assert_files docs/05-迭代待办.md docs/12-经验库.md
  git -C "$REPO" diff --cached --check
  git -C "$REPO" commit -F "$REPO/target/scratch/msg.txt" >> "$LOG" 2>&1
  log "committed hash=$(git -C "$REPO" rev-parse HEAD) code_hash=$CODE_HASH staged_files=2"
  echo "记账提交完成：$(git -C "$REPO" rev-parse HEAD)"
else
  echo "未知模式：$MODE" >&2
  exit 64
fi

git -C "$REPO" status --short
git -C "$REPO" show --stat --oneline --summary HEAD
