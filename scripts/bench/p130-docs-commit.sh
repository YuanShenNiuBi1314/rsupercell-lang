#!/usr/bin/env bash
set -euo pipefail
REPO="$(cd "$(dirname "$0")/../.." && pwd)"
ROOT="$REPO/target/scratch/batch-p130"
LOG="$REPO/logs/p130_docs_commit.log"
EXPECTED_HEAD=711f105a6df03459e21145993eb342e303b7d933
APPLY=0
REPAIR=0
while [[ $# -gt 0 ]]; do
  case "$1" in
    --apply) APPLY=1; shift ;;
    --repair) REPAIR=1; shift ;;
    *) echo "未知参数：$1" >&2; exit 64 ;;
  esac
done
if [[ "$APPLY" != 1 ]]; then
  echo '干跑（零写入）：只暂存 docs/05 的 P1-30 记账与本脚本，用 target/scratch/docs-msg.txt 提交。'
  exit 0
fi
[[ ! -f "$REPO/Lock" ]] || { echo '检测到 Lock，本轮零写入退出'; exit 10; }
if [[ "$REPAIR" == 1 ]]; then
  HEAD=$(git -C "$REPO" rev-parse HEAD)
  [[ "$HEAD" == fc61782f5d50d45ccba83f845392b7fc02a10edf ]] || { echo "记账 HEAD 已漂移：$HEAD" >&2; exit 75; }
  [[ -z "$(git -C "$REPO" diff --cached --name-only)" ]] || { echo '暂存区非空，拒绝混入其他改动' >&2; exit 66; }
  [[ -f "$REPO/target/scratch/repair2-msg.txt" ]] || { echo '缺少脚本修复提交信息' >&2; exit 66; }
  mkdir -p "$REPO/logs"
  git -C "$REPO" add -- scripts/bench/p130-docs-commit.sh >>"$LOG" 2>&1
  [[ "$(git -C "$REPO" diff --cached --name-only)" == 'scripts/bench/p130-docs-commit.sh' ]] || { echo '修复暂存文件不唯一' >&2; exit 66; }
  git -C "$REPO" diff --cached --check >>"$LOG" 2>&1
  git -C "$REPO" commit -F "$REPO/target/scratch/repair2-msg.txt" >>"$LOG" 2>&1
  COMMIT=$(git -C "$REPO" rev-parse HEAD)
  printf '%s\n' "$COMMIT" >"$ROOT/repair-commit.txt"
  grep -Fq 'expansion_tail_ok' "$REPO/crates/rscel-gen/src/codegen.rs"
  grep -Fq 'block_tail_hot_cell_is_expanded' "$REPO/crates/rscel-gen/tests/gen_smoke.rs"
  grep -Fq 'nested_block_tail_hot_cell_is_expanded' "$REPO/crates/rscel-gen/tests/gen_smoke.rs"
  printf '%s repair WIP 核验落点，提交 %s\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$COMMIT" >>"$LOG"
  printf 'repair_commit=%s\n' "$COMMIT"
  exit 0
fi
if git -C "$REPO" show HEAD:docs/05-迭代待办.md | grep -F 'P1-30 落地批次' >/dev/null; then
  COMMIT=$(git -C "$REPO" log -1 --format=%H --fixed-strings --grep='docs(05): 记账 P1-30 越界槽位修复')
  [[ -n "$COMMIT" ]] || { echo 'HEAD 已含 P1-30 记账但找不到对应提交，拒绝猜测' >&2; exit 66; }
  printf '%s\n' "$COMMIT" >"$ROOT/docs-commit.txt"
  echo "P1-30 记账已提交，幂等跳过：$COMMIT"
  exit 0
fi
HEAD=$(git -C "$REPO" rev-parse HEAD)
[[ "$HEAD" == "$EXPECTED_HEAD" ]] || { echo "HEAD 已漂移：$HEAD != $EXPECTED_HEAD" >&2; exit 75; }
RUNNING=$(powershell -NoProfile -Command '$p=@(Get-Process cargo,rustc,rscel -ErrorAction SilentlyContinue); Write-Output $p.Count' | tr -d '\r')
[[ "$RUNNING" == 0 ]] || { echo "cargo/rustc/rscel 仍在运行（$RUNNING）" >&2; exit 75; }
[[ -z "$(git -C "$REPO" diff --cached --name-only)" ]] || { echo '暂存区非空，拒绝混入其他改动' >&2; exit 66; }
[[ -f "$REPO/target/scratch/docs-msg.txt" ]] || { echo '缺少记账提交信息' >&2; exit 66; }
python - "$REPO" <<'PY'
from pathlib import Path
import sys
repo = Path(sys.argv[1])
for rel in ('docs/05-迭代待办.md', 'scripts/bench/p130-docs-commit.sh'):
    data = (repo / rel).read_bytes()
    assert b'\r\n' not in data, f'CRLF 污染：{rel}'
text = (repo / 'docs/05-迭代待办.md').read_text(encoding='utf-8')
for marker in ('已完成（2026-11-28, commit `711f105`）P1-30',
               'P1-30 落地批次', '910 passed / 0 failed / 0 ignored / 43 targets',
               '916/0/ignored 0/43', '下一条 = P1-31',
               '这是批次裁定值、不是既有权威；维护者可覆盖，但不构成执行前置条件'):
    assert marker in text, marker
PY
mkdir -p "$REPO/logs" "$ROOT"
log() { printf '%s %s\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$*" >> "$LOG"; }
log "apply begin head=$HEAD running=$RUNNING"
git -C "$REPO" add -- docs/05-迭代待办.md scripts/bench/p130-docs-commit.sh >>"$LOG" 2>&1
python - "$REPO" <<'PY'
import subprocess
import sys
raw = subprocess.check_output(['git', '-C', sys.argv[1], 'diff', '--cached', '--name-only', '-z'])
actual = {item.decode('utf-8') for item in raw.split(b'\0') if item}
expected = {'docs/05-迭代待办.md', 'scripts/bench/p130-docs-commit.sh'}
assert actual == expected, (actual - expected, expected - actual)
print('staged files=' + str(len(actual)))
PY
git -C "$REPO" diff --cached --check >>"$LOG" 2>&1
git -C "$REPO" diff --cached --numstat >"$ROOT/docs-staged-numstat.txt"
git -C "$REPO" commit -F "$REPO/target/scratch/docs-msg.txt" >>"$LOG" 2>&1
COMMIT=$(git -C "$REPO" rev-parse HEAD)
printf '%s\n' "$COMMIT" >"$ROOT/docs-commit.txt"
log "commit done hash=$COMMIT"
grep -Fq 'expansion_tail_ok' "$REPO/crates/rscel-gen/src/codegen.rs"
grep -Fq 'block_tail_hot_cell_is_expanded' "$REPO/crates/rscel-gen/tests/gen_smoke.rs"
grep -Fq 'nested_block_tail_hot_cell_is_expanded' "$REPO/crates/rscel-gen/tests/gen_smoke.rs"
git -C "$REPO" status --short >"$ROOT/status-after-docs.txt"
log 'verify P1-38 WIP present_in_worktree=1'
printf 'commit=%s\n' "$COMMIT"
cat "$ROOT/docs-staged-numstat.txt"
