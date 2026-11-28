#!/usr/bin/env bash
set -euo pipefail
REPO="$(cd "$(dirname "$0")/../.." && pwd)"
WT="$REPO/target/wt-p130-gates"
ROOT="$REPO/target/scratch/batch-p130"
LOG="$REPO/logs/p130_gates.log"
if [[ "${1:-}" != "--apply" || $# != 1 ]]; then
  echo '干跑（零写入）：从 HEAD 隔离树证红两条 P1-30 回归，验收 CLI 与 11×6 生成物 cmp，再跑四项门禁。'
  echo '只提取开工快照之后的 P1-30 增量；P1-38③ 生成器 WIP 不进入补丁。'
  exit 0
fi
[[ ! -f "$REPO/Lock" ]] || { echo '检测到 Lock，本轮零写入退出'; exit 10; }
if git -C "$REPO" grep -q 'S004: {slot_label}' HEAD -- crates/rscel-gen/src/codegen.rs; then
  echo 'P1-30 已在 HEAD，幂等零写入跳过'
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
import sys
repo, root = map(Path, sys.argv[1:])
pairs = [
    ('crates/rscel-gen/src/codegen.rs', 'codegen.rs'),
    ('crates/rscel-gen/tests/gen_smoke.rs', 'gen_smoke.rs'),
    ('docs/02-Rscel语言规范.md', 'docs-02.md'),
    ('README.md', 'README.md'),
]

def patch(selected):
    chunks = []
    for rel, name in selected:
        before = (root / 'baseline' / rel).read_bytes().decode('utf-8')
        after = (repo / rel).read_bytes().decode('utf-8')
        assert '\r\n' not in before and '\r\n' not in after, f'CRLF 污染：{rel}'
        if before != after:
            chunks.append(''.join(difflib.unified_diff(
                before.splitlines(True), after.splitlines(True),
                fromfile=f'a/{rel}', tofile=f'b/{rel}',
            )))
    return ''.join(chunks)

full = patch(pairs)
tests = patch(pairs[1:2])
assert full and tests
for wip in ('expansion_tail_ok', 'expansion_part_is_inert', 'expansion_stmt_count',
            'block_tail_hot_cell_is_expanded', 'nested_block_tail_hot_cell_is_expanded'):
    assert wip not in full, f'补丁混入 P1-38③ WIP：{wip}'
assert 'S004: {slot_label}' in full
assert 'out_of_range_multi_pkg_slot_fails_at_runtime_with_actual_length' in tests
(root / 'p130.patch').write_text(full, encoding='utf-8', newline='\n')
(root / 'tests.patch').write_text(tests, encoding='utf-8', newline='\n')
print(f'p130.patch lines={len(full.splitlines())} bytes={len(full.encode("utf-8"))}')
print(f'tests.patch lines={len(tests.splitlines())} bytes={len(tests.encode("utf-8"))}')
PY
git -C "$REPO" worktree add --detach "$WT" HEAD >>"$LOG" 2>&1
CREATED=1
(cd "$WT" && cargo build --bin rscel) >"$ROOT/build-before.log" 2>&1
cp "$WT/target/debug/rscel.exe" "$ROOT/rscel-before.exe"
log "before sha1=$(sha1sum "$ROOT/rscel-before.exe" | cut -d' ' -f1)"
cat >"$ROOT/slot-w99.rscel" <<'RS'
entry main;

cell main;
receive(g.W99.d) as (a);
let items: Vec<i64> = (1..=3i64).collect();
jump and w over items concurrent_limit = 2 group g;
jump sync g;
out("a=", a);
exit go with();

cell w;
receive(x: i64);
exit go with(x -> d);
RS
set +e
"$ROOT/rscel-before.exe" check "$ROOT/slot-w99.rscel" >"$ROOT/cli-before-check.txt" 2>&1
BEFORE_CHECK_RC=$?
"$ROOT/rscel-before.exe" build "$ROOT/slot-w99.rscel" -o "$ROOT/slot-before.exe" --no-cache >"$ROOT/cli-before-build.txt" 2>&1
BEFORE_BUILD_RC=$?
"$ROOT/slot-before.exe" >"$ROOT/cli-before-run.txt" 2>&1
BEFORE_RUN_RC=$?
set -e
[[ "$BEFORE_CHECK_RC" == 0 && "$BEFORE_BUILD_RC" == 0 && "$BEFORE_RUN_RC" == 0 ]]
tr -d '\r' <"$ROOT/cli-before-run.txt" | sed 's/ *$//' | grep -qx 'a= 0'
log 'cli before check=0 build=0 run=0 stdout=a= 0'

git -C "$WT" apply "$ROOT/tests.patch" >>"$LOG" 2>&1
set +e
(cd "$WT" && cargo test -p rscel-gen --test gen_smoke emit_sync_distinguishes_out_of_range_slot_vs_die -- --nocapture) >"$ROOT/red-static.log" 2>&1
RED_STATIC_RC=$?
(cd "$WT" && cargo test -p rscel-gen --test gen_smoke out_of_range_multi_pkg_slot_fails_at_runtime_with_actual_length -- --nocapture) >"$ROOT/red-runtime.log" 2>&1
RED_RUNTIME_RC=$?
set -e
python - "$ROOT" "$RED_STATIC_RC" "$RED_RUNTIME_RC" <<'PY'
from pathlib import Path
import re
import sys
root = Path(sys.argv[1])
assert sys.argv[2:] == ['101', '101'], sys.argv[2:]
for name in ('red-static.log', 'red-runtime.log'):
    text = (root / name).read_text(encoding='utf-8', errors='replace')
    rows = [tuple(map(int, m)) for m in re.findall(r'test result: (?:ok|FAILED)\. (\d+) passed; (\d+) failed;', text)]
    assert rows == [(0, 1)], (name, rows)
    print(f'{name}: green=0 red=1 cargo_rc=101')
PY
log 'probe red static=1 runtime=1'

git -C "$WT" show HEAD:crates/rscel-gen/tests/gen_smoke.rs >"$WT/crates/rscel-gen/tests/gen_smoke.rs"
git -C "$WT" apply "$ROOT/p130.patch" >>"$LOG" 2>&1
(cd "$WT" && cargo test -p rscel-gen --test gen_smoke emit_sync_distinguishes_out_of_range_slot_vs_die -- --nocapture) >"$ROOT/green-static.log" 2>&1
(cd "$WT" && cargo test -p rscel-gen --test gen_smoke out_of_range_multi_pkg_slot_fails_at_runtime_with_actual_length -- --nocapture) >"$ROOT/green-runtime.log" 2>&1
python - "$ROOT" <<'PY'
from pathlib import Path
import re
import sys
root = Path(sys.argv[1])
for name in ('green-static.log', 'green-runtime.log'):
    text = (root / name).read_text(encoding='utf-8', errors='replace')
    rows = [tuple(map(int, m)) for m in re.findall(r'test result: ok\. (\d+) passed; (\d+) failed;', text)]
    assert rows == [(1, 0)], (name, rows)
    print(f'{name}: green=1 red=0')
PY
log 'probe green static=1 runtime=1'
(cd "$WT" && cargo build --bin rscel) >"$ROOT/build-after.log" 2>&1
cp "$WT/target/debug/rscel.exe" "$ROOT/rscel-after.exe"
log "after sha1=$(sha1sum "$ROOT/rscel-after.exe" | cut -d' ' -f1)"
set +e
"$ROOT/rscel-after.exe" check "$ROOT/slot-w99.rscel" >"$ROOT/cli-after-check.txt" 2>&1
AFTER_CHECK_RC=$?
"$ROOT/rscel-after.exe" build "$ROOT/slot-w99.rscel" -o "$ROOT/slot-after.exe" --no-cache >"$ROOT/cli-after-build.txt" 2>&1
AFTER_BUILD_RC=$?
"$ROOT/slot-after.exe" >"$ROOT/cli-after-run.txt" 2>&1
AFTER_RUN_RC=$?
set -e
[[ "$AFTER_CHECK_RC" == 0 && "$AFTER_BUILD_RC" == 0 && "$AFTER_RUN_RC" == 101 ]]
grep -Fq 'S004: g.W99 超出组 g 的实际元素数 3' "$ROOT/cli-after-run.txt"
if grep -Fq 'a= 0' "$ROOT/cli-after-run.txt"; then
  echo '改后仍出现伪造默认值' >&2; exit 1
fi
log 'cli after check=0 build=0 run=101 stderr=S004 actual=3'

bash "$REPO/scripts/bench/cmp6.sh" --apply --tag batch-p130-cmp \
  --before "$ROOT/rscel-before.exe" --after "$ROOT/rscel-after.exe" >"$ROOT/cmp6.log" 2>&1
grep -Fq 'rows=66 diffs=1' "$ROOT/cmp6.log"
grep -Fq 'jump_and_worker.rs' "$ROOT/cmp6.log"
python - "$REPO" "$ROOT" <<'PY'
from pathlib import Path
import sys
repo, root = map(Path, sys.argv[1:])
before = repo / 'target/scratch/batch-p130-cmp/cmp-before'
after = repo / 'target/scratch/batch-p130-cmp/cmp-after'
suffixes = ('.check.txt', '.graph.txt', '.trace.txt', '.build.txt', '.rs', '.map.json')
diffs = []
rows = 0
for old in sorted(before.iterdir()):
    if not old.name.endswith(suffixes):
        continue
    rows += 1
    new = after / old.name
    assert new.exists(), old.name
    if old.read_bytes() == new.read_bytes():
        continue
    assert old.name == 'jump_and_worker.rs', old.name
    old_lines = old.read_text(encoding='utf-8').splitlines(True)
    new_lines = new.read_text(encoding='utf-8').splitlines(True)
    normalized = [
        '            None => Default::default(),\n'
        if 'None => panic!("S004:' in line else line
        for line in new_lines
    ]
    assert normalized == old_lines, old.name
    diffs.append(old.name)
assert rows == 66, rows
assert diffs == ['jump_and_worker.rs'], diffs
print('cmp6 rows=66 diffs=1 only=jump_and_worker.rs change=Default_to_S004')
PY
log 'cmp6 rows=66 diffs=1 only jump_and_worker.rs Default_to_S004'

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
assert sum(r[0] for r in rows) == 910, rows
assert sum(r[1] for r in rows) == sum(r[2] for r in rows) == 0, rows
PY
log 'test passed=910 failed=0 ignored=0 targets=43'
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
printf 'probe red static=1 runtime=1\nprobe green static=1 runtime=1\ncli before check=0 build=0 run=0 stdout=a= 0\ncli after check=0 build=0 run=101 stderr=S004 actual=3\ncmp6 rows=66 diffs=1 only=jump_and_worker.rs change=Default_to_S004\ntests passed=910 failed=0 ignored=0 targets=43\nclippy rc=0 warnings=0\nplaceholders=0\nfactorial_loop=120\njump_and_worker=total= 12\n' >"$ROOT/summary.txt"
cat "$ROOT/summary.txt"
