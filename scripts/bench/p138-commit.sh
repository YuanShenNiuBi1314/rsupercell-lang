#!/usr/bin/env bash
set -euo pipefail
REPO="$(cd "$(dirname "$0")/../.." && pwd)"
LOG="$REPO/logs/p138_commit.log"
MODE="${1:-}"
if [[ "$MODE" != code && "$MODE" != docs && "$MODE" != tools && "$MODE" != notes ]]; then
  echo '用法：bash scripts/bench/p138-commit.sh {code|docs|tools|notes} [--apply]' >&2
  exit 64
fi
if [[ "${2:-}" != --apply || $# != 2 ]]; then
  echo "干跑（零写入）：${MODE} 提交只暂存声明文件，拒绝已有暂存区，提交后核对 numstat 与 WIP 留存。"
  exit 0
fi
[[ ! -f "$REPO/Lock" ]] || { echo '检测到 Lock，本轮零写入退出'; exit 10; }
if [[ "$MODE" == code ]]; then
  SUBJECT='fix(check): E010 点名非出口尾句形状'
  PREFIX='fix(check):'
  FILES=(
    crates/rscel-check/src/converge.rs
    crates/rscel-check/tests/converge_test.rs
    crates/rscel-cli/tests/cli_smoke.rs
    docs/02-Rscel语言规范.md
    scripts/bench/ab.sh
    scripts/bench/cmp6.sh
    scripts/bench/p138-stage0.sh
    scripts/bench/p138-cmp.sh
    scripts/bench/p227-gates.sh
    scripts/bench/p138-final-gates.sh
    scripts/bench/p138-commit.sh
  )
elif [[ "$MODE" == docs ]]; then
  SUBJECT='docs(05,06,12): 记账 P2-㉗ 与块尾烟测'
  PREFIX='docs(05,06,12):'
  FILES=(docs/05-迭代待办.md docs/06-控制变量实验.md docs/12-经验库.md)
elif [[ "$MODE" == tools ]]; then
  SUBJECT='fix(bench): 让批次门禁与提交脚本可重复运行'
  PREFIX='fix(bench):'
  FILES=(scripts/bench/p227-gates.sh scripts/bench/p138-commit.sh)
else
  SUBJECT='docs(12): 记账批次脚本幂等收口'
  PREFIX='docs(12):'
  FILES=(docs/12-经验库.md scripts/bench/p138-commit.sh)
fi
HISTORY=$(git -C "$REPO" log -20 --format=%s)
if [[ "$HISTORY" == *"$SUBJECT"* ]]; then
  echo "幂等零写入跳过：最近 20 笔已含 $SUBJECT"
  exit 0
fi
git -C "$REPO" diff --cached --quiet || { echo '暂存区已有其他改动，拒绝提交' >&2; exit 66; }
for file in "${FILES[@]}"; do
  [[ -f "$REPO/$file" ]] || { echo "缺文件：$file" >&2; exit 66; }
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
log "apply mode=$MODE subject=$SUBJECT codegen_sha1=$CODEGEN_SHA smoke_sha1=$SMOKE_SHA"
git -C "$REPO" add -- "${FILES[@]}"
python - "$REPO" "$MODE" "${FILES[@]}" <<'PY'
from pathlib import Path
import subprocess
import sys
repo, mode = sys.argv[1:3]
expected = set(sys.argv[3:])
raw = subprocess.check_output(['git', '-C', repo, 'diff', '--cached', '--name-only', '-z'])
actual_list = [item.decode('utf-8') for item in raw.split(b'\0') if item]
actual = set(actual_list)
assert len(actual_list) == len(actual), actual_list
assert actual and actual <= expected, (sorted(actual), sorted(expected - actual))
assert 'crates/rscel-gen/src/codegen.rs' not in actual
assert 'crates/rscel-gen/tests/gen_smoke.rs' not in actual
print('staged files=%d declared_subset=yes' % len(actual))
PY
git -C "$REPO" diff --cached --check
git -C "$REPO" commit -F "$MSG" >>"$LOG" 2>&1
[[ "$(sha1sum "$CODEGEN" | cut -d' ' -f1)" == "$CODEGEN_SHA" ]]
[[ "$(sha1sum "$SMOKE" | cut -d' ' -f1)" == "$SMOKE_SHA" ]]
python - "$REPO" <<'PY'
import subprocess
import sys
repo = sys.argv[1]
for rel, markers in {
    'crates/rscel-gen/src/codegen.rs': ('expansion_tail_ok', 'expansion_stmt_count'),
    'crates/rscel-gen/tests/gen_smoke.rs': ('block_tail_hot_cell_is_expanded', 'nested_block_tail_hot_cell_is_expanded'),
}.items():
    text = subprocess.check_output(['git', '-C', repo, 'show', f'HEAD:{rel}']).decode('utf-8')
    assert all(marker not in text for marker in markers), rel
print('HEAD excludes P1-38③ generator WIP; worktree WIP hashes unchanged')
PY
git -C "$REPO" show --numstat --oneline HEAD
git -C "$REPO" status --short
log "commit done hash=$(git -C "$REPO" rev-parse HEAD) wip_hashes=unchanged"
