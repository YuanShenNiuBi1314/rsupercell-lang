# `stress/` — 压力与对抗测试台

RSupercell 的**发布配套测试源码**。带 `-a` 的修复版（`X.Y.Z-a`）里必须装着这个目录：
"修复版 = 正式版"的实质内容就是**测试源码 + 修复 + 复测读数**，没有测试源码的 `-a` 版是空承诺
（口径见 `docs/02` 与 CHANGELOG 的版本号一节）。

This directory is shipped with every `-a` (fixed) release. A fix release without its
stress sources would be an empty promise: the sources here are what the fix was judged against.

## 怎么跑 / How to run

```bash
bash stress/run.sh                       # 干跑（默认）：只打印将要测的清单，一个被测进程都不起
bash stress/run.sh --apply               # 真跑：六类全跑
bash stress/run.sh --apply --only 02     # 只跑限流那一类
bash stress/run.sh --apply --label v0.1.2-a --only 03,04
```

真跑完，逐条读数进 `stress/REPORT-<label>.md`，原始日志追加进 `logs/stress-<label>.log`。
**没有读数的"测过了"不算做过。**

发布物内部可以独立跑通：只依赖 `bash` + `awk` + `sed` + 同包的 `rscel` 源码
（`locate_rsc` 找不到二进制时会自己 `cargo build --release -p rscel-cli`）。
唯一的外部便利件是 Windows 的 PowerShell，只用于线程数采样这一路；
拿不到就记 `SKIP`/`UNMEASURED`，**绝不记 0**（记 0 会让"测不到"被读成"很省"）。

## 六类（每类一个目录，逐条断言都在 `stress/lib.sh` 里）

| 目录 | 测什么 | 硬判据 |
| --- | --- | --- |
| `01_scale` | 规模压：超多 Cell 的合法源、宽 fan-out、深递归 + loop 混合 | 同窗双规模的 **check 耗时比值** ≤ 8.0（绝对秒数不是判据；比值抓的是"拓扑构造退化成二次"） |
| `02_ratelimit` | 限流与资源：`concurrent_limit` 取 0 / 1 / 巨大 / 负数 / 非字面量表达式 / 不写 | 峰值**在飞实例数**从 `[rsc]` 追踪的 permit acquire/release 配对算出，必须 ≤ `min(limit, n)`；线程数只是旁证。**绝不允许按元素数开线程**（历史上 1e6 元素开过 47,724 线程 / 828MB / 150s） |
| `03_garbage` | 垃圾代码：畸形 DSL、超长标识符、超深嵌套、非 UTF-8、段序写反、非法槽位、未收敛出口 | 验收**不是"不崩"而是"必须按预期报错"**：要么给出点名式诊断（`RSC-E`/`RSC-W` + 位置），要么明确拒绝。静默通过、退 0、或只丢一个 `RSC-E900` 反映射兜底不说根因，都算缺陷 |
| `04_adversarial` | 随机与对抗：结构化非法组合、自写 LCG 的 token 突变 fuzz、`rscel edit` 的 HTTP 面畸形请求 | 非法组合要求 100% 点名拦截；fuzz 要求不崩、不挂、非零退出必带码；HTTP 拒绝路径不泄露本机路径、服务不被打挂 |
| `05_concurrency` | 并发与一致性：并发 `/api/check`、并发 `/api/save`、失败路径的退出码 | 各路响应互不串内容、`Content-Length` 与正文字节逐路对得上；非法源不许回 `ok:true` |
| `06_repro` | 可复现性：同源连编两次、冷构建 vs 缓存命中、同程序连跑两次 | `.rs` 与 `.map.json` **逐字节**一致；比的是生成物字节而不是可执行文件字节（后者编了路径与链接器时间戳，两次独立编译必然不同） |

## 饱和跑法 / Saturating runs

默认规模是"CI 里几分钟跑得完"那一档。要打满，放大这几个环境变量即可（都在 `lib.sh` 与各分类脚本顶部读一次）：

```bash
RSC_STRESS_CELLS=20000 RSC_STRESS_ITEMS=2000000 RSC_STRESS_DEPTH=2000 \
RSC_STRESS_FUZZ_N=1000 RSC_STRESS_HUGE_ITEMS=20000 RSC_STRESS_IDENT_LEN=1000000 \
  bash stress/run.sh --apply --label saturate
```

