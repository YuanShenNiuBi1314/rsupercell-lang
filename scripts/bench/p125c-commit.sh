#!/usr/bin/env bash
# P1-25c: stage only this batch's files and create one commit; dry-run by default.
set -uo pipefail

REPO="$(cd "$(dirname "$0")/../.." && pwd)"
LOG="$REPO/logs/p125c_commit.log"
MSG="$REPO/target/scratch/msg.txt"
APPLY=0
FILES=(
  CHANGELOG.md
  README.md
  crates/rscel-check/src/ownership.rs
  crates/rscel-check/tests/contracts_err_test.rs
  crates/rscel-check/tests/contracts_ok_test.rs
  crates/rscel-check/tests/frozen_move_test.rs
  crates/rscel-cli/tests/cli_smoke.rs
  docs/02-Rscel语言规范.md
  docs/05-迭代待办.md
  docs/12-经验库.md
  scripts/bench/p125c-ablation.sh
  scripts/bench/p125c-commit.sh
  scripts/bench/p125c-gates.sh
  scripts/bench/p125c-verify.sh
)

while [ $# -gt 0 ]; do
  case "$1" in
    --apply) APPLY=1; shift ;;
    *) printf 'unknown argument: %s\n' "$1" >&2; exit 64 ;;
  esac
done

if [ "$APPLY" -ne 1 ]; then
  printf '[dry-run] stage %s explicit files and commit with %s\n' "${#FILES[@]}" "$MSG"
  exit 0
fi

[ ! -f "$REPO/Lock" ] || { printf 'LOCK_PRESENT\n' >&2; exit 10; }
[ -f "$MSG" ] || { printf 'missing commit message: %s\n' "$MSG" >&2; exit 66; }
for f in "${FILES[@]}"; do
  [ -f "$REPO/$f" ] || { printf 'missing batch file: %s\n' "$f" >&2; exit 66; }
done
mkdir -p "$REPO/logs"
log() { printf '%s %s\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$*" >> "$LOG"; }

EXPECTED=$(printf '%s\n' "${FILES[@]}" | sort)
STAGED_BEFORE=$(git -C "$REPO" -c core.quotePath=false diff --cached --name-only | sort)
if [ -n "$STAGED_BEFORE" ] && [ "$STAGED_BEFORE" != "$EXPECTED" ]; then
  log 'refusing staging area that does not exactly match this batch'
  printf 'staging area contains files outside this batch; refusing to mix another writer\n' >&2
  exit 66
fi

git -C "$REPO" add -- "${FILES[@]}" || exit 1
ACTUAL=$(git -C "$REPO" -c core.quotePath=false diff --cached --name-only | sort)
if [ "$ACTUAL" != "$EXPECTED" ]; then
  log 'staged file set mismatch'
  printf 'staged file set mismatch\nactual:\n%s\nexpected:\n%s\n' "$ACTUAL" "$EXPECTED" >&2
  exit 66
fi
git -C "$REPO" diff --cached --check || exit 1
if git -C "$REPO" diff --cached --quiet; then
  log 'no staged changes; idempotent no-op'
  printf 'no staged changes\n'
  exit 0
fi

log "commit begin head=$(git -C "$REPO" rev-parse HEAD) files=${#FILES[@]}"
git -C "$REPO" commit -F "$MSG"
rc=$?
log "commit rc=$rc"
[ "$rc" -eq 0 ] || exit "$rc"
git -C "$REPO" rev-parse HEAD >> "$LOG"
printf 'commit OK: %s\n' "$(git -C "$REPO" rev-parse --short HEAD)"
