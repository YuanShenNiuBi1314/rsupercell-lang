# stress 报告 local-0.1.1-a

- 时间：2026-10-18 18:55:26
- HEAD：5ed9f1e
- 被测编译器：rscel 0.1.1-a
- 规模：CELLS=2000 ITEMS=20000 DEPTH=500
  FUZZ_N=200 SEED=20261018 PROFILE=debug

## 01_scale
  PASS  gen_chain 2000 cell 合法：check 放行（退 0，0 条形如 RSC-E*/W*）
  PASS  graph 出得来（2000 cell，1110 ms，4004 行）
  FAIL  规模 4 倍的工作量比值 8.27 > 8.0（地板 73 ms｜小腿净 93 ms / 大腿净 769 ms）—— 拓扑构造二次化复发
  PASS  over 20000 元素 × limit 8 跑得完（stdout 命中 /^done= *20000$/，追踪行数 120005）
  PASS  递归 500 层 × loop 10000 混合（stdout 命中 /^deep= *500  sum= *50005000 *$/，追踪行数 1506）

## 02_ratelimit
  PASS  lim_zero.rscel（limit=0 夹到 1）：峰值在飞 1 ≤ 上限 1
  PASS  gen_and_over 40×limit1（上限真的生效）：峰值在飞 1 ≤ 上限 1
  PASS  lim_expr.rscel（非字面量上限）check 放行（退 0，0 条形如 RSC-E*/W*）
  FAIL  lim_expr.rscel（lim=3 时峰值在飞 ≤3）：build 退 2
  PASS  lim_neg.rscel（负数上限）点名 E039（退 1，1 条形如 RSC-E*/W*）
  PASS  lim_dep.rscel（多目标不独立 + 限流）点名 E050（退 1，1 条形如 RSC-E*/W*）
  PASS  gen_and_over 200×limit=1e9（在飞 ≤ 元素数）：峰值在飞 110 ≤ 上限 200
  FAIL  gen_and_over 30000×limit=1e9 的线程形状：峰值线程 20390 > 32（采样 20 次）—— 按元素数开线程的老缺陷复发
  PASS  gen_and_over 200×无上限：check 放行（退 0，0 条形如 RSC-E*/W*）
  PASS  gen_and_over 200×无上限（默认 available_parallelism=12）：峰值在飞 10 ≤ 上限 13

## 03_garbage
  PASS  matrix g_empty.rscel（空文件：既没有 entry 也没有 cell main）（退 1，1 条形如 RSC-E*/W*）
  PASS  matrix g_empty.rscel 不崩（退 1，无 panic 字样）
  PASS  matrix g_unterminated.rscel（receive 括号不闭合，丢 token 后必须恢复到行首并报位置）（退 1，3 条形如 RSC-E*/W*）
  PASS  matrix g_unterminated.rscel 不崩（退 1，无 panic 字样）
  PASS  matrix g_seg_order.rscel（jump 段序写反（group 写在 over 前面））（退 1，1 条形如 RSC-E*/W*）
  PASS  matrix g_seg_order.rscel 不崩（退 1，无 panic 字样）
  PASS  matrix g_slot_zero.rscel（非法槽位 g.W0（§6.4 槽位从 1 起））（退 1，1 条形如 RSC-E*/W*）
  PASS  matrix g_slot_zero.rscel 不崩（退 1，无 panic 字样）
  PASS  matrix g_when_with_keys.rscel（带 when 的 plain jump × 本 Cell 的带键出口）（退 1，1 条形如 RSC-E*/W*）
  PASS  matrix g_when_with_keys.rscel 不崩（退 1，无 panic 字样）
  PASS  matrix g_and_multi_over.rscel（jump and … over … 给多个目标（改前交的是默认值））（退 1，1 条形如 RSC-E*/W*）
  PASS  matrix g_and_multi_over.rscel 不崩（退 1，无 panic 字样）
  PASS  matrix g_alias_not_mut.rscel（return 别名没声明成 let mut Option）（退 1，1 条形如 RSC-E*/W*）
  PASS  matrix g_alias_not_mut.rscel 不崩（退 1，无 panic 字样）
  PASS  matrix g_no_exit.rscel（未收敛的出口：body 落到末尾没有返回包）（退 1，1 条形如 RSC-E*/W*）
  PASS  matrix g_no_exit.rscel 不崩（退 1，无 panic 字样）
  PASS  超长标识符（200000 字符 token）（退 0，111 ms < 30s 活性上界）
  PASS  超长标识符不崩前端（退 0，无 panic 字样）
  PASS  嵌套 5000 层括号的透传表达式（退 0，99 ms < 30s 活性上界）
  PASS  嵌套 5000 层不崩前端（退 0，无 panic 字样）
  PASS  非 UTF-8 字节（0xFF 0xFE 0xC3 断尾）（退 3，IO 层点名根因=非 UTF-8 解码失败，这一族没有契约码）
  PASS  非 UTF-8 不崩前端（退 3，无 panic 字样）
  PASS  空文件（只有一个注释）（退 1，点名 RSC-E020）
  PASS  只有注释的文件（退 1，点名 RSC-E020）

