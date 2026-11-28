#!/usr/bin/env bash
set -euo pipefail
REPO="$(cd "$(dirname "$0")/../.." && pwd)"
ROOT="$REPO/target/scratch/batch-p129"
LOG="$REPO/logs/p129_commit.log"
MSG="$REPO/target/scratch/msg.txt"
MODE="${1:-}"
if [[ "$MODE" != code && "$MODE" != docs-patch && "$MODE" != docs ]]; then
  echo '用法：bash scripts/bench/p129-commit.sh {code|docs-patch|docs} [--apply]' >&2
  exit 64
fi
if [[ "${2:-}" != --apply || $# != 2 ]]; then
  echo "干跑（零写入）：${MODE} 只处理声明文件，拒绝已有暂存区，并核验生成器 WIP 留存。"
  exit 0
fi
[[ ! -f "$REPO/Lock" ]] || { echo '检测到 Lock，本轮零写入退出'; exit 10; }
HISTORY=$(git -C "$REPO" log -30 --format=%s)
CODE_SUBJECT='fix(cli): 清理保存根目录的本机路径示例'
DOCS_SUBJECT='docs(05,06,12): 记账 P1-29 与阶段零复跑'
if [[ "$MODE" == code && "$HISTORY" == *"$CODE_SUBJECT"* ]]; then
  echo '代码提交已完成，幂等零写入跳过'
  exit 0
fi
if [[ "$MODE" == docs && "$HISTORY" == *"$DOCS_SUBJECT"* ]]; then
  echo '记账提交已完成，幂等零写入跳过'
  exit 0
fi
RUNNING=$(powershell -NoProfile -Command '$p=@(Get-Process cargo,rustc,rscel -ErrorAction SilentlyContinue); Write-Output $p.Count' | tr -d '\r')
[[ "$RUNNING" == 0 ]] || { echo "cargo/rustc/rscel 仍在运行（$RUNNING）" >&2; exit 75; }
git -C "$REPO" diff --cached --quiet || { echo '暂存区已有其他改动，拒绝提交' >&2; exit 66; }
mkdir -p "$REPO/logs"
log() { printf '%s %s\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$*" >> "$LOG"; }
python - "$REPO" "$ROOT" <<'PY'
from pathlib import Path
import sys
repo, root = map(Path, sys.argv[1:3])
for rel in ('crates/rscel-gen/src/codegen.rs', 'crates/rscel-gen/tests/gen_smoke.rs'):
    snap = root / ('pre-' + rel.replace('/', '__'))
    assert (repo / rel).read_bytes() == snap.read_bytes(), f'WIP 被改写：{rel}'
print('wip_hashes=unchanged')
PY
if [[ "$MODE" == code ]]; then
  [[ -f "$ROOT/summary.txt" ]] || { echo '缺少隔离门禁摘要' >&2; exit 66; }
  grep -Fxq 'tests passed>=909 failed=0 ignored=0 targets=43' "$ROOT/summary.txt"
  grep -Fxq 'clippy rc=0 warnings=0' "$ROOT/summary.txt"
  grep -Fxq 'placeholders=0' "$ROOT/summary.txt"
  grep -Fxq 'factorial_loop=120' "$ROOT/summary.txt"
  grep -Fxq 'jump_and_worker=total= 12' "$ROOT/summary.txt"
  grep -Fxq 'source_leak before=1 after=0' "$ROOT/summary.txt"
  grep -Fxq 'scrub_before=2 scrub_after=0' "$ROOT/summary.txt"
  [[ -f "$MSG" ]] || { echo '缺少提交信息 target/scratch/msg.txt' >&2; exit 66; }
  python - "$MSG" <<'PY'
from pathlib import Path
import sys
first = Path(sys.argv[1]).read_text(encoding='utf-8').splitlines()[0]
assert first == 'fix(cli): 清理保存根目录的本机路径示例', first
PY
  FILES=(
    crates/rscel-cli/src/api.rs
    scripts/bench/p138-stage0.sh
    scripts/bench/p129-gates.sh
    scripts/bench/p129-commit.sh
  )
  log "apply mode=code subject=$CODE_SUBJECT"
  git -C "$REPO" add -- "${FILES[@]}"
  python - "$REPO" "${FILES[@]}" <<'PY'
import subprocess
import sys
repo = sys.argv[1]
expected = set(sys.argv[2:])
raw = subprocess.check_output(['git', '-C', repo, 'diff', '--cached', '--name-only', '-z'])
actual = {item.decode('utf-8') for item in raw.split(b'\0') if item}
assert actual == expected, (sorted(actual), sorted(expected))
assert 'crates/rscel-gen/src/codegen.rs' not in actual
assert 'crates/rscel-gen/tests/gen_smoke.rs' not in actual
print(f'staged files={len(actual)} exact_set=yes')
PY
  git -C "$REPO" diff --cached --check
  git -C "$REPO" commit -F "$MSG" >>"$LOG" 2>&1
  python - "$REPO" <<'PY'
import subprocess
import sys
repo = sys.argv[1]
api = subprocess.check_output(['git', '-C', repo, 'show', 'HEAD:crates/rscel-cli/src/api.rs']).decode('utf-8')
stage = subprocess.check_output(['git', '-C', repo, 'show', 'HEAD:scripts/bench/p138-stage0.sh']).decode('utf-8')
assert '仓库根，而不是文档旁边' in api
assert 'checksum=1249999975000000 performance=not_measured' in stage
PY
  if git -C "$REPO" grep -E 'expansion_tail_ok|expansion_stmt_count|block_tail_hot_cell_is_expanded' HEAD -- crates/rscel-gen/src/codegen.rs crates/rscel-gen/tests/gen_smoke.rs >/dev/null; then
    echo 'HEAD 混入 P1-38③ 生成器 WIP' >&2
    exit 1
  fi
  log "commit done hash=$(git -C "$REPO" rev-parse HEAD) wip_preserved=1"
elif [[ "$MODE" == docs-patch ]]; then
  [[ "$HISTORY" == *"$CODE_SUBJECT"* ]] || { echo '代码提交尚未完成' >&2; exit 66; }
  python - "$REPO" "$ROOT" <<'PY'
from pathlib import Path
import difflib
import sys
repo, root = map(Path, sys.argv[1:3])
markers = {
    'docs/05-迭代待办.md': ('P1-29', '下一批的顺位'),
    'docs/06-控制变量实验.md': ('阶段 0', '1249999975000000'),
    'docs/12-经验库.md': ('L-34', 'p138-stage0.sh'),
}
patches = []
for rel, required in markers.items():
    before = (root / ('pre-' + rel.replace('/', '__'))).read_bytes().decode('utf-8').replace('\r\n', '\n')
    after = (repo / rel).read_bytes().decode('utf-8').replace('\r\n', '\n')
    assert before != after, rel
    assert all(marker in after for marker in required), (rel, required)
    patch = ''.join(difflib.unified_diff(before.splitlines(True), after.splitlines(True), fromfile=f'a/{rel}', tofile=f'b/{rel}'))
    assert patch, rel
    patches.append(patch)
(root / 'p129-docs.patch').write_text(''.join(patches), encoding='utf-8', newline='\n')
print('docs_patch files=3 prepared=yes')
PY
  log 'docs patch prepared files=3'
  git -C "$REPO" diff --numstat -- docs/05-迭代待办.md docs/06-控制变量实验.md docs/12-经验库.md
else
  [[ "$HISTORY" == *"$CODE_SUBJECT"* ]] || { echo '代码提交尚未完成' >&2; exit 66; }
  [[ -f "$ROOT/p129-docs.patch" ]] || { echo '缺少 docs 补丁，先跑 docs-patch --apply' >&2; exit 66; }
  [[ -f "$MSG" ]] || { echo '缺少提交信息 target/scratch/msg.txt' >&2; exit 66; }
  python - "$MSG" <<'PY'
from pathlib import Path
import sys
first = Path(sys.argv[1]).read_text(encoding='utf-8').splitlines()[0]
assert first == 'docs(05,06,12): 记账 P1-29 与阶段零复跑', first
PY
  FILES=(docs/05-迭代待办.md docs/06-控制变量实验.md docs/12-经验库.md)
  log "apply mode=docs subject=$DOCS_SUBJECT"
  git -C "$REPO" apply --cached "$ROOT/p129-docs.patch" >>"$LOG" 2>&1
  python - "$REPO" "${FILES[@]}" <<'PY'
import subprocess
import sys
repo = sys.argv[1]
expected = set(sys.argv[2:])
raw = subprocess.check_output(['git', '-C', repo, 'diff', '--cached', '--name-only', '-z'])
actual = {item.decode('utf-8') for item in raw.split(b'\0') if item}
assert actual == expected, (sorted(actual), sorted(expected))
print(f'staged files={len(actual)} exact_set=yes')
PY
  git -C "$REPO" diff --cached --check
  git -C "$REPO" commit -F "$MSG" >>"$LOG" 2>&1
  log "commit done hash=$(git -C "$REPO" rev-parse HEAD) wip_preserved=1"
fi
git -C "$REPO" show --numstat --oneline HEAD
git -C "$REPO" status --short
