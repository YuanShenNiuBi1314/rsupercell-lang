#!/usr/bin/env bash
# 第 1 类：规模压（docs/05 压测批第 2 步第 1 项）。
# 形状：超多 Cell 的**合法**源（钉住 locate/拓扑构造不回退到二次）、宽 fan-out、深递归。
set -u
source "$(cd "$(dirname "$0")/.." && pwd)/lib.sh"

CAT_DIR="$(cd "$(dirname "$0")" && pwd)"
N_CELLS="${RSC_STRESS_CELLS:-2000}"           # 结构类用例的规模；4000 起 `graph` 会栈溢出（docs/05 P1-33）
RATIO_CELLS="${RSC_STRESS_RATIO_CELLS:-20000}" # 比值腿的规模：check 在 2 万 cell 上没事，就用到这儿
N_ITEMS="${RSC_STRESS_ITEMS:-20000}"
DEPTH="${RSC_STRESS_DEPTH:-500}"
RATIO_MAX="${RSC_STRESS_RATIO_MAX:-8.0}"      # 与 crates/rscel-parser/tests/keyword_gate.rs 同阈值

# ①超多 Cell：合法源必须过 check，graph 也必须出得来（不走 gen，只用拓扑模型）。
# graph 那一腿套 120 秒活性上界：这一格正是"拓扑构造二次化"最可能爆的地方，
# 挂住与慢是两件事，挂住按缺陷判（同 expect_bounded 的口径）。
scale_many_cells() {
  local f="$WORK/chain-$N_CELLS.rscel"
  gen_chain "$f" "$N_CELLS"
  gen_ok "$f" $((N_CELLS + 1)) || { fail "gen_chain $N_CELLS cell：生成器自检没过，这一条没有读数"; return; }
  expect_check "gen_chain $N_CELLS cell 合法：check 放行" "$f" 0 "-"
  local t0; t0=$(now_ns)
  OUT=$(timeout 120 "$RSC" graph "$f" 2>&1); local code=$?
  local ms; ms=$(ms_since "$t0")
  if [[ "$code" == "124" ]]; then
    fail "graph 在 120 秒活性上界内没跑完（$N_CELLS cell，$ms ms）—— 挂住/二次化"
  elif [[ "$code" == "0" ]]; then
    pass "graph 出得来（$N_CELLS cell，$ms ms，$(printf '%s\n' "$OUT" | grep -c .) 行）"
  else
    fail "graph 退 $code（$N_CELLS cell，$ms ms）：[$(printf '%s\n' "$OUT" | head -2 | tr '\n' ' ' | cut -c1-140)]"
  fi
}

# ②标度比值：同窗双规模（N/4 与 N），三条腿各取 3 轮最小值，比值超 RATIO_MAX 就是二次化复发。
# 绝对秒数不是判据（docs/12 L-01/L-06），所以这一条只比同窗内的两腿。
scale_ratio() {
  local big="$WORK/chain-big.rscel" small="$WORK/chain-small.rscel"
  local n_big=$RATIO_CELLS n_small=$((RATIO_CELLS / 4))
  gen_chain "$big" "$n_big"
  gen_chain "$small" "$n_small"
  # 两腿都必须先是"能过 check 的真实规模"，否则比值量的是两次失败，PASS 是假的。
  gen_ok "$small" $((n_small + 1)) || { fail "比值腿：小那一腿（$n_small cell）自检没过，比值不算"; return; }
  gen_ok "$big" $((n_big + 1)) || { fail "比值腿：大那一腿（$n_big cell）自检没过，比值不算"; return; }
  # 先量"进程地板"：`rscel check` 每次都是新进程，启动成本固定（本机实测 ~90ms）。
  # 所以判据用**扣掉地板之后的工作量之比**，不是总耗时之比 —— 总耗时里地板占一半时
  # 比值恒等于 1，那条闸门是空的（1000 vs 250 cell 实测 85/79ms，看着绿其实什么都没测）。
  local floor="$WORK/chain-floor.rscel" f_min=999999
  gen_chain "$floor" 2
  local round s b
  for round in 1 2 3; do
    timed_check "$floor"; [[ "$T_MS" -lt "$f_min" ]] && f_min=$T_MS
  done
  local s_min=999999 b_min=999999 r
  for round in 1 2 3; do
    if [[ $((round % 2)) == 0 ]]; then
      timed_check "$small"; s=$T_MS
      timed_check "$big";   b=$T_MS
    else
      timed_check "$big";   b=$T_MS
      timed_check "$small"; s=$T_MS
    fi
    [[ "$s" -lt "$s_min" ]] && s_min=$s
    [[ "$b" -lt "$b_min" ]] && b_min=$b
  done
  local ws=$((s_min - f_min)) wb=$((b_min - f_min))
  if [[ "$ws" -le 0 ]]; then skip "比值腿：小那一腿扣掉地板（$f_min ms）之后≤0，比值算不出来"; return; fi
  if [[ "$ws" -lt "$f_min" ]]; then
    skip "比值腿：小那一腿的工作量 $ws ms 还短于进程地板 $f_min ms（噪声占主导），比值没有牙齿 —— 把 RSC_STRESS_RATIO_CELLS 调大再判"
    return
  fi
  r=$(awk -v b="$wb" -v s="$ws" 'BEGIN{printf "%.2f", b/s}')
  if awk -v r="$r" -v m="$RATIO_MAX" 'BEGIN{exit !(r<=m)}'; then
    pass "规模 4 倍的工作量比值 $r ≤ $RATIO_MAX（地板 $f_min ms｜小腿净 $ws ms / 大腿净 $wb ms）—— 没退化成二次"
  else
    fail "规模 4 倍的工作量比值 $r > $RATIO_MAX（地板 $f_min ms｜小腿净 $ws ms / 大腿净 $wb ms）—— 拓扑构造二次化复发"
  fi
}

# ③宽 fan-out：一个 Cell 派生 N 个实例（over），要跑得完且计数对得上。
scale_fanout() {
  local f="$WORK/fanout-$N_ITEMS.rscel"
  gen_and_over "$f" "$N_ITEMS" 8 g1
  expect_run "over $N_ITEMS 元素 × limit 8 跑得完" "$f" fanout "^done= *$N_ITEMS\$"
}

# ④深递归 + loop 混合：递归 DEPTH 层，同时另一条支路归约到 10000。
scale_deep() {
  local f="$WORK/deep-$DEPTH.rscel"
  gen_deep "$f" "$DEPTH" 10000
  local sum=$(( 10000 * 10001 / 2 ))
  expect_run "递归 $DEPTH 层 × loop 10000 混合" "$f" deep "^deep= *$DEPTH  sum= *$sum *\$"
}

want scale_many_cells "01 规模压｜$N_CELLS 个 Cell 的合法源：check 放行 + graph 出得来（$((4000)) cell 起 graph 栈溢出，见 docs/05 P1-33：RSC_STRESS_CELLS=4000 复现）"
want scale_ratio      "01 规模压｜同窗双规模（$((RATIO_CELLS/4)) vs $RATIO_CELLS cell）扣地板后的耗时比值 ≤ $RATIO_MAX"
want scale_fanout     "01 规模压｜宽 fan-out：over $N_ITEMS 元素 × limit 8，计数逐字对得上"
want scale_deep       "01 规模压｜深递归 $DEPTH 层 + 到 10000 的 loop 归约混在一张图上"
