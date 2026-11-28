#!/usr/bin/env bash
# 建/拆「改前臂」二进制：在 HEAD 的独立 worktree 里现编一个 rscel.exe 存档，供两臂逐字比对。
#
# 为什么必须是脚本而不是手敲：`git worktree add/remove/prune` 会改仓库的 git 状态
# （批次 prompt 第 0 条 A 点名的一类），所以这里默认**干跑**、`--apply` 才真做，
# 动作与结果追加进 logs/before_arm.log，收尾用 `--cleanup` 显式拆掉并核验。
#
# 用法：
#   bash scripts/bench/before_arm.sh --apply --tag p127b --out target/scratch/batch-p127b/before_rscel.exe
#   bash scripts/bench/before_arm.sh --cleanup --tag p127b
#
# 幂等：worktree 已在册就复用（不重复 add）；重复 --apply 只会让 cargo 增量重编，
# 存档二进制被同一份内容覆盖；重复 --cleanup 对不存在的 worktree 是空操作。
set -uo pipefail

# 仓库根由脚本自身位置推导：写死本机路径既会被发布体检拦下，也会在换机器或换目录时静默失效
REPO="$(cd "$(dirname "$0")/../.." && pwd)"
LOG=$REPO/logs/before_arm.log
APPLY=0
ACTION=apply
TAG=""
OUT=""
REV=HEAD

while [ $# -gt 0 ]; do
  case "$1" in
    --apply) APPLY=1; shift ;;
    --cleanup) ACTION=cleanup; shift ;;
    --tag) TAG=$2; shift 2 ;;
    --out) OUT=$2; shift 2 ;;
    --rev) REV=$2; shift 2 ;;
    *) echo "未知参数：$1" >&2; exit 64 ;;
  esac
done

[ -n "$TAG" ] || { echo "缺 --tag" >&2; exit 64; }
WT=$REPO/target/wt-$TAG-before
mkdir -p "$REPO/logs"

log() { printf '%s %s\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$*" >> "$LOG"; }

# git for Windows 把 worktree 路径打成 `D:/…`，而本脚本手里是 Git-Bash 的 `/d/…` ⇒ 直接拿字符串
# 比对**永远不相等**。2026-10-16 那次 cleanup 就是这么把 `worktree remove` 当成"不在册"跳过的：
# 目录被 `rm -rf` 删掉、注册表里那条却留成 `prunable`（核验如实报了未通过）。两边都过 cygpath 再比。
norm_path() { cygpath -u "$1" 2>/dev/null || printf '%s\n' "$1"; }

wt_listed() {
  local p w
  w=$(norm_path "$WT")
  while IFS= read -r p; do
    [ -n "$p" ] && [ "$(norm_path "$p")" = "$w" ] && return 0
  done < <(git -C "$REPO" worktree list --porcelain | sed -n 's/^worktree //p')
  return 1
}

do_cleanup() {
  if wt_listed; then
    git -C "$REPO" worktree remove --force "$WT"
    log "cleanup: worktree remove --force $WT (rc=$?)"
  else
    log "cleanup: $WT 不在册，跳过 remove（幂等）"
  fi
  rm -rf "$WT"
  # prune 必须排在 rm -rf **之后**：目录还在时那条注册项不算 stale，prune 收不掉它
  git -C "$REPO" worktree prune
  log "cleanup: rm -rf 之后 worktree prune (rc=$?)"
  # 事后核验：注册表里只剩主树，目录也确实不在了
  local n
  n=$(git -C "$REPO" worktree list | wc -l)
  log "cleanup: 核验 worktree list 行数=$n（应为 1）；目录残留=$([ -d "$WT" ] && echo yes || echo no)"
  if [ "$n" -ne 1 ] || [ -d "$WT" ]; then
    log "cleanup: 核验**未通过** —— 没恢复就如实写没恢复"
    echo "cleanup 核验未通过：worktree list 行数=$n，目录残留=$([ -d "$WT" ] && echo yes || echo no)" >&2
    return 1
  fi
  echo "cleanup OK：worktree 只剩主树那一条，$WT 已删"
}

if [ "$ACTION" = cleanup ]; then
  if [ "$APPLY" -ne 1 ]; then
    echo "[干跑] 将执行：git worktree remove --force $WT && rm -rf $WT && git worktree prune"
    log "dry-run cleanup: tag=$TAG wt=$WT"
    exit 0
  fi
  log "cleanup 开始: tag=$TAG"
  do_cleanup
  exit $?
fi

# ---- apply 路径 ----
if [ "$APPLY" -ne 1 ]; then
  echo "[干跑] 将执行："
  echo "  git worktree add --detach $WT $REV"
  echo "  cargo build --manifest-path $WT/Cargo.toml --bin rscel"
  echo "  cp $WT/target/debug/rscel.exe $OUT"
  echo "  （worktree 保留，供撤除打靶；收尾另跑 --cleanup --apply）"
  log "dry-run apply: tag=$TAG rev=$REV wt=$WT out=$OUT"
  exit 0
fi

[ -n "$OUT" ] || { echo "缺 --out" >&2; exit 64; }
BASE=$(git -C "$REPO" rev-parse --short "$REV")
log "apply 开始: tag=$TAG rev=$REV($BASE) wt=$WT out=$OUT"

if wt_listed; then
  log "apply: worktree 已在册，复用（幂等）"
else
  git -C "$REPO" worktree add --detach "$WT" "$REV" >> "$LOG" 2>&1
  rc=$?
  log "apply: worktree add rc=$rc"
  [ $rc -eq 0 ] || { echo "worktree add 失败，详见 $LOG" >&2; exit 1; }
fi

( cd "$WT" && cargo build --bin rscel ) >> "$LOG" 2>&1
rc=$?
log "apply: cargo build rc=$rc"
if [ $rc -ne 0 ]; then
  # 建到一半的 worktree 是垃圾，不留；失败也进 log
  log "apply: 构建失败，就地拆掉半成品 worktree"
  do_cleanup >> "$LOG" 2>&1
  echo "构建失败（rc=$rc），已拆掉半成品 worktree，详见 $LOG" >&2
  exit 1
fi

BIN=$WT/target/debug/rscel.exe
[ -f "$BIN" ] || { log "apply: 二进制不存在 $BIN"; echo "二进制不存在：$BIN" >&2; exit 1; }
mkdir -p "$(dirname "$OUT")"
cp "$BIN" "$OUT"
SHA=$(sha1sum "$OUT" | cut -c1-16)
log "apply: 存档 $OUT sha1=$SHA（出自 $BASE 的 worktree）"
echo "改前臂就绪：$OUT"
echo "  出自 commit $BASE 的 worktree $WT"
echo "  sha1=$SHA"
echo "  worktree 保留中（撤除打靶要用）；收尾跑：bash scripts/bench/before_arm.sh --cleanup --apply --tag $TAG"