| 变量 | 默认 | 管什么 |
| --- | --- | --- |
| `RSC_STRESS_CELLS` | 2000 | 结构类用例的 Cell 数（**4000 起 `graph` 栈溢出**，那是已登记缺陷，不是这套台子的故障） |
| `RSC_STRESS_RATIO_CELLS` | 20000 | 比值腿的大规模（对照腿取它的 1/4）；规模不够大时启动成本吃掉信号，闸门会自己记 SKIP |
| `RSC_STRESS_ITEMS` | 20000 | 宽 fan-out 的元素数 |
| `RSC_STRESS_DEPTH` | 500 | 递归深度 |
| `RSC_STRESS_HUGE_ITEMS` | 200 | 巨大上限那一格的元素数（在飞实例数那一腿，便宜） |
| `RSC_STRESS_THREAD_ITEMS` | 30000 | 线程旁证那一腿的元素数——要跑够长 PowerShell 才赶得上 |
| `RSC_STRESS_THREAD_CAP` | 32 | 线程数旁证的天花板（池 ≤ limit + supervisor + 主线程） |
| `RSC_STRESS_FUZZ_N` | 200 | 突变 fuzz 例数（批次口径要求每轮 ≥ 1000） |
| `RSC_STRESS_SEED` | 20261018 | LCG 种子；同一个种子跑两次结果一致，失败样本可复现 |
| `RSC_STRESS_IDENT_LEN` | 200000 | 超长标识符字符数 |
| `RSC_STRESS_NEST` | 5000 | 透传表达式的嵌套层数 |
| `RSC_STRESS_PROFILE` | `debug` | 生成物档位；`debug` 带 `[rsc]` 追踪行（permit 峰值那一判据要靠它），`release` 没有追踪行 ⇒ 相关条目自动 `SKIP` 并说明原因 |
| `RSC_STRESS_WATCHDOG` | 30 | 单条垃圾样本的**活性**上界（秒）。这不是性能门禁，是"还在动"的证据：超时就记 FAIL |
| `RSC_STRESS_WORK` | `target/stress` | 中间产物目录（在 `.gitignore` 里） |

## 现在有几条是红的（别去改判据）

`--apply` 在 `v0.1.1-a` 同代的编译器上跑出 **4 条 FAIL**，四条都已经登记进 `docs/05` 并写明了
**为什么这一格该红**：P1-30（`g.W99` 越界槽位交默认值）、P1-31（巨大 `concurrent_limit` ⇒ 按元素开线程）、
P1-32（非字面量上限过不了 rustc 却只给 `RSC-E900`）、P2-㉓（`check` 的净耗时超线性，指数 ~1.4 往 2 漂）。
还有一条按默认规模是绿的、调大就现形：P1-33（`RSC_STRESS_CELLS=4000` ⇒ `graph` 栈溢出）。

**修的是被测的编译器，不是判据。** `lib.sh` 里每一条判据旁边都写了它的理由与口径来源，
把 `FAIL` 改成 `PASS` 的那条路只有一条：让编译器真的做到那件事。
（唯一的例外是 `expect_reject` 认了"IO 层点名根因"这一族——非 UTF-8 根本没有契约码，
退 3 + 一句 `cannot read … valid UTF-8` 就是"明确拒绝"，那一处放宽写死在码表边上，不泛化。）

## 三个必须知道的坑

1. **`--debug` 生成物每个实例打 6 行 `[rsc]` 追踪**。200 万元素 = 486MB stdout（实测踩过）。
   所以运行大样本时 stdout 一律倒文件再过滤，断言用去掉 `^[rsc]` 之后的业务输出。
2. **取码先赋值再 `$?`**。命令后面接管道再取 `$?`，拿到的是管道末端那条的退出码。
   Windows + Git Bash 下 `rscel build` 的产物**不带 `.exe`**，按 `.exe` 去调用得到的是
   shell 的 127，那不是被测对象失败。

3. **Windows/Git Bash 的后台 `$!` 不是 Windows ProcessId**。04/05 的常驻服务统一按
   「镜像名 + 本次夹具目录 + 本次端口」反查真 PID 再回收，并在 EXIT trap 里复核零残留；
   不要改回按镜像名一把杀或按 `$!` 盲杀。回归（只 mock 进程查询，不起真实服务）：
   `bash stress/tests/server_cleanup_test.sh --apply`。

## 失败样本怎么看

每条 `FAIL` 行自带样本路径与读数。中间产物都在 `target/stress/`（不入库），
其中 `adv-fuzz/m<i>.rscel` 的 `i` 就是 `RSC_STRESS_SEED + i*7919` 那一步的 LCG 状态 ⇒
同一 `--seed` 重跑 `--only 04` 可以逐字复现。登记缺陷时把**最小复现命令**一起写：

```bash
./target/release/rscel.exe check target/stress/adv-fuzz/m7.rscel
```
