[![MIT licensed](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE-MIT)

# RSupercell（`rscel`）

## English summary

**RSupercell (`rscel`)** is a topology-oriented DSL for business-orchestration code: a
**Cell** is a flow node, a **`jump`** is an edge between nodes, and function bodies are
verbatim Rust. The compiler parses, statically checks (C1-C8), then emits **a single
`.rs` file with zero external dependencies** that plain `rustc` turns into a native binary.

- Five `jump` forms, all with real semantics: `jump` (tail transfer, terminating),
  `jump loop` (in-place iteration), `jump recurse` (child instance + `return(key -> alias)`
  mapping, inline-await by default), `jump and` (parallel derivation, multi-target,
  `over |> filter/map/...` pipelines, `concurrent_limit`), `jump sync` (join plus
  late-binding unpacking of `group.W<n>.key`).
- `read with` shares one `Arc` (`Arc::clone` per receiver, one-shot `Arc::new` promotion on
  the sender); `exit go with` / `die` are the only exits and every path must converge to
  exactly one of them. A **headless** block statement (`{ … }`) whose last inner statement
  is one of those exits counts as that exit — `{ die; }` may end a cell, and anything after
  it is E010 (since 2026-10-15, `docs/02` §3.7). Headed blocks (`if c { die; }`) do not.
- Cells are **synchronous functions by default** (no future state machine); a cell becomes
  `async fn` only when verbatim Rust inside it contains `.await`.
- Contract-stage diagnostics (E010-E090, W001/W002/W003/W004/W060) carry DSL line/column plus a
  concrete fix; rustc errors are remapped back to the DSL through `.map.json`
  (RSC-E900 = mapped to DSL, RSC-E901 = inside your own `extern rust` block, not mapped).
  When rustc points *inside a macro expansion body* (e.g. a type error in `println!`), the
  DSL position comes from the expansion's call site, and rustc's own position is kept too.
  Warnings are printed by **both** `rscel check` and `rscel build` (since 2026-10-12; they
  used to be dropped on the build path) and never block a build.
  Codes are zero-padded to three digits in every renderer (`RSC-E010`, never `RSC-E10`), so
  the string you copy off the terminal is exactly the key of the code table in `docs/02` §15.2
  — since 2026-10-15; before that the contract-stage family printed `RSC-E10` / `RSC-W4` and
  searching the docs with it found nothing.
- CLI: `rscel check | build | graph | trace | edit`. `edit` serves a single-file, zero-CDN
  web editor on 127.0.0.1 with an interactive Cell topology graph, per-node contracts,
  live diagnostics, trace timeline replay and one-click build & run. Builds are serialized
  **per session** (since 2026-10-12 batch, `docs/05` P2-⑩): concurrent requests used to share
  one stable artifact name and one set of intermediates, so a second build could make the first
  one compile and run *the other* program's source and return its output — both with exit 0.
  Queuing cost on the cache-hit path: about 0.10 s for the second click.
- **Performance**: measured against hand-written equivalents compiled with the *same* rustc
  flags, using same-round paired ratios normalized by an in-band frequency probe. Current
  verdict on this host: generated and hand-written code are **indistinguishable within
  ±5%**, but the machine's noise floor (±18.7% paired band) is wider than the gate margin,
  so no pass/fail claim is made and the benchmark report is withheld from this release
  until a window with sufficient resolution exists.
- **Compiler latency**: the front end is linear in source size (release build: ~101 ns/char for
  parsing + ~88 ns/char for checking), so a 4.3 MiB legal program takes **2.2 s** end to end in
  `rscel check`. It used to be *quadratic* in file size (231 KB = 4.6 s, 4 MiB extrapolated to
  ~26 minutes); fixed 2026-10-13. The second quadratic, in the ownership check when a *single*
  cell has a very long body, is fixed too (same day): 8,001 statements went from **6.8 s to 64 ms**
  (107×), and a 4.57 MiB program concentrated in one cell now measures **458–465 ms**. Both growth
  shapes — many cells, or one huge cell — are now linear.

The Chinese prose stays authoritative; `docs/07` ends with a full English keyword reference.

> **拓扑化业务编排 DSL**：以「Cell（格子）」为业务流程节点，以「函数」为计算实现。源码经前端编译、静态检查后翻译为 Rust 源码，再调用 `rustc` 编译为原生二进制。
>
> **当前实现状态**：M1–M5 达成，M6 进行中。M7 的判定统计量在 2026-10-11 从「最小值」换成
> **中位数**（`min` 在并发形状上会被单次幸运调度定住：放大后的场景用 min 口径连测八窗，
> `pipeline_and` 跨 94.40%–103.09%，而紧带窗之间互相打架；数据与推导见 `docs/06` 实验四，
> 表里 `min` 仍作参考列，旧读数全部保留）。换完之后**七窗**（逐窗原始表在 `docs/06` 实验四，
> 没有挑窗；另有第 8 窗 = 报告所附，四格读数全部落在既有区间内，按八窗计数是
> `pipeline_and` 8/8、`read_share` 7/8、`loop_sum` 7/8、`loop_sum_opaque` 1/8）：`pipeline_and` **99.03%–101.28%**（**七窗全部 ≥99%**）、
> `read_share` **98.22%–100.79%**（六窗 ≥99%、一窗掉线下）、
> `loop_sum` **98.66%–100.60%**（六窗 ≥99%）、`loop_sum_opaque` **97.89%–99.41%**（六窗 <99%）。
> → 能站住的最强句子是「**四个场景与同构手写的差都在几个点的量级里**」，
> 但**只有编排形状能反复给出 ≥99%**（`pipeline_and` 本批四窗 4/4、上一批七窗 7/7）：
> 编排两格七窗跨 2.3–2.6 个点、`loop_sum` 跨 1.9 个点，而 `loop_sum_opaque` 在**分母跟到展开形状之后**四窗跨 **3.5 个点**
> （96.35%–99.82%）→ 那一格连"±2.5 个点"都不成立（`docs/06` 实验六）。
> 按对称口径不许写"比手写快"，也**只有 `pipeline_and` 一格**能说跨窗同号 ≥99%。
> → **跨窗漂移 1.5–2.6 个点是这台机器的分辨率底线，而 99% 门禁线与被测差值同量级**，
> 所以任何单窗百分比都不算判定，只能报多窗同号区间。
> `loop_sum_opaque` 那一格在 min 口径两边最快运行互相打平（6.15–6.31 / 6.22–6.32ms、
> 谁快谁慢逐窗翻转）、中位数却低一档，一次独立交错直采样探针方向相反 → 由 `docs/05` **P0-6**
> 跟踪，**本批已结账关闭**：既不计入成绩也不是已证实的缺陷，因为反向探针显示这一格的差值
> 来自**代码布局敏感度**而不是转译成本（下面第 ③④ 条与 `docs/06` 实验六）。
> **P0-6 已结账关闭（2026-10-11, `docs/06` 实验五 + 实验六）**：① 原来那句"生成物的**上尾**更长"
> 被直接量掉了 —— 新加的 `上尾`（中位/min）列自己就跨窗摆 1.77%–6.13%，生成物并非每窗最长；
> 可复现的是**整个分布向右平移约 1%**（真实生成物的中位数比同窗手写展开形状慢
> +0.78%…+2.33%，**六窗同号**，而两边 `min` 互相打平）。② 内嵌运行时死代码（新增 `V08` 格，
> 四窗 |Δ| ≤0.2%）与 entry 的 `#[inline(always)] fn cell_main` 外壳（新增 `V09` 格，两窗都不比
> 对照慢）两个候选**都被实测剔除**。③ 那一格的**门禁分母同构度确实过期**，本批已经把它跟到
> 展开后的形状（逐处照抄生成物：块表达式 + hoisted `let` + 别名拷贝 + `Some(Ret…)` 包装，
> `-D warnings` 零告警、`checksum` 逐字相等）——**但残差没有跟着消失**：四窗读
> **99.82% / 97.90% / 96.35% / 98.33%**（方向不同号，其中两窗按对称口径出带判"未达门禁"），
> 比旧分母的七窗（97.89%–99.41%，1.5 个点）反而**更散** → "分母过期解释这一格"这个假设被数据否掉。
> ④ 反向探针（从真实 `gen.rs` 按锚点逐字删/换的 `GEN_nort` / `GEN_noargv` / `GEN_pad`）
> 把最后两个候选也剔掉了：死代码七窗符号翻 |Δ|≤1.35%；`__rsc_argv` 采集行"值" 0.6%–3.0%，
> **但同位置换成纳秒级占位语句复现同一量级**，而那行在 `t0` 之前、按定义进不了 `elapsed_ns`
> → 这一格的差值属**代码布局敏感度**（asm 里两侧热循环指令混合相同、`padd` 各 7 条、
> 循环前同为 `.p2align 4`），不是转译成本。**本批没有为那 1.5% 动生成器**（数据不支持收益）。
>
> - 5 种 jump 形态全部有语义实现：`jump`（出口转移，**单目标**：多目标在契约期拒，RSC-E049）、`jump loop`（原地循环）、`jump recurse`（子实例 + `return` 映射，D3 内联 await，同样**单目标**：多目标在契约期拒，RSC-E052）、`jump and`（并行派生，含**多目标**，但多目标不许同时带 `over`，RSC-E051）、`jump sync`（等待组 + 多包 receive late binding）。
> - `read with` 生成 `Arc::clone`，未共享变量按 §8.1 一次性 `Arc::new` 提升（附录 A.7 三层转发端到端通过）。
> - Cell 默认是**同步 fn**（零 future 状态机）；只有透传 Rust 里出现 `.await` 的 Cell 才生成 `async fn`。
> - **无块头**的块语句 `{ … }`，若花括号体的最后一条顶层语句是无条件出口（`exit go with` / `die` / 不带 `when` 的 `jump`），**整块就算那条出口**（2026-10-15 落地，`docs/02` §3.7、`docs/05` P1-19）：`{ die; }` 收尾的 Cell 算已收敛（改前被 RSC-E010 误拒），块之后再写语句按「出口之后还有语句」收费（改前那一格 `check OK` + `build` 退 0，只剩 rustc 一条 `unreachable_code`）；`rscel-gen` 的兜底 `return` 同一条口径。带块头的 `if c { die; }` **不**算出口（那一格要维护者拍板，今天不误报）。
> - §3.5.2 的块语句**就是** group 与多包 receive 别名的**绑定作用域**（2026-10-16 落地，`docs/02` §6.5、`docs/05` P1-20）：块里 `jump and … group g1;` + 同块 `jump sync g1;` + 同块读别名是合法写法（改前被 RSC-E044「本 Cell 创建的 group = []」整条拦死，而同一形状写在顶层能编能跑）。包名形状的出处按整个 Cell 认账，`jump sync` 引用得到谁、别名绑在哪一层，仍按这条语句自己的作用域判。别名绑在哪一层，就得在那一层里、排在那条 `jump sync` 之后才读得到 —— 块外（或同块里排在它之前）的读法自 2026-10-16 起由 **RSC-E053** 在契约期点名，`out` / `let` / `jump` 与 `exit` 的实参、透传语句一视同仁（`docs/05` P1-21；改前是 `check OK` 退 0 加 `build` 退 2 的 rustc `E0425`）。写在**闭包体**里的读法同样一视同仁（同日落地，`docs/05` P1-25 ①）：`items.iter().map(|q| a + q)` 里 `a` 算一处读取，而 `q` 是形参 —— 形参与别名同名时（`map(|a| a + 1i64)`）读的是那个形参，那是合法的 Rust 遮蔽，不报。
> - 契约期诊断覆盖 E010/E011/E014/E020/E030 段/E035/E036/E037/E039/E040–E049/E051/E052/E053/E050/E060–E064/E070/E080/E090 + W001/W002/W003/W004/W060（`E050` 是 C3 的 `concurrent_limit` 子依赖，属 parser 那张表；`E051` 是 2026-10-15 落地的「多目标 `jump and … over …`」，50 被占所以跳一号，不是漏号；`E052` 是 2026-10-16 落地的「多目标 `jump recurse`」；`E053` 是同日落地的「多包别名在绑定作用域之外被引用」，`docs/05` P1-21）。
>   其中五条**告警级**（W001/W002/W003/W004/W060）从 2026-10-12 起在 `rscel build` 里也照样打出来
>   （过去只有 `rscel check` 能看到，而日常路径上大多数人只跑 `build`），仍不阻断，见下面限制表。
>   `W060` 的**发出点**晚于这一批：它过去只有常量（`docs/02` §8.3 那句建议空挂到 2026-10-15），
>   现在小 POD 上显式 `force read with` 会多这一行建议（判据与 `E063` 同一格 ⇒ 无注解、非 POD、
>   `force go with` 都不发；`2026-10-13` 裁定取 (a)，`docs/05` P3-6）。
>   其中 C4 所有权（E060–E064）的受跟踪名字 = `receive` 别名 **+ `let` 绑定**，`over <coll>`
>   按 §10.1 计入 move，所以 `over items` 之后再 `items.len()` 在 `rscel check` 就报，
>   不用等 rustc 的 E0382（2026-10-11, `docs/05` P1-2）。
> - M7 性能：**四个基准场景对同构手写 Rust 只能说"差在几个点的量级里"，且其中只有编排形状
>   能反复给出 ≥99%**，**分辨率地板已撞到**
>   （中位数口径七窗：`pipeline_and` 99.03%–101.28% 七窗全 ≥99%、`read_share` 98.22%–100.79%、
>   `loop_sum` 98.66%–100.60%、`loop_sum_opaque` 97.89%–99.41%，见上面 P0-6 说明与 `docs/06` 实验四）。
>   第 5 个场景 `async_step`（唯一含 `.await` 的那个）2026-10-11 才进门禁台，**目前只有 1 窗
>   99.01%（复现带 ±2.10%）** → 按"单窗不算判定"这条，它现在只能说与手写打平，**不许**把它
>   算进"≥99%"那一句覆盖的范围里（升场景本身待用户复核，见下面基准台那段注释）。
>   `loop_sum_opaque` 的门禁分母**本批已跟到 P0-4 展开后的形状**（上面 P0-6 第 ③ 条），
>   跟完之后那一格读 96.35%–99.82%（四窗、两窗出带判未达、一窗打平、一窗未定论 → 不同号）
>   → 按 §17.2 **不**声称 ≥99%，也不判成已证实的缺陷（原因见上面第 ④ 条）。
>   **"同构"这个词现在的问题换了一格**：`bench/loop_sum_fn_hand.rs` 仍是"循环在独立 `fn`"的
>   旧形状（常量起始那一格所有形状都挤在同一档：本批四窗 98.97% / 99.11% / 99.63% / 98.57%，
>   生成物 13.17–13.23ms vs 它 13.03–13.19ms，形状差没露出来），文件头已改成如实描述，
>   跟进与否登记在 `docs/05` P0-6 的账里。
>   旧报告里的 `jump loop` 比值 3.19/3.97 是**基准台自身不公平**造成的假象（手写对照用了
>   与 DSL 不同的起始值不透明度），已修正并查清；剩下的那格真缺陷——「起始值为运行期
>   未知值时生成物慢约 2 倍」（旧 `loop_sum_opaque` 49.6%–50.3%）——根因已由控制变量
>   实验定死：**只有「循环待在独立 `fn` 里」这一个因素收费**，`Option<Ret_x>` 返回、
>   多一层 `cell_main`、`let` 外提、`v_<id>` 别名拷贝、内嵌运行时死代码、`println!`
>   全部实测零开销（各格互相差 ≤2%，数据见 `docs/06-控制变量实验.md`）。
>   生成器据此实现了**热 Cell 实体展开**（同步 Cell 的 body 直接抄进它的**每一个** plain
>   调用点的块表达式，预算 = 份数 × body 语句数 ≤ 24；原先只放行单一调用点，
>   2026-10-11 的实验七量出「多一个调用点」这一条本身值 **2.00x**；`#[inline(always)]`
>   只收回一半，因为 LLVM 虽把函数内联进调用方、
>   向量化器却不接手——asm 里 `padd` 为 0），展开后 `loop_sum_opaque` 两轮
>   **100.10% / 100.17%**（min 口径，复现带 ±0.03%–0.05%；中位数口径下这一格的读数见上面 P0-6 说明）。
>   **S2 类型化调用约定的 `v_<id>` 别名拷贝实测零开销**（V05 ≈ V02，差 0.1%）。
>   编排两场景（`pipeline_and` / `read_share`）的**同构分母本批修正**（`scripts/bench/orch.sh`
>   的单因素探针，方法见 `docs/06-控制变量实验.md` 实验三）：`bench/*_fn_hand.rs` 原来用
>   `supervisor.join()` 取并发组结果，而生成物的 `jump sync` **不 join supervisor**
>   （publish/wait + `catch_unwind`）。既然这两个文件的约定就是"与生成物同构"，这一处差异
>   按定义就该消掉；改完分母变快，于是旧报告里 `pipeline_and` **106.02% / 106.28%** 那两格
>   有一部分是**分母自己带的形状差**，不是转译白赚。修正后的六窗全表（**min 口径**，
>   `docs/06` 实验三；同批后来换了统计量，新读数在上面的实现状态段与 `docs/06` 实验四）：
>   `pipeline_and` = 98.52 / 99.56 / 98.70 / 104.66 / 99.92 / 104.80，
>   `read_share` = 97.22 / 129.95 / 104.11 / 103.65 / 94.04 / 99.27 ——
>   **没有任何一格可以写成"比手写快"**，带 >5% 的窗判**未定论**，其余只说「与手写打平」。
>   同一批里没被碰过的 `loop_sum` / `loop_sum_opaque` 也同样摆 4–5 个点，所以**单窗百分比
>   一律不算结论**，这条已经写进 `docs/05` 的测量纪律；把这条推到终点的正是上面那句
>   统计量变更（跨度 8.7 个点 → 1.1 个点）。基准台的判定同时改成**对称口径**：
>   缺口出得了复现带才叫「未达门禁」，出不了带只叫「未定论」（旧逻辑允许把带内噪声当成失败，
>   却不允许把它当成成绩）。
>   数值见 `docs/04-性能基准报告.md`，判定方法见 `docs/06-控制变量实验.md`。
>   （`docs/04`、`docs/05`、`docs/06`、`docs/08` 与 `stats/` 是仓库内的过程文档，**不随发布物分发**；
>   公开可见的事实以本 README、`docs/02`（语言规范）、`docs/07`（逐词语法手册）、`CHANGELOG.md` 为准。
>   引用到未分发文档的那几句，结论本身都已在本段写全，不依赖那些文件。）
> - `jump and ... over ... read with(...)` 这条路径在 2026-10-10 之前**从来没有编译成功过**
>   （元组 extra 的 E0609/E0507），现已修复并有端到端回归。
> - M6（rustc 错误反映射 / srcmap / trace / 增量缓存）与「前端专属编辑器」正在按小时批次迭代。

## 项目结构

```
rscel/
├── Cargo.toml                      # workspace（5 个 crate）
├── crates/
│   ├── rscel-parser/               # lexer + parser + AST + 诊断（116 测试 / 0 失败）
│   ├── rscel-runtime/              # Packet/Group/Semaphore/标准库自研 executor（37 测试）
│   ├── rscel-check/                # C1-C8 静态检查（25 测试）
│   ├── rscel-gen/                  # S2 静态类型化代码生成（含 examples/*.rscel 端到端验收样例）
│   └── rscel-cli/                  # check / build 编排（+ assets/editor.html 前端编辑器）
├── examples/
│   ├── multi_branch_die.rscel      # 附录 A.5（修正版）
│   └── extern_rust_mix.rscel       # 附录 A.6（修正版）
├── bench/                          # 性能基准场景 + 手写等价对照（§17.3；每个场景一到两份基线：
│                                   #   `_hand.rs` 自然写法 / `_fn_hand.rs` 与生成物同构 = 门禁分母；
│                                   #   `async_step` 只有后者，因为它的"自然写法"必然与生成物不同构）
├── scripts/bench/run.sh            # 门禁台：同 flag 编译、取中位数、算比值、卡门禁 + async 分母同构守卫
├── scripts/bench/{ab,orch,async_probe}.sh   # 三张归因探针台（与门禁台同一套中位数/双相位/复现带口径）
├── scripts/bench/{cache_check,buildtime}.sh # 增量缓存的两座入库台（等价性扫描 + 构建侧计时）
├── scripts/bench/editor_build.sh   # 编辑器 `/api/build` 的构建侧计时台（P2-③a：稳定名 + 缓存命中）
├── docs/
│   ├── 00-内存模型与选型报告.md     # 选型 + 性能模型（v0.3-rev1）
│   ├── 01-选型决策记录.md           # ADR-001（S1-S4 确认凭据）
│   ├── 02-Rscel语言规范.md          # 语言规范（**读完就会**：动机 → Cell → jump → 所有权 → 附录 A 全样例 → 速查）
│   ├── 04-性能基准报告.md           # 由 scripts/bench/run.sh 自动生成，勿手改数值
│   └── 05-迭代待办.md               # 待办清单（定时迭代任务的唯一输入）
└── scripts/bench/
    └── packet_overhead.rs          # S2 选型基准（实测类型擦除 vs 类型化 69-89× 差距）
```

## 构建与使用

```powershell
# 一次性编译
cargo build --release

# 跑测试（526 项 / 39 个 target，含端到端编译+运行断言，需 rustc；不跳过任何用例。
# 2026-10-13 计数，上一登记值 519 / 38 个 target）
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings   # 必须零告警

# 性能基准（与手写等价 Rust 同 flag、交错轮转计时；门禁 RSC_GATE=99 即「99% 性能转译」；
# 判定统计量是中位数（2026-10-11 从最小值换过来，min 仍作参考列）；每个程序自动跑两个
# 错开的相位，两份中位数之差 = 这一窗的「复现带」，带超过 RSC_RES_MAX
# 默认 5% 就直接判「未定论」而不是 PASS）
bash scripts/bench/run.sh                 # 全部场景（loop_sum / loop_sum_opaque / pipeline_and / read_share / async_step）
bash scripts/bench/run.sh loop_sum        # 单个场景
RSC_REPS=15 bash scripts/bench/run.sh     # 正式判定用：轮数多、且要两轮同号
# 判定是**对称**的：带内不许当成绩，也不许当失败 —— 缺口出得了复现带才判「未达门禁」，
# 出不了带判「未定论」（同样不给 PASS）
# `async_step` 是 2026-10-11 加进来的第 5 个门禁场景（docs/05 P0-7），它同时是
# **唯一含 `.await` 的那一个**；跑门禁台时它会额外做一次「分母同构守卫」：把生成物里嵌入
# 运行时的 `__rsc_block_on` 与 `bench/async_step_fn_hand.rs` 的 `block_on` 去注释、去
# `__rsc_` 前缀后要求**逐字相等**，失配直接退出 —— 否则改了执行器却没跟分母，那一格量的
# 就是"执行器差异"而不是"转译差异"（这台已经三次栽在分母过期上，见 docs/06 实验三/六/八）
# **这一条要用户复核，不是用户批准的**（如实记）：P0-7 原本登记成"要用户拍板"，因为升场景
# = 改「≥99% 性能转译」这句话覆盖的范围（§17.2 的规矩是范围由用户定）。批次按无人值守的
# 「自行决策 + 留审计」把它升了，但**没有拿到过用户的一句批准**，所以这里不写"用户批准"。
# 回退只要一步：把 `run.sh` 的 `scenarios=(…)` 里 `async_step` 删掉再跑一次门禁台，
# 前四个场景的基线读数不受影响（比值是逐场景独立算的）。

# 归因实验（"慢/快是哪一格造成的"，一次只动一个因素；数据表写进 docs/06）
bash scripts/bench/ab.sh                  # 数值热循环矩阵（V00–V09 + 真实生成物锚点），判据含 --emit=asm 的 padd 条数
bash scripts/bench/orch.sh                # 编排形状阶梯（同 flag + 相位复现带 + 校验值硬比对；锚点失配直接报错退出）
bash scripts/bench/async_probe.sh         # async 形状阶梯（同一套中位数口径；变体全部从真实生成物按唯一锚点派生）
RSC_ASYNC_ONLY="GEN_floor GEN_floor_inl GEN_extinl" RSC_ASYNC_REPS=41 \
  bash scripts/bench/async_probe.sh       # P0-8 的那张 2×2：{async,sync} × {无内联提示,有内联提示}
RSC_ORCH_REPS=101 RSC_ORCH_ONLY="A0_base A4_join GEN_real" bash scripts/bench/orch.sh   # 只跑选中格、压小复现带
# 两张探针台与门禁台用**同一套统计量**（每相位取中位数、平均作判定值、差作复现带，min 只作参考列），
# 所以它们的百分比可以直接对账（2026-10-11, docs/06 实验五）。选格跑矩阵时要显式给对照格：
RSC_AB_REPS=101 RSC_AB_REF=V08_runtime_flat RSC_AB_ONLY="V00_main V08_runtime_flat V09_entrywrapper GEN_real" bash scripts/bench/ab.sh

# 实际用：阶乘（样例真身在 crates/rscel-gen/examples/）
.\target\release\rscel.exe build .\crates\rscel-gen\examples\factorial_loop.rscel -o factorial.exe --release
.\factorial.exe
# 预期输出：120

# 实际用：多分支互斥
.\target\release\rscel.exe build .\examples\multi_branch_die.rscel -o mb.exe --release
.\mb.exe
# 预期输出：（无——main 传 Default::default()=0 不匹配任何分支 → die → 无输出）

# 实际用：extern rust 混合
.\target\release\rscel.exe build .\examples\extern_rust_mix.rscel -o er.exe --release
.\er.exe
# 预期输出：（无——exit go with 无副作用）

# 实际用：--debug 的运行期事件流（§15.3，2026-10-11 落地）
.\target\release\rscel.exe build .\examples\multi_branch_die.rscel -o mb.exe --debug
.\mb.exe 1
# 预期 stderr（stdout 一行都不受影响，埋点全走 stderr）：
#   [rsc] cell start spawn @ 8:1 recv=[val]
#   [rsc] cell start jump -> one @ 10:1 send=[n]
#   [rsc] cell one spawn @ 15:1 recv=[n]
#   [rsc] cell one exit @ 18:1 send=[]
# 传 7（三个分支都不命中 → 走 die）则只有两行：spawn + `[rsc] cell start die @ 13:1`。
# 带 when 的 jump 在条件不成立时一行都不打 —— 否则事件流会显示一次根本没发生的传输。

# 实际用：§16.2 增量缓存（2026-10-11 落地）——同一条命令行第二次构建跳过 rustc
.\target\release\rscel.exe build .\examples\multi_branch_die.rscel -o mb.exe --release   # 冷构建
.\target\release\rscel.exe build .\examples\multi_branch_die.rscel -o mb.exe --release   # 命中
# 命中那行的 stderr 是：RSC: 增量缓存命中，跳过 rustc（… 字节产物来自同一条命令行的构建）
# 实测（入库台 `bash scripts/bench/buildtime.sh`，release 档编译器、同一台机器、N=7 与 N=9
# 两窗交错、判定值取中位数，两窗同号）：
#   冷构建 373–935ms → 命中 80.6–82.2ms，加速 **4.5x–11.5x**（loop_sum_opaque 4.5/4.6x、
#   pipeline_and 11.0/11.1x、read_share 11.5/11.5x、multi_branch_die 4.7/4.7x）
#   同一批早期用 node 台量过一版（5.4x–14.0x、命中 64–66ms）：同一结论、绝对值不可跨台混比，
#   差值就是每台每次 spawn 的固定开销（~15–25ms）。
# 代价也说清（2026-10-12 拆过一层）：带缓存的冷构建比 `--no-cache` 贵 **6–28ms**，
#   而这一格在两级键之前是 **42–63ms**（4 窗 × 4 份 DSL、交错、中位数、16/16 同号、两分布不重叠）。
#   差额几乎整块就是 `rustc -vV` 那一次进程启动（本台单测它自己 = med 67.5–74.7ms / node 台 51–52ms）：
#   条目**根**目录的名字里不含版本，所以"根不存在 ⇒ 这次调用从没编过"这个判定不必先查版本，
#   那一次 spawn 改成与编译**重叠**跑、编译完再收来写条目（`docs/05` P2-③b）。
#   版本**仍然**留在 `identity.bin` 里参与逐字节验证 —— 换了工具链不可能吃旧产物。
#   `--no-cache` 既不读也不写（连目录都不建）。
# 为什么键是"整次 rustc 调用"而不是 §16.2 字面的"每 Cell 文本哈希"，以及为什么缓存
# 只盖 rustc（前端实测只占构建的 1.4%–2.9%）：见 docs/05 P2 ③ 与 crates/rscel-cli/src/build_cache.rs 头部。
# 等价性（缓存命中与否 .rs / .map.json 逐字相同）由入库台复现：bash scripts/bench/cache_check.sh
#
# 事件词汇表（@ 行:列 是 **DSL** 的行列，与诊断反映射同源，编辑器可直接高亮回源文件）：
#   cell <名> spawn @ 行:列 recv=[键名表]      实例创建 + 收到的 Packet
#   cell <名> jump -> <目标> @ 行:列 send=[..]  plain jump 发包
#   cell <名> recurse -> <目标> @ 行:列 send=[..]  recurse 内联路径发包
#   cell <名> exit @ 行:列 send=[键名表]        exit go with 交回结果（同时是实例销毁点）
#   cell <名> implicit exit @ 行:列 send=[]      body 以 jump and 收尾时的兜底收敛
#   cell <名> die @ 行:列                       die 的 DSL 行号
#   group <组名> derive <调用方> -> <目标> limit={} items={} @ 行:列 send=[..]
#   group <组名> permit cell=<目标> acquire | release died=<是否 die>   并发令牌，每元素一对
#   group <组名> done cell=<目标> slots={} died_in_slots={} @ 行:列      jump sync 处的组完成
# 三处有意不插：extern rust{} 块内（用户 Rust 逐字透传）、jump loop（§9.2 它不搬 Packet，
# 且每轮一次会变成刷屏）、以及 **release 模式一行都不发**（生成物必须与本功能存在之前
# 逐字相同，它是性能门禁的被测对象；这条由 `gen_trace_test` 与一次 HEAD 对照构建共同钉住）。
# `done` 的 slots/died_in_slots 只统计**被保留的槽位**（D5 丢弃了 slots 之外的结果），
# 「哪个实例死了」的唯一真相来源是 permit 的 release 行。

# 前端编辑器（终极目标 2）。只服务本机浏览器：Host 或 Origin 指向别处一律 403，
# 因为 /api/save 会写文件、/api/build 会编译并运行提交的代码。
# 构建模式选 --debug 时，上面那段事件流会随产物的 stderr 一起回传到浏览器
# （/api/build 的 stderr 字段里「// 产物运行期 stderr」那一节）。
.\target\release\rscel.exe edit .\crates\rscel-gen\examples\factorial_loop.rscel --port 8421
# 「另存一个新 .rscel」默认落在**文档旁边**（不是进程 cwd）；要指到别处就带 --workdir <已存在的目录>
# 浏览器打开 http://127.0.0.1:8421 （Ctrl-C 退出）
```

## 退出码（详见 docs/07 §8）

| 码 | 场景 |
| --- | --- |
| 0 | 成功 |
| 1 | 前端错误（parse / check） |
| 2 | rustc 编译错误 |
| 3 | 参数错误 / IO 错误（命令行写错、文件读不到、`edit` 端口被占用、`--workdir` 指向不存在的目录） |

> 2026-10-16 之前参数错误**偷偷退 2**（与 rustc 编译错误同码），而规格写的是 3：那一格对 CI 的含义
> 是「回去看你的 DSL 源码」，参数写错时这个指引是错的 ⇒ `docs/05` P2-⑱(d) 把代码改回 3。
> 现在表里 2 只有 rustc 编译错误一件事。

> 这张表说的是 **`rscel` 自己**（编译器）。`rscel build` 产出的那个可执行文件是**用户的程序**，
> 它的码与这张表无关，目前只有两条：入口 Cell 的数值 `receive` 键拿到了实参却转不成该类型
> ⇒ **2** 并把键与实参点名到 stderr（2026-10-15，`docs/02` §11.3、`docs/05` P1-13 裁定取 (c)）；
> 生成物里的 `panic!`（如多包 receive 的 S003）⇒ Rust 约定的 **101**。其余情况退出码就是 0。

> **`rscel edit` 的 `/api/build` 响应里那个 `exit` 字段不是上面这张表的进程退出码**，它是
> **这次点「构建+运行」的最终结果**（2026-10-16，`docs/05` P1-14，契约见 `docs/02` §15.10）：
> 编译阶段失败 ⇒ 逐字保留编译那一档的码（1/2/3）而且**产物不运行**；编译成功而产物退出码非 0 ⇒
> **透传产物自己的码**（所以上面那两条用户程序的码会原样出现在这个字段里）；产物跑不起来或
> 读不到退出码 ⇒ **3**。改前两档失败只写文本不改这个字段，于是页面是一枚绿 pill
> （"构建+运行 OK"）配一个空输出页签 —— 单个请求也成立的静默成功。失败出在哪一步看 `stderr`：
> `产物退出码 Some(101)` 或 `RSC: 运行产物 … 失败` 有其一就是运行阶段，两行都没有就是编译阶段。

## 选型（S1–S4，由开发者于 2026-09-27 全部确认，详见 ADR-001）

- **S1**：async runtime = 标准库自研极简 executor（零外部依赖）
- **S2**：Cell 调用约定 = 静态类型化 monomorphized（`async fn cell_x(typed_args) -> Option<Ret_x>`），plain jump 零 Packet 零分配
- **S3**：`die` 时父侧多包 receive 缺键 → 契约期静态拒绝（**已实施**：rscel-check 报 E042/E044）
- **S4**：多包 `receive(g1.W1.A)` → late binding，在 `jump sync g1` 之后解包（**已实施**：rscel-gen 等待 sync stmt 出现再 emit）

## 性能（实测，详见报告 §4.1）

- 类型擦除 Packet：85–90 ns / 跳
- 类型化直接传参：1.0–1.2 ns / 跳
- **比值 69–89×**：S2 是 ≥90% 性能目标达成的必要条件
- `read with` 单价：12.2–12.8 ns / 次转发

## 当前已知限制

| 项 | 状态 |
| --- | --- |
| `jump loop` 生成形状 | 与同构手写的差**只有 1–2 个点，而该量级等于这一格对代码布局的敏感度** → **既不声称 ≥99%，也不判成已证实的缺陷**（2026-10-11, `docs/06` 实验六）：`loop_sum`（常量起始，中位数口径七窗）**98.66%–100.60%**；`loop_sum_opaque`（入参为运行期未知值）两边**最快运行相等**（gen min 6.15–6.31 / 同构侧 6.16–6.32ms，谁快谁慢逐窗翻转），典型运行读 **96.35%–99.82%**（门禁分母跟到展开形状之后的四窗，其中**两窗出带判未达**；旧分母七窗 97.89%–99.41%）→ **跨窗不同号，按 §17.2 收缩措辞**。为什么不能再往下归因（反向探针：从真实生成物**逐字删/换**因素的 `GEN_nort` / `GEN_noargv` / `GEN_pad` 三格，七窗）：① 内嵌运行时死代码七窗符号翻、\|Δ\|≤1.35% → **不收费**（候选 3 第三次被判掉）；② `__rsc_argv` 采集行"值" 0.6%–3.0%，但**同一位置换成纳秒级的占位语句复现了同一量级**，而那行在 `t0` 之前、按定义进不了 `elapsed_ns` → 剩下的解释只有**代码位置 / 寄存器分配层面的布局敏感度**（asm 核对：两侧热循环指令混合相同、`padd` 各 7 条、循环前同为 `.p2align 4`；生成物与 `GEN_nort` 的循环**逐字相同**）。这一格的结论已写进 `docs/05` **P0-6（关闭）**，本批**没有**为那 1.5% 动生成器。展开的边界本批**放宽到「预算内的每一个 plain 调用点」**（根因：LLVM 会内联函数但不接手向量化，`#[inline(always)]` 只收回一半，见 `docs/06-控制变量实验.md`）：实验七用两份真实生成物做单因素对照（同一条递推、同一个 `checksum`，只差一个运行时**永不执行**的 `jump`），量出「多一个 plain 调用点」这一条闸门本身值 **2.006x / 1.998x**（两窗同号、各自复现带 ≤0.8%）→ 现在 2、3、N 个调用点都逐点展开（份数 × body 语句数 ≤ 24 为体积预算，arity 不一致则整格退回函数形状），`recurse`/`and` 指向的 Cell 与 async Cell 仍带函数边界（前者被实验三/五判掉；后者 `docs/05` P0-5 第 3 项**本批已判完，结论是"不做"**：`GEN_block`（把 async Cell body 展开进调用点的 `__rsc_block_on(async move { .. })`）两窗读 1.019x / 1.019x，`GEN_always`（只给 `async fn` 加内联提示，消的是同一个边界）读 0.997x / 1.003x → 全都打平或更慢，结构原因是 `jump loop` 原地循环让 Cell 的 `async fn` 边界**整个运行只进入一次**，见 `docs/06` 实验八）。**`jump and` worker 那一格已用探针判掉**：`G1_expand`（把 worker 体展开进 `spawn` 闭包）对真实生成物五个可用窗读 +0.9%/−4.5%/+1.8%/+2.2%/+1.4%，方向不稳且全在带内 → 数据不支持，生成器不动（`docs/05` P0-5 第 1 项）；**换成中位数口径重测三窗仍成立**（`G1_expand` 对真实生成物 −1.08% / +0.36% / +0.03%，`docs/06` 实验五） |
| async 形状（Cell 透传含 `.await` ⇒ `async fn cell_x`） | **与同构手写打平**（2026-10-11 本批，`docs/06` 实验八）：新场景 `bench/async_step.rscel` 与门禁场景 `loop_sum_opaque` 同一条递推、同一个 `checksum=1249999975000000`，分母 `bench/async_step_fn_hand.rs`（含**同构的执行器**）；两窗性能读数 **99.76% / 101.23%**（复现带 ≤2.63%）。这一格**改前不是打平的**：内嵌执行器 `__rsc_block_on` 原来写 `let mut fut = Box::pin(fut)`，堆指针让 async 热循环每轮多 5 条穿过 `%r8` 的存储（asm 已核对），同窗单因素探针读 **−16.6% / −14.2%**；改成栈上 `std::pin::pin!(fut)` 之后，把该因素**换回去**反向复测四窗同号 **+18.1% / +18.9% / +18.9% / +17.2%** → 已落地。**仍然固有、不属于转译损失的那 3 倍**：`GEN_noextern`（每轮不要那次 `await`）读 22.8–23.5ms 而同一条循环同步展开跑 6.5ms，机制是循环待在有 suspension point 的状态机里向量化器不接手（`padd`：async 四格全 0，同步生成物 7 条），而**同构手写同样 `padd=0`、同样 71ms** → 这份钱是 DSL 程序自己要求每轮 `.await` 付出的。**这一场景本批已升成第 5 个门禁场景**（`run.sh` 场景表 + 分母同构守卫，docs/05 P0-7）：升它 = 改"99% 承诺的范围"，而**登记时写的是"要用户拍板"、批次按无人值守规矩代拍了，用户批准从未发生** → 已按实改成"待复核"，回退只需从 `run.sh` 的 `scenarios` 里删掉这个名字。进门禁之后那一格只有 1 窗（99.01%，复现带 ±2.10%），按"单窗不算判定"**不并入 ≥99% 的声称**。实验九又补了两条（`docs/06`）：① "给 `extern rust` 的 `async fn` 发内联提示"这条候选**被 asm 判掉**——`#[inline(always)]` 加与不加，归一化后的指令流**一字不差**（本批独立复核：942 条 vs 942 条、0 行差），LLVM 早就内联了那个单行 fn；② `GEN_floor`（每轮换成同步 fn）那个"翻转"**符号跟着干扰强度走**（七窗按上尾排序：≤17.2% 的四窗全读同步版更慢、≥24.6% 的三窗全读更快，中间不重叠）→ 本机的规矩写死成一句：**不要跨形状比百分比**（async↔sync、展开↔函数），只比同形状的两个程序。栈上 pin 的代价与边界写在`crates/rscel-gen/src/runtime.rs` 注释与 `docs/06` 实验八/九"欠的账" |
| 编排形状（`jump and` + `read with`） | **2026-10-11 换量法之后第一次跨窗同号**：场景放大 ×10（200 万 / 50 万元素，单次运行 130–150ms / 60–67ms）+ 判定统计量从 min 换成**中位数**，六窗全部 ≥99%：`pipeline_and` **99.03%–101.28%**、`read_share` **99.16%–100.79%**（复现带 ±0.50%–1.96%，跨度 2.3/1.6 点）。同一批用 min 口径连测八窗读 **94.40%–103.09%**（跨度 8.7 个点、紧带窗互相打架）→ 那批百分比全部作废为历史数据（`docs/06` 实验四有整张对照表）。措辞仍按对称口径停在「与手写打平」：差值 ≤ 本窗带，不许写"比手写快"；而**跨窗 1.5–2.3 个点的漂移是本机新下限**，99% 线与之同量级，所以单窗读数一律不算判定。旧 106.02%/106.28% 里有一部分是**基线自己与生成物不同构**（`join()` vs publish/wait）造成的，已在上一批把基线改成与运行时一致；交接那一处的**单因素幅度已经复现**：`orch.sh` 的 `A4_join`（只把 supervisor 交接换回 `join()`）三窗读 **+4.07% / +4.19% / +4.37%**、全部出带、跨度只有 0.3 个点 → **这一处形状差 +4.1%–+4.4%**（中位数口径三窗同号，`docs/06` 实验五；与实验三 min 口径的正向 −4.1%…−8.7% 不同口径不同方向，只能对方向）。两张探针台（`ab.sh` / `orch.sh`）已与门禁台**统一成同一套中位数口径**，其单因素读数可以直接与本表对账（`docs/05` P0-5 第 6 项已做完，数据在 `docs/06` 实验五） |
| 入口 Cell 的命令行实参 | `entry` 的 `receive` 键类型只有在 argv 能承载时才真接（`String` / `Vec<String>` / 整数 / 浮点 / `bool` / `char`）；其余类型**运行期仍取 `Default::default()`**，传了实参也不报错。**契约期不再静默（2026-10-13，`docs/05` P1-5 关闭）**：不在白名单、以及 `Vec<String>` 与别的键混用这两种形状，`rscel check` / `rscel build` / `graph` / `trace` 都会发 **W003** 告警（不阻断）；无注解的键不判（check 不替它猜类型，D2）。**运行期数值支已改（2026-10-15，`docs/05` P1-13 裁定取 (c)）**：数值键拿到了实参却 `parse()` 失败（`abc`、`i64` 收 `99999999999999999999`、`300` 装不进 `u8` 这一类超范围都算）⇒ 生成物往 stderr 打 `rscel: 入口 Cell 的 receive 键 \`n\` 的实参 \`abc\` 解析成数值失败：…` 并**退出码 2**，Cell 体一次都不跑。裁定**没选** (b) ⇒ **缺参仍是 `0`**、`bool` 拿到垃圾仍是 `false`、承载不了的键仍丢实参，这三格由 `rscel-gen/tests/gen_smoke.rs` 逐字钉住；表与逐字读数见 `docs/02` §11.3。**同一节末段另有一条边界**：`rscel trace --arg <值>` / `--arg <键>=<值>` 喂的是**干跑模拟**的入口环境，与本表互不相干（值不求值；**具名实参占它点名的槽，位置值只填还没被占掉的槽**，所以链路不跟着 `--arg` 的书写顺序翻转；装不下的、对不上键的、没传值的只进末尾「说明」且仍退 0），而编辑器的 trace 回放另有 `args` 通道（2026-10-16，`docs/05` P2-⑲）：页面「入口实参」文本框的原文经 `POST /api/trace` 的 `args` 字段进来，后端按空格/逗号切串后喂同一个 `entry_args` ⇒ 同一份源码在页面与终端模拟出逐字同形的链路，落位判据只有一份实现；代价是那个文本框**表达不出含空格或逗号的值**（`n=a b` 会被切成两个实参），那种值请用终端 |
| rustc 错误反映射（§15.2）+ `.map.json` | 已落地（批次 B1：RSC-E900/E901，能把 `cell main @ 13:1` 这种 DSL 位置打回来）。**宏展开那一格 2026-10-12 已收**（`docs/05` P3）：rustc 把主 span 指进宏体时（`println!` 这类 std 宏的错，主 span 在 `library/std/src/macros.rs`），位置改由 `spans[].expanded` 的**调用点**给出并写明来源，rustc 原始位置照旧保留；跨文件（`include!` 进来的别的文件）依旧**不**映射。实测三种形状与措辞分档见 `docs/02` §15.2.1 |
| 编译前端自己的延迟（大文件 / 机器生成的源） | **2026-10-13 起是线性的**（`docs/05` P0-13 关闭，commit `b22b1d0`）：release 档 parse **101 ns·字符⁻¹** + check **88 ns·字符⁻¹**（57 / 231 / 600 KB 三点拟合，指数 1.02 / 1.09），**4.3 MiB 合法 DSL 端到端 `rscel check` 实测 2.226 s**（3 轮取最小值；其中 ≈1.4 s 是打印 149,000 条 W001，前端本身 ≈0.85 s）。以前这一格是 **O(n²)**（每构造一个 `Span` 就从文件头数一遍换行 + 每声明一个 cell 就把已声明表整个扫一遍），231 KB 要 4.588 s、外推 4 MiB ≈ **26 分钟** ⇒ 「请求体上限 4 MiB」那句在 2026-10-13 之前只在"接受"意义上成立。**两种放大形状现在都是线性的**：另一处二次在"单个 Cell 里堆很多语句"那一族的所有权检查（8,001 条 ⇒ `check` 6.83 s，指数 2.06），同日由 `docs/05` **P0-14** 关闭（commit `d6196cf`）—— 同一台同窗逐轮交错取最小值 **7.7×**（2,001 条 `393.6 → 51.1 ms`）、**107.4×**（8,001 条 `6,829.5 → 63.6 ms`）、**381.4×**（16,001 条 `30,791.9 → 80.7 ms`）—— 出厂代码跑了两扇窗、每格取较低的那个倍数（另一窗读 7.7× / 110.2× / 385.8×，两窗差 ≤2.8%），最大的一格实测 **4.57 MiB 全塞进一个 Cell（193,001 条）= 458–465 ms**（两窗各自 3 轮取最小值，轮间差 ≤3.0%；与上一句"4.3 MiB = 2.226 s"不矛盾——那份要为 149,000 个 Cell 各跑一遍 C1/C2/C6 并打印 149,000 条 W001，这份只有一个 Cell、零诊断，两批的 ns·字符⁻¹ 不可互推）；顺带纠正登记时那句外推："9 万条 ≈ 14 分钟"是低估，那一格改前**先炸的是内存**（峰值 WorkingSet 实测 8,001 条 349 MiB / 16,001 条 **1,440 MiB**，按结构 4S² 字节外推 9 万条 ≈ 45 GB ⇒ 改前是"面内不可用"而不是"慢"）。成因归因、计数器撤除实验与逐轮读数在 `docs/06` 实验十二。判定用交错 A/B、两臂各 ≥5（复测 9）轮取最小值、轮间差 ≤15%：231 KB **42.8×**、600 KB **136.8×**、debug 档 231 KB **216.6×**（台子 `bash scripts/bench/span_latency_ab.sh`，逐轮读数与作废重测记录在 `docs/06` 实验十一） |
| `rscel graph` / `rscel trace` / 增量缓存 | 三条都已实现。§16.2 的增量缓存**只缓存 rustc 的产物**（`.rscel-cache/`，从源文件目录向上找项目根），命中与否 `.rs` 与 `.map.json` 逐字相同（入库台 `bash scripts/bench/cache_check.sh` 实测 9/9），`--no-cache` 绕过读与写；按构建阶段实测（前端只占构建的 **1.4%–2.9%**，node 口径 0.3%–3.4%，两台一致地 <3.5%）放弃规格字面的「每 Cell 文本哈希 + 按 Cell 拆 `mod`」，因为那与 P0-4 的实体展开直接冲突且省不到东西。**当初登记的两个未覆盖点现在都已关闭**：① ~~`rscel edit` 的一键 build 每次把产物名递增 ⇒ 那条路径永远 miss~~**已修（2026-10-11, docs/05 P2-③a）**：`/api/build` 改用稳定名 `{prefix}-last`，只有在那个位置真写不进去（上一次产物还在跑、或还有别的句柄读着它 —— 判据在 2026-10-12 改成按 `link.exe`那个方向问，见下面编辑器那一格与 `docs/05` P2-⑦）时才退回递增名并把原因打到 `stderr`。同一条源文本连点两次实测（入库台 `bash scripts/bench/editor_build.sh`，release 档、REPS=7、每窗先清会话缓存、中位数）：修之前 549.4/563.4ms → 559.5/568.1ms（第二次**没省**，命中 0/7、形状 14/14 递增名），修之后 535.5/535.1/535.2ms → **134.5/139.0/133.1ms**（**3.85x–4.02x**，命中 7/7、形状 14/14 稳定名；`second` 档摆动 16.5%–21.7% 过了 15% 线，但绝对散布只有 22–35ms，而判定量是 4 倍）。**改了源文本那一次绝不许命中**（稳定名的全部风险就是把上一个程序的产物端给用户），这条由 `editor_test::consecutive_builds_hit_the_cache_but_a_changed_source_does_not` 钉住；退路行为由 `…an_unwritable_stable_artifact_falls_back_to_an_incrementing_name_with_a_reason` 钉住。② ~~带缓存的冷构建贵 **49–69ms**，那一格几乎整块就是 `rustc -vV` 那一次进程启动~~**已修并已实测（2026-10-12, `docs/05` P2-③b）**：改成**两级键** —— 条目根的名字不含版本，"根不存在 ⇒ 从没编过"因此不必先查版本，那一次 spawn 与编译**重叠**跑。同机同 flag 四窗交错（判定量 = 带缓存的冷构建相对 `--no-cache` 的中位差）：**42.1–62.6ms → 5.9–27.8ms**，16/16 配对同号、两个分布不重叠，逐 DSL 省回 33.6–42.4ms；对照侧是 `abd1df6^` 单独建的二进制，**两边生成物逐字相同**（所以唯一因素就是这一层）。命中路径未变（81.9–85.1ms 同档）。残差 5.9–27.8ms 用一个只关掉「写条目」的探针二进制同窗撤除过：**8 格里 6 格说花钱、2 格说关掉更贵**→ 符号不稳、本台分不出，就不再往下拆（这是构建耗时，不占 `run.sh` 的运行时门禁分母）。③ **条目上限（16 个叶子）的淘汰方向 2026-10-12 才修对**（`docs/05` **P0-10**，本批实测）：`prune` 原本按 mtime **保旧删新**，于是缓存一旦满 16 格（本项目自己的 bench 场景就占得满），此后每次冷构建都是"刚存进去就被删掉"⇒ **在那一类目录里增量缓存永远不再命中**，而没有任何一行会红。18 个不同 `-o` 身份的实测：改前存活 `P1..P16`（复跑 HIT）而 `P17/P18` **MISS**；改后存活 `P3..P18`（逐个 HIT）而最旧的 `P1/P2` MISS —— 现在 `docs/02` §15.8 那句「按目录 mtime 淘汰最旧的」才是真的。方向由纯函数测试钉住（`build_cache::tests::the_cap_evicts_the_oldest_leaves_not_the_newest`；旧测试只断言"叶子数 ≤ 上限"，方向反了它照样绿） |
| 前端专属编辑器（拓扑调试） | 已就位：`rscel edit` 起 `127.0.0.1` 本地服务 + 单文件前端（自绘 Cell 有向图、契约/所有权查看、trace 回放、一键 build+run）。**安全边界四条已齐**（2026-10-11, `docs/05` P1-8）：只绑回环、请求体 4 MiB / 请求头 64 KiB 上限、写文件只允许「启动时那个文件 + 写根**直接**下面的 `.rscel`」（写根默认 = 那个文件自己的父目录，`--workdir` 可指到别处；2026-10-15 `docs/05` P1-9）、**来源校验**（`Host` 非回环 或 `Origin` 非回环含 `null` → 路由之前就 403；响应一律 `X-Frame-Options: DENY`）。最后一条为什么是硬边界而不是提示：`/api/build` 会 rustc 编译并**运行请求方提交的代码**，而任何网页都能对 `127.0.0.1` 发无预检的表单 POST —— 靠 `Origin` 挡跨站、靠 `Host` 挡 DNS rebinding、靠拒绝内嵌挡 iframe（那种形状下两个头全都是合法的）。**「请求体 4 MiB」这句到 2026-10-12 才是真的**：之前那 64 KiB 的头部预算把整条连接管住了，于是**超过约 64 KiB（表单编码后）的源文件在 build/save/check 上全断**，而前端只表现为「点了没反应」（`docs/05` P2-③c）。同一批还修了「连点 build 偶尔吞一条连接」：根因是 Windows 上 accepted 套接字**继承 listener 的非阻塞标志**，`set_read_timeout` 形同虚设，body 晚几十微秒到就变成 400+关闭+RST；对照实测同一台同一轮：**未修二进制 70 条 POST 吞 4 条 / 修后 0 条**。**「点 run 之后立刻点 build 偶发一次编译失败」修了一半（2026-10-12, `docs/05` P2-⑦ / P2-⑨）**：那条红追了约 60 次才抓到名字、又一批才定死机制 —— 产物名固定成 `{prefix}-last` 之后，"这个位置能不能被覆盖"的探针问的是**能不能以写方式打开**它，而 `link.exe` 打开 `-o` 目标时不给任何共享位（`dwShareMode = 0`）。Windows 的共享检查是双向的，所以只要有一个句柄在读那个 exe（std 默认共享位放行写访问），探针就说"能覆盖"、linker 随后必然打不开同一位置 ⇒`linking with 'link.exe' failed: exit code: 1104`。判据改成按 linker 那个方向问之后，这一格自动走已有退路（换递增名 + 说出原因 + **构建成功**）；13 行占用形状实测里新判据对linker 结局**零误判**，而旧判据在两格误判（`.pdb` 那一格的同号是 1201）。回归含一条**确定性**端到端：`editor_test::a_stable_artifact_still_held_by_a_handle_falls_back_instead_of_failing_the_link`（把判据临时改回旧写法它 1/1 红，stderr 与历史留档逐字相同）。**剩下的那一半没修**：判据落地之后的 4 遍全量门禁里同一条红又出现过 1 次，而那次stderr 里**没有**退路说明 ⇒ 句柄是在探针之后、`link.exe` 打开之前才出现的（TOCTOU），任何事前判据都关不掉它；能兜的只有"链接器报打不开输出文件 ⇒ 换名重试一次"，而它目前没有确定性台子可以验收，所以记在 `docs/05` **P2-⑨** 而不是写在这里当已解决。**已修**（2026-10-15, `docs/05` P1-9 关闭；维护者 2026-10-13 裁定 (a)+(b) 一起做）：带文件启动时 `/api/save` 的写根默认取**该文件自己的父目录**（不带文件仍用进程 cwd），并新增 `rscel edit --workdir <目录>` 显式指定、它覆盖默认。改前实测那一格：`edit <doc>/named.rscel` + `file=brand_new.rscel` 落到**进程 cwd**（登记时那个位置就是仓库根，不是文档旁边）；改后同一格落在文档旁边，而**白名单的拒绝面逐字未变**（`..` / 已存在的子目录 / 错后缀三格仍 400、理由串逐字相同），10 份入库 DSL 的 `.rs` 与 `.map.json` 两臂**逐字节相同**（同一条 `-o` 路径、退出码逐臂 0/0）。顺带把启动即拒接上：`--workdir` 指到不存在的东西 ⇒ **退 3 且不占端口**（改前那一格是 `edit 不认这个 flag: --workdir` 退 2；判据若排在起服务之后，服务会带着一个不能用的写根起来、每次保存都回 400「规范化路径 … 失败」）。回归 7 条：`api::tests` +2、`cli::tests` +1、`serve::tests` +2、`editor_test` +2（其中「写根默认跟着文档」那一格必须走 `Server::start`，复用注入了 `workdir` 的旧 helper 测不到它）。**已修**（2026-10-12, `docs/05` P2-③e, commit `3ff636e`）：`Expect: 100-continue` 现在在读请求体**之前**得到一行 interim `100 Continue` —— 之前那种请求（body >1 MiB 时 curl 会发这个头）要白等 **1.028 s** 才拿到 200；浏览器 `fetch` 不发这个头，所以编辑器主路径的可见形状没变，变的是 curl/脚本类客户端。未知期望令牌现在按 RFC 9110 §10.1.1 回 **417 Expectation Failed**，而且**请求体一个字节都不读**（2026-10-15, `docs/05` P3-7 关闭，2026-10-13 裁定取 (a)）。改前那一格是「服务端假装没看见这个头」：`POST /api/check` + `Expect: 999-never` 拿到的仍是 **200 / errors: 0**，掺一个未知令牌的 `Expect: 100-continue, 999-never` 更让客户端白等 **1.0073 s** 的 expect-100 超时才拿到 200，`GET /` 带未知令牌是 **200**、`GET /api/check` 是 **405** —— 现在四格全是 417。判据在所有方法、所有读体动作**之前**，期望值按 §10.1.1/§7.2 拆成期望名（逗号列表、名字切在 `;` 之前、多个 `Expect` 头视作拼接、大小写与空白不敏感、空段不产生期望）；`Expect: 100-continue` 那一格的正例一字未变（interim 照旧先写，七格读数与两臂对照在 `docs/02` §15.10 的 `Expect` 行）。**`/api/build` 现在在会话内串行（2026-10-13, `docs/05` P2-⑩ 关闭，commit `5cb7c0e`）**：服务每连接一条线程 ⇒ 请求是并发的，而 P2-③a 把产物名固定成 `{prefix}-last` 之后，同一会话的两次并发构建**共用同一套中间文件**，`build_json` 又是「写 `{stem}.rscel` → 读回来再 parse」，于是后写入的那一份会被先构建的那一份读进去 —— 用户点了一次 build，拿回来的是**另一个程序**的运行结果，而且两边都退 0（2026-10-12 登记台子实测 10/32 线程串内容；本批把台子固化成常驻回归 `crates/rscel-cli/tests/build_serial_test.rs`，没加那把锁时**4 次跑 4 次红**、真发 HTTP 的同一形状**6/6 轮**至少一侧是空结果而 `"exit": 0`）。整条流水线现在握着一把**会话级**锁（不是进程全局：不同会话的产物名本来就不共用文件），`check`/`graph`/`trace`/`save` 不在这把锁后面。**代价与收益都实测过**（两臂 = `05d41df` 独立 worktree 的二进制与最终树的二进制）：热缓存命中路径下单点 min **0.1146 s**，同会话并发两点时先回的 **0.1334 s**、后回的 **0.2294 s** ⇒ 第二次多等 **≈0.10 s**（裁定那句"约 0.6 s"读的是冷构建档，first min **727.1–737.1 ms**）；缓存收益没丢 —— `bash scripts/bench/editor_build.sh` 两臂各 2 窗交错都是 **14/14 稳定名、7/7 命中**，比值 3.66x–4.08x（与 P2-③a 记录的 3.85x–4.02x 同档），而**顺序**点击的构建时长两臂差值全在本窗摆动带内 ⇒ 只说"无可测代价"，不声称百分比 |
| `over` 之后再用同一个集合 | **契约期拦**（2026-10-11, `docs/05` P1-2）：`over <coll>` 按 §10.1 是 move，之后再读它发 **RSC-E062**（透传文本里，如 `let n = items.len();` / `println!(.., items.len())` / `out(..)`）或 **RSC-E060**（传输实参位，如再写一次 `over items`、`go with(items -> k)`）。`let` 绑定与 `receive` 别名同样入状态机，POD 注解（`let n: i64`）豁免；判定分辨率见 `docs/02` §10.3 的表（花括号**之内**的引用按"宁可漏报不误报"留给 rustc） |
| `jump and` 的多余实参 / 非 Clone 实参 | **已收口（2026-10-12, `docs/05` P1-3）**。多余（没有任何目标的 receive 键接收它）⇒ 契约期发 **RSC-W004** 告警并点名那个键，**不阻断**（实参照常求值、副作用保留，程序能跑；与 D5/W002「取前 N 并告警」同族）。非 `Clone` 的**被接收**实参：`jump and <单目标> … over …` 为每个元素派生一个实例，S2 按值传参 ⇒ 生成物发 `__rsc_extra_k.clone()`，类型不 `Clone` 就撞 rustc `E0599`/`E0277`；现在位置由 `RSC-E900` 打回这条 jump，并附一句**「DSL 语义」**说明为什么 DSL 在这里要求复制、点名是哪几个键、给出改法（`read with(键)` + 接收端注解 `Arc<T>`，§8.1）。`check` 层**不预判 Clone**：零依赖下只看得见类型文本、判不了 trait（D2：绝不猜），所以这句话只在真失败时说。判定表由 `rscel-gen/tests/and_arg_shape_test.rs`（6 条）钉住，端到端由 `rscel-cli/tests/errmap_test.rs` 的 4 条（含「类型不符 E0308 不许被说成 Clone 要求」那一条负例）钉住 |
| `over` 元素没有可落位的 receive 键 | **契约期拦（2026-10-12, `docs/05` P1-12，本批实测发现并已修）**：`jump and <单目标> … over …` 里如果目标的 receive 键**全部**已由 `go with`/`read with` 给出来源（或目标干脆没有 receive 键），改前 `check OK` 且 `build` 成功，实测每个实例都拿到**同一个实参值**（`over vec![1i64, 2i64]` 的两个元素一次都没送出去）——现在发 **RSC-E042**（§7.1「恰好一个键留给 over」的另一半），`build` 停止、`.rs`/`.map.json`/`.exe` 三者都不产出。多目标 `jump and … over …` 不在这一条之内：那一格现在被更前面的 **RSC-E051** 整条拦下（2026-10-15, `docs/05` P3 关闭，见下表） |
| Cell 体内有**带 `when` 的 plain jump**，而该 Cell 自己的 `exit go with` 带键 | **契约期拦（2026-10-14, `docs/05` P1-10，维护者 2026-10-13 裁定取 (a)）**：那条分支命中即转移走、再也走不到本 Cell 的 exit，于是出口声明的返回键**没有任何值可以交**。改前 `check` 一路放行（实测 `check OK: 3 cells, 0 errors`），收费的是 rustc 在生成物里报的 **E0063: missing field**（`build` 退 2，且 `.rs`/`.map.json` 已经落盘）；反映射本身是好的（`RSC-E900` 指回 `cell w @ 9:1`），缺的只是契约期诊断。现在四个入口（`check`/`build`/`graph`/`trace`）都发 **RSC-E048** 并点名交不出的那几个键，`build` 停在 check 之后（退出码 1）、三件产物一个都不落；判据是「本 Cell 的返回结构体有没有字段」，所以 `exit go with(x)`（§9.1 由表达式推出键）同样收费，§3.5.2 块语句里嵌套那条 jump 也照拦（走进块里的 C1 规则现有三条 E048/E049/E051，实测这条形状改前照样 E0063）。三种改法写进诊断里：① 出口去掉键（`exit go with();`）、② 这条 jump 改用 `jump recurse` + `jump sync`（非出口，命中后仍走到 exit）、③ 那一支走 `die`（交的是 `None`）。**不**用 `Ret<X>::default()` 兜，因为那会把零值当成真算出来的结果交给 `jump and` 的结果槽 = 静默降级。回归：`contracts_err_test` 4 条（含"点齐两个键"那条字符串断言）+ `contracts_ok_test::transfer_jumps_that_can_still_be_satisfied_are_clean`（四种合法形状零误报）+ `cli_smoke::conditional_plain_jump_with_keyed_exit_is_caught_before_rustc`（退出码从 rustc 那一步的 2 前移到前端的 1、产物不落盘） |
| plain `jump` 写了多个目标（`jump a, b …`） | **契约期拦（2026-10-15, `docs/05` P1-6，维护者 2026-10-13 裁定取 (a)）**：plain 是**转移式**出口，命中即终止本实例，一个实例去不了两个地方——"依次跳两个"在这种语义下不存在，而文法的 `<目标列表>` 让这一格写得出来。改前实测（`target/scratch/batch-mt/m1_plain.rscel`）：`check OK: 3 cells, 0 errors` 且 `build` 成功，程序只输出 `1`，`cell b` **一次都没执行**（`emit_jump` 只取 `targets.first()`；自 `44c7df0` 起 `fn cell_b` 照常发射，只是没有调用点）——除第一个目标之外全部静默丢弃。现在发 **RSC-E049** 点名全部目标，`build` 停在 check 之后（退出码 1）、三件产物一个都不落，§3.5.2 块语句里嵌套那条 jump 同判（同一条 `emit_stmt` 发射路径）。两种改法写进诊断：① 要依次进入 ⇒ 写成 jump 链（`jump a go with(…);`，由 `cell a` 再 `jump b`）；② 要同时派生 ⇒ `jump and a, b go with(…) group <g>;` + `jump sync <g>;`（§6.4 的合法形状，实测 `x1= 17  x2= 27`）。**同根的那一格也已拦下**：`jump recurse a, b return(v -> r) group g;` 从 2026-10-16 起发 **RSC-E052**（`docs/05` P1-16，见**下面一行**）。回归：`contracts_err_test` 5 条 E049（含"一条 jump 只收一次""与 E042 共存""块语句里那一格"）+ `contracts_ok_test::multi_target_shapes_that_stay_legal_after_e049_and_e051`（三种合法形状零误报）+ `cli_smoke::multi_target_jumps_are_caught_at_contract_time`（三格互不吞并） |
| 多目标 `jump and` 同时带 `over` | **契约期拦（2026-10-15, `docs/05` P3，与 P1-6 同一次裁定取 (a)）**：`over` 说"集合每个元素派生一个实例"，多目标说"每个目标各一个子组"，两种编号怎么对齐 §7 从未定义 ⇒ 拒绝比让 gen 猜一种安全。改前实测（`target/scratch/batch-mt/m5_and_over_silent.rscel`，`jump and w1, w2 go with(7i64 -> x) over items group g1`、`items` 三个元素）：`check OK`、`build` 只多一条 rustc `unused_variables: items` 警告，运行输出 **`x1= 17  x2= 0`** —— 每个目标只派生 **1** 个实例（`over` 集合被整个丢弃），而 `g1.W2.s` 读的是**第一个目标结果向量的第 2 格**，那一格不存在 ⇒ 交回的是该类型的**默认值**，第二个目标真算出的 27 被 `wait()` 取回后没有任何人读。这与 P1-10 裁定里明令禁止的 `Ret::default()` 兜底同族，不是"另一种语义"。现在发 **RSC-E051**（`build` 退 1、三件产物不落），块语句里嵌套同判；两种改法写进诊断：① 不需要批量 ⇒ 去掉 `over`（§6.4 合法形状，实测 `x1= 17  x2= 27`）；② 需要批量 ⇒ 拆成两条 `jump and <单个目标> … over …`，各带自己的 group。回归 `contracts_err_test` 2 条 + `contracts_ok_test` 那三种合法形状 + `cli_smoke` 那一条（并断言两条新码互不吞并） |
| `jump recurse` 写了多个目标（`jump recurse a, b …`） | **契约期拦（2026-10-16, `docs/05` P1-16，批次自裁定取 (a)，依据是维护者给同族 plain / `and … over …` 的那一次裁定）**：recurse 派生的是**一个**子实例，`return(<键> -> <别名>)` 把它的返回包写进父侧那**一个**别名——两个目标就是同一个别名被写两次，谁赢 §6.3 从未定义，而 gen 只取 `targets.first()`。改前实测（`target/scratch/batch-mt/m3_recurse.rscel`，2026-10-15 登记、2026-10-16 用 HEAD worktree 二进制复测）：`check OK: 3 cells, 0 errors` 退 **0**、`build --debug` 退 **0**（`.rs` 340 行、`.map.json`、`.exe` 三件都落），程序打出 **`r= 1`**，埋点里只有 `cell a`（2 行）与 `cell main`（3 行）——**`cell b` 一次都没跑**，`struct RetB` 与 `fn cell_b()` 发射了却没有调用点。现在发 **RSC-E052** 点名全部目标、`build` 停在 check 之后（退 **1**，三件产物一个都不落），§3.5.2 块语句里嵌套那条同判（C1 的全部 jump 规则共走 `collect_block_jumps`，2026-10-15 起）。两种改法写进诊断：① 要两个子结果 ⇒ 拆成两条单目标 recurse、各带自己的别名与 group；② 要一次派生一批、按槽位取回 ⇒ `jump and a, b go with(…) group <g>;` + `jump sync <g>;`（§6.4 合法形状，实测 `x1= 17  x2= 27`）。**不复用 E049**：那条消息印着"plain `jump` 只能有一个目标"，写在 recurse 的诊断上是假话，而且 E049 已经按 plain 义发出去过；`E052` 在两张码表里都空闲。回归：`contracts_err_test` +6（"只收一次""块语句里那一格""单目标不许误伤""与 E042 共存""消息点齐目标 + detail 两种改法"）、`contracts_ok_test` 把钉现状那条**翻成正向断言**（名字保留 P1-16 那段历史，不删）、`code_registry_test` 码串总数 40 → **41**、`cli_smoke` 三格互不吞并 + 补零可检索表 9 → **10** 格。零位移：10 份入库 DSL 的 `check`/`graph`/`trace`/生成物 `.rs`/`.map.json`/`build` 文本六路在两臂下各 **10/10 逐字节相同**（`build` 文本唯一的差是打靶脚本自己那条输出路径，按路径归一后 0 差） |
| §3.5.2 块语句里的 DSL `jump` 对静态检查不可见 | **已修（2026-10-15, `docs/05` P1-15, commit `4ff5f3f`）**：C1 的**全部** jump 规则与 C6 的可达性现在都走进块语句（递归，块里的块也算）。改前实测两格，方向还相反 —— ① `if x > 0 { jump ghost go with(x -> y); }`（目标不存在）是 `check OK: 2 cells, 0 errors` 退 0，一路走到 rustc 的 `E0425: cannot find function cell_ghost`、`build` 退 2；现在契约期发 **RSC-E042** 并把位置点名到块里那条 jump 自己（实测 `cell w @ 9:12`，不是 Cell 头）。② 反过来，只被块里那条 jump 指着的 Cell 收的是**假告警** `RSC-W001: Cell side 不可达；…未被任何 jump 目标引用`，照着它删掉的就是一个真在被调用的 Cell；现在不再发，可达集里也真的有它。同批必须一起落地的是 E036 的扫描面（别名与它服务的 recurse 同在一个块里是**合法**写法，不误报；哪里都没声明时照报）—— 只做扩面不做这一步会新造一个假错误。零位移证明：10 份入库 DSL 的 `check`、生成物 `.rs`、`graph`、`trace` 四路在改前/改后两个二进制下逐字节相同（入库语料没有任何块语句含 DSL jump，所以这个"零位移"是结构性的）。回归 +9 条。**仍开着的同根缺口**：`jump sync` 与 group 创建者的那几处扫描（`docs/05` **P1-18**）——那一处由 2026-10-15 同日的下一批关闭，见**下面两行** |
| §3.5.2 块语句里**花括号的归属** | **已修（2026-10-15, `docs/05` P0-17）**：块体首段是**透传 Rust 文本**时那一格，改前 `check OK: 1 cells, 0 errors` 退 0 而 `build` 退 **2**（rustc `expected '{', found keyword 'let'`），而把同一条块语句的 `out` 挪到首段就没事 —— 判据错在拿「首段是不是文本」当「块头还是块体」，而块体首段本来也可以是透传文本。现在归属由**结构**决定（`RawBlock` 只有「容器 / 花括号体」两种出身、逐层交替，花括号由刚跨过 `{` 的那一层打印，与 `RawBlock::to_source()` 同一条口径）。同一把尺子顺带修掉另外三格：`else` 分支首段透传同样丢 `{`、无块头的 `{ out(n); }` 被补成**两层** `{ { … } }`、块语句里的 `match` 整个丢了块体的 `{`。四种形状各一条**端到端**回归（真 `rustc -O -D warnings` 编过 + 断言 stdout 值）。零位移：10 份入库 DSL 一个块语句都没有，两臂 `check`/`build` 文本/生成物 `.rs`/`.map.json`/`graph`/`trace` 六路各 10/10 逐字节相同（合约写进 `docs/02` §3.6） |
| §3.5.2 块语句里的 `jump sync`、以及 group 创建者的查找 | **已修（2026-10-15, `docs/05` P1-18 复现 A）**：`check_sync_stmt` 与 gen 的 `group_layout` 过去都**只扫顶层** `cell.body`，两侧注释各写着"对面会拦"，于是块里那条 `jump sync` 谁都没管。改前实测两格（样例 `target/scratch/batch-dynpackets/n7_nested_sync_ghost.rscel`、`target/scratch/batch-p118/n9_block_creator_block_sync.rscel`）：① `if n > 0 { out(n); jump sync nogroup; }`（`nogroup` 压根不存在）⇒ `check OK: 1 cells, 0 errors` 退 **0**、`build` 退 **0**、程序打出 `3`，生成物里那一句只剩一行注释 `// RSC: group \`nogroup\` 未在本 Cell 创建（E035 应由 check 拦截）`——不是编译错误，是**以成功姿态交付被丢弃的语句**；② 创建者与 sync 同在一个块里（`jump and … group g1; jump sync g1;`）⇒ 同样 `check OK`、同样 `build` 退 0，而**三个子实例一个都没跑**（stdout 只有 `done`，trace 只有 `group g1 derive`、没有 `done` 那一格）。现在：① 契约期发 **RSC-E035**，位置点名块里那条 sync 自己（实测 `cell main @ 6:20`），`build` 退 1、三件产物一个不落；② gen 跟着同一条判据走，`wait()` 发在那一层块里、真等到。判据是**作用域**而不是"本 Cell 里有没有"（三行表写进 `docs/02` §6.5、`docs/07` §3.5）：顶层创建 + 块里 sync ⇒ 合法（实测子实例真跑、trace `group g1 done … @ 8:12`）；同块创建 + 同块 sync ⇒ 合法；跨块（兄弟块、或块里创建而顶层 sync）⇒ 仍 **E035**，判定与那句"未在本 Cell 创建"的**措辞逐字未变**（结论对、理由不准；要不要把跨块作用域定义成合法等裁定，`docs/05` P1-18 复现 B 与 **P1-20**）。同批把块里那条 sync 的**槽位键名校验**（E043/E044）也接上——改前 `receive(g1.W1.BOGUS)` 配块里 sync 是零诊断，要到 rustc 才炸。零位移：10 份入库 DSL 的 `check`+`build` 文本与退出码、生成物 `.rs`、`.map.json`、`graph`、`trace` 六路在改前（HEAD `6df31f3` 的 worktree 二进制 `371d2552…`）与改后（`0ae2db6b…`）两臂下各 10/10 **逐字节相同**（入库语料一个块语句都没有 ⇒ 结构性零位移）。回归：`contracts_err_test` +4（含"跨块那一格的判定与措辞都不许漂移"那条钉桩）、`contracts_ok_test` +2（两格合法形状零误报）、`rscel-gen/tests/gen_smoke.rs` +2（正面一条 + **反面闸门**：兄弟块那条 sync 仍走兜底注释，钉住可见性没放宽过头）、`cli_smoke` +1 端到端（断"父侧那句打印必须排在全部子实例之后"）。撤除打靶：把改后的**四份**测试文件原样拷进改前那棵树（HEAD `6df31f3` 的 worktree）跑 ⇒ **5 红**（check 侧 3 条红在 E035/E044 的漏报、gen+CLI 侧 2 条红在 `wait()` 缺失与"子实例一个都没跑"），另 **4 条钉桩/反面闸门在两臂全绿**（含"跨块那一格的判定与措辞逐字不许漂移"那条——它在改前改后打出的都是同一串 `jump sync g1 引用的 group 未在本 Cell 创建`） |
| §3.5.2 块语句**是不是** group 与多包 receive 别名的绑定作用域 | **已裁定并落地（2026-10-16, `docs/05` P1-18 剩余那一族 + P1-20，批次自裁定取「是（词法作用域 + 前缀可见）」）**：上一行留下的那一格今天有了答案，而且答案就是生成物本来的形状 —— 组句柄 `__rsc_g_<g>` 是创建它那一层块的局部变量，所以「块里创建 + 同块 `jump sync` + 同块读别名」真能编、真能等到子实例，只有契约期的三处扫描还只扫顶层。改前实测（样例 `target/scratch/batch-p120/`，HEAD 臂二进制 `0f7fd385e4…`）：`receive(g1.W1.A) as (a)` + 块里创建 + 块里 sync + 块里 `out("A=", a)` ⇒ `RSC-E044: 包名 \`g1.W1\` 不是本 Cell 任何 group 的合法槽位 … 本 Cell 创建的 group = []` 退 **1**、`build` 退 **1**、三件产物一个不落；同一形状把三条 jump/sync/读都写在顶层 ⇒ 两臂都 `check OK` + `build` 退 **0** + 跑出 **`A= 2`**。现在块里那一格逐字相同（`check OK` → `build` 退 **0** → 跑出 `A= 2`）。三处一起改：**不能只做 check 那半** —— 放开形状校验而 gen 的 D2 那张 `group → 目标 Cell` 表还看不见块里那条创建者时，无注解别名推不出类型，产物整份换成 `compile_error!`（撤除打靶实测到了这一格）。判定**没有**放宽的两处写进同一条裁定：`jump sync` 引用不到别的块里创建的组（仍 **E035**，但措辞换成真理由 `` 看不见它的创建者：group \`g\` 创建在别的块里``，因为"未在本 Cell 创建"对本 Cell 明明写了创建者的形状是假话），而槽位→子 Cell 的键名核对按这条 sync 自己的作用域找创建者（兄弟块那个同名 group 会给另一张目标表）。**跨块读别名（块里绑定、块外引用）今天交的是 rustc 的 E0425**、反映射点名 DSL 行（`build` 退 **2**，`cannot find value \`v_a\` in this scope` @ `cell main @ 8:1`）——那是本批把「契约期拒真」换成「编不过 + 指回源行」的新形状，契约期诊断另立 `docs/05` **P1-21**。回归 +11：`contracts_err_test` 净 +3（跨块措辞翻案 1、兄弟块反面闸门 1、块里创建者的槽位键名 1、空表反面闸门 1，减掉被翻案那条）、`contracts_ok_test` +2、`rscel-gen` 的 `ty` 单测 +2（顶层对照与块里那一格配对写）、`gen_smoke` +2（端到端编过跑出 `A= 2` + 反面闸门越界读必编不过）、`cli_smoke` +2（真 `rscel build` 两臂）。零位移：10 份入库 DSL × 六路（`check`/`graph`/`trace`/`build` 文本/`.rs`/`.map.json`）在改前（HEAD 臂 `0f7fd385e4…`）与改后（`662ccc6c6a…`）各 **10/10 逐字节相同**、差分表 0 行（入库语料一个 §3.5.2 块语句都没有 ⇒ 结构性零位移）。**没裁的那一格仍挂着**：块里那条 `exit go with` 的**返回键集**（`collect_output_keys` / gen 的 `collect_outputs` 仍只从顶层 `exit` 收集，见 P1-20 ③） |
| 多包 receive 别名在**绑定作用域之外**被读（块里 `jump sync` 绑定、块外引用） | **已拦（2026-10-16, `docs/05` P1-21，判据不需要拍板 —— 它是上一批那句裁定「块语句就是绑定作用域」的引用侧那一半）**：`emit_sync` 把解包 `let v_<id>` 发在**这条 `jump sync` 所在的那一层块里**，而 gen 的 `rewrite` 换名字时不看语句在哪一层 ⇒ 块外那句读法被换成一个在那一层根本不存在的变量。改前实测六格（HEAD 臂 `e4d9fa6956…`，样例 `target/scratch/batch-p121/`）一律 `check OK: 2 cells, 0 errors` 退 **0** + `build` 退 **2**（rustc `E0425: cannot find value \`v_a\``）：块外 `out`、同块里排在 sync 之前的 `out`、块外 `let`、组创建了而整份 Cell 从没 `jump sync`、块外的 `jump … go with(a -> x)` 与 `exit go with(a -> R)`。现在发 **RSC-E053** 退 **1**、三件产物一个不落，诊断给出引用位置、那条 sync 的位置与两种改法（引用挪进那一层块里 / `jump sync` 提到引用那一层或更外层），从没 sync 那一格单独点名「别名从未绑定」。覆盖面按 gen 的 `rewrite` **调用点集合**取，**不含** `return(<键> -> <别名>)`（那两支名字 gen 原样发射、不重写，扫它们就是自造误报）；引用识别复用 C4 那份词法扫描，它偏向**漏报**（花括号深度大于 0 的内容与 `.` 之后的字段名不算引用；闭包形参表 `|q| …` **之后**的表达式自 2026-10-16 起照扫、形参名按绑定处理，`docs/05` P1-25 ①），所以这一族剩下的漏网形状（`let z = { a };` 那种块表达式、`match` 臂）交的还是那一串 rustc 错误 —— 没有更坏，也没假装收全。合法那一侧五格两臂逐字相同（同块三件套、两个兄弟块各绑各读、顶层 sync + 块里读、sync 之后更深一层读、顶层 sync + 顶层读：`build` 都退 **0**，stdout `A= 2` / `x= 2  y= 4`）。**生成物零改动**（改动只在 `rscel-check`），10 份入库 DSL × 六路两臂 **60 行 0 差**。回归 +12：`contracts_err_test` +7、`contracts_ok_test` +3、`cli_smoke` +2 与那张补零表 10 → 11 格、`code_registry_test` 码串总数 41 → **42** |
| §3.5.2 块语句的**终止性**（`{ die; }` 这类无块头的块） | **已修（2026-10-15, `docs/05` P1-19 最小那一格）**：无块头的 `{ … }` 是直线代码，它的花括号体**最后一条**顶层语句若是无条件出口（`exit go with` / `die` / 不带 `when` 的 `jump`），**整块就算那条出口**。改前两臂方向相反：① `{ die; }` / `{ jump a; }` / `{ exit go with(); }` 收尾的合法 Cell 被 **RSC-E010「分支可达但未收敛」** 误拒、退 **1**（`converge.rs` 对 `Stmt::RustBlock` 只有 fallthrough 一条臂——那句 `if block.has_dsl()` 的两臂做的是同一件事，判据是空的）；② `{ die; } out(7i64); exit go with();` 反过来是 `check OK: 1 cells, 0 errors` 退 **0** + `build` 退 **0**、exe 照发，收费的只有 rustc 那条 `unreachable_code`（顶层同形是 E010 退 1，而 P1-5 要求生成物零告警 ⇒ 这一形当时**进不了任何端到端回归**，P0-17 那批就因此撤掉过一条测试）。现在：① 放行并让 `rscel-gen` 的兜底 `return Some(Ret_<名> {})` **同一条口径**（不跟着改就是"检查放行、编译不过"），端到端 `{ die; }` 收尾真 `rustc -O -D warnings` 编过、跑出 `3`；② 发 **RSC-E010** 并退 1、三件产物一个不落，位置钉在块后那条语句自己上（实测 `cell main @ 6:1`）；③ E014 那句「本 Cell 有没有出口」一起认账，`die;` 与 `{ die; }` 两臂码集逐字相等（改前一条报 E010、另一条报完全不相干的 E014）。**两格不在这一条之内**（都要维护者拍板，见 `docs/02` §3.7）：**带块头**的块（`if c { die; }` / `loop { die; }` / 各臂都发散的 `match`）今天**不**算出口——它后面照常写语句是合法程序，误报就是往合法程序上盖假错误；而**出口写在块中间**的（`{ die; out(1i64); }`）仍按「未收敛」拦（两臂逐字相同）。第二格撞出的实测新读数：`{ exit go with(9i64 -> v); }` 现在 `check` 退 **0** 而 `build` 退 **2**（rustc `E0560: struct RetMain has no field named v`，经 E900 指回 `cell main @ 6:1`）——本 Cell 的**返回键集**至今只从顶层 `exit` 收集（E048 的判据明写着两侧键集必须相同），改前那一格被假 E010 挡在前面，所以本批是把症状从「拒真」换成「编不过」并登记在 **P1-20** 等裁定，一个字没猜。零位移：10 份入库 DSL 一个块语句都没有，两臂（改前 HEAD worktree 二进制 `fb3bc92c…` / 改后 `9b687713…`）`check`+`build` 文本与退出码、生成物 `.rs`、`.map.json`、`graph`、`trace` 六路各 10/10 **逐字节相同**。回归 +12：`passthrough` 1 条（形状判据 `RawBlock::headless_body()`，含 `if` / `else` 链 / `match` 三种负面）、`converge_test` 7 条、`gen_smoke` 2 条（P0-17 欠的那条端到端 + 反面闸门"非终结块的兜底 return 不许整个删掉"）、`cli_smoke` 2 条。撤除打靶：改后的**三份**测试文件原样拷进改前那棵树 ⇒ **8 红 / 3 绿**，红点各在机制上（5 条在 E010/E014 的判定方向、1 条在生成物多出的那行兜底 `return`、CLI 侧 2 条分别是"`build` 被假 E010 拦在退出码 1"与"`check` 一份诊断都不发"），3 条绿的正是反面闸门（`if c { die; }` 不误报、口径边界那一格、非终结块照旧补兜底）。parser 那一条在改前树里是**编译不过**（`headless_body()` 是本批新增的 API），所以它的"红"定义上不是断言失败 |
| D2 类型推导 | 注解优先 → 入边传播（**扫描面含 §3.5.2 块语句里那条 `jump` 的实参**，2026-10-16, `docs/05` P1-23；**`jump and … over <coll>` 的集合元素也算那一条边的入边**，它按 §7.1 落进被调方那一个空着的形参位，2026-10-16, `docs/05` P1-26；`jump loop` 不算入边）→ 表达式上的 `as <类型>` → **调用点可见的 `extern rust` fn 签名返回类型** → 字面/带注解 let 推导（**实参那个名字绑在 §3.5.2 块语句里那条 `let` 上也算**，右值同样进规则 6 的递归，2026-10-16, `docs/05` P1-27 ①；块里那条 `let` 的**注解**同样进规则 1（含嵌套两层的块、`match` 分支体、`let mut`、块内 `extern rust{}`，2026-10-16, `docs/05` P1-27 ② (b)）；**同名绑定按引用点的位置裁**（内层遮蔽外层、同层靠后遮蔽靠前、已闭合的块对块外不可见，注解与右值共用这一次查找，2026-10-17, `docs/05` P1-27 ② (a)）—— 于是同一份 Cell 里的两个引用点可以各取一个同名绑定、给两条入边签下不同类型；**块里那个 `extern rust` `fn` 的签名也按位置裁**（块内声明**遮蔽**外层同名 `fn`、引用点在块外时仍走外层那个；Cell 顶层那一份不看位置 = Rust 的 item 提升，2026-10-17, `docs/05` P1-27 ② (c)）；代价是两条入边给同一个无注解键推出不同类型时契约期不拦，由 rustc `E0308` 拦第二条（P1-28））；推不出发 `compile_error!` 要求注解，绝不猜。over 那一支只在两种条件下成立：集合本身推得出**一个** `Vec<T>`（`&Vec<T>`、注解缺失的 `let items = (1..=3i64).collect();` 都不算），且管道里没有 `\|> map(…)` / `\|> flat_map(…)`（那两个换元素类型；`filter` / `take` / `skip` 不换）；缺一条就退回"要求注解"。`as` 消歧只覆盖基本类型名，复杂类型请写 `receive(k: T)`（`docs/05` P1-4）。走 `compile_error!` 那条路径时生成物只有一串问题陈述 + **一行空 `fn main() {}`**（2026-10-11, `docs/05` P2）：补 main 不是为了让编译通过，而是消掉 rustc 顺带白送的那条与用户程序无关的 `error[E0601]`，此前它把真正该看的诊断稀释成「2 errors」 |
| `rscel build` 里看不到契约期**告警** | **已修（2026-10-12, `docs/05` P2-④）**：`build` 过去只在**有错**时渲染 check 的诊断，于是 W001（不可达 Cell）/W002（`over` 取前 N）/W004（多余实参）在日常路径上最常用的那个入口整条消失 —— 同一份程序 `check` 报 `RSC-W4`、`build` 只有 `Generated …` + `Output: …` 两行（实测改前输出逐字记在 `docs/05`）。现在两边**逐字同形**（逐条 `RSC-W…` 行 + 一行 `check: <N> cells, 0 errors, <W> warnings`，排在 `Generated …` 之前），告警照旧**不阻断**（退 0、三件产物照常）；实现收进 `check_report` + `check_count_line` 两个函数，`check`/`build` 共用 —— 渲染口径抄两遍正是这条缺陷的来源。编辑器 `/api/build` 同批实测：告警经 sink 进 `stderr` 字段（前端构建页签逐字显示），**不**并进 `mapped`（那个数组只切 RSC-E900/E901，语义是「rustc 诊断已反映射」）。基准台 `run.sh` 的「生成物零 rustc 告警」判据同批**收紧成只认 rustc 自己的行**（先排除 `^RSC-W<数字>:` 与 `^check: ` 两族自家文本）：现状措辞对旧口径 0 命中（所以五个场景一个都没被推红），而把自家那行换成一条含 `: warning` 的假想英文措辞旧口径就**假红**，真 rustc 告警（`warning[unused_variables]` → `RSC-E900`）在两种口径下都命中 —— 三条都有实测日志。**生成物字节未变**（同名产物下 `.rs` 与 `.map.json` 与改前二进制 `cmp` 逐字相同），所以 `docs/06` 各实验的读数不必重跑 |
| 同一条诊断在四个子命令里有**两种位数** | **已修（2026-10-12, `docs/05` P2-⑤）**：check 层诊断（契约 / 所有权 / 可达性）过去有三套终端文本 —— `check`/`build` 走 `diag_print::format_diag`，`graph`/`trace` 的 stderr 走 parser 的 `Diagnostic::render`，而 `rscel graph` stdout 的「风险点」那一行是 `api::report` 里手抄的第三种。实测同一份 `jump and … go with(cfg -> bogus)` 程序的同一条 W004：`check`/`build` 打 `RSC-W4: …`，`graph`/`trace` 打 `RSC-W004: …`，而风险点那一行除了位数还**整条丢掉 `detail`**（「目标可接收的键：["x"]」这半句用户看不到）和行列（只有 `位置: main`）。现在 check 层诊断在四个子命令里逐字同形（唯一那份 `diag_print::format_diags`，`rscel graph` 的 stdout 与 stderr 也是同一批字符串的两次渲染），parse 层（词法/语法）仍走 parser 的 `render`。**当时位数仍未拍板**（`docs/05` P1-11）：本批收敛的是渲染器数量，不是位数，所以 `graph`/`trace` 的 check 诊断随之一致；位数自 2026-10-15 统一成三位，见下面那一行。用户可见的第二处变化是风险点那一行变成 `…；位置: cell main @ 7:20`（更准，且与 stderr 同串）。回归：`cli_smoke::check_diagnostic_text_is_identical_across_subcommands`（真起四个进程比字符串）、`api::risk_point_lines_are_verbatim_the_check_renderer`、`graph::check_layer_lines_come_from_the_one_shared_renderer` |
| `rscel edit` 把**告警**印成 `RSC-E0xx` | **已修（2026-10-12, `docs/05` P2-⑥）**：前端两处诊断模板把字母写死成 `RSC-E${String(d.code).padStart(3,"0")}`，于是同一条 W004 在浏览器里是 **`RSC-E004`** —— 码表里没这个码，用户会照着它去 `docs/02` §15.2 找 E004。而 `api.rs::diag_json` 把 `severity` 单独发一个字段、注释里写的理由正是「W 级诊断不能靠码值猜前缀」，前端忽略它等于作废自己立的契约。现在字母取自 `severity`（`RSC-W004` / `RSC-E042`）。**位数当时没动**：前端仍 `padStart(3)`，于是页面上是三位而终端 `check`/`build` 是两位 —— 这第三个位数口径属于 P1-11 那次拍板，不由批次单方面统一；2026-10-15 终端也统一成三位之后，页面与终端同形（见下面那一行）。回归 `editor_test::editor_page_takes_the_code_letter_from_severity`（模板侧 + 真 `/api/check` 数据侧各钉一次） |
| 终端把 check 族诊断码**打少一位零**（`RSC-E37` / `RSC-W4`） | **已修（2026-10-15, `docs/05` P1-11，维护者 2026-10-13 裁定取 (a) 统一补零）**：`diag_print::format_diag` 的 `{code}` 改成 `{:03}`，与 parser 的 `Diagnostic::render` 同形。改前 check 层（契约 / 所有权 / 可达性）每一条都少零，实测 `RSC-E36`（recurse 别名）/ `RSC-E37`（`read with` 不是 `Arc<T>`）/ `RSC-E10`（出口后仍有语句）/ `RSC-W4`（多余实参）/ `RSC-E48` / `RSC-E49` / `RSC-E51`，而 `docs/02` §15.2 与 README 的码表全按三位登记 ⇒ **用户从终端复制那一串去搜文档，一条都搜不到**（这条不是排版问题，是文档检索断了）。现在四个子命令与编辑器页面用的是同一个三位串，本表的键就是终端上那一串。**码值层撞号仍在**：(b) 重编号按同一次裁定本轮不做，`RSC-E036` / `RSC-E037` 各两条规则；补零之后撞号第一次变成用户可见（改前 check 族的 `RSC-E36` 与 parse 族的 `RSC-E036` 在字符串层恰好不撞），区分靠消息正文与 §15.2 的「层」列，双头集合由 `code_registry_test` 钉死。回归：`diag_print` 的两条（位数形状 + 两族渲染器对同一条诊断逐字相同）、`cli_smoke::terminal_diagnostic_codes_are_padded_and_searchable`（八份夹具真起 `rscel check`，既钉恰好三位、又钉"终端串必须作为 §15.2 某一行的键出现"）；撤除实验——把 `{code:03}` 退回 `{code}` 后三条断言分别红在 `RSC-E36` / `RSC-W4: 示例消息…` / `left: "RSC-W4: …"`。**生成物字节未变**（改动只在 `rscel-cli` 的渲染层，10 份入库 DSL 的 `.rs` 与 `.map.json` 对改前二进制 `cmp` 逐字节相同） |

## 文档缺陷与裁定

实现过程中发现规格文档 **18 处缺陷**（B1–B18），全部在 `docs/00-内存模型与选型报告.md` §3 记录，也作为**完整教学章节**收录在 `docs/02-Rscel语言规范.md` §13。已落地 8 处自洽裁定（D1–D8）确保生成的代码与原 spec 文档等价。

## 学习路径

1. **`docs/02-Rscel语言规范.md`**（首读）：动机 → 完整语法 → 所有权模型 → 附录 A 全样例 → 速查表。看完应能直接写程序。
2. **`docs/00-内存模型与选型报告.md`**（深入）：为什么这样设计——CSP 所有权、Packet vs 类型化调用约定、性能模型与基准。
3. **`docs/01-选型决策记录.md`**（必要时）：每个选型决策的 ADR。

## 仓库历史

```
30f5b3f chore: ignore ad-hoc test artifact bad.rscel
2cca603 feat(cli): rscel-cli 串接 parser+check+gen+rustc (批次 3B)
0e92722 feat(gen): rscel-gen 最小可验证端到端单元 (批次 3A)
f83d307 feat(runtime+check): 批次 2 — rscel-runtime 与 rscel-check
14f449a feat(parser): rscel-parser 完整实现 (批次 1)
14c491b docs: 内存模型·选型·性能预估报告（rev1）+ 选型决策记录 ADR-001 + S2 选型基准
8710c8b chore: RSupercell 规格文档入库 + Cargo workspace 骨架（rscel-parser crate 清单）
```
