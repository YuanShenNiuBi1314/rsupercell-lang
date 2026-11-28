# stress 报告 p224-isolated

- 时间：2026-11-28 07:02:40
- HEAD：90348f9
- 被测编译器：rscel 0.1.1-a
- 规模：CELLS=2000 ITEMS=20000 DEPTH=500
  FUZZ_N=200 SEED=20261018 PROFILE=debug

## 05_concurrency
  PASS  并发 check 6 路：6 路各归各的响应，Content-Length 全对得上
  PASS  并发 save 两路：各写各的文件，内容没有互相覆盖
  PASS  非法源的 /api/check 把失败带进了结果（errors=1，机读 code=42，前端可拼成 RSC-E042）

## 汇总
- PASS 3 ／ FAIL 0 ／ SKIP 0，异常分类 0 / 1
- 原始逐条读数：logs/stress-p224-isolated.log
- 判定：全部按预期
