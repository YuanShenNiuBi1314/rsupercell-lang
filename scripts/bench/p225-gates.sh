#!/usr/bin/env bash
# P2-㉕：只把本批测试文件带进 HEAD 隔离树，跑登记探针与四项门禁。
set -euo pipefail
REPO="$(cd "$(dirname "$0")/../.." && pwd)"
WT="$REPO/target/wt-p225-gates"
ROOT="$REPO/target/scratch/batch-p225"
LOG="$REPO/logs/p225_gates.log"
APPLY=0
FILES=(crates/rscel-cli/tests/editor_test.rs crates/rscel-cli/tests/support/js_guard.rs)
while [[ $# -gt 0 ]]; do
  case "$1" in
    --apply) APPLY=1; shift ;;
    *) echo "未知参数：$1" >&2; exit 64 ;;
  esac
done
if [[ "$APPLY" != 1 ]]; then
  echo "干跑（零写入）：创建 HEAD 隔离树，复制 ${#FILES[@]} 个本批文件，跑 save 删声明探针与四项门禁。"
  echo "工作树由本脚本创建并只在 EXIT trap 移除；不加 --apply 不创建目录、不写日志。"
  exit 0
fi
[[ ! -f "$REPO/Lock" ]] || { echo "检测到 Lock，本班次放弃，等下一次调度"; exit 10; }
if git -C "$REPO" worktree list --porcelain | grep -Fq "worktree $(cygpath -m "$WT")"; then
  echo "隔离工作树已存在，拒绝覆盖：$WT" >&2; exit 66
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
      log "cleanup worktree remove rc=$?"; rc=1
    fi
    git -C "$REPO" worktree prune >>"$LOG" 2>&1
    if [[ -d "$WT" ]]; then log "cleanup FAIL residual=$WT"; rc=1; else log "cleanup residual=0"; fi
  fi
  exit "$rc"
}
trap cleanup EXIT
log "apply begin head=$(git -C "$REPO" rev-parse HEAD) files=${#FILES[@]}"
git -C "$REPO" worktree add --detach "$WT" HEAD >>"$LOG" 2>&1
CREATED=1
for f in "${FILES[@]}"; do mkdir -p "$(dirname "$WT/$f")"; cp "$REPO/$f" "$WT/$f"; done
ASSET="$WT/crates/rscel-cli/assets/editor.html"
ASSET_SHA=$(sha1sum "$ASSET" | cut -d' ' -f1)
TEST_CMD="cd '$WT' && cargo test -p rscel-cli --test editor_test --no-fail-fast"
bash "$REPO/scripts/bench/ablation.sh" --apply --spec "$ROOT/ablation" --file "$ASSET" --id A1 --test-cmd "$TEST_CMD" >>"$LOG" 2>&1
[[ "$(sha1sum "$ASSET" | cut -d' ' -f1)" == "$ASSET_SHA" ]] || { log "probe restore FAILED"; exit 1; }
log "probe restored sha1=$ASSET_SHA"
python - "$ROOT/ablation/.run-A1.log" <<'PY'
import re, sys
text = open(sys.argv[1], encoding='utf-8', errors='replace').read()
rows = [tuple(map(int, m)) for m in re.findall(r'test result: (?:ok|FAILED)\. (\d+) passed; (\d+) failed;', text)]
print('save probe', rows)
assert sum(r[0] for r in rows) == 47 and sum(r[1] for r in rows) == 3, rows
for name in ('js_guard::tests::handler_guard_accepts_the_registered_page',
             'js_guard::tests::handler_guard_catches_an_undeclared_example_reference',
             'the_page_asks_for_a_name_before_saving_an_unnamed_document'):
    assert name in text, (name, text[-2000:])
PY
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
assert sum(r[0] for r in rows) == 897, rows
assert sum(r[1] for r in rows) == sum(r[2] for r in rows) == 0, rows
PY
set +e
( cd "$WT" && cargo clippy --workspace --all-targets -- -D warnings ) >"$ROOT/gate-clippy-isolated.log" 2>&1
rc=$?
set -e
warnings=$(grep -c '^warning:' "$ROOT/gate-clippy-isolated.log" || true)
log "clippy rc=$rc warnings=$warnings"
[[ "$rc" == 0 && "$warnings" == 0 ]] || { tail -80 "$ROOT/gate-clippy-isolated.log"; exit 1; }
if grep -rnE "todo!|unimplemented!|#\[ignore\]|故意为空" "$WT/crates/" --include='*.rs' >"$ROOT/placeholders.txt"; then
  log 'placeholder scan FAILED'; cat "$ROOT/placeholders.txt"; exit 1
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
printf 'save probe green=47 red=3\ntests passed=897 failed=0 ignored=0 targets=43\nclippy rc=0 warnings=0\nplaceholders=0\nfactorial_loop=120\njump_and_worker=total= 12\n'
