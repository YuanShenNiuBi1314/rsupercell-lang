#!/usr/bin/env bash
# 发布冻结哨兵：仓库根 `Lock` 空文件的唯一出入口。
#
# 为什么要它：`scripts/publish.sh` 是从**工作树**拷发布快照的，而同一棵树里有每 2 小时的
# 迭代批次、每 2 天的语法糖批次、每 24h 的指标批次在实时写。发布过程中一旦有人提交或改文件，
# 推出去的就是"别人的半成品当当前版本"。Lock 的作用是让它们**静默放弃本轮**（各自的 prompt
# 第 0 步查这个文件）。
#
# 四条硬规矩（本仓库对"风险操作先写脚本"的口径）：
#   ① 默认干跑，只有 --apply 才真做；② 幂等（重复 lock/unlock 结果一致、不报错）；
#   ③ 动作与结果追加写 logs/publish-freeze.log；④ 失败退出码非 0。
#
# 用法：
#   bash scripts/publish-freeze.sh --lock [--apply]     # 上锁（发布开始前）
#   bash scripts/publish-freeze.sh --unlock [--apply]   # 解锁（发布与远端核验都做完后）
#   bash scripts/publish-freeze.sh --status             # 只读，恒退 0：有 Lock 退 10，无则退 0
#
# 规矩：只有发布批次能上/解锁。其它批次看到 Lock 就放弃本轮，**不许自己删**。
set -uo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
LOCK="$ROOT/Lock"
LOG_DIR="$ROOT/logs"
LOG="$LOG_DIR/publish-freeze.log"
mkdir -p "$LOG_DIR"

ts() { date '+%Y-%m-%dT%H:%M:%S%z'; }
say() { # 既打印又留痕；脚本自身的动作全部进 log，不靠人记得抄
  printf '%s\n' "$1"
  printf '%s\t%s\n' "$(ts)" "$1" >>"$LOG"
}

MODE="${1:-}"
APPLY=0
[[ "${2:-}" == "--apply" ]] && APPLY=1

case "$MODE" in
  --status)
    if [[ -f "$LOCK" ]]; then
      say "status: LOCKED ($LOCK, mtime=$(date -r "$LOCK" '+%Y-%m-%dT%H:%M:%S%z'), size=$(stat -c%s "$LOCK" 2>/dev/null || echo '?'))"
      exit 10
    fi
    say "status: unlocked"
    exit 0
    ;;
  --lock)
    if [[ -f "$LOCK" ]]; then
      say "lock: 已存在，幂等不动（mtime=$(date -r "$LOCK" '+%Y-%m-%dT%H:%M:%S%z')）—— 可能是另一个发布正在跑，先查 --status 再决定"
      exit 0
    fi
    if [[ "$APPLY" != 1 ]]; then
      say "lock: DRY RUN，将创建空文件 $LOCK（加 --apply 才真做）"
      exit 0
    fi
    : >"$LOCK"          # 空文件；内容故意留空，任何"写进 Lock 的解释"都会被误当成判据的一部分
    say "lock: 已创建 $LOCK（发布冻结开始，其它批次应静默放弃本轮）"
    exit 0
    ;;
  --unlock)
    if [[ ! -f "$LOCK" ]]; then
      say "unlock: 本来就没有 Lock，幂等不动"
      exit 0
    fi
    if [[ "$APPLY" != 1 ]]; then
      say "unlock: DRY RUN，将删除 $LOCK（加 --apply 才真做）"
      exit 0
    fi
    # 只删这一个精确路径，不带通配、不递归 —— 删错东西的唯一机会就在这里。
    rm -f "$LOCK"
    say "unlock: 已删除 $LOCK（发布冻结结束）"
    exit 0
    ;;
  *)
    say "用法：bash scripts/publish-freeze.sh --lock|--unlock|--status [--apply]"
    exit 2
    ;;
esac
