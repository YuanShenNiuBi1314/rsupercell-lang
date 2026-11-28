#!/usr/bin/env bash
set -euo pipefail
REPO="$(cd "$(dirname "$0")/../.." && pwd)"
WT="$REPO/target/wt-p129-gates"
ROOT="$REPO/target/scratch/batch-p129"
LOG="$REPO/logs/p129_gates.log"
if [[ "${1:-}" != "--apply" || $# != 1 ]]; then
  echo '干跑（零写入）：隔离 HEAD 工作树应用 P1-29 注释修正与阶段零记账修正，跑四项硬门禁。'
  echo '生成器 WIP 只保存字节快照并核留存，不进入补丁。确认后使用 --apply。'
  exit 0
fi
[[ ! -f "$REPO/Lock" ]] || { echo '检测到 Lock，本轮零写入退出'; exit 10; }
if python - "$REPO" <<'PY'
from pathlib import Path
import subprocess
import sys
repo = sys.argv[1]
api = subprocess.check_output(['git', '-C', repo, 'show', 'HEAD:crates/rscel-cli/src/api.rs']).decode('utf-8')
stage = subprocess.check_output(['git', '-C', repo, 'show', 'HEAD:scripts/bench/p138-stage0.sh']).decode('utf-8')
done = '仓库根，而不是文档旁边' in api and 'checksum=1249999975000000 performance=not_measured' in stage
sys.exit(0 if done else 1)
PY
then
  echo 'P1-29 已在 HEAD，幂等零写入跳过'
  exit 0
fi
RUNNING=$(powershell -NoProfile -Command '$p=@(Get-Process cargo,rustc,rscel -ErrorAction SilentlyContinue); Write-Output $p.Count' | tr -d '\r')
[[ "$RUNNING" == 0 ]] || { echo "cargo/rustc/rscel 仍在运行（$RUNNING）" >&2; exit 75; }
if git -C "$REPO" worktree list --porcelain | grep -F "worktree $(cygpath -m "$WT")" >/dev/null; then
  echo "隔离工作树已存在，拒绝覆盖：$WT" >&2
  exit 66
fi
[[ ! -e "$WT" ]] || { echo "隔离路径已存在，拒绝覆盖：$WT" >&2; exit 66; }
mkdir -p "$REPO/logs" "$ROOT"
log() { printf '%s %s\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$*" >> "$LOG"; }
CREATED=0
cleanup() {
  local rc=$?
  trap - EXIT
  if [[ "$CREATED" == 1 ]]; then
    if git -C "$REPO" worktree remove --force "$WT" >>"$LOG" 2>&1; then
      log 'cleanup worktree remove rc=0'
    else
      local cleanup_rc=$?
      log "cleanup worktree remove rc=$cleanup_rc"
      rc=1
    fi
    git -C "$REPO" worktree prune >>"$LOG" 2>&1
    if [[ -d "$WT" ]]; then
      log "cleanup FAIL residual=$WT"
      rc=1
    else
      log 'cleanup residual=0'
    fi
  fi
  log "exit rc=$rc"
  exit "$rc"
}
trap cleanup EXIT
log "apply begin head=$(git -C "$REPO" rev-parse HEAD) running=$RUNNING"
python - "$REPO" "$ROOT" <<'PY'
from pathlib import Path
import difflib
import subprocess
import sys
repo, root = map(Path, sys.argv[1:3])
rels = ('crates/rscel-cli/src/api.rs', 'scripts/bench/p138-stage0.sh')
patches = []
for rel in rels:
    before = subprocess.check_output(['git', '-C', str(repo), 'show', f'HEAD:{rel}']).decode('utf-8').replace('\r\n', '\n')
    after = (repo / rel).read_bytes().decode('utf-8').replace('\r\n', '\n')
    assert before != after, rel
    if rel.endswith('api.rs'):
        leak_path = "D:" + chr(92) + "VM" + "share" + chr(92) + "rscel" + chr(92) + "brand_new.rscel"
        assert before.count(leak_path) == 1
        assert '仓库根，而不是文档旁边' in after
        assert ("VM" + "share") not in after
    else:
        assert 'checksum=500000000 performance=not_measured' in before
        assert 'checksum=1249999975000000 performance=not_measured' in after
    patch = ''.join(difflib.unified_diff(before.splitlines(True), after.splitlines(True), fromfile=f'a/{rel}', tofile=f'b/{rel}'))
    changes = [line for line in patch.splitlines() if line.startswith(('-', '+')) and not line.startswith(('---', '+++'))]
    assert len(changes) == 2 and changes[0].startswith('-') and changes[1].startswith('+'), (rel, changes)
    patches.append(patch)
patch = ''.join(patches)
for marker in ('expansion_tail_ok', 'expansion_stmt_count', 'block_tail_hot_cell_is_expanded'):
    assert marker not in patch, marker
(root / 'p129.patch').write_text(patch, encoding='utf-8', newline='\n')
for rel in (
    'crates/rscel-gen/src/codegen.rs',
    'crates/rscel-gen/tests/gen_smoke.rs',
    'docs/05-迭代待办.md',
    'docs/06-控制变量实验.md',
    'docs/12-经验库.md',
):
    data = (repo / rel).read_bytes()
    snap = root / ('pre-' + rel.replace('/', '__'))
    if not snap.exists():
        snap.write_bytes(data)
print(f'patch files={len(rels)} lines={len(patch.splitlines())} gen_wip_excluded=yes')
PY
git -C "$REPO" worktree add --detach "$WT" HEAD >>"$LOG" 2>&1
CREATED=1
git -C "$WT" apply "$ROOT/p129.patch" >>"$LOG" 2>&1
git -C "$WT" diff --check >"$ROOT/diff-check.txt" 2>&1
git -C "$REPO" show HEAD:crates/rscel-cli/src/api.rs >"$ROOT/api-before.rs"
cp "$WT/crates/rscel-cli/src/api.rs" "$ROOT/api-after.rs"
python - "$ROOT" <<'PY'
from pathlib import Path
import sys
root = Path(sys.argv[1])
MARK = b"VM" + b"share"
before = MARK in (root / 'api-before.rs').read_bytes()
after = MARK in (root / 'api-after.rs').read_bytes()
assert before and not after, (before, after)
print('source_leak before=1 after=0')
PY
python - "$REPO" "$ROOT" <<'PY'
from pathlib import Path
import sys
repo, root = map(Path, sys.argv[1:3])
text = (repo / 'scripts/publish.sh').read_text(encoding='utf-8')
start = text.index('scrub_dist() {')
end = text.index('\n}\n\nhealth()', start) + 2
function = text[start:end]
(root / 'scrub.sh').write_text('#!/usr/bin/env bash\nset -euo pipefail\nDIST="$1"\n' + function + '\nscrub_dist\n', encoding='utf-8', newline='\n')
for arm in ('before', 'after'):
    dist = root / f'scrub-{arm}'
    target = dist / 'crates/rscel-cli/src/api.rs'
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_bytes((root / f'api-{arm}.rs').read_bytes())
PY
(cd "$ROOT" && bash scrub.sh scrub-before) >"$ROOT/scrub-before.log" 2>&1
(cd "$ROOT" && bash scrub.sh scrub-after) >"$ROOT/scrub-after.log" 2>&1
python - "$ROOT" <<'PY'
from pathlib import Path
import sys
root = Path(sys.argv[1])
before = (root / 'scrub-before.log').read_bytes().decode('gbk')
after = (root / 'scrub-after.log').read_bytes().decode('gbk')
assert '脱敏合计：2 处 / 1 个文件' in before, before
assert '脱敏合计：0 处 / 0 个文件' in after, after
print('scrub_before=2 scrub_after=0')
PY
python - "$ROOT" <<'PY'
from pathlib import Path
import re
import sys
root = Path(sys.argv[1]) / 'scrub-after'
pattern = re.compile(
    "VM" + "share" + "|rust" + "程序集合" + "|U" + "sers" + "|/home/[a-" + "z0-9]", re.I
)
left = []
for path in root.rglob('*'):
    if path.is_file() and path.name not in {'publish.sh', 'watchdog.sh'}:
        text = path.read_text(encoding='utf-8')
        if pattern.search(text):
            left.append(str(path))
assert not left, left
print('scrub_after_residual=0')
PY
log 'source_leak before=1 after=0 scrub_before=2 scrub_after=0'
set +e
(cd "$WT" && cargo test --workspace --no-fail-fast) >"$ROOT/gate-test.log" 2>&1
TEST_RC=$?
set -e
[[ "$TEST_RC" == 0 ]] || { tail -80 "$ROOT/gate-test.log"; exit "$TEST_RC"; }
python - "$ROOT/gate-test.log" <<'PY'
import re
import sys
text = open(sys.argv[1], encoding='utf-8', errors='replace').read()
rows = [tuple(map(int, m)) for m in re.findall(r'test result: ok\. (\d+) passed; (\d+) failed; (\d+) ignored', text)]
passed = sum(r[0] for r in rows)
failed = sum(r[1] for r in rows)
ignored = sum(r[2] for r in rows)
print('tests passed=%d failed=%d ignored=%d targets=%d' % (passed, failed, ignored, len(rows)))
assert len(rows) == 43, len(rows)
assert passed >= 909, rows
assert failed == ignored == 0, rows
PY
log "test passed=$(python -c "import re,sys; t=open(sys.argv[1],encoding='utf-8',errors='replace').read(); print(sum(map(int,re.findall(r'test result: ok\\. (\\d+) passed',t))))" "$ROOT/gate-test.log") failed=0 ignored=0 targets=43"
set +e
(cd "$WT" && cargo clippy --workspace --all-targets -- -D warnings) >"$ROOT/gate-clippy.log" 2>&1
CLIPPY_RC=$?
set -e
WARNINGS=$(grep -c '^warning:' "$ROOT/gate-clippy.log" || true)
[[ "$CLIPPY_RC" == 0 && "$WARNINGS" == 0 ]] || { tail -80 "$ROOT/gate-clippy.log"; exit 1; }
log 'clippy rc=0 warnings=0'
if grep -rnE "todo!|unimplemented!|#\[ignore\]|故意为空" "$WT/crates/" --include='*.rs' >"$ROOT/placeholders.txt"; then
  cat "$ROOT/placeholders.txt"
  exit 1
fi
log 'placeholder scan hits=0'
(cd "$WT" && bash scripts/publish.sh --check) >"$ROOT/publish-check.log" 2>&1
mkdir -p "$ROOT/e2e"
set +e
(
  set -e
  cd "$WT"
  cargo build --bin rscel
  BIN="$WT/target/debug/rscel.exe"
  "$BIN" build crates/rscel-gen/examples/factorial_loop.rscel -o "$ROOT/e2e/factorial.exe" --no-cache
  "$ROOT/e2e/factorial.exe"
  "$BIN" build crates/rscel-gen/examples/jump_and_worker.rscel -o "$ROOT/e2e/jump.exe" --no-cache
  "$ROOT/e2e/jump.exe"
) >"$ROOT/e2e.log" 2>&1
E2E_RC=$?
set -e
[[ "$E2E_RC" == 0 ]] || { tail -80 "$ROOT/e2e.log"; exit "$E2E_RC"; }
tr -d '\r' <"$ROOT/e2e.log" | grep -x '120' >/dev/null
tr -d '\r' <"$ROOT/e2e.log" | sed 's/ *$//' | grep -x 'total= 12' >/dev/null
log 'e2e factorial_loop=120 jump_and_worker=total= 12'
python - "$REPO" "$ROOT" <<'PY'
from pathlib import Path
import sys
repo, root = map(Path, sys.argv[1:3])
for rel in ('crates/rscel-gen/src/codegen.rs', 'crates/rscel-gen/tests/gen_smoke.rs'):
    snap = root / ('pre-' + rel.replace('/', '__'))
    assert (repo / rel).read_bytes() == snap.read_bytes(), f'WIP 被改写：{rel}'
print('wip_hashes=unchanged')
PY
printf 'tests passed>=909 failed=0 ignored=0 targets=43\nclippy rc=0 warnings=0\nplaceholders=0\nfactorial_loop=120\njump_and_worker=total= 12\nsource_leak before=1 after=0\nscrub_before=2 scrub_after=0\npublish_check=passed\ndiff_check=clean\nwip_hashes=unchanged\ncmp=not_required reason=no_gen_change\n' | tee "$ROOT/summary.txt"
