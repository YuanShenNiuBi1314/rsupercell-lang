#!/usr/bin/env bash
# P1-25c: isolated HEAD/after binaries, behavior matrix, and byte-for-byte corpus comparison.
set -uo pipefail

REPO="$(cd "$(dirname "$0")/../.." && pwd)"
ROOT="$REPO/target/scratch/batch-p125c"
WT="$REPO/target/wt-p125c-before"
LOG="$REPO/logs/p125c_verify.log"
APPLY=0
FILES=(
  crates/rscel-check/src/ownership.rs
  crates/rscel-check/tests/contracts_err_test.rs
  crates/rscel-check/tests/contracts_ok_test.rs
  crates/rscel-check/tests/frozen_move_test.rs
  crates/rscel-cli/tests/cli_smoke.rs
)
SAMPLES=(p1_arm_escape p2_guard_escape p3_nested_escape p4_pattern_shadow p5_in_scope p6_arm_let)
CHANNELS=(check build rs map exe run_out run_err)

while [ $# -gt 0 ]; do
  case "$1" in
    --apply) APPLY=1; shift ;;
    *) printf 'unknown argument: %s\n' "$1" >&2; exit 64 ;;
  esac
done

if [ "$APPLY" -ne 1 ]; then
  printf '[dry-run] build isolated HEAD and after binaries, run %s samples x %s channels, compare 10 corpus files x 6 channels\n' "${#SAMPLES[@]}" "${#CHANNELS[@]}"
  exit 0
fi

[ ! -f "$REPO/Lock" ] || { printf 'LOCK_PRESENT\n' >&2; exit 10; }
mkdir -p "$REPO/logs" "$ROOT/samples"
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
  log "cleanup directory_residual=$([ -d "$WT" ] && echo yes || echo no) rc=$rc"
  exit "$rc"
}
trap cleanup EXIT

log "apply begin head=$(git -C "$REPO" rev-parse HEAD)"
if git -C "$REPO" worktree list --porcelain | grep -Fq "worktree $(cygpath -m "$WT")"; then
  printf 'isolated worktree already registered\n' >&2
  exit 66
fi
[ ! -e "$WT" ] || { printf 'isolated worktree path already exists\n' >&2; exit 66; }
git -C "$REPO" worktree add --detach "$WT" HEAD >> "$LOG" 2>&1 || exit 1
( cd "$WT" && cargo build --bin rscel ) >> "$LOG" 2>&1 || { log 'before build failed'; exit 1; }
cp "$WT/target/debug/rscel.exe" "$ROOT/rscel-before.exe"
log "before sha1=$(sha1sum "$ROOT/rscel-before.exe" | cut -c1-16)"
for f in "${FILES[@]}"; do
  cp "$REPO/$f" "$WT/$f" || exit 1
  log "copy $f sha1=$(sha1sum "$WT/$f" | cut -c1-16)"
done
( cd "$WT" && cargo build --bin rscel ) >> "$LOG" 2>&1 || { log 'after build failed'; exit 1; }
cp "$WT/target/debug/rscel.exe" "$ROOT/rscel-after.exe"
log "after sha1=$(sha1sum "$ROOT/rscel-after.exe" | cut -c1-16)"

