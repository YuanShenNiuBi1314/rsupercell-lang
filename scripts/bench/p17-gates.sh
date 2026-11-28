#!/usr/bin/env bash
set -euo pipefail
REPO="$(cd "$(dirname "$0")/../.." && pwd)"
WT="$REPO/target/wt-p17-gates"
ROOT="$REPO/target/scratch/batch-p17"
LOG="$REPO/logs/p17_gates.log"
EXPECTED_HEAD='d6fef9e'
FILES=(
  crates/rscel-check/src/ownership.rs
  crates/rscel-check/tests/frozen_move_test.rs
  docs/02-Rscel语言规范.md
  README.md
)
if [[ "${1:-}" != "--apply" || $# != 1 ]]; then
  echo '干跑（零写入）：从 HEAD 隔离树先证红 5 条 Frozen 回归，再仅叠加本批四个文件，跑四项门禁；预期 915/0/ignored 0/43 targets。'
  echo '确认后使用 --apply；临时工作树由 trap 删除并核验，P1-38③ 生成器 WIP 不进入隔离树。'
  exit 0
fi
[[ ! -f "$REPO/Lock" ]] || { echo '检测到 Lock，本轮零写入退出'; exit 10; }
DEADLINE=$((SECONDS + 600))
while :; do
  RUNNING=$(powershell -NoProfile -Command '$p=@(Get-Process cargo,rustc,rscel -ErrorAction SilentlyContinue); Write-Output $p.Count' | tr -d '\r')
  [[ "$RUNNING" == 0 ]] && break
  (( SECONDS < DEADLINE )) || { echo "cargo/rustc/rscel 仍在运行（$RUNNING），等待超时" >&2; exit 75; }
  sleep 2
done
if git -C "$REPO" worktree list --porcelain | grep -Fq "worktree $(cygpath -m "$WT")"; then
  echo "隔离工作树已存在，拒绝覆盖：$WT" >&2
  exit 66
fi
[[ ! -e "$WT" ]] || { echo "隔离路径已存在，拒绝覆盖：$WT" >&2; exit 66; }
mkdir -p "$REPO/logs" "$ROOT"
git -C "$REPO" show HEAD:docs/05-迭代待办.md >"$ROOT/docs05-base.md"
log() { printf '%s %s\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$*" >> "$LOG"; }
CODEGEN_SHA=$(sha1sum "$REPO/crates/rscel-gen/src/codegen.rs" | cut -d' ' -f1)
SMOKE_SHA=$(sha1sum "$REPO/crates/rscel-gen/tests/gen_smoke.rs" | cut -d' ' -f1)
[[ "$CODEGEN_SHA" == f124381f558beb0dbd215538ecc90e011608edbf ]]
[[ "$SMOKE_SHA" == 7f079c8e564c9a7bea3d8b23233a92f748dc8536 ]]
SOURCE_SHAS=$(sha1sum "${FILES[@]/#/$REPO/}")
printf '%s\n' "$SOURCE_SHAS" >"$ROOT/source-sha.txt"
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
log "apply begin head=$(git -C "$REPO" rev-parse HEAD) expected_head=$EXPECTED_HEAD running=$RUNNING"
[[ "$(git -C "$REPO" rev-parse --short=7 HEAD)" == "$EXPECTED_HEAD" ]] || { echo 'HEAD 已变化，拒绝按旧基线判定' >&2; exit 66; }
git -C "$REPO" worktree add --detach "$WT" HEAD >>"$LOG" 2>&1
CREATED=1
python - "$REPO" "$WT" "${FILES[1]}" <<'PY'
from pathlib import Path
import sys
repo, wt = map(Path, sys.argv[1:3])
rel = sys.argv[3]
data = (repo / rel).read_bytes()
assert b'\r\n' not in data, rel
(wt / rel).write_bytes(data)
PY
set +e
(cd "$WT" && cargo test -p rscel-check --test frozen_move_test) >"$ROOT/red-frozen.log" 2>&1
RED_RC=$?
set -e
[[ "$RED_RC" == 101 ]] || { tail -80 "$ROOT/red-frozen.log"; exit 1; }
python - "$ROOT/red-frozen.log" <<'PY'
from pathlib import Path
import sys
text = Path(sys.argv[1]).read_text(encoding='utf-8', errors='replace')
expected = {
    'read_with_freezes_let_binding_and_go_with_is_e061',
    'read_with_freezes_let_binding_and_over_is_e061',
    'passthrough_read_of_frozen_alias_is_legal',
    'frozen_alias_in_braced_passthrough_is_left_to_rustc',
    'frozen_alias_in_match_arm_is_left_to_rustc',
}
actual = {line.split()[1] for line in text.splitlines() if line.startswith('test ') and line.endswith(' ... FAILED')}
assert actual == expected, (sorted(actual), sorted(expected))
assert '18 passed; 0 failed' not in text
print('probe red=5 expected_failures=exact')
PY
log 'probe red frozen_move=5 cargo_rc=101'
git -C "$WT" show "HEAD:${FILES[1]}" >"$WT/${FILES[1]}"
python - "$REPO" "$WT" "${FILES[@]}" <<'PY'
from pathlib import Path
import subprocess
import sys
repo, wt = map(Path, sys.argv[1:3])
files = sys.argv[3:]
for rel in files:
    data = (repo / rel).read_bytes()
    assert b'\r\n' not in data, rel
    (wt / rel).write_bytes(data)
raw = subprocess.check_output(['git', '-C', str(wt), 'diff', '--name-only', '-z'])
actual = [x.decode('utf-8') for x in raw.split(b'\0') if x]
assert len(actual) == len(files) and set(actual) == set(files), (actual, files)
assert 'expansion_tail_ok' not in (wt / files[0]).read_text(encoding='utf-8')
print('isolated files=%d declared_subset=exact' % len(actual))
PY
git -C "$WT" diff --check >"$ROOT/diff-check.txt" 2>&1
git -C "$WT" diff --quiet -- crates/rscel-gen/src/codegen.rs crates/rscel-gen/tests/gen_smoke.rs
(cd "$WT" && cargo test -p rscel-check --test frozen_move_test) >"$ROOT/green-frozen.log" 2>&1
python - "$ROOT/green-frozen.log" <<'PY'
from pathlib import Path
import re
import sys
text = Path(sys.argv[1]).read_text(encoding='utf-8', errors='replace')
rows = [tuple(map(int, m)) for m in re.findall(r'test result: ok\. (\d+) passed; (\d+) failed; (\d+) ignored', text)]
assert rows == [(18, 0, 0)], rows
print('probe green frozen_move=18 failed=0')
PY
log 'probe green frozen_move=18 failed=0'
set +e
(cd "$WT" && cargo test --workspace --no-fail-fast) >"$ROOT/gate-test.log" 2>&1
TEST_RC=$?
set -e
[[ "$TEST_RC" == 0 ]] || { tail -100 "$ROOT/gate-test.log"; exit "$TEST_RC"; }
python - "$ROOT/gate-test.log" <<'PY'
import re
import sys
text = open(sys.argv[1], encoding='utf-8', errors='replace').read()
rows = [tuple(map(int, m)) for m in re.findall(r'test result: ok\. (\d+) passed; (\d+) failed; (\d+) ignored', text)]
passed = sum(r[0] for r in rows)
failed = sum(r[1] for r in rows)
ignored = sum(r[2] for r in rows)
print('tests passed=%d failed=%d ignored=%d targets=%d' % (passed, failed, ignored, len(rows)))
assert len(rows) == 43, len(rows)
assert (passed, failed, ignored) == (915, 0, 0), rows
PY
log 'test passed=915 failed=0 ignored=0 targets=43'
set +e
(cd "$WT" && cargo clippy --workspace --all-targets -- -D warnings) >"$ROOT/gate-clippy.log" 2>&1
CLIPPY_RC=$?
set -e
WARNINGS=$(grep -c '^warning:' "$ROOT/gate-clippy.log" || true)
[[ "$CLIPPY_RC" == 0 && "$WARNINGS" == 0 ]] || { tail -100 "$ROOT/gate-clippy.log"; exit 1; }
log 'clippy rc=0 warnings=0'
if grep -rnE "todo!|unimplemented!|#\[ignore\]|故意为空" "$WT/crates/" --include='*.rs' >"$ROOT/placeholders.txt"; then
  cat "$ROOT/placeholders.txt"
  exit 1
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
[[ "$E2E_RC" == 0 ]] || { tail -100 "$ROOT/e2e.log"; exit "$E2E_RC"; }
tr -d '\r' <"$ROOT/e2e.log" | grep -qx '120'
tr -d '\r' <"$ROOT/e2e.log" | sed 's/ *$//' | grep -qx 'total= 12'
BIN_SHA=$(sha1sum "$WT/target/debug/rscel.exe" | cut -d' ' -f1)
log "e2e factorial_loop=120 jump_and_worker='total= 12' rscel_sha1=$BIN_SHA"
[[ "$(sha1sum "$REPO/crates/rscel-gen/src/codegen.rs" | cut -d' ' -f1)" == "$CODEGEN_SHA" ]]
[[ "$(sha1sum "$REPO/crates/rscel-gen/tests/gen_smoke.rs" | cut -d' ' -f1)" == "$SMOKE_SHA" ]]
[[ "$(sha1sum "${FILES[@]/#/$REPO/}")" == "$SOURCE_SHAS" ]]
printf 'probe red=5\nprobe green=18\ntests passed=915 failed=0 ignored=0 targets=43\nclippy rc=0 warnings=0\nplaceholders=0\nfactorial_loop=120\njump_and_worker=total= 12\nrscel_sha1=%s\ndiff_check=clean\nwip_hashes=unchanged\ncmp=not_required reason=no_gen_change\n' "$BIN_SHA" >"$ROOT/summary.txt"
cat "$ROOT/summary.txt"
log 'apply gates done'
