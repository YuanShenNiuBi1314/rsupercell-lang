#!/usr/bin/env bash
# P1-25c: remove only the match entry from an isolated copy and prove the new assertions fail.
set -uo pipefail

REPO="$(cd "$(dirname "$0")/../.." && pwd)"
WT="$REPO/target/wt-p125c-ablation"
LOG="$REPO/logs/p125c_ablation.log"
APPLY=0
SOURCE=crates/rscel-check/src/ownership.rs

while [ $# -gt 0 ]; do
  case "$1" in
    --apply) APPLY=1; shift ;;
    *) printf 'unknown argument: %s\n' "$1" >&2; exit 64 ;;
  esac
done
if [ "$APPLY" -ne 1 ]; then
  printf '[dry-run] disable the match entry in an isolated worktree, require four red targets and two green controls, restore and verify sha1\n'
  exit 0
fi
[ ! -f "$REPO/Lock" ] || { printf 'LOCK_PRESENT\n' >&2; exit 10; }
mkdir -p "$REPO/logs"
log() { printf '%s %s\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$*" >> "$LOG"; }
restore() {
  local rc=$?
  trap - EXIT
  if [ -f "$WT/$SOURCE.bak" ]; then
    cp "$WT/$SOURCE.bak" "$WT/$SOURCE"
    local restored
    restored=$(sha1sum "$WT/$SOURCE" | cut -c1-16)
    log "restore sha1=$restored"
    [ "$restored" = "$EXPECTED" ] || { log 'restore SHA MISMATCH'; rc=1; }
  fi
  if git -C "$REPO" worktree list --porcelain | grep -Fq "worktree $(cygpath -m "$WT")"; then
    git -C "$REPO" worktree remove --force "$WT" >> "$LOG" 2>&1
    log "cleanup worktree remove rc=$?"
  fi
  rm -rf "$WT"
  git -C "$REPO" worktree prune >> "$LOG" 2>&1
  log "cleanup residual=$([ -d "$WT" ] && echo yes || echo no) rc=$rc"
  exit "$rc"
}
trap restore EXIT
EXPECTED=$(sha1sum "$REPO/$SOURCE" | cut -c1-16)
log "apply begin expected=$EXPECTED"
if git -C "$REPO" worktree list --porcelain | grep -Fq "worktree $(cygpath -m "$WT")"; then exit 66; fi
[ ! -e "$WT" ] || exit 66
git -C "$REPO" worktree add --detach "$WT" HEAD >> "$LOG" 2>&1 || exit 1
for f in "$SOURCE" crates/rscel-check/tests/contracts_err_test.rs crates/rscel-check/tests/contracts_ok_test.rs crates/rscel-check/tests/frozen_move_test.rs crates/rscel-cli/tests/cli_smoke.rs; do
  cp "$REPO/$f" "$WT/$f" || exit 1
done
cp "$WT/$SOURCE" "$WT/$SOURCE.bak"
python - "$WT/$SOURCE" <<'PY'
from pathlib import Path
import sys
p = Path(sys.argv[1])
s = p.read_text(encoding='utf-8')
old = 'if brace == 0 && name == "match" && !is_member {'
assert s.count(old) == 1, s.count(old)
p.write_text(s.replace(old, 'if false && brace == 0 && name == "match" && !is_member {'), encoding='utf-8', newline='\n')
PY
[ "$?" -eq 0 ] || exit 1
log 'ablation: disabled top-level match entry only'

run_expect_red() {
  local name=$1
  shift
  ( cd "$WT" && cargo test "$@" ) > "$REPO/target/scratch/batch-p125c/ablation-$name.log" 2>&1
  local rc=$?
  log "ablation $name rc=$rc expected=red"
  [ "$rc" -ne 0 ] || { printf 'ablation %s unexpectedly green\n' "$name" >&2; return 1; }
}
run_expect_red unit -p rscel-check --lib ownership::tests::match_arm_reads_and_guards_are_scanned_without_pattern_bindings || exit 1
run_expect_red err -p rscel-check --test contracts_err_test e053_covers_reads_inside_match_arms_and_guards || exit 1
run_expect_red frozen -p rscel-check --test frozen_move_test move_inside_match_arm_is_e062_today || exit 1
run_expect_red cli -p rscel-cli --test cli_smoke multi_pkg_alias_read_in_a_match_arm || exit 1
( cd "$WT" && cargo test -p rscel-check --test contracts_ok_test match_ ) > "$REPO/target/scratch/batch-p125c/ablation-controls.log" 2>&1
rc=$?
log "ablation controls rc=$rc expected=green"
[ "$rc" -eq 0 ] || { cat "$REPO/target/scratch/batch-p125c/ablation-controls.log"; exit 1; }
cp "$WT/$SOURCE.bak" "$WT/$SOURCE"
RESTORED=$(sha1sum "$WT/$SOURCE" | cut -c1-16)
[ "$RESTORED" = "$EXPECTED" ] || { log "restore before retest mismatch $RESTORED"; exit 1; }
( cd "$WT" && cargo test -p rscel-check --lib ownership::tests::match_arm_reads_and_guards_are_scanned_without_pattern_bindings ) > "$REPO/target/scratch/batch-p125c/ablation-restored.log" 2>&1
rc=$?
log "restored unit rc=$rc expected=green"
[ "$rc" -eq 0 ] || exit 1
printf 'ablation red=4 controls=green restored=green sha1=%s\n' "$RESTORED"
