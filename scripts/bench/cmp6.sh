#!/usr/bin/env bash
# 两臂六路逐字 cmp：入库 DSL 语料 × 六路（check / graph / trace / build 文本 / 生成 .rs / .map.json），
# 在「改前臂」（`scripts/bench/before_arm.sh` 从干净 HEAD 现编并 cp 存档的二进制）与
# 「改后臂」（最终树现编）下各跑一遍，逐字节比对。
#
# 为什么必须是脚本而不是手敲：它要**清空并重建**两个产物目录（批次 prompt 第 0 条 A 点名的一类），
# 所以默认**干跑**、只有 `--apply` 才真做；动作与结果追加写 `logs/cmp6.log`；重复跑结果一致（幂等）。
#
# 用法：
#   bash scripts/bench/cmp6.sh --tag p136 \
#        --before target/scratch/p136/rscel-before.exe \
#        --after  target/p122/debug/rscel.exe
#   真做：同上再加 --apply
#
# 语料 = 仓库里所有入库的 `.rscel`（`bench/` + `examples/` + `crates/rscel-gen/examples/`），
# 六路 = 四个用户入口的 stdout/stderr 加两件产物文本。`.exe` 产物本身不比（时间戳与路径参与），
# 生成物 `.rs` / `.map.json` 才是判据；两者文本里嵌着产物目录 ⇒ 归一成 `@DIR@` 才可比
# （只动路径这一个变量，其余逐字）。
set -uo pipefail

REPO="$(cd "$(dirname "$0")/../.." && pwd)"
LOG=$REPO/logs/cmp6.log
APPLY=0
TAG=""
BEFORE=""
AFTER=""

while [ $# -gt 0 ]; do
  case "$1" in
    --apply) APPLY=1; shift ;;
    --tag) TAG=$2; shift 2 ;;
    --before) BEFORE=$2; shift 2 ;;
    --after) AFTER=$2; shift 2 ;;
    *) echo "未知参数：$1" >&2; exit 64 ;;
  esac
done

[ -n "$TAG" ] && [ -n "$BEFORE" ] && [ -n "$AFTER" ] || {
  echo "需要 --tag --before --after" >&2; exit 64; }

cd "$REPO" || exit 1
mkdir -p "$REPO/logs"
D_BEFORE=target/scratch/$TAG/cmp-before
D_AFTER=target/scratch/$TAG/cmp-after

CORPUS=(
  bench/async_step.rscel
  bench/loop_sum.rscel
  bench/loop_sum_blocktail.rscel
  bench/loop_sum_opaque.rscel
  bench/loop_sum_two_sites.rscel
  bench/pipeline_and.rscel
  bench/read_share.rscel
  crates/rscel-gen/examples/factorial_loop.rscel
  crates/rscel-gen/examples/jump_and_worker.rscel
  examples/extern_rust_mix.rscel
  examples/multi_branch_die.rscel
)

log() { printf '%s %s\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$*" >> "$LOG"; }

MISSING_CORPUS=()
for f in "${CORPUS[@]}"; do
  [ -f "$f" ] || MISSING_CORPUS+=("$f")
done
if [ ${#MISSING_CORPUS[@]} -ne 0 ]; then
  # 语料少一份就是"两臂都比了个寂寞"，当场拒绝，不做静默缩减
  log "拒绝：语料缺件 ${MISSING_CORPUS[*]}"
  echo "语料缺件：${MISSING_CORPUS[*]}" >&2
  exit 66
fi
[ -f "$BEFORE" ] || { log "拒绝：缺改前臂 $BEFORE"; echo "改前臂不存在：$BEFORE" >&2; exit 66; }
[ -f "$AFTER" ] || { log "拒绝：缺改后臂 $AFTER"; echo "改后臂不存在：$AFTER" >&2; exit 66; }

echo "corpus=${#CORPUS[@]} 份  tag=$TAG"
echo "  改前臂=$BEFORE (sha1=$(sha1sum "$BEFORE" | cut -c1-16))"
echo "  改后臂=$AFTER (sha1=$(sha1sum "$AFTER" | cut -c1-16))"
if [ "$APPLY" -ne 1 ]; then
  echo "[干跑] 将清空并重建 $D_BEFORE 与 $D_AFTER（均在 target/scratch 下），各跑 ${#CORPUS[@]}×6 路"
  log "dry-run: tag=$TAG corpus=${#CORPUS[@]} before=$BEFORE after=$AFTER"
  exit 0
fi

log "apply: tag=$TAG corpus=${#CORPUS[@]} before=$BEFORE after=$AFTER"

run_arm() { # $1=bin $2=dir
  local bin=$1 dir=$2 f base
  rm -rf "$dir"
  mkdir -p "$dir"
  for f in "${CORPUS[@]}"; do
    base=$(basename "$f" .rscel)
    "$bin" check "$f" > "$dir/$base.check.txt" 2>&1; echo "rc=$?" >> "$dir/$base.check.txt"
    "$bin" graph "$f" > "$dir/$base.graph.txt" 2>&1; echo "rc=$?" >> "$dir/$base.graph.txt"
    "$bin" trace "$f" > "$dir/$base.trace.txt" 2>&1; echo "rc=$?" >> "$dir/$base.trace.txt"
    "$bin" build "$f" -o "$dir/$base.exe" --no-cache > "$dir/$base.build.txt" 2>&1
    echo "rc=$?" >> "$dir/$base.build.txt"
    [ -f "$dir/$base.build.txt" ] && sed -i "s|$dir|@DIR@|g" "$dir/$base.build.txt"
    [ -f "$dir/$base.map.json" ] && sed -i "s|$dir|@DIR@|g" "$dir/$base.map.json"
    [ -f "$dir/$base.rs" ] && sed -i "s|$dir|@DIR@|g" "$dir/$base.rs"
  done
}

run_arm "$BEFORE" "$D_BEFORE"
log "apply: 臂 before 跑完"
run_arm "$AFTER" "$D_AFTER"
log "apply: 臂 after 跑完"

ROWS=0; DIFFS=0; DIFFLIST=""; MISSING=""
for f in "${CORPUS[@]}"; do
  base=$(basename "$f" .rscel)
  for cell in "$base.check.txt" "$base.graph.txt" "$base.trace.txt" "$base.build.txt" "$base.rs" "$base.map.json"; do
    ROWS=$((ROWS+1))
    b=$D_BEFORE/$cell; a=$D_AFTER/$cell
    if [ ! -f "$b" ] || [ ! -f "$a" ]; then
      # L-09：「件不存在」与「两臂不同」是两件事，分开记（只删 .exe 会把"check 拦下所以不落产物"
      # 读成零位移 —— 两侧都缺才算一致，这里按缺件单列）
      MISSING="$MISSING $cell(前=$([ -f "$b" ] && echo 有 || echo 无)/后=$([ -f "$a" ] && echo 有 || echo 无))"
      DIFFS=$((DIFFS+1)); continue
    fi
    cmp -s "$b" "$a" || { DIFFS=$((DIFFS+1)); DIFFLIST="$DIFFLIST $cell"; }
  done
done
echo "rows=$ROWS diffs=$DIFFS"
[ -n "$DIFFLIST" ] && echo "逐字节不同的格子:$DIFFLIST"
[ -n "$MISSING" ] && echo "缺件的格子:$MISSING"
log "apply: rows=$ROWS diffs=$DIFFS${DIFFLIST:+ 差=$DIFFLIST}${MISSING:+ 缺=$MISSING}"
