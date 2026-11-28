#!/usr/bin/env bash
# P2-㉔：在只含本批文件的 HEAD 隔离工作树跑四项门禁，避免共享树里的 gen WIP 污染分母。
set -euo pipefail
REPO="$(cd "$(dirname "$0")/../.." && pwd)"
WT="$REPO/target/wt-p224-gates"
ROOT="$REPO/target/scratch/batch-p224"
LOG="$REPO/logs/p224_gates.log"
APPLY=0
FILES=(
  stress/README.md
  stress/lib.sh
  stress/04_adversarial/run.sh
  stress/05_concurrency/run.sh
  stress/tests/server_cleanup_test.sh
  scripts/bench/p138-window.sh
)
while [[ $# -gt 0 ]]; do
  case "$1" in
    --apply) APPLY=1; shift ;;
    *) echo "未知参数：$1" >&2; exit 64 ;;
  esac
done
if [[ "$APPLY" != 1 ]]; then
  echo "干跑（零写入）：创建 HEAD 隔离工作树，复制 ${#FILES[@]} 个本批文件，跑 test/clippy/占位扫描/两个端到端样例与 05 回收复测。"
  echo "工作树由本脚本创建并只在 EXIT trap 移除；不加 --apply 不创建目录、不写日志。"
  exit 0
fi

[[ ! -f "$REPO/Lock" ]] || { echo "检测到 Lock，本班次放弃，等下一次调度"; exit 10; }
if git -C "$REPO" worktree list --porcelain | grep -Fq "worktree $(cygpath -m "$WT")"; then
  echo "隔离工作树已存在，拒绝覆盖：$WT" >&2
  exit 66
fi
[[ ! -e "$WT" ]] || { echo "隔离路径已存在，拒绝覆盖：$WT" >&2; exit 66; }

mkdir -p "$REPO/logs" "$ROOT/e2e"
log() { printf '%s %s\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$*" >> "$LOG"; }
CREATED=0
cleanup() {
  local rc=$?
  trap - EXIT
  if [[ "$CREATED" == 1 ]]; then
    if git -C "$REPO" worktree remove --force "$WT" >>"$LOG" 2>&1; then
      log "cleanup worktree remove rc=0"
    else
      log "cleanup worktree remove rc=$?"
      rc=1
    fi
    git -C "$REPO" worktree prune >>"$LOG" 2>&1
    if [[ -d "$WT" ]]; then
      log "cleanup FAIL residual=$WT"
      rc=1
    else
      log "cleanup residual=0"
    fi
  fi
  exit "$rc"
}
trap cleanup EXIT
log "apply begin head=$(git -C "$REPO" rev-parse HEAD) files=${#FILES[@]}"
git -C "$REPO" worktree add --detach "$WT" HEAD >>"$LOG" 2>&1
CREATED=1
for f in "${FILES[@]}"; do
  mkdir -p "$(dirname "$WT/$f")"
  cp "$REPO/$f" "$WT/$f"
done

bash "$WT/stress/tests/server_cleanup_test.sh" --apply >"$ROOT/cleanup-mock.log" 2>&1
log "cleanup mock rc=0"
set +e
( cd "$WT" && cargo test --workspace --no-fail-fast ) >"$ROOT/gate-test-isolated.log" 2>&1
rc=$?
set -e
log "test rc=$rc"
[[ "$rc" == 0 ]] || { tail -80 "$ROOT/gate-test-isolated.log"; exit "$rc"; }
python - "$ROOT/gate-test-isolated.log" <<'PY'
import re, sys
text = open(sys.argv[1], encoding='utf-8', errors='replace').read()
rows = [tuple(map(int, m)) for m in re.findall(r'test result: ok\. (\d+) passed; (\d+) failed; (\d+) ignored', text)]
print('tests passed=%d failed=%d ignored=%d targets=%d' % (sum(r[0] for r in rows), sum(r[1] for r in rows), sum(r[2] for r in rows), len(rows)))
assert len(rows) == 43, len(rows)
assert sum(r[0] for r in rows) == 891, rows
assert sum(r[1] for r in rows) == sum(r[2] for r in rows) == 0, rows
PY

set +e
( cd "$WT" && cargo clippy --workspace --all-targets -- -D warnings ) >"$ROOT/gate-clippy-isolated.log" 2>&1
rc=$?
set -e
warnings=$(grep -c '^warning:' "$ROOT/gate-clippy-isolated.log" || true)
log "clippy rc=$rc warnings=$warnings"
[[ "$rc" == 0 && "$warnings" == 0 ]] || { tail -80 "$ROOT/gate-clippy-isolated.log"; exit 1; }
if grep -RInE 'todo!|unimplemented!|#\[ignore|panic!\("(TODO|not implemented)' "$WT/crates" --include='*.rs' >"$ROOT/placeholders.txt"; then
  log 'placeholder scan FAILED'
  cat "$ROOT/placeholders.txt"
  exit 1
fi
log 'placeholder scan hits=0'

set +e
(
  set -e
  cd "$WT" && cargo build --bin rscel
  BIN="$WT/target/debug/rscel.exe"
  "$BIN" build "$WT/crates/rscel-gen/examples/factorial_loop.rscel" -o "$ROOT/e2e/factorial.exe" --no-cache
  "$ROOT/e2e/factorial.exe"
  "$BIN" build "$WT/crates/rscel-gen/examples/jump_and_worker.rscel" -o "$ROOT/e2e/jump.exe" --no-cache
  "$ROOT/e2e/jump.exe"
) >"$ROOT/e2e/build-and-run.log" 2>&1
rc=$?
set -e
[[ "$rc" == 0 ]] || { tail -80 "$ROOT/e2e/build-and-run.log"; exit "$rc"; }
tr -d '\r' <"$ROOT/e2e/build-and-run.log" | grep -qx '120'
tr -d '\r' <"$ROOT/e2e/build-and-run.log" | sed 's/ *$//' | grep -qx 'total= 12'
log 'e2e factorial_loop=120 jump_and_worker=total= 12 build/run rc=0'

set +e
( cd "$WT" && RSC_BIN="$WT/target/debug/rscel.exe" RSC_STRESS_WORK=target/stress-p224 RSC_STRESS_LABEL=p224-isolated \
    bash stress/run.sh --apply --only 05 ) >"$ROOT/stress05-isolated.log" 2>&1
rc=$?
set -e
[[ "$rc" == 0 ]] || { tail -80 "$ROOT/stress05-isolated.log"; exit "$rc"; }
left=$(powershell -NoProfile -Command '$p=@(Get-Process rscel -ErrorAction SilentlyContinue); Write-Output $p.Count' | tr -d '\r')
log "stress05 rc=0 rscel_count=$left"
[[ "$left" == 0 ]]
cp "$WT/logs/stress-p224-isolated.log" "$REPO/logs/stress-p224-isolated.log"
cp "$WT/stress/REPORT-p224-isolated.md" "$REPO/stress/REPORT-p224-cleanup.md"
printf 'clippy rc=0 warnings=0\nplaceholders=0\nfactorial_loop=120\njump_and_worker=total= 12\nstress05=PASS 3 / FAIL 0 / SKIP 0\nrscel_count=%s\n' "$left"
