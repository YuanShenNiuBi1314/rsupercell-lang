#!/usr/bin/env bash
set -euo pipefail
REPO="$(cd "$(dirname "$0")/../.." && pwd)"
ROOT="$REPO/target/scratch/batch-p130"
LOG="$REPO/logs/p130_commit.log"
EXPECTED_HEAD=94e13a1112748a79cb173a6fd7486cad56628c22
if [[ "${1:-}" != "--apply" || $# != 1 ]]; then
  echo '干跑（零写入）：只暂存 P1-30 快照差分与两个批次脚本，用 target/scratch/msg.txt 提交。'
  echo '拒绝非空暂存区、并发 HEAD 漂移与 P1-38③ WIP 夹带；提交后核验 WIP 与其他写者文件留存。'
  exit 0
fi
[[ ! -f "$REPO/Lock" ]] || { echo '检测到 Lock，本轮零写入退出'; exit 10; }
if git -C "$REPO" grep -q 'S004: {slot_label}' HEAD -- crates/rscel-gen/src/codegen.rs; then
  COMMIT=$(git -C "$REPO" log -1 --format=%H --fixed-strings --grep='fix(gen): 多包 receive 越界槽位改为 S004')
  [[ -n "$COMMIT" ]] || { echo 'HEAD 已含 P1-30 但找不到对应提交，拒绝猜测' >&2; exit 66; }
  printf '%s\n' "$COMMIT" >"$ROOT/code-commit.txt"
  echo "P1-30 已提交，幂等跳过：$COMMIT"
  exit 0
fi
HEAD=$(git -C "$REPO" rev-parse HEAD)
[[ "$HEAD" == "$EXPECTED_HEAD" ]] || { echo "HEAD 已漂移：$HEAD != $EXPECTED_HEAD" >&2; exit 75; }
RUNNING=$(powershell -NoProfile -Command '$p=@(Get-Process cargo,rustc,rscel -ErrorAction SilentlyContinue); Write-Output $p.Count' | tr -d '\r')
[[ "$RUNNING" == 0 ]] || { echo "cargo/rustc/rscel 仍在运行（$RUNNING）" >&2; exit 75; }
[[ -z "$(git -C "$REPO" diff --cached --name-only)" ]] || { echo '暂存区非空，拒绝混入其他改动' >&2; exit 66; }
[[ -f "$ROOT/p130.patch" && -f "$REPO/target/scratch/msg.txt" ]] || { echo '缺少本批补丁或提交信息' >&2; exit 66; }
mkdir -p "$REPO/logs" "$ROOT"
log() { printf '%s %s\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$*" >> "$LOG"; }
FOREIGN=(
  'docs/10-技术糖提案.md'
  'scripts/sugar-batch-20261128.py'
  'scripts/sugar-proposal-update.py'
  'scripts/sugar-review-c7fd16d.py'
)
: >"$ROOT/foreign-before.sha256"
for rel in "${FOREIGN[@]}"; do
  [[ -f "$REPO/$rel" ]] && sha256sum "$REPO/$rel" >>"$ROOT/foreign-before.sha256"
done
log "apply begin head=$HEAD running=$RUNNING"
python - "$REPO" "$ROOT" <<'PY'
from pathlib import Path
import difflib
import sys
repo, root = map(Path, sys.argv[1:])
pairs = [
    ('crates/rscel-gen/src/codegen.rs', 'codegen.rs'),
    ('crates/rscel-gen/tests/gen_smoke.rs', 'gen_smoke.rs'),
    ('docs/02-Rscel语言规范.md', 'docs-02.md'),
    ('README.md', 'README.md'),
]
chunks = []
for rel, name in pairs:
    before = (root / 'baseline' / rel).read_bytes().decode('utf-8')
    after = (repo / rel).read_bytes().decode('utf-8')
    assert '\r\n' not in before and '\r\n' not in after, f'CRLF 污染：{rel}'
    if before != after:
        chunks.append(''.join(difflib.unified_diff(
            before.splitlines(True), after.splitlines(True),
            fromfile=f'a/{rel}', tofile=f'b/{rel}',
        )))
patch = ''.join(chunks)
for wip in ('expansion_tail_ok', 'expansion_part_is_inert', 'expansion_stmt_count',
            'block_tail_hot_cell_is_expanded', 'nested_block_tail_hot_cell_is_expanded'):
    assert wip not in patch, f'补丁混入 P1-38③ WIP：{wip}'
assert 'S004: {slot_label}' in patch
assert 'out_of_range_multi_pkg_slot_fails_at_runtime_with_actual_length' in patch
assert patch == (root / 'p130.patch').read_text(encoding='utf-8'), '门禁后产品补丁发生变化'
(root / 'p130.patch').write_text(patch, encoding='utf-8', newline='\n')
print(f'commit patch lines={len(patch.splitlines())} bytes={len(patch.encode("utf-8"))}')
PY
git -C "$REPO" apply --cached --check "$ROOT/p130.patch" >>"$LOG" 2>&1
git -C "$REPO" apply --cached "$ROOT/p130.patch" >>"$LOG" 2>&1
git -C "$REPO" add -- scripts/bench/p130-snapshot.sh scripts/bench/p130-gates.sh scripts/bench/p130-commit.sh >>"$LOG" 2>&1
python - "$REPO" <<'PY'
import subprocess
import sys
expected = {
    'README.md',
    'crates/rscel-gen/src/codegen.rs',
    'crates/rscel-gen/tests/gen_smoke.rs',
    'docs/02-Rscel语言规范.md',
    'scripts/bench/p130-gates.sh',
    'scripts/bench/p130-commit.sh',
    'scripts/bench/p130-snapshot.sh',
}
raw = subprocess.check_output(['git', '-C', sys.argv[1], 'diff', '--cached', '--name-only', '-z'])
actual = {item.decode('utf-8') for item in raw.split(b'\0') if item}
assert actual == expected, (actual - expected, expected - actual)
print('staged files=' + str(len(actual)))
PY
git -C "$REPO" diff --cached --check >>"$LOG" 2>&1
git -C "$REPO" diff --cached --numstat >"$ROOT/staged-numstat.txt"
git -C "$REPO" commit -F "$REPO/target/scratch/msg.txt" >>"$LOG" 2>&1
COMMIT=$(git -C "$REPO" rev-parse HEAD)
printf '%s\n' "$COMMIT" >"$ROOT/code-commit.txt"
log "commit done hash=$COMMIT"
for marker in expansion_tail_ok expansion_part_is_inert expansion_stmt_count; do
  if git -C "$REPO" show "HEAD:crates/rscel-gen/src/codegen.rs" | grep -Fq "$marker"; then
    log "verify FAIL head contains WIP marker=$marker"; exit 1
  fi
  grep -Fq "$marker" "$REPO/crates/rscel-gen/src/codegen.rs"
done
for marker in block_tail_hot_cell_is_expanded nested_block_tail_hot_cell_is_expanded; do
  if git -C "$REPO" show "HEAD:crates/rscel-gen/tests/gen_smoke.rs" | grep -Fq "$marker"; then
    log "verify FAIL head contains WIP test=$marker"; exit 1
  fi
  grep -Fq "$marker" "$REPO/crates/rscel-gen/tests/gen_smoke.rs"
done
git -C "$REPO" show HEAD:crates/rscel-gen/src/codegen.rs | grep -Fq 'S004: {slot_label}'
: >"$ROOT/foreign-after.sha256"
for rel in "${FOREIGN[@]}"; do
  [[ -f "$REPO/$rel" ]] && sha256sum "$REPO/$rel" >>"$ROOT/foreign-after.sha256"
done
if cmp -s "$ROOT/foreign-before.sha256" "$ROOT/foreign-after.sha256"; then
  log 'verify foreign files unchanged=1'
else
  log 'verify foreign files changed externally=1'
fi
git -C "$REPO" status --short >"$ROOT/status-after-code.txt"
log 'verify P1-38 WIP absent_from_HEAD present_in_worktree=1'
printf 'commit=%s\n' "$COMMIT"
cat "$ROOT/staged-numstat.txt"