run_arm() {
  local arm=$1 bin=$2 dir="$ROOT/matrix-$1" s base src out rc win_dir
  rm -rf "$dir"
  mkdir -p "$dir"
  win_dir=$(cygpath -m "$dir")
  for s in "${SAMPLES[@]}"; do
    base=$s
    src="$ROOT/samples/$s.rscel"
    out="$dir/$base"
    "$bin" check "$src" > "$out.check.txt" 2>&1
    rc=$?
    printf 'rc=%s\n' "$rc" > "$out.check.rc"
    cat "$out.check.txt" "$out.check.rc" > "$out.check.cmp"
    "$bin" build "$src" -o "$out.exe" --no-cache > "$out.build.txt" 2>&1
    rc=$?
    printf 'rc=%s\n' "$rc" > "$out.build.rc"
    sed -e "s|$dir|@DIR@|g" -e "s|$win_dir|@DIR@|g" "$out.build.txt" > "$out.build.norm"
    cat "$out.build.norm" "$out.build.rc" > "$out.build.cmp"
    if [ -f "$out.rs" ]; then
      sed -e "s|$dir|@DIR@|g" -e "s|$win_dir|@DIR@|g" "$out.rs" > "$out.rs.norm"
    else
      printf 'ABSENT\n' > "$out.rs.norm"
    fi
    if [ -f "$out.map.json" ]; then
      sed -e "s|$dir|@DIR@|g" -e "s|$win_dir|@DIR@|g" "$out.map.json" > "$out.map.norm"
    else
      printf 'ABSENT\n' > "$out.map.norm"
    fi
    if [ -f "$out.exe" ]; then
      printf 'PRESENT\n' > "$out.exe.norm"
      "$out.exe" > "$out.run_out.raw" 2> "$out.run_err.raw"
      rc=$?
      grep -v '^\[rsc\]' "$out.run_out.raw" > "$out.run_out.norm" || true
      grep -v '^\[rsc\]' "$out.run_err.raw" > "$out.run_err.norm" || true
      printf 'rc=%s\n' "$rc" >> "$out.run_out.norm"
      printf 'rc=%s\n' "$rc" >> "$out.run_err.norm"
    else
      for c in exe run_out run_err; do printf 'ABSENT\n' > "$out.$c.norm"; done
    fi
  done
}

run_arm before "$ROOT/rscel-before.exe"
run_arm after "$ROOT/rscel-after.exe"
ROWS=0
DIFFS=0
: > "$ROOT/matrix.tsv"
printf 'sample\tchannel\tbefore_sha1\tafter_sha1\tcmp\n' >> "$ROOT/matrix.tsv"
for s in "${SAMPLES[@]}"; do
  for c in "${CHANNELS[@]}"; do
    b="$ROOT/matrix-before/$s.$c.cmp"
    a="$ROOT/matrix-after/$s.$c.cmp"
    case "$c" in rs|map|exe|run_out|run_err) b="$ROOT/matrix-before/$s.$c.norm"; a="$ROOT/matrix-after/$s.$c.norm" ;; esac
    [ -f "$b" ] && [ -f "$a" ] || { printf 'missing channel %s %s\n' "$s" "$c" >&2; exit 66; }
    bs=$(sha1sum "$b" | cut -c1-16)
    as=$(sha1sum "$a" | cut -c1-16)
    if cmp -s "$b" "$a"; then result=SAME; else result=DIFF; DIFFS=$((DIFFS + 1)); fi
    ROWS=$((ROWS + 1))
    printf '%s\t%s\t%s\t%s\t%s\n' "$s" "$c" "$bs" "$as" "$result" >> "$ROOT/matrix.tsv"
  done
done
EXPECTED=12
for s in p1_arm_escape p2_guard_escape p3_nested_escape; do
  for c in check build rs map; do
    grep -F "$s"$'\t'"$c"$'\t' "$ROOT/matrix.tsv" | grep -q $'\tDIFF$' || { printf 'expected diff missing: %s %s\n' "$s" "$c" >&2; exit 1; }
  done
done
for s in p4_pattern_shadow p5_in_scope p6_arm_let; do
  for c in "${CHANNELS[@]}"; do
    grep -F "$s"$'\t'"$c"$'\t' "$ROOT/matrix.tsv" | grep -q $'\tSAME$' || { printf 'control changed: %s %s\n' "$s" "$c" >&2; exit 1; }
  done
done
printf 'matrix rows=%s diffs=%s expected=%s\n' "$ROWS" "$DIFFS" "$EXPECTED"
[ "$DIFFS" -eq "$EXPECTED" ] || exit 1

bash "$REPO/scripts/bench/cmp6.sh" --apply --tag batch-p125c --before "$ROOT/rscel-before.exe" --after "$ROOT/rscel-after.exe" > "$ROOT/cmp6.out" 2>&1
rc=$?
cat "$ROOT/cmp6.out"
[ "$rc" -eq 0 ] || exit "$rc"
grep -q 'rows=60 diffs=0' "$ROOT/cmp6.out" || { printf 'corpus comparison was not clean\n' >&2; exit 1; }
log "matrix rows=$ROWS diffs=$DIFFS expected=$EXPECTED; corpus rows=60 diffs=0"
