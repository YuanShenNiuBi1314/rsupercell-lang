#!/usr/bin/env bash
# Append the 2026-10-19 propagation observation to docs/05 (shared with the 2h batch).
# Dry-run by default; --apply writes. Idempotent, aborts if docs/05 is already dirty,
# and fails loudly if the append shows any deleted line.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT"
DOC="docs/05-迭代待办.md"
BLOCK="scripts/stats/observations/2026-10-19-propagation.md"
LOG="logs/append-docs05-observation.log"
MARKER='## 传播指标观察（2026-10-19，观测批次 05:10Z 采样）'

mkdir -p logs
log() { printf '%s %s\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$*" >> "$LOG"; }

APPLY=0
[[ "${1:-}" == "--apply" ]] && APPLY=1

[[ -f "$DOC" ]] || { log "FAIL doc missing: $DOC"; echo "FAIL doc missing: $DOC" >&2; exit 1; }
[[ -f "$BLOCK" ]] || { log "FAIL block missing: $BLOCK"; echo "FAIL block missing: $BLOCK" >&2; exit 1; }

if grep -qF "$MARKER" "$DOC"; then
  log "NOOP marker already present"
  echo "noop: observation already in docs/05"
  exit 0
fi

blines=$(wc -l < "$BLOCK")

if ! git diff --quiet -- "$DOC"; then
  log "ABORT docs/05 has uncommitted changes from another batch"
  echo "ABORT: docs/05 dirty (another batch) — zero write this round" >&2
  exit 3
fi

if [[ $APPLY -eq 0 ]]; then
  log "DRYRUN would append $blines lines to $DOC"
  echo "dry-run: would append $blines lines to $DOC"
  exit 0
fi

before=$(wc -l < "$DOC")
[[ -n "$(tail -c 1 "$DOC")" ]] && echo >> "$DOC"
cat "$BLOCK" >> "$DOC"
after=$(wc -l < "$DOC")

numstat=$(git diff --numstat -- "$DOC")
del=$(printf '%s' "$numstat" | awk '{print $2+0}')
ins=$(printf '%s' "$numstat" | awk '{print $1+0}')
log "APPLIED lines $before->$after numstat=+$ins/-$del"
echo "appended: $before -> $after lines; numstat +$ins/-$del"

if [[ "$del" != "0" ]]; then
  log "CHECK FAILED deletions=$del (rollback needed by human review)"
  echo "CHECK FAILED: append deleted $del lines" >&2
  exit 4
fi
if (( ins < blines )); then
  log "CHECK FAILED insertions=$ins < block lines=$blines"
  echo "CHECK FAILED: insertions=$ins expected>=$blines" >&2
  exit 4
fi
echo "check ok: deletions=0 insertions=$ins"
