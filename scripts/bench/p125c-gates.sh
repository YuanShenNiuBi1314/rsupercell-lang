#!/usr/bin/env bash
# P1-25c: run all gates in an isolated HEAD worktree containing only this batch's files.
set -uo pipefail
REPO="$(cd "$(dirname "$0")/../.." && pwd)"
WT="$REPO/target/wt-p125c-gates"
ROOT="$REPO/target/scratch/batch-p125c"
LOG="$REPO/logs/p125c_gates.log"
APPLY=0
FILES=(
  crates/rscel-check/src/ownership.rs
  crates/rscel-check/tests/contracts_err_test.rs
  crates/rscel-check/tests/contracts_ok_test.rs
  crates/rscel-check/tests/frozen_move_test.rs
  crates/rscel-cli/tests/cli_smoke.rs
)
while [ $# -gt 0 ]; do
  case "$1" in --apply) APPLY=1; shift ;; *) printf 'unknown argument: %s\n' "$1" >&2; exit 64 ;; esac
done
if [ "$APPLY" -ne 1 ]; then
  printf '[dry-run] isolated full test, clippy, placeholder scan, and two end-to-end examples\n'
  exit 0
fi
[ ! -f "$REPO/Lock" ] || { printf 'LOCK_PRESENT\n' >&2; exit 10; }
mkdir -p "$REPO/logs" "$ROOT/e2e"
log() { printf '%s %s\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$*" >> "$LOG"; }
cleanup() {
  local rc=$?
  trap - EXIT
  if git -C "$REPO" worktree list --porcelain | grep -Fq "worktree $(cygpath -m "$WT")"; then
    git -C "$REPO" worktree remove --force "$WT" >> "$LOG" 2>&1
    log "cleanup worktree remove rc=$?"
  fi
  rm -rf "$WT"
  git -C "$REPO" worktree prune >> "$LOG" 2>&1
  log "cleanup residual=$([ -d "$WT" ] && echo yes || echo no) rc=$rc"
  exit "$rc"
}
trap cleanup EXIT
log "apply begin head=$(git -C "$REPO" rev-parse HEAD)"
if git -C "$REPO" worktree list --porcelain | grep -Fq "worktree $(cygpath -m "$WT")"; then exit 66; fi
[ ! -e "$WT" ] || exit 66
git -C "$REPO" worktree add --detach "$WT" HEAD >> "$LOG" 2>&1 || exit 1
for f in "${FILES[@]}"; do cp "$REPO/$f" "$WT/$f" || exit 1; done
( cd "$WT" && cargo test --workspace --no-fail-fast ) > "$ROOT/gate-test-isolated.log" 2>&1
rc=$?
log "test rc=$rc"
[ "$rc" -eq 0 ] || { tail -80 "$ROOT/gate-test-isolated.log"; exit "$rc"; }
python - "$ROOT/gate-test-isolated.log" <<'PY'
import re, sys
text = open(sys.argv[1], encoding='utf-8', errors='replace').read()
rows = [tuple(map(int, m)) for m in re.findall(r'test result: ok\. (\d+) passed; (\d+) failed; (\d+) ignored', text)]
print('tests passed=%d failed=%d ignored=%d targets=%d' % (sum(r[0] for r in rows), sum(r[1] for r in rows), sum(r[2] for r in rows), len(rows)))
assert len(rows) == 43
assert sum(r[0] for r in rows) == 891
assert sum(r[1] for r in rows) == sum(r[2] for r in rows) == 0
PY
[ "$?" -eq 0 ] || exit 1
( cd "$WT" && cargo clippy --workspace --all-targets -- -D warnings ) > "$ROOT/gate-clippy-isolated.log" 2>&1
rc=$?
warnings=$(grep -c '^warning:' "$ROOT/gate-clippy-isolated.log" || true)
log "clippy rc=$rc warnings=$warnings"
[ "$rc" -eq 0 ] && [ "$warnings" -eq 0 ] || { tail -80 "$ROOT/gate-clippy-isolated.log"; exit 1; }
if grep -RInE 'todo!|unimplemented!|#\[ignore|panic!\("(TODO|not implemented)' "$WT/crates" --include='*.rs' > "$ROOT/placeholders.txt"; then
  log 'placeholder scan FAILED'
  cat "$ROOT/placeholders.txt"
  exit 1
fi
log 'placeholder scan hits=0'
( cd "$WT" && cargo build --bin rscel ) > "$ROOT/e2e/build.log" 2>&1 || { tail -80 "$ROOT/e2e/build.log"; exit 1; }
BIN="$WT/target/debug/rscel.exe"
"$BIN" build "$WT/crates/rscel-gen/examples/factorial_loop.rscel" -o "$ROOT/e2e/factorial.exe" --no-cache > "$ROOT/e2e/factorial-build.log" 2>&1 || { cat "$ROOT/e2e/factorial-build.log"; exit 1; }
"$ROOT/e2e/factorial.exe" > "$ROOT/e2e/factorial-run.log" 2>&1 || exit 1
"$BIN" build "$WT/crates/rscel-gen/examples/jump_and_worker.rscel" -o "$ROOT/e2e/jump.exe" --no-cache > "$ROOT/e2e/jump-build.log" 2>&1 || { cat "$ROOT/e2e/jump-build.log"; exit 1; }
"$ROOT/e2e/jump.exe" > "$ROOT/e2e/jump-run.log" 2>&1 || exit 1
tr -d '\r' < "$ROOT/e2e/factorial-run.log" | grep -qx '120' || { cat "$ROOT/e2e/factorial-run.log"; exit 1; }
tr -d '\r' < "$ROOT/e2e/jump-run.log" | sed 's/ *$//' | grep -qx 'total= 12' || { cat "$ROOT/e2e/jump-run.log"; exit 1; }
log 'e2e factorial_loop=120 jump_and_worker=total= 12 build/run rc=0'
printf 'clippy rc=0 warnings=0\nplaceholders=0\nfactorial_loop=120\njump_and_worker=total= 12\n'
