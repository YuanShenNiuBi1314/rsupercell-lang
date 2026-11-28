#!/usr/bin/env bash
set -euo pipefail
REPO="$(cd "$(dirname "$0")/../.." && pwd)"
ROOT="$REPO/target/scratch/batch-p130"
LOG="$REPO/logs/p130_snapshot.log"
FILES=(
  crates/rscel-gen/src/codegen.rs
  crates/rscel-gen/tests/gen_smoke.rs
  docs/02-Rscel语言规范.md
  docs/05-迭代待办.md
  docs/12-经验库.md
  README.md
)
if [[ "${1:-}" != "--apply" || $# != 1 ]]; then
  printf '%s\n' '干跑（零写入）：保存 P1-30 开工字节快照；已有快照不覆盖。'
  exit 0
fi
[[ ! -f "$REPO/Lock" ]] || { echo '检测到 Lock，本轮零写入退出'; exit 10; }
mkdir -p "$REPO/logs" "$ROOT/baseline"
log() { printf '%s %s\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$*" >> "$LOG"; }
log "apply begin head=$(git -C "$REPO" rev-parse HEAD)"
for rel in "${FILES[@]}"; do
  dest="$ROOT/baseline/$rel"
  if [[ -f "$dest" ]]; then
    log "snapshot skip exists rel=$rel"
    continue
  fi
  mkdir -p "$(dirname "$dest")"
  cp "$REPO/$rel" "$dest"
  log "snapshot create rel=$rel sha1=$(sha1sum "$dest" | cut -d' ' -f1)"
done
log 'apply done'
