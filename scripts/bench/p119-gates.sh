#!/usr/bin/env bash
set -euo pipefail
REPO="$(cd "$(dirname "$0")/../.." && pwd)"
WT="$REPO/target/wt-p119-gates"
ROOT="$REPO/target/scratch/batch-p119-partial"
LOG="$REPO/logs/p119_gates.log"
if [[ "${1:-}" != "--apply" || $# != 1 ]]; then
  echo '干跑（零写入）：从 HEAD 隔离树证红 P1-19 块内死代码回归，验收补丁，跑六路 cmp 与四项门禁。'
  echo 'converge/contracts/CLI/docs 取 HEAD 差分；codegen/gen_smoke 只取开工 WIP 快照之后的增量。'
  exit 0
fi
[[ ! -f "$REPO/Lock" ]] || { echo '检测到 Lock，本轮零写入退出'; exit 10; }
if git -C "$REPO" grep -q 'fn dead_code_in_block' HEAD -- crates/rscel-check/src/converge.rs; then
  echo 'P1-19 已在 HEAD，幂等零写入跳过'
  exit 0
fi
RUNNING=$(powershell -NoProfile -Command '$p=@(Get-Process cargo,rustc,rscel -ErrorAction SilentlyContinue); Write-Output $p.Count' | tr -d '\r')
[[ "$RUNNING" == 0 ]] || { echo "cargo/rustc/rscel 仍在运行（$RUNNING）" >&2; exit 75; }
if git -C "$REPO" worktree list --porcelain | grep -Fq "worktree $(cygpath -m "$WT")"; then
  echo "隔离工作树已存在，拒绝覆盖：$WT" >&2; exit 66
fi
[[ ! -e "$WT" ]] || { echo "隔离路径已存在，拒绝覆盖：$WT" >&2; exit 66; }
mkdir -p "$REPO/logs" "$ROOT"
log() { printf '%s %s\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$*" >> "$LOG"; }
CREATED=0
cleanup() {
  local rc=$?
  trap - EXIT
  if [[ "$CREATED" == 1 ]]; then
    if git -C "$REPO" worktree remove --force "$WT" >>"$LOG" 2>&1; then
      log 'cleanup worktree remove rc=0'
    else
      local cleanup_rc=$?
      log "cleanup worktree remove rc=$cleanup_rc"
      rc=1
    fi
    git -C "$REPO" worktree prune >>"$LOG" 2>&1
    if [[ -d "$WT" ]]; then
      log "cleanup FAIL residual=$WT"
      rc=1
    else
      log 'cleanup residual=0'
    fi
  fi
  exit "$rc"
}
trap cleanup EXIT
log "apply begin head=$(git -C "$REPO" rev-parse HEAD) running=$RUNNING"
python - "$REPO" "$ROOT" <<'PY'
from pathlib import Path
import difflib
import subprocess
import sys
repo, root = map(Path, sys.argv[1:])
normal = [
    ('crates/rscel-check/src/converge.rs', 'converge.rs'),
    ('crates/rscel-check/src/trace.rs', 'trace.rs'),
    ('crates/rscel-check/tests/converge_test.rs', 'converge_test.rs'),
    ('crates/rscel-check/tests/contracts_ok_test.rs', 'contracts_ok_test.rs'),
    ('crates/rscel-check/tests/topology_test.rs', 'topology_test.rs'),
    ('crates/rscel-cli/tests/cli_smoke.rs', 'cli_smoke.rs'),
    ('docs/02-Rscel语言规范.md', 'docs-02.md'),
]
wip = [
    ('crates/rscel-gen/src/codegen.rs', 'codegen.wip.rs', 'codegen.post.rs'),
    ('crates/rscel-gen/tests/gen_smoke.rs', 'gen_smoke.wip.rs', 'gen_smoke.post.rs'),
]

def head(rel):
    return subprocess.check_output(['git', '-C', str(repo), 'show', f'HEAD:{rel}']).decode('utf-8')

def diff(rel, before, after):
    assert '\r\n' not in before and '\r\n' not in after, f'CRLF 污染：{rel}'
    if before == after:
        return ''
    return ''.join(difflib.unified_diff(
        before.splitlines(True), after.splitlines(True),
        fromfile=f'a/{rel}', tofile=f'b/{rel}',
    ))

full = []
tests = []
for rel, _ in normal:
    after = (repo / rel).read_bytes().decode('utf-8')
    part = diff(rel, head(rel), after)
    full.append(part)
    if '/tests/' in rel:
        tests.append(part)
for rel, before_name, after_name in wip:
    before = (root / before_name).read_bytes().decode('utf-8')
    after = (root / after_name).read_bytes().decode('utf-8')
    assert (repo / rel).read_bytes() == (root / after_name).read_bytes(), f'门禁期间 WIP 文件被改写：{rel}'
    part = diff(rel, before, after)
    full.append(part)
    if '/tests/' in rel:
        tests.append(part)
full = ''.join(full)
tests = ''.join(tests)
assert full and tests
for marker in ('expansion_tail_ok', 'expansion_part_is_inert', 'expansion_stmt_count',
               'block_tail_hot_cell_is_expanded', 'nested_block_tail_hot_cell_is_expanded'):
    assert marker not in full, f'补丁混入 P1-38③ WIP：{marker}'
assert 'fn dead_code_in_block' in full and 'partially_terminal_headless_block' in full
(root / 'p119.patch').write_text(full, encoding='utf-8', newline='\n')
(root / 'tests.patch').write_text(tests, encoding='utf-8', newline='\n')
print(f'p119.patch lines={len(full.splitlines())} bytes={len(full.encode("utf-8"))}')
print(f'tests.patch lines={len(tests.splitlines())} bytes={len(tests.encode("utf-8"))}')
PY
git -C "$REPO" worktree add --detach "$WT" HEAD >>"$LOG" 2>&1
CREATED=1
(cd "$WT" && cargo build --bin rscel) >"$ROOT/build-before.log" 2>&1
cp "$WT/target/debug/rscel.exe" "$ROOT/rscel-before.exe"
log "before sha1=$(sha1sum "$ROOT/rscel-before.exe" | cut -d' ' -f1)"
git -C "$WT" apply "$ROOT/tests.patch" >>"$LOG" 2>&1
set +e
(cd "$WT" && cargo test -p rscel-check --test converge_test) >"$ROOT/red-converge.log" 2>&1
RED_CONVERGE_RC=$?
(cd "$WT" && cargo test -p rscel-check --test contracts_ok_test output_keys_include_exit_before_dead_code_in_a_headless_block) >"$ROOT/red-contracts.log" 2>&1
RED_CONTRACTS_RC=$?
(cd "$WT" && cargo test -p rscel-cli --test cli_smoke dead_code_inside_a_headless_block_stops_at_the_frontend) >"$ROOT/red-cli.log" 2>&1
RED_CLI_RC=$?
(cd "$WT" && cargo test -p rscel-gen --test gen_smoke partially_terminal_headless_block_needs_no_fallback_return) >"$ROOT/red-gen.log" 2>&1
RED_GEN_RC=$?
set -e
python - "$ROOT" "$RED_CONVERGE_RC" "$RED_CONTRACTS_RC" "$RED_CLI_RC" "$RED_GEN_RC" <<'PY'
from pathlib import Path
import re
import sys
root = Path(sys.argv[1])
assert sys.argv[2:] == ['101'] * 4, sys.argv[2:]
expected = {
    'red-converge.log': [
        'headless_block_with_terminal_before_the_last_statement_reports_dead_code',
        'nested_headless_block_dead_code_is_reported',
        'headless_block_partial_plain_jump_terminates_without_e014',
        'a_keyed_exit_in_the_middle_of_a_headless_block_is_dead_code',
    ],
    'red-contracts.log': ['output_keys_include_exit_before_dead_code_in_a_headless_block'],
    'red-cli.log': ['dead_code_inside_a_headless_block_stops_at_the_frontend'],
    'red-gen.log': ['partially_terminal_headless_block_needs_no_fallback_return'],
}
for name, tests in expected.items():
    text = (root / name).read_text(encoding='utf-8', errors='replace')
    for test in tests:
        assert f'test {test} ... FAILED' in text, (name, test)
    print(f'{name}: expected_regressions_red={len(tests)} cargo_rc=101')
PY
log 'probe red converge=4 contracts=1 cli=1 gen=1'
for rel in crates/rscel-check/tests/converge_test.rs crates/rscel-check/tests/contracts_ok_test.rs crates/rscel-check/tests/topology_test.rs crates/rscel-cli/tests/cli_smoke.rs crates/rscel-gen/tests/gen_smoke.rs; do
  git -C "$WT" show "HEAD:$rel" >"$WT/$rel"
done
git -C "$WT" apply "$ROOT/p119.patch" >>"$LOG" 2>&1
(cd "$WT" && cargo test -p rscel-check --test converge_test) >"$ROOT/green-converge.log" 2>&1
(cd "$WT" && cargo test -p rscel-check --test contracts_ok_test) >"$ROOT/green-contracts.log" 2>&1
(cd "$WT" && cargo test -p rscel-cli --test cli_smoke dead_code_inside_a_headless_block_stops_at_the_frontend) >"$ROOT/green-cli.log" 2>&1
(cd "$WT" && cargo test -p rscel-gen --test gen_smoke partially_terminal_headless_block_needs_no_fallback_return) >"$ROOT/green-gen.log" 2>&1
python - "$ROOT" <<'PY'
from pathlib import Path
import re
import sys
root = Path(sys.argv[1])
for name in ('green-converge.log', 'green-contracts.log', 'green-cli.log', 'green-gen.log'):
    text = (root / name).read_text(encoding='utf-8', errors='replace')
    rows = [tuple(map(int, m)) for m in re.findall(r'test result: ok\. (\d+) passed; (\d+) failed;', text)]
    assert rows and all(r[1] == 0 and r[0] > 0 for r in rows), (name, rows)
    print(f'{name}: green={sum(r[0] for r in rows)} red=0')
PY
log 'probe green converge=26 contracts=32 cli=1 gen=1'
(cd "$WT" && cargo build --bin rscel) >"$ROOT/build-after.log" 2>&1
cp "$WT/target/debug/rscel.exe" "$ROOT/rscel-after.exe"
log "after sha1=$(sha1sum "$ROOT/rscel-after.exe" | cut -d' ' -f1)"
bash "$REPO/scripts/bench/cmp6.sh" --apply --tag batch-p119-cmp \
  --before "$ROOT/rscel-before.exe" --after "$ROOT/rscel-after.exe" >"$ROOT/cmp6.log" 2>&1
grep -Fq 'rows=66 diffs=0' "$ROOT/cmp6.log"
log 'cmp6 rows=66 diffs=0'
set +e
(cd "$WT" && cargo test --workspace --no-fail-fast) >"$ROOT/gate-test.log" 2>&1
TEST_RC=$?
set -e
[[ "$TEST_RC" == 0 ]] || { tail -80 "$ROOT/gate-test.log"; exit "$TEST_RC"; }
python - "$ROOT/gate-test.log" <<'PY'
import re
import sys
text = open(sys.argv[1], encoding='utf-8', errors='replace').read()
rows = [tuple(map(int, m)) for m in re.findall(r'test result: ok\. (\d+) passed; (\d+) failed; (\d+) ignored', text)]
print('tests passed=%d failed=%d ignored=%d targets=%d' % (sum(r[0] for r in rows), sum(r[1] for r in rows), sum(r[2] for r in rows), len(rows)))
assert len(rows) == 43, len(rows)
assert sum(r[0] for r in rows) == 909, rows
assert sum(r[1] for r in rows) == sum(r[2] for r in rows) == 0, rows
PY
log 'test passed=909 failed=0 ignored=0 targets=43'
set +e
(cd "$WT" && cargo clippy --workspace --all-targets -- -D warnings) >"$ROOT/gate-clippy.log" 2>&1
CLIPPY_RC=$?
set -e
WARNINGS=$(grep -c '^warning:' "$ROOT/gate-clippy.log" || true)
[[ "$CLIPPY_RC" == 0 && "$WARNINGS" == 0 ]] || { tail -80 "$ROOT/gate-clippy.log"; exit 1; }
log 'clippy rc=0 warnings=0'
if grep -rnE "todo!|unimplemented!|#\[ignore\]|故意为空" "$WT/crates/" --include='*.rs' >"$ROOT/placeholders.txt"; then
  cat "$ROOT/placeholders.txt"; exit 1
fi
log 'placeholder scan hits=0'
mkdir -p "$ROOT/e2e"
set +e
(
  set -e
  cd "$WT"
  cargo build --bin rscel
  BIN="$WT/target/debug/rscel.exe"
  "$BIN" build "$WT/crates/rscel-gen/examples/factorial_loop.rscel" -o "$ROOT/e2e/factorial.exe" --no-cache
  "$ROOT/e2e/factorial.exe"
  "$BIN" build "$WT/crates/rscel-gen/examples/jump_and_worker.rscel" -o "$ROOT/e2e/jump.exe" --no-cache
  "$ROOT/e2e/jump.exe"
) >"$ROOT/e2e.log" 2>&1
E2E_RC=$?
set -e
[[ "$E2E_RC" == 0 ]] || { tail -80 "$ROOT/e2e.log"; exit "$E2E_RC"; }
tr -d '\r' <"$ROOT/e2e.log" | grep -qx '120'
tr -d '\r' <"$ROOT/e2e.log" | sed 's/ *$//' | grep -qx 'total= 12'
log 'e2e factorial_loop=120 jump_and_worker=total= 12'
printf 'probe red converge=4 contracts=1 cli=1 gen=1\nprobe green converge=26 contracts=32 cli=1 gen=1\ncmp6 rows=66 diffs=0\ntests passed=909 failed=0 ignored=0 targets=43\nclippy rc=0 warnings=0\nplaceholders=0\nfactorial_loop=120\njump_and_worker=total= 12\n' >"$ROOT/summary.txt"
cat "$ROOT/summary.txt"
