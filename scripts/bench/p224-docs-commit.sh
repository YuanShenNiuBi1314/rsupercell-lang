#!/usr/bin/env bash
# P2-㉔ 文档笔：只暂存关闭记录、顺位与经验条目；默认干跑。
set -euo pipefail
REPO="$(cd "$(dirname "$0")/../.." && pwd)"
LOG="$REPO/logs/p224_docs_commit.log"
MSG="$REPO/target/scratch/msg.txt"
APPLY=0
FILES=(docs/05-迭代待办.md docs/12-经验库.md scripts/bench/p224-docs-commit.sh)
while [[ $# -gt 0 ]]; do
  case "$1" in
    --apply) APPLY=1; shift ;;
    *) echo "未知参数：$1" >&2; exit 64 ;;
  esac
done
if [[ "$APPLY" != 1 ]]; then
  echo "干跑（零写入）：只暂存 ${#FILES[@]} 个文档笔文件，用 $MSG 创建提交。"
  printf '  %s\n' "${FILES[@]}"
  exit 0
fi
[[ ! -f "$REPO/Lock" ]] || { echo "检测到 Lock，本班次放弃，等下一次调度"; exit 10; }
[[ -f "$MSG" ]] || { echo "缺少提交信息：$MSG" >&2; exit 66; }
for f in "${FILES[@]}"; do [[ -f "$REPO/$f" ]] || { echo "缺少本批文件：$f" >&2; exit 66; }; done
mkdir -p "$REPO/logs"
log() { printf '%s %s\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$*" >>"$LOG"; }
EXPECTED=$(printf '%s\n' "${FILES[@]}" | sort)
STAGED_BEFORE=$(git -C "$REPO" -c core.quotePath=false diff --cached --name-only | sort)
if [[ -n "$STAGED_BEFORE" && "$STAGED_BEFORE" != "$EXPECTED" ]]; then
  log '暂存区含本批之外文件，拒绝提交'
  echo '暂存区含本批之外文件，拒绝混入其他写者' >&2
  exit 66
fi
git -C "$REPO" add -- "${FILES[@]}"
ACTUAL=$(git -C "$REPO" -c core.quotePath=false diff --cached --name-only | sort)
[[ "$ACTUAL" == "$EXPECTED" ]] || { log '暂存文件集合不符'; echo '暂存文件集合不符' >&2; exit 66; }
git -C "$REPO" diff --cached --check
if git -C "$REPO" diff --cached --quiet; then
  log '没有暂存改动，幂等空操作'
  echo '没有暂存改动'
  exit 0
fi
log "commit begin head=$(git -C "$REPO" rev-parse HEAD) files=${#FILES[@]}"
set +e
git -C "$REPO" commit -F "$MSG"
rc=$?
set -e
log "commit rc=$rc"
[[ "$rc" == 0 ]] || exit "$rc"
git -C "$REPO" rev-parse HEAD >>"$LOG"
echo "commit OK: $(git -C "$REPO" rev-parse --short HEAD)"
