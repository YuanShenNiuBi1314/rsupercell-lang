# Changelog

本项目遵循语义化版本；`rscel` 的**发布版本**（本节）与**语言规范修订号**
（`docs/02` 标题里的 v0.3）是两个独立编号，不要混用。

**版本串形态 `MAJOR.MINOR.PATCH[-a]`，全小写。每个周期发两版：裸号 `X.Y.Z` 是「测试版」（当期 HEAD
的快照），带 `-a` 的 `X.Y.(Z+1)-a` 是「修复版」——它随版附带针对上一格测试版的压力测试源码（`stress/`）
与修复，是对外该用的那一版。`-a` 占用**下一个** patch 槽：semver 里 `0.1.2-a < 0.1.2`，若写成
`0.1.1 → 0.1.1-a` 那种同号形态，修复版会被判定成比它要修的版本更旧。`-a` 只表示"修复版"，
**不表示**是否承诺向下兼容（旧口径已废）；兼容承诺另立文字判据。进位口径：
PATCH 修缺陷与工具链，MINOR 新增语言面（语法糖、关键字、契约码）或新子命令，MAJOR 是破坏性语义变更。
**历史版本不改写**：`v0.1.0-a` 与 `v0.1.1-a` 是旧口径下发布的，按当时的读法理解，新口径从下一个新号起生效。

## 未发布（0.1.1 之后的开发中）

（本段从 2026-11-28 发布 `0.1.1` 之后开始累积；下一版发布时整段收进版本号。）

## 0.1.1 — 2026-11-28

本版是**测试版**（裸号 = 当期 HEAD 快照，不承诺未验证的性能或兼容结论）；对应的修复版是 `0.1.2-a`，随版带 `stress/` 压力测试源码。下面整段收的是 2026-10-18 发布 `0.1.1-a` 之后已提交且过门禁的变化。

### Added
- **`stress/`：六类压力与对抗测试台，随带 `-a` 的修复版一起发布**（`docs/05` P2-㉒）。
  `bash stress/run.sh` 默认**干跑**（只列将要测什么），`--apply` 才真跑；六类 = 规模压 / 限流与资源 /
  垃圾代码 / 随机与对抗 / 并发与一致性 / 可复现性。只依赖 `bash` + `awk` + `sed` + 同包 `rscel` 源码，
  在发布物内部可独立跑通。垃圾样本的验收口径是**"必须按预期报错"**而不是"不崩"：
  静默通过、退 0、或只丢一个 `RSC-E900` 不说根因都算缺陷。
  第一轮在 `0.1.1-a` 同代二进制上跑出 **PASS 62 / FAIL 4**，四条红的分别对应四条已登记缺陷，
  清单与理由见 `stress/README.md` 的「现在有几条是红的」与 `stress/REPORT-local-0.1.1-a.md`。
- **两条入边给同一个无注解 `receive` 键推出不同类型，现在停在契约期：`RSC-E054`（`docs/05` P1-28，2026-10-18 落地）。**
  S2 的类型化调用约定只能给这个键写**一个**类型，而 `TypeEnv::build` 的口径是「第一条推得出的边签下槽位、
  后来者不覆盖」—— 谁赢由源文本顺序决定，正是 D2「绝不猜」不许的那种猜测。改前实测两格
  （样例 `target/scratch/batch-p127c/samples/{s07,s16}`）：`check OK: 2 cells, 0 errors` 退 **0**、`build` 退 **2**，
  收费的是 rustc 的 `error[E0308]: mismatched types`（经 `RSC-E900` 反映射回 `cell main @ 8:10` = 那条语句的**行首**，
  既不点名是哪个键、也没说两侧各是什么类型），而 `.rs` / `.map.json` 已经落盘。
  现在 `check` / `build` 都退 **1**、三件产物一个不落，位置报在**对不上的那一侧**那条实参自己身上，
  `detail` 列出两侧各自的出身与两种修法（给键补注解 `receive(k: T)` / 把各条实参改成同一类型）。
  四种形状明确**不**报，各有回归钉住：两侧类型相同（比较口径 = 去全部空白 + 剥 `&` 之后的生命周期段，
  所以 `Vec< i64 >` 与 `Vec<i64>`、`&'static str` 与 `&str` 算同一个类型）、键上已写注解（不符仍交 rustc 按注解查，
  那条位置更准）、`jump loop`（§9.2 刷的是**本 Cell** 形参，不跨 Cell ⇒ 不是入边）、多包键 `g1.W1.A`
  （类型来自兄弟实例的输出契约，§6.5 / S4）。另有一条可靠性闸门：D2 里唯一「按运算符猜」的规则给出的
  近似值不作矛盾证据 —— 少了它，`1 + items.len()` 与 `items.len()` 这种两侧真类型都是 `usize` 的合法程序会被挡在门外。
  **码值登记在 `rscel-check` 的号段，诊断由 `rscel-cli` 合成**：判据的证据出自 `rscel-gen` 的 D2 求解器，
  而 check 只许依赖 parser（硬约束）。五个入口（`check` / `build` / `graph` / `trace` / 编辑器 `/api/check`）
  走同一份 ⇒ 退出码一致。**生成物字节未变**，回归 +25（`ty` 单测 +13、`cli_smoke` +12），码串总数 42 → **43**。
- **同一个 Cell 里两条 `exit go with` 交不同键集，现在停在契约期：`RSC-E055`（`docs/05` P1-37，2026-10-19 落地，批次自裁定）。**
  `Ret_<名>` 的字段表是本 Cell **全部**出口的键**并集**（上一条 P1-24 把并集的扫描面拉齐到 §3.5.2 块语句），
  而每一条 `exit` 只构造自己那几个键 ⇒ 只要一个 Cell 里存在两条键集不等的 `exit`，就必然有至少一句 `return`
  交不齐字段。改前实测（样例 `target/scratch/p124/samples/s11_diff_keys_both.rscel`，块里交 `v` + 顶层交 `w`）：
  `check OK: 1 cells, 0 errors` 退 **0**、`build` 退 **2**，收费的是两条 rustc `error[E0063]: missing field`
  （6:10 缺 `w`、8:1 缺 `v`，经 `RSC-E900` 才映射回 DSL 行）。现在 `check` / `build` / `graph` / `trace` 都退 **1**、
  三件产物一个不落，**逐条**发诊断（与 rustc 那两条一一对应）：本条交回什么、字段表按哪个并集生成、
  缺的那个键由第几行那条 `exit` 供，两种改法都给出（让每条 `exit` 交回同一组键 / 走不到那条出口的那一支改成 `die;`）。
  **为什么不是补字段**：把缺的键做成 `Option<…>` 改的是 §6.1 的返回契约本身，用 `Ret::default()` 填零是
  E048 那次裁定明令禁止的静默降级（D2「绝不猜」同一条红线）⇒ 没有第三种自洽填法。
  三条边界各带反面闸门：只比键集不比类型（同键不同类型归 D2 那一族）、不管终止性（一条 `exit` 终不终止本 Cell
  归 §3.7 / E010，P1-24 已裁，两者收费面不相干）、键名推不出来的那一条不参与比较（那一格同日另立
  **P1-39**、现**已关闭**：E040 的扫描面也认 `exit` 实参，那一行先被拦在契约期，见下面 P1-39 那一条）。
  空实参表 `exit go with()` 算合法键集 ∅、与非空并集相遇时照样收费；键集相同的两条出口（P1-24 那批刚放行的形状）
  与跨 Cell 的键集不同都不报。**生成物零改动**：动的是 `rscel-check`，10 份入库 DSL × 六路两臂逐字节相同。
  回归 **+15**（`contracts_err` +9、`contracts_ok` +2、`cli_smoke` +4），码串总数 43 → **44**。

### Fixed
- **`match` 臂与守卫里的多包 `receive` 别名读取现在停在契约期：`RSC-E053`（`docs/05` P1-25③，2026-11-28 落地）。**
  改前 `m => { a + m }`、`m if a > 0 => m` 与嵌套 `match` 臂都把 `check` 放过，直到 rustc
  `E0425: cannot find value v_a`，且生成物已经落盘。现在按顶层逗号分臂，扫描 scrutinee、
  守卫与无歧义的臂表达式；模式绑定名、成员/路径段与结构体字段名不进入读取集。带 `let`
  或语句的臂块、结构体字面量与宏体仍保持 opaque，认不出边界就整段不扫。合法模式遮蔽、
  臂块局部绑定与同绑定作用域内读取仍零误报；共享 Frozen 扫描器同步把臂内交出冻结别名
  从旧漏报改为 E062。两臂六格七路 **42 行 / 12 DIFF**，差异只在三个越界格的
  `check`/`build`/`.rs`/`.map.json`；十份入库 DSL 六路 **60 行逐字节 0 差**。
  单因素撤除打靶四红两绿、还原后绿。未新增码值，回归 **+7**，门禁 884 → **891**。
- **单表达式块里的多包 `receive` 别名读取现在停在契约期：`RSC-E053`（`docs/05` P1-25②，2026-11-28 落地）。**
  改前 `let z = { a };` 与 `out("z=", { a + 1i64 });` 都把花括号当不透明文本，越界别名继续
  `check` 退 0、`build` 退 2，最终由 rustc `E0425: cannot find value v_a` 反映射到 Cell 行首，
  且生成物已经落盘。现在只扫描赋值右端或实参位置直接写出的单表达式块：嵌套单表达式块逐层扫，
  闭包形参继续遮蔽外层别名；块内 `let`、`match` 臂、结构体字面量与宏体仍整体不猜，任一帧拿不准就
  整块不扫，不会把块内绑定误当越界读取。`check` / `build` 都退 1、只报一条 E053、三件产物一个不落；
  合法遮蔽与同绑定作用域内 `jump sync` 之后读取仍退 0 并真实运行。共享词法扫描器也供 Frozen
  E062 使用，因此 `let __moved = { data };` 从旧漏报转为 E062，这是联动修正而非生成器语义变化。
  两臂五格七路矩阵 **35 行 / 8 DIFF**，差异只在两个越界格的 `check` / `build` / `.rs` / `.map.json`；
  十份入库 DSL 六路 **60 行逐字节 0 差**。未新增码值，回归 **+7**，门禁 877 → **884**。
  `match` 臂仍开放（P1-25③）。
- **末尾那条不终止本实例的 `jump` 不再被当成出口：`check` / 图上「终结方式」/ `trace` 三个面同判**
  （`docs/05` P1-40，2026-10-19 落地，批次自裁定：终止性以 §5.3 与 §7 那张「是否出口」表为准，
  也就是 `converge::tail_exit()` 那一份判据；不是收敛检查 CFG 第二遍自己那份 `match` 臂）。
  改前三处两两不同判，实测（夹具 `target/scratch/p140/samples/p140_c{4,5,9}*.rscel`）：
  ① 末尾写 `jump and t go with(…) group g;` 或 `jump recurse t … group g;` 的 Cell ——
  `check` 退 **0**（整程序零诊断）、`trace` 不发那句「本实例无返回包」、`POST /api/graph` 的
  `terminal` 印 `and` / `recurse`（读起来像出口），而**同一个 `check_convergence` 的第零遍**
  用 `is_terminal` 判这两条「不终止本实例」；② `jump loop 本 Cell; jump and t when c …;`
  这种一个出口都没有的程序同样退 **0** —— E014 那一判把带 `when` 的 `and`/`recurse` 也算进
  「有出口」；③ 带 `when` 的 plain `jump` 收尾则是**方向相反**的两格并存：`check` 报 E010
  而图上照样印 `plain`。
  现在三处读同一份判据：不终止本实例的 jump（`and` / `recurse` / `loop` / 带 `when` 的 plain）
  收尾 ⇒ `check` 退 **1** 报 **E010**（无条件自跳 `loop` 那一格由 **E014** 管），图上那一列写
  「（末尾非出口，fallthrough）」，`trace` 发那句「本实例无返回包」。**kind 没有丢** —— 它一直
  挂在那条**出边**的 `kind` 上，这一列只回答「怎么终结」。
  ⚠ **这是一次收费面变宽的改动**：`jump and` / `jump recurse` 本身照旧合法，但写在 Cell 末尾时
  从此必须有后续的真出口 —— 常见改法是紧跟 `jump sync <g>;` 再 `exit go with(…)`
  （附录 A.2 那份 `jump_and_worker.rscel` 本来就是这种形状）。10 份入库 DSL 没有任何 Cell 以
  不终止的 jump 收尾（静态扫 26 份 `.rscel` 命中 **0**），两臂六路（`check` / `graph` / `trace` /
  `build` 文本 / 生成 `.rs` / `.map.json`）**60 行逐字 0 差**。没有新增码值（E010 / E014 都是既有码）。
- **`exit go with` 里推不出键名的实参现在停在契约期：复用 `RSC-E040`，扫描面补上 `exit` 那一半**
  （`docs/05` P1-39，2026-10-19 落地，批次自裁定；判据不需要拍板 —— §9.1 规则 1 与 `code::E040`
  早就裁完，缺的只是它只挂在 `check_jump_stmt` 的 `j.args` 上）。改前 `exit go with(n - 1)` 是
  `check OK: 1 cells, 0 errors` 退 **0**、`build` 退 **2**，红在 rustc `E0560: struct RetMain has no
  field named _0`（位置反映射回 `cell main @ 4:1` = 那条 `exit` 的行首，既不点名是哪个实参、也没说
  要写键名，而 `.rs` / `.map.json` 已经落盘）；机制是 gen 两侧口径不一致 —— 字段表按
  `effective_key()` **跳过**空键、发射那一句却写成位置名 `_{i}`。**处置在判据这一侧而不是命名那一侧**：
  判据收成**一个**发出点 `contracts.rs::check_arg_key()`，jump 那一支改成调它，exit 那一支由新增的
  `check_exit_arg_keys()` 调用、扫描面读**已有**的那张递归表 `cell_exit_sites`（顶层 + §3.5.2 块语句 +
  再嵌套）；让 gen 也去猜一个 `_0` 字段名等于两侧一起猜，§9.1 那句「推不出来就要求写键名」就永远
  落不了地（D2「绝不猜」同一条红线）。现在四个入口（`check` / `build` / `graph` / `trace`）都退 **1**、
  三件产物一个不落，**逐实参**发诊断、位置落在那条实参自己身上（顶层 `4:14`；块里那一形 `4:25`；
  嵌到第二层 `5:27`），一条 `exit` 里两个犯错的实参发两条（改前 rustc 也正是两条 `E0560` ⇒ 条数一致）。
  实测两臂（改前臂 = `dda2424` 的 worktree 现编二进制 `a113025f07006366`、改后臂 = 最终树
  `b30d91aaf5249b31`）：7 份夹具 × 4 面 = **28 行、16 DIFF**，差的正好是 4 份带那一形的夹具 × 4 面；
  3 份合法夹具（写了 `-> 键` / 简单标识符 / 空实参表）的 12 行两臂**逐字相同**、build 照旧退 **0**。
  撤除三把刀（入库台子 `scripts/bench/ablation.sh`，六路合跑基线 **297**）：**A1** 撤 exit 侧扫描面 ⇒
  绿 291 / 红 **6**（jump 那一格照旧绿）、**A2** 撤 jump 侧发出点 ⇒ 绿 295 / 红 **2**（exit 那四格照旧绿）
  ⇒ 两支**互不兜底**、红集不同 = 两个因素、**A3** 摘掉判据本身 ⇒ 绿 218 / 红 **79**（反方向：过收费）。
  六路 cmp：10 份入库 DSL **60 行 0 差**（语料里 19 条非空 `exit` 实参**全部**带 `-> 键` ⇒ 结构性零位移）。
  P1-37 那条反面闸门（键名推不出的那条不参与 E055 的并集比较）**断言方向不变**，只从单边升级成
  两侧同钉（加 `contains(&40)`）。**未新增码值**（`code_registry_test` 码串总数照旧 **44**、`docs/02`
  §15.2 的补零可检索表不动，只把 E040 那一行的扫描面写全）；回归 **+7**（全在 `contracts_err_test`），
  **未新增 target**（仍 43 个），门禁 863 → **870**。同批量到、本批**不**修的一格登记为 **P2-㉖**：
  `rscel-gen` 作为**库**被直接调用时没有契约闸门（五个 CLI 入口都先过 `check_all`），同一份夹具仍
  发射 `return Some(RetMain { _0: n - 1 });` 而字段表是 `struct RetMain {}` ⇒ 生成物自己不自洽。
- **块收尾那条出口现在在两个「给用户看」的面上也算出口**（`docs/05` P1-38 ①②，2026-10-19 落地，批次自裁定；
  判据不需要拍板 —— §3.7 那句「无块头的块以出口收尾就是出口」早在 P1-19 就裁完了，缺的只是把它兑现到显示面）。
  拓扑数据里每个节点的「终结方式」一列（`terminal`，编辑器节点栏印的就是它）与 `rscel trace` 末尾那句
  「`<cell>` 末尾不是出口语句（fallthrough），本实例无返回包」，改前各自对 `body.last()` 再做一次字面类型判断，
  于是 `{ exit go with(y -> v); }` 收尾的 Cell 在**同一份输出**里前后矛盾：`outputs` 那一列早就列出了 `v`（P1-24），
  「终结方式」却写着 `（末尾非出口，fallthrough）`，trace 又说「本实例无返回包」——而**那份 trace 自己刚画出的
  Exit step 就带着 `v`**。现在判据只有**一份**（`converge::tail_exit()` 返回末尾那条真正终止本实例的出口语句本身，
  无块头的块逐层下钻；`is_terminal()` 改成它的 `is_some()`），两处各读它一次。实测两臂（改前臂 = HEAD worktree
  二进制 `a318ccfd1e416468`、改后臂 = 最终树 `aa9b24fa4884c04f`，样例 `target/scratch/p138/samples/`）：
  `check` 与 `rscel graph` 的文本报告两臂逐字相同、都退 **0**（诊断一个字没动）；trace 那条 note 从 **1 命中 →
  0 命中**（改前逐字 `  - \`w\` 末尾不是出口语句（fallthrough），本实例无返回包`），而出口行两臂都在
  （`   2.  w @10  [exit]  exit go with(y -> v)`）；编辑器那一列从 `"terminal": "（末尾非出口，fallthrough）"`
  变成 `"terminal": "exit go with（块内）"`（「块内」沿用 mermaid 边标签里早就有的词形，标的是**出处**而不是
  第二种出口）。反面闸门三格两臂逐字相同：`out(y);` 收尾照旧 fallthrough + 照旧发那条 note + 都退 **1**，
  带块头的 `if c { die; }` 与出口写在块中间的 `{ die; out(y); }` 也照旧（§3.7 维持"不算出口"不变）。
  **取证的面换了**：`terminal` 从来不在 `rscel graph` 的文本报告里（两臂 `grep -c fallthrough` 都是 **0**），
  它只经 `POST /api/graph` 的 JSON 出给编辑器 ⇒ 用户面测试改落 `editor_test`（真 TCP、真表单）。
  **生成物零改动**：10 份入库 DSL × 六路两臂 **60 行逐字节相同**（入库语料一个块语句都没有 ⇒ 结构性零位移）。
  回归 **+6**（`topology_test` +2：九格形状矩阵带横断言「标签含 fallthrough ⇔ converge 报未收敛」，另钉住
  不终止 jump 收尾那一格的**今日**读数；`rscel-check` 单测 +2；`editor_test` +1；`cli_smoke` +1），
  未新增 target（仍 43 个）、**未新增码值**。撤除打靶（入库台子 `scripts/bench/ablation.sh`，合跑 161 条）：
  撤 graph 那一半 ⇒ 绿 159 / 红 **2**（正是 graph 那两面）、撤 trace 那一半 ⇒ 绿 158 / 红 **3**（正是 trace 那三面），
  两支互不兜底；只撤「（块内）」那一处标注 ⇒ 红集与第一把一字不差，明写**不构成单因素**、只证明有牙。
  **同批量到、本批不修的两格已立案**：热 Cell 真实体展开的资格仍要求 `cell.body.last()` 字面是 `Stmt::Exit`
  （性能档，留在 P1-38 ③，要先有 `docs/06` 的候选条目与 before/after 比值）；末尾那条**不终止本实例**的
  `jump`（`and` / `loop` / `recurse` / 带 `when` 的 plain）仍被标成它自己的 kind、也不发那条 note，而 converge
  自己的 CFG 第二遍又把无条件 `and`/`recurse` 当合法终点、`is_terminal` 不认 ⇒ 三处两两不同判 ⇒ **P1-40**。
