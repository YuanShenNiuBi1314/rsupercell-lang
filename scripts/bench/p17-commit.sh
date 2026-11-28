#!/usr/bin/env bash
set -euo pipefail
REPO="$(cd "$(dirname "$0")/../.." && pwd)"
ROOT="$REPO/target/scratch/batch-p17"
LOG="$REPO/logs/p17_commit.log"
MODE="${1:-}"
if [[ "$MODE" != code && "$MODE" != docs ]]; then
  echo '用法：bash scripts/bench/p17-commit.sh {code|docs} [--apply]' >&2
  exit 64
fi
if [[ "${2:-}" != --apply || $# != 2 ]]; then
  echo "干跑（零写入）：${MODE} 提交只暂存声明文件，拒绝已有暂存区，提交后核对 numstat、文件集合与 WIP 留存。"
  exit 0
fi
[[ ! -f "$REPO/Lock" ]] || { echo '检测到 Lock，本轮零写入退出'; exit 10; }
DEADLINE=$((SECONDS + 600))
while :; do
  RUNNING=$(powershell -NoProfile -Command '$p=@(Get-Process cargo,rustc,rscel -ErrorAction SilentlyContinue); Write-Output $p.Count' | tr -d '\r')
  [[ "$RUNNING" == 0 ]] && break
  (( SECONDS < DEADLINE )) || { echo "cargo/rustc/rscel 仍在运行（$RUNNING），等待超时" >&2; exit 75; }
  sleep 2
done
[[ "$(git -C "$REPO" branch --show-current)" != main ]] || { echo '拒绝在 main 提交' >&2; exit 66; }
if [[ "$MODE" == code ]]; then
  SUBJECT='fix(check): Frozen 绑定可读且 let 分发后冻结'
  PREFIX='fix(check):'
  FILES=(
    crates/rscel-check/src/ownership.rs
    crates/rscel-check/tests/frozen_move_test.rs
    docs/02-Rscel语言规范.md
    README.md
    scripts/bench/p17-gates.sh
    scripts/bench/p17-commit.sh
  )
else
  SUBJECT='docs(05): 记账 P1-7(a) Frozen 读取语义'
  PREFIX='docs(05):'
  FILES=(docs/05-迭代待办.md)
fi
HISTORY=$(git -C "$REPO" log -20 --format=%s)
if [[ "$HISTORY" == *"$SUBJECT"* ]]; then
  echo "幂等零写入跳过：最近 20 笔已含 $SUBJECT"
  exit 0
fi
[[ -f "$ROOT/summary.txt" ]] || { echo '缺隔离门禁 summary' >&2; exit 66; }
for marker in 'probe red=5' 'probe green=18' 'tests passed=915 failed=0 ignored=0 targets=43' 'clippy rc=0 warnings=0' 'placeholders=0' 'factorial_loop=120' 'jump_and_worker=total= 12' 'wip_hashes=unchanged'; do
  grep -Fxq "$marker" "$ROOT/summary.txt" || { echo "门禁缺标记：$marker" >&2; exit 66; }
done
MSG="$REPO/target/scratch/msg.txt"
[[ -f "$MSG" ]] || { echo '缺提交信息文件 target/scratch/msg.txt' >&2; exit 66; }
python - "$MSG" "$PREFIX" <<'PY'
from pathlib import Path
import sys
first = Path(sys.argv[1]).read_text(encoding='utf-8').splitlines()[0]
assert first.startswith(sys.argv[2]), first
print('commit message prefix=ok')
PY
mkdir -p "$REPO/logs"
log() { printf '%s %s\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$*" >> "$LOG"; }
CODEGEN="$REPO/crates/rscel-gen/src/codegen.rs"
SMOKE="$REPO/crates/rscel-gen/tests/gen_smoke.rs"
CODEGEN_SHA=$(sha1sum "$CODEGEN" | cut -d' ' -f1)
SMOKE_SHA=$(sha1sum "$SMOKE" | cut -d' ' -f1)
[[ "$CODEGEN_SHA" == f124381f558beb0dbd215538ecc90e011608edbf ]]
[[ "$SMOKE_SHA" == 7f079c8e564c9a7bea3d8b23233a92f748dc8536 ]]
if [[ "$MODE" == code ]]; then
  [[ -f "$ROOT/source-sha.txt" ]] || { echo '缺门禁源文件指纹' >&2; exit 66; }
  [[ -f "$ROOT/docs05-base.md" ]] || { echo '缺 docs/05 基线快照' >&2; exit 66; }
  git -C "$REPO" diff --quiet -- docs/05-迭代待办.md || { echo 'docs/05 已有未提交改动，拒绝混入' >&2; exit 66; }
  git -C "$REPO" show HEAD:docs/05-迭代待办.md >"$ROOT/docs05-head.md"
  cmp "$ROOT/docs05-base.md" "$ROOT/docs05-head.md" || { echo '门禁后 HEAD 的 docs/05 已变化，拒绝覆盖' >&2; exit 66; }
  python - "$REPO" "$ROOT/source-sha.txt" "${FILES[@]:0:4}" <<'PY'
from pathlib import Path
import hashlib
import sys
repo = Path(sys.argv[1])
expected = [line.split()[0] for line in Path(sys.argv[2]).read_text(encoding='utf-8').splitlines()]
actual = []
for rel in sys.argv[3:]:
    data = (repo / rel).read_bytes()
    assert b'\r\n' not in data, rel
    actual.append(hashlib.sha1(data).hexdigest())
assert actual == expected, (actual, expected)
print('gate source hashes=unchanged')
PY
else
  BASE="$ROOT/docs05-base.md"
  [[ -f "$BASE" ]] || { echo '缺 docs/05 基线快照' >&2; exit 66; }
  git -C "$REPO" show HEAD:docs/05-迭代待办.md >"$ROOT/docs05-head.md"
  cmp "$BASE" "$ROOT/docs05-head.md" || { echo '门禁后 HEAD 的 docs/05 已变化，拒绝覆盖' >&2; exit 66; }
fi
git -C "$REPO" diff --cached --quiet || { echo '暂存区已有其他改动，拒绝提交' >&2; exit 66; }
for file in "${FILES[@]}"; do
  [[ -f "$REPO/$file" ]] || { echo "缺文件：$file" >&2; exit 66; }
done
log "apply begin mode=$MODE subject=$SUBJECT head=$(git -C "$REPO" rev-parse HEAD) running=$RUNNING"
git -C "$REPO" diff --numstat -- "${FILES[@]}" >"$ROOT/numstat-before-$MODE.txt"
cat "$ROOT/numstat-before-$MODE.txt"
git -C "$REPO" add -- "${FILES[@]}"
python - "$REPO" "${FILES[@]}" <<'PY'
import subprocess
import sys
repo = sys.argv[1]
expected = set(sys.argv[2:])
raw = subprocess.check_output(['git', '-C', repo, 'diff', '--cached', '--name-only', '-z'])
items = [x.decode('utf-8') for x in raw.split(b'\0') if x]
actual = set(items)
assert len(items) == len(actual), items
assert actual == expected, (sorted(actual), sorted(expected))
assert 'crates/rscel-gen/src/codegen.rs' not in actual
assert 'crates/rscel-gen/tests/gen_smoke.rs' not in actual
assert not any(x.startswith('target/') or x == 'Lock' for x in actual)
print('staged files=%d declared_set=exact' % len(actual))
PY
git -C "$REPO" diff --cached --check
git -C "$REPO" commit -F "$MSG" >>"$LOG" 2>&1
[[ "$(sha1sum "$CODEGEN" | cut -d' ' -f1)" == "$CODEGEN_SHA" ]]
[[ "$(sha1sum "$SMOKE" | cut -d' ' -f1)" == "$SMOKE_SHA" ]]
python - "$REPO" "${FILES[@]}" <<'PY'
import subprocess
import sys
repo = sys.argv[1]
expected = set(sys.argv[2:])
raw = subprocess.check_output(['git', '-C', repo, 'show', '--format=', '--name-only', '-z', 'HEAD'])
items = [x.decode('utf-8') for x in raw.split(b'\0') if x]
assert set(items) == expected, (sorted(items), sorted(expected))
for rel in ('crates/rscel-gen/src/codegen.rs', 'crates/rscel-gen/tests/gen_smoke.rs'):
    text = subprocess.check_output(['git', '-C', repo, 'show', f'HEAD:{rel}']).decode('utf-8')
    if rel.endswith('codegen.rs'):
        assert 'expansion_tail_ok' not in text and 'expansion_stmt_count' not in text
    else:
        assert 'block_tail_hot_cell_is_expanded' not in text and 'nested_block_tail_hot_cell_is_expanded' not in text
print('HEAD files=exact generator_wip=excluded')
PY
git -C "$REPO" show --numstat --oneline HEAD
git -C "$REPO" status --short
log "commit done mode=$MODE hash=$(git -C "$REPO" rev-parse HEAD) wip_hashes=unchanged"
