#!/usr/bin/env bash
set -euo pipefail
REPO="$(cd "$(dirname "$0")/../.." && pwd)"
ROOT="$REPO/target/scratch/batch-p119-partial"
LOG="$REPO/logs/p119_restore_format.log"
FILES=(
  crates/rscel-check/src/converge.rs
  crates/rscel-check/src/trace.rs
  crates/rscel-check/tests/converge_test.rs
  crates/rscel-check/tests/contracts_ok_test.rs
  crates/rscel-cli/tests/cli_smoke.rs
)
if [[ "${1:-}" != "--apply" || $# != 1 ]]; then
  echo '干跑（零写入）：备份这 5 个文件后从 HEAD 恢复原格式，再手工重新应用 P1-19 语义改动。'
  exit 0
fi
[[ ! -f "$REPO/Lock" ]] || { echo '检测到 Lock，本轮零写入退出'; exit 10; }
mkdir -p "$ROOT/pre-restore" "$REPO/logs"
log() { printf '%s %s\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$*" >> "$LOG"; }
log "apply begin head=$(git -C "$REPO" rev-parse HEAD)"
for rel in "${FILES[@]}"; do
  mkdir -p "$ROOT/pre-restore/$(dirname "$rel")"
  cp "$REPO/$rel" "$ROOT/pre-restore/$rel"
  git -C "$REPO" show "HEAD:$rel" >"$REPO/$rel"
  log "restored $rel"
done
log 'apply complete'