- **写在 §3.5.2 块语句里那条 `exit go with` 的返回键，现在进了 `Ret_<名>` 的字段表**（`docs/05` P1-24，2026-10-19 落地，批次自裁定）。
  生成器对块语句是**递归发射**的，块里那条 `exit` 照样写 `return Some(Ret_<名> { 键: 实参 })`，而两侧的键集改前都只扫顶层
  ⇒ 字段表少一个键。实测十三格矩阵（样例 `target/scratch/p124/samples/`，两臂 `8fc17891cc…` / `68abe1f321…`）：
  `{ exit go with(9i64 -> v); }` 收尾、`if n > 0 { exit go with(9i64 -> v); } die;`、两层嵌套 `{ { … } }`、
  实参绑在同一个块里的 `{ let t = n + 8i64; exit go with(t -> v); }` 四形改前都是 `check` 退 **0** + `build` 退 **2**
  （rustc `error[E0560]: struct \`RetMain\` has no field named \`v\``，经 `RSC-E900` 指回 DSL 行），现在都退 **0** 且真跑出结果；
  **契约侧更早**：子 Cell 只在块里交回 `v` 时，父侧 `receive(g1.W1.v)` 改前退 **1** 报
  `RSC-E044 … 子 Cell \`w\` 输出键集 = []`（合法程序被拒），现在退 **0** + 跑出 `got= 2`；
  `jump side when n > 0;` × 块里那条带键出口改前走到 rustc 的 `E0560`，现在停在 **E048** 退 **1**、三件产物一个不落
  （E048 那句判据写的就是"本 Cell 的返回结构体有没有字段"，从此名副其实）。
  四处一起改读同一张表：gen 的 `ty::cell_exit_args`（`collect_type_errors` / `collect_outputs` / 多包槽位类型三个消费方共用）、
  check 的 `collect_output_keys`、`cell_only_dies`（"本 Cell 有没有 `exit`"，S3 读的那一问）与 `rscel graph` 每 Cell 的输出键；
  顺手删掉一份同判据的死代码副本 `exit_arg_keys`。**终止性一格没动**（§5.3 白纸黑字：带块头的块不算出口，
  无块头但出口写在块中间的也不算）—— 落进那一格的带键出口由**既有 RSC-E010** 在契约期拦下（实测两臂逐字相同，退 **1**、
  产物不落），所以本批**没有新增码值**、也没有把任何一种合法形状变成红。反面闸门：块里那条与顶层那条交**同一个键**
  的形状改前改后逐字相同（`check` 退 0 / `build` 退 0）。**生成物零改动**：10 份入库 DSL × 六路两臂 60 行逐字节相同
  （入库语料一个块语句都没有 ⇒ 结构性零位移）。回归 **+15**（`contracts_ok` +4、`contracts_err` +2、`converge` +3、
  `gen_smoke` +3、`cli_smoke` +2、`topology_test` +1，未新增 target）。撤除打靶四把单因素刀红 **4 / 5 / 1 / 1** 条，
  另两把（撤"再递归那一臂"、撤"引用点作用域链"）不构成单因素、只证明判据有牙，红集与理由记在 `docs/05` 那条的关闭记录里。
  **同批量到两格仍开着的账**已立案：同一 Cell 两条 `exit` 交**不同**键集时没有契约期诊断（实测从 `E0560` 换成 `E0063`，
  都退 2）⇒ **P1-37**；`rscel graph` 的"末尾是不是出口"标签、`rscel trace` 那句 fallthrough 提示与热 Cell 展开资格
  仍只认顶层那条 `Stmt::Exit` ⇒ **P1-38**。
- **多包 receive 点号读法的越界现在也停在契约期：`RSC-E053` 两种拼写都认得了**（`docs/05` P1-36，2026-10-19 落地）。
  下一格把 `g1.W1.A` 与 `as` 别名收成**同一个槽位的两种拼写**，而那条作用域判据只认得后者：
  `receive(g1.W1.A);` + 块里 `jump sync g1` + 块外 `out("A=", g1.W1.A)` 改前是 `check OK: 2 cells, 0 errors` 退 **0** +
  `rscel build` 退 **2**（rustc `error[E0425]: cannot find value \`v_a\` in this scope`，反映射点名 `cell main @ 8:1`），
  而同一形状写成 `receive(g1.W1.A) as (a)` + 块外读 `a` 退的是 **1** —— 两种拼写走两条不同的路。
  现在 `rscel-check` 给「整串等于本 Cell 声明过的 `pkg.name`」那一形**单独**做一次读取识别（词法走法逐字对着
  `rscel-gen` 的 `rewrite` / `longest_path_hit`），比较作用域用的 `binding_reaches` 一字未改 ⇒ 退 **1**、三件产物一个不落，
  消息点名的仍是那个**别名**。**与 C4 共用的那份 `ownership::read_idents` 一个字没动**：把「`.` 之后算读取」改进那里
  会同时把 `ret.A` 记成一次读取、动的是所有权那一族的判定面（那是第二个因素）。四格反面闸门钉住它没有多认：
  `ret.A`（排在 `.` 之后的真字段访问）、`g1 . W1 . A`（带空格的写法）、`rec.g1.W1.A`（路径头部是别人的字段）、
  字符串与注释里的同一串；合法那一侧（同块 sync 之后按点号读）改前改后逐字相同（`build` 退 **0**、跑出 `A= 2`）。
  **生成物零改动**：10 份入库 DSL × 六路（`check`/`graph`/`trace`/`build` 文本/`.rs`/`.map.json`）两臂 60 行逐字节相同。
- **多包 receive 的点号读法 `g1.W1.A` 现在编得过**（`docs/05` P1-22，2026-10-19 落地；批次自裁定取「算糖」，
  依据是 `docs/02` §6.5 那行注释「后续可访问 `g.W1.<key>`」白纸黑字承诺了它）。
  改前 `receive(g1.W1.A);` 之后不写 `as`、直接 `out("A=", g1.W1.A)` ⇒ `check OK: 2 cells, 0 errors` 退 **0**、
  `rscel build` 退 **2**（rustc `error[E0425]: cannot find value \`g1\` in this scope`），因为 `rscel-gen` 的
  `rewrite` 只重写**末段**（`A` → `v_a`）而把 `g1.W1.` 前缀原样发射进 Rust —— 重写只做了一半，留下的那一半
  恰好是编不过的那一半。现在点号全路径与 `as` 别名是**同一个槽位的两种拼写**，都换成同一个 `v_<序号>`：
  顶层那格跑出 **`A= 2`**，两个槽位各用点号读法跑出 **`A= 2 B= 4`**（各自解各自的包，改前两条 `E0425`）。
  匹配口径是**整串最长前缀**，所以 `g1.W1.A.len()` 只换前三段、后面照旧是真 Rust 的方法链。
  同一条判据的另一半一起收掉：整串不命中时，排在 `.` 之后的那一段**不**再单独当别名换掉 —— 那是字段访问，
  改前 `let r = 1i64..3i64; let n = r.end - r.start;`（别名恰好叫 `start`）会被换成 `r.v_a`，
  rustc `error[E0609]: no field \`v_a\``、`build` 退 **2**；现在原样透传、跑出 `start= 0 span= 2`。
  **明确没修的那一格**：点号读法的**越界**（`jump sync` 绑在块里、块外用点号读）仍由 rustc 兜住
  （`E0425: cannot find value \`v_a\``、退 2），因为 RSC-E053 的引用识别 `ownership::read_idents` 把 `.` 之后的
  标识符按字段处理（`docs/02` §15.2 那一行写明它偏向漏报）⇒ 登记为 `docs/05` **P1-36**。
  拼写要求：点号读法要**照声明逐字写**，`g1 . W1 . A` 那种带空格的写法不算。
  回归 +8：`rewrite` 单测 +3、`gen_smoke` +3（顶层 `A= 2` / 双包 `A= 2 B= 4` / 字段访问反面闸门）、
  `cli_smoke` +2（真 `rscel build` 正面一条 + 「没声明的键整串原样留着、退 2」反面闸门）；
  撤除打靶四刀分别 **3 / 7 / 2 / 6 红**（最后一刀把全路径交错插进别名那一段，连带 5 条既有 `jump and`
  端到端红 ⇒ 「映射表前段必须与 `keys` 逐位对齐」这条约束原本就有闸门）。
  零位移：10 份入库 DSL × 六路（`check`/`graph`/`trace`/`build` 文本/生成 `.rs`/`.map.json`）两臂 **60 行 0 差**
  —— 语料里那份带 `W<k>` 的 `jump_and_worker.rscel` 只在**声明**里写点号、读取走 `as` 别名，所以零位移是结构性的。


- **编辑器里「载入内置样例 → 按保存」不再覆盖你打开的那份文档**（`docs/05` P1-35，2026-10-18 落地）。
  这是两处各自被测试钉着的语义拼成的一条数据丢失链：页面上 `#example` 的 change 处理器把会话文件名置空
  （`state.file = null`），而 `save()` 发的就是 `file: state.file || ""` = 空串；服务端对空串的定义是
  「存回启动时那个文件」（§15.10 登记的契约，curl/脚本类客户端在用）。于是换个样例、按一下「保存」，
  用户那份文档被样例正文整份替掉 —— 没有确认、没有撤销、也没有备份。
  现在**只改前端**：`state.file` 为空时先向用户要一个新文件名（写在文档旁边，后缀必须是 `.rscel`），
  取消或只敲空白 ⇒ **一个请求都不发**；标题栏同时写明「样例：<名> —— 未命名，保存要新文件名」。
  服务端那一支一字未动，`file=""` 仍是「存回文档」。真页面实测：在样例态点两次「保存」（不给名字）
  网络里一个 `/api/save` 都没有；给出名字后新文件落在文档旁边而启动文档 sha1 逐字未变，第二次保存不再问、
  落同一个文件。回归 `editor_test::the_page_asks_for_a_name_before_saving_an_unnamed_document`（模板侧四条各钉
  一处：那一形消失 / 要名字排在 POST 之前 / 取消与空白名各自 `return` / 标题栏写明代价）
  + `…saving_under_a_new_name_leaves_the_start_document_alone`（数据侧：新名字落文档旁边、启动文档逐字节不动、
  `file=""` 仍然覆盖文档 = 契约未变）。撤除打靶五刀各红在**不同**那条断言上（不是同一条互相兜住），
  另有一刀是反向闸门：把服务端那一支改成拒绝空串 ⇒ 单测侧与 HTTP 侧各红 2 条。
- **编辑器里按第二次「保存」不再必 400（`docs/05` P1-34，2026-10-18 落地；原登记号 P1-30，与压力测试批
  撞号后按 `e86a413` 的先例改号）。** 前端把 `/api/save` 回执里的 `file` 存成 `state.file` 并在下一次保存时
  原样回传，而回执交回的是**目标的全路径**、绝对路径那一支只认「启动时那个文件」⇒ 另存一个新 `.rscel` 之后
  每一次保存都被拒（`绝对路径只允许启动时指定的文件：…`，页面上只是状态栏换一行红字）；相对带目录启动
  （`rscel edit target/…/doc/base.rscel`）更早就断：`/api/initial` 交回命令行那串**相对**字，回传时被当成
  「相对写根的名字」再拼一遍写根 ⇒ **第一次**保存就 400，理由里那串目录套了两层。
  现在两处交回的都是判据比过的那一份全路径，而白名单多出的一格只到**本会话上一次由白名单落成的那一个文件**
  为止 —— `..` / NUL / 后缀 / 「只许写根直接下面」四条拒绝一字未改，同目录另一个 `.rscel` 的绝对路径照样 400。
  代价写明：这一格是会话内存态，重启 `rscel edit` 即失效。回归 +6（`api::tests` +4、`editor_test` +2，
  其中两条是真 HTTP 连按保存的闭环），生成物字节未变（`rscel-parser` / `rscel-check` / `rscel-gen` 不在改动面上）。

## 0.1.1-a — 2026-10-18

相对 `0.1.0-a`（2026-10-11 首个公开版本）的全部变化。发布方式不变：白名单快照 + 全新单提交历史，
生成物零外部依赖。**回归测试从 0.1.0-a 的 233 条增至 768 条**（本版发布前在发布源上实测
`cargo test --workspace --no-fail-fast` = 768 通过 / 0 失败，`cargo clippy --workspace --all-targets
-- -D warnings` 零告警，端到端 `factorial_loop` → 120、`jump_and_worker` → `total= 12`）。
**性能口径没有新数字**：与同构手写 Rust 仍是"差在几个点的量级里"、单窗不算判定，
详见 README 的性能段；本版不声称任何新的达标结论。

### Added
- **`RSC-W003`：入口 Cell 的 `receive` 键承载不了命令行实参时发告警**（两类静默降级变成可见：注解类型不在 argv 白名单、`Vec<String>` 与其它键混用）。白名单判据从生成器下沉到 `rscel-parser`，`check` 与 `build` 共用同一把尺子。
- **`RSC-E048` / `E049` / `E051` / `E052` / `E053` 五条契约期新诊断**：带 `when` 的 plain jump 遇上"本 Cell 出口带键"、多目标 plain jump、多目标 `jump and … over …`、多目标 `jump recurse`、块外引用块内绑定的多包别名——四种从前要么静默要么只有跑起来才看见的形状，现在编译期点名。
- **`RSC-W060`**：小 POD 上显式 `force read with` 时给出改用 `go with` 的建议（`docs/02` §8.3 那句建议从此有了发出点）。
- **§3.5.2 块语句里的 DSL 真正成体系**：C1 的全部 jump 规则与 C6 可达性走进块内，`group` 与多包别名按**绑定作用域**裁定，D2 类型推断的四条规则各自跟上块语句（含块内 `extern rust fn` 签名）。
- **诊断码一律补零到三位**：终端上那一串就是码表的键，`E008` 与 `E080` 不再可能看混。
- **`rscel edit` 的写根跟着文档旁边，并接上 `--workdir`**；`Expect` 头里出现本服务没实现的期望令牌 ⇒ 按 RFC 9110 回 **417** 且不读请求体。
- **语法手册补齐 fan-in 与两条同名糖**：`receive` 是节点级一份（多入边不带来源前缀、每条边各自补齐全部键）；`go with(A, B, C, D)` 裸标识符按名字认领；`receive(A, B, C, D)` 可省类型注解。同时写明一条**不存在**的糖——`jump 三;` 整段省略 `go with` 会逐键报 `E042`。

### Fixed
- **编辑器印给用户的路径不再是 Windows 的 `\\?\` verbatim 形态，也不再混着印两种分隔符（`docs/05` P1-17，2026-10-18 落地）。**
  `/api/save` 拒绝越界时，理由里那两个路径出自 `std::fs::canonicalize`，逐字是 `\\?\D:\…\doc` —— 用户既抄不进
  资源管理器也粘不回命令行；同一格里「已保存到 …」把命令行里的 `/` 与 `Path::join` 接出的 `\` 混着印
  （实测 `D:/…/doc\brand_new.rscel`）。现在会话印出的每一串位置都走同一个口径：**Windows 上剥 `\\?\` 前缀**
  （`\\?\UNC\server\share` 剥回 `\\server\share`）、**分隔符统一成 `\`**，非 Windows 恒等。
  覆盖横幅两行、`--workdir` 那句启动错误、`/api/save` 的三条拒绝理由与回执、`/api/build` 的三串产物路径；
  把用户 POST 的 `file` 原样回显的那句仍逐字回显。
  **白名单一条也没放宽**：边界靠的是 `save_target` 拿 canonical 值做**比较**，与打印无关，
  10 份入库 DSL × `check`/`graph`/`trace` 两臂 **30/30 逐字节相同、退出码相同**。
- `/api/build` 在会话内串行，并发构建不再看到对方那份源；构建产物的**运行期退出码**并入结果，产物跑成非 0 不再报成成功。
- 透传文本两端空白各裁一次时，整段空白会返回反区间并当场 panic。
- `trace --arg` 改成具名优先占槽，参数错误按规格退 3（此前会错位槽位）。

### Performance
- 无判定性结论。基准台在本机受频率与抢占噪声限制（配对复现带宽于门禁余量），
  因此本版只重复既有口径：**缺口出得了复现带才叫"未达门禁"，出不了带只叫"未定论"**。

### Added
- **块外读那个块里绑定的多包别名，现在停在契约期：`RSC-E053`（`docs/05` P1-21，2026-10-16 落地）。**
  上一批（P1-20）裁的是「§3.5.2 块语句**就是** group 与多包 receive 别名的绑定作用域」，
  那一批把**创建者 / `jump sync`** 那一侧（E035、E044 的形状校验）改到了作用域口径，而
  **引用者**那一侧留给了下一批 —— 就是这一条。改前实测（HEAD 臂二进制 `e4d9fa6956…`，
  样例 `target/scratch/batch-p121/`）**六**个形状全部 `check OK: 2 cells, 0 errors` 退 **0** +
  `build` 退 **2**（rustc `E0425: cannot find value \`v_a\``，E900 反映射点名 `cell main @ 8:1`）：
  `n1` 块外 `out`、`n3` 同块里排在 sync **之前**的 `out`、`n4` 块外 `let b = a + 1i64`、
  `n6` 组创建了而整份 Cell 从没 `jump sync`、`n10b` 块外用 `jump … go with(a -> x)`、
  `n11` 块外用 `exit go with(a -> R)`。现在这六格都是 `RSC-E053` 退 **1**、三件产物一个不落。
  第七格 `n10`（同一处读法写在**顶层**那条 `jump` 上、后面还跟着语句）改前已被 **E010** 拦成退 1，
  改后是 **E053 + E010** 两条同现、各说各的根因，没有互相吞。
  **判据与 gen 逐字同源**：`emit_sync` 把 `let v_<id>` 发在**这条 `jump sync` 所在的那一层块里**，
  而 `rewrite` 换名字时不看语句在哪一层 —— 所以「看得见」= 同一层且排在它之后，或在那条 sync
  之后的**任何**更深一层里（Rust 词法作用域，与 `prefix_statements` 那套下标链同一把尺子）。
  覆盖面按 gen 的 `rewrite` **调用点集合**取（`out` / `let` 与透传语句 / `jump` 的条件、实参、
  `over`、`concurrent_limit` / `exit` 实参 / Cell 内 `extern rust{}` 块体），**不含**
  `return(<键> -> <别名>)`：那两支名字 gen 原样发射、不做重写。**只钉 `out` 那一支被数据否掉了**
  —— 撤除打靶实测它只关掉六格里的三格，剩下 `let` / `jump` 实参 / `exit` 实参那三格照旧交
  `build` 退 2（见下面那组打靶读数），等于把同一族缺陷留一半在暗处。引用识别复用 C4 那份词法扫描（`ownership::read_idents`），它偏向**漏报**
  （花括号深度大于 0 的内容、`.` 之后的字段名都不算引用），所以这一族剩下的漏网形状交的还是
  改前那一串 rustc 错误 —— 没有变得更坏，也没有假装已经收全。
  **代价**：只有"本来编不过"的程序换了失败位置（退 2 → 退 1，且多给出两种改法）。合法形状
  五格两臂逐字相同（`n2` 同块内先 sync 后读、`n5` 两个兄弟块各自绑定各自读、`n7` 顶层 sync +
  块里读、`n8` sync 之后更深一层块里读、`n9` 顶层 sync + 顶层读；`build` 都退 **0**，
  stdout 分别是 `A= 2` / `x= 2  y= 4` / `A= 2` / `A= 2` / `A= 2`）。
  **生成物零改动**：改动只在 `rscel-check`（`gen` / `parser` / `runtime` / `cli` 一个字没动），
  10 份入库 DSL × 六路（`check`/`graph`/`trace`/`build` 文本/`.rs`/`.map.json`）在两臂下
  **60 行 0 差**（入库语料一个 §3.5.2 块语句都没有 ⇒ 结构性零位移）。
  回归 +12：`contracts_err_test` +7（越界 `out`、`let`、排在 sync 之前、从未 sync、`exit` 实参、
  `jump` 实参、以及「形状非法时只发 E044 不许叠 E053」那条反面闸门）、`contracts_ok_test` +3
  （同块三件套 / 两个兄弟块 / sync 之后更深一层，全是防误报的合法形状）、`cli_smoke` +2
  （真 `rscel build` 正反两臂）+ 那张补零可检索表 10 → **11** 格、`code_registry_test`
  码串总数 41 → **42**。撤除打靶四次单因素（每次只摘一处、其余保持改后；逐字还原靠 `cp` 备份 +
  `sha1` 核对，四臂还原后 `contracts.rs` 都是 `8639bade…`）：
  ① 同层**不比先后**（`r.len() == binding.len()` 直接算看见）⇒ **1 红**
  （`e053_fires_for_a_read_placed_before_the_sync_in_the_same_block`），err 另 62 条全绿
  ⇒ 那一支只关"排在 sync 之前"这一格；
  ② 只认同层、**不往里穿透**（`r.len() != binding.len()` 一律算看不见）⇒ **1 红，而且红在合法
  那一侧**：`alias_read_deeper_inside_a_block_that_follows_the_sync_is_clean`（err 63 条全绿）
  ⇒ 这就是"把判据收紧过头会拦住合法程序"的直接证据；
  ③ 覆盖面退回**只钉 `Stmt::Out`**（= 登记时那条候选 ②）⇒ **3 红**
  （`e053_covers_a_let_read_not_only_the_out_read` / `…_exit_arg_read…` / `…_jump_arg_read…`），
  err 另 60 条与 ok 全 14 条绿 ⇒ 候选 ② 实测只关掉六格里的 `n1`/`n3`/`n6` 三格，剩下 `n4`/`n10b`/
  `n11` 三格照旧交 `build` 退 2 —— 选整族覆盖面就是这一组数据定的；
  ④ 把"从未绑定"那一支并回"作用域之外"那句 ⇒ **1 红**
  （`e053_names_the_missing_sync_when_the_group_is_never_synced`）⇒ 那条消息对本 Cell 从没 sync
  的形状是假话，分成两支有测试撑着。
  逐字读数与两臂二进制留在 `target/` 下不入库（改后臂 `f744ba07…` 出自**最终树**，形状矩阵与
  六路 cmp 都用它重跑过一遍，与早先那份 `85267430…` 的读数逐字相同）。

