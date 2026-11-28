#!/usr/bin/env bash
set -euo pipefail
REPO="$(cd "$(dirname "$0")/../.." && pwd)"
ROOT="$REPO/target/scratch/batch-p119-partial"
LOG="$REPO/logs/p119_commit.log"
MSG="$REPO/target/scratch/msg.txt"
NORMAL=(
  crates/rscel-check/src/converge.rs
  crates/rscel-check/src/trace.rs
  crates/rscel-check/tests/converge_test.rs
  crates/rscel-check/tests/contracts_ok_test.rs
  crates/rscel-check/tests/topology_test.rs
  crates/rscel-cli/tests/cli_smoke.rs
  docs/02-Rscel语言规范.md
  docs/05-迭代待办.md
  docs/12-经验库.md
  scripts/bench/p119-gates.sh
  scripts/bench/p119-restore-format.sh
  scripts/bench/p119-commit.sh
)
PARTIAL=(
  crates/rscel-gen/src/codegen.rs
  crates/rscel-gen/tests/gen_smoke.rs
)
MARKERS=(
  expansion_tail_ok
  expansion_part_is_inert
  expansion_stmt_count
  block_tail_hot_cell_is_expanded
  nested_block_tail_hot_cell_is_expanded
)
if [[ "${1:-}" != "--apply" || $# != 1 ]]; then
  echo '干跑（零写入）：只暂存 P1-19 明确文件；gen 两文件按开工 WIP 快照差分仅暂存本批增量。'
  exit 0
fi
[[ ! -f "$REPO/Lock" ]] || { echo '检测到 Lock，本班次放弃，等下一次调度'; exit 10; }
if git -C "$REPO" grep -q 'fn dead_code_in_block' HEAD -- crates/rscel-check/src/converge.rs \
  || git -C "$REPO" log -12 --format=%s | grep -Fxq 'fix(check): 统一无块头块部分发散判定'; then
  echo 'P1-19 已提交，幂等零写入跳过'
  exit 0
fi
RUNNING=$(powershell -NoProfile -Command '$p=@(Get-Process cargo,rustc,rscel -ErrorAction SilentlyContinue); Write-Output $p.Count' | tr -d '\r')
[[ "$RUNNING" == 0 ]] || { echo "cargo/rustc/rscel 仍在运行（$RUNNING）" >&2; exit 75; }
[[ -f "$MSG" ]] || { echo "缺少提交信息：$MSG" >&2; exit 66; }
[[ -f "$ROOT/summary.txt" ]] || { echo '缺少隔离门禁摘要' >&2; exit 66; }
grep -Fxq 'tests passed=909 failed=0 ignored=0 targets=43' "$ROOT/summary.txt"
grep -Fxq 'cmp6 rows=66 diffs=0' "$ROOT/summary.txt"
mkdir -p "$REPO/logs"
log() { printf '%s %s\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$*" >> "$LOG"; }
log "apply begin head=$(git -C "$REPO" rev-parse HEAD) running=$RUNNING"
python - "$REPO" "$ROOT" "${PARTIAL[@]}" <<'PY'
from pathlib import Path
import difflib
import sys
repo, root = map(Path, sys.argv[1:3])
rels = sys.argv[3:]
snapshots = {
    'crates/rscel-gen/src/codegen.rs': ('codegen.wip.rs', 'codegen.post.rs'),
    'crates/rscel-gen/tests/gen_smoke.rs': ('gen_smoke.wip.rs', 'gen_smoke.post.rs'),
}
assert set(rels) == set(snapshots), rels
patches = []
for rel in rels:
    before_name, after_name = snapshots[rel]
    before = (root / before_name).read_bytes().decode('utf-8')
    after = (root / after_name).read_bytes().decode('utf-8')
    assert (repo / rel).read_bytes() == (root / after_name).read_bytes(), f'WIP 文件在门禁后被改写：{rel}'
    assert '\r\n' not in before and '\r\n' not in after, f'CRLF 污染：{rel}'
    assert before != after, f'gen 增量补丁为空：{rel}'
    patch = ''.join(difflib.unified_diff(
        before.splitlines(True), after.splitlines(True),
        fromfile=f'a/{rel}', tofile=f'b/{rel}',
    ))
    for marker in (
        'expansion_tail_ok', 'expansion_part_is_inert', 'expansion_stmt_count',
        'block_tail_hot_cell_is_expanded', 'nested_block_tail_hot_cell_is_expanded',
    ):
        assert marker not in patch, f'补丁混入 P1-38③ WIP：{marker}'
    patches.append(patch)
patch = ''.join(patches)
assert 'fn block_has_unconditional_exit' in patch
assert 'partially_terminal_headless_block_needs_no_fallback_return' in patch
(root / 'p119-gen-only.patch').write_text(patch, encoding='utf-8', newline='\n')
for rel, part in zip(rels, patches):
    name = rel.rsplit('/', 1)[-1]
    (root / f'p119-gen-{name}.patch').write_text(part, encoding='utf-8', newline='\n')
print(f'gen-only patch lines={len(patch.splitlines())} bytes={len(patch.encode("utf-8"))}')
PY
git -C "$REPO" add -- "${NORMAL[@]}"
for rel in "${PARTIAL[@]}"; do
  name=$(basename "$rel")
  patch="$ROOT/p119-gen-$name.patch"
  if git -C "$REPO" apply --cached --check "$patch" 2>/dev/null; then
    git -C "$REPO" apply --cached "$patch"
  elif git -C "$REPO" apply --cached --reverse --check "$patch" 2>/dev/null; then
    echo "gen 增量已在暂存区，跳过：$rel"
  else
    echo "gen 增量无法应用或反向识别：$rel" >&2
    exit 1
  fi
done
python - "$REPO" "${NORMAL[@]}" "${PARTIAL[@]}" <<'PY'
import subprocess
import sys
repo = sys.argv[1]
expected = set(sys.argv[2:])
raw = subprocess.check_output(['git', '-C', repo, 'diff', '--cached', '--name-only', '-z'])
actual = {x.decode('utf-8') for x in raw.split(b'\0') if x}
assert actual == expected, f'暂存集合不符：extra={actual-expected} missing={expected-actual}'
print(f'staged files={len(actual)}')
PY
git -C "$REPO" diff --cached --check
for rel in "${PARTIAL[@]}"; do
  if git -C "$REPO" grep --cached -Eq 'expansion_tail_ok|expansion_part_is_inert|expansion_stmt_count|block_tail_hot_cell_is_expanded|nested_block_tail_hot_cell_is_expanded' -- "$rel"; then
    echo "暂存区混入 P1-38③ WIP：$rel" >&2
    exit 1
  fi
done
git -C "$REPO" grep --cached -Fq 'fn block_has_unconditional_exit' -- crates/rscel-gen/src/codegen.rs
git -C "$REPO" grep --cached -Fq 'partially_terminal_headless_block_needs_no_fallback_return' -- crates/rscel-gen/tests/gen_smoke.rs
git -C "$REPO" commit -F "$MSG" >>"$LOG" 2>&1
HEAD=$(git -C "$REPO" rev-parse HEAD)
git -C "$REPO" grep -q 'fn dead_code_in_block' HEAD -- crates/rscel-check/src/converge.rs
if git -C "$REPO" grep -Eq 'expansion_tail_ok|expansion_part_is_inert|expansion_stmt_count|block_tail_hot_cell_is_expanded|nested_block_tail_hot_cell_is_expanded' HEAD -- crates/rscel-gen/src/codegen.rs crates/rscel-gen/tests/gen_smoke.rs; then
  echo 'HEAD 混入 P1-38③ WIP' >&2
  exit 1
fi
cmp -s "$REPO/crates/rscel-gen/src/codegen.rs" "$ROOT/codegen.post.rs"
cmp -s "$REPO/crates/rscel-gen/tests/gen_smoke.rs" "$ROOT/gen_smoke.post.rs"
log "commit complete head=$HEAD wip_preserved=1"
echo "commit=$HEAD"
echo 'WIP 留存核验通过；未 push。'