## 04_adversarial
  PASS  段序非法组合 [concurrent_limit = 2 | group g1]（退 1，点名 RSC-E033
  PASS  段序非法组合 [concurrent_limit = 2 | group 1bad]（退 1，点名 RSC-E033
  PASS  段序非法组合 [concurrent_limit = 2 | ]（退 1，点名 RSC-E042）
  PASS  段序非法组合 [concurrent_limit = -2 | group g1]（退 1，点名 RSC-E033
  PASS  段序非法组合 [concurrent_limit = -2 | group 1bad]（退 1，点名 RSC-E033
  PASS  段序非法组合 [concurrent_limit = -2 | ]（退 1，点名 RSC-E042）
  PASS  段序非法组合 [concurrent_limit = 0 | group g1]（退 1，点名 RSC-E033
  PASS  段序非法组合 [concurrent_limit = 0 | group 1bad]（退 1，点名 RSC-E033
  PASS  段序非法组合 [concurrent_limit = 0 | ]（退 1，点名 RSC-E042）
  PASS  非法槽位 g.W0（退 1，点名 RSC-E044）
  FAIL  非法槽位 g.W99：静默通过了（check 退 0）—— 按验收口径这就是缺陷
  PASS  非法槽位 g.W-1（退 1，点名 RSC-E030）
  PASS  非法槽位 g.W1x（退 1，点名 RSC-E044）
  PASS  fuzz 200 例：零崩溃、零挂死、每个非零退出都点了名（种子 20261018 可复现）
  PASS  HTTP 面：畸形请求 [GARBAGE\r\n\r\n…] 被拒（HTTP/1.1 400）且不泄露本机路径
  PASS  HTTP 面：畸形请求 [POST /api/check HTTP…] 被拒（HTTP/1.1 400）且不泄露本机路径
  PASS  HTTP 面：畸形请求 [\r\n\r\n…] 被拒（HTTP/1.1 400）且不泄露本机路径
  PASS  HTTP 面：畸形请求 [POST /api/check HTTP…] 被拒（HTTP/1.1 400）且不泄露本机路径
  PASS  HTTP 面：畸形请求之后合法请求照旧 200（服务没被打挂）
  PASS  HTTP 面：服务侧日志无 panic（target/stress/http-server.log 共 3 行）

## 05_concurrency
  PASS  并发 check 6 路：6 路各归各的响应，Content-Length 全对得上
  PASS  并发 save 两路：各写各的文件，内容没有互相覆盖
  PASS  非法源的 /api/check 把失败带进了结果（errors=1，机读 code=42，前端可拼成 RSC-E042）

## 06_repro
  PASS  lim_zero.rscel 连编两次（--no-cache）：.rs / .map.json 逐字节一致（sha1 37f8e5c4f041）
  PASS  gen_deep 40×loop200 连编两次（--no-cache）：.rs / .map.json 逐字节一致（sha1 2f50d5146559）
  PASS  缓存命中/未命中两条路生成的 .rs 字节相同（sha1 37f8e5c4f041）
  PASS  两次运行的 stdout 逐字节一致（含 [rsc] 追踪行，60 元素 × limit 4）

## 汇总
- PASS 62 ／ FAIL 4 ／ SKIP 0，异常分类 3 / 6
- 原始逐条读数：logs/stress-local-0.1.1-a.log
- 判定：有失败项，按缺陷登记到 docs/05