- **`rscel edit` 的 trace 回放现在有入口实参通道了：拓扑调试页多一个「入口实参」文本框。**
  （`docs/05` P2-⑱(c) → 拆成 **P2-⑲**，2026-10-16 落地；判据本来就不需要裁定 —— 缺的是一根输入通道，不是语言面决定。）
  改前那一格是**同一份源码在两个表面上给出两条链路**：终端 `rscel trace f --arg n=5` 打的是
  `→ a` + `packet: v=5`，而页面 `/api/trace` 的 `trace_opts` 只带 `max_items`、`entry_args` 走
  `..Default::default()` = 空 ⇒ 两条 `when` 全标 `(uninterpretable)`、packet 全 `(unbound)`、
  链路只剩入口那两条 jump ——「这条 `when` 到底走了哪边」这一格在页面上**做不到**。
  现在表单多收一个 `args` 字段，值是文本框原文，`api.rs::entry_args_from_text` 按 **ASCII 空白与逗号**
  切串后逐条喂进与终端同一个 `TraceOptions::entry_args` ⇒ **落位判据只有一份实现**
  （具名优先占槽、裸值填空槽、装不下的点名），页面侧没有第二套、也不许有。
  验收不是两边各写一遍期望值，而是**真起进程对读数**：
  `editor_test::trace_endpoint_with_entry_args_simulates_the_same_run_as_the_terminal` 把两个表面各自
  折成同一个结构（逐步 `cell/line/kind/text/packet/group/note` + 末尾说明）再 `assert_eq!`，
  三格分别是 `n=5`、`n=5 3`（单槽装不下 ⇒ 两边都发「没有对应的 receive 槽位」）、以及两边都不给实参的对照。
  浏览器实测同一条源：填 `n=5 3` 出「3 步 · 入口参数 \`3\` 没有对应的 receive 槽位，已忽略」
  与 `Packet: v=5` / `k=5`，清空文本框回到全 `(unbound)` 的旧形状（**无参数 = 行为不变**）。
  **代价**：切串是文本框独有的那一截，所以**含空格或逗号的值在页面表达不出来**（`n=a b` 切成 `n=a` 与 `b`），
  要那种值请用终端 —— 这一条写进了页面提示、`docs/02` §11.3 ③、`docs/07` §8 与 README 那张限制表。
  撤除打靶两处各红一遍：`entry_args: entry_args.to_vec()` 换成 `Vec::new()` ⇒ api 单测 + 那条同形测试红；
  `serve.rs` 那句 `form_get(pairs, "args")` 换成 `""` ⇒ 只有同形测试红（这正是只有走真 socket 才测得到的那一层）。

- **`rscel check` / `rscel build` 现在真的会发 `RSC-W060`：小 POD 上显式 `force read with` 的建议告警。**
  （`docs/05` P3-6；维护者 2026-10-13 裁定取 (a)「按规格发出」，2026-10-15 落地。）
  改前那一格是**常量有、发出点没有**：`receive(x: i64)` 配 `jump b force read with(x -> n)`，
  `rscel check` 打的是 `check OK: 3 cells, 0 errors`（零诊断），而 `docs/02` §8.3 从第一天就写着
  `⚠ RSC-W060：用了 force 也建议改用 go with`。现在这一行真的出现了（`check` / `build` / `graph` /
  `trace` 四个入口逐字同形，实测同一串）：
  `RSC-W060: 小 POD 类型 \`x: i64\` 用了 \`force read with\`；§8.3：… 建议改用 \`go with\`；…—— 本告警不阻断构建；位置: cell a @ 9:24`
  **告警级、不阻断**：`check` 仍退 **0**（计数行换成 `check: 3 cells, 0 errors, 1 warnings`），
  `build` 照常产出 `.rs` / `.map.json` / `.exe` 并退 0。判据与 `E063` **同一格**（只问 `receive`
  上的**声明类型**）⇒ 非 POD（`Vec<i64>`）、无类型注解、`force go with` 三种形状一条都不发；
  这一半单独钉了测试，因为**告警级不等于无害** —— 误报是往每次 `build` 的输出里塞一行没人能修的建议。
  **代价就是裁定时写明的那一句**：今天带 `force read with` 的既有程序会多一行 stderr。
  实测面（改前二进制出自 HEAD `47b4859` 的独立 worktree，sha1 `afa94290…`；改后 `5901907e…`）：
  15 份输入（入库 10 份 DSL + 本批 5 份 force 形状）的 `check` 输出与退出码 **13/15 逐字相同**，
  差的 2 份正是「小 POD + `force read with`」那两格（＝本条要的效果）；生成物 `.rs` **5/5**、
  `.map.json` **5/5** 逐字节相同（含 `bench/read_share.rscel` 那格真 Arc 转发），同 5 份的 `build`
  退出码逐臂相同（`0 / 2 / 2 / 0 / 0`）⇒ **只多一行 stderr，生成器一个字没动**。
  回归：`rscel-check/tests/ownership_test.rs` +2（正向一格 + 三格静默边界）、
  `rscel-cli/tests/cli_smoke.rs` +2（`check` 与 `build` 两入口的文本、计数行与不阻断），
  并把 `RSC-W060` 加进「终端打出的那一串必须能在 §15.2 原样搜到」那张表
  （`terminal_diagnostic_codes_are_padded_and_searchable` 的 `cases` 8 → 9，**测试条数不变** ——
  一条零发出的码过去进不了这张表）。

- **`rscel check` / `rscel build` 现在会报 `RSC-W003`：入口 Cell 的 `receive` 键承载不了命令行实参。**
  两类形状从前是**契约期零诊断、只有跑起来才看得见**的静默降级（`docs/05` P1-5，2026-10-11 实测登记）：
  ① 键的显式注解类型不在 argv 白名单里（`Vec<i64>`、自定义 struct…），生成物那一位置成
  `Default::default()`，用户传的实参整条丢掉；② `Vec<String>` 与别的键混用 —— 它拿的是整个
  argv 且**不消费自己的位置**，排在它后面的键与它读同一批实参（`receive(rest: Vec<String>, n: i64)`
  配 `a b c d` 时 `n` 解析的是 `"b"`，失败后静默变 `0`）。
  现在两种形状各发一条 W003，**告警级、不阻断**（`check` 仍退 0，与 P1-3 把 `jump and` 多余实参
  落成 W004 同口径 —— 升成错误会拦住今天能编译、能跑的程序）。白名单从 `codegen.rs` 下沉到
  `crates/rscel-parser/src/argv.rs`，check 与 gen 共用同一个判据（这条缺陷的根因正是它当时只活在
  gen 里，而硬约束是「check 只依赖 parser」）。
  **生成物一个字都没变**：改前 HEAD 二进制与改后二进制对 17 份 DSL（入库 10 份 + 本批 7 份 argv
  形状）产出的 `.rs` 与 `.map.json` 逐字节相同，10 份入库 DSL 的 `check` 输出与退出码也逐字相同；
  运行期那一半（承载不了仍落 `Default`、解析失败仍静默 `0`）**当时没改**，与「无注解的键不判」一起
  另立 `docs/05` **P1-13** 等维护者裁定。
  **这一句到 2026-10-15 只算一半成立**：裁定取 (c) 之后「`parse()` 失败静默变 `0`」那一格已经改成
  点名键与实参 + 退出码 2（见上面「Changed」那一条，同一份样例 `./t.exe a b c d` 现在退 2）；
  而**承载不了的键仍落 `Default`、数值键缺参仍落 `0`** —— 候选 (b)「取不到就启动即报错」没被选。
  语义表与边界见 `docs/02` §11.3，码表见 §15.2。

### Docs
- **`--dyn-packets` 这个"后端"从来没有落地，四处文档措辞已改成实情（`docs/05` 2026-10-13 裁定表最后一格，取 (b)「只改注释、不动代码」；commit `217b50a`）。**
  改前 `rscel-runtime/src/lib.rs`、`rscel-runtime/src/packet.rs`、`rscel-gen/src/runtime.rs` 三处注释都写着
  「仅供 `--dyn-packets` 后端（默认关闭）」，而该 flag 在 CLI 里**零命中**、也没有任何 crate 依赖 `rscel-runtime`
  （唯一使用方是它自己的 `tests/`）⇒ 它的真实身份是**运行时测试用的参考实现**。面向用户的
  `docs/07` §7 那张性能表与 `docs/03` §2 的生成物不变量里同一句话各还有一份，一并改掉（前者原来会让人去敲一个
  不存在的 flag）。`docs/00` / `docs/01` 是**决策记录原文**（当年确实选了"保留为可选后端"），措辞保留不动。
  那条类型擦除路线实测比类型化慢 **69–89 倍**，已由冻结决策 **S2** 否决 —— 本条只是将文档与代码对齐，
  **没有**新增后端。零代码改动 ⇒ 生成物与 `check` 输出一个字节都没变。

- **`docs/07` 里「`force go with` / `force read with` … 会留下警告」那一句改成实情**（§4 末尾）。
  原文把两支混成一谈，而全仓库只有一支配过码（小 POD 上的 `force read with` ⇒ W060）；
  `force go with` 一条都不发 —— 它是「你确认要覆盖启发式」的显式写法，本身不是风险。
  同批把 `docs/02` §8.3 补了一句边界：W060 是建议不是禁令，接收端对该键标注的就是 `Arc<i64>`
  时留着 force 仍在规范内；§15.2 那一行的「当前不打印」注记撤掉，换成发出点与判据。

- **语法手册补齐「多个 Cell 汇入同一个 Cell（fan-in）」与两条已有简写**（`docs/07` §1、§4）。
  回答"一/二 各传 A、B、C、D 进三，`receive` 怎么写"时发现：规则本身早就成立，手册却没写，
  而两条能少写一半键名的糖已经可用也一直没进文档。现在写明：`receive` 是**节点级一份**、
  键名**不带来源前缀**、每条入边各自补齐全部键（少一个 → `RSC-E042` 报在那条 `jump` 上）、
  每个键只有一份类型（跨边类型冲突目前不在契约期拦 ⇒ 汇聚节点请逐键标注）；
  简写 ① `go with(A, B, C, D)` 裸标识符按名字认领（等价 `A -> A, …`，`exit go with(s)` 同理）、
  ② `receive(A, B, C, D)` 可省类型注解。**同时写明一条不存在的糖**：`jump 三;` 整段省略
  `go with` 不做同名匹配，会按"实参键集 = []"逐键报 `RSC-E042`。
  以上均为实测口径（`check` + `build` + 产物运行），并由 6 条新用例钉住
  （`rscel-check/tests/fan_in_test.rs`、`rscel-gen/tests/fan_in_test.rs`）。**生成物零改动。**

### Changed
- **`rscel edit` 的 `/api/build` 响应字段 `exit` 现在含运行期结果：产物跑成非 0 时它不再是 0（`docs/05` P1-14，2026-10-16 落地）。**
  口径是**批次自裁定**取 (a)「`exit` = 这次点 build 的最终结果」，而不是 (b) 新增 `runExit` 字段：
  §16.1 立的判据本来就是"build 的价值在于能**跑出结果**"，一个把运行失败报成成功的 `exit` 与它相冲突；
  而选 (b) 要在前端两处判据各改各的、还要新加一个对外字段。(a) 的代价由 `docs/02` §15.10 那一行明写：
  `1/2/3` 这三个数现在编译侧与产物侧都能给，单看 `exit` 分不清哪一步，分开的是 `stderr` 里有没有
  `产物退出码 …` / `RSC: 运行产物 … 失败` 那两行。
  **改前那一格是单个请求也成立的静默成功**（不是并发串台，那是已裁过的 P2-⑩）：
  `crates/rscel-cli/src/api.rs::build_json` 里 `exit` 只取 `build_at_stem` 的返回（写盘失败 3 / rustc 的码），
  而运行产物那一步的两档失败**只往 `stderr` 追加文本、不回写 `exit`** —— 实测响应逐字
  `"exit": 0`、`"stdout": ""`、`stderr` 末尾一行 `产物退出码 Some(101)`，而 `exePath` 指向一个**真存在**的产物；
  前端 `pill.textContent = r.exit === 0 ? "构建+运行 OK" : …` 只读这一个字段，于是用户看到的是一枚**绿**的
  "构建+运行 OK" 配一个空输出页签。
  **逐档映射**：编译阶段失败 ⇒ 逐字保留 `compile_exit`（1/2/3）**且产物一次都不运行**；产物退出码非 0 ⇒
  透传产物自己的码（101 = 生成物里的 `panic!`，2 = 入口实参解析失败）；系统拒绝启动产物 / 读不到退出码 ⇒
  **3**（对外表里既有的"IO 错误"那一档，**不新增码值**）。前端一个字没改。
  回归：`api::tests` 五条映射（含反向闸门"编译失败时 spawn 一次都不许被调用"）+
  `editor_test::a_product_that_panics_at_runtime_is_not_reported_as_a_successful_build` 真起 rustc 真跑产物，
  断言按条目要求**不只看 `exit`**：`stdout` 为空、`stderr` 含 `产物退出码 Some(101)`、产物文件真存在、
  页面判据仍是 `r.exit === 0` 那一处。
- **第三种「多目标 `jump`」写法也从"静默丢弃"改成契约期报错：`RSC-E052`（`docs/05` P1-16，2026-10-16 落地）。**
  上面那条 `RSC-E049` / `RSC-E051` 登记时留下的同根一格 —— `jump recurse a, b return(v -> r) group g;`
  —— 今天补齐。判据是**批次自裁定**、不是新的维护者裁定：依据就是维护者 2026-10-13 给同族 plain 与
  `and … over …` 裁的那一句「语义不存在 ⇒ 契约期拒绝，而不是让 gen 猜一种」，而 §6.3 从未定义
  "同一个 `return` 别名被两个目标各写一次"谁赢。recurse 派生的是**一个**子实例、`return(<键> -> <别名>)`
  写进父侧那**一个**别名，所以两个目标在这一格语义下不存在；gen 与 plain 那一格同一个根
  （`codegen.rs` 取 `targets.first()`）。
  **改前 / 改后两臂同机同窗实测**（夹具 `m3_recurse.rscel`，改前臂 = HEAD 的 worktree 二进制）：
  改前 `check OK: 3 cells, 0 errors` 退 **0** ⇒ `build --debug` 退 **0**（`.rs` **340** 行 +
  `.map.json` + `.exe` 三件都落）⇒ 程序打出 **`r= 1`**，`--debug` 埋点里只有 `cell a`（**2** 行）与
  `cell main`（**3** 行），**`cell b` 一次都没跑**（`struct RetB` 与 `fn cell_b()` 发射了却没有调用点）。
  改后 `RSC-E052: `jump recurse` 只能有一个目标，实际给了 2 个 `a` / `b`；…` +
  `check: 3 cells, 1 errors, 0 warnings` 退 **1**，`build` 停在 check 之后（退 **1**、三件产物一个都不落）。
  改法两种，都写进诊断：① 要两个子结果 ⇒ 拆成两条单目标 recurse、各带自己的别名与 group；
  ② 要一次派生一批、按槽位取回 ⇒ `jump and a, b … group g;` + `jump sync g;`（§6.4 的合法形状，
  实测 `x1= 17  x2= 27`）。§3.5.2 块语句里嵌套那条同判（C1 的全部 jump 规则自 2026-10-15 起共走
  `collect_block_jumps`）。
  **为什么是新码而不是复用 E049**：E049 的消息印着「plain `jump` 只能有一个目标」，把 "plain" 写在
  recurse 的诊断上是假话；且 E049 已按 plain 义写进 `docs/02` §15.2 / README / `docs/07` 发出去了，
  复用等于悄悄扩一张已发布的码表。`52` 在 parser 与 check 两张码表里都空闲（`50` 属 parser 的
  `code::E050`），登记后码串总数 **40 → 41**。
  **合法面一寸没缩**：单目标 recurse（含块语句里那一格）照旧零诊断，`jump and a, b` 不带 `over`、
  `jump and <单目标> … over …`、`jump loop a, b`（归 E011）三种形状一条都没被波及。
  **生成物零改动**（改动只在 `rscel-check` 的一条判据，`gen` / `parser` / `runtime` 源码一字未动）：
  10 份入库 DSL 的 `check` / `graph` / `trace` / 生成物 `.rs` / `.map.json` / `build` 文本**六路各 10/10
  逐字节相同**、退出码相同（`build` 文本唯一那处差是打靶脚本自己那条输出路径，按路径归一后 **0** 差）。
  回归：`contracts_err_test` +6（基本那一格、"一条 jump 只收一次"、"块语句里那一格也要收、且块里声明的别名
  不许被误判成没声明"、"单目标 recurse 不许误伤"、"与 E042 共存"、"消息点齐目标 + detail 给出两种改法"），
  `contracts_ok_test` 那条钉"当前不收费"的桩按登记时写下的话**翻成正向断言**
  （名字与历史注释都保留，不删），`code_registry_test` 总数 40 → 41，`cli_smoke` 的三格互不吞并 +
  补零可检索表 9 → 10 格。撤除打靶（2026-10-16 实测）：把那根调用注释掉 ⇒ **8 红**
  （`contracts_err_test` 5 条：只收一次 / 块里那一格 / 与 E042 共存 / 消息与 detail / 基本那条；
  `contracts_ok_test` 那条翻正的桩；`cli_smoke` 两格 —— 三格互不吞并那条 + 补零可检索表报
  「`p116_e052.rscel` 一份诊断都没发」），**逐字还原后全绿**；两条按设计在两臂都绿：
  `e052_does_not_fire_for_a_single_recurse_target`（断的是"不该有诊断"，摘掉判据照样绿，
  所以它必须和正向那几条配对写）与 `code_registry_test` 那 4 条（只引用常量、不引用发出点）。规范同步见 `docs/02` §6.1 / §6.3 / §6.6 /
  §7.4 第 3 条 / §15.2，手册见 `docs/07` §3.1 / §3.3 / §9。
- **参数错误现在退 `3`，不再与 rustc 编译错误共用 `2`**（`docs/05` P2-⑱(d)，commit `f08bbcd`）。
  规格一直写的是「3 参数/IO 错误」，`rscel --help` 的双语行与 `docs/07` §8 也是 3 —— 只有实现
  （`cli.rs::run` 的 `Err` 臂）和 README 那张表的一行站在 2 那边。实测三格改前一律 **2**、改后一律
  **3**，而 stderr 文本逐字未变：`rscel trace f --max-items abc`（`RSC: --max-items 需要非负整数，
  收到 "abc"`）、`rscel frobnicate`（未知子命令）、`rscel build f`（缺 `-o`）。
  **对用户的影响**：脚本里凡是把"退 2"当"命令行敲错了"用的要改读 3；当"编译失败"用的不受影响，
  因为 2 那一档从今天起只剩 rustc 编译错误一件事。回归 `cli_smoke::every_argument_error_exits_3`
  一次断八格参数错，防止以后某一格偷偷落回 2。
