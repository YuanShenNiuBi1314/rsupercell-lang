#!/usr/bin/env bash
# 第 2 类：限流与资源（docs/05 压测批第 2 步第 2 项）。
# 硬判据两条：① `concurrent_limit` 恒为**上限**（0/1/巨大/非字面量都得兜住）；
# ② 线程数必须 ≤ min(limit, n)，**绝不允许按元素数开线程**（历史读数：1e6 元素开过 47,724 线程）。
# 主判据用 [rsc] 追踪里的 permit 峰值（跨平台、不需要额外工具）；线程数是旁证。
set -u
source "$(cd "$(dirname "$0")/.." && pwd)/lib.sh"

CAT_DIR="$(cd "$(dirname "$0")" && pwd)"
HUGE_ITEMS="${RSC_STRESS_HUGE_ITEMS:-200}"     # 在飞实例数那一腿的元素数（便宜）
THREAD_ITEMS="${RSC_STRESS_THREAD_ITEMS:-30000}"  # 线程旁证那一腿要跑够长才采得到
THREAD_CAP="${RSC_STRESS_THREAD_CAP:-32}"      # 上限 = 池(≤limit) + supervisor + 主线程 + 若干运行时线程

rl_zero() {
  expect_inflight "lim_zero.rscel（limit=0 夹到 1）" "$CAT_DIR/lim_zero.rscel" rl_zero 1
}

rl_one() {
  gen_and_over "$WORK/rl_one.rscel" 40 1 g1
  expect_inflight "gen_and_over 40×limit1（上限真的生效）" "$WORK/rl_one.rscel" rl_one 1
}

rl_expr() {
  expect_check "lim_expr.rscel（非字面量上限）check 放行" "$CAT_DIR/lim_expr.rscel" 0 "-"
  expect_inflight "lim_expr.rscel（lim=3 时峰值在飞 ≤3）" "$CAT_DIR/lim_expr.rscel" rl_expr 3
}

rl_neg() {
  expect_check "lim_neg.rscel（负数上限）点名 E039" "$CAT_DIR/lim_neg.rscel" 1 "E039"
}

rl_dep() {
  expect_check "lim_dep.rscel（多目标不独立 + 限流）点名 E050" "$CAT_DIR/lim_dep.rscel" 1 "E050"
}

# 巨大上限：这一格的老缺陷是"按元素数开线程"。在飞实例数的天花板是 min(limit,n)=n，
# 光看它在飞抓不到回归（回归时它也等于 n），所以必须有线程数旁证才有牙齿。
# 旁证那一腿单独用更大的样本：--debug 跑 3 万个元素才有 ~1 秒的寿命，够 PowerShell 冷启动赶上；
# 采样器一次都没赶上时这一条记 SKIP（**0 不当读数**），主判据仍然是在飞实例数。
rl_huge() {
  local f="$WORK/rl_huge.rscel"
  gen_and_over "$f" "$HUGE_ITEMS" 1000000000 g1
  expect_inflight "gen_and_over ${HUGE_ITEMS}×limit=1e9（在飞 ≤ 元素数）" "$f" rl_huge "$HUGE_ITEMS"
}

rl_huge_threads() {
  local f="$WORK/rl_huge_long.rscel"
  gen_and_over "$f" "$THREAD_ITEMS" 1000000000 g1
  expect_threads "gen_and_over ${THREAD_ITEMS}×limit=1e9 的线程形状" "$f" rl_huge_long "$THREAD_CAP"
}

# 不写 concurrent_limit：默认上限是 available_parallelism()，所以天花板是逻辑核数。
rl_default() {
  local f="$WORK/rl_default.rscel" nproc_v
  gen_and_over "$f" 200 NONE g1
  nproc_v=$(nproc 2>/dev/null || echo 0)
  if [[ "$nproc_v" == "0" ]]; then skip "默认上限那格：这台机器报不出核数，没有可比的上限"; return; fi
  expect_check "gen_and_over 200×无上限：check 放行" "$f" 0 "-"
  expect_inflight "gen_and_over 200×无上限（默认 available_parallelism=$nproc_v）" "$f" rl_default "$((nproc_v + 1))"
}

want rl_zero "02 限流｜limit = 0：夹到 1，峰值在飞 ≤ 1"
want rl_one  "02 限流｜limit = 1：40 个元素也只跑 1 个在飞"
want rl_expr "02 限流｜非字面量上限（let 绑定的表达式）：契约期放行 + 运行期真的按 3 夹住（当前 build 退 2 = 已登记缺陷 docs/05 P1-32）"
want rl_neg  "02 限流｜负数上限：契约期点名 RSC-E039（不许静默夹到 1）"
want rl_dep  "02 限流｜多目标不独立 + 限流：契约期点名 RSC-E050"
want rl_huge "02 限流｜limit = 1e9 巨大值：在飞 ≤ min(limit,n)（主判据，不需要额外工具）"
want rl_huge_threads "02 限流｜limit = 1e9 × $THREAD_ITEMS 元素的线程形状 ≤ $THREAD_CAP（当前实测 1.8 万线程 = 已登记缺陷 docs/05 P1-31）"
want rl_default "02 限流｜完全不写上限：默认 available_parallelism() 兜住"
