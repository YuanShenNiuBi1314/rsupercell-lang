#!/usr/bin/env bash
set -euo pipefail
REPO="$(cd "$(dirname "$0")/../.." && pwd)"
ROOT="$REPO/target/scratch/batch-p138-final"
LOG="$REPO/logs/p138_final_gates.log"
if [[ "${1:-}" != "--apply" || $# != 1 ]]; then
  echo '干跑（零写入）：在最终工作树跑四项硬门禁；计数基线 901，加 P1-38③ 六条 WIP 与 P2-㉗ 一条回归，预期 908。'
  echo 'P1-38③ WIP 只参与本次验收，不进入提交。确认后使用 --apply。'
  exit 0
fi
[[ ! -f "$REPO/Lock" ]] || { echo '检测到 Lock，本轮零写入退出'; exit 10; }
RUNNING=$(powershell -NoProfile -Command '$p=@(Get-Process cargo,rustc,rscel -ErrorAction SilentlyContinue); Write-Output $p.Count' | tr -d '\r')
[[ "$RUNNING" == 0 ]] || { echo "cargo/rustc/rscel 仍在运行（$RUNNING）" >&2; exit 75; }
mkdir -p "$REPO/logs" "$ROOT"
log() { printf '%s %s\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$*" >> "$LOG"; }
log "apply begin head=$(git -C "$REPO" rev-parse HEAD) running=$RUNNING"
git -C "$REPO" diff --check >"$ROOT/diff-check.txt" 2>&1
set +e
(cd "$REPO" && cargo test --workspace --no-fail-fast) >"$ROOT/gate-test.log" 2>&1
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
assert sum(r[0] for r in rows) == 908, rows
assert sum(r[1] for r in rows) == sum(r[2] for r in rows) == 0, rows
PY
log 'test passed=908 failed=0 ignored=0 targets=43'
set +e
(cd "$REPO" && cargo clippy --workspace --all-targets -- -D warnings) >"$ROOT/gate-clippy.log" 2>&1
CLIPPY_RC=$?
set -e
WARNINGS=$(grep -c '^warning:' "$ROOT/gate-clippy.log" || true)
[[ "$CLIPPY_RC" == 0 && "$WARNINGS" == 0 ]] || { tail -80 "$ROOT/gate-clippy.log"; exit 1; }
log 'clippy rc=0 warnings=0'
if grep -rnE "todo!|unimplemented!|#\[ignore\]|故意为空" "$REPO/crates/" --include='*.rs' >"$ROOT/placeholders.txt"; then
  cat "$ROOT/placeholders.txt"; exit 1
fi
log 'placeholder scan hits=0'
mkdir -p "$ROOT/e2e"
set +e
(
  set -e
  cd "$REPO"
  cargo build --bin rscel
  BIN="$REPO/target/debug/rscel.exe"
  "$BIN" build "$REPO/crates/rscel-gen/examples/factorial_loop.rscel" -o "$ROOT/e2e/factorial.exe" --no-cache
  "$ROOT/e2e/factorial.exe"
  "$BIN" build "$REPO/crates/rscel-gen/examples/jump_and_worker.rscel" -o "$ROOT/e2e/jump.exe" --no-cache
  "$ROOT/e2e/jump.exe"
) >"$ROOT/e2e.log" 2>&1
E2E_RC=$?
set -e
[[ "$E2E_RC" == 0 ]] || { tail -80 "$ROOT/e2e.log"; exit "$E2E_RC"; }
tr -d '\r' <"$ROOT/e2e.log" | grep -qx '120'
tr -d '\r' <"$ROOT/e2e.log" | sed 's/ *$//' | grep -qx 'total= 12'
log 'e2e factorial_loop=120 jump_and_worker=total= 12'
printf 'tests passed=908 failed=0 ignored=0 targets=43\nclippy rc=0 warnings=0\nplaceholders=0\nfactorial_loop=120\njump_and_worker=total= 12\ndiff_check=clean\n' | tee "$ROOT/summary.txt"