- **`rscel trace --arg` 的落位改成「具名优先」，链路不再跟着实参手串的书写顺序翻转**
  （`docs/05` P2-⑱(b)，commit `f08bbcd`）。改前那根位置游标从 0 号槽硬数、撞上具名已填的槽就
  **静默**盖掉（而且不发说明）：单槽入口 `receive(n: i64)` 配 `--arg n=5 --arg 3` 拿到 `packet: v=3`，
  而 `--arg 3 --arg n=5` 拿到 `v=5` ⇒ 同一批实参换个顺序就是两条不同链路；两槽入口
  `receive(n: i64, m: i64)` 配 `--arg n=5 --arg 3` 更糟——3 被塞进 **n**、`m` 全程 `(unbound)`，
  靠 `m` 那一支分支的 Cell 根本不进。现在具名值占它点名的槽、位置值只填**还没被占掉**的槽，
  两种顺序的读数逐字节相同；装不下的位置值进末尾「说明」点名。同一个键重复具名 ⇒ 后给的赢
  （CLI flag 的通行约定）。`--arg` 与 `--max-items` 其余口径不变（只切第一个 `=`、`0` 夹到 `1`、
  落位失败不阻断仍退 0）。当时**还缺一截**：编辑器 `/api/trace` 没有入口实参通道，同一份源码在
  页面上永远按全 `(unbound)` 模拟（`docs/05` P2-⑱(c) → P2-⑲）—— 那一截已在同月的 P2-⑲ 补上，
  见上面 `### Added` 那条。
- **`rscel check` / `build` / `graph` / `trace` 现在看得见 §3.5.2 块语句里那条 `jump`（`docs/05` P1-15，commit `4ff5f3f`）。**
  改前 C1 的契约校验与 C6 的可达性都只遍历 Cell body 的**顶层**语句，而生成器 `emit_stmt` 是**递归**发射
  块内语句的 —— 一边看得见、一边看不见，于是同一类错误在块里换了一个位置就整条放行，且反向还会**误伤**：
  ① `if x > 0 { jump ghost go with(x -> y); }`（目标不存在）实测 `check OK: 2 cells, 0 errors` 退 0，
  一路走到 rustc 才红 `RSC-E900: error[E0425]: cannot find function cell_ghost`、`build` 退 2；
  同一个形状写在顶层就是 RSC-E042。现在契约期就发 **RSC-E042**，位置点名**块里那条 jump** 自己
  （实测 `cell w @ 9:12`，`jump` 那一列，不是 Cell 头），再嵌一层（块里的块）同样报。
  ② 反过来，只被块里那条 jump 指着的 Cell 收到的是**假告警** `RSC-W001: Cell side 不可达；…未被任何
  jump 目标引用`，而引用就写在同一个 Cell 的块里 —— 用户照着它删掉的是一个真在被调用的 Cell。
  现在入边统计与可达闭包都走同一把递归 walker，这一格不再发，可达集里也真的有它。
  走进块里的判据是**全部** jump 规则（目标存在性、键集/元数、`jump loop` 的 E011/E041、E040、
  出口式段落 E046、recurse 的 E044/E036/E047、`read with` 的 E037、over 槽位 E045/W002、E039，
  以及此前已进来的 E048/E049/E051），理由与那三条同一句：同一条发射路径。
  **同批必须一起落地的一处**：E036 的别名声明扫描也走进块语句 —— 别名与它服务的 `jump recurse`
  同在一个块里是合法写法，只做扩面会新造一个"别名没声明"的假错误（本批就是这么红的，已钉成测试）。
  零位移证据：10 份入库 DSL 的 `check` 输出、生成物 `.rs`（同 `-o` 名）、`graph`、`trace` 四路在
  改前（HEAD `217b50a` 的 worktree）/改后两个二进制下**逐字节相同、退出码相同**。
  仍开着的同根缺口：`jump sync` 与 group 创建者的那几处扫描（`docs/05` **P1-18**）。
  回归 +9 条（`contracts_err_test` 5 / `contracts_ok_test` 2 / `reach_test` 2）。

- **`rscel edit`：带文件启动时 `/api/save` 的写根改成「该文件自己的父目录」，并新增 `rscel edit --workdir <目录>`**
  （`docs/05` P1-9；维护者 2026-10-13 裁定 (a)+(b) 一起做，2026-10-15 落地）。
  改前实测那一格：`edit <doc>/named.rscel` 起的服务收到 `file=brand_new.rscel` 写到**进程 cwd**
  （登记时落在仓库根），而用户点「另存一个 `.rscel`」时期望的是文档旁边。现在同一格落在文档旁边；
  **不带文件启动时仍用进程 cwd**（裁定 (a) 的后半句，两臂实测逐字相同）。
  显式 `--workdir` **覆盖**默认，且必须指向已存在的目录 ⇒ **启动即退 3、不占端口**；
  改前那一格是 `RSC: edit 不认这个 flag: --workdir` 退 2（这个 flag 过去根本没有出口，
  而 `EditOptions.workdir` 字段一直存在、只有测试在用）。判据排在起服务**之前**，是因为排在之后
  会带着一个不可用的写根把服务起起来，此后每一次保存都回 400「规范化路径 … 失败」，
  用户看不出真正错的是启动命令。
  **白名单的拒绝面一字未动**：`..`、已存在的子目录、错后缀三格改前改后都是 400 且理由串逐字相同；
  启动时那个文件本身仍允许写（空文件名与绝对路径两格实测 200）。生成器不在改动面上，仍按规矩做两臂 cmp：
  10 份入库 DSL 的 `.rs` 与 `.map.json` **20/20 逐字节相同**、退出码逐臂 `0/0`
  （改前二进制 sha1 `56b360d6…`、改后 `1de9f5b7…`，同一把台子 `target/scratch/batch-p19/`）。
  回归 7 条：`api::tests::{default_workdir_follows_the_document_parent, a_document_without_a_workdir_saves_next_to_itself}`、
  `cli::tests::edit_workdir_flag_overrides_the_default_and_defaults_to_none`、
  `serve::tests::{workdir_guard_rejects_missing_directories_but_lets_a_real_one_through, run_edit_refuses_an_unusable_workdir_with_exit_code_3_and_never_binds}`、
  `editor_test::{a_session_started_with_a_document_saves_next_to_that_document, an_explicit_workdir_overrides_the_document_parent}`。
  撤除打靶做了四次单因素，其中两次的读数值得写下来：把 `Session::new` 那一行换回 `current_dir()` ⇒
  端到端两条红在「写根 = 文档父目录」，而**只判路径形状的那条照样绿**（所以接线那一格必须单独钉）；
  摘掉启动检查 ⇒ 那条**不会失败而是会永久 block**（`server.block()`），所以它自带 5 s 预算、红在「没回来」，
  不把整条门禁挂死。
  同批顺手给 `editor_test` 三条既有用例的清理动作加了一道闸（`remove_under_temp`）：它们原本删的是
  `server.session().workdir` 而不是自己注入的那个值，本批做写根撤除打靶时那个字段变成**进程 cwd**，
  于是 `remove_dir_all` 当场删掉整棵 `crates/rscel-cli/`（18 个文件，靠 git index 恢复，未丢一行）。
- **`rscel edit`：`Expect` 头里含本服务没实现的期望 ⇒ 回 417 Expectation Failed，而且请求体一个字节都不读（`docs/05` P3-7，维护者 2026-10-13 裁定取 (a)，2026-10-15 落地）。**
  改前那一格是**服务端假装没看见那个头**（RFC 9110 §10.1.1 要的是 417）：`POST /api/check` +
  `Expect: 999-never` + 一份合法小源 = **200 / errors: 0**，`GET /` + 未知令牌 = **200**，
  `GET /api/check` + 未知令牌 = **405**。最难看的是掺一个未知令牌的那格 ——
  `Expect: 100-continue, 999-never` 因为整串不等于 `100-continue` 而**不发 interim**，
  客户端于是白等自己的 expect-100 超时：实测 **1.0073 s** 才拿到那个 200。
  现在这些形状一律 **417 + JSON 点名那一个期望**，判据排在读体动作、`Content-Length` 那三道拒绝
  与来源边界 403 **之前**（期望不成立 = 整个请求作废；两支拒绝都在副作用之前，不写文件、不起 rustc）。
  期望值的拆法照 §10.1.1 与 §7.2：逗号列表、期望名切在第一个 `;` 之前（`;` 后是参数，
  参数值里合法地可以再有 `=`）、多个 `Expect` 头视作逗号拼接、大小写与首尾空白不敏感、
  空段（`Expect:` 空值、尾随逗号）**不产生期望** ⇒ 既不 417 也不 interim。
  **正例一字未变**（P2-③e 不回退）：`Expect: 100-continue` 与 `Expect:  100-Continue ` 仍是
  interim + **200**，`Expect:` 空值仍是 **200**。两臂逐格读数（同一台、同一脚本；改前 = HEAD
  二进制 sha1 `def37e49…`，改后 = 代码 commit `fe03fe5` 的树 `9059800c…`，并在记账那棵树上
  只差注释的两个二进制上各复跑一遍 `12e72a53…` / `8e98b0a4…`，十格状态码逐字一致）
  在 `docs/02` §15.10 的 `Expect` 行。
  回归：`rscel-cli/tests/editor_test.rs` **+4**（417 且不等 body / GET 同样判 / 掺未知令牌不许先说
  「请发」/ 三种写法的 `100-continue` 仍收到 interim）+ `rscel-cli` 单测 **+1**（期望名解析的语法逐格）。
  三条 417 用例各自做过撤除打靶：摘掉那一支判定 ⇒ 红在「3 s 内没等到任何响应」（服务端卡在 `read_exact`
  等那个永远不来的 body）与 `left: 200`；把切分从 `;` 改成 `=` ⇒ 单测与正例那条同时红。
  **生成器一个字没动**（改的是 `rscel-cli` 的传输层），浏览器 `fetch` 不发 `Expect` ⇒ 编辑器主路径无感。

- **入口 Cell 的数值 `receive` 键拿到实参却转不成该类型 ⇒ 生成物点名键与实参并退出码 2（`docs/05` P1-13，维护者 2026-10-13 裁定取 (c)，2026-10-15 落地）。**
  改前那一格是**跑起来才看得见的静默降级**：`receive(n: i64)` 传 `abc` 得到 `n= 0` 且退出码 **0**，
  与"用户真的传了 0"逐字同形；`receive(t: u8)` 传 `300` 同样得到 `t= 0`（超出目标类型范围也是
  `parse()` 失败，只是从前 `.parse().ok()` 把两种 `Err` 一起吞了）。登记时那句「`missing` 与 `0`
  同形」写的就是这件事。**契约期判不了它** —— 值在运行期才知道，W003 只能管类型形状。
  现在生成物的那一位是 `.map(|s| s.parse().unwrap_or_else(|__rsc_err| { eprintln!(… ); std::process::exit(2) }))`：
  stderr 打 `rscel: 入口 Cell 的 receive 键 \`n\` 的实参 \`abc\` 解析成数值失败：invalid digit found in string`
  （std 那句原文一起带出，本处不另写第二份范围判据），**Cell 体一次都不跑**、stdout 0 字节、退出码 **2**。
  前缀用 `rscel:` 而不是 `[rsc] `：后者是 §15.3 的埋点词汇表，而 `cli_smoke` / `build_cache_test` 钉的是
  「Release 档产物一行 `[rsc]` 都不该有」，入参校验在 Debug 与 Release 下都会发，共用前缀会把那条
  不变式变成假信号。**2 与 `docs/02` §4.1 那张表无关**（那张是编译器 `rscel` 的码，这是用户程序的码）。
  **裁定没选 (b) ⇒ 三格照旧静默**，并由测试钉住不许顺手扩大：数值键**缺参**仍落 `0` 退 `0`、
  `bool` 拿到垃圾仍是 `false`、argv 承载不了的键（`Vec<i64>`、自定义 struct…）仍丢实参落 `Default::default()`。
  **这是既有程序的退出行为变化**：传了非数字实参的数值入口键，从"跑"变成"退非 0"；§11.3 那句
  「`Vec<String>` 与别的键混用」的样例也第一次受到影响（`./t.exe a b c d` 里 `n` 读到 `"b"` ⇒ 现在退 2）。
  回归：`rscel-gen/tests/gen_smoke.rs` 三条端到端（真 rustc `-D warnings` 编生成物再真跑 exe，
  含"同一条生成物传 `200` 仍退 0"那一格，证明不是把数值支整个禁掉）+ `entry_argv_test` 一条消息一致性；
  `argv_main_call_golden` 逐字重写，其价值变成"15 位白名单里**只有 Number 那 12 位换形**，
  其余四位仍是 2026-10-13 那份原文"。生成物旁证（HEAD worktree 建改前二进制）：10 份入库 DSL 的
  `.rs` **7/10 逐字节相同**，差的 3 份（恰是 entry 确有数值键的那三份）**每份只差 `fn main` 一行**，
  `.map.json` 10/10 相同；5 个性能场景的 entry 都是 `receive();` ⇒ **门禁台的分子分母一个字节都没变**，
  本批因此没有任何性能读数。语义表与逐字边界见 `docs/02` §11.3、`docs/07` 的 `entry` 段。
- **check 层诊断的码串在终端上统一补零到三位（`docs/05` P1-11，维护者 2026-10-13 裁定取 (a)，2026-10-15 落地）。**
  `rscel check` / `build` / `graph` / `trace` 打出来的契约层诊断过去少一位零 ——
  实测改前：`RSC-E36`（`jump recurse` 的 `return` 别名不是 `Option<T>`）/ `RSC-E37`（`read with`
  的接收端不是 `Arc<T>`）/ `RSC-E10`（出口语句之后还有语句）/ `RSC-W4`（`jump and` 多余实参）/
  `RSC-E48` / `RSC-E49` / `RSC-E51`，而 `docs/02` §15.2 的码表与 README 全按三位登记
  ⇒ **用户从终端复制那一串去搜文档，一条都搜不到**（词法/语法族走 parser 的渲染器，本来就是三位，
  所以一条终端输出里同时出现过两种位数）。现在两族同形：`crates/rscel-cli/src/diag_print.rs`
  的 `{code}` 改成 `{:03}`，`rscel edit` 的页面（一直按 `padStart(3)` 渲染）与终端也一致了。
  **这是用户可见的文本变化**：历史报告与旧日志里的 `RSC-E42` / `RSC-W4` 这类写法对应的就是今天的
  `RSC-E042` / `RSC-W004`，同一个码，不是另一个码。
  **码值层撞号没动**（裁定 (b) 重编号本轮不做）：`RSC-E036` / `RSC-E037` 各有两条规则，
  `docs/02` §15.2 继续注明"不是笔误"，双头集合由 `crates/rscel-check/tests/code_registry_test.rs`
  钉死恰好 `{E036, E037}`。要如实记下补零的一个副作用：改前 check 族的 `RSC-E36` 与 parse 族的
  `RSC-E036` 在字符串层恰好不撞，位数统一之后两支都是 `RSC-E036` ⇒ **撞号第一次变成用户可见**，
  区分手段是消息正文与码表的「层」列。
  **生成物字节未变**（改动只在 `rscel-cli` 的渲染层）：10 份入库 DSL 的 `.rs` 与 `.map.json`
  对改前二进制（commit `bef4748` 的独立 target dir 构建）逐字节 `cmp` 相同。
  回归：`diag_print` 的两条单测（位数形状 + **两族渲染器对同一条诊断必须逐字相同**）、
  `cli_smoke::terminal_diagnostic_codes_are_padded_and_searchable`（八份夹具真起 `rscel check`，
  既钉恰好三位、又钉"终端串必须作为 §15.2 某一行的键出现"）、`build_sinks_check_warnings`
  补了 `RSC-W004` 的位数断言。三条都做过撤除打靶：把 `{code:03}` 退回 `{code}` 后
  2 条单测 + 2 条集成测试当场红。
- **两种「多目标 `jump`」写法从"静默丢弃"改成契约期报错：`RSC-E049` 与 `RSC-E051`（`docs/05` P1-6 + P3）。**
  文法把目标位写成 `<目标列表>`，于是这两种形状写得出来、`check` 又不拦，而它们的实际后果不是
  "另一种语义"，是**丢目标 / 交假数据**（`docs/05` 裁定 2026-10-13 取 (a) 契约期拒绝，2026-10-15 落地）：
  ① `jump a, b go with(…)`（plain 多目标）—— plain 是**转移式**出口，命中即终止本实例，一个实例去不了
  两个地方；实测 `check OK: 3 cells, 0 errors`、`build` 成功、程序只输出 `1`，`cell b` 一次都没执行。
  现在发 **RSC-E049**，点名全部目标，`build` 停在 check 之后（退出码 1），`.rs` / `.map.json` / `.exe`
  三者都不产出。改法：要依次进入 ⇒ 写成一条 jump 链；要同时派生 ⇒ `jump and a, b … group g;` + `jump sync g;`。
  ② `jump and w1, w2 go with(7i64 -> x) over items group g1`（**多目标同时带 `over`**）—— `over` 派生与
  "每目标各一子组"的槽位映射 §7 从未定义。实测三个元素的 `items` **整个没进 spawn**（每目标各 1 个实例，
  rustc 只留一条 `unused_variables` 警告），运行输出 **`x1= 17  x2= 0`**：第二个槽位读的是第一个目标
  结果向量里不存在的那一格 ⇒ 交回该类型的**默认值**，而 `w2` 真算出的 27 没人读。现在发 **RSC-E051**。
  改法：不需要批量 ⇒ 去掉 `over`（那是 §6.4 的合法形状，实测 `x1= 17  x2= 27`）；需要批量 ⇒ 拆成两条
  `jump and <单个目标> … over …`，各带自己的 group。
  两条都覆盖 §3.5.2 块语句里嵌套的那一条 jump（gen 递归发射，走的是同一条路径）。
  **合法面一寸没缩**：`jump and a, b` 不带 `over`（§6.4 的多源形状）与 `jump and <单目标> … over …`
  （§7.1 的批量派生）都照旧通过，端到端 `pair 0 100` 与 `total= 12` 都在跑；`jump loop a, b` 仍归
  `RSC-E011`。同根的 `jump recurse a, b`（实测同样只跑第一个目标）**没被那次裁定覆盖**，批次不擅自扩面，
  当时登记为 `docs/05` **P1-16**；那一格已于 2026-10-16 按同一条依据补齐为 **`RSC-E052`**，见本节**最上面那条**。**生成物零改动**（改动只在 `rscel-check`，`gen`/`parser`/`runtime`
  源码一字未动 ⇒ 生成物按构造逐字节相同；10 份入库 DSL 的 `check` 全部仍是 `check OK` 退 0）。
  规范同步见 `docs/02` §6.1 / §6.4 / §6.6 / §7.1 / §15.2，手册见 `docs/07` §3.1 / §3.4。

