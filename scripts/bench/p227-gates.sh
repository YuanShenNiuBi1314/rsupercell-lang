#!/usr/bin/env bash
set -euo pipefail
REPO="$(cd "$(dirname "$0")/../.." && pwd)"
WT="$REPO/target/wt-p227-gates"
ROOT="$REPO/target/scratch/batch-p227"
LOG="$REPO/logs/p227_gates.log"
if [[ "${1:-}" != "--apply" || $# != 1 ]]; then
  echo '干跑（零写入）：从 HEAD 隔离树证红 P2-㉗ 两条回归，验收文案补丁，跑 11×6 双臂 cmp 与四项门禁。'
  echo '只提取 converge/两份测试/docs02 的 P2 增量；P1-38③ 生成器 WIP 不进入补丁。'
  exit 0
fi
[[ ! -f "$REPO/Lock" ]] || { echo '检测到 Lock，本轮零写入退出'; exit 10; }
if git -C "$REPO" grep -q 'fn non_terminal_shape' HEAD -- crates/rscel-check/src/converge.rs; then
  echo 'P2-㉗ 已在 HEAD，幂等零写入跳过'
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
pairs = [
    ('crates/rscel-check/src/converge.rs', 'converge.rs'),
    ('crates/rscel-check/tests/converge_test.rs', 'converge_test.rs'),
    ('crates/rscel-cli/tests/cli_smoke.rs', 'cli_smoke.rs'),
    ('docs/02-Rscel语言规范.md', 'docs-02.md'),
]

def head(rel):
    return subprocess.check_output(['git', '-C', str(repo), 'show', f'HEAD:{rel}']).decode('utf-8')

def patch(selected):
    chunks = []
    for rel, name in selected:
        before = head(rel)
        after = (repo / rel).read_bytes().decode('utf-8')
        assert '\r\n' not in before and '\r\n' not in after, f'CRLF 污染：{rel}'
        if before != after:
            chunks.append(''.join(difflib.unified_diff(
                before.splitlines(True), after.splitlines(True),
                fromfile=f'a/{rel}', tofile=f'b/{rel}',
            )))
    return ''.join(chunks)

full = patch(pairs)
tests = patch(pairs[1:3])
assert full and tests
for wip in ('expansion_tail_ok', 'expansion_part_is_inert', 'expansion_stmt_count',
            'block_tail_hot_cell_is_expanded', 'nested_block_tail_hot_cell_is_expanded'):
    assert wip not in full, f'补丁混入 P1-38③ WIP：{wip}'
assert 'non_terminal_shape' in full and '末尾语句：' in full
(root / 'p227.patch').write_text(full, encoding='utf-8', newline='\n')
(root / 'tests.patch').write_text(tests, encoding='utf-8', newline='\n')
print(f'p227.patch lines={len(full.splitlines())} bytes={len(full.encode("utf-8"))}')
print(f'tests.patch lines={len(tests.splitlines())} bytes={len(tests.encode("utf-8"))}')
PY
git -C "$REPO" worktree add --detach "$WT" HEAD >>"$LOG" 2>&1
CREATED=1
(cd "$WT" && cargo build --bin rscel) >"$ROOT/build-before.log" 2>&1
cp "$WT/target/debug/rscel.exe" "$ROOT/rscel-before.exe"
log "before sha1=$(sha1sum "$ROOT/rscel-before.exe" | cut -d' ' -f1)"
cat >"$ROOT/tail.rscel" <<'RS'
entry main;

cell main;
receive();
jump w go with(1i64 -> x);

cell w;
receive(x: i64);
jump and t go with(x -> y) group g;

cell t;
receive(y: i64);
exit go with();
RS
set +e
"$ROOT/rscel-before.exe" check "$ROOT/tail.rscel" >"$ROOT/tail-before.txt" 2>&1
TAIL_BEFORE_RC=$?
set -e
[[ "$TAIL_BEFORE_RC" == 1 ]]
grep -Fq '分支可达但未收敛（走到 Cell body 末尾）' "$ROOT/tail-before.txt"
grep -Fq '位置: cell w @ 9:1' "$ROOT/tail-before.txt"

git -C "$WT" apply "$ROOT/tests.patch" >>"$LOG" 2>&1
set +e
(cd "$WT" && cargo test -p rscel-check --test converge_test e010_tail_diagnostic_names_each_non_terminal_shape -- --nocapture) >"$ROOT/red-check.log" 2>&1
RED_CHECK_RC=$?
(cd "$WT" && cargo test -p rscel-cli --test cli_smoke jump_and_at_tail_is_charged_on_check_and_trace_faces -- --nocapture) >"$ROOT/red-cli.log" 2>&1
RED_CLI_RC=$?
set -e
python - "$ROOT" "$RED_CHECK_RC" "$RED_CLI_RC" <<'PY'
from pathlib import Path
import re
import sys
root = Path(sys.argv[1])
assert sys.argv[2:] == ['101', '101'], sys.argv[2:]
for name, test in (
    ('red-check.log', 'e010_tail_diagnostic_names_each_non_terminal_shape'),
    ('red-cli.log', 'jump_and_at_tail_is_charged_on_check_and_trace_faces'),
):
    text = (root / name).read_text(encoding='utf-8', errors='replace')
    rows = [tuple(map(int, m)) for m in re.findall(r'test result: (?:ok|FAILED)\. (\d+) passed; (\d+) failed;', text)]
    assert rows == [(0, 1)], (name, rows)
    assert test in text, (name, test)
    print(f'{name}: green=0 red=1 cargo_rc=101')
PY
log 'probe red check=1 cli=1'

git -C "$WT" show HEAD:crates/rscel-check/tests/converge_test.rs >"$WT/crates/rscel-check/tests/converge_test.rs"
git -C "$WT" show HEAD:crates/rscel-cli/tests/cli_smoke.rs >"$WT/crates/rscel-cli/tests/cli_smoke.rs"
git -C "$WT" apply "$ROOT/p227.patch" >>"$LOG" 2>&1
(cd "$WT" && cargo test -p rscel-check --test converge_test e010_tail_diagnostic_names_each_non_terminal_shape -- --nocapture) >"$ROOT/green-check.log" 2>&1
(cd "$WT" && cargo test -p rscel-cli --test cli_smoke jump_and_at_tail_is_charged_on_check_and_trace_faces -- --nocapture) >"$ROOT/green-cli.log" 2>&1
python - "$ROOT" <<'PY'
from pathlib import Path
import re
import sys
root = Path(sys.argv[1])
for name in ('green-check.log', 'green-cli.log'):
    text = (root / name).read_text(encoding='utf-8', errors='replace')
    rows = [tuple(map(int, m)) for m in re.findall(r'test result: ok\. (\d+) passed; (\d+) failed;', text)]
    assert rows == [(1, 0)], (name, rows)
    print(f'{name}: green=1 red=0')
PY
log 'probe green check=1 cli=1'
(cd "$WT" && cargo build --bin rscel) >"$ROOT/build-after.log" 2>&1
cp "$WT/target/debug/rscel.exe" "$ROOT/rscel-after.exe"
log "after sha1=$(sha1sum "$ROOT/rscel-after.exe" | cut -d' ' -f1)"
set +e
"$ROOT/rscel-after.exe" check "$ROOT/tail.rscel" >"$ROOT/tail-after.txt" 2>&1
TAIL_AFTER_RC=$?
set -e
[[ "$TAIL_AFTER_RC" == 1 ]]
grep -Fq '分支可达但未收敛（末尾语句：jump and，非出口；走到 Cell body 末尾）' "$ROOT/tail-after.txt"
grep -Fq '位置: cell w @ 9:1' "$ROOT/tail-after.txt"
python - "$ROOT" <<'PY'
from pathlib import Path
import sys
root = Path(sys.argv[1])
before = (root / 'tail-before.txt').read_text(encoding='utf-8').splitlines()
after = (root / 'tail-after.txt').read_text(encoding='utf-8').splitlines()
assert len(before) == len(after) == 2, (before, after)
assert before[1] == after[1] == 'check: 3 cells, 1 errors, 0 warnings', (before, after)
assert before[0] != after[0]
assert before[0].replace('分支可达但未收敛（走到 Cell body 末尾）',
                         '分支可达但未收敛（末尾语句：jump and，非出口；走到 Cell body 末尾）') == after[0]
print('tail diagnostic before/after: rc=1 position=cell w @ 9:1 only_message_changed=true')
PY
log 'tail diagnostic only message changed rc=1 position unchanged'

bash "$REPO/scripts/bench/cmp6.sh" --apply --tag batch-p227-cmp \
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
assert sum(r[0] for r in rows) == 902, rows
assert sum(r[1] for r in rows) == sum(r[2] for r in rows) == 0, rows
PY
log 'test passed=902 failed=0 ignored=0 targets=43'
set +e
(cd "$WT" && cargo clippy --workspace --all-targets -- -D warnings) >"$ROOT/gate-clippy.log" 2>&1
CLIPPY_RC=$?
set -e
WARNINGS=$(grep -c '^warning:' "$ROOT/gate-clippy.log" || true)
[[ "$CLIPPY_RC" == 0 && "$WARNINGS" == 0 ]] || { tail -80 "$ROOT/gate-clippy.log"; exit 1; }
log "clippy rc=0 warnings=0"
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
printf 'probe red check=1 cli=1\nprobe green check=1 cli=1\ntail diagnostic only message changed rc=1 position unchanged\ncmp6 rows=66 diffs=0\ntests passed=902 failed=0 ignored=0 targets=43\nclippy rc=0 warnings=0\nplaceholders=0\nfactorial_loop=120\njump_and_worker=total= 12\n' >"$ROOT/summary.txt"
cat "$ROOT/summary.txt"
