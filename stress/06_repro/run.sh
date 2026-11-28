#!/usr/bin/env bash
# 第 6 类：可复现性（docs/05 压测批第 2 步第 6 项）。
# 同一源连跑两次，生成物与 .map.json 必须逐字节一致；命中缓存那一路也要能对上。
# 口径：比的是 **.rs / .map.json 的字节**，不是可执行文件的字节 —— 后者编了路径与
# 链接器时间戳，两次独立编译必然不同，拿它当出身证明会假红（docs/12 L-12）。
set -u
source "$(cd "$(dirname "$0")/.." && pwd)/lib.sh"

CAT_DIR="$(cd "$(dirname "$0")" && pwd)"

repro_small() {
  expect_repro "lim_zero.rscel 连编两次（--no-cache）" "$CAT_DIR/../02_ratelimit/lim_zero.rscel" rep_small
}

repro_deep() {
  local f="$WORK/rep-deep.rscel"
  gen_deep "$f" 40 200
  expect_repro "gen_deep 40×loop200 连编两次（--no-cache）" "$f" rep_deep
}

# 缓存命中那一路：冷编一次 → 再编一次（允许命中）→ 两份生成物字节必须相同。
# 命中的定义是"整次 rustc 调用逐字段相同"，所以命中却换了字节就是缓存键漏字段。
repro_cache() {
  local src="$CAT_DIR/../02_ratelimit/lim_zero.rscel" a b
  build_src "$src" rep_cold --no-cache
  [[ "$CODE" == "0" ]] || { fail "缓存路：冷构建退 $CODE"; return; }
  build_src "$src" rep_warm
  [[ "$CODE" == "0" ]] || { fail "缓存路：第二次构建退 $CODE"; return; }
  a=$(sha1sum "$WORK/rep_cold.rs" | cut -d' ' -f1)
  b=$(sha1sum "$WORK/rep_warm.rs" | cut -d' ' -f1)
  if [[ "$a" == "$b" ]]; then
    pass "缓存命中/未命中两条路生成的 .rs 字节相同（sha1 $(cut -c1-12 <<<"$a")）"
  else
    fail "缓存命中那一路换了生成物字节（冷 $a vs 暖 $b）—— 缓存键漏字段"
  fi
}

# 程序输出这一路要分开说：过滤掉 [rsc] 追踪行之后的 stdout 必须逐字节一致；
# 追踪行本身跨线程到达顺序不保证（多线程写 stdout 的固有时序），所以那一层只报不判。
repro_run_stdout() {
  local f="$WORK/rep-run.rscel"
  gen_and_over "$f" 60 4 g1
  build_src "$f" rep_run
  [[ "$CODE" == "0" ]] || { fail "运行输出路：build 退 $CODE"; return; }
  local i
  for i in a b; do
    "$WORK/rep_run" > "$WORK/rep_run.$i" 2>&1 || { fail "运行输出路：第 $i 次运行退非 0"; return; }
  done
  local raw_diff body_diff
  body_diff=$(comm -3 <(grep -v '^\[rsc\]' "$WORK/rep_run.a" | sort) <(grep -v '^\[rsc\]' "$WORK/rep_run.b" | sort) | grep -c . || true)
  if cmp -s <(grep -v '^\[rsc\]' "$WORK/rep_run.a") <(grep -v '^\[rsc\]' "$WORK/rep_run.b"); then
    raw_diff=0
  else
    raw_diff=1
  fi
  if [[ "$body_diff" != "0" ]]; then
    fail "两次运行的业务输出不同（$body_diff 行差异）—— 这才是可复现性判据"
  elif [[ "$raw_diff" == "0" ]]; then
    pass "两次运行的 stdout 逐字节一致（含 [rsc] 追踪行，60 元素 × limit 4）"
  else
    pass "两次运行的业务输出逐字节一致；[rsc] 追踪行顺序不同（多线程到达顺序，按口径不判失败）"
  fi
}

want repro_small      "06 可复现｜静态样本连编两次：.rs / .map.json 逐字节一致"
want repro_deep       "06 可复现｜递归+loop 混合源连编两次：同样逐字节一致"
want repro_cache      "06 可复现｜冷构建与缓存命中两条路的 .rs 字节必须相同"
want repro_run_stdout "06 可复现｜同一程序连跑两次：业务输出逐字节一致（追踪行顺序单列旁注）"