### Fixed
- **块里那个 `extern rust` `fn` 的签名现在也是 D2 规则 4 的来源，并按词法作用域**遮蔽**外层同名
  `fn`（`docs/05` P1-27 ② (c)，2026-10-17 落地）。** P1-27 的最后一格：① 补的是块内 `let` 的
  **右值**、② (b) 补的是块内 `let` 的**注解**、② (a) 把**引用位置**穿进 `let` 查找，而规则 4 那一支
  （`cell_fn_returns`）始终只扫 `cell.body` 的顶层 ⇒
  `if n > 0 { extern rust{ fn helper() -> i64 { 7 } } jump w go with(helper() -> x); }` 改前
  `check` 退 **0**、`build` 退 **2** 报「`cell \`w\` 的 receive 键 \`x\`（别名 \`x\`）无法确定类型」、
  `.rs` 是那 2 行 `compile_error!`，而同一个 `extern rust{}` 搬到 Cell 顶层本来就推得出。
  现在这一格退 **0** 并跑出 `w got= 7`。**裁定值 = 遮蔽不是歧义**（批次自裁定，维护者可覆盖、
  不构成执行前置）：依据是 §12.1 规则 4 那句「Cell 内的声明遮蔽顶层同名 item（与 Rust 的词法
  作用域一致）」，块内是同一把尺子的再下一层。**两级查表**化解了 (b) 那批担心的"不是严格加性"：
  位置那一级（可见片段链，最内层在前、同层靠后在前，与 `let` 那支**共用同一条链**）答不出时
  回落到"本 Cell 顶层不看位置"那一级 —— Rust 的 item 在函数体里是**提升**的，写在引用点之后的
  `fn` 照样可见，省掉这一级就会把今天编得过的程序打回"要求注解"。
  改前臂有两份、按**行为**互核（`docs/12` L-12：增量编译下字节不是源码的纯函数）：开工时在干净
  HEAD `2d11c43` 就地现编存档 `92591caa8a87da4c…`（与上一批的判定臂逐字相同），另用
  `scripts/bench/before_arm.sh` 在 HEAD 独立 worktree 里现编 `7f178c52dd5f83c0…`；两个改前臂
  39 格 × 七路 **273 行 0 DIFF** ⇒ 就地臂 = HEAD 行为，两臂读数可归因于本批改动。
  **四格退 2 → 退 0**（样例 `target/scratch/batch-p127d/samples/`）：`s20`（条目原样）、
  `s32`（块内 `fn` 遮蔽 Cell 顶层同名而返回类型不同 —— 改前那条边被顶层的 `String` 签下、
  实参是 `i64` ⇒ 撞 rustc `E0308`）、`s35`（两个**平级**块各自声明同名 `fn` 而返回类型不同 ⇒
  各条边各得自己那一块的类型；`fn` 是 item、块结束就出作用域，所以这一格**不存在** `let` 那支的
  P1-28 形状）、`s37`（外层块的 `fn` 被嵌套块里的调用点看见）；三格的 `.rs` 从 2–3 行
  `compile_error!` 换成 321–336 行真产物，`s32` 两臂都是 322 行真产物（差在类型文本上）。
  **五格闸门读数不变**：`s33`（块内与外层同名同返回类型 ⇒ 采纳且不歧义，验收 ①）、`s34`（带泛型
  参数表的签名认不出 ⇒ 照旧要求注解，验收 ③）、`s36`（Cell 顶层的 `fn` 写在引用点之后 ⇒ 照旧
  可见 = item 提升）、`s38`（块内 `fn` 不漏给块外的调用点）、`s39`（块外那条边仍由顶层的 `String`
  签名代言，断言用 `x.len()` ⇒ 内层那个 `i64` 一漏出来就编不过），其余 30 格七路逐字相同。
  39 格 × 七路两臂 = **273 行判定、15 行 DIFF、0 缺件**，DIFF 全落在那四格上，而 `check` /
  `graph` / `trace` 三路 39 格**全部**逐字相同 ⇒ 这一族从来只缺 gen 这一侧。零位移：10 份入库
  DSL × 六路 `rows=60 diffs=0`、判定臂 10/10 份 `.rs` 真落盘、`ABSENT` **0** 行，而且是
  **结构性**的 —— 语料里 4 个 `fn` 声明各只出现 **1** 次（没有同名 ⇒ 位置那一级与顶层那一级
  不可能给出不同答案）、§3.5.2 块语句 **0** 个（含花括号的行全是 `extern rust {` 与 `fn` 体）。
  撤除打靶**六次**（台子 `scripts/bench/ablation.sh`，六次都 `ANCHOR-COUNT=1`、`cp` 备份 + sha1
  双向核验还原到 `6fa00840b3917c39…`，收尾 `grep -rn ABLATION crates/` **0** 命中；每刀都跑
  `rscel-gen --lib` 与 `cli_smoke` **两侧**）：A1 位置那一级整个不查（= 改前的形状）⇒
  **138 绿 / 8 红**（单测 5 + 端到端 3）；A2 整条链并进同一张表（跨层也算歧义 ⇒ 遮蔽变"不猜"）
  ⇒ **144 / 2**；A3 "本 Cell 顶层不看位置"那一级不查（item 提升那一格丢）⇒ **144 / 2**；
  A4 链倒着扫（外层赢内层、同层靠前赢靠后）⇒ **142 / 4**；A5 内层自己歧义时回落到外层
  （拿被遮蔽的声明当答案）⇒ **144 / 2**；A6 变异**既有**的"泛型签名不解析"守卫（本批没动那一行，
  只为证明验收 ③ 那两条用例不是恒绿）⇒ **144 / 2**。**六刀都在两侧各有至少一条红**
  （`docs/12` L-11 第二种形状的检查法），没有零杀伤的假闸门。回归 **+16**（`rscel-gen` 的 `ty`
  单测 **+10**、`cli_smoke` **+6**），未新增 target（仍 **43** 个）。**没有新码值**，
  `docs/04` 一个字没动（本批没有任何性能比值结论）。
  **一处顺带的口径变化（如实记）**：同一层里两个片段各声明一个同名而返回类型不同的 `fn`
  （Cell 顶层两个 `extern rust{}`），改前记歧义 ⇒ "无法确定类型"，现在位置那一级取**靠后**那个。
  这一格不是猜错也不会静默改语义：生成物里两个 `fn` 会落进同一个函数体 ⇒ rustc 自己就
  **E0428**（两臂都退 **2**，只是说话的人从 rscel 换成 rustc，而 E0428 才是真根因 —— 补注解
  治不了重复定义）。**程序顶层**那一张表仍按歧义处置，`ambiguous_fn_names_are_never_guessed`
  那条用例钉的就是它，本批未动、照旧绿。
- **同名绑定现在按**引用点的位置**裁，不再一律交回顶层那一个 —— 一份 Cell 里的两个引用点可以
  各取一个同名绑定、给两条入边签下不同类型（`docs/05` P1-27 ② (a)，2026-10-17 落地）。**
  P1-27 的 ①（块内 `let` 的**右值**）与 ② (b)（块内 `let` 的**注解**）扩的都是**扫描面**，
  同名冲突则一律保守回落："顶层绑了同名就交回顶层那个答案"、"多个块内绑定写法不同就不采纳"。
  那两条边界不是判据，是缺信息：`resolve_in(cell, text)` 手上没有 `text` 写在**哪一处**，
  于是判不出实参真正取用的是被遮蔽的那一个还是外层那一个。本批把引用位置穿进去，判据换成
  **Rust 自己的词法作用域**（没有新口径）：内层遮蔽外层、同一层里靠后的遮蔽靠前的、
  已闭合的花括号里的绑定对块外不可见；定下来那一条绑定**自己写了注解就用注解**（规则 1），
  没写才递归它的右值（规则 6）—— 所以"注解全局先于右值"那两步合成了一步查找。
  改前实测（改前臂 = 开工时在 HEAD `e896fd5` 的独立 worktree 里现编、`cp` 存档 `45e7afd117630023…`；
  样例 `target/scratch/batch-p127c/samples/`，31 格）：**八格退 2 → 退 0** ——
  `s05`（顶层 `let v = "s".to_string()` + 块内 `let v = 7i64` + 块内 `jump`，改前撞 rustc `E0308`）、
  `s17`（同形状而块内那条**带注解**，改前撞 `E0308`）、`s31`（顶层带注解 + 块内带注解）、
  `s22`（**承重新格**：同一份 Cell 里块内那条边签 `i64`、块外那条签 `String`，改前两条边都被签成
  `String` ⇒ 撞 `E0308`；这一格任何"整份 Cell 找第一个/最后一个"都必错）、
  `s25` / `s26`（同一层里两条同名 `let`，改前取**第一**条 ⇒ 与 Rust 相反、撞 `E0308`）、
  `s28` / `s29`（`extern rust{}` 里那条 `let` 的**右值**：改前只有注解那一支认它，块内与顶层都不认
  ⇒ 报"无法确定类型"；生成器把那一段直接写进 Cell 函数体、**不补花括号**，所以它就是本层的一条
  普通绑定，这处不对称一并抹平）。
  **另有七格两臂都退 2、只是说话的人换了**（诚实记账，不是修好）：`s23`（块外引用块里绑的名字）、
  `s24`（引用点在绑定**之前**）、`s27`（内层那条绑定自己推不出，而外层带注解 ⇒ **不许**拿外层注解
  去救内层绑定）、`s30`（`{ let a = v; let v = 7i64; … }`：`a` 的右值在**它自己那条 `let` 的位置**上
  还看不见 `v`）—— 这四格改前把锅甩给 rustc（`E0425 cannot find value` / `E0308`），改后停在 rscel
  自己那句"无法确定类型 + 请写 `receive(x: <类型>)`"上；`s07` / `s16`（两个平级块各绑同名而类型不同，
  各发一条边）与 `s18` 反过来：改前停在"无法确定类型"，改后每条边各自推得出 ⇒ 第一条边签下槽位类型、
  第二条边撞 rustc `E0308`。**代价写进契约**：两条入边给同一个无注解键推出不同类型时，契约期没有
  "同一个键收到两种类型"这条规则 ⇒ 另立 `docs/05` **P1-28**。`s20`（块里那个 `extern rust` `fn` 的
  **签名**，规则 4）两臂逐字相同 ⇒ 仍是 ② (c) 的账，本批没动。
  **两臂逐字读数**（判定臂 `92591caa8a87da4c…`）：31 格 × 7 路（`check`/`graph`/`trace`/`build` 文本/
  `.rs`/`.map.json`/产物 stdout）**217 行判定、48 行 DIFF、0 缺件** = 上面那 15 格：`build` 与 `.rs`
  各 15 行、`run` 8 行（正好是退 2 → 退 0 那八格）、`.map.json` 10 行（正好是"一臂 `compile_error!`
  空映射、另一臂真产物"那十格；形状没变的五格映射逐字相同）。**`check` / `graph` / `trace` 三路
  31 格全部逐字相同**且全退 **0** ⇒ 这一族从来只缺 gen 这一侧。分布形状按 `docs/12` L-09 自查过：
  没有整路全红、也没有整格七路全红。
  **零位移旁证**：10 份入库 DSL × 六路（`check`/`graph`/`trace`/`build` 文本/`.rs`/`.map.json`）
  **逐字节相同、退出码相同**（`rows=60 diffs=0`、判定臂 10/10 份 `.rs` 真落盘、`ABSENT` **0** 行、
  十份 `build` 全退 **0**），而且是**结构性**的 —— 语料里含 `{` 的行全是 `extern rust {`、
  `println!("…{}…")` 的格式串与注释，**§3.5.2 块语句 0 个**（层序与"块外看不见"两个维度不可能触发）；
  **没有任何一个名字被 `let` 两次**（"同层靠后赢"不可能触发）；`extern rust` 块体里 **0 条 `let`**
  （右值那一支的新扫描面不可能触发）。`parser` / `runtime` / `check` 源码一个字没动
  （改动只在 `rscel-gen` 的 `ty.rs` / `codegen.rs` 与两个测试文件）。
  **撤除打靶五次**（每次只改一处；`cp` 备份 + sha1 **双向**核验，五次还原后 `ty.rs` 都是
  `569ff595afde2afb…`；标记扫回 `grep -rn ABLATION crates/` **0** 命中；台子续用
  `scripts/bench/ablation.sh`，锚点命中数不是**恰好 1** 就拒绝退出，五次都是 `ANCHOR-COUNT=1`）：
  ① **A1** 花括号不隔开作用域（整份 Cell 共用一条链）⇒ `ty` **70 绿 / 2 红** + `cli_smoke` **55 / 2**，
  红的正是"块外看不见块内绑定"那两条（`a_binding_inside_a_closed_block_is_not_visible_outside`、
  `two_references_to_one_name_get_their_own_types`）；② **A2** 查找优先级整个反过来（= 改前那把尺子）
  ⇒ `ty` **63 / 9** + `cli_smoke` **54 / 3**；③ **A3** 链改成 `push`（同层靠前优先）⇒ `ty` **62 / 10** +
  `cli_smoke` **54 / 3** —— **这一刀不是纯单因素**，`push` 同时把内层片段排到了外层之后、
  也让右值递归那句截链的方向反过来，所以它比 A2 多杀一条（`a_rhs_is_resolved_where_its_own_let_sits`），
  照 `docs/12` L-11 的口径明写在这里；④ **A4** 右值递归不截链 ⇒ `ty` **71 / 1**，而 `cli_smoke`
  第一次跑是 **57 / 0**（**零杀伤 = 假闸门**，L-11 那个形状）⇒ 当场补了用户路径那一条
  （`a_rhs_does_not_borrow_a_binding_declared_after_its_own_let`，样例 `s30`），重打 **57 绿 / 1 红**
  且红的就是它；⑤ **A5** `visible_text` 不认 `extern rust{}` ⇒ `ty` **69 / 3** + `cli_smoke` **55 / 2**，
  红点里有一条是 (b) 那批的 `an_annotated_let_in_a_block_scoped_extern_rust_is_a_type_source`
  ⇒ 那一支同时服务两批，不是本批新加的孤立分支。
  **回归 +15**（737 → **752**，43 个 target 不增不减）：`rscel-gen` 的 `ty` 单测 **+10**
  （两个引用点各得一个类型 / 块外看不见块内 / 绑定在引用点之后 / 同层靠后赢 ×2（顶层与块内）/
  两层嵌套取最内 / 右值站在自己那条 `let` 的位置 / 块内与顶层 `extern rust{}` 的右值各一条 /
  内层推不出时不许拿外层注解救），`cli_smoke` **+5**（真 `rscel build`：`s22` 跑出 `outer= s` +
  `u len= 1`、`s23` 停在"要求注解"且**不含** `E0425`、`s25` 跑出 `v= s` + `w len= 1`、
  `s28` 跑出 `w got= 7`、`s30` 停在"要求注解"）。**翻面 6 + 3 条**（都是上一批明写"要一起翻"的）：
  `ty` 里 `a_top_level_binding_still_wins_over_a_block_one_for_now` →
  `a_block_binding_wins_at_a_reference_inside_that_block`、
  `a_top_level_annotation_still_wins_over_a_block_one` →
  `a_block_annotation_wins_over_a_top_level_one_inside_that_block`、
  `a_top_level_unannotated_binding_still_wins_over_a_block_annotation` →
  `a_block_annotation_wins_over_a_top_level_unannotated_binding`、
  `an_unresolvable_top_level_binding_is_not_rescued_by_a_block_annotation` →
  `a_block_annotation_rescues_an_unresolvable_top_level_binding`、
  `two_differently_written_block_bindings_are_never_guessed` →
  `two_block_bindings_each_answer_at_their_own_reference_point`、
  `two_blocks_annotating_a_name_differently_are_never_guessed` →
  `two_block_annotations_each_answer_at_their_own_reference_point`；`cli_smoke` 里
  `two_differently_written_block_bindings_demand_an_annotation` /
  `two_blocks_annotating_a_name_differently_demand_an_annotation` /
  `a_top_level_binding_is_not_overridden_by_a_block_annotation` 三条各按新读数重写
  （前两条退出码仍是 **2**、断言从"无法确定类型"换成 `mismatched types`；第三条从退 **2** 翻成退 **0**）。
  改名而不留旧名：一个断言反过来的测试若还叫 `…still_wins_over_a_block_one_for_now` 就是假话。
  **实现**（`crates/rscel-gen/src/ty.rs`）：新增 `Scope`（可见片段链，按**查找优先级**排列 ——
  最内层在前、同层靠后在前；不用字节偏移是因为 `Span` 跨行时 `len` 是近似值，而块与语句在 AST 里
  本来就有序）、`walk_scoped` / `walk_stmts` / `walk_block` / `visible_text`（一次遍历，`jump` 与
  `exit` 两类引用点共用）、`LetBinding` / `visible_let` / `last_let_in`（一次查找同时给出注解与右值）、
  `cell_exit_args`（**公开**，codegen 的两个消费方与 `exit_key_type` 共用同一把尺子）；
  删掉 `find_let_annotation` / `find_let_rhs` / `binds_at_top_level` / `collect_block_let_annotations` /
  `collect_block_let_rhss` / `let_annotations_in` / `let_rhss_in` / `is_decl_boundary` 八个函数
  （`let_rhss_in` 的行扫描口径原样搬进 `last_let_in`，只把"取第一次"改成"取最后一次"）。
  `resolve_in` 的公开签名多一支 `&Scope`；调用点条目里写的是**四处**，实际是**五处** ——
  条目漏了 `codegen::collect_outputs`（它也调 `resolve_in` 定 `Ret_x` 的字段类型），
  两处 `exit` 消费方现在都走 `cell_exit_args`，所以那句 `.expect("collect_type_errors 应已拦截…")`
  不再是赌运气。`cell_exit_args` **只扫顶层**：块里那条 `exit` 的键集是 P1-24 的账，
  一轮只动一个因素。
  **门禁四项**：全量 **752 通过 / 0 失败 / 0 ignored**（43 个 target，日志 `^(error|warning)` 零行）；
  clippy `--workspace --all-targets -- -D warnings` 退出码 **0**、告警 **0** 条；占位扫描
  （`todo!` / `unimplemented!` / `#[ignore]` / 故意为空 / 留待批次）**0** 命中；端到端 release
  现编现跑：`factorial_loop` = **120**、`jump_and_worker` = **`total= 12`**（构建与运行退出码全 0）。
  本批**没有任何**性能比值结论（`docs/04` 一个字没动）：读数全是退出码、诊断文本、生成物字节与
  stdout 值 ⇒ 不需要停 cron、也没有改任何本机状态（改前臂那个 worktree 由
  `scripts/bench/before_arm.sh` 建、收尾由同一脚本 `--cleanup` 拆并核验）。
  **没有新码值**（`code_registry_test` 在门禁第 1 项里通过），判据也没有放宽：D2 那六档来源
  一字未改，改的只是"哪一条 `let` 算数"由位置裁，而位置判据就是 P1-20 那句
  「块语句就是绑定作用域」+ Rust 词法作用域，全程不需要拍板。
  对外文档面同步四处：`docs/02` §6.5 新起一段「同名绑定按引用位置裁」（并把 ①/(b) 那两段里
  已被替掉的保守边界就地标注"保留原文只为记账"）、§12.1 表第 1 行与第 6 行各补一句；
  `docs/07` §1 的 D2 顺序那段改成位置裁决；README 特性表 D2 那一行同口径（含 P1-28 那条代价）。
- **写在 §3.5.2 块语句里的那条**带注解** `let`，其注解现在也进 D2 规则 1 —— 右值本身推不出时
  不必再把那条 `let` 搬到顶层（`docs/05` P1-27 ② (b)，2026-10-16 落地）。**
  上一批（P1-27 ①）送进块语句的是**右值绑定**（规则 6），这一条补的是**注解**（规则 1）。两者
  同性质 —— 都是用户已经写下的权威事实，而块语句是逐字发射进生成物的（`emit_rust_block`），
  所以块里那条 `let` 与那条 `jump` 真会进同一个函数体。改前实测（改前臂 = 开工时在 HEAD
  `4907e8b` 的独立 worktree 里现编、`cp` 存档 `291ce6595a…`；样例
  `target/scratch/batch-p127b/samples/`）：
  `if n > 0 { let v: Vec<i64> = (1..=3i64).collect(); jump w go with(v -> x); }` + `cell w; receive(x);`
  ⇒ `check OK: 2 cells, 0 errors` 退 **0**、`build` 才退 **2** 报 `cell \`w\` 的 receive 键 \`x\`
  （别名 \`x\`）无法确定类型` —— **合法程序被假错误拦住**，而这一格连"换个右值写法"都救不回来：
  `collect()` 不是规则 5 认识的构造器，注解是**唯一**的类型来源，却被扫描面挡住。同一条 `let`
  搬到顶层两臂都是退 **0** + 跑出 `len= 3`（`s10`）⇒ 差的从来只是扫描面，不是语义。
  现在块里那一格同样退 **0** 并跑出 `len= 3`；一起跟上的还有嵌套两层块（`s12`）、`match` 分支体
  （`s13`）、`let mut` 形式（`s14` ⇒ `len= 1`）、两个平级块注解**逐字相同**（`s15`）、块内注解
  参与两跳接力（`s19` ⇒ `a len= 3`）、以及 D6 允许的**块内** `extern rust{}` 里那条带注解 `let`
  （`s21`）；`.rs` 从 2 行那份 `compile_error!` 换成 321–328 行真产物。
  **两条边界与右值那一支逐字同源，「绝不猜」这条红线一处没松**：① 两个平级块给同一个名字写
  **不同**的注解 ⇒ 一律不采纳，照旧要求注解（`s16`：两臂都退 **2**、`.rs` 都还是那 2 行）；
  ② 顶层绑了同一个名字（**带不带注解都算**）⇒ 交回顶层那个答案，块内注解不去顶替一个可能被
  遮蔽的绑定 —— `s17`（顶层 `let v = "s".to_string()` + 块内 `let v: Vec<i64> = …`）两臂都退 **2**
  且停在 rustc `mismatched types`（说明 `x` 用的仍是顶层那个 `String`）、`s18`（顶层右值推不出）
  两臂都退 **2** 且停在"要求注解" ⇒ 本批对遮蔽那一格**既没修好也没弄坏**，位置感知的裁决仍是
  P1-27 ② (a)。① 那批钉的 `s05`（遮蔽且类型不同）与 `s07`（两块右值写法不同）同样两臂逐字相同。
  **块里那个 `extern rust` `fn` 的签名（规则 4，`cell_fn_returns`）本批没动**：`s20` 两臂都退 **2**、
  `.rs` 都是 2 行 ⇒ 另立 P1-27 ② (c)。它与本条不是一处：那个 `fn` 的登记带**歧义合并**语义，
  而块内 `fn` 按 Rust 词法作用域是**遮蔽**而不是"另一个同名声明"，直接加一圈递归会把今天给出
  （错）答案的一格从 rustc `E0308` 换成 D2「要求注解」—— 不是严格加性，所以要单独一轮带自己的
  反面闸门。
  **两臂逐字读数**（判定臂出自**最终树** `49bd679145…`）：21 格 × 7 路（`check`/`graph`/`trace`/
  `build` 文本/`.rs`/`.map.json`/产物 stdout）**147 行判定、28 行 DIFF、0 缺件** = 上面那 7 格 ×
  4 路，其余 14 格七路逐字相同；`check`/`graph`/`trace` 三路 21 格**全部**相同且全退 **0**
  ⇒ 这一族从来只缺 gen 这一侧。**零位移**：10 份入库 DSL × 六路 **60/60 逐字节相同**、判定臂
  `ABSENT` 标记 **0** 行（10/10 份 `.rs` 确认真落盘），而且这是**结构性**的 —— 语料里 4 行带注解
  `let` 全在括号深度 0（跨行形状），单行形状 `\{[^}]*let <名>: ` grep **0** 份命中 ⇒ 新那一支在
  入库语料上永远不会触发；`parser` / `runtime` / `cli` / `check` 源码一个字没动。
  回归 **+13**（**未新增 target**，仍 43 个；门禁计数 724 → **737**）：`rscel-gen` 的 `ty` 单测
  **+10**（块内那一格 / 嵌套两层 / `match` 分支体 / 块内 `extern rust{}` / `let mut` / 两跳接力 /
  两块注解不同不采纳 / 两块注解逐字相同采纳 / **三道反面闸门**：顶层带注解优先、顶层无注解但
  推得出优先、顶层推不出也不被块内注解救）、`cli_smoke` **+3**（真 `rscel build`：块内注解那格
  编过跑出 `len= 3`、块内 `extern rust{}` 那格跑出 `len= 3`、两块注解不同那格停在"要求注解"、
  遮蔽那格停在 rustc `mismatched types`）；两边各另有 1 条 ① 那批"钉现状"的测试**翻面**成钉新
  能力（所以 `#[test]` 计数是 +10 / +3）。
  **撤除打靶五次**（每次只改一处；`cp` 备份 + sha1 双向核验还原，五次还原后 `ty.rs` 都是
  `a85026e93d…`；标记扫回 `grep -rn ABLATION crates/` **0** 命中。台子 = 本批新增
  `scripts/bench/ablation.sh`：干跑默认、`--apply` 才真做、锚点命中数不是**恰好 1** 就拒绝、
  异常退出走 trap 兜底还原，且**从不调用任何改 git 状态的命令** —— 本树带着未提交半成品，
  `git checkout --` 还原会把它一起毁掉）：
  ① 块内那一支不接 ⇒ `ty` **47 绿 / 7 红** + `cli_smoke` **6 绿 / 2 红**，红的全是本批能力格，
  三道反面闸门与 ① 那批的能力格照旧绿；② 摘"各块注解完全一致才采纳" ⇒ `ty` **53 / 1** +
  `cli_smoke` **7 / 1**，CLI 那格从"要求注解"换成一份凭猜的 `Vec<i64>` 撞出的 rustc `E0308`
  （仍退 2，但诊断换人）；③ 摘"顶层绑了同名就不顶替" ⇒ `ty` **52 / 2** + `cli_smoke` **7 / 1**，
  CLI 那格"变好"成退 **0** —— 那正是把一个可能被遮蔽的绑定当成了答案；④ **单**摘"顶层注解
  优先"那句早退 ⇒ `ty` **52 / 2** + `cli_smoke` **8 / 0**：闸门 ① **不红**（紧跟的那道闸门先返回
  `None`，答案改由规则 6 的顶层右值 `"s".to_string()` 给出，仍是 `String`），红的是"顶层注解是
  **唯一**来源"那两格 —— 半成品里那句"摘掉这一句这一格会红成 `Vec<i64>`/`String` 之争"的注释
  被这次实测**否掉**，已按读数改写（多道闸门串联时，摘前一道会被后一道掩盖）；⑤ 复合摘 ④+③
  （**不是**单因素，只为坐实上一句的解释）⇒ `ty` **49 / 5** + `cli_smoke` **7 / 1**，闸门 ① 这才
  红成 `left: Some("Vec<i64>")` vs `right: Some("String")`。
  **本批没有任何性能比值结论**（`docs/04` 一个字没动）：读数全是退出码、诊断文本、生成物字节
  与 stdout 值。**没有新码值**（`code_registry_test` 在门禁第 1 项里通过），判据也没有新写或
  放宽：D2 那六档来源一字未改，用的仍是 P1-20 那句「块语句就是绑定作用域」+ Rust 词法作用域。
- **写在 §3.5.2 块语句里的那条 `let`，其右值现在也进 D2 规则 6 —— 实参绑在块内时不必再补注解
  （`docs/05` P1-27 ①，2026-10-16 落地）。**
  上一批（P1-23）把**入边实参**那一侧（`jump` 写在块里也算一条边）送进了块语句，这一条补的是
  **右值绑定**那一侧：`jump w go with(v -> x)` 里那个 `v` 若绑在块里，D2 那张表今天才看得见它。
  改前实测（HEAD 臂 `7352fc1a26…`，样例 `target/scratch/batch-p127/samples/`）：
  `if n > 0 { let v = 7i64; jump w go with(v -> x); }` + `cell w; receive(x);` ⇒ `check OK: 2 cells,
  0 errors` 退 **0**、`build` 才退 **2** 报 `cell \`w\` 的 receive 键 \`x\`（别名 \`x\`）无法确定类型`
  —— **合法程序被假错误拦住**，把同一条 `let v` 搬到顶层本来就推得出（两臂都退 **0** + 跑出
  `w got= 7`，`samples/s02_top_let_control.rscel`）。现在块里那一格同样退 **0** 并跑出 `w got= 7`，
  嵌套两层块（`s03`）、`match` 分支体（`s11`）、以及块内右值参与两跳接力（`s04` → `a got= 7`）
  一起跟上。生成器对块语句是逐字发射的（`emit_rust_block`），所以块里那条 `let` 与那条 `jump`
  真会进同一个函数体 —— 这不是"另一种语义"，是那张表漏了一层扫描（与 P1-20 / P1-23 同一族）。
  **两条边界按「绝不猜」划，不按 Rust 的遮蔽规则划**：
  ① 两个平级块各绑同名 `let` 而**写法不同** ⇒ 一律不采纳，照旧要求注解（`s07`：两臂都退 **2**
  且停在同一句诊断上）；逐字同写法时不存在"取哪一个"的问题，采纳（`s08`：改前退 **2** ⇒ 改后
  退 **0**）。② 顶层与块里**同名** ⇒ 仍交回今天的那个答案（顶层第一个同名 `let`）：
  `resolve_in` 手上没有引用位置，判不出实参真正取用的是被遮蔽那一个还是顶层那一个，
  这一格的位置感知裁决另立一轮（P1-27 ②）。实测两臂逐字相同：`s05`（顶层 `String` + 块里
  `i64`）两臂都退 **2**、`s06`（两臂都 `i64`）两臂都退 **0** 跑出 `outer= 1` + `w got= 7`
  ⇒ 本批对遮蔽那一格**既没修好也没弄坏**。块里那条**带注解** `let v: Vec<i64> = ….collect();`
  的注解同样还没进规则 1（`find_let_annotation` 仍只扫顶层，`s09`：两臂都退 **2**；同一写法放
  顶层两臂都退 **0** 跑出 `len= 3`）—— 也在 P1-27 ②。
  零位移：10 份入库 DSL × 六路（`check`/`graph`/`trace`/`build` 文本/`.rs`/`.map.json`）两臂
  **60/60 逐字节相同**、差分表 0 行（入库语料一个块内 `let` 都没有 ⇒ 结构性零位移）。
  回归 +15：`rscel-gen` 的 `ty` 单测 +10（顶层对照 / 块内那一格 / 嵌套两层 / `match` 分支体 /
  两跳接力 / 写法不同不采纳 / 写法相同采纳 / **钉住遮蔽那一格仍取顶层** / 块内注解仍推不出 /
  顶层注解推得出配对）、`cli_smoke` +3（真 `rscel build`：编过跑出 `w got= 7`、写法不同那格停在
  "要求注解"、块内注解那格也停在"要求注解"）。撤除打靶三次单因素：摘掉块内那一支 ⇒ `ty`
  **5 红 / 47 绿** + `cli_smoke` **1 红 / 2 绿**（红的全是能力格，三道反面闸门照旧绿）；
  摘掉"写法完全一致才采纳"⇒ `ty` **1 红 / 51 绿**、`cli_smoke` 那一格换成一份凭猜类型撞出的
  rustc `E0308`；把遮蔽那一格的裁决反过来（块内优先）⇒ `ty` **1 红 / 51 绿**。
- **`jump and … over <coll>` 的集合元素现在也算一条入边，目标那个空着的 receive 键不必再补注解
  （`docs/05` P1-26，2026-10-16 落地）。**
  §7.1 的等价展开真把每个元素发进被调方**那一个**空着的形参位，可 D2 那张传播表只把
  `go with` / `read with` 写出来的实参当入边 —— `over` 那个**隐式**实参从来不在 `args` 里，
  于是那个键在表里没有出处。改前实测（HEAD 臂 `2fadd53705…`，样例 `target/scratch/batch-p126/`）：
  `let items: Vec<i64> = vec![1i64, 2i64];` + `jump and w over items … group g1` + `cell w; receive(x);`
  ⇒ `check OK: 2 cells, 0 errors` 退 **0**、`build` 才退 **2** 报
  `cell \`w\` 的 receive 键 \`x\`（别名 \`x\`）无法确定类型` —— **合法程序被假错误拦住**，
  补一行 `receive(x: i64)` 才编得过。现在那一格退 **0** 并跑出 `sum= 23`（两个派生实例各拿到
  自己那个元素）。落位规则与生成器**逐字同源**（`emit_group_spawn` 的 `item_at` = 按 `receive`
  书写顺序第一个没被实参占住的槽位），所以 `receive(cfg, x)` + `go with(5i64 -> cfg)` 那种形状
  里元素进的是第 2 位，不是第 0 位。
  **D2「绝不猜」这条红线一处没松**：两支收窄都写进判据并各带一条测试。① 集合类型必须是
  **整段一个** `Vec<T>` 才剥壳 —— `&Vec<T>` 不剥（那种集合 `.into_iter()` 的元素是 `&T`，
  剥成 `T` 就是猜错），注解缺失的 `let items = (1..=3i64).collect();` 推不出，照旧退 **2** 要求
  注解；② 管道里有 `|> map(…)` / `|> flat_map(…)` 时**一律不推**（那两个换掉元素类型，而闭包的
  返回类型没有来源），`|> filter(…)` / `|> take(n)` / `|> skip(n)` 是类型保持的适配器所以不挡。
  漏推的代价只是多写一行注解，猜错的代价是静默改语义 —— 这一支取的是前者。
  **注解仍然优先**：`receive(x: String)` + `over items`（`Vec<i64>`）两臂都退 **2**，且必须停在
  rustc 的 `mismatched types` 上而不是那句"无法确定类型"（后者意味着注解被冲掉了）。
  多目标 `jump and a, b over items` 不推：那种形状生成器走 `from_tuple` 路径，元素根本不进形参位
  （契约期另有 RSC-E051 拦它）。
  回归 +14：`rscel-gen` 的 `ty` 单测 +11（顶层对照组、块里那一格、落位到第 2 槽、类型保持算子、
  `map` 不猜、集合推不出、带注解集合的对照组、注解优先、多目标不推、两跳接力、剥壳判据表），
  `rscel-cli` 的 `cli_smoke` +3（端到端编过跑出 `sum= 23`、`map` 那一格仍停在"要求注解"、
  注解优先那一格停在 rustc 类型不匹配）。零位移：10 份入库 DSL × 六路（`check`/`graph`/`trace`/
  `build` 文本/`.rs`/`.map.json`）两臂逐字节相同 —— 入库语料那三处 `over` 的目标键**全部带注解**
  （`bench/pipeline_and.rscel`、`bench/read_share.rscel`、`crates/rscel-gen/examples/jump_and_worker.rscel`）
  ⇒ 结构性零位移。改动只在 `rscel-gen`（`parser` / `runtime` / `cli` / `check` 一个字没动）。
  合约写在 `docs/02` §7.1（元素落位）+ §12.1 规则 2 + §12.2（那两支收窄）；用户侧在 `docs/07` §1
  与 §5、README 特性表 D2 那一行。
- **写在闭包体里的越界读法，现在同样停在契约期（`docs/05` P1-25 ①，2026-10-16 落地）。**
  `RSC-E053` 落地那批明写了「引用识别复用 C4 那份词法扫描，它偏向**漏报**」并把漏网的形状留在
  rustc 那一侧；本条收掉其中**闭包体**那一支：`items.iter().map(|q| a + q)` 里那个 `a` 从今天起
  算一处读取。旧判据只问"紧邻前一个有效字符是不是 `|`"，于是把**形参表收尾**那道竖线之后的
  第一个标识符也一起当形参放过 ⇒ 那一格从来没进过引用集。作用域判据（`binding_reaches`）
  一个字没动 —— 缺的从来只是读取识别那一半。
  改前实测（HEAD 臂 `74ef091e…`，样例 `target/scratch/batch-p125/`）：越界那一格
  `check OK: 2 cells, 0 errors` 退 **0** + `build` 退 **2**（rustc `E0425: cannot find value \`v_a\``）；
  现在退 **1**、一条 `RSC-E053` 点名引用那一行、三件产物一个不落。
  形参名按**绑定**处理：`|q| q + q` 里后两个 `q` 不算读取，`map(|a| a + 1i64)` 读的是那个遮蔽别名
  的形参（生成物里形参跟着一起改名，那是合法的 Rust 遮蔽）。把形参算成读取会拦住合法程序，
  是更坏的那一侧 —— 撤除打靶实测这一支摘掉就红在反面闸门上。两格合法形状两臂逐字相同
  （`p2` 跑出 `sum= 13`、`p3` 同块内读跑出 `sum= 15`）。
  **仍然漏网的两格按原口径交 rustc**：写在花括号里的块表达式（`let z = { a };`）与 `match` 臂
  —— 那两支要先解决"块里第一条语句是不是 `let` / `match` / 臂"的区分，按"一轮只吃一条"留给
  下一批（`docs/05` P1-25 ②③）。按位或 `x | y | z` 会被读成"形参表 `| y |`"，`y` 少记一次引用，
  同样落在漏报那一侧（这条明写在单测里，不当回归）。
  **生成物零改动**：改动只在 `rscel-check`（`gen` / `parser` / `runtime` / `cli` 一个字没动），
  10 份入库 DSL × 六路（`check`/`graph`/`trace`/`build` 文本/`.rs`/`.map.json`）两臂
  **60 行 0 差**（入库语料一个 `|` 都没有 ⇒ 结构性零位移；判定臂 10/10 份 `.rs` 确认真落盘，
  不是两边都缺产物才"相同"）。回归 +7：`rscel-check` 的 `ownership` 单测 +2、
  `contracts_err_test` +1、`contracts_ok_test` +2（形参遮蔽别名 / 同块内闭包体读，两条防误报闸门）、
  `cli_smoke` +2（真 `rscel build` 正反两臂）。撤除打靶两次单因素（逐字还原靠 `cp` 备份 + `sha1`
  核对，两臂还原后 `ownership.rs` 都是 `8556130666…`）：① 收尾竖线那一支退回旧判据 ⇒ **2 红**
  （`ownership` 单测两条新的），`contracts_err_test` **1 红**（新那格）、`contracts_ok_test` 全 16 绿
  （少认一处读取只会更宽，不会误伤）、`cli_smoke` 负那格红而正那格绿；② 摘掉形参名那一支排除
  ⇒ **既有**那条 `members_paths_and_closure_params_are_not_reads` 一起红（它钉的正是"形参不算
  读取"），`contracts_ok_test` 红在形参遮蔽那一格 ⇒ 这一支拦的是**误报**方向，不是可有可无的。
- **块里那条 `jump` 的实参现在也进 D2 的入边传播表（`docs/05` P1-23，2026-10-16 落地）。**
  上一批（P1-20）裁的是「§3.5.2 块语句**就是** group 与多包 receive 别名的绑定作用域」，
  那一批只把 `TypeEnv` 的**多包键**那一支改到递归（`cell_jumps`），**入边实参**那一支按
  「一轮只动一个因素」留给下一批 —— 就是这一条。判据没有新写：gen 对块语句是递归发射的
  （`emit_rust_block` → `emit_stmt` → `emit_jump`），块里那条 `jump w go with(7i64 -> x)`
  与顶层那条发射出来的是同一次跨 Cell 调用，所以它就是 `w.x` 的一条入边。
  改前实测（HEAD 臂二进制 `f744ba07…`，样例 `target/scratch/batch-p123/`）四格全部
  `check OK: 2 cells, 0 errors` 退 **0** + `build` 退 **2** 报
  `cell \`w\` 的 receive 键 \`x\`（别名 \`x\`）无法确定类型`（D2 那句"推不出就要求注解"）：
  `s01` 块里一条 jump、`s04` 两层嵌套块里一条、`s07` 实参是**顶层** `let` 绑定的名字、
  `s08` 两跳（第一跳在块里，第二跳在别的 Cell 顶层）。
  改后四格都退 **0**，产物分别跑出 **`w got= 7`** / **`w got= 7`** / **`w got= 42`** / **`a got= 7`**。
  **同一形状搬到顶层（`s02`）两臂逐字相同**：退 **0**、`.rs` 313 行、跑出 `w got= 7`
  ⇒ 差的从来只是那圈扫描的覆盖面，不是语义；`check` 那一列九格两臂**全部逐字相同**
  （契约层的入边统计早在 P1-15 就递归了，这一格从来只缺 gen 这一侧）。
  **反面闸门五格两臂也逐字相同**：`s03` 注解优先（`receive(x: String)` + 块里传 `7i64`）两臂都退
  **2**、停在 rustc 的 `E0308: mismatched types` 而不是那句"无法确定类型"；`s09` 命名形式的
  `jump loop` 两臂都退 **1**（E041 + E042）；`s05` / `s06` 两臂都退 **2**（下面那两条另立的账）。
  `jump loop` 那一支的身份没变：它是原地刷新（§9.2），不是跨 Cell 入边，块里那条也不给任何键供类型。
  回归 +7：`rscel-gen` 的 `ty` 单测 +5（顶层对照组 / 块里那一格 / 两层嵌套 / 两跳接力 /
  块里 `jump loop` 那条反面闸门）、`cli_smoke` +2（真 `rscel build`：正面跑出 `w got= 7`、
  反面「实参不得覆盖注解」停在 rustc 类型不匹配上）。
  撤除打靶两次单因素（每次只摘一处、其余保持改后；逐字还原靠 `cp` 备份 + `sha1` 核对，
  还原后 `ty.rs` = `4694c9aa…`）：① 那一圈退回**只扫顶层** ⇒ **4 红**（块里 / 嵌套 / 两跳 /
  loop 那格的红在 `x` 那一半），而顶层对照组与 P1-20 那两格（多包键的顶层 + 块里）全绿
  ⇒ 本批那一刀没有碰到 P1-20 那一支；`cli_smoke` 正面那格红、反面闸门绿。
  ② 摘掉 `kind == Loop` 那一行跳过 ⇒ **1 红，而且只红在 loop 那一格**（另 22 绿）
  ⇒ 那条反面闸门钉的就是这一行，不是别的东西。
  **生成物**：改动只在 `rscel-gen` 的 `TypeEnv::build`（`parser` / `runtime` / `cli` / `check`
  一个字没动）；10 份入库 DSL × 六路（`check`/`graph`/`trace`/`build` 文本/`.rs`/`.map.json`）
  在两臂下 **60 行 0 差**（入库语料一个 §3.5.2 块语句都没有 ⇒ 结构性零位移）。
  门禁计数 683 → **690**，两遍同号。另立两格同族但不同一处的账（两臂逐字相同、本批没动）：
  `jump and … over items` 的**元素类型**不进派生实例那个无注解键的传播（`s05`，退 2），
  以及实参是**块内** `let` 绑定的名字时仍推不出（`s06`，退 2 —— D2 规则 6 那三处
  `find_let_rhs` / `find_let_annotation` / `cell_fn_returns` 也只看顶层）。

- **§3.5.2 块语句就是 group 与多包 receive 别名的绑定作用域：块里创建的组不再被契约期整条拦死（`docs/05` P1-18 剩余那一族 + P1-20，2026-10-16 批次自裁定）。**
  上一批（P1-18 复现 A）把 `jump sync` 的扫描改成了作用域判据，但同一族的三处扫描还写着「只看顶层，
  要不要放开等拍板」。这一格今天裁了，判据不是新发明的，而是**生成物本来的形状**：组句柄
  `__rsc_g_<g>` 是创建它那一层块的局部变量（`b560cb5` 起 `wait()` 也发在同一层），所以
  「块里创建 + 同块 `jump sync` + 同块读别名」真能编、真能等到子实例，而「跨块引用」物理上就引用不到。
  改前两臂逐字相同（样例 `target/scratch/batch-p120/`，HEAD 臂二进制 `0f7fd385e4…`）：
  `receive(g1.W1.A) as (a)` + 块里创建 + 块里 sync + 块里 `out("A=", a)` ⇒
  `RSC-E044: 包名 \`g1.W1\` 不是本 Cell 任何 group 的合法槽位 … 本 Cell 创建的 group = []`、
  `check: 2 cells, 1 errors` 退 **1**、`build` 随之退 **1**、三件产物一个不落；而把三条 jump/sync/读
  搬到顶层（`p20_toplevel_alias.rscel`）两臂都是 `check OK` → `build` 退 **0** → 跑出 **`A= 2`**。
  改后：块里那一格 `check OK` 退 **0** → `build` 退 **0**（`.rs` 337 行 + `.map.json` + `.exe`）→ 跑出 **`A= 2`**，
  与顶层对照**同值**。三处一起改，缺一处都留一个更坏的形状：
  ① `check_multisrc_receive` 的 `groups_created`（**包名形状**的出处，按整个 Cell 认账 —— `receive`
     写在 Cell 头上、没有语句位置，所以这一层只能问"本 Cell 里有没有这个组"）；
  ② `find_group_creator`（槽位→子 Cell 那张查找表，改前返回 `None` 时整段键名校验空转）按
     **这条 sync 自己的作用域**找创建者，而不是"整份 body 里找得到就行"；
  ③ gen 的 `multi_pkg_types` 那张 `group → 目标 Cell` 表（D2 的第四个来源）也跟着递归 ——
     **只做 ①② 会当场把这条无注解别名推不出类型**，`generate` 提前返回一份
     `compile_error!("… receive 键 \`A\`（别名 \`a\`）无法确定类型 …")`（撤除打靶实测到的正是这一格）。
  **判定没有放宽的一处、也是措辞修掉的那一处**：跨块引用（兄弟块、或块里创建而顶层 sync）仍报
  **RSC-E035**，但消息从 `引用的 group 未在本 Cell 创建`（对本 Cell 明明写了创建者的形状是**假话**，
  还会把用户引向"再补一条创建"这个错方向）换成点名真理由
  `` 看不见它的创建者：group `g` 创建在别的块里 ``，detail 给两种改法（搬 sync / 搬创建者）。
  钉住它的那条测试 `contracts_err_test::cross_block_group_still_reports_e035_with_the_same_wording`
  按 2026-10-16 的口径**翻案**（改名 `…_naming_the_real_scope_reason`、判定仍是退 1、断言换成新串 +
  detail 两种改法 + 那句假话不许复活），不是删掉。
  **本批照出来但没动的形状**（另立条目，都带逐字读数）：块里绑定、块**外**引用别名 ⇒ 现在
  `check OK` + `build` 退 **2**（rustc `E0425: cannot find value \`v_a\` in this scope`，反映射点名
  `cell main @ 8:1`）——这是"契约期拒真"换成"编不过 + 指回源行"，**P1-21**；`receive(g1.W1.A)` 之后
  直接写 `out("A=", g1.W1.A)`（不给别名）两臂都编不过，**P1-22**；块里那条 `jump … go with(…)`
  仍不进 D2 的入边传播，两臂逐字相同，**P1-23**。块里 `exit` 的返回键集（P1-20 ③）**仍未裁**。
  回归 +11：`contracts_err_test` 净 +3、`contracts_ok_test` +2、`rscel-gen` 的 `ty` 单测 +2
  （顶层对照与块里那一格**配对写**，只留一条就看不出本批动的是哪一处）、`gen_smoke` +2
  （端到端编过跑出 `A= 2` + 反面闸门"越界读必须编不过"，为它补了一个允许失败的 `compile_generated_raw`）、
  `cli_smoke` +2（真 `rscel build` 的正反两臂）。零位移：10 份入库 DSL × 六路
  （`check`/`graph`/`trace`/`build` 文本/`.rs`/`.map.json`）在两臂下各 **10/10 逐字节相同**、差分表 **0 行**
  （入库语料一个 §3.5.2 块语句都没有 ⇒ 结构性零位移，不是碰巧）。
  合约同步：`docs/02` §6.5（那张三行表的最后一行改成真理由 + 新增一张三行"判据/扫描面/后果"表）、
  §15.2 的 E035 与 E044 两行；`docs/07` §3.5 补三段（跨块措辞、形状按整个 Cell 认账、别名绑在哪一层）；
  README 特性清单加一条 + 限制表加一行。**没有任何性能比值结论**（`docs/04` 一个字没动）。
- **无块头的块语句 `{ … }` 以无条件出口收尾时，整块算那条出口（`docs/05` P1-19 最小那一格）。**

  `crates/rscel-check/src/converge.rs` 对 `Stmt::RustBlock` 只有 fallthrough 一条臂，而它上面那句
  `if block.has_dsl() { … } else { … }` **两条臂做的是同一件事**（"含 DSL 语句"这个判断从来没有
  效果）。于是同一件事在块里与块外**两个方向都判错**，实测（改前二进制出自 HEAD `291b5d3` 的独立
  worktree，sha1 `fb3bc92c…`；改后 `9b687713…`）：
  ① 合法程序被误拒 —— `out(1i64);` + `{ die; }` 收尾打的是
  `RSC-E010: 分支可达但未收敛（走到 Cell body 末尾）… 位置: cell main @ 6:1` 退 **1**
  （`{ jump a; }`、`{ exit go with(); }` 两种收尾同判；顶层写 `die;` 则是 `check OK`）。
  ② 反过来该拦的不拦 —— `{ die; } out(7i64); exit go with();` 是 `check OK: 1 cells, 0 errors`
  退 **0**、`build` 退 **0**、exe 照发，唯一那句在 rustc 手里（`warning[unreachable_code]` 经
  RSC-E900 反映射成一条警告）；而顶层同形收的是 **RSC-E010** 退 **1**。这条不只是措辞差异：
  仓库自己的端到端回归一律带 `rustc -O -D warnings`（P1-5「生成物必须零告警」），所以
  `{ die; }` 收尾那个形状**当时进不了任何回归** —— P0-17 那批就因此撤掉过一条测试。
  ③ 顺带一格码集错位：`die; jump loop main;` 报 E010，`{ die; } jump loop main;` 报的却是
  **完全不相干的 E014**「无法抵达出口的无限 jump loop」（"本 Cell 有没有出口"那一问看不见块里）。
  改法是把终止性写成**形状 + 语义**两半：形状那半落在 parser
  （`rscel_parser::RawBlock::headless_body()` —— 无块头的块是 Rust 意义上的直线代码，判据是 §3.6
  那条出身不变式），语义那半两个消费方各写一份（gen 不许依赖 check）：`converge.rs` 的第零遍
  （出口之后不许还有语句）、第二遍（块收尾算已收敛）与 E014 那一问一起认账，`rscel-gen` 的
  `cell_has_explicit_exit` **同一条口径**（不然块后照补那行兜底 `return Some(Ret_<名> {})`，
  检查放行的合法程序会得到一份编不过的产物）。现在：①③两臂同判，②发 E010 退 1 且三件产物
  一个不落、位置钉在块后那条语句自己上（`cell main @ 6:1`）；`{ die; }` 收尾的端到端补回来了
  （真 `rustc -O -D warnings` 编过、跑出 `3`、块后零兜底 `return`）。
  **判据只认「花括号体最后一条顶层语句是出口」这一格**，剩下两格等维护者拍板（§3.7 里写明了）：
  带块头的块（`if c { die; }` / `loop { die; }` / 各臂都发散的 `match`）**不**算出口，
  改前改后都是 `check OK`（合法程序，不误报）；出口写在块中间的（`{ die; out(1i64); }`）两臂
  逐字相同地按「未收敛」拦。落地时照出一格**新的**实测读数并登记在 **P1-20**：
  `{ exit go with(9i64 -> v); }` 现在 `check` 退 **0** 而 `build` 退 **2**（rustc
  `E0560: struct RetMain has no field named v`，经 E900 指回 `cell main @ 6:1`）—— 本 Cell 的
  **返回键集**至今只从顶层 `exit` 收集（E048 的判据明写着两侧键集必须相同），改前那一格被上面
  那条假 E010 挡在前面，所以本批是把症状从「拒真」换成「编不过」，一个字没猜、也没顺手去动
  那四处扫描。**生成物零位移**：10 份入库 DSL 一个块语句都没有，两臂下 `check`、`build` 输出文本
  与退出码、生成物 `.rs`、`.map.json`、`graph`、`trace` 六路各 10/10 逐字节相同。
  回归 +12：`rscel-parser/tests/passthrough.rs` 1 条（形状判据，含 `if` / `else` 链 / `match`
  三种负面）、`rscel-check/tests/converge_test.rs` 7 条（含两条反面闸门与一条"两臂码集必须逐字
  相等"）、`rscel-gen/tests/gen_smoke.rs` 2 条、`rscel-cli/tests/cli_smoke.rs` 2 条（真 build
  真跑）。撤除打靶：改后的三份测试文件原样拷进改前那棵树 ⇒ **8 红 / 3 绿**，3 条绿的正是那三面
  反面闸门；parser 那一条在改前树里是编译不过（`headless_body()` 是本批新增 API），它的"红"
  定义上不是断言失败。文档同步：`docs/02` §3.7（新增）/ §5.3 / §15.2 三条表行、`docs/07` §2、
  README 的中英两处与限制表。

- **§3.5.2 块语句里的 `jump sync` 与 group 创建者查找走进同一层作用域（`docs/05` P1-18 复现 A）。**
  两侧过去都**只扫顶层** `cell.body`，而且注释各写着"对面会拦"：`check_sync_stmt` 只看顶层
  `Stmt::Sync`，gen 的 `group_layout` 也只看顶层创建者 —— 结果谁都没拦。实测两格（样例留在
  `target/scratch/batch-dynpackets/n7_nested_sync_ghost.rscel` 与 `target/scratch/batch-p118/`）：
  ① `if n > 0 { out(n); jump sync nogroup; }`（`nogroup` 这个 group 压根不存在）⇒ `check OK: 1 cells,
  0 errors` 退 **0**、`build` 退 **0**、程序打出 `3`，而生成物里那一句被换成一行注释
  `// RSC: group \`nogroup\` 未在本 Cell 创建（E035 应由 check 拦截）`。那不是编译错误，是
  **以成功姿态交付一条被丢弃的语句**。② 创建者与 `jump sync` 同在**一个**块里
  （`if n > 0 { jump and w over items … group g1; jump sync g1; }`）⇒ 同样 `check OK`、同样 `build`
  退 0，而**三个子实例一个都没跑**：stdout 只有 `done`，trace 只有 `group g1 derive`、
  **没有** `group g1 done` 那一格。
  改法是把"谁能 sync 这个 group"写成**作用域**判据，两侧共用同一条：组句柄 `__rsc_g_<group>` 在
  生成物里就是**创建它那一层块的局部变量**，所以一条 sync 只认「同层块里排在它之前的创建者，
  加上每一层外层块里排在那个子块之前的创建者」。于是 ①现在契约期发 **RSC-E035**，位置点名块里
  那条 sync 自己（实测 `cell main @ 6:20`），`build` 退 1、三件产物一个不落；②gen 侧同批改完后
  `wait()` 发在那一层块里、真等到子实例。同批把块里那条 sync 的**槽位键名校验**（E043/E044）
  也接上：改前 `receive(g1.W1.BOGUS)` 配块里 sync 是零诊断，要到 rustc 才炸。
  **跨块那一格不动**（块里创建、顶层 sync）：判定与那句"未在本 Cell 创建"的措辞逐字保持原样
  —— 结论对而理由不准，而"要不要把跨块作用域的 group 定义成合法"是语言面问题，等裁定
  （`docs/05` P1-18 复现 B / **P1-20**），批次不代拍；该形状由一条断死措辞的钉桩测试守着。
  三行表写进 `docs/02` §6.5、`docs/07` §3.5。**零位移**：10 份入库 DSL 的 `check` 与 `build`
  文本+退出码、生成物 `.rs`、`.map.json`、`graph`、`trace` 六路，在改前（HEAD `6df31f3` 的
  worktree 二进制）与改后两个二进制下各 10/10 逐字节相同（入库语料一个 §3.5.2 块语句都没有）。
  回归 +9 条：`contracts_err_test` 4（幽灵 group 含位置断言 / 同块双 sync 只收第二条 / 块里 sync 的
  槽位键名 / 跨块措辞钉桩）、`contracts_ok_test` 2（顶层创建+块里 sync、同块创建+同块 sync 两格
  零误报）、`gen_smoke` 2（正面一条 + 反面闸门：兄弟块那条 sync 仍走兜底注释，钉住可见性没放宽
  过头）、`cli_smoke` 1（端到端：断"父侧那句打印必须排在全部子实例之后"，并行组不规定打印顺序
  所以不比整串）。撤除打靶：四份改后测试文件原样拷进改前那棵树 ⇒ **5 红 / 4 绿**。
- **§3.5.2 块语句里花括号的归属改由结构决定：块体首段是透传 Rust 文本时不再丢 `{`（`docs/05` P0-17）。**
  现场是 `if n > 0 { let m = n + 1i64; out(m); }`：`rscel check` 打 `check OK: 1 cells, 0 errors` 退 0，
  `rscel build` 退 **2**（rustc `expected '{', found keyword 'let'`，反映射指回 `cell main @ 6:10`）。
  而**把同一条块语句的 `out` 挪到首段就编得过** —— 两格唯一的区别是块体的首段是 DSL 语句还是透传文本。
  根因是 codegen 拿「首段是不是透传文本」当作「这是块头还是块体」的启发，而块体首段本来也可以是透传
  文本（那一段不是 DSL 语句），于是内层也被判成块头、**谁都不补 `{`**。同一启发的反方向也错，本批顺手
  实测到三格：`else` 分支首段透传 ⇒ 那一格同样丢 `{`；无块头的 `{ out(n); }` ⇒ 容器与它唯一的子块
  **各**补一对（交出去 `{ { … } }`，白多一层作用域）；块语句里的 `match k { … }` ⇒ 块体整个丢 `{`
  （rustc `expected one of !, ., ::, ?, {, or an operator, found '1'`、退 2）。
  改法是把判据换成 parser 的**结构不变式**：`RawBlock` 只有两种出身 —— **容器**（`parse_raw_block`
  的返回值，它的每个子块都刚跨过源文本里的某个 `{`）与**花括号体**（`parse_block_parts` 的返回值，它的
  子块一律出自「块头可分派」那一条分支，因而是更深一层的容器）。两者逐层交替，而 Cell body 里那条块
  语句必定是容器 ⇒ **子块的角色 = 父块角色的反面**，不必看内容；花括号由「刚跨过 `{` 的那一层」打印，
  与 `RawBlock::to_source()` 还原源文本时的归属是同一条口径。合约写进 `docs/02` §3.6。
  零位移：改动只在选择器上，而 10 份入库 DSL **一个块语句都没有** —— 两臂（改前出自 HEAD `dead85a`
  的独立 worktree，二进制 sha1 `7cf22597…`；改后 `2b07eb…`）的 `check` 文本+退出码、`build` 文本+退出码、
  生成物 `.rs`、`.map.json`、`graph`、`trace` **六路各 10/10 逐字节相同**。
  回归 +4 条（`rscel-gen/tests/gen_smoke.rs`），四种姿势各一条**端到端**（真 `rustc -O -D warnings` 编过 +
  断言 stdout 为 `4` / `4` / `3` / `20`），并各数「独占一行的 `{` / `}` 各有几行」钉配平。撤除打靶：同
  一份测试文件原样拷进**改前那棵树**跑 ⇒ **4 红**，红点各在机制上（`(0, 0)`、`(1, 1)`、`(2, 2)`、rustc 当场拒），
  而既有的 `rust_block_pure_body_emits_braces` 两臂都绿。
  **顺带把那条既有用例的假断言收紧**：它原本写的是 `rs.contains("{") && rs.contains("}")`，而任何生成物
  都满足（`fn main() {` 就带一对），从来没钉住任何东西；现在它真的要求 `{ die; }` 只有一对（改前是两层）。
  另外测到一条**与本批无关的既有缺口**并登记为 `docs/05` **P1-19**：`{ die; }` 之后还写语句时只有 rustc 的
  `unreachable_code` 警告（两臂读数字面相同、`build` 仍退 0），而顶层同形是 RSC-E010 退 1 —— E010 的扫描面
  同样只看顶层。

- **块语句里的 `jump recurse … group g` 不再让 `rscel build` 当场 panic，也不再交出静默的错值（`docs/05` P0-16，commit `fa95589`）。**
  现场是 `recurse_path` 要算 `cell.body.get(stmt_idx + 1)`（D3：紧邻是 `jump sync` 才走内联），
  而嵌套块的调用点传的是哨兵 `usize::MAX`。那句注释写的是"路径选择按内联处理"，实际两个档位都没兑现：
  **debug 档编译器 `rscel build` 直接 panic**（`attempt to add with overflow` at `codegen.rs:1925:25`、
  退出码 **101**，没有诊断、没有产物）；**release 档不崩但走成派生路径**（`usize::MAX + 1` 回绕成 0 ⇒
  去看 `body[0]`），于是 `return(a -> r)` 那个别名 `r` 在整个运行里从没被赋值 —— 实测程序打 `3` 然后
  **`0`**，而正确答案是 `3` 然后 **`5`**（派生路径把别名延迟到 `jump sync` 绑，而块里那句 sync 找不到
  创建者、只留下一行注释）。这是**静默的错误数据**，比编译失败更糟。
  改法是把"这条语句的顶层下标"如实建成 `Option<usize>`：两处真下标传 `Some(idx)`，块语句那一处传
  `None` ⇒ 按 D3 默认走内联（与"spawn 后立刻 sync"同值）。顶层的紧邻分流一字未变。
  三臂逐字读数（同一台、同一份 DSL）：改前 debug **panic 退 101**、改前 release `3` / `0`、
  改后 `3` / `5`。撤除打靶：新测试原样拷进**改前那棵树**跑，红在 `codegen.rs:1925` 的那个 overflow panic。
  生成物零位移：10 份入库 DSL 的 `.rs` 与 `check` 输出两臂逐字节相同（入库语料没有块内 jump）。
  回归 +2 条（`rscel-gen/tests/gen_smoke.rs`：块内 recurse 走内联并断生成物里没有 `std::thread::spawn`；
  顶层 recurse 在紧邻不是 sync 时仍走派生）。

- **`extern rust{ }`（块内只有空白）不再让编译器当场 panic，`docs/05` P0-15。**
  这是本批对畸形/对抗输入做健壮性打靶（截断、单字节改写、非法 UTF-8、空文件、超大字面量、
  深嵌套，2,811 份输入过 `check`、另 2,830 份分别过 `graph` 与 `trace`）抓到的一格，而它**不需要畸形
  输入就能撞**：透传文本"裁掉两端空白"的那一步，前导量与尾随量都在整段空白上各计一次全长，
  于是返回一个 `start > end` 的反区间，切片当场 panic（退出码 101，只有一行
  `byte range starts at 48 but ends at 47`，没有任何 DSL 位置）。三个合法形状同一条路：
  `extern rust{ }`、`extern rust read{ }`、`jump b when` 之后只跟空白。
  现在整段空白收成**空透传体**（与 `extern rust{}` 同形，能 `check OK`、能编译能跑），
  空白条件由既有的 RSC-E010 拦住 —— 是响亮失败，不是静默降级。
  复现与逐条数据在 `docs/05` P0-15，语义与对照表在 `docs/02` §3.5。
  **既有程序一个字没变**：14 份不 panic 的 DSL（含 10 份入库）在改前 HEAD 二进制与改后二进制下
  产出的 `.rs` 与 `.map.json` 逐字节相同，`check` 的文本与退出码也逐字相同。
- **rustc 错误落在宏展开体里时，反映射不再丢掉 DSL 位置，也不再撒谎。**
  Cell 体内的 `println!` / `format!` 这类标准库宏一旦类型不符，rustc 的主 span 指的是
  `library/std/src/macros.rs` 的**宏定义体**，而不是用户写下的那一行；该文件名不是本次生成的
  文件，于是过去走「未映射」分支，打出来的是
  `位于编译器自身生成区间：内嵌运行时 / 生成器补的控制流，无 DSL 对应位置`。
  那句话有两处不实：那个位置是 **std 的宏定义**（不是我们内嵌的运行时），而 DSL 位置
  其实一直在 rustc 给的 `spans[].expanded` 里，是我们自己没读。
  现在：主 span 查不到映射表时才沿展开链**由外向内**找第一个「文件名认得出是本次生成文件、
  行号又带 DSL 位置」的**调用点**，按它出 RSC-E900 并写明「位置取自宏 `println!` 展开的调用点」，
  rustc 的原始位置一个字保留；多级展开取最外层那个调用点（用户真写下的语句），宏名按调用顺序
  列成 `wrap!/println!`；经展开命中 `extern rust` 区间时仍按 §15.2 走 RSC-E901（不给 DSL 位置），
  但补一句调用点在生成文件里的位置，否则用户只剩一个打不开的 std 源码行号。
  「未映射」的措辞按文件名分档：在本次生成文件里却没有 DSL 区间 ⇒ 照旧说「编译器自身生成区间」；
  根本不是本次生成文件 ⇒ 说「位置不在本次生成的源文件里（stdlib / 依赖里的宏定义或其它源码）」。
  主 span 自己命中映射表的两条路径（E900 / E901）**文本逐字未变**。
  口径与实测三种形状见 `docs/02` §15.2.1；端到端三条真 rustc 用例在
  `crates/rscel-cli/tests/errmap_test.rs`。
- **`rscel edit`：超过约 64 KiB（表单编码后）的源文件在 build / save / check 上全断。**
  请求头的 64 KiB 预算原先套在整条连接上，把请求体也限死了 —— 文档与 README 承诺的
  「请求体上限 4 MiB」从未生效。中文注释在表单编码下放大近 3 倍，因此纯 ASCII 约
  2000 行、中文密集约 700 行的 `.rscel` 就会踩到，而前端只表现为「点了 build 没反应」。
  现在头部预算只卡头部，4 MiB 请求体上限真的生效。
- **`rscel edit`：连点 `/api/build` 会偶发吞掉一条连接**（客户端 `curl exit=56` /
  浏览器 fetch 网络错误，服务端日志空白、服务仍活着）。根因是 Windows 上 `accept()`
  返回的套接字**继承了监听套接字的非阻塞标志**，`set_read_timeout` 形同虚设：请求体
  晚几十微秒到达就以 `WouldBlock` 失败 → 回 400 并关闭 → 客户端后续字节撞 RST。
  同批还修了「带着未读请求字节关闭 = abortive close 把自己的响应冲掉」，
  使超限/畸形请求的理由能真的送回客户端。
  对照实测（同一台、同一轮、`RSC_EB_REPS=7` × 5 窗 = 每边 70 条 POST）：
  未修二进制**被吞 4 条**，修后 **0 条**。
- **`rscel edit`：带 `Expect: 100-continue` 的请求不再白等一秒。**
  服务过去只收集请求头、从不回 interim 响应，于是按 RFC 9110 行事的客户端要等到自己的
  expect-100 超时才敢发请求体（实测 curl 8.21 对 1301 字节的 body 不发这个头、对 2 MiB 的发，
  所以受影响的是脚本类客户端；浏览器 `fetch` 不发这个头，编辑器主路径的可见形状没变）。
  现在 `read_request` 在**真的要去读体**之前先写一行 `HTTP/1.1 100 Continue\r\n\r\n`；
  位置刻意放在三道拒绝（缺 `Content-Length` / 声明值非法 / 超过 4 MiB 上限）之后 ——
  要被拒的请求不许先说"请发"，否则客户端得把整个 body 灌完才知道被拒。
  只认 `100-continue` 这一个令牌，其它期望值今天仍被忽略（要不要按 RFC 回 417 属对外口径，
  记在 `docs/05` 待裁定）。同机同窗对照（两个二进制只差那一行、2 MiB 体、同一条 curl 命令）：
  不回 interim 一侧 `time_total` min **1.2525 s**、回 interim 一侧 min **0.2061 s**，
  两臂分布不重叠，`curl -v` 往来多出一行 `< HTTP/1.1 100 Continue`。
  **这不是性能比值判定**：被回 interim 那一侧的轮间差 46.8% 过不了本仓库 15% 复现线，
  所以不声称倍数，只声称"那一秒的客户端定时器不再被触发"。
- `rscel edit` 的两条静默丢连接路径（`accept()` 非预期错误、连接线程 `spawn` 失败）
  现在各留一行带 OS 错误码的日志。
- 三条新回归测试（`crates/rscel-cli/tests/editor_test.rs`）+ 各自的单因素撤除实验
  写在 `docs/05` P2-③c；传输契约见 `docs/02` §15.10。

### Performance
- **所有权检查（C4）不再随"单个 Cell 的体长"二次增长（`docs/05` P0-14）。**
  上一批那句"线性只对 Cell 数多、单 Cell 体短成立"的边界现在收掉了：把语句堆进**一个**
  Cell 时，`rscel check` 过去按**语句数的二次**增长 —— 合法 DSL、零诊断，实测
  2,001 条 **395.1 ms** / 8,001 条 **6,831.3 ms** / 16,001 条 **30,810.3 ms**（指数 2.06 / 2.17）。
  成因：C4 是前进式数据流，每推进一步都要 ① 整份 `HashMap<别名, 状态>` 复制一次、
  ② 把整份状态 collect + sort 压成 `Vec<u64>` 当**不动点记忆**的键、③ 拿这个键插 `BTreeSet`。
  先做**单因素边际**再选改法（三臂同尺，每臂只差一个因素）：① 那一族只值 **1.09×–1.40×**，
  ②③ 那一族值 **4.9×–1326.8×** ⇒ 主收费者是那个记忆集合，照登记顺序先优化复制只能拿到 1.4 倍。
  再给改前实现挂计数器做**撤除实验**：本仓库全部入库 DSL 加 9 份自造形状共 46 个 Cell 上
  `memo_hits = 0`、`max_stack = 1` —— 旧循环每个分支最多压回一个元素、下标恒为 `idx + 1`
  ⇒ 每条语句只被到达一次，那个键**永远不会重复**，它买的是一条恒为真的判据。
  于是整块撤掉：C4 改成 `idx` 单调递增的单趟 + **语句级撤销日志**（需要回退的只有条件
  `jump loop` 的 fallthrough 与 `RustBlock` 的块内作用域，日志按"本条语句改过哪些键"收费，
  并在语句边界清空）；终止性从"靠记忆挡住重复状态"升级成由 `idx < body.len()` 结构上保证。
  交错 A/B（同机、同窗、两个二进制只差本批改动、逐轮 before→after、判定取最小值；
  **读数出自最终那份代码编出的二进制，且出厂代码跑了两扇窗、每格取较低的倍数** ——
  判定之后 `rollback` 与注释各改写过一次，按"半成品的改后绿必须重新打靶"重新量过）：
  2,001 条 **393.6 → 51.1 ms（7.7×）**、8,001 条 **6,829.5 → 63.6 ms（107.4×）**、
  16,001 条 **30,791.9 → 80.7 ms（381.4×）**，另一扇窗读 7.7× / 110.2× / 385.8×（两窗差 ≤2.8%），
  两臂轮间差全过本仓库 15% 复现线；
  保守口径（改前最小 ÷ 改后最大）7.2× / 104.4× / 359.9×。改后每条语句的增量 2.08 / 2.09 /
  2.17 µs ⇒ 线性。最大的一格**实测**（不再外推）：**4.57 MiB 全塞进一个 Cell（193,001 条）
  = 458–465 ms**（两窗各 3 轮取最小值，轮间差 ≤3.0%）；90,001 条 = 237–241 ms。这两格与上一条那句
  "4.3 MiB = 2.226 s"**不矛盾**：那份文件要为 149,000 个 Cell 各跑一遍 C1/C2/C6 并打印
  149,000 条 W001，这份只有一个 Cell、零诊断 ⇒ 两批的 ns·字符⁻¹ 不可互推。
  顺带纠正上一批登记的那句外推："9 万条 ≈ 840 s（14 分钟）"**是低估** —— 这一格改前
  先炸的是**内存**：记忆集合的每个键都是整份状态（S 个 `u64`）⇒ 按结构 4S² 字节，
  峰值 WorkingSet 实测 8,001 条 **349 MiB** / 16,001 条 **1,440 MiB**（语句 ×2 ⇒ 内存 ×4.13），
  外推 9 万条 ≈ **45 GB** ⇒ 改前的真实说法是"这一档在本机不可用"，而不是"慢"。
  正确性零位移：C4 是编译门禁，诊断集合与顺序一个字都不许变 —— **22 份 DSL** 在改前/改后
  两个二进制下 `check` 输出**逐字相同**、退出码相同，另有五条新测试分别钉住"一趟之内的诊断
  顺序 = 源码顺序"、"回滚还原的是这条语句之前的值而不是删键"、"`RustBlock` 块内 move 不外泄"
  （含嵌套两层）、"无条件 `jump loop` 结束前向扫描"与 20,001 条的 C4 时间上界 2.5 s。
  台子 `bash scripts/bench/span_latency_ab.sh`，三臂边际、计数器读数与逐轮原始数据在
  `docs/06` 实验十二。
- **编译前端自身不再随文件大小二次增长（`docs/05` P0-13）。**
  完全合法的 DSL —— `entry main;` 加 N 个唯一命名的 `cell w<i>; receive(x); die;` —— 过去
  parse 是 **O(n²)**：231 KB / 8001 个 cell 要 **4.588 s**（release），按拟合常数外推
  README 与 `docs/02` §15.10 承诺的 4 MiB 输入上限要 **≈26 分钟** —— 那句"上限"当时只在
  "接受"意义上成立。两处成因：① `locate()` 为了算 `(line, col)` **每个 Span 都从文件头数一遍
  换行**，而 parser 每个 item / 每条语句 / 每个 token 都构造 Span；② E036 的去重表每声明一个
  cell 就把已声明表**整个扫一遍**。现在 ① 由一趟 O(n) 建好的**行首字节索引** + 二分取代
  （`Span` 的四字段与 `(line, col)` 口径一个字没改，由"与旧实现逐偏移同解"的两条测试钉住），
  ② 换成 `HashMap`。顺带把登记为"同族"的那一格拆开重测：check 侧的二次**不在** Span 构造，
  而是 C6 可达性对每个不可达 cell 全表扫入边 + `Program::cell` 线性查找（占整趟 check 的
  91–98%，其余 10 个检查项在同一把尺子下都是线性），改成一趟同时建「名字 → 定义」与
  「有入边的名字」两个索引。
  交错 A/B（同机、同窗、两个二进制只差本批改动、同一条 `rscel check`、逐轮 before→after、
  判定取最小值）：231 KB **5311 → 124 ms（42.8×**，9 轮复测；第一遍 5 轮的改后臂轮间差 20.4%
  过不了本仓库 15% 复现线，那一遍**作废**）、600 KB **33180 → 242 ms（136.8×）**、
  debug 档 231 KB **62629 → 289 ms（216.6×）**；保守口径（改前最小 ÷ 改后最大）37.3× / 128.3× / 198.6×。
  三点拟合后的指数：parse **1.02**、check **1.09**、C6 **1.04**（release，101 / 88 ns·字符⁻¹）。
  **4.3 MiB 合法 DSL 端到端实测 2.226 s**（3 轮取最小值；其中 ≈1.4 s 是打印 149,000 条 W001，
  前端 ≈0.85 s）。代价如实写：纯词法那一趟 +8%～+13%（`Lexer::new` 多一趟建表，按 Lexer 收费）。
  正确性零位移：10 份入库 DSL 在改前/改后两个二进制下 `check` 输出**逐字相同**，
  `jump_and_worker` 的生成 `.rs` 也逐字相同。
  **当时仍未收口的那一格**：同一把尺子换个形状（单个 Cell 里堆很多语句）量到 C4 所有权还是二次
  （8000 条 ⇒ check 6.676 s，指数 2.08），当时登记为 `docs/05` **P0-14**、"线性"只指
  "Cell 数多"而不是"一个巨大 Cell" —— **该格已于同日 P0-14 关闭（上面那条）**，
  两种放大形状今天都是线性的，那句边界不再成立。台子 `bash scripts/bench/span_latency_ab.sh`，
  逐轮读数与作废重测记录在 `docs/06` 实验十一。
- **`rscel check` / `rscel build` 不再在逐字符的错误恢复里重跑整张关键字表。**
  一份 2 MiB 的连续非空白字符（"粘进来一份机器生成 / 压缩过的文本"就是这个形状）过去要
  **6.2 s**（debug）/ **0.61 s**（release）才拿到那条 RSC-E032。根因：关键字分派被放在
  逐字符的恢复循环里调用，而一次分派是全表逐条匹配 —— 27 条 DSL 词组 + 15 条 Rust item
  起始词 = 42 次尝试，每次还各自做一次词边界判定；超大连写里绝大多数位置**根本不在词边界上**，
  那 42 次注定全失败。现在两道"必然失败"的位置在分派入口一次就返回：**首字母位图**
  （由那两张表在 const 求值里导出，新增关键字自动进表，写不漏）+ 把 `match_word` 本来就
  要求的**词边界判据**提到入口。`eat_phrase()` 顺手去掉每次调用一次的 `Vec` 堆分配。
  交错 A/B（同机、同窗、两个二进制只差这一个文件、同一条 `rscel check`、每形状 5 轮、取最小值）：
  2M 个 `a` **6186 → 516 ms**、2M 个 `+` **11680 → 373 ms**（debug），
  对应 release **614 → 82** 与 **1310 → 69**；作为对照的 2M 个换行两侧都在噪声内
  （190 → 187 ms），说明差异确实来自被改的那一趟。12 列轮间差全部 ≤ 9.8%，
  过得了本仓库 15% 的复现线。**三种形状的输出逐字未变**（`cmp` 过），生成物零改动 ⇒
  转译比值不受影响。剖析读数、四组单因素撤除与判定等价的回归测试见 `docs/05` P0-12
  与 `docs/06` 实验十。
  **同一把尺子量出的另一条还没修，而且形状更常见**：完全合法的 DSL，其 parse 耗时随字节数
  **二次**增长（每构造一个 `Span` 都要从文件头数一遍换行；release 档 8001 个 cell / 231 KB
  实测 4.75 s），登记在 `docs/05` **P0-13**。本条覆盖的是"超大非空白体量"那一族。
- **`rscel build` 的增量缓存换成两级键：带缓存的冷构建不再串行查一次 `rustc -vV`。**
  条目**根**目录的名字只由「不含版本的那半截身份」索引，所以"根不存在 ⇒ 这次调用从没编过"
  这个判定不必先花一次进程启动（本台单测它自己 med 67.5–74.7ms）；那一次查询改成
  非阻塞地**与编译重叠**跑，编译完再收来写条目。实测（同机、同 flag、四窗交错、中位数，
  判定量 = 带缓存的冷构建相对 `--no-cache` 的差额）：**42.1–62.6ms → 5.9–27.8ms**，
  16/16 配对同号、两个分布不重叠；对照侧是改动前那一份单独建的二进制，两边生成物逐字相同。
  **版本仍然参与逐字节验证**（在 `identity.bin` 的最后一帧）—— 换工具链不可能吃旧产物。
  数据与残差归因见 `docs/05` P2-③b。

## 0.1.0 — 2026-10-11（首个公开版本）

首个可公开使用的版本。语言核心与编译器管线端到端可用，工具链与性能基准都可复现。

### 已达成（有测试与实测支撑）
- 语言核心：`cell` / `receive`（含 `as` 别名与多包 `g.W<n>.key`）/ `exit go with` /
  `die` / `out` / `entry` / `extern rust`（顶层块、Cell 内块、含 DSL 语句的 Rust 块）。
- 5 种 jump 形态全部有语义实现：`jump`（出口转移）、`jump loop`（原地循环）、
  `jump recurse`（子实例 + `return(key -> 别名)`，按 D3 默认内联 await）、
  `jump and`（并行派生，含多目标与 `over |> filter/map/...` + `concurrent_limit` 限流）、
  `jump sync`（等待组 + S4 late binding 解包）。
- `read with` 生成 `Arc::clone`，非 Arc 变量按 §8.1 一次性 `Arc::new` 提升（只共享一份数据）。
- 调用约定：Cell **默认同步 fn**（零 future 状态机），仅透传出现 `.await` 才生成 `async fn`；
  生成物是单个 `.rs` 文件、**零外部依赖**，`rustc` 直接可编译。
- 静态检查 C1–C8 全实现，含契约码 E010–E014、E020、E030–E037、E039–E047、E050、
  E060–E064、E070–E090 与 W001/W002/W060；错误全部带 DSL 行列与修复建议。
- 工具链：`rscel check` / `build [--release|--debug]` / `graph [--mermaid]` /
  `trace [--max-items]` / `edit [--port]`（本地 127.0.0.1 前端编辑器，集成 Cell 拓扑图、
  节点契约详情、trace 时间线回放、一键构建运行、`.rs`/`.map.json` 查看）；
  `.map.json` 源映射 + rustc 错误反映射（RSC-E900 / RSC-E901）；构建增量缓存。
- 测试：`cargo test --workspace` 436 项全绿；`clippy --all-targets -D warnings` 零告警；
  无 `todo!` / `unimplemented!` / `#[ignore]` / 静默降级。

### 已知限制（公开版本必须如实声明）
- **性能**：空闲机器、20× 工作量、21 轮交错复测下，5 个场景对手写基线落在
  **96%–104%**（`loop_sum` 100.39% / `loop_sum_opaque` 96.06% / `pipeline_and` 104.05% /
  `read_share` 107.05% / `async_step` 98.94%）。复现带 ±1.4%~±7.3% 大于门禁余量，
  因此本轮**不给"是否达标"的结论**，只给区间。维护者已裁定：≥97% 为可接受的转译代价，
  99% 是持续优化方向而非硬门槛（`docs/04` 暂不随发布物分发，等空闲窗重测达标后再公开）。
- D2 类型推导对 `extern rust` 顶层 `fn` 的返回类型仍无推导来源，此类样例需要显式
  `as <类型>` 消歧（见 `docs/05` P0）。
- `rscel trace` 是**干跑模拟**，`when` 条件只解释字面量与简单标识符比较，
  不保证与真实执行的数值一致（§16.5 的明示范围）。
- Windows 为主验证平台；MSRV 声明 1.75，但公开 CI 尚未建立。
