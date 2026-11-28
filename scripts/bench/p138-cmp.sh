#!/usr/bin/env bash
set -euo pipefail
REPO="$(cd "$(dirname "$0")/../.." && pwd)"
WT="$REPO/target/wt-p138-cmp-before"
ROOT="$REPO/target/scratch/batch-p138-cmp"
LOG="$REPO/logs/p138_cmp.log"
if [[ "${1:-}" != "--apply" || $# != 1 ]]; then
  echo '干跑（零写入）：从 HEAD 建改前臂，与当前 P1-38③ WIP 树逐字节比较 11 份语料 × 6 路。'
  echo '工作树由同一脚本的 EXIT trap 创建并移除；预期仅 blocktail 的 build 文本/.rs/.map.json 三格有判据差异。'
  exit 0
fi
[[ ! -f "$REPO/Lock" ]] || { echo '检测到 Lock，本轮零写入退出'; exit 10; }
RUNNING=$(powershell -NoProfile -Command '$p=@(Get-Process cargo,rustc,rscel -ErrorAction SilentlyContinue); Write-Output $p.Count' | tr -d '\r')
[[ "$RUNNING" == 0 ]] || { echo "cargo/rustc/rscel 仍在运行（$RUNNING）" >&2; exit 75; }
if git -C "$REPO" worktree list --porcelain | grep -Fq "worktree $(cygpath -m "$WT")"; then
  echo "隔离工作树已存在，拒绝覆盖：$WT" >&2; exit 66
fi
[[ ! -e "$WT" ]] || { echo "隔离路径已存在，拒绝覆盖：$WT" >&2; exit 66; }
mkdir -p "$REPO/logs" "$ROOT"
log() { printf '%s %s\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$*" >> "$LOG"; }
CODEGEN="$REPO/crates/rscel-gen/src/codegen.rs"
SMOKE="$REPO/crates/rscel-gen/tests/gen_smoke.rs"
CODEGEN_SHA=$(sha1sum "$CODEGEN" | cut -d' ' -f1)
SMOKE_SHA=$(sha1sum "$SMOKE" | cut -d' ' -f1)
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
  exit "$rc"
}
trap cleanup EXIT
log "apply begin head=$(git -C "$REPO" rev-parse HEAD) running=$RUNNING codegen_sha1=$CODEGEN_SHA smoke_sha1=$SMOKE_SHA"
git -C "$REPO" worktree add --detach "$WT" HEAD >>"$LOG" 2>&1
CREATED=1
(cd "$WT" && cargo build --bin rscel) >"$ROOT/build-before.log" 2>&1
cp "$WT/target/debug/rscel.exe" "$ROOT/rscel-before.exe"
(cd "$REPO" && cargo build --bin rscel) >"$ROOT/build-after.log" 2>&1
cp "$REPO/target/debug/rscel.exe" "$ROOT/rscel-after.exe"
log "before sha1=$(sha1sum "$ROOT/rscel-before.exe" | cut -d' ' -f1) after sha1=$(sha1sum "$ROOT/rscel-after.exe" | cut -d' ' -f1)"
bash "$REPO/scripts/bench/cmp6.sh" --apply --tag batch-p138-cmp \
  --before "$ROOT/rscel-before.exe" --after "$ROOT/rscel-after.exe" >"$ROOT/cmp6.log" 2>&1
grep -Fq 'rows=66 diffs=3' "$ROOT/cmp6.log"
grep -Fq 'loop_sum_blocktail.rs' "$ROOT/cmp6.log"
grep -Fq 'loop_sum_blocktail.map.json' "$ROOT/cmp6.log"
python - "$ROOT" <<'PY' | tee "$ROOT/verify.txt"
from pathlib import Path
import subprocess
import sys
root = Path(sys.argv[1])
diff_line = next(line for line in (root / 'cmp6.log').read_text(encoding='utf-8').splitlines() if line.startswith('rows='))
assert diff_line == 'rows=66 diffs=3', diff_line
changed = next(line for line in (root / 'cmp6.log').read_text(encoding='utf-8').splitlines() if line.startswith('逐字节不同的格子:'))
assert changed.split(':', 1)[1].split() == ['loop_sum_blocktail.build.txt', 'loop_sum_blocktail.rs', 'loop_sum_blocktail.map.json'], changed
for arm in ('before', 'after'):
    builds = list((root / f'cmp-{arm}').glob('*.build.txt'))
    assert len(builds) == 11, (arm, len(builds))
    for path in builds:
        assert path.read_text(encoding='utf-8').splitlines()[-1] == 'rc=0', (arm, path)

def run(binary):
    proc = subprocess.run([str(binary)], cwd=root, capture_output=True, text=True, check=False)
    lines = proc.stdout.splitlines()
    checksum = [line for line in lines if line.startswith('checksum=')]
    elapsed = [line for line in lines if line.startswith('elapsed_ns=')]
    assert proc.returncode == 0, (binary, proc.returncode, proc.stderr)
    assert len(checksum) == 1 and len(elapsed) == 1, (binary, lines)
    return checksum[0]

before = run(root / 'cmp-before/loop_sum_blocktail.exe')
after = run(root / 'cmp-after/loop_sum_blocktail.exe')
assert before == after == 'checksum=499999999500000000', (before, after)
print(diff_line)
print(changed)
print(f'blocktail before/after rc=0 checksum=499999999500000000 elapsed_excluded=true')
PY
[[ "$(sha1sum "$CODEGEN" | cut -d' ' -f1)" == "$CODEGEN_SHA" ]]
[[ "$(sha1sum "$SMOKE" | cut -d' ' -f1)" == "$SMOKE_SHA" ]]
printf 'rows=66 diffs=3\nchanged=loop_sum_blocktail.build.txt,loop_sum_blocktail.rs,loop_sum_blocktail.map.json\nbuild_rc=0\nblocktail_rc=0 checksum=499999999500000000 elapsed_excluded=true\nwip_hashes=unchanged\n' >"$ROOT/summary.txt"
log 'cmp verified rows=66 diffs=3 changed=blocktail build+rs+map blocktail_rc=0 wip_hashes=unchanged'
