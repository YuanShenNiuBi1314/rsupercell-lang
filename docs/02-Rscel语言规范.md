# RScell 语言规范（v0.3）

> **目标读者**：第一次接触 RScell 的工程师。读完本文，应能直接写出能跑通的 `.rscel` 文件并理解每一行背后的内存模型。
>
> **本文结构**：从动机 → 程序骨架 → Cell / receive → exit / die → jump → over / concurrent_limit → read with / Arc → extern rust → out → **所有权模型**（最重要） → entry / main → 类型注解 → 常见错误 → 完整示例 → 快速参考。
>
> **配套阅读**：
> - 内存模型与选型：`docs/00-内存模型与选型报告.md`
> - 选型决策：`docs/01-选型决策记录.md`（S1–S4）

---

## 目录

1. [RScell 是什么、解决什么问题](#1-rscell-是什么解决什么问题)
2. [第一个程序：5 分钟版](#2-第一个程序5-分钟版)
3. [程序骨架：编排层与计算层](#3-程序骨架编排层与计算层)
4. [Cell 与 receive：显式入口契约](#4-cell-与-receive显式入口契约)
5. [exit go with 与 die：唯一出口约束](#5-exit-go-with-与-die唯一出口约束)
6. [jump：拓扑化跳转](#6-jump拓扑化跳转)
7. [over + concurrent_limit：批量并行](#7-over--concurrent_limit批量并行)
8. [read with：只读共享](#8-read_with只读共享)
9. [extern rust：逃逸口](#9-extern-rust逃逸口)
10. [所有权模型：核心难点](#10-所有权模型核心难点)
11. [entry 与 main](#11-entry-与-main)
12. [类型注解与 D2 推导](#12-类型注解与-d2-推导)
13. [常见错误：18 条文档缺陷与裁定](#13-常见错误18-条文档缺陷与裁定)
14. [完整示例：附录 A 走通](#14-完整示例附录-a-走通)
15. [快速参考表](#15-快速参考表)

---

## 1. RScell 是什么、解决什么问题

### 1.1 一句话定位

**RScell 是一门编译到 Rust 的拓扑化业务编排 DSL**：以「Cell（格子）」为业务流程节点，以「函数」为计算实现。源码经前端编译、静态检查后翻译为 Rust 源码，再调用 `rustc` 编译为原生二进制。

### 1.2 为什么需要它

把「业务流程」与「业务计算」拆开，是大型业务系统（订单处理、支付链路、消息路由、审批流……）的常见做法：

- **业务流程**（编排层）：节点 + 跳转 + 消息传递——*结构化*、*可视化*、*可独立演化*。
- **业务计算**（计算层）：真正的算法、IO、类型定义——*性能敏感*、*生态丰富*。

传统做法：用 BPMN 写流程、用 Java/Python 写计算，再用胶水代码对接。问题：

1. **胶水代码本身就要测、要修**，相当于一个分布式系统里又多了一台机器。
2. **业务流程要可视化，但胶水代码没有结构**，断点调试都难。
3. **演进成本高**：加一个分支，要改 4 处（流程图 + 计算层 + 胶水 + 测试）。

RScell 的回答：**把编排层写成强类型 DSL**，编译到原生代码，**没有胶水**。

```
        编排层（RScell 源码）            计算层（Rust 源码）
┌────────────────────────────────┐    ┌────────────────────────────────┐
│  cell order_process;            │    │  extern rust {                │
│    receive(order -> ord);       │    │    fn calc_score(o: &Order)    │
│    jump validate when ...;      │ ─► │      -> Result<...> { ... }   │
│    jump route;                  │    │  }                             │
│    exit go with(...);           │    └────────────────────────────────┘
└────────────────────────────────┘
              │
              ▼
   ┌─────────────────────────┐
   │  rscel build order.rscel │ → cargo run → 可执行二进制
   └─────────────────────────┘
```

### 1.3 两层结构（这是 RScell 最重要的设计）

| 层 | 载体 | 职责 | 语法 |
| --- | --- | --- | --- |
| **编排层** | `cell` | 流程组织：接收参数、跳转、调用、传参、收口 | `cell` / `receive` / `jump` / `exit go with` / `die` / `out` |
| **计算层** | `extern rust` + 普通 Rust 函数 | 真正的业务计算、IO、类型定义 | `extern rust { ... }` 块、顶层 Rust item、Cell 内 `extern rust` 逃逸口 |

**核心约定**：

1. **Cell 保持薄**：Cell 的主要职责是「接收 → 跳转/调用/传参 → 出口」；重逻辑下沉到计算层。
2. **计算层使用 Rust 全部能力**：泛型、trait、crate 生态——零限制。
3. **Cell 内部是 Rust 透传区**，可自由调用 `let`、表达式、`if` 等控制流；但**块的顶层语句仍是 RScell 分派**（详见第 4 章）。

---

## 2. 第一个程序：5 分钟版

复制这段到 `hello.rscel`，然后 `rscel build hello.rscel -o hello.exe --release && ./hello.exe`：

```rscel
// hello.rscel — 最小可运行程序
cell main;
receive();
out("hello, RScell");
exit go with();
```

期望输出：

```
hello, RScell
```

### 2.1 这 3 行做了什么

- `cell main;` — 定义一个名为 `main` 的 Cell。
- `receive();` — 这个 Cell 入口不接收任何数据。
- `out("hello, RScell");` — debug 打印（生成 `println!`）。release 模式在后续批次会删除，目前保留。
- `exit go with();` — 收敛出口：本 Cell 产出空数据包。

### 2.2 编译产物等价于

```rust
fn cell_main() -> Option<RetMain> {
    println!("{}", "hello, RScell");
    return Some(RetMain {});
}
fn main() {
    let _ = __rsc_block_on(async move {
        let _ = cell_main();
    });
}
```

你不需要看 Rust 代码就能用 RScell——但当你想做 Rust 工程师擅长的优化（性能 / FFI / 异步生态）时，**生成代码就是合法 Rust，可以读懂、可以加注释、可以手写 extern rust 块插入**。

---

## 3. 程序骨架：编排层与计算层

### 3.1 一个最小程序的完整形状

```rscel
// === 顶层 Rust item（隐含 extern rust）===
use std::collections::HashMap;
struct Order { id: u64, amount: f64 }

// === 顶层 extern rust 块 ===
extern rust {
    fn fetch_order(id: u64) -> Order { /* ... */ }
    fn send_receipt(order: &Order, msg: &str) { /* ... */ }
}

// === 入口 Cell ===
cell main;
receive();
jump process go with(42 -> id);

// === 编排 Cell ===
cell process;
receive(id: u64);
let order = fetch_order(id);
jump validate when order.amount > 0;
out("invalid order");
die;

cell validate;
receive(order: Order);
send_receipt(&order, "validated");
exit go with(order -> o);

// === 也支持 entry 覆盖默认 main ===
// entry process;
```

### 3.2 顶层可出现的项（§3.3 文法）

按**文档顺序**任意出现：

1. `cell <name>;` — Cell 定义（多 Cell 任意排列）
2. `extern rust [read] { ... };` — 顶层 Rust 逃逸块（暴露类型 / 函数 / use）
3. `entry <cell_name>;` — 指定入口 Cell（可选；缺省取名为 `main` 的 Cell）
4. **顶层 Rust item**（`use` / `struct` / `enum` / `fn` / `trait` / `impl` / `const` / `static` / `type` / `mod`）——等价于隐含的 `extern rust{}`

### 3.3 顶层不能出现的项

- 任何 DSL 关键字（`jump` / `exit go with` / `die` / `out`）作为顶层语句
- `receive` 出现在顶层
- 裸整数、字符串、表达式

→ 顶层必须是「声明 / 入口 / Rust item」三类之一，否则 RSC-E032 报错。

### 3.4 Rust 透传语句的边界（2026-10-12 补，`docs/05` P0-9）

Cell body 里的透传语句以顶层 `;` 结束。**以 `}` 收尾的控制流块语句**（`if` / `for` /
`while` / `loop` / `match`）另有一条闸门，因为语句边界扫描的停止集只认顶层 `;` 和 `{`、
**不认换行**，不区分"延续同一条表达式"和"下一条语句"就会把后一条语句连它的 `;` 一起吞进来：

| 块语句之后 | 归属 | 理由 |
| --- | --- | --- |
| `else` / `else if`（可换行、可被注释隔开，用词法探测） | 同一条语句 | Rust 的 `if/else` 是一条表达式 |
| `.method()` / `?`（紧贴 `}`） | 同一条语句 | 同一个表达式的方法调用 / 试跑传播 |
| 其它任何内容（`let`、`println!`、`exit go with`、下一条 DSL 语句） | **新的一条语句** | 语句就在 `}` 处结束 |
| 紧跟 `}` 的尾随 `;` | 消费掉；且**只在文本以 `}` 收尾时**不计入 `text` | A1 §3.1 规则 3：`if {}` / `match {}` 在 Rust 里可以不带分号成语句；而 `match { .. }.to_string();` 的文本以 `)` 收尾，那是普通表达式语句，分号是语法必需品 |

修复前的行为是"尾部一路扫到下一个顶层 `;`"，实测两种后果（都已进测试）：
`if true { n = 1usize; }` + `println!("m={}", m);` 的生成物少一个 `;`，rustc 报
`expected ';', found keyword return`；而块语句后面紧跟 `exit go with();` 时整条 exit
被吞进块文本，Cell 看起来"没有出口"，`rscel check` 于是报误导的 RSC-E010「分支可达但未收敛」。

这道闸门**只在 Cell body 顶层生效**：块内的 match 分支头 `_ => { .. }`、分支间逗号与
`else` 由 `parse_block_parts` 按 `=>` / `,` 停止词自己分派，那里的尾部 glue 是分支结构的一部分。

### 3.5 透传文本两端的空白裁剪（2026-10-13 补，`docs/05` P0-15）

A1 允许透传区做且只做一件事：裁掉两端空白。裁的是**字节区间**，所以两端各自往中间走，
必须有一道"不许越过彼此"的约束：**整段都是空白时，结果是一段空文本**（`start == end`），
而不是让前导量与尾随量各按整段长度计。修复前它返回反区间，下游切片当场 panic，
实测三个合法形状都走这条路（`check` / `build` / `graph` / `trace` 四个子命令退出码 101）：

| 写法 | 修复前 | 修复后 |
| --- | --- | --- |
| `extern rust{ }`（Cell 内，块内只有一个空白） | panic | 空透传体，与 `extern rust{}` 同形：`check OK`、能编译能跑 |
| `extern rust read{ }` | panic | 同上，`read_only` 仍被识别 |
| `jump b when` 之后只跟空白 | panic | RSC-E010「分支可达但未收敛」，`build` 随之失败（响亮，不静默） |

生成物与既有程序的 `check` 输出**逐字节未变**：14 份不 panic 的 DSL（含 10 份入库）在改前
HEAD 二进制与改后二进制下产出的 `.rs` 与 `.map.json` 逐字节相同、`check` 文本与退出码逐字相同。
另一半结论来自同一把尺子的畸形输入语料（截断 / 单字节改写 / 非法 UTF-8 / 空文件 / 超大字面量
共 2,811 份过 `check`，另 2,830 份分别过 `graph` 与 `trace`）：修复后三个入口**零 panic**，
非法 UTF-8 走既有的退出码 3 并点名文件与原因。数据与复现命令在 `docs/05` P0-15。

### 3.6 块语句里花括号的归属（2026-10-15 补，`docs/05` P0-17）

§3.5.2 的块语句把透传文本与 DSL 语句混排，而**生成物里那一对 `{}` 由哪一层打印**是一条
用户可观察的合约：它决定一份合法 DSL 是 `build` 退 0 还是退 2。

修复前的判据是「块的首段是不是透传文本」，拿它当作「这是块头还是块体」的启发。这个启发
两个方向都会错，因为**块体的首段同样可以是透传文本**（那一段不是 DSL 语句）：

| DSL 写法 | 修复前（实测） | 修复后（实测） |
| --- | --- | --- |
| `if n > 0 { let m = n + 1i64; out(m); }` | 一个 `{` 都不补：`check OK: 1 cells, 0 errors` 退 0，`build` 退 **2**，rustc 报 `expected '{', found keyword 'let'` | `build` 退 **0**，程序打出 `4` |
| `if n > 5 { out(n); } else { let m = n + 1i64; out(m); }` | `if` 那一格配平、`else` 那一格丢 `{` ⇒ 同样退 2 | 退 **0**，打出 `4`（走 `else` 分支） |
| `{ out(n); }`（无块头） | 容器与它唯一的子块**各**补一对 ⇒ `{ { … } }`（编得过，白多一层作用域） | 恰好一对，打出 `3` |
| `match k { 1 => { out(10i64); }, _ => { out(20i64); } }` | `match k ` 之后整格丢 `{` ⇒ rustc 报 `expected one of …, found '1'`、退 2 | 三层各得其所，打出 `20` |

判据改成**结构**而不是内容。`RawBlock` 只有两种出身：

- **容器** = `parse_raw_block` 的返回值，它的每个 `RawBlockPart::Stmt(RustBlock)` 子项都是
  刚跨过源文本里某个 `{` 之后解析出来的 ⇒ 子项是**花括号体**；
- **花括号体** = `parse_block_parts` 的返回值，它的 `Stmt(RustBlock)` 子项只能出自
  `parse_block_part` 的 `OpenBrace` 分支，而那条分支要求块头可分派 ⇒ 子项是**更深一层的容器**。

两者逐层交替，而 Cell body 里那条块语句必定是容器 ⇒ **子块的角色 = 父块角色的反面**，
不必看任何内容。花括号因此由「刚跨过 `{` 的那一层」打印，与 `RawBlock::to_source()`
还原源文本时的归属是同一条口径。

生成物形状的改变**只落在含块语句的程序上**：10 份入库 DSL 一个块语句都没有，两臂
（改前 HEAD 二进制 / 改后二进制）下 `check`、`build` 输出文本、生成物 `.rs`、`.map.json`、
`graph`、`trace` 六路各 10/10 逐字节相同。回归 4 条在
`crates/rscel-gen/tests/gen_smoke.rs`，全是端到端（真 `rustc -O -D warnings` 编过 + 断言
stdout），并各自数「独占一行的 `{` / `}` 各有几行」钉住配平。

### 3.7 块语句的终止性：无块头的 `{ … }` 含无条件出口（2026-11-28 补，`docs/05` P1-19）

§3.6 讲的是花括号归谁打印，这一节讲的是**控制流归谁终止**。一条**无块头**的块语句
（`{ … }`，即 §3.6 那条出身不变式里「容器块的 `parts` 恰好只有一个子块」的形状 —— Rust
意义上的直线代码）如果它花括号体中**任一条顶层语句**是无条件出口
（`exit go with` / `die` / 不带 `when` 的 plain `jump`），那么**整块就是那条出口**：

- 块**内**出口之后还挂语句，或块外出口之后还挂语句 ⇒ **RSC-E010**「出口语句（第 N 条）
  之后还有语句，永远不会执行」，位置钉在那条后续语句自己上（§5.3）；
- 块收尾的 Cell ⇒ 算已收敛，**不**报「分支可达但未收敛」；
- 同一格的 E014 判据（「本 Cell 有没有出口」）也跟着认账，于是 `die;` 与 `{ die; }`
  两种写法在任何形状下的码集都必须逐字相等；
- `rscel-gen` 补兜底 `return Some(Ret_<名> {})` 的那一处**同一条口径** —— 那里不跟着改的话，
  检查放行的合法程序会得到一份永远执行不到的 `return`，而 `docs/05` P1-5 立的是
  「生成物必须零告警」（端到端回归因此一律带 `-D warnings`）。

| DSL 写法 | 改前（2026-10-15 实测，二进制 `fb3bc92c…`） | 改后（同一台机器，二进制 `9b687713…`） |
| --- | --- | --- |
| `out(1i64);` + `{ die; }` 收尾 | `RSC-E010: 分支可达但未收敛（走到 Cell body 末尾）… @ 6:1`、退 **1**（合法程序被误拒） | `check` 退 **0**、`build` 退 **0**、跑出 `1` |
| `{ die; }` + `out(7i64);` + `exit go with();` | `check OK: 1 cells, 0 errors` 退 **0**、`build` 退 **0** 且 exe 照发，只有 rustc 一条 `unreachable_code`（顶层同形是 E010 退 1） | `RSC-E010: 出口语句（第 1 条）之后还有语句，永远不会执行 … @ 6:1`、退 **1**、三件产物一个不落 |
| `die;` / `{ die; }` 各后跟 `jump loop main;` | 顶层那一臂 E010，块里那一臂 **E014**「无法抵达出口的无限 jump loop」——同一件事拿到两条不相干的诊断 | 两臂码集逐字相等（都只有 E010） |
| `out(1i64);` + `{ jump a; }`（转移式出口收尾） | E010「未收敛」退 **1** | 退 **0**、跑出 `5` |
| `out(1i64);` + `{ exit go with(); }` | E010「未收敛」退 **1** | 退 **0**、跑出 `1` |
| `{ exit go with(9i64 -> v); }` | E010「未收敛」退 **1** | `check` 退 **0`、`build` 退 **2**（rustc `E0560: struct RetMain has no field named v`，经 E900 指回 `cell main @ 6:1`）⇒ 本条**不是本节修的范围**，由同族的键集那一半单独立案（`docs/05` P1-20 ③ ⇒ **P1-24**）；**2026-10-19 已落地**：键集扫描面收进块语句之后，这一格是 `check` 退 **0**、`build` 退 **0**、跑出 `1`（见 §6.1 那一段与 `docs/05` P1-24 的关闭记录） |
| `if c { die; }` + `out(1i64);` + `exit go with();` | `check OK` 退 0 | 仍 `check OK` 退 **0**（不许误报） |
| `{ die; out(1i64); }`（出口写在块中间） | E010「未收敛」退 1 | 2026-11-28 起为 E010「出口语句（第 1 条）之后还有语句，永远不会执行」退 **1**，位置落在块内 `out`；不再误报成走到 Cell 末尾 |

**2026-11-28 批次裁定：无块头块按直线代码的源顺序判终止性。** 块内任一无条件出口都终止
本实例，出口之后的语句由第零遍按死代码收费；不再要求它必须是最后一条。这样 `{ die; out(1i64); }`
与顶层 `die; out(1i64);` 拿到同一条 E010，而不会把「已有出口」误读成「走到 Cell 末尾」。
带块头的块（`if c { die; }` / `loop { die; }` / 各臂都发散的 `match`）**仍不算出口**：
`if c { die; }` 不命中时要继续执行，不能凭透传 Rust 文本猜测分支覆盖关系。落到这一格里的
程序仍由既有 RSC-E010 在契约期拦下。**这是批次裁定值、不是既有权威；维护者可覆盖，但不构成
执行前置条件。** 返回键收集那一半已于 2026-10-19 由 P1-24 落地：`Ret_<名>` 的字段表 = 本 Cell
**全部** `exit go with` 的键并集，**含 §3.5.2 块语句里那些**（递归，与 gen 发射块语句的那条
路径同一条口径）。理由不是语义取舍而是机械事实 —— `emit_stmt` 对块递归发射，块里那条 `exit`
照样写 `return Some(Ret_<名> { 键: 实参 })`，字段表少收一条就是 rustc 的 `E0560`；而把缺的
字段补成 `Option<…>` 会改 §6.1 的返回契约、用 `Ret::default()` 填零是 E048 那次裁定明令禁止的
静默降级（D2「绝不猜」同一条红线）。`rscel graph` 列出的每 Cell 输出键读的是同一张表。

**同一条判据还管着两个「给用户看」的面**（2026-10-19 补，`docs/05` P1-38 ①②）：拓扑数据里每个
节点的「终结方式」一列（`terminal`，编辑器 `#node` 那一栏印的就是它）与 `rscel trace` 末尾那句
「`<cell>` 末尾不是出口语句（fallthrough），本实例无返回包」，改前各自对 `body.last()` 再做一次
字面类型判断，于是 `{ exit go with(y -> v); }` 收尾的 Cell 在**同一份输出**里前后矛盾 ——
`outputs` 那一列早就列出了 `v`（P1-24），而「终结方式」写着「末尾非出口，fallthrough」、trace 又
说「本实例无返回包」，可 trace 自己刚画出的那条 Exit step 就带着 `v`。现在两处都读 §5.3/§3.7
那**同一份**判据（`converge::tail_exit()`，返回末尾那条真正终止本实例的出口语句本身）：

| 写法 | 「终结方式」那一列 | `rscel trace` 的说明 |
| --- | --- | --- |
| `exit go with(y -> v);` | `exit go with` | 不发那条 note |
| `{ exit go with(y -> v); }` | `exit go with（块内）` | **不发**那条 note（改前发，与它自己那条 Exit step 矛盾） |
| `{ { exit go with(y -> v); } }` | `exit go with（块内）` | 不发 |
| `{ die; }` | `die（块内）` | 不发（Die step 自己已经写明「本实例销毁、不产出返回包（S3）」） |
| `if c { die; }`（带块头，不算出口） | `（末尾非出口，fallthrough）` | 照旧发（E010 也照本报「分支可达但未收敛」） |
| `{ die; out(y); }`（出口写在块中间） | `die（块内）` | 不发；E010 报块内出口后的死代码 |
| `jump t go with(y -> v);`（无条件 plain，§5.3 认的第三种出口） | `plain` | 不发 |
| `jump t when c go with(y -> v);`（带 `when`，非出口） | `（末尾非出口，fallthrough）` | **发**（改前不发） |
| `jump and t go with(y -> v) group g;`（非出口） | `（末尾非出口，fallthrough）` | **发**；E010 从**退 0** 变退 **1**（改前整程序零诊断） |
| `jump recurse t … group g;`（非出口，D3 内联 await） | `（末尾非出口，fallthrough）` | **发**；同上，改前退 **0** |
| `jump loop 本 Cell when c go with(y -> v);`（带 `when` 的自跳回边，非出口） | `（末尾非出口，fallthrough）` | 发（E010 照旧报未收敛） |
| `jump loop 本 Cell go with(y -> v);`（无条件自跳，非出口） | `（末尾非出口，fallthrough）` | 发（那一格由 **E014** 管，不是 E010；跨 Cell 的 loop 另有 E011） |

「（块内）」这一处后缀是**出处标注**而不是第二种出口：词形沿用 mermaid 边标签里早就有的「块内」。
⚠ 取证的姿势：`terminal` 那一列**不在** `rscel graph` 的文本报告里（那份报告只有 §16.4 的
`入口: …` 与每格 `⇩/⇧` 两列），它只经 `POST /api/graph` 的 JSON 出给编辑器 —— 拿
`rscel graph … | grep fallthrough` 去量这一列会两臂都数到 0，从而把「缺陷存在」读成「零位移」
（`docs/12` **L-25**）。
**上面那张表里 `jump` 那六格是同日由批次裁定并落地的另一半**（`docs/05` **P1-40**，2026-10-19）：
末尾那条**不终止本实例**的 `jump` 以前在三个面上各说各话 —— 图上印它自己的 kind（读起来像出口）、
trace 那句「本实例无返回包」**不发**、而收敛检查自己**两遍不同判**：CFG 第二遍把无条件
`recurse` / `and` 当合法终点（`check` 退 **0**），E014 那一判又把带 `when` 的它们算进「有出口」
（`jump loop 本 Cell; jump and t when c …;` 这种一个出口都没有的程序整份零诊断）。裁定口径是
**§5.3 与 §7 那张「是否出口」表一侧**：`loop` / `recurse` / `and` / 带 `when` 的 plain 都不是出口，
所以三个面从此读同一份 `converge::tail_exit()`，收费方向只有 E010 / E014 这两条既有码，**没有新码值**。
kind 没有丢 —— 它一直挂在**出边**的 `kind` 上（编辑器点边跳源码那条路径），这一列只回答「怎么终结」。

形状判据落在 `rscel_parser::RawBlock::headless_body()`（parser 只交形状、不判语义，A7），
两个消费方各写自己的语义那半（gen 不许依赖 check）。生成物侧的可见改变只落在**含无块头块
语句**的程序上：10 份入库 DSL 一个块语句都没有，两臂下 `check`、`build` 输出文本、生成物
`.rs`、`.map.json`、`graph`、`trace` 六路各 10/10 逐字节相同。回归 12 条：
`crates/rscel-parser/tests/passthrough.rs` 1 条（形状判据，含 `if` / `else` 链 / `match`
三种负面）、`crates/rscel-check/tests/converge_test.rs` 7 条、
`crates/rscel-gen/tests/gen_smoke.rs` 2 条（含 §3.6 那批欠下的 `{ die; }` 端到端：真
`rustc -O -D warnings` 编过 + 跑出 `3` + 断言块后没有兜底 `return`）、
`crates/rscel-cli/tests/cli_smoke.rs` 2 条（真 build 真跑、退出码与三件产物落点）。

---

## 4. Cell 与 receive：显式入口契约

### 4.1 Cell 是什么

**Cell 是一等函数**（first-class function）。它有一个入口（`receive`）、一段 body（编排 + 计算）、一个出口（`exit go with` / `die`）。

```rscel
cell <name>;
receive(<keys>) [as (<aliases>)];
<body statements>;
exit go with(<outputs>);   // 或 die;
```

### 4.2 receive：声明入口契约

```rscel
cell calc;
receive(a, b, c) as (x, y, z);
```

- `<keys>`：外部通过 `go with` / `read with` 送进来的**传输键名**。
- `as (<aliases>)`：本 Cell 内部使用的**本地别名**（如果省略，alias = 键名）。
- 数量必须相等（parser 层不强制，留给 C1 契约检查报 RSC-E042）。

### 4.3 类型注解

每个键可带 Rust 类型（**S2 类型化调用约定要求类型在编译期确定**）：

```rscel
cell fact;
receive(n: i64, acc: i64) as (cur, sum);
```

| 形式 | 语义 |
| --- | --- |
| `n` | 裸键名，alias = 键名 |
| `n: i64` | 带类型注解的键 |
| `as (cur)` | 别名 cur（与 `n` 等价的语义） |
| `as (cur: i64)` | 别名 + 类型注解（文档不一致，文档冲突，详见 §13） |

### 4.4 接收端的语义

- **选择性接收**：没写在 `receive` 里的键，即使上游传了，本 Cell 也看不见——`Packet` 销毁时丢弃。
- **未在 receive 的键不能访问**：报 RSC-E042。
- **let 不能遮蔽别名**：报 RSC-E070。
- **POD 类型（i64/u64/f64/bool/...）是 Copy**：可被多个 `go with` 反复使用（详见 §10）。

### 4.5 完整示例

```rscel
// receive 与 body 与 exit 三段式
cell order_handler;
receive(order_id: u64, retry_count: u32) as (oid, retry);
let order = fetch_order(oid);
if retry > 3 {
    out("too many retries for ", oid);
    die;
}
jump fulfill when order.amount > 0;
jump refund when order.amount <= 0;
die;  // unreachable，但 rscel-check C2 收敛检查负责，这里只是兜底

cell fulfill;
receive(o: Order);
send_receipt(&o, "fulfilling");
exit go with(o -> order);

cell refund;
receive(o: Order);
send_receipt(&o, "refunding");
exit go with(o -> order);
```

---

## 5. exit go with 与 die：唯一出口约束

### 5.1 exit go with：正常收敛出口

```rscel
exit go with(result -> k1, msg -> k2);
```

- 本 Cell 结束，**产出**一个返回包（包含 `k1, k2` 等键值对）。
- 键名可以省略——简写 `exit go with(result);` 等价于 `exit go with(result -> result);`。
- 表达式是 Rust 文本透传。
- 非简单标识符表达式必须显式写 `-> 键名`。CLI 在契约期报 `RSC-E040`；直接调用
  `rscel_gen::generate()` 绕过 check 时，生成器同样拒绝这种实参，返回只含
  `compile_error!` 与空 `main` 的源码以及空映射表，不猜 `_0` 字段名。

### 5.2 die：终止出口

```rscel
die;
```

- 本 Cell 销毁，**不产出任何返回包**——本 Cell 的本地变量、receive 别名全部 drop。
- `Packet` 销毁，未被消费的多包 receive 键缺失。

### 5.3 唯一出口约束（CF2 收敛检查）

**每个 Cell 的所有可达路径必须收敛到恰好一个出口**（`jump` / `exit go with` / `die`）。隐式"主路径坠落到 die"也算合法：

```rscel
cell branch;
receive(cond: bool);
jump a when cond;
jump b when !cond;
die;  // ← 显式兜底，rscel-check C2 验证所有路径已收敛
```

缺兜底的死路代码会被 RSC-E010 报错："分支可达但未收敛"。

**上面括号里那个 `jump` 只指「无条件 plain `jump`」**（2026-10-19 补，`docs/05` P1-40，判据与
§7 那张「是否出口」表同一条）：`jump loop` / `jump recurse` / `jump and` 以及**带 `when` 的**
plain `jump` 都不把本实例交出去 —— recurse 按 D3 默认内联 await 等回来继续往下，`and` 并行派生
之后本实例也继续，带 `when` 的那一种在条件不成立时照旧往下走。所以它们写在 Cell 末尾**不算**
收敛：末尾是它们 ⇒ RSC-E010；如果 Cell 里除了无条件 `jump loop` 回边再没有别的出口 ⇒ RSC-E014。
`jump and` / `jump recurse` 是合法语句，只是**写完要继续走到一条真出口**（常见的合法收尾是
`jump sync <g>;` + `exit go with(…);`，见 §6.3 / §6.4 与附录 A.2）。

**块语句算不算那条出口**（2026-11-28 补，`docs/05` P1-19，形状与实测见 §3.7）：无块头的
`{ … }` 是直线代码，花括号体中任一无条件出口都使**整块成为那条出口**。出口之后还有语句时，
无论语句在块内还是块外，都按「出口语句之后还有语句」收费（RSC-E010，位置落在后续语句
自己身上），与顶层同形同判。带块头的块（`if c { die; }` / `loop { die; }` / `match`）
今天一律**不**算出口：`if c { die; }` 不命中时要继续执行，不能凭透传 Rust 文本猜测分支覆盖
关系。`exit` 的**返回键集**收全部块语句里那些（两侧同批改），所以不终止的块内 `exit` 仍有
字段可构造；收敛性与返回键集是两个不相干的问题。

### 5.4 out：debug 打印（不是出口）

```rscel
out("processing ", order_id);
out(x);           // 单参
out(a, b, c);     // 多参
```

- `out` 是 debug 打印（生成 `println!`），**不影响收敛检查**。
- release 模式在后续批次会删除 `out`，目前保留。

---

## 6. jump：拓扑化跳转

这是 RScell 最核心的语句。`jump` 有 **5 种形态**，每种语义不同：

| 形态 | 新建实例 | async 任务 | 跨边界 | Packet | 同步/出口 |
| --- | --- | --- | --- | --- | --- |
| `jump T` | ✅ | ❌（plain） | ✅ | ✅ | 同步出口 |
| `jump loop T` | ❌ | ❌ | ❌ | ❌ | 非出口 |
| `jump recurse T` | ✅ | ❌（默认内联 await） | ✅ | ✅ | 非出口 |
| `jump and T1, T2` | ✅ | ✅（真并行） | ✅ | ✅ | 非出口 |
| `jump sync G` | ❌ | ❌ | ❌ | ❌ | 非出口 |

### 6.1 形态 ①：`jump`（普通串行，互斥分支）

```rscel
cell entry;
receive(val: i64);
jump odd when val % 2 == 1 go with(val -> v);
jump even when val % 2 == 0 go with(val -> v);
die;
```

- **目标 Cell 收到 Packet 后启动新实例**；当前实例终止。
- **多条 jump 互斥**：命中一条则其余不执行（按 `when` 顺序判断）。
- `when <expr>` 是命中条件（透传 Rust 表达式）。
- `go with(<args>)` 按 key → 目标 receive 位置传参。
- `die` 是兜底分支出界。

**`when` 缺省 = 永远命中**（用 True）：无条件的 `jump` 100% 触发。

**契约期拦住的一条边界（`docs/05` P1-10，2026-10-13 裁定取「契约期拒绝」）**：上面那个样例能成立，是因为 `entry` 自己
**没有** `exit go with`（三条 jump 都不命中就 `die`）。如果本 Cell 的出口**带键**
（`exit go with(x -> v)`），而体内有一条**带 `when` 的 plain jump**，那么「命中即转移」
这条路径永远走不到那条 exit，也就没有任何值可以交回 `v`。实现不发明值，所以这一格现在是
**RSC-E048 契约期错误**：`check` / `build` / `graph` / `trace` 四个入口都点名交不出的那几个键，
`build` 停在 check 之后（退出码 1），`.rs` / `.map.json` / `.exe` 三者都不产出。
2026-10-14 之前的行为是 `check OK` 放行、由 rustc 在生成物里报
`E0063: missing field`（反映射 `RSC-E900` 会把位置打回 `cell <名> @ 那一行`）——
那一条仍然能复现，只是不再等到 rustc 才说。三种改法：
① 本 Cell 不需要返回值 ⇒ 出口写成 `exit go with();`；
② 需要返回值 ⇒ 把那条 jump 改成 `jump recurse <T> … return(<键> -> <别名>) group <g>;` +
   `jump sync <g>;`（recurse 不是出口，命中后仍会走到 exit）；
③ 让那一支走 `die`（交的是 `None`，不是编造的值）。
**不**用 `Ret::default()` 兜 —— 那等于把零值当成真算出来的结果交给 `jump and` 的结果槽。
判据看的是「本 Cell 的返回结构体有没有字段」，所以 `exit go with(x)`（§9.1 由表达式推出键 `x`）
同样收费；§3.5.2 的块语句里嵌套那条 jump 也照拦（同一条发射路径）。

**「返回结构体有哪些字段」这一问从哪些 `exit` 收**（2026-10-19 补，`docs/05` P1-24）：
本 Cell 的返回键集 = **全部** `exit go with` 的键并集，**写在 §3.5.2 块语句里那些一样算**（递归，
与生成器发射块语句的那条路径同一条口径；`rscel graph` 列出的每 Cell 输出键读同一张表）。
于是上面那条 E048 判据也认块里那条出口：`jump side when n > 0;` + `{ exit go with(9i64 -> v); }`
收尾，今天照样 **RSC-E048**（改前那一格 `check OK` 退 **0**、`build` 退 **2**，收费的是 rustc
`E0560: struct RetMain has no field named v`）。而「只写在块里的那条出口」本身从此是合法形状：
`{ exit go with(9i64 -> v); }` 收尾的 Cell `check` 退 **0**、`build` 退 **0**，父侧按
`receive(g1.W1.v)` 读它也读得到（改前父侧那一格被 **RSC-E044**「子 Cell 输出键集 = []」拒掉）。
**终止性另有一问**，判据没跟着放宽：见 §3.7 与 §5.3。

**并集既然是"并集"，各条出口交的键集就必须相同**（2026-10-19 补，`docs/05` P1-37 ⇒
**RSC-E055**）：并集是字段表，而每一条 `exit` 发射的是 `return Some(Ret_<名> { 自己那几个键 })`
⇒ 一个 Cell 里只要存在两条键集不等的 `exit`，就必然有至少一句 `return` 交不齐字段。今天这一形
在契约期退 **1**、**逐条**点名（本条交回什么、并集是什么、缺的键由第几行那条 `exit` 供），改前
是 `check OK` 退 **0** 加 `build` 退 **2**（两条 rustc `error[E0063]: missing field`，
`v` 与 `w` 各一条）。空实参表 `exit go with()` 算**合法键集 ∅**、不参与是"跳过"，所以它与
非空并集相遇时同样收费。两条反面闸门：键集相同的两条出口照旧合法（`docs/05` P1-24 那批放行的
那一族不许被新码收回去），跨 Cell 的键集不同与字段表无关（`Ret_<名>` 本来一个 Cell 一份）。

**多目标那一格（`docs/05` P1-6，2026-10-13 裁定取「契约期拒绝」，2026-10-15 落地）**：文法把 `jump`
的目标位写成 `<目标列表>`（§6.6），于是 `jump a, b go with(…);` 写得出来，但 plain 是**转移式**
出口——命中即终止本实例，一个实例去不了两个地方，"依次跳两个"在这种语义下不存在。
这一格现在是 **RSC-E049 契约期错误**：`check` / `build` / `graph` / `trace` 四个入口都点名全部目标，
`build` 停在 check 之后（退出码 1），`.rs` / `.map.json` / `.exe` 三者都不产出。
2026-10-15 之前的行为是 `check OK: 3 cells, 0 errors` + `build` 成功 + **除第一个目标之外全部静默丢弃**
（实测程序只输出 `1`，`cell b` 一次都没执行；`fn cell_b` 自 commit `44c7df0` 起照常发射，只是没有调用点）。
两种改法：**① 依次进入** ⇒ 写成一条 jump 链，`jump a go with(…);` 而 `cell a` 在收敛前再
`jump b go with(…);`；**② 同时派生** ⇒ `jump and a, b go with(…) group <g>;` + `jump sync <g>;`
（§6.4，多目标**不带** `over` 是合法形状，实测 `x1= 17  x2= 27`）。
`jump loop a, b` 不在这一条之内（那是 E011：loop 的目标必须是当前 Cell）。
§3.5.2 块语句里嵌套的 plain jump 同判（`emit_stmt` 递归走同一条发射路径）。
**同根的那一格也已拦下**：`jump recurse a, b return(v -> r) group g;` 从 2026-10-16 起是
**RSC-E052 契约期错误**（`docs/05` P1-16；此前它是 `check OK` + 只对第一个目标发射，实测输出 `r= 1`，
详见 §6.3 与 §15.2 那一行）。

### 6.2 形态 ②：`jump loop`（原地迭代循环）

```rscel
cell fact;
receive(n: i64, acc: i64) as (cur, sum);
jump loop fact when cur > 1 go with(cur - 1 -> n, sum * cur -> acc);
exit go with(sum -> result);
```

- **目标必须为当前 Cell 自身**（rscel-check C1 验证）——否则报 RSC-E011。
- 原地复用实例：回到本 Cell 开头重新执行；不新建实例、不跨边界、无 Packet。
- 实参按位置刷新 `receive` 列表，**不使用键名**（§9.2 例外）——按位置对应，个数必须等于 receive 键数（否则 RSC-E041）。
- 不是出口：必须存在另一分支最终 `exit` / `die`，否则 RSC-E014（无限无出口循环）。

**关键细节**：jump loop 的循环变量（如 `cur - 1`）必须 `let`-rebind 出去，或直接来自入边实参。**不能写成 `jump loop fact when cur > 1 go with(cur - 1 -> n);`**——变量名解析问题。详见 §13。

### 6.3 形态 ③：`jump recurse`（真递归）

```rscel
cell fact;
receive(n: i64);
let mut sub_result: Option<i64> = None;
jump recurse fact when n > 1 go with(n - 1 -> n) return(res -> sub_result) group r1;
jump sync r1;
let result = n * sub_result.unwrap_or(1);
exit go with(result -> product);
```

- 生成全新子实例，父实例 `await` 子实例完成。
- `go with(...)` 同 plain jump。
- `return(<key> -> <alias>)`：子实例返回包中的 `key` 映射到父变量 `alias`。
- `group <name>`：该 jump 创建名为 `name` 的 group，子实例归入该 group。
- **D3 裁定**：默认内联 await，仅当下一条不是紧邻 `jump sync` 时才 spawn（§3.5.2 块语句里那条 `jump recurse` 走**内联**：它在顶层没有"下一条"可判，2026-10-15 `docs/05` P0-16 落地并钉了测试——改前那一格 release 档实际走成了 spawn，于是 `return(a -> 别名)` 的别名从没被赋值、程序交出静默错值）——见 §10 性能模型。
- 不是出口：后续继续执行，最终 `exit` / `die`。
- **目标只能一个**（多目标 → **RSC-E052**，`docs/05` P1-16，2026-10-16 落地）：这一条派生的是
  **一个**子实例，`return(<键> -> <别名>)` 把它的返回包写进父侧那**一个**别名；写两个目标就是
  "同一个别名被写两次"，谁赢本节从未定义，而 gen 只取 `targets.first()`。
  2026-10-16 之前的实测（`target/scratch/batch-mt/m3_recurse.rscel`）：`check OK: 3 cells, 0 errors`
  ⇒ `build` 成功 ⇒ 程序只输出 `r= 1`，`--debug` 埋点里只有 `cell a spawn` / `cell a exit`，
  `struct RetB` 与 `fn cell_b()` 发射了却没有调用点 —— 除第一个目标之外全部**静默丢弃**。
  两种改法：**① 要两个子结果** ⇒ 拆成两条单目标 recurse，各带自己的别名与 group
  （`let mut r1: Option<i64> = None; jump recurse a return(v -> r1) group g1; jump sync g1;`
  再对 `b` 来一条）；**② 要一次派生一批、按槽位取回** ⇒ `jump and a, b go with(…) group <g>;`
  + `jump sync <g>;`（§6.4，多目标**不带** `over` 是合法形状，`g.W1` = 第一个目标、
  `g.W2` = 第二个，实测 `x1= 17  x2= 27`）。
  §3.5.2 块语句里嵌套那条 recurse 同判（C1 的全部 jump 规则共走 `collect_block_jumps`）。

### 6.4 形态 ④：`jump and`（并行派生）

```rscel
cell parent;
receive(g1.W1.A, g1.W2.A) as (a1, a2);
jump and worker1, worker2 when true go with(0 -> x) group g1;
jump sync g1;
out("worker1 returned ", a1, ", worker2 returned ", a2);
exit go with();

cell worker1;
receive(x: i64);
let result = x * 2;
exit go with(result -> A);

cell worker2;
receive(x: i64);
let result = x + 100;
exit go with(result -> A);
```

- 创建多个子实例，全部归入 group `<name>`。
- **多目标不许同时带 `over`**（`docs/05` P3，2026-10-13 与 P1-6 同一次裁定，2026-10-15 落地）：
  `over` 是"集合每个元素派生一个实例"，多目标是"每个目标各一个子组"，两种编号怎么对齐 §7 从未定义
  ⇒ 这一格是 **RSC-E051 契约期错误**。需要批量就拆成两条 `jump and <单个目标> … over …`、各带自己的
  group；不需要批量就去掉 `over`（上面那个样例正是这一种，`worker1, worker2` 各一个实例）。
  改前实测（`items` 三个元素）：`check OK` + `build` 成功 + 运行输出 `x1= 17  x2= 0`，
  其中 `x2` 是**不存在那一格的默认值**，而 `worker2` 真算出的 27 没人读——详见 §7.1 第 1 条。
- **单目标带 `over` 的多包 receive 槽位越界是运行期错误**（2026-11-28，`docs/05` P1-30）：
  集合长度是 Rust 表达式，`check` 与 `build` 都不据此拒绝；`jump sync` 后若 `<group>.W<n>` 超出实际
  元素数，生成物 panic `S004: <group>.W<n> 超出组 <group> 的实际元素数 <m>`，用户程序按 Rust 约定
  退出 **101**。槽位内子实例 die 仍 panic `S003`，两种失败都不再伪造类型默认值。
- `jump sync <name>`：等待该 group 全部子实例完成。
- 子实例返回包自动命名为 `<group>.W1`、`<group>.W2`、...（按入组顺序）。
- **多源场景的 receive 必须用包限定**：`receive(g1.W1.A, g1.W2.A)`——否则 RSC-E043。
- 父侧需 D3 依赖检查（批 3C 实现）。

### 6.5 形态 ⑤：`jump sync`（等待 group 完成）

```rscel
jump and w1, w2 go with() group g;
jump sync g;  // 等待 g 完成
// 后续可访问 g.W1.<key>, g.W2.<key>
```

- 等待 group `<name>` 全部子实例完成。
- 必须有同名 group 在本 Cell 中通过 `jump and ... group <name>` 创建。
- 同一 group 只能 sync 一次（否则 RSC-E035）。
- **多包键有两种读法，是同一个槽位的两种拼写**（2026-10-19 落地，`docs/05` P1-22）：`as` 给的
  别名，或上面那行注释承诺的**点号全路径** `g.W1.<key>`。后者要**照声明逐字写**（`g1.W1.A`，
  不认 `g1 . W1 . A` 那种带空格的写法），两种拼发都重写成同一个 `v_<序号>`。
  改前这一行注释从来没有能编过的例子：gen 的 `rewrite` 只把**末段** `A` 换成 `v_a`，剩下的
  `g1.W1.` 前缀原样进 Rust ⇒ `check OK` 退 **0**、`build` 退 **2**（rustc
  `E0425: cannot find value \`g1\``）。两个后果一起修掉了：
  - 点号读法按**整串**匹配，所以 `g1.W1.A.len()` 只换前三段、后面照旧是真 Rust 的方法链；
  - 整串不命中时，排在 `.` 之后的那一段**不**再单独当别名换掉 —— 那是字段访问，
    换了就凭空造出一个不存在的字段（改前 `r.start` ⇒ `r.v_a`，rustc `E0609: no field \`v_a\``）。
- **两种拼写受同一条作用域判据约束**（2026-10-19 落地，`docs/05` P1-36）：块里 `jump sync`
  绑定、块外按点号全路径读，与块外读 `as` 别名报的是同一条 **RSC-E053**（退 **1**、三件产物
  一个不落）。改前那一格是 `check OK` 退 **0** + `build` 退 **2**（rustc
  `E0425: cannot find value \`v_a\``），因为引用识别那份与 C4 共用的词法扫描把 `.` 之后的
  标识符按字段处理（§15.2 那一行写明它偏向漏报）；现在点号那一拼由 `contracts.rs` 单独扫一遍
  （**不**动 `read_idents`，所以 C4 的判定面一字未改），认的正是上面那句「照声明逐字写的整串」：
  `ret.A` 这种排在 `.` 之后的字段访问、`g1 . W1 . A` 这种带空格的写法、字符串与注释里的内容，
  全都**不**算读取 —— 与 gen 的 `rewrite` 换掉的那些位置逐字同源。
- **"创建"与"sync"之间是一条作用域规则**（2026-10-15 补，`docs/05` P1-18）。组句柄在生成物里
  是**创建它那一层块的局部变量**，所以这两条判据看的都是「站在这条 `jump sync` 的位置上能
  看见什么」，而不是「本 Cell 里有没有写过」：

| 形状 | 判定 | 为什么 |
| --- | --- | --- |
| 创建者在顶层、`jump sync` 在块里 | 合法 | 句柄在外层绑定，块里读得到；实测子实例真被等到 |
| 创建者与 `jump sync` **都在同一个块里**、创建者排在前面 | 合法 | 同一层作用域；生成物把 `wait()` 发在那一层块里（P1-18 修前这一格整条 sync 被换成一行注释、子实例一个都没跑） |
| 创建者在**另一个**块里（兄弟块，或块里创建、顶层 sync） | **RSC-E035** | 句柄出了那一层块就没了，所以这一格引用的根本不是那个句柄。诊断自 2026-10-16 起点名真理由（"创建在别的块里"），不再说"未在本 Cell 创建"——本 Cell 明明创建了它，那句话会把用户引向"再补一条创建"这个错方向（`docs/05` P1-18 复现 B / P1-20 同一批裁定） |

「排在前面」也包括：同一个块里两条 `jump sync <g>` ⇒ 第二条报**已 sync 过**（§5.5），
创建者排在那条 sync 之后 ⇒ 报**未创建**。块里那条 sync 的槽位键名校验（E035/E043/E044）
与顶层同判：gen 对块语句是递归发射的，check 的扫描面也必须递归。

- **§3.5.2 块语句就是 group 与多包 receive 别名的绑定作用域**（2026-10-16 补，`docs/05` P1-20）。
  于是这三件事各自成立、互不牵连：

| 判据 | 看多大一片 | 后果 |
| --- | --- | --- |
| `receive(g1.W1.A)` 这个**包名形状**在本 Cell 有没有出处（RSC-E044 第 1 步） | 整个 Cell，**块里创建的组一样算数** | 改前只扫顶层 ⇒ 块里创建的组连形状都判非法，实测 `本 Cell 创建的 group = []` 退 1，而同一形状写在顶层 `check OK` + 跑出 `A= 2` |
| 这条 `jump sync` **引用得到**哪个创建者（E035 + E044 第 2 步的槽位→子 Cell） | 这条 sync 自己的作用域（同层兄弟 + 外层，且排在它之前） | 兄弟块里那个同名 group 会给另一张目标表，所以键名校验也按这一处看得见的创建者来判 |
| 别名 `a` 在生成物里**绑定**于哪一层 | `jump sync g1` 所在的那一层块 | 越界读（块外引用同一个别名，或同块里排在 sync 之前的引用）自 2026-10-16 起由 **RSC-E053** 在契约期点名（`docs/05` P1-21）：诊断给出引用位置与那条 sync 的位置、两种改法；此前这一格交的是 rustc 的词法错误 E0425，反映射点名 DSL 行 |

  无注解的多包键（`receive(g1.W1.A) as (a)`，不写 `: i64`）的类型来自块里那条
  `jump and … group g1` 的目标 Cell 的出口契约 —— D2 那张 `group → 目标 Cell` 表同样
  递归走进块语句，否则这一格会落到「推不出就要求注解」那句报错上（D2 不猜类型，见 §12.2）。

  **同一条判据也用在普通入边实参上**（2026-10-16 补，`docs/05` P1-23）：块里那条
  `jump w go with(7i64 -> x)` 是 `cell w` 的键 `x` 的一条入边，`x` 没有注解时类型照样要
  从它推出来。改前 gen 那张传播表只扫顶层 ⇒ 合法程序被要求补注解（实测 `check OK` 退 0、
  `build` 退 **2** 报 `cell \`w\` 的 receive 键 \`x\`（别名 \`x\`）无法确定类型`），
  而同一形状写在顶层两臂都是退 **0** + 跑出 `w got= 7` —— 差的从来只是扫描面。
  反过来，`jump loop` 那一支的身份没变：它是原地刷新（§9.2），不是跨 Cell 入边，
  所以块里那条 `jump loop` 不给任何键供类型。

  **同一条判据还用在实参的右值绑定上**（2026-10-16 补，`docs/05` P1-27 ①）：D2 规则 6
  （Cell 内 `let` 绑定的右值递归）扫的也是块语句**里**那些 `let`。于是
  `if n > 0 { let v = 7i64; jump w go with(v -> x); }` 推得出 `w.x: i64` —— 改前这一格
  `check OK` 退 0 而 `build` 退 **2** 报「`cell \`w\` 的 receive 键 \`x\`（别名 \`x\`）无法确定类型`」，
  而同一形状把 `let v` 搬到顶层两臂都是退 **0** + 跑出 `w got= 7`：差的从来只是扫描面，
  不是语义。两条边界按「绝不猜」划，不按 Rust 的遮蔽规则划：
  - **同名而写法不同的多个块内绑定**（两个平级块各写一个 `let v = …`）⇒ 一律不采纳，
    照旧要求注解（猜第一个等于凭空造类型）。逐字同写法的多个块内绑定不存在这种歧义，采纳。
  - **顶层与块里同名** ⇒ 仍交回今天的那个答案（源文本顺序里第一个同名顶层 `let`）。
    `resolve_in` 手上没有引用位置，判不出实参真正取用的是被遮蔽的那一个还是顶层那一个，
    这一格的位置感知裁决另立一轮（`docs/05` P1-27 ②）。
    〔2026-10-17 起这一条被下面 (a) 那一段的**位置裁决**替掉了，保留原文只为记账。〕
  **同一条判据也用在实参那个名字的注解上**（2026-10-16 补，`docs/05` P1-27 ② (b)）：块里那条
  **带注解**的 `let v: Vec<i64> = …`，其注解同样进 D2 规则 1。注解与右值同性质 —— 都是用户已经
  写下的权威事实，而块语句是逐字发射进生成物的，所以
  `if n > 0 { let v: Vec<i64> = (1..=3i64).collect(); jump w go with(v -> x); }` 推得出
  `w.x: Vec<i64>`。改前这一格 `check OK` 退 0 而 `build` 退 **2** 报「无法确定类型」：右值
  `collect()` 规则 5 推不出，唯一能救它的注解被扫描面挡住；同一条 `let` 搬到顶层两臂都退 **0**
  跑出 `len= 3`。同一口径覆盖嵌套两层的块、`match` 分支体、`let mut` 形式，以及 D6 允许的
  **块内** `extern rust{}`（那一层里的 `let` 也是本 Cell 的局部绑定）。两条边界与上面右值那一支
  逐字同源：同名而**注解不同**的多个块内绑定一律不采纳；顶层绑了同一个名字（**带不带注解都算**）
  就交回顶层那个答案，块内注解不去顶替一个可能被遮蔽的绑定 —— 位置感知的裁决仍是 P1-27 ② (a)。
  〔2026-10-17 起这两条边界同样被下面 (a) 那一段替掉了，保留原文只为记账。〕
  仍只扫顶层的是**块里那个 `extern rust` `fn` 的签名**（规则 4，`cell_fn_returns`）：实测
  `if n > 0 { extern rust{ fn helper() -> i64 { 7 } } jump w go with(helper() -> x); }` 两臂都退 **2**
  报「无法确定类型」，另立 P1-27 ② (c)。它与本条不是一处：那个 `fn` 的登记带**歧义合并**语义，
  而块内 `fn` 按 Rust 词法作用域是**遮蔽**而不是"另一个同名声明"，直接加一圈递归会把今天给出
  （错）答案的一格从 rustc `E0308` 换成 D2「要求注解」，不是严格加性。
  〔2026-10-17 起 P1-27 ② (c) 已落地：这一格现在退 **0** 并跑出 `w got= 7`。规则 4 与规则 1/6
    共用**同一条**可见片段链，裁定值取**遮蔽**（内层赢、引用点在块外时仍走外层那个），而
    "直接加一圈递归"那个顾虑由两级查表化解 —— 位置那一级答不出时回落到"本 Cell 顶层不看位置"
    那一级（Rust 的 item 提升），所以不是严格加性的担心没有成真。上面这段是 (b) 那批的当时判断，
    保留原文只为记账；四个细则见 §12.1。〕

  **同名绑定按引用位置裁，不再交回顶层**（2026-10-17 补，`docs/05` P1-27 ② (a)）：上面两段
  留下的那两条保守边界（"顶层与块里同名就交回顶层"、"多个块内绑定写法不同就不采纳"）现在都
  由**引用点的位置**裁掉，判据就是 Rust 的词法作用域，没有新口径：
  - **内层遮蔽外层**：引用点写在块里 ⇒ 取块里那条绑定；写在块外 ⇒ 块里的绑定**不可见**
    （已闭合的花括号不往外漏）。于是同一份 Cell 里的两个引用点可以各取一个同名绑定、
    给两条入边签下**不同**的类型（`let v = "s".to_string();` 在顶层、
    `if c { let v = 7i64; jump w go with(v -> x); } jump u go with(v -> y);` ⇒ `w.x: i64`、
    `u.y: String`）。改前这一格给两条边签同一个 `String`，块里那条撞 rustc `E0308`。
  - **同层靠后遮蔽靠前**：一层里出现多条同名 `let` 时取**最后**那一条（改前取第一条，与 Rust 相反）。
  - **注解与右值不再是两次独立查找**：先按位置定出"哪一条绑定算数"，再看它自己写没写注解
    （写了用注解 = 规则 1，没写递归它的右值 = 规则 6）。改前"注解全局先于右值"会让**外层**那条
    带注解的绑定顶替引用点真正取用的**内层**无注解绑定。反过来同样成立：内层那条绑定自己推不出时，
    **不许**拿外层的注解去救（照旧要求注解）。
  - **右值递归站在它自己那条 `let` 的位置上**：`{ let a = v; let v = 7i64; jump w go with(a -> x); }`
    里 `a` 的右值 `v` 在那一处还没生效（Rust 会报 `E0425`）⇒ `w.x` 推不出、要求注解，
    而不是拿后面那条 `let v` 当答案。
  顺带抹平一处不对称：`extern rust{}` 里的 `let` **右值**现在也算本层绑定（改前只有**注解**那一支认它，
  顶层与块内都一样），因为生成器把那一段直接写进 Cell 函数体、**不补花括号**。
  **代价（写进契约）**：两条入边给同一个无注解键推出**不同**类型时（两个平级块各绑一个同名 `let`、
  各发一条边），契约期没有"同一个键收到两种类型"这条规则 ⇒ 源文本顺序里第一条边签下槽位类型，
  第二条边撞 rustc `E0308`（改前停在 D2 那句"无法确定类型"，两臂都退 **2**，只是说话的人换了）。
  这一格另立 `docs/05` P1-28。

### 6.6 段顺序与语法

`jump` 语句按以下段序解析（固定）：

```
jump [loop|recurse|and] <targets>
     [when <expr>]
     [go with / read with / force go with / force read with (<args>)]
     [return(<key> -> <alias>, ...)]
     [over <collection> |> <op>(<closure>) ... ]
     [concurrent_limit = <expr>]
     [group <ident>] ;
```

`<targets>` 这一位对五种形态不是都一样宽（2026-10-15 落地 plain / and+over 两条，2026-10-16 补上 recurse 那一格）：

| 形态 | 允许的目标数 | 多出来时 |
| --- | --- | --- |
| `jump`（plain） | **1** | **RSC-E049**（§6.1：转移式出口一个实例去不了两个地方） |
| `jump loop` | **1**，且必须是当前 Cell | **RSC-E011**（§9.2） |
| `jump and` | 1..N | 不带 `over` 时合法（§6.4）；**带 `over` 时只能 1 个** ⇒ **RSC-E051**（§7.1） |
| `jump recurse` | **1** | **RSC-E052**（§6.3：一个子实例、一个 `return` 别名，多目标静默只跑第一个，`docs/05` P1-16，2026-10-16 起拦） |
| `jump sync` | 不是 jump 形态，接的是 group 名 | §6.5 |

---

## 7. over + concurrent_limit：批量并行

### 7.1 语法糖

```rscel
jump and worker over file_list
  |> filter(|f| f.size > 1024)
  |> map(|f| f.path)
  concurrent_limit = 32
  group g1;
jump sync g1;
```

- `over <coll>`：遍历集合，对每个元素派生一个子实例。
- **元素落在被调方的哪一个形参位**：按 `receive` 的书写顺序取第一个没被这条 jump 的
  实参占住的槽位（合法程序里它**恰好**剩一个，两个方向由 RSC-E042 在契约期拦）。
  因此那个键没有注解时，类型就从元素推过来 —— 见 §12.1 规则 2 与 §12.2 那两条收窄。
- `|> filter(...)` / `|> map(...)`：链式过滤/映射（闭包必须**纯函数**——C7 验证）。
- `concurrent_limit = <expr>`：信号量限流，最多同时 N 个实例。
- 等价展开（用户不可见，编译器自动做）：

```rscel
let sem = semaphore_new(32);
let g1 = group_new();
let iter = iter_new(file_list);
loop {
    let next_item = iter_next(iter);
    if next_item == none { break; }
    let keep = filter_closure(next_item);
    if !keep { continue; }
    let arg = map_closure(next_item);
    sem_acquire(sem);  // 排队
    spawn worker go with(arg) group g1 on_done { sem_release(sem); };
}
group_await(g1);
```

`over` 派生的实参有三条契约期判得清的约束（`docs/05` P1-3 / P1-12，2026-10-12 落地）：

1. **`over` 元素必须落在恰好一个 receive 键上**。目标 Cell 的 receive 键里，除一个由 over
   元素供给之外，其余都必须由 `go with` / `read with` 显式给出。缺来源的键**多于一个** →
   RSC-E042；**一个都不缺**（集合的值没有地方落位）→ 同样 RSC-E042，消息写成
   「over 元素没有可落位的 receive 键」。
   历史缺陷（已修）：只拦前者，后者静默放行——实测
   `jump and w go with(5i64 -> x) over items`（`items = vec![1i64, 2i64]`）让**每个**实例
   都拿到 `x=5`，集合的两个元素一次都没送出去，而 `check OK`、`build` 成功。
   多目标 `jump and b, c … over …` 不在这一条之内：那一格由 **RSC-E051** 在更早的位置整条拦下
   （§7 从未定义「over 派生」与「每目标各一子组」怎么对齐槽位，2026-10-13 与 P1-6 同一次裁定取
   「契约期拒绝」，2026-10-15 落地，实测形状与两种改法见 §6.4）。
2. **实参键必须有接收者**。`jump and` 的实参里没有任何目标 receive 键接收它 → **RSC-W004**
   （**告警**，不阻断：那条实参照样求值、副作用保留，程序能跑，语义上只是这份数据没人要；
   这与 D5/W002「取前 N 并告警」同族）。多给的键在没有 `over` 时还会让生成物多出一个实参位
   （rustc E0061），反映射的那句话会点名是哪个键。
3. **被接收的实参必须能逐实例复制**。`jump and <单目标> … over …` 为集合的每个元素派生一个
   实例，而被接收的实参在生成物里发的是 `__rsc_extra_k.clone()`（S2 按值传参，N 个实例各要
   一份），所以实参类型必须实现 `Clone`/`Copy`。`read with` 一族不受这条约束——它共享的是
   `Arc`，`Arc::clone` 只加引用计数（§8.1）。不满足时用户看到的是 rustc 的 `E0599` /
   `E0277`：位置由 RSC-E900 打回这条 jump 自己，并附一句「DSL 语义」说明**为什么 DSL 要求
   复制**以及改法（`read with(键)` + 接收端注解 `Arc<T>`）。
   `check` 层**不预判 Clone**：零依赖之下它只看得见类型文本，判不了 trait（D2：绝不猜），
   所以这句话只在真失败时说——宁后可解释，不可误拦。

### 7.2 闭包纯函数规则（C7）

filter/map/flatmap/take/skip 的闭包体内：
- **禁止**：DSL 关键字（jump / exit go with / die / receive / go with / read with）。
- **禁止**：修改当前 Cell 的局部变量（只读捕获）。
- **允许**：读外部变量（只读）。

违反 → RSC-E080。

### 7.3 concurrent_limit 的依赖检查（D3）

带 `concurrent_limit` 的 `jump and`，子实例必须**完全独立**（互不依赖）。检查规则（**仅当带 concurrent_limit 才启用**）：

- 子 Cell 之间不能相互 jump / recurse。
- 子 Cell 之间不能共享 `read with` Arc。
- 子 Cell 的返回包不能被彼此读取。

例外：父通过 `read with` 下发同一只读 Arc 给全部子实例——不算子间依赖。

依赖检测到 → RSC-E050。

### 7.4 `jump` 的段序是固定的（写错顺序报 RSC-E033 并点名那一段）

一条 `jump` 的可选段必须按这个顺序写（规格 §11「jump 解析」）：

```
jump [loop|recurse|and] <目标列表> [when <expr>] [go with(..) | read with(..)
     | force go with(..) | force read with(..)] [return(..)] [over <coll> [|> ..]]
     [concurrent_limit=<expr>] [group <g>] ;
```

三个实际会踩的点：

1. **`read with` / `go with` 必须在 `over` 之前**。写成
   `jump and w over items read with(cfg) ...` 会得到 **RSC-E033**：消息点名错位的那一段
   （`` `read with` 这一段的位置不对 ``）并复述整条固定段序，`build` 就此停止、不产出 `.rs`。
   历史缺陷（已修，`docs/05` P1-1）：旧 parser 不报错，而是把 `read with(...)` 当成集合
   表达式吞掉，生成 `items read with(cfg).into_iter()` 这种非法 Rust，而 `rscel check`
   只给一条误导的 RSC-E042（"over 只能供给 1 个实参"，用户明明写了 `read with`）。
   正确写法：`jump and w read with(cfg) over items concurrent_limit=8 group g1;`
2. **`read with(x)` 按同名键绑定**：它填的是子 Cell 里**也叫 `x`** 的 receive 键，
   且那个键必须注解成 `Arc<..>`（否则 RSC-E037）。
   `read with(payload)` 配 `receive(data: Arc<String>)` 是不绑定的 → RSC-E042。
3. **`<目标列表>` 这一位不是每个形态都同样宽**（2026-10-15 落地，2026-10-16 补 recurse 那一格）：
   plain 只允许**一个**目标（多个 → **RSC-E049**，§6.1），`jump recurse` 同样只允许**一个**
   （多个 → **RSC-E052**，§6.3），`jump and` 允许多个但**不许同时带 `over`**
   （→ **RSC-E051**，§6.4），`jump loop` 的多目标由 **RSC-E011** 那一拦管。
   逐形态的对照表在 §6.6。

另外：`over <coll>` 会把集合 **move** 进组（§10.1），所以 `items.len()` 之类要在
`jump and ... over items` **之前**取。写在之后会得到 **RSC-E062**（引用发生在透传文本里，
例如 `let total = items.len();` / `println!("{}", items.len())` / `out(items.len())`）或
**RSC-E060**（引用发生在传输实参位，例如再写一次 `over items`、或 `go with(items -> k)`）；
`build` 就此停止。历史缺陷（已修，`docs/05` P1-2）：契约期**不拦**这种写法，
错误要到 rustc 的 E0382 才暴露，而那时报的是生成物的行号。

---

## 8. read with：只读共享

### 8.1 Arc 语义

```rscel
cell read_heavy_data;
receive(data: Vec<u8>);
let big_data = "some large read-only data";
jump recurse helper when true read with(big_data) group g1;
jump sync g1;
exit go with();

cell helper;
receive(big_data: Arc<Vec<u8>>);
jump recurse helper2 when true read with(big_data) group g2;
jump sync g2;
exit go with();

cell helper2;
receive(big_data: Arc<Vec<u8>>);
out("len = ", big_data.len());
exit go with();
```

- `read with(x)` 生成 `Arc::clone(&x)`，跨 Cell 共享**只读**句柄。
- 原始数据只存一份，每多一个接收方 refcount +1。
- 引用计数归零时原始数据释放——可能晚于子 Cell 完成（多层转发时）。

### 8.2 冻结（关键）

`read with` 分发的变量**冻结**——已跟踪的 `receive` 别名与 `let` 绑定都进入 Frozen：
后续不能再 move（`go with` / `over`）也不能修改，但**可以读取，也可以继续 `read with`
转发**。Frozen 是只读，不是不可用；透传区引用 Frozen 变量不再发 RSC-E062。

```rscel
cell bad;
receive(data: Vec<u8>);
jump other read with(data);  // data → Frozen
exit go with(data -> x);     // ✗ RSC-E061：Frozen 变量被 move

cell good;
receive(data: Vec<u8>);
jump other read with(data);  // data → Frozen
out("len = ", data.len());   // ✓ Frozen 可读
jump another read with(data); // ✓ 再次共享，只增加引用计数
```

### 8.3 POD 类型禁 read with

小 POD（i64/u64/f64/bool）禁止 `read with`——直接传值就够了，Arc 引用计数得不偿失：

```rscel
cell bad;
receive(x: i64);
jump other read with(x);  // ✗ RSC-E063：小 POD 禁 read with
jump other force read with(x);  // ⚠ RSC-W060：用了 force 也建议改用 go with
```

`RSC-W060` 是**建议**而不是禁令：告警级、不阻断构建，`check` 仍退 0。所以「接收端对该键标注
的就是 `Arc<i64>`」这种故意要 Arc 共享的写法仍在规范内，此时把这一行当噪声忽略即可。判据与
E063 同一格（问 `receive` 上的**声明类型**）⇒ 无注解、非 POD、`force go with` 都不发。

---

## 9. extern rust：逃逸口

### 9.1 顶层块

```rscel
extern rust {
    use std::sync::Mutex;
    #[derive(Debug)]
    struct RawData { x: i64 }
    impl RawData {
        fn new(x: i64) -> Self { RawData { x } }
    }
    fn raw_calc(a: i64, b: i64) -> i64 { a * b + 1 }
};
```

- 块内是**完整 Rust 代码**，原样注入生成物顶部。
- DSL 不解析 `{}` 内部。
- 可声明 use / 类型 / 函数 / impl / 常量 / 静态变量等。
- 顶层裸写 Rust item（`use` / `struct` / `enum` / `fn` / `trait` / `impl` / `const` / `static` / `type` / `mod`）也是合法的——隐含的 `extern rust{}`。

### 9.2 Cell 内块

```rscel
cell hot_path;
receive(a: i64, b: i64) as (x, y);
extern rust {
    let temp = x * x + y * y;
    let result = temp / 2;
};
let out_val = result;
exit go with(out_val -> v);
```

- 块内变量在 block 内可见，**但不出 block**（Rust 块作用域）。Cell 内其他语句若要引用，需在块内完成所有计算，或重新声明。
- `read` 修饰（`extern rust read { ... }`）：块内禁止修改环境变量（仅读约束），由 C8 验证。

### 9.3 块内禁用 DSL 关键字

DSL 关键字（jump / receive / exit go with / die / out）**不能**作为块内语句。否则 RSC-E090。

---

## 10. 所有权模型：核心难点

这是 RScell 最容易踩坑的部分。

### 10.1 状态机

每个 Cell 内部**被跟踪的名字**有两种来源（`receive` 引入的别名、透传区里的 `let` 绑定），
四种状态：

```
        receive 键 / let 绑定
            │
            ▼
        ┌────────┐   go with / exit go with / over <coll>   ┌────────┐
        │ Active │ ───────────────────────────────────────► │ Moved  │（不可再用）
        └───┬────┘                                          └────────┘
            │ read with（receive 别名与 let 绑定）
            ▼
        ┌────────┐
        │ Frozen │（可读、可再次 read with、禁止 move、禁止修改）
        └────────┘

        Copy ── 声明处已是 POD（§10.2）：不进 move 状态机，可反复使用
```

`over <coll>` 计入 move 一列，是因为 §7.1 定义它把集合交给并发组（每个元素派生一个实例），
父侧此后不能再读它——这正是 `bench/pipeline_and.rscel` 里 `items.len()` 必须写在
`jump and ... over items` **之前**的原因。

### 10.2 POD 是 Copy（POD 不走 move）

POD 类型（`i8/i16/i32/i64/i128/isize` / `u8/u16/.../usize` / `f32/f64` / `bool` / `char`）是 **Copy**。可被多个 `go with` / `read with` 反复使用，**不触发 E060**。

```rscel
cell a;
receive(val: i64);
jump b when true go with(val -> x);  // val is Copy → OK
jump c when true go with(val -> y);  // val is Copy → OK
exit go with();
```

非 POD（`String` / `Vec<T>` / `struct Foo` 等）每次 `go with` 是 move，第二次会报 E060。

`let` 绑定同一条规则，判据也在**声明处**：

```rscel
cell a;
receive();
let val: i64 = 7;              // 标了 POD 类型 → Copy，反复传值不报
let data: Vec<i64> = vec![1];  // 非 POD → 第二次 go with(data -> ..) 报 E060
let n = data.len();            // 未标注 → 按非 Copy 跟踪（与未标注的 receive 别名同口径）
exit go with();
```

**推不出 Copy 就照非 Copy 处理**，这是 D2「推不出就要求注解」在所有权检查里的表达：
想要 POD 豁免就写 `let n: i64 = ..`。

### 10.3 move 与 use

- **Active → Moved**：`go with(x)`、`exit go with(x)`、`over x`（`x` 是被跟踪的名字）。
- **使用已 Moved 的名字** → RSC-E060（传输实参位）/ RSC-E062（透传文本里）。
- **Frozen 绑定继续读取或 `read with` 转发**：合法，不重复收费。
- **move 已 Frozen 的绑定** → RSC-E061（`go with` / `over` 这类 move 位置）。
- **在透传区（let/if/block 体）引用已 Moved** → RSC-E062；引用 Frozen 不报 E062。
- **let 绑定名遮蔽 receive 别名** → RSC-E070。

引用判定的**分辨率口径**（写在这里，因为它决定什么能报、什么必须留给 rustc）：
透传文本是原样交给 Rust 的，本层没有类型信息，所以判定只做词法级识别，并刻意**宁可漏报
不误报**——误报会拦住一个合法程序，而漏报仍有 rustc 的 E0382 兜底。

> **Moved 的 rustc 兜底与 Frozen 的保守面是两件事**。Moved 后的遗漏引用仍可由 rustc 的
> E0382 兜底；Frozen 为了发 `Arc::clone` 会先 `let v_x = Arc::new(v_x);` 把别名**提升成
> `Arc`**，此后按值交出那个句柄在 Rust 里完全合法，rustc 不报 E0382。今天确实不报的路径是
> ① `extern rust {}` 块（`apply_stmt` 整块跳过，不记账）；② 其余 opaque 花括号透传文本
> （带 `let` 或语句的 `match` 臂块、块内 `let`、结构体字面量与宏体，里面的 `data` 不算引用）。
> P1-25② 起，`let __moved = { data };` 这种赋值右端的单表达式块已经认读；P1-25③ 起，
> `match` 的 scrutinee、守卫与无歧义的臂表达式也认读，模式绑定名不算读取；带 `let` 或语句
> 的臂块仍保持 opaque。其余 opaque 形状仍是有意的保守面，不是缺陷。2026-11-28 起，
> Frozen 的透传引用按 §8.2 放行，是否真的 move 由生成后的 Rust 编译器判定。
> 反过来，DSL 侧的六个 move 位置 —— `exit go with` / `go with` / `force go with` /
> 不带 `-> 键` 的位置实参 / `over <集合>` / `jump loop` 实参 —— 实测**全部由 RSC-E061
> 拦住**，`rscel build` 遇 E061 退 1 且 `.rs`/`.map.json`/可执行文件一个都不落盘；
> `jump recurse` 的 `return(k -> 别名)` 落位那条路径由 E036（别名必须是
> `let mut a: Option<T>`）关闭，不存在"赋值写进冻结变量"的通路。
> 矩阵与样例：`crates/rscel-check/tests/frozen_move_test.rs`（18 条）。

| 处理 | 形状 | 为什么 |
| --- | --- | --- |
| 认作引用 | `let total = items.len();`、`println!("{}", items.len())`、`out(items.len())`、`let z = { a };`、`out("z=", { a + 1i64 })`、`when` 条件、`concurrent_limit`、`over .. \|> filter(\|f\| ..)` 的闭包体、`match` 的 scrutinee/守卫/无歧义臂表达式 | 花括号深度 0 的读取，以及赋值右端或实参位置直接写出的单表达式块；`match` 臂按顶层逗号分臂，模式绑定不进入读取集；括号/方括号**不**升深度 |
| 不认作引用 | 花括号**之内**的语句作用域、带 `let` 或语句的 `match` 臂块、块内 `let`、结构体字面量与宏体 | 模式绑定与读取在文本上同形，分不清就不猜；单表达式块与无歧义 `match` 臂自身不做这一排除 |
| 不认作引用 | `let` / `for` 的模式区、`\|f\| ..` 的形参、`fn(..)` 的形参列表、`.` 与 `::` 之后的段 | 那些位置是**绑定**或成员/路径名，不是变量读取 |
| 不认作引用 | 字符串、字符字面量、注释的内容 | `"items"` 与 `// items` 都不读值 |
| 恢复可用 | 同名 `let` 重新绑定（Rust 的遮蔽） | 之后引用的是新值；遮蔽 `receive` 别名另由 E070 报 |

### 10.4 jump loop 的所有权

`jump loop` 是原地循环——**状态回滚到入口快照**（同实例复用环境）。jump loop 的实参按位置刷新（写入 state = Active）。

但**`let` 变量**：spec §12.4 说"let 变量每轮重新绑定"。所以 `jump loop` 之前的 `let X = <expr>;` 必须每轮重新求值：

```rscel
cell fact;
receive(n: i64, acc: i64) as (cur, sum);
let next = cur - 1;        // ← 期望每轮重算
let next_acc = sum * cur;
jump loop fact when next > 0 go with(next, next_acc);
exit go with(next_acc -> result);
```

如果写成**不每轮重算**（即 `let` 留在 loop 外），会陷入死循环——因为 `next > 0` 永远是第一次算的值。**这是 spec A.1 的隐含 bug**（详见 §13 / B11）。

所有权检查器（C4）对回边的两条口径，写上面那段代码时值得知道：
- **回边不重走**：下一轮走的是同一条语句的文本，重走只会把同一条诊断报两次。
- **`when` 为假的 fallthrough 用这条语句之前的状态**：条件为假时 `go with(next, next_acc)`
  根本没有执行，所以 `exit go with(next_acc -> result)` 里的 `next_acc` 仍然可用（不报
  E060/E062）。上面的样例就是靠这条才不被误报。

### 10.5 jump and 与 Arc 的所有权

- 子实例独立拥有自己的 v_<id> 字段。
- `read with(x)` 生成 `Arc::clone(&x)`，**不**消耗 `x`——已跟踪的 `receive` 别名与
  `let` 绑定都进入 Frozen，可继续读取或再次 `read with`；显式 move 仍报 E061。
- **`go with` 的实参在 `over` 派生下每实例各一份**（⇒ 类型必须 `Clone`/`Copy`）：父侧一份值要
  喂 N 个子实例，S2 的按值传参在这里必然是逐实例复制；不想让类型实现 `Clone` 就走 `read with`
  并把接收端注解成 `Arc<T>`。判定与诊断措辞见 §7.1 第 3 条（`docs/05` P1-3）。
- `Arc` 出现在 `go with` 实参里 → RSC-E064（Arc 只能走 `read with` 转发）。
- **`over <coll>` 消耗集合**（§7.1 / §10.1）：`x` 之后再读它就是 use-after-move →
  E060（传输实参位）或 E062（透传文本）。

---

## 11. entry 与 main

### 11.1 默认入口

```rscel
cell main;
receive();
<...>
```

名为 `main` 的 Cell 自动成为入口。

### 11.2 entry 覆盖

```rscel
entry start_flow;

cell start_flow;
receive();
<...>
```

`entry <cell_name>;` 覆盖默认入口，**可以没有 `cell main`**，但反过来——有 `cell main` 且声明 `entry X;` 也合法（X 优先）。

### 11.3 entry cell 的 receive

`entry` Cell 的 `receive` 键**按位置**从进程命令行实参取值（生成物里是
`std::env::args().skip(1)` 采集到的 `__rsc_argv`）。当前实现支持的类型与读法：

| 键类型 | 生成物的取法 | 缺参时 | 实参转不成该类型时 |
| --- | --- | --- | --- |
| `String` | `__rsc_argv[i]` | `""` | 不存在（文本原样） |
| `i8/i16/i32/i64/isize`、`u8/u16/u32/u64/usize`、`f32/f64` | `__rsc_argv[i].parse()` | `0` | **点名键与实参、退出码 2**（2026-10-15，`docs/05` P1-13 裁定取 (c)） |
| `bool` | `__rsc_argv[i]` 等于 `"true"` 或 `"1"` | `false` | `false`（静默，见下面那段） |
| `char` | `__rsc_argv[i]` 的首字符 | `'\0'` | 不存在（取首字符） |
| `Vec<String>` | **整个 `__rsc_argv`**（不消费位置：它后面的键仍从 `argv[1]` 起算） | 空 vec | 不存在 |
| 其余任何类型 | `Default::default()`，**命令行实参被丢弃** | 同左 | 同左（静默，见下面那段） |

所以 **entry cell 的接收参数类型必须 impl Default**——i64/u64/f64/bool/Vec<String> 等都满足；自定义 struct 需要 `#[derive(Default)]`。

⚠ 数值支之外的两行**运行期语义仍未改**（`docs/05` P1-13 的裁定明写候选 (b)「取不到就启动即报错」
**没被选**）：承载不了的键还是落 `Default::default()`（实参被丢弃），`bool` 拿到 `"xx"` 还是 `false`，
**数值键缺参**也还是 `0` —— 只有「拿到了实参、但 `parse()` 报错」这一格从静默变成了点名 + 退非 0。
超出目标类型范围（`300` 给 `u8`）也算 `parse()` 报错，std 那句原文会一起打出来。

**改的是契约期**（2026-10-13，`docs/05` P1-5 关闭代码那半截）：这两行不再零诊断，
`rscel check` 各发一条 **RSC-W003**（告警级、不阻断，`check` 仍退 0，`build` 同批打印）。
下面这份混用样例现在的输出（逐字，2026-10-15 复测）：

```bash
printf 'entry main;\n\ncell main;\nreceive(rest: Vec<String>, n: i64, flag: bool);\nprintln!("rest={:?} n={} flag={}", rest, n, flag);\nexit go with();\n' > t.rscel
rscel check t.rscel
# RSC-W003: 入口 Cell 的 receive 键 `rest` 是 `Vec<String>`，与其余 ["n", "flag"] 混用；§11.3：`Vec<String>` 拿的是**整个** argv，且不消费自己的位置 ⇒ 排在它后面的键仍从 `argv[1]` 起算，与它读到同一批实参（`receive(rest: Vec<String>, n: i64)` 配 `a b c d` 时 `n` 解析的是 "b" ⇒ 数值支会点名键与实参、退出码 2）。请把 `Vec<String>` 用作入口 Cell 唯一的键，其余入参改成从 Cell 体里读。；位置: cell main @ 4:9
# check: 1 cells, 0 errors, 1 warnings
rscel build t.rscel -o t.exe --no-cache && ./t.exe a b c d
# stderr: rscel: 入口 Cell 的 receive 键 `n` 的实参 `b` 解析成数值失败：invalid digit found in string
# 退出码 2，stdout 一个字节都没有          ← 2026-10-15 之前这一格是 `rest=["a","b","c","d"] n=0 flag=false` 退 0
```

码串打出来是 `RSC-W003`（2026-10-15 之前终端少两位零、打的是 `RSC-W3`，
那是本节末尾「已知缺陷」登记的补零口径，`docs/05` P1-11 裁定取 (a) 之后已统一），
不是另一个码。

判据只有一条：键的**显式注解**类型文本落在上表哪一行。白名单与生成物共用同一份定义
（`crates/rscel-parser/src/argv.rs`，check 与 gen 都调它），所以不会出现「check 说可以、生成物取值不一样」。
两条边界如实写出：

- **没有注解的键不判**。那种键的类型要等 D2 的入边传播，而传播器在 gen 侧；按 §12.2
  「推不出就绝不猜」的口径，check 不替它编一个类型 ⇒ 这一格的静默面仍在，登记同条。
- **只有入口 Cell 的键参与**。argv 只喂 `entry`（或 `cell main`）那一个 Cell 的 receive。

需要真实入参的键请只用上表前四行，且**不要**把 `Vec<String>` 与别的键混用（混用现在会被点名）。

> **本节管的是产物，不是 `rscel trace --arg`**（2026-10-15 补，`docs/05` P2-⑱）。两者都写
> 「按 receive 顺序」，除此以外互不相干：上面这张表是 **`rscel build` 产物**读进程命令行
> （`std::env::args().skip(1)`），会 `parse()`、数值非法会退 2；而 `rscel trace --arg <值>` /
> `--arg <键>=<值>` 喂的是**干跑模拟**的入口环境（`crates/rscel-check/src/trace.rs` 的
> `TraceOptions::entry_args`），值只是**文本**、全程不求值，落不进槽位的只进末尾「说明」并
> **仍退 0**，模拟里也没有白名单 / `Default` / 退出码 2 那一支。三条边界如实写出：
> ① `--arg n=a=b` 只切**第一个** `=`（值是 `a=b`）；② **具名优先**：`<键>=<值>` 占住它点名的那个槽，
> 裸 `<值>` 只能落到**第一个还没被具名占掉的**槽（按 receive 书写顺序），所以同一串 `--arg` 的链路
> **与书写顺序无关**（`docs/05` P2-⑱(b) 裁定，2026-10-16；改前是位置游标从 0 号槽硬数、撞上具名已填的
> 槽就静默盖掉，`--arg n=5 --arg 3` 与 `--arg 3 --arg n=5` 给出两条不同链路）；装不下的位置值进末尾
> 「说明」点名。同一个键重复具名 ⇒ 后给的赢。由
> `cli_smoke::trace_named_entry_args_keep_their_slot_while_positionals_take_free_ones` 与
> `…::trace_positional_with_no_free_slot_is_named_not_silent` 钉住；
> ③ 编辑器的 trace 回放**有**入口实参通道了（2026-10-16 落地，缺口登记在同条 P2-⑱(c)、拆成 **P2-⑲**）：
> `/api/trace` 多收一个表单字段 `args`，值是页面「入口实参」文本框的原文，`api.rs::entry_args_from_text`
> 只按 **ASCII 空白与逗号**切成一串，逐条喂进与终端同一个 `TraceOptions::entry_args` ⇒ 上面 ① ② 那两条
> 落位判据**只有一份实现**，页面侧没有第二套。实测同一份 `receive(n: i64)` 的源，页面填 `n=5 3` 与终端
> `--arg n=5 --arg 3` 的步骤序列与末尾说明**逐字同形**（`editor_test::trace_endpoint_with_entry_args_simulates_the_same_run_as_the_terminal`
> 真起进程对两边读数，`args` 留空那一格照样对照）。切分口径就是这根通道的代价：文本框按空白/逗号**硬切**
> ⇒ **含空格或逗号的值在页面表达不出来**（`n=a b` 会切成 `n=a` 与 `b` 两个实参），要那种值请用终端；
> `args` 缺省与终端不带 `--arg` 同形（键全 `(unbound)`，并照样发「未传值」那条说明）。

---

## 12. 类型注解与 D2 推导

### 12.1 注解仍然是首选

`receive(...)` 里给参数**带 Rust 类型注解**是最稳的写法，也是文档所有样例的写法：

```rscel
cell fact;
receive(n: i64, acc: i64) as (cur, sum);  // ← : i64 必需
```

省略注解时，类型推导器（D2）按下面的**固定顺序**找类型，先命中先用：

| 顺序 | 来源 | 例子 |
| --- | --- | --- |
| 1 | `receive` 上的显式注解；**Cell 内 `let <名>: <型> = …` 的注解同性质**（写在 §3.5.2 块语句**里**的也算，含嵌套块、`match` 分支体、`let mut`、块内 `extern rust{}`，2026-10-16，`docs/05` P1-27 ② (b)）。**哪一条 `let` 算数由引用点的位置裁**（内层遮蔽外层、同层靠后遮蔽靠前、已闭合的块对块外不可见，2026-10-17，P1-27 ② (a)）；定下来那一条**自己写了注解就用注解**，与规则 6 共用同一次查找 | `receive(n: i64)`；`if c > 0 { let v: Vec<i64> = (1..=3i64).collect(); jump w go with(v -> x); }` → `w` 的 `x` 是 `Vec<i64>` |
| 2 | 入边实参传播（迭代到收敛；**扫描面含 §3.5.2 块语句里那条 `jump`**，2026-10-16，`docs/05` P1-23；**`jump and … over <coll>` 的集合元素也算那一条边的入边**，2026-10-16，`docs/05` P1-26） | `jump a go with(42 -> x)` → `cell a` 的 `x` 是 `i64`；同一条写在 `if c > 0 { jump a go with(42 -> x); }` 里一样算数（gen 递归发射块语句，那条调用真会发）。`jump loop` 不是入边（§9.2 按位置刷新本 Cell 形参），这一条不随扫描面扩大而变。`jump and a over items` 按 §7.1 把每个元素发进 `a` 那**一个空着的形参位**，所以那个键的类型就是元素类型 —— 只在 `<coll>` 推得出 `Vec<T>` 时成立（带注解的 `let`、`vec![..]`、上游入边三种来源），`\|> map(…)` / `\|> flat_map(…)` 在场时一律不推（见 12.2） |
| 3 | 表达式上的主动消歧（**只覆盖基本类型名**） | `exit go with(big() as f64 -> v)`；`as Vec<i64>` 不可用，见 12.3 |
| 4 | **调用点可见的 `extern rust` fn 签名**（写在 §3.5.2 块语句**里**的那份声明同样算，并按词法作用域**遮蔽**外层同名 `fn`，2026-10-17，`docs/05` P1-27 ② (c)） | `extern rust { fn fast_mul(a: i64, b: i64) -> i64 { .. } };` → `fast_mul(a, b)` 是 `i64`；`if c > 0 { extern rust{ fn helper() -> i64 { 7 } } jump w go with(helper() -> x); }` → `w` 的 `x` 是 `i64` |
| 5 | 字面量 / 构造器 / 运算符 | `5i64`、`"s"`、`String::new()`、`Arc::new(x)`、`vec![1,2]`、`a + b`、`a == b` |
| 6 | Cell 内 `let` 绑定（递归回上面；**扫描面含 §3.5.2 块语句里那条 `let` 的右值**，2026-10-16，`docs/05` P1-27 ①；**块内 `extern rust{}` 里那条 `let` 的右值同样算**，与规则 1 抹平同一处不对称，2026-10-17，P1-27 ② (a)）。递归时站在**那条 `let` 自己的位置**上，不是引用点的位置 | `let r = fast_mul(a, b);` → `r` 走规则 4 |

规则 4 的四个细则：

- **Cell 内的声明遮蔽顶层同名 item**（与 Rust 的词法作用域一致）：`extern rust {}` 写在
  Cell 里是语句（D6），它声明的 `fn` 只对该 Cell 可见。
- **块内的声明再遮蔽 Cell 顶层那一份**（2026-10-17，`docs/05` P1-27 ② (c)）：写在 §3.5.2
  块语句里的 `extern rust{ fn … }` 只对**那一块里面**（含它嵌套的更深一层块）的调用点可见，
  引用点写在块外时仍走外层那个 `fn` —— 块里的声明不漏出去。两个**平级**块各自声明同名 `fn`
  而返回类型不同 ⇒ 各条边各得自己那一块的类型：`fn` 是 item，块结束就出作用域，所以这里
  **不存在**「同一个键收到两种类型」那一格（与 `let` 那支的 P1-28 形状相同而结论相反）。
- **Cell 顶层的声明不看位置**：Rust 的 item 在函数体里是提升的，写在引用点**之后**的 `fn`
  照样可见；块内那一份不提升出块，所以仍按位置裁。
- **只认「整个表达式就是一次裸调用」**：`f(a).len()`、`f(a) + 1`、`mod::f(a)`、`f::<T>(a)`
  都不由签名代言（外层有自己的规则，或者干脆推不出）。同名 fn 携带不同返回类型 → 判为
  歧义、一律不采纳，其中「同名」按层分两种：**同一层**里两个同名 `fn`（生成物里它们会落进
  同一个函数体，rustc 自己就 E0428）与**程序顶层**那一张表都记歧义；**跨层**不是歧义而是
  遮蔽（内层赢）；内层那一处**自己**歧义时不回落到外层那个同名 `fn`（调用点指向的是内层
  声明，拿被遮蔽的来答就是猜）。

### 12.2 推不出就要求注解，绝不猜

六档来源全部落空时，`rscel build` 只发出 `compile_error!` 并告诉你缺哪一个键的类型、
建议写成 `receive(k: T)`。**没有兜底猜测**：`i64` ↔ `u64` ↔ `f64` 猜错会静默改变程序
语义，比编译失败危险得多。

这条路径的生成物只有那几条 `compile_error!` 加一行空的 `fn main() {}`。补 main 不是为了
让编译通过（`compile_error!` 已保证必失败），而是因为一个没有 main 的 crate 会让 rustc
顺带报一条 `error[E0601]`：它跟用户的 DSL 毫无关系，却和真正的诊断同样醒目。顶层
`extern rust {}` 声明的 item 在这一行都还没有落地（提前返回发生在任何 item 生成之前），
所以不存在与用户自写的 `fn main` 重名冲突。

同一条红线也约束启发式本身：`a < b` 里的 `<` 是小于号，`Vec<i64>` 里的 `<` 是泛型
括号。判据有两条——**文本以 `>` 收尾**且**紧邻括号的那个 token 大写开头**，所以
`exit go with(compute() as Vec<i64> -> items)` 这类写法**不会**被猜成 `bool`，而是照本节
走"要求注解"；反过来，`MAX > n` 这种"全大写常量在右侧"的比较也不会被误认成类型引用。

规则 2 里 over 元素那一支（`docs/05` P1-26，2026-10-16）把这条红线用得最直白：
它只在**两种**条件下成立，缺一条就退回"要求注解"。

- 集合类型推得出，而且是**整段一个 `Vec<T>`** 才剥壳。`&Vec<T>` 不剥 —— 那种集合
  `.into_iter()` 出来的元素是 `&T`，剥成 `T` 就是猜错；注解缺失的
  `let items = (1..=3i64).collect();` 也推不出（`collect` 不是这张表认识的构造器）。
- 管道里**没有** `|> map(…)` / `|> flat_map(…)`。那两个算子换掉元素类型，而闭包的
  返回类型没有来源；`|> filter(…)` / `|> take(n)` / `|> skip(n)` 是类型保持的适配器
  （`Iterator::filter` 的谓词收 `&Item`，`Item` 本身不变），所以不挡这一格。

漏推的代价只是多写一行注解，猜错的代价是静默改语义 —— 这一支取的是前者。

**同一个键收到两种类型，走的也是这条"绝不猜"**（2026-10-18 落地，`docs/05` P1-28 ⇒ **RSC-E054**）。
上面六档讲的是"一个键的类型**从哪来**"；而两条入边各推出**不同**的类型时，缺的不是来源，
是程序自身矛盾 —— S2 的签名只能写**一个**类型，谁赢由源文本的扫描顺序决定，那正是本节不许的猜测。
改前这类程序一路走到 rustc 才炸 `error[E0308]: mismatched types`，位置落在**生成文件**里
（反映射回来是那条语句的**行首**，既不点名是哪个键、也不说两侧各是什么类型），
而 `.rs` / `.map.json` 已经落盘。现在契约期就点名：退 **1**、三件产物一个不落，位置报在
**对不上的那一侧**那条实参自己身上，`detail` 列出两侧各自的出身。修法二选一 ——
给这个键补注解 `receive(k: T)`（回到规则 1，两侧都按注解检查），或把各条入边的实参改成同一个类型
（必要时 `<表达式> as <基本类型>` 消歧，见 §12.3）。四种形状**不**报，各自有回归测试钉住：
两侧类型相同（比较口径 = 去空白 + 剥生命周期）、键上已写注解（不符仍交 rustc 按注解查，那条位置更准）、
`jump loop`（§9.2 刷的是**本 Cell** 形参，不跨 Cell ⇒ 不是入边）、多包键 `g1.W1.A`
（类型来自兄弟实例的输出契约，§6.5 / S4）。

### 12.3 `as <类型>` 只能用于基本类型

`<表达式> as <类型>` 会被**原样透传**进生成的 Rust，而 Rust 的 `as` 是数值/引用转换，
不是类型标注：`x as i64`、`s as String`… 合法；`v as Vec<i64>` 是非法 cast。
所以消歧形式只覆盖 i8/i16/i32/i64/i128/isize/u*/f32/f64/bool/char/String 这些名字。
**复杂类型的唯一正解是给键写注解**（`receive(items: Vec<i64>)`），
或让 `let items: Vec<i64> = ..;` 带上注解后按规则 6 递归推导。

---

## 13. 常见错误：18 条文档缺陷与裁定

实现过程中发现的两份规格文档（`RSupercell开发说明.md` 与 `语言设计文档.md`）互相矛盾或不严谨的 18 处缺陷。**这些是真实踩过的坑**，请避开：

| # | 缺陷 | 正确做法 |
| --- | --- | --- |
| **B1** | §13.1 用 `vec![None; N]` 初始化 Packet | 编译报错（`Option<VarHandle>: Clone` 不满足）。当前 rscel-runtime 用 `resize_with` 修复 |
| **B2** | §12.2 生成 `struct EnvC { v_a: _, v_b: _ }` | 字段不能是 `_` 占位。**rscel-gen 用普通局部变量 `v_<id>`**（D1 裁定） |
| **B3** | §13.1 类型擦除 + §3.4.1 允许无注解 receive | `Box<dyn Any>` 取出需要类型，无注解就编译不过。**rscel-gen 用 S2 类型化调用约定**（S2 选型） |
| **B4** | §12.5 + §13.1 `Group { tasks: Vec<JoinHandle> }` | `Vec<JoinHandle>` 仍累积所有句柄，10⁷ 文件爆内存。**rscel-runtime 增量回收**（D4 裁定） |
| **B5** | §8.1 AST 无 `Sync` 变体、§8.2 不认 `jump sync` | §11.2 引用 `JumpSync`。**rscel-parser 补 `Stmt::Sync`**（D7 裁定） |
| **B6** | §8.2 cell body 遇 `fn helper(){}` 即 break | cell 内 `fn` 嵌套是合法 Rust。**rscel-parser 仅遇 `cell` / `entry` 终止**（D6 修正） |
| **B7** | §A.2 `receive(g1.W1.A, g1.W2.A)` 时序不可能 | g1 在 body 内才创建。**rscel-gen 用 late binding**：包限定键在 `jump sync g1` 之后解包（**S4 选型**） |
| **B8** | §A.3 `over file_list`（运行期长度）vs 多包 receive 静态枚举 W1..Wn | 两者无法对齐。**rscel-check 报 RSC-E045**（D5 裁定） |
| **B9** | §5.4 自递归 `jump recurse` | `async fn` 自递归产生递归不透明类型，编译报 E0733。**rscel-gen 用 `Box::pin(...).await`**（自回边装箱） |
| **B10** | §13.1 `From<i64>` → `OwnedPod(v as u64)` | 类型擦除后无法解读 `u64` 是 i64 / f64 / bool。**rscel-gen 不走类型擦除**（S2 选型） |
| **B11** | §A.1 阶乘（recurse 版） | `fact(1)` 时不递归，`sub_result.unwrap()` panic。**样例须改为 `exit go with(sub.unwrap_or(1) * num)`** |
| **B12** | §12.5 调用 `g.spawn_owned(...)` | §13.1 `__rsc_Group` 无此方法，编译报 no method。**rscel-runtime 补 `spawn_owned`** |
| **B13** | §3.5.2 块内递归分派 | §8.1 `Stmt` 无处安放嵌套语句。**rscel-parser 补 `Stmt::RustBlock { block: RawBlock }`**（D8 裁定） |
| **B14** | §3.3 `receive(a, b)` vs 设计文档 `receive a, b`（无括号） | 两份文档语法不一致。**rscel-parser 接受两种形式** |
| **B15** | §3.4.1 `receive(n: i64) as (num: i64)` 别名带类型 | §3.3 文法中别名为纯 ident。**rscel-parser 接受并归到 `PacketKey::ty`** |
| **B16** | §1.2 `receive(order -> ord)` 行内别名 | §3.3 文法不支持。**rscel-parser 接受并归到 `aliases`** |
| **B17** | §3.5.4 顶层 Rust item 关键字集不全 | 缺 `pub` / `async` / `unsafe` / `extern "C"` / `macro_rules`。**rscel-parser 扩展识别**（只放宽识别，不放宽 DSL） |
| **B18** | §3.4.4 Cell 内 `extern rust{}` 与 §8.2 把 `extern rust` 列为 cell 终止符冲突 | 以 §3.3 文法为准：**Cell 内是语句，顶层才是 `Item::GlobalRust`**（D6 修正） |

更完整的发展历史与裁定见 `docs/00-内存模型与选型报告.md` §3。

---

## 14. 完整示例：附录 A 走通

### 14.1 A.1 阶乘（jump loop 版）— M1 验收

```rscel
cell main;
receive();
let five: i64 = 5;
jump fact go with(five -> n, 1i64 -> acc);

cell fact;
receive(n: i64, acc: i64) as (cur, sum);
let next = cur - 1;
let next_acc = sum * cur;
jump loop fact when next > 0 go with(next, next_acc);
out(next_acc);
exit go with(next_acc -> result);
```

编译运行：`rscel build factorial.rscel -o fl.exe --release && ./fl.exe` → 输出 **120** ✅

### 14.2 A.2 阶乘（jump recurse 版）— 修正版（B11）

```rscel
cell main;
receive();
jump fact go with(5i64 -> n);

cell fact;
receive(n: i64);
let mut sub: Option<i64> = None;
jump recurse fact when n > 1 go with((n - 1) -> n) return(res -> sub) group r1;
jump sync r1;
let result = n * sub.unwrap_or(1);
exit go with(result -> product);
```

### 14.3 A.3 一千万文件 + 并发限流（需要批次 3C 才能完整跑通）

```rscel
cell file_processor;
receive(path: String);
let hash = compute_hash(&path);
exit go with(hash -> h);

cell main;
receive();
let file_list = load_file_list();
jump and file_processor over file_list
  |> filter(|f| f.size > 1024)
  |> map(|f| f.path)
  concurrent_limit = 32
  group g1;
jump sync g1;
exit go with();
```

### 14.4 A.5 多分支互斥 + die

```rscel
entry start;

cell start;
receive(val: i64);
jump one when val == 1 go with(val -> n);
jump two when val == 2 go with(val -> n);
jump three when val == 3 go with(val -> n);
die;

cell one;
receive(n: i64);
out("one got ", n);
exit go with();

cell two;
receive(n: i64);
out("two got ", n);
exit go with();

cell three;
receive(n: i64);
out("three got ", n);
exit go with();
```

### 14.5 A.6 混合 DSL + extern rust（修正版）

```rscel
extern rust {
    fn fast_mul(a: i64, b: i64) -> i64 { a.wrapping_mul(b) }
};

cell main;
receive(a: i64, b: i64);
exit go with(fast_mul(a, b) -> product);
```

`product` 的类型 `i64` 来自 §12.1 规则 4（调用点 `fast_mul(..)` 命中顶层 `extern rust`
里那条签名的返回类型）。在 P0-2 之前这一格推不出类型，`rscel build` 只会发出
`compile_error!`——现在它产出可编译、可运行的程序（回归测试：
`rscel-gen/tests/gen_smoke.rs` 的 `appendix_a6_example_generates_runnable_code`）。

### 14.6 A.7 read with 多层转发（Arc 引用计数）

```rscel
cell a;
receive();
let big_data = "some large read-only data";
jump recurse b when true read with(big_data) group g1;
jump sync g1;
out("group g1 done");
exit go with();

cell b;
receive(big_data: Arc<Vec<u8>>);
jump recurse c when true read with(big_data) group g2;
jump sync g2;
exit go with();

cell c;
receive(big_data: Arc<Vec<u8>>);
out("len = ", big_data.len());
exit go with();
```

引用计数轨迹：`a → b → c`，各持有 Arc；全部 Cell 结束后原始字符串释放。

### 14.7 A.8 顶层 Rust item + entry 覆盖 + argv

```rscel
use std::collections::HashMap;

struct Order { id: u64, amount: f64 }
impl Order { fn total(&self) -> f64 { self.amount } }

entry start;

cell start;
receive(argv: Vec<String>);
let mut orders: HashMap<u64, Order> = HashMap::new();
jump report go with(orders -> map);

cell report;
receive(map: HashMap<u64, Order>);
let total: f64 = map.values().map(|o| o.total()).sum();
out(total);
exit go with();
```

（argv 入口**已经接上**：`Vec<String>` 键拿到全部命令行实参，见 §11.3 的表；
本例只声明了 `argv` 一个键，所以位置问题不会暴露。与其它键混用时契约期发
**RSC-W003** 点名（2026-10-13 起，`docs/05` P1-5），生成物的位置语义未变。）

---

## 15. 快速参考表

### 15.1 关键字

```
cell  receive  as  jump  loop  recurse  and  sync  group  when
go with  read with  exit go with  die  out  over  concurrent_limit
return  force  extern rust  entry
```

### 15.2 错误码速查（附录 B + §6 扩展）

| 码 | 触发 | 简述 |
| --- | --- | --- |
| RSC-E010 | C2 | 分支可达但未收敛。第二遍 CFG 的诊断为「分支可达但未收敛（末尾语句：<形状>，非出口；走到 Cell body 末尾）」；形状覆盖 `jump and` / `jump recurse` / `jump loop` / 带 `when` 的 plain `jump` / 带块头的块 / `out` 等，终止性仍只读 `converge::tail_exit()`，不在文案里另判一次（2026-11-28，`docs/05` P2-㉗）。**扫描面对无块头块语句整块判**（2026-10-15，`docs/05` P1-19，§3.7）：`{ … }` 的花括号体以无条件出口收尾 ⇒ 整块就是出口，这一格**不**报（改前 `{ die; }` / `{ jump a; }` / `{ exit go with(); }` 收尾的合法程序全被这一条误拒，退 1） |
| RSC-E010 | C2 | **出口语句之后还有语句**（永不执行；§5.3 要求恰好一个出口，只报第一处）。扫描面含顶层与无块头块内部：`{ die; out(7i64); }` 与顶层 `die; out(7i64);` 同判，位置钉在后续语句自己身上（2026-11-28，`docs/05` P1-19，§3.7）；`{ die; }` 之后写 `out(7i64);` 亦同（2026-10-15 起）。改前块内那一格只有 rustc 的 `unreachable_code`，或误报成「走到 Cell body 末尾」 |
| RSC-E011 | C1 | jump loop 目标 ≠ 当前 Cell |
| RSC-E014 | C2 | 无限无出口循环。「本 Cell 有没有出口」这一问也认无块头块语句里所含的无条件出口（2026-10-15 补，`docs/05` P1-19，§3.7）：改前 `{ die; } jump loop main;` 报的是这一条而顶层 `die; jump loop main;` 报的是 E010 —— 同一件事两种诊断；现在两臂码集逐字相等 |
| RSC-E020 | reach | 缺入口（无 `cell main` 且无 `entry`） |
| RSC-E030 | lex | 未闭合字符串/括号/块注释 |
| RSC-E031 | lex | 孤立关键字 |
| RSC-E032 | lex | 顶层非法 item |
| RSC-E033 | parse | jump 语句解析失败（段序写错时点名错位的那一段并给出固定段序，§7.4） |
| RSC-E040 | C1 | 非标识符实参必须显式 `expr -> key`（§9.1 规则 1）。**扫描面是两侧**：`jump … go with(...)`（`jump loop` 按位置刷新本 Cell 形参、不认键名 ⇒ 不收费，§9.2）与 `exit go with(...)`。后一半是 2026-10-19 补的（`docs/05` P1-39，批次自裁定）：改前 `exit go with(n - 1)` 在契约期**零诊断**（`check OK: 1 cells, 0 errors` 退 **0**），一路走到 `build` 退 **2** 红在 rustc `E0560: struct RetMain has no field named _0`（位置反映射回 `cell main @ 4:1` = 那条 `exit` 的行首，既不点名是哪个实参、也没说要写键名，而 `.rs` / `.map.json` 已经落盘）；机制是 gen 两侧口径不一致 —— 字段表按 `effective_key()` **跳过**空键、发射那一句却写成位置名 `_{i}`。**处置在判据这一侧**：让 gen 也去猜一个 `_0` 字段名等于两侧一起猜，§9.1 那句「推不出来就要求写键名」永远落不了地（D2「绝不猜」）。现在四个入口 `check` / `build` / `graph` / `trace` 一致退 **1**、三件产物一个不落，**逐实参**发诊断（一条 `exit` 里两个犯错的实参发两条），位置落在那条实参自己身上（顶层 `4:14`；§3.5.2 块语句里那一形 `4:25`，嵌到第二层 `5:27`），两侧共用同一个发出点 `contracts.rs::check_arg_key()` ⇒ 文案逐字同形 |
| RSC-E041 | C1 | jump loop 实参数 ≠ receive 键数 |
| RSC-E042 | C1 | receive 引用了未传入的键；**以及 `jump` 的目标 Cell 不存在**（§11.1）。这两条判的都是那条 jump 自身的形状，所以 §3.5.2 块语句里嵌套那条 jump **同判**（2026-10-15，`docs/05` P1-15：C1 的全部 jump 规则都走进块语句）——改前实测 `if x > 0 { jump ghost go with(x -> y); }` 是 `check OK: 2 cells, 0 errors` 退 0、一路走到 rustc 的 `E0425: cannot find function cell_ghost`（`build` 退 2），现在契约期点名**块里那条 jump** 的行与列 |
| RSC-E042 | C1 | **`jump and … over …` 的 over 元素没有可落位的 receive 键**（全部 receive 键都已显式给了来源，或目标没有 receive 键；§7.1 第 1 条）。与上面那一行是**同一条 §7.1 规则的两个方向**（缺来源 >1 个 / =0 个），同一个 crate 同一个常量，不是笔误也不是双头定义 |
| RSC-E043 | C1 | 多源并行 receive 必须 `包.变量` 限定 |
| RSC-E044 | C1 | 包名/键名不在子 Cell 输出契约。两步各自的扫描面（2026-10-16，`docs/05` P1-20）：**包名形状**按整个 Cell 认账（§3.5.2 块里创建的组一样是合法出处，改前只扫顶层 ⇒ 块里创建的组报 `本 Cell 创建的 group = []`）；**槽位→子 Cell 的键名核对**按这条 `jump sync` 自己的作用域找创建者（兄弟块里那个同名 group 会给另一张目标表）；**子 Cell 那份输出键集本身**自 2026-10-19 起含它 §3.5.2 块语句里那条 `exit`（`docs/05` P1-24，改前只从顶层收集 ⇒ 只在块里交回 `v` 的子 Cell 被读成 `输出键集 = []`、父侧合法程序退 1） |
| RSC-E045 | C1 | over 派生数 ≠ 多包 receive 静态槽位数（D5/B8） |
| RSC-E050 | C3 | concurrent_limit 子依赖 |
| RSC-E060 | C4 | 变量已 move 重复使用（`go with` / `over` / 移出后再传） |
| RSC-E061 | C4 | 冻结变量被 move（`go with` / `over`） |
| RSC-E062 | C4 | move 后变量被透传区引用（受跟踪的名字含 `let` 绑定；Frozen 读取合法，判定口径见 §10.3） |
| RSC-E063 | C4 | 小 POD 禁 read with |
| RSC-E064 | C4 | Arc 句柄出现在 `go with` |
| RSC-E070 | C5 | let 遮蔽 receive 别名 |
| RSC-E080 | C7 | over 闭包非纯函数 |
| RSC-E090 | C8 | extern rust 块内有 DSL 关键字 |
| RSC-E034 | parser | cell 后缺 receive（D6） |
| RSC-E035 | C1 | jump sync group 未创建 / 已 sync 过 —— 扫描面含 §3.5.2 块语句里那条 `jump sync`，判据是**作用域**而不是"本 Cell 里有没有"（2026-10-15，`docs/05` P1-18；见 §6.5 那张三行表）。2026-10-16 起「本 Cell 写过这个 group、但写在别的作用域里」单独点名成 `… 看不见它的创建者：group \`g\` 创建在别的块里`（`docs/05` P1-20，判定不变、措辞换成真理由） |
| RSC-E036 | parser | cell 名重复 |
| RSC-E036 | C1 | `jump recurse` 的 `return(k -> 别名)` 里那个别名不是 `let mut 别名: Option<T>` 声明（§6.3）——**与上面 parser 那一行同号**，见本表末尾的「已知缺陷：码值双头定义」。扫描面含 §3.5.2 块语句里的透传文本（2026-10-15，`docs/05` P1-15）：别名与它服务的那条 recurse 同在一个块里是**合法**写法，不误报；而别名哪里都没声明时，块里的 recurse 照样报这一条 |
| RSC-E037 | parser | 多条 `entry` 声明 |
| RSC-E037 | C1 | `read with` 变量的接收类型不是 `Arc<T>`（§8.1，判定见 §A.3 那条）——**与上面 parser 那一行同号**，同上 |
| RSC-E038 | gen（**当前不打印**） | 接收/传参类型无法确定（需要注解）。规则本身由 gen 侧的 `compile_error!` **纯文本**实现（`crates/rscel-gen/src/codegen.rs:555` / `:571`，消息形如「cell `X` 的 receive 键 `k`（别名 `a`）无法确定类型；请写成 `receive(k: <类型>)」），输出里**没有** `RSC-E038` 这个码。2026-10-12 契约码审计（`docs/05` P3）之后**全仓库不再有 E038 常量**（原先 `rscel-check` 的 `analysis::codes` 里有一份零引用的同名声明，已删）。见 `docs/05`「已知文档与现实的偏差」 |
| RSC-E039 | C1 | `concurrent_limit` 的字面量无法转 `usize`（§7.1，含负数字面量） |
| RSC-E046 | C1 | 出口式 `jump`（plain）上挂了 `return(...)` / `group` / `over` / `concurrent_limit`（§6.1：转移式出口没有这些段落） |
| RSC-E047 | C1 | 同一个 recurse 的返回值既用 `return(k -> 别名)` 又用多包 `receive(g.W1.k)` 读取（§6.3：一个返回包两个消费者） |
| RSC-E048 | C1 | 带 `when` 的 plain jump × 本 Cell 的**带键**出口（§6.1，`docs/05` P1-10，2026-10-14 落地）：那条分支命中即终止本实例、走不到自己的 exit，于是出口声明的返回键没有值可构造；诊断点名是哪几个键，并给出三种改法（出口去掉键 / 改用 `jump recurse` / 那一支走 `die`）。判据是「本 Cell 的返回结构体有没有字段」，所以 `exit go with(x)` 这种由表达式推出键的写法同样收费；§3.5.2 块语句里嵌套的那条 jump 同判（2026-10-15 起，`docs/05` P1-15：不再只有 E048 / E049 / E051 三条——**C1 的全部 jump 规则**都走进块语句，共用同一把 `cell_jump_stmts` / `collect_block_jumps`）；**那句「带键出口」自 2026-10-19 起也认写在块语句里的那条 `exit`**（`docs/05` P1-24：键集与字段表读同一张递归扫描表，改前 `{ exit go with(9i64 -> v); }` 配一条带 `when` 的 plain jump 是 `check OK` 退 0 + `build` 退 2 的 rustc `E0560`，现在契约期退 1 并点名那个键）。改前是 `check` 放行 + rustc `E0063: missing field`（`build` 退 2）。2026-10-15 之前终端把它渲染成 `RSC-E48`（少一位零），那是本表末尾「已知缺陷」那条补零口径，`docs/05` P1-11 裁定取 (a) 之后已统一成三位，不是另一个码 |
| RSC-E049 | C1 | plain `jump` 给了多个目标（§6.1：转移式出口一个实例只能去一个地方，`docs/05` P1-6，2026-10-15 落地）：改前 `check OK` + `build` 成功 + **除第一个目标之外全部静默丢弃**（实测 `cell b` 一次都没执行）。诊断点名全部目标并给两种改法（jump 链 / `jump and` 不带 `over`）；§3.5.2 块语句里嵌套那条同判。2026-10-15 之前渲染成 `RSC-E49`，同上那条补零口径（已统一三位） |
| RSC-E051 | C1 | `jump and … over …` 给了多个目标（§7.1 与 §6.4：「over 派生」与「每目标各一子组」的槽位映射未定义，`docs/05` P3，2026-10-15 落地）：改前 `check OK` + `build` 成功，运行交的是**不存在那一格的默认值**（实测 `x1= 17  x2= 0`，第二个目标真算出的 27 没人读），与 P1-10 裁定否掉的 `Ret::default()` 兜底同族。码值**跳过 50** 不是漏号：`E050` 属 parser 那张表（C3 的 `concurrent_limit` 子依赖）。2026-10-15 之前渲染成 `RSC-E51`，同那条补零口径（已统一三位） |
| RSC-E052 | C1 | `jump recurse` 给了多个目标（§6.3：recurse 派生**一个**子实例、`return(<键> -> <别名>)` 写进父侧那**一个**别名，多个目标就是同一别名被写两次而谁赢规格从未定义。`docs/05` P1-16，2026-10-16 落地）：改前 `check OK` + `build` 成功 + **除第一个目标之外全部静默丢弃**（实测程序输出 `r= 1`，`--debug` 埋点里只有 `cell a` 的 spawn/exit，`struct RetB` 与 `fn cell_b` 发射后没有任何调用点）。诊断点名全部目标并给两种改法（① 拆成两条各带一个别名的单目标 recurse；② 改用 §6.4 的 `jump and a, b … group <g>` + `jump sync`，按 `g.W1` / `g.W2` 取回）。**不复用 E049**：那条消息印着「plain `jump` 只能有一个目标」，写在 recurse 的诊断上是假话，且 E049 已按 plain 义发出去过。§3.5.2 块语句里嵌套那条同判（C1 的全部 jump 规则共走 `collect_block_jumps`，2026-10-15 起） |
| RSC-E053 | C1 | 多包 receive 别名在它的**绑定作用域之外**被引用（§6.5 + §3.5.2，`docs/05` P1-21，2026-10-16 落地）：`g1.W1.A` 这一族要到 `jump sync g1` 才由组结果解包成 `let v_...`，而那条解包写在**这条 sync 所在的那一层块里** ⇒ 块外的语句、以及同块里排在它之前的语句都看不见这个别名。诊断给出引用位置、生效的那条 sync 的位置与两种改法（把引用挪进那一层块里、且排在 sync 之后 / 把 `jump sync` 提到引用那一层或更外层）；group 创建了但整份 Cell 一条 sync 都没有时换成点名「从未绑定」（这种情况说「在作用域之外」是假话）。覆盖面 = gen 侧 `rewrite` 的调用点集合（`out` 实参、`let` 与透传语句、`jump` 的条件/实参/`over`/`concurrent_limit`、`exit` 实参、Cell 内 `extern rust{}` 块体），**不含** `return(<键> -> <别名>)`——那两支名字 gen 原样发射、不做重写；引用识别**有两份**：与 C4 共用的那份词法扫描（`ownership::read_idents`）偏向**漏报**（`.` 之后的字段名不算引用；闭包形参表之后的表达式自 2026-10-16 起照扫、形参名按绑定处理，`docs/05` P1-25 ①；赋值右端或实参位置直接写出的单表达式块自 2026-11-28 起照扫，块内 `let`、`match` 臂、结构体字面量与宏体仍不猜，`docs/05` P1-25 ②），而 §6.5 的点号全路径那一拼由 `contracts::dotted_alias_reads` **单独**扫一遍（2026-10-19 落地，`docs/05` P1-36）——刻意**不**把「`.` 之后算读取」改回共用的那一份，因为那会同时动 C4 的判定面（`ret.A` 会被记成一次读取），那是第二个因素。漏掉的那几格照旧由 rustc 加反映射兜住。改前这一格是 `check OK` 退 **0** 加 `build` 退 **2**（rustc `E0425: cannot find value`）。与 P1-20 那句裁定（§3.5.2 块语句就是 group 与多包别名的绑定作用域）读的是同一条代码事实：那条收的是创建者与 sync 那一侧（E035 / E044），这一条收的是引用者那一侧。**2026-10-19 起多包键还有第二种拼写**（照声明逐字写的点号全路径 `g1.W1.A`，§6.5，`docs/05` P1-22 落地），它同样重写成 `v_<id>`、**同样受这条作用域判据约束**（同日 `docs/05` P1-36 补齐）：认的是「整串等于本 Cell 声明过的 `pkg.name`」那一形，越界时报的仍是那个**别名**（写 `as` 时是 `as` 给的名字），比较用的判据 `binding_reaches` 一字未改。词法走法逐字对着 gen 的 `rewrite` / `longest_path_hit`，因此反面闸门三格都不算读取、也不发本码：`ret.A`（排在 `.` 之后的真字段访问）、`g1 . W1 . A`（带空格，gen 那边同样不构成一条路径）、字符串与注释里的同一串（gen 整体透传）。⇒ 这一族今天两种拼写都在契约期退 **1**，不再是「别名退 1、点号走到 rustc 退 2」 |
| RSC-E054 | D2 入边（码值登记在 check 号段，**发出方是 `rscel-cli`**） | **同一个无注解 receive 键从不同入边收到互相矛盾的类型**（§12.1 + D2「绝不猜」，`docs/05` P1-28，2026-10-18 落地）：S2 的类型化调用约定只能给这个键写**一个**类型，而 `TypeEnv::build` 的口径是「第一条推得出的边签下槽位、后来者不覆盖」⇒ 改前这类程序 `check` 退 **0**、`build` 退 **2**，诊断换成 rustc 的 `E0308: mismatched types`，位置反映射回 `cell main @ 8:10`（那一行的**行首**，既不点名是哪个键、也没说两侧各是什么类型），而 `.rs` / `.map.json` 已经落盘。现在发 **RSC-E054** 退 **1**、三件产物一个不落，位置报在**对不上的那一侧**那条实参自己上，`detail` 给出两侧各自的出身（``cell main @ 8:52 的实参 `v` ``）与两种修法（给键补注解 / 把各条实参改成同一类型）。四道闸门按 P1-28 点名的反例面各自钉住：① 两侧类型相同不报（比较口径 = 去全部空白 + 剥 `&` 之后的生命周期段，所以 `Vec< i64 >` 与 `Vec<i64>`、`&'static str` 与 `&str` 都算同一个类型）；② 键上写了注解 ⇒ 注解定音（D2 规则 1），两侧不符仍交 rustc 按注解去查，那条错误位置更准，不该被新码顶掉；③ `jump loop` 按位置刷新**本 Cell** 形参（§9.2），不跨 Cell ⇒ 不是入边；④ 多包键 `g1.W1.A` 的类型来自兄弟实例的输出契约（S4 late binding），不参与这张表。另有一条**可靠性**闸门是落地这批自己加的：D2 里唯一「按运算符猜」的那条规则（`operator_type`）给出的近似值一律不作矛盾证据 —— 少了它，`1 + items.len()` 与 `items.len()` 这种两侧真类型都是 `usize` 的**合法**程序会被挡在门外。**为什么发出方在 cli**：判据的证据是「每条入边实参推出的类型」，那张表出自 `rscel-gen` 的 D2 求解器，而 `rscel-check` 只许依赖 `rscel-parser`（硬约束）拿不到它，把求解器搬进 parser 又违反 parser 模块头那句「parser 不做语义检查」；cli 同时依赖两侧，由它把 gen 的结论翻成一条 `Diagnostic` 挂在 check 那一批后面。**五个入口同一批诊断**：`check` / `build` / `graph` / `trace` 与 `edit` 的 `/api/check` 都走 `rscel_cli::check_all` ⇒ 退出码一致（P2-④ 的口径延伸到新码） |
| RSC-E055 | C1 | 同一个 Cell 内各条 `exit go with` 交回的**键集**必须相同（§5.3 + §6.1，`docs/05` P1-37，2026-10-19 落地）：`Ret_<名>` 的字段表是本 Cell 全部出口的键**并集**（自 P1-24 起并集也认 §3.5.2 块语句里那些，两侧读同一张递归扫描表），而每一条 `exit` 只构造自己那几个键 ⇒ 只要存在两条键集不等的 `exit`，就必然有至少一句 `return` 交不齐字段。改前实测（`target/scratch/p124/samples/s11_diff_keys_both.rscel`）：`check OK: 1 cells, 0 errors` 退 **0**、`build` 退 **2**，报的是两条 rustc `error[E0063]: missing field`（`v` 与 `w` 各一条，位置分别映射回两条 `exit`），既没说这是语言错误也没点名"缺的键由另一条在第几行供"。现在**逐条**发诊断（与 rustc 那两条一一对应，合成一条就逼用户自己数）、位置落在各自的 `exit` 那一行，`detail` 给出两种改法（让每条 `exit` 交回同一组键，缺的值先在上面 `let` 出来 / 走不到那条出口的那一支改成 `die;`）。**为什么契约期拒绝而不是补字段**：把缺的字段做成 `Option<…>` 改的是 §6.1 的返回契约本身，用 `Ret::default()` 填零是 E048 那次裁定明令禁止的静默降级（D2「绝不猜」同一条红线）⇒ 没有第三种自洽填法。三条边界各带反面闸门：① **只比键集不比类型**（同键不同类型归 gen 的 D2 求解器那一族，`E054` 管的是入边那一侧）；② **不管终止性**（一条 `exit` 终不终止本 Cell 归 §3.7 / E010，P1-24 的 (a)① 已裁 —— 不终止的那条照样发射、照样要填字段表，所以本码与 E010 收费面不相干）；③ **键名推不出来的那一条不参与比较**（`exit go with(n - 1)` 既不是标识符又没写 `-> 键`，它自己的键集还没定，拿它去比并集会歪报成"键集不对"；那一格**已关闭（2026-10-19, `docs/05` P1-39, commit `32af081`）**：E040 的扫描面现在也认 `exit` 实参，那一行先被它拦在契约期（退 **1**），所以本码拿不到一条键集未定的出口去比并集；这条排除**照旧留着**，反面闸门 `e055_does_not_charge_a_site_whose_key_is_not_derivable` 现在钉的是「发了 E040 也不许再叠一条 E055」）。空实参表 `exit go with()` 是**合法键集 ∅**、不是"跳过"，所以它与非空并集相遇时照样收费 |
| RSC-E900 | build（rustc 反映射） | rustc 的错误落在生成文件的**可映射区间**，位置已按 `.map.json` 换回 DSL 的 `cell <名> @ 行:列`（§15.2 / 附录 B）。发出方是 `crates/rscel-cli/src/errmap.rs` 的 `CODE_MAPPED` **字符串**，不是 `Diagnostic`；码值 900 登记在 `rscel_parser::diag::code::E900`，两头由 `errmap::tests::two_heads_of_e900_e901_agree` 钉成一致。rustc 把主 span 指进**宏展开体**时，位置改由展开链的调用点给出，见本节末「rustc 反映射的边界：宏展开」 |
| RSC-E901 | build（rustc 反映射） | rustc 的错误落在 `extern rust {}` 区间内：**不做反映射**，原样带出 rustc 位置并说明为什么不能映射（§15.2 / 附录 B）。发出方是 `errmap::CODE_IN_EXTERN`，与 `code::E901` 同上钉住。经宏展开命中 extern 区间时额外补一句调用点在生成文件的位置，见本节末同一节 |
| RSC-W001 | reach | cell 不可达（孤立）。入边的统计面含 §3.5.2 块语句里那条 jump（2026-10-15，`docs/05` P1-15）：**只被块里的 jump 指着**的 Cell 不再收这一条 —— 改前它是假告警（实测 `RSC-W001: Cell `side` 不可达；…未被任何 jump 目标引用`，而引用就写在同一个 Cell 的 `if x > 0 { jump side … }` 里），用户照着删掉的就是一个真在被调用的 Cell |
| RSC-W002 | C1 | over 集合运行期未知，多包 receive 取前 N |
| RSC-W003 | §11.3 入口 argv | 入口 Cell 的 receive 键**承载不了命令行实参**，两类形状各一条：① 显式注解的类型不在 argv 白名单里（生成物落 `Default::default()`，实参被丢弃）；② `Vec<String>` 与别的键混用（它不消费自己的位置 ⇒ 别的键与它读同一批实参）。告警级、不阻断，`check` 仍退 0，`build` 同批打印。判据与生成物共用同一份白名单（`crates/rscel-parser/src/argv.rs`）；语义、边界与实测见 §11.3。与 W004 同族，所以本行也按 §15.1 渲染成 `RSC-W003`（2026-10-15 之前终端打的是 `RSC-W3`，补零口径见本表末尾那条已修的缺陷，`docs/05` P1-11） |
| RSC-W004 | C1 | `jump and` 的实参键不在**任何**目标的 receive 键里（多余实参：照旧求值、副作用保留，但这份值没有子实例接收；§7.1 第 2 条 / §10.5）。告警级、不阻断，`check` 仍退 0。2026-10-15 之前四个子命令（`check` / `build` / `graph` / `trace`）都把它渲染成 `RSC-W4`（少两位零），那是本表末尾那条补零缺陷，不是另一个码，现已统一成三位；2026-10-12 之前 `graph`/`trace` 打的是三位数，见本表末尾「2026-10-12 补」 |
| RSC-W060 | C4 | 小 POD 上显式 `force read with`（§8.3 的那条豁免通道，仍建议改 `go with`）。**告警级、不阻断**，`check` 仍退 0，`build` / `graph` / `trace` 四个入口同一条文本逐字同形。发出点：`crates/rscel-check/src/ownership.rs` 的 `apply_jump_args`（`Some(TransMode::ForceReadWith)` 那一支），码值登记在 `rscel_parser::diag::code::W060`。判据与 E063 **同一格**（问 `receive(x: i64)` 的**声明类型**）⇒ 非 POD、无注解、`force go with` 三种形状都不发。2026-10-15 落地（`docs/05` P3-6，2026-10-13 裁定取 (a)）；在此之前它是「有常量、无发出点」的静默豁免 |

> **告警级诊断在 `rscel build` 与 `rscel check` 里逐字同形**（2026-10-12 落地，`docs/05` P2-④）。
> 过去 `build` 只在**有错**时渲染诊断，于是上表的 W001/W002/W003/W004/W060 在日常路径上最常用的
> 那个入口整条消失 —— 同一份程序 `check` 报 W004 而 `build` 一行不出。现在的形状：
>
> | 路径 | 输出 | 退出码 / 产物 |
> | --- | --- | --- |
> | `build`，只有告警 | 逐条 `RSC-W…` 行 + 一行 `check: <N> cells, 0 errors, <W> warnings`，排在 `Generated …` 之前 | **0**，`.rs` / `.map.json` / `.exe` 照常产出 |
> | `build`，有错误 | 逐条 `RSC-E…` 行 + `check failed: <E> errors`（**本次未改**） | 1，三件产物都不落 |
> | `check` | 逐条诊断 + 同一行计数（无诊断时是 `check OK: <N> cells, 0 errors`） | 有错 1，否则 0 |
>
> 三条路径的**逐条渲染**都走 `crates/rscel-cli/src/lib.rs` 的 `check_report`，计数行走
> `check_count_line`（`build` 的错误路径按既有文本收尾于 `check failed: <E> errors`，
> **不**再拼计数行 —— 那是刻意保持不变的旧输出）——
> **一个渲染口径抄两遍正是这条缺陷的来源**，所以收成一个函数而不是补一个 `if`。
> 编辑器侧同批实测：告警经 sink 进 `/api/build` 的 `stderr` 字段（前端构建页签逐字显示它），
> **不**并进 `mapped` —— 那个数组的语义是「rustc 诊断已反映射回 DSL 位置」，只切
> RSC-E900/E901 两族行，而 check 告警天生就带 DSL 的行列与 cell 名。
> 基准台 `scripts/bench/run.sh` 的「生成物零 rustc 告警」判据同批收紧成**只认 rustc 自己的行**
> （先排除 `^RSC-W<数字>:` 与 `^check: ` 两族自家文本），否则将来任何一条告警改成带
> `warning` 字样的英文就是一次假红；实测数据写在那段脚本的注释里。

> **已知缺陷：码值双头定义（2026-10-11 实测确认，跟踪在 `docs/05` P1-11）**
> —— 同一节里那条**补零口径不一致已于 2026-10-15 修掉**（裁定取 (a)，读数与回归见本节末尾），
> 双头定义本身按同一次裁定本轮不动。
> 上表里 `RSC-E036` / `RSC-E037` 各出现两次**不是笔误**：`rscel-parser` 的 `diag::code`
> （`crates/rscel-parser/src/diag.rs` 的 `code::E036` / `code::E037`）与 `rscel-check` 的
> `analysis::codes`（`crates/rscel-check/src/analysis.rs` 的 `codes::E036` / `codes::E037`）
> 给**两条完全不同的规则用了同一个数字**。
> 这里从 2026-10-12 起改用**常量名**而不是行号来指位 —— 码表被删过两个零引用常量
> （`codes::E034` / `codes::E038`），行号会漂，常量名不会。
>
> **但"用户看到同一个字符串会混淆"这句本批复核时实测不成立**，真实的缺陷是另一条：
> 两侧的**渲染口径不同** —— parser 的 `Diagnostic::render` 用 `format!("{:03}", code)`
> 补零（`crates/rscel-parser/src/diag.rs` 的 render），check 走
> `rscel-cli` 的 `diag_print::format_diag`，那里是 `{code}` **不补零**。同一台机器、
> `cargo run -q -p rscel-cli -- check` 的实输出：
>
> | 程序 | 实际打印 | 该表登记的 |
> | --- | --- | --- |
> | `cell a; receive(); die; cell a; receive(); die;` | `RSC-E036: cell 名称重复定义：\`a\`…` | `RSC-E036`（一致） |
> | `receive(data: String); jump w read with(data);`（接收端不是 `Arc<T>`） | `RSC-E37: \`read with(data)\` 要求…` | `RSC-E037`（**少一位零**） |
> | `let mut r: i64 = 0i64; jump recurse … return(v -> r) group g;` | `RSC-E36: return 别名 \`r\` 必须…` | `RSC-E036`（**少一位零**） |
>
> → 于是**撞号在码值层（36/37 各两条规则），字符串层反而不撞**（`RSC-E36` ≠ `RSC-E036`）；
> 代价是全表 check 侧的码都少一位零，用户从终端里的 `RSC-E37` 搜不到本表的 `RSC-E037`。
> 这条比"同号不同义"更影响使用，因为它对**每一个** C1/C2/C4 诊断都成立。
>
> **2026-10-12 补（`docs/05` P2-⑤）**：同一个缺陷当时其实不止"两侧"，而是**三套渲染器、
> 四个子命令两种位数** —— 同一条 W004 在 `rscel check` / `rscel build` 里是 `RSC-W4: …`，
> 在 `rscel graph` / `rscel trace` 里是 `RSC-W004: …`（那两个子命令共用一个
> `graph::print_diagnostics`，把 check 层诊断也交给 parser 的 `render`），而 `rscel graph`
> stdout 的「风险点」那一行是 `api::report` 里手抄的第三种，除位数不同还**丢掉 `detail` 与行列**
> （实测只有 `RSC-W004: <消息>；位置: main`）。现在 check 层诊断在四个子命令里走同一份
> `diag_print::format_diags`、逐字同形，parse 层（词法/语法）仍走 parser 的 `render`；
> 于是"少一位零"这条对本表**所有** check 侧码在每个子命令上都成立，而 P1-11 拍板时
> 只剩两处可改。本段只改渲染器数量，**没有**动任何码值。
>
> 同一批顺带查到 `RSC-E038` **没有任何 crate 发射**（只在 `rscel-check` 的 `analysis::codes`
> 里有一份声明后无人引用；那份零引用常量已在 2026-10-12 的契约码审计中删除），
> 本表原来把它记成「gen 侧：接收/传参类型无法确定」属文档与现实不符 —— 已登记进
> `docs/05`「已知文档与现实的偏差」。**两条修法（统一补零 / 给撞号的规则重编号）都会改动
> 用户可见的码值或码串，属语言面决定，所以本批只登记、不改码**
> （推不出就报错、绝不猜的 D2 同样适用于码值：不悄悄重编号）。
>
> **2026-10-12 契约码双头定义审计（`docs/05` P3，批次做的清点到账）**：全仓库按数字登记的
> 码串共 **36** 个，分处两张表 —— parser 的 `code`（25 个）与 check 的 `codes`（13 个），
> 减去撞号的 36/37 各算一次。审计删掉了两份零引用的重复定义（`codes::E034` 与 parser 的
> `code::E034` 同值同义、`codes::E038` 只有声明没有发出点），并给剩下三处"一个东西写两遍"各立了
> 一道机器检查：跨表撞号集合必须恰好是 `{E036, E037}`（`crates/rscel-check/tests/code_registry_test.rs`）、
> E900/E901 的数字头与 `errmap` 的字符串头必须逐字相等（`errmap::tests`）、
> 每张表内部不得有两个名字撞同一个码串。parser 码表上原有的 18 个 `#[allow(dead_code)]`
> **一个都不起作用**（`pub` 常量从 crate 根可达就不会触发该警告，其中 15 个其实正被
> `rscel-check` 引用），已一并摘掉 —— 「无人按数字引用」改由文字与本表的测试说明。
> **没有任何码值被改动**，用户可见输出一个字都没变。
>
> **2026-10-12 的口径收敛（`docs/05` P2-⑤，改的是渲染器数量而不是码）**：同一条 check 层
> 诊断过去有**三套**终端文本 —— `check`/`build` 走 `diag_print::format_diag`、`graph`/`trace`
> 的 stderr 走 parser 的 `Diagnostic::render`（所以同一个 W004 在 `rscel check` 里是
> `RSC-W4: …`、在 `rscel graph` 里是 `RSC-W004: …`），而 `rscel graph` stdout 的「风险点」
> 那一行是 `api::report` 里手抄的第三种（`RSC-W{:03}` + **没有 `detail`** + `位置: main` 没有行列）。
> 现在 check 层诊断在**四个子命令里逐字同形**（唯一那份 `diag_print::format_diags`），
> parse 层（词法/语法）仍走 parser 的 `render`。所以上面那张「少一位零」的表现在对
> `graph`/`trace` 同样成立 —— 这是**位数统一前的过渡状态**，P1-11 拍板之后只剩两处可改
> （parser 的 `{:03}` 与 `diag_print` 的 `{code}`），不必再四处追。
>
> **2026-10-15 已修（`docs/05` P1-11，裁定取 (a) 统一补零）**：`diag_print::format_diag`
> 的 `{code}` 改成 `{:03}`，与 parser 的 `Diagnostic::render` 同形 ⇒ check 族诊断在
> `check` / `build` / `graph` / `trace` 四个入口以及 `rscel edit` 的页面上都是同一个三位码串，
> **本表就是终端上那一串**，复制过来搜得到。改前逐字读数（HEAD 二进制 `rscel check`）：
> `RSC-E36`（recurse 别名）/ `RSC-E37`（`read with` 不是 `Arc<T>`）/ `RSC-E10`（出口后仍有语句）/
> `RSC-W4`（多余实参）/ `RSC-E48` / `RSC-E49` / `RSC-E51` —— 全部少零，全部搜不到本表。
> 回归：`crates/rscel-cli/src/diag_print.rs` 的两条（位数形状 + **两族渲染器对同一条诊断
> 必须逐字相同**）、`crates/rscel-cli/tests/cli_smoke.rs` 的
> `terminal_diagnostic_codes_are_padded_and_searchable`（八份夹具真起进程，既钉三位、
> 又钉"终端串必须作为本表某一行的键出现"——只钉位数的话，将来出现四位码值时规则就空了）。
>
> **这一支修完之后仍开着的是码值层**：(b) 重编号按 2026-10-13 的裁定本轮不做，
> `RSC-E036` / `RSC-E037` 各两条规则照旧。要如实记下它的**新形状**：改前 check 族少一位零，
> 于是 `RSC-E36`（check 的 recurse 别名）与 `RSC-E036`（parser 的 cell 名重复）在字符串层
> 恰好不撞；位数统一之后**两支都是 `RSC-E036`，撞号第一次变成用户可见**。区分手段只剩
> 消息正文与本表那两行各自的「层」列。这不是补零造成的新问题（码值一直撞），而是补零把
> 它从"检索断链"换成了"同号两条规则"——所以 (b) 仍未做完，`docs/05` P1-11 保持开着。

### 15.2.1 rustc 反映射的边界：宏展开（2026-10-12 实测落地，`docs/05` P3）

反映射拿的是 `spans[].line_start`。代码一旦经过宏展开，rustc 的主 span 指的是
**宏定义体里那一行**而不是 DSL 的调用点，那条行号要么在别人的文件里、要么是宏体自己的行。
本机 rustc 1.97.1（`--error-format=json`）实测三种形状，各自的处理：

| 形状 | 主 span 落在 | 处理 |
| --- | --- | --- |
| Cell 体内 `println!("..")` 类型不符 | `library/std/src/macros.rs:145:23`（**别的文件**） | 主 span 查不到表 ⇒ 沿 `spans[].expanded` **由外向内**找第一个「文件名是本次生成文件且行号有 DSL 位置」的**调用点**，按它出 RSC-E900，并写明「位置取自宏 `println!` 展开的调用点」 |
| 顶层自定义 `macro_rules!`（§3.5.4 的隐含 extern），错在**宏体内部**的字面量 | 同一份生成文件的**宏定义行**（位于 extern 区间） | 主 span 自己就查得到表 ⇒ **RSC-E901，与改动前逐字相同**。链上的调用点（Cell 里 `extern rust { boom!(); }` 那一行）**同样落在 extern 区间**，所以追与不追结论都是 E901 —— 实现只在主 span 查不到表时才追链，少一处改动就少一处回归面（§15.2 对 extern 的口径是「那块文本逐字来自用户」） |
| 同一个自定义宏，错的是**传进去的实参** | 调用点行 | 主 span 直接命中，无需追链 |

三条不变的规矩：

1. **每一级都重新核对文件名**（不是只看主 span 的）——主 span 在 std、调用点在本次生成文件，
   正是这条路要救的形状；反过来，`include!` 进来的别的文件的行号**绝不**因为出现在链上就被映射
   （护栏：`errmap::tests::foreign_file_line_is_not_mapped` +
   `unusable_expansion_chain_invents_nothing`，后者钉的是「链帮不上忙时不硬凑位置」）。
2. **多级展开取最外层**的调用点（DSL 作者真写下的那条语句），宏名按调用顺序全列出来：
   `宏 wrap!/println!` 读作「DSL 里写了 `wrap!()`，它的宏体又调了 `println!`」。
3. **rustc 的原始位置一个字都不丢**（`生成位置:` / `rustc 位置:` 仍是主 span 原样）。
   修的是 DSL 定位，不是替 rustc 改写它说了什么。

RSC-E901 那一支按第 2 条不给 DSL 位置，所以经展开链命中 extern 区间时补的是
**调用点在生成文件里的位置**（`；宏 wrap!/println! 的调用点在生成文件 out.rs:306:5`）——
只剩一个 std 源码行号的话，用户连自己哪一行调的宏都看不见。

改前 / 改后（真机、真 `rscel build`，源文件是三行的 `let bad: Vec<u8> = println!("boom {}", 1);`，
DSL 第 3 行）：

```text
改前：rustc 诊断（位于编译器自身生成区间：内嵌运行时 / 生成器补的控制流，无 DSL 对应位置，
      故不做反映射）: error[E0308]: mismatched types；位置: …\library\std\src\macros.rs:145:23
改后：RSC-E900: rustc 编译错误（映射自 DSL 位置 cell main @ 3:1，位置取自宏 println! 展开的调用点）:
      error[E0308]: mismatched types；生成位置: …\library\std\src\macros.rs:145:23；
      DSL 源: std_macro_in_cell.rscel:3:1
```

改前那句话是**假话**：那个位置既不是「内嵌运行时」也不是「生成器补的控制流」，而 DSL 位置
并不是「无对应位置」——它就在 rustc 给的 `expanded` 里。所以「未映射」的措辞现在按文件名分档：
在本次生成文件里却没有 DSL 区间 ⇒ 仍说「编译器自身生成区间」；文件名根本不是本次生成文件 ⇒
说「位置不在本次生成的源文件里（stdlib / 依赖里的宏定义或其它源码）」。

端到端由 `crates/rscel-cli/tests/errmap_test.rs` 的三条真 rustc 用例钉住
（`std_macro_error_inside_a_cell_maps_through_the_expansion_chain` /
`user_defined_macro_body_error_stays_e901` / `nested_macro_reports_the_outermost_call_site`），
渲染层由 `crates/rscel-cli/src/errmap.rs` 的五条单元测试钉住（四条渲染 + 一条读侧链顺序）。

### 15.3 Cell 形状速查

```
                ┌────────────────────────────────────────┐
                │ cell <name>;                            │
                │   receive(<keys> [as (<aliases>)];      │
                │   <body>                                │
                │   <terminal>: exit go with / die / jump │
                │ cell <name>;                            │
                └────────────────────────────────────────┘
```

### 15.4 jump 形态速查

| 形态 | 用途 | 关键约束 |
| --- | --- | --- |
| `jump T [when c] go with(args)` | 互斥分支 / 入口路由 | 多条互斥命中一条；落兜底 die；**目标只能一个**（多目标 → E049，§6.1）；出口带键时体内不许有带 `when` 的 plain jump（→ E048） |
| `jump loop T [when c] go with(args)` | 原地状态机循环 | T 必须是自身（多目标也是这一条拦，→ E011）；位置刷新；按位置非按键 |
| `jump recurse T [when c] go with(args) [return(...)] group g` | 真递归 | 默认内联 await；不是出口；**目标只能一个**（多目标 → E052，§6.3：一个子实例、一个 `return` 别名，改前静默只跑第一个目标） |
| `jump and T1, T2 [, ...] [when c] go with(args) group g` | 并行派生 | 真并行；非出口；可用 `concurrent_limit`；**多目标与 `over` 互斥**（同时用 → E051，§6.4） |
| `jump sync g` | 等 group 完成 | 同一 group 一次；多源 receive 必须 `g.W*.key` |

### 15.5 所有权速查

| 操作 | 状态转移 |
| --- | --- |
| `receive x: i64` | `x` ← Active（Copy） |
| `receive x: String` | `x` ← Active（owned） |
| `go with(x)` `x` Active POD | `x` 仍 Active（Copy） |
| `go with(x)` `x` Active owned | `x` → Moved |
| `read with(x)` | `x` → Frozen |
| `exit go with(x)` | `x` → Moved |

### 15.6 与 Rust 语义对照

| RScell 概念 | Rust 对应 |
| --- | --- |
| `cell` | `async fn`（同步路径下也是 `fn`） |
| `receive(key1, key2)` | 函数参数 |
| `go with(arg1 -> key1)` | 实参 → 形参的键映射 |
| `exit go with(v -> k)` | `Ok(Ret_x { k: v })` |
| `die` | `return None` |
| `jump sync g` | `join_all(g).await` |
| `read with(big)` | `Arc::clone(&big)` |
| `over coll \|> filter(f) \|> map(g)` | `coll.into_iter().filter(f).map(g)` |
| `concurrent_limit = 32` | 信号量 `Semaphore::new(32)` |
| `force read with` | `Arc::clone`（覆盖自动类型策略） |
| `extern rust { ... }` | 直接嵌入 Rust 块 |

### 15.7 `--debug` 运行期事件速查（§15.3 埋点，2026-10-11 落地）

`rscel build --debug` 的产物会把下表这些事件打到 **stderr**（stdout 不受影响，用户程序
自己的输出照旧）。`@ 行:列` 是 **DSL** 的行列，与 §15.1 诊断、§12.9 映射表同源，
所以专用编辑器（`rscel edit`，构建模式选 `--debug`）能拿一条事件行直接高亮回源文件。

| 事件 | 含义 |
| --- | --- |
| `cell <名> spawn @ 行:列 recv=[键名表]` | 实例创建 + 它收到的 Packet（键名按 DSL 写法，多包键带 `g1.W1.` 前缀） |
| `cell <名> jump -> <目标> @ 行:列 send=[..]` | plain jump 的发送侧 |
| `cell <名> recurse -> <目标> @ 行:列 send=[..]` | `jump recurse` 内联路径（D3）的发送侧 |
| `cell <名> exit @ 行:列 send=[键名表]` | `exit go with` 交回结果，同时是本实例的销毁点 |
| `cell <名> implicit exit @ 行:列 send=[]` | body 以 `jump and` 收尾（fire-and-forget）时的兜底收敛 |
| `cell <名> die @ 行:列` | `die` 触发的 DSL 行号 |
| `group <组名> derive <调用方> -> <目标> limit={} items={} @ 行:列 send=[..]` | 整组派生规模（`limit`/`items` 是运行期真值） |
| `group <组名> permit cell=<目标> acquire` / `... release died=<是否 die>` | 并发令牌申请/归还，**每元素一对**；`died` 是"哪个实例死了"的唯一真相来源 |
| `group <组名> done cell=<目标> slots={} died_in_slots={} @ 行:列` | `jump sync` 处的组完成状态 |

三条口径（都是刻意的，不是没做完）：

1. **`extern rust {}` 块与顶层 Rust item 内部一行都不插**（§9 的逃逸口语义是"逐字透传"）。
2. **`jump loop` 不插**：§6.2 明文它是按键名契约的例外（原地刷新，不搬 Packet），
   而它在热循环里每轮一次，埋上就是每条循环一行 stderr。
3. **release 模式一行都不发**，且 release 的生成物必须与本功能存在之前**逐字相同**
   （含 `.map.json`）——它是 §17 性能门禁的被测对象，埋点渗进去会让分母漂移。
   这条由 `crates/rscel-gen/tests/gen_trace_test.rs` 与一次「HEAD 二进制 vs 本二进制各生成
   9 份 DSL 再 diff」的对照共同钉住（数据在 `docs/05` P2）。
4. `done` 的 `slots` / `died_in_slots` 只统计**被保留的槽位**（§6.4 / D5 让 `slots`
   之外的结果在生成侧就被丢弃）：没有 `g1.Wk` 接收方时它们恒为 `0`，即使真有实例 die。

无组名（没有 `jump sync` 可等）时组名格子给 `(anon)`。

### 15.8 `rscel build` 的增量缓存（§16.2，2026-10-11 落地）

`build` 默认在 `.rscel-cache/` 里缓存 **rustc 的产物**；同一条命令行再构建一次就跳过 rustc：

```
rscel build app.rscel -o app.exe --release              # 冷构建（写缓存）
rscel build app.rscel -o app.exe --release              # 命中：stderr 多一行「增量缓存命中，跳过 rustc（…）」
rscel build app.rscel -o app.exe --release --no-cache   # 既不读也不写，连缓存目录都不建
```

| 维度 | 规则 |
| --- | --- |
| 缓存根 | 从**源文件所在目录向上找**：最近的已存在 `.rscel-cache/` → 最近的含 `.git` 的祖先（项目根）→ 都没有就用源文件自己的目录 |
| 缓存键 | 整次 rustc 调用：生成物字节 + `.rs` 路径 + `-o` 路径 + 完整参数向量 + `rustc -vV` 全文。**逐字段**存成 `identity.bin`，命中要求它**逐字节相等**（目录名里的 FNV-1a 只是索引，碰撞最多白跑一次 `memcmp`）。条目分**两级**放：`.rscel-cache/{不含版本的身份}/{版本的索引}` —— 根那一层的名字里**没有**版本，所以"根不存在 ⇒ 这次调用从没编过"这个判定不必先花一次 `rustc -vV` 的进程启动（本台单测它自己 med 67.5–74.7ms；两级键落地后**带缓存的冷构建只比 `--no-cache` 贵 5.9–27.8ms**，此前是 42.1–62.6ms，四窗 16/16 配对同号，`docs/05` P2-③b）；而版本全文仍然留在 `identity.bin` 里参与逐字节验证，**换工具链不可能吃旧产物**（由 `build_cache_test::the_version_is_verified_byte_for_byte_even_though_the_index_ignores_it` 钉住） |
| 命中时做什么 | 把条目里的 exe 字节写到 `-o`，并**重放同一次 rustc 的 stderr**（NDJSON → 走与冷构建同一个反映射函数，所以 RSC-E900/E901 与告警文本一字不差） |
| 命中时不做什么 | 只不刷新 `<out>.pdb`（同一条命令行的上一次冷构建把它留在同一路径上；真丢了就 `--no-cache` 编一次） |
| 不缓存什么 | 前端（parse / check / gen / `.rs` / `.map.json` / 反映射）**一行都不缓存**，所以诊断与映射表永远是本次实时的；构建失败（rustc 非零退出）也**不进缓存** |
| 失效 | 任何一项不同就是 miss：改 DSL 里影响生成物的东西、改 `--debug`/`--release`、换 `-o` 或 `.rs` 名、换 rustc（含 host triple）。换 rustc 是**另开一个叶子格子**（版本的索引在叶子名上），不是改写同一格，所以旧工具链的条目留在原地等着被 `prune` 淘汰。只改**注释**在 release 档照样命中（生成物没变）；在 `--debug` 档会 miss，因为 §15.3 的埋点把 DSL 的 `行:列` 印进了产物 |
| 条目上限 | 16 个**叶子条目**（按目录 mtime 淘汰最旧的），防止脚本反复换 `-o` 把盘占满；`prune` 同时回收 `v1` 遗留的扁平条目、过期的 `*.tmp-*`，以及被掏空的那层根目录 |

为什么规格 §16.2 字面那套「`<file>.ast.json` + 每 Cell 的 `<cell>.cfc.json` / `<cell>.gen.rs`」没照做，
以及为什么"按 Cell 拆 `mod`"与 §12 的实体展开冲突：实测数据在 `docs/05` P2 ③，
模块头 `crates/rscel-cli/src/build_cache.rs` 里逐条写明。

### 15.9 内嵌执行器 `__rsc_block_on` 的形状（S1 选型，2026-10-11 实测定形）

只有透传 Rust 里出现 `.await` 的 Cell 才生成 `async fn`（§12 / 批次 A 的规则）。同步 Cell
调 async Cell 时，调用点不发 `.await`（同步函数体里没有 async 上下文），而是用嵌入的
极简执行器驱动：

```rust
#[inline(never)]
fn __rsc_block_on<F: std::future::Future<Output = T>, T>(fut: F) -> T {
    // Waker = Arc<Sig{ Mutex<bool> + Condvar }>；不用忙等。
    let mut fut = std::pin::pin!(fut);      // ← 栈上 pin，不是 Box::pin
    loop {
        /* 先清标志再 poll，避免"poll 期间置位 → 无条件挂起"的丢失唤醒 */
        if let Poll::Ready(v) = fut.as_mut().poll(&mut cx) { return v; }
        /* 否则在 Condvar 上等 wake */
    }
}
```

| 维度 | 规则 |
| --- | --- |
| 挂起 | `Condvar::wait`，**不忙等**；先清标志再 poll，避免丢失唤醒 |
| future 住在哪 | **调用线程的栈帧**（`std::pin::pin!`）。改成这样之前是 `Box::pin`，实测堆指针让 async 热循环每轮多 5 条穿过那个 Box 的存储，同窗单因素慢 **14%–17%**（`docs/06` 实验八：`GEN_nobox` 两窗 −16.6% / −14.2%，落地后反向复测 `GEN_box` 四窗 +18.1% / +18.9% / +18.9% / +17.2%） |
| `#[inline(never)]` | 保留。把执行器改成 `inline(always)` 实测打平（`GEN_alwaysbo` 两窗 0.981x / 1.021x，带内），而保住它让每个生成程序的栈帧只多一层 |
| async Cell 的展开 | **不做**，且是数据判掉的：`GEN_block`（body 展开进调用点的 `__rsc_block_on(async move { .. })`）与 `GEN_always`（只给 `async fn` 加内联提示）都打平或更慢。原因是 `jump loop` 原地循环让 Cell 的 `async fn` 边界整个运行**只被进入一次** |
| 边界（照实写） | 跨 await 存活的状态现在占调用线程的栈。执行器不递归，Cell 的 future 只装 DSL 局部，因此有界；用户在 `extern rust` 里**声明大数组并跨 await 持有**才会顶到这条线，而目前没有任何诊断提示那种写法 |
| 比值 | 本形状与同构手写（`bench/async_step_fn_hand.rs`，含同构执行器）两窗 **99.76% / 101.23%**，见 README 限制表「async 形状」那一行与 `docs/06` 实验八 |

### 15.10 `rscel edit` 本地服务的传输契约（§16，2026-10-12 实测校正）

`rscel edit` 起的是一个**每连接一条线程**的 `127.0.0.1` HTTP/1.1 服务（零依赖 ⇒ 没有
hyper/axum 可用）。对客户端可观察的契约如下，逐条都有回归测试
（`crates/rscel-cli/tests/editor_test.rs`，真发 TCP 请求、不打桩）：

| 项 | 契约 | 为什么这一条 |
| --- | --- | --- |
| 请求体上限 | **4 MiB**（`Content-Length` 声明值超限 → 400 带理由） | 源码编辑器的单请求不该更大 |
| 请求头上限 | **64 KiB**（请求行 + 全部头，逐行计预算；取满预算仍没有换行 → 400） | 卡住「没有换行的恶意请求行」的内存，**只卡头部** |
| 请求模式 | 每个连接都是 `Connection: close`，响应必带 `Content-Length` | 没有 keep-alive 状态机要维护 |
| **`/api/build` 在会话内串行** | 同一个 `rscel edit` 会话的两次构建**不会同时跑**：整条流水线（写中间文件 → rustc → 链接 → 运行 → 回填产物表）握着一把会话级锁。别的端点（`check`/`graph`/`trace`/`save`/`source`）**不**在这把锁后面，不会排在构建之前或之后。**代价实测**：热缓存命中路径下单点 min 0.1146 s，同会话并发两点时先回的 0.1334 s、后回的 0.2294 s ⇒ 后一个多等 ≈0.10 s（冷构建那一档才是 0.6–0.74 s） | 每连接一条线程 ⇒ 请求是并发的，而 §16.2 的稳定产物名 `{prefix}-last` 让同一会话的两次构建**共用同一套中间文件**；`build_json` 第一段是「写 `{stem}.rscel` → 读回来再 parse」，后写入的那份会被先构建的那份读进去 —— 两边都退 0，用户拿到的是**另一个程序**的运行结果（`docs/05` P2-⑩，2026-10-12 实测 10/32 线程串内容、本批 HTTP 层 6/6 轮至少一侧为空结果）。串行是三条候选里唯一同时保住稳定名与那条 3.85x–4.02x 缓存收益的（另两条都等于每次必 miss）：钉在 `crates/rscel-cli/tests/build_serial_test.rs`，撤除实验做过（摘掉那行锁 ⇒ 同一台子 4 次跑 4 次红） |
| **`/api/build` 的 `exit`** | **这次点 build 的最终结果**，不是"编译成功"那一位：① 编译阶段就失败 ⇒ 逐字保留编译那一档的码（1 前端错误 / 2 rustc / 3 写盘 IO），而且**产物一次都不运行**；② 编译成功、产物退出码非 0 ⇒ **透传产物自己的码**（101 = 生成物里的 `panic!`，2 = 入口实参解析失败）；③ 产物跑不起来、或进程结束却读不到退出码 ⇒ **3**（对外表里既有的"IO 错误"那一档，不新增码值）。于是前端那一枚 pill 的 `r.exit === 0` 才真的等价于它写的字面意思"构建+运行 OK" | 改前 ② ③ 两档只往 `stderr` 追加文本、不回写 `exit` ⇒ **单个请求也成立的静默成功**：实测响应逐字 `"exit": 0` + `"stdout": ""`，而 `exePath` 指向一个**真存在**的产物（这一格因此与 P2-⑩ 的"文件没了"不同根），页面于是绿 pill 配空输出页签（`docs/05` P1-14，2026-10-16 落地，口径取 (a) 而不是新增 `runExit` 字段）。**代价，写明**：`1/2/3` 这三个数现在编译侧与产物侧都能给出，单看 `exit` 分不出是哪一步；分得开的是同一份响应的 `stderr` —— 编译阶段失败时 `产物退出码` 与 `RSC: 运行产物 … 失败` 两行**一个都没有**，运行阶段失败必有其一（`stdout` 两臂都是空的，不许当判据）。钉在 `api::tests` 五条映射（含反向闸门"编译失败时 spawn 一次都不许被调用"）+ `editor_test::a_product_that_panics_at_runtime_is_not_reported_as_a_successful_build`（真起 rustc 真跑产物，断言不只看 `exit`：还断 `stdout` 为空、`stderr` 含 `产物退出码 Some(101)`、产物文件真存在、页面判据仍是 `r.exit === 0` 那一处）；②③ 里 ③ 那两档只能测映射本身 —— "系统拒绝启动一个 rustc 刚成功写出的镜像"从外部造不出确定性形状，所以 `spawn` 留了注入点 |
| 读超时 | 15 s，且 **accepted 套接字显式设回阻塞** | Windows 上 `accept()` 继承 listener 的非阻塞标志 ⇒ `set_read_timeout` 形同虚设 ⇒ 「body 这一刻还没到」直接 `WSAEWOULDBLOCK` → 400 → 关闭 → 客户端后续 body 撞 RST。**这就是「点了 build 没反应」的根因** |
| 关闭语义 | 请求**没读到底**时先把残留排空（200 ms 空闲上限 / 8 MiB 总量上限），再写响应、再关 | Winsock：带未读数据 `closesocket()` = abortive close（RST），RST 把服务端刚写出去、客户端还没读走的响应一起作废 ⇒ 连 400 的理由都露不出来 |
| `/api/save` 的**写根** | 只允许写「启动时那个文件本身」、「写根直接下面」的 `.rscel`，以及**本会话上一次由这两格落成的那一个**（`docs/05` P1-34，见下一行；放行的是"刚才白名单允许写过的那一个文件"，不是"某个目录下的任意文件"）。写根 = `--workdir <目录>` 所指；没给则是**启动文件自己的父目录**，不带文件启动时才退回进程 cwd。`--workdir` 指到不存在的东西 ⇒ **启动即退 3、不占端口**（`docs/05` P1-9；维护者 2026-10-13 裁定 (a)+(b) 一起做，2026-10-15 落地） | 改前那一格：`edit <doc>/named.rscel` 配 `file=brand_new.rscel` 写到**进程 cwd**（登记时是仓库根），而用户预期是文档旁边。拒绝面实测逐字未变（`..`、已存在的子目录、错后缀三格仍 400 且理由串相同），10 份入库 DSL 的 `.rs` 与 `.map.json` 两臂**逐字节相同**（生成器不在改动面上）。钉在 `api::tests` 两条 + `cli::tests` 一条 + `serve::tests` 两条 + `editor_test` 两条；其中「写根默认跟着文档」那两条必须自己构造 `EditOptions` —— 复用注入了 `workdir` 的旧 helper，那一格在测试视野里根本不存在（撤除打靶实测：只改 `Session::new` 那一行时，纯判路径形状的单测**照样绿**） |
| **给用户抄的路径文本** | 会话印出去的每一串**位置**统一走 `api::path_text`：Windows 上**剥掉 `\\?\` verbatim 前缀**（`\\?\UNC\server\share` 剥回 `\\server\share`，`\\.\` 设备名不动）、**分隔符统一成 `\`**；非 Windows 上**恒等**（那里 `/` 是唯一分隔符、`\\?\` 是一个合法文件名，改了会造出一个不存在的路径）。覆盖的站点 = 启动横幅两行（`文档:` 与 `可写范围:`）、`--workdir` 那句启动错误、`/api/save` 的三条拒绝理由与回执 `已保存到`/`file`、`/api/build` 的 `rsPath`/`mapPath`/`exePath` 与两行运行期说明。**唯一不走这一套的是把用户 POST 上来的 `file` 原样回显的那句**（「`{x}` 后缀不符」），那句的判据是"你说的就是这几个字" | 为什么剥前缀**不弱化**上面那行白名单：安全边界靠的是 `save_target` 拿 **canonical 值做比较**，与打印用哪个无关；剥完前缀剩下的仍是判据实际比过的那个数（symlink/junction 已解析），而候选「改印用户以为的根」会在 junction 场景对不上用户放文件的位置 ⇒ 文案会说谎。`docs/05` P1-17，2026-10-18 批次裁定取 (b)。两臂逐字读数（台子 `bash scripts/bench/save_path_text.sh`，改前 `e4698cf3…` / 改后 `ea45ebd3…`，同一脚本同一夹具；判的是**解过 JSON 转义**那一份，原始 body 里 `\` 写成两个 ⇒ 直接判"不含 `\\?\`"会恒真）：400 文案的 `\\?\` 出现次数 **2 → 0**、`已保存到`/`file` 的混分隔符 **1 → 0**（改前逐字 `D:/…/doc\brand_new.rscel`）、横幅由 `D:/…`（与回执两套形状）改成与回执同一套。钉在 `api::tests` 四条 + `serve::tests` 一条 + `editor_test::the_save_endpoints_answer_with_paths_a_user_can_copy`；六刀撤除矩阵 A1…A6（整条撤 / 只撤剥前缀 / 只撤统一分隔符 / 横幅接线 / `--workdir` 接线 / 回执接线）每刀在 `--lib` 侧都有红（7/6/2/1/1/1），HTTP 侧 A1/A2/A3/A6 各 1 红、A4/A5 是 stdout 面结构性不涉及 HTTP。**白名单五条拒绝一字未改**：10 份入库 DSL × `check`/`graph`/`trace` 三路 **30/30 逐字节相同、退出码相同**（`rscel-parser`/`rscel-check`/`rscel-gen` 不在改动面上 ⇒ 生成物两路不跑是结构性的） |
| **回执的形状 = 入口的形状**（`/api/save` 的 `file` 与 `/api/initial` 的 `file`） | 两处交回的都是**判据比过的那一份全路径**（canonical 之后再过 `path_text`）。页面把它存进 `state.file`（`editor.html` 的 `boot()` 与 `save()`），下一次保存原样 POST 回来时必然还在白名单里，所以"在页面上按第二次保存"与"相对带目录启动之后第一次保存"都落得下去。`/api/initial` 那一格在 canonical 解不开时**退回原样那串字**而不是报错：它是回显不是判据，判据在 `save_target` 里自己会再算一次，把一份读得进来的文档弄成 4xx 等于让用户失去编辑器 | 改前两条形状都对不上入口：① 绝对启动 + 另存新文件 ⇒ 回执是那文件的**全路径**，而绝对路径那一支只认启动文件 ⇒ **第二次按保存必 400**，理由逐字 `绝对路径只允许启动时指定的文件：…\named.rscel`，页面上只是状态栏换一行红字；② 相对带目录启动（`rscel edit target/…/doc/base.rscel`，2026-10-18 在机器上残留的 stress 服务命令行里实测到这就是真人用法）⇒ `/api/initial` 交回命令行那串**相对**字，回传时被当成"相对写根的名字"再拼一遍写根 ⇒ **第一次就 400**，理由里那串目录套了两层（`目录不存在或不可解析：…\doc\…\doc`）。**写面一格没宽**：`..`、NUL、后缀、"只许写根直接下面"四条拒绝一字未改，同目录里另一个 `.rscel` 的绝对路径照样 400（反向闸门，A5 那一刀实测把它打红）。**代价写明**：`last_saved` 是会话内存态，重启 `rscel edit` 即失效（与 P1-9 那句"写根跟着文档走"同样只在会话内成立）；且只记**最近一次**落成的目标 —— 页面同时只有一个 `state.file`，够用。`docs/05` P1-34（原登记号 P1-30，与饱和压测批撞号后按 `e86a413` 的先例改号），2026-10-18 批次裁定，维护者可覆盖、不构成执行前置。钉在 `api::tests` 四条 + `editor_test` 两条（真 HTTP 连按三次保存、相对启动从第一次就落得下去）；五刀撤除读数 = A1 撤放行 **2 lib + 2 HTTP**、A2b 落成后不记 **2 + 2**、A2 回执印原样那串 **0 + 1**、A3 `initial` 交回原样 **0 + 1**、A5 把放行从"那一个文件"放宽成"那一个目录" **1 + 1**（A2/A3 在单测侧零杀伤是结构性的：api 层回执判据的夹具都是绝对启动，`is_absolute()` 恒真；被撤的那一格只有真请求才走得到）；A4（把解不开时的回落改成空串）**2 + 0**，回落那一支真会话走不到（`Session::new` 先读文档），所以 HTTP 侧零杀伤同样是结构性的、不是闸门没牙 |
| **谁能发 `file=""`** | 空串 = 「存回启动时那个文件」这一条**只由 curl/脚本类客户端使用**。页面从 2026-10-18（`docs/05` P1-35）起不再发它：`save()` 在 `state.file` 为空时先向用户要一个**新文件名**（写在写根直接下面，后缀必须是 `.rscel`），取消或只敲空白 ⇒ **一个请求都不发**；`#example` 的 change 处理器仍然置空 `state.file`（那是"这份正文不属于任何文件"的正确表达），但标题栏同时写「样例：<名> —— 未命名，保存要新文件名」。**服务端那一支一字未动** | 改前是一条**数据丢失**形状，而且两半各自都被测试钉着：① `editor.html` 的样例处理器逐字 `codeEl.value = EXAMPLES[k]; state.file = null;`，于是 `save()` 发的逐字是 `file: state.file \|\| ""` = 空串；② `api::save_target` 第 1 条把空串定义成「存回文档」，`editor_test::a_session_started_with_a_document_saves_next_to_that_document` 逐字断言 `file=""` 拿 200 且文档内容 = 发过去的正文。拼起来 = 换个样例按一下「保存」，用户的文档被样例正文整份替掉，没有确认、没有撤销、也没有备份 ⇒ 判据必须排在**发请求之前**才可能零写入，而契约面（服务端）与便利面（前端）冲突时改后者是 §16 一族一贯的口径。钉法两半：模板侧五条（那一形消失 / 要名字排在 POST 之前 / 取消与空白名各自 `return` / 标题栏写明代价 / **用了 `dest` 就得有 `dest` 的声明**）在 `…the_page_asks_for_a_name_before_saving_an_unnamed_document`，数据侧（新名字落文档旁边、启动文档逐字节不动、`file=""` 仍然覆盖文档 = 契约未变）在 `…saving_under_a_new_name_leaves_the_start_document_alone`。**撤除打靶七把**（台子 `target/scratch/p135/run_knives.sh`，动作清单 `logs/p135_ablation.log`）：A1 撤整条闸门红在 `editor_test.rs:1975`、A2 撤「取消不发请求」红在 `1985`、A3 把闸门挪到 POST 之后红在 `1983`（`ask=32719 post=32603`）、A4 撤标题提示红在 `1996`、A6 撤 `state.file = null` 红在 `1995` —— **五刀各红在不同断言行**，不是同一条断言互相兜住；前端那五刀在 `api::tests` 侧零红是结构性的（页面文本不参与服务端判据）。A5 是**反向闸门**（把服务端那一支改成拒绝空串）⇒ **两侧各红 2 条**（`api::tests` 2 + `editor_test` 2），钉住"这一条不许在服务端修"。**A7 抓出的是这一族闸门本身的盲区**：只删 `let dest = state.file;` 那一行（`file: dest` 仍在用）⇒ 头四条断言**全绿**（`绿=2 红=0`）而页面上按「保存」当场 `ReferenceError: dest is not defined` —— 静态断言数的是串，看不见引用。补上第五条（"用了 `dest` 就得有 `dest` 的声明"）后同一刀 ⇒ `1991` 红（`left: 0 right: 1`）。剩下的同类盲区（其余标识符的声明/使用一致性）已登记 `docs/05` **P2-㉕**。**真页面实测**（`rscel edit` 起在临时端口、夹具文档 sha1 `8d6cd765…`）：样例态点两次真「保存」不给名字 ⇒ 网络里**只有** change 处理器自己的 `/api/check` 与 `/api/graph`，`/api/save` **0 次**；给名字（那一串是替换 `window.prompt` 的返回值注入的 —— 这个浏览器 surface 的原生弹窗拿不到，`handle_dialog` 两次都报 `No open dialog found`，页面闸门/`api()`/fetch/服务端/磁盘全是真的）⇒ 新文件落在文档旁边、**启动文档 sha1 逐字未变**、第二次保存不再问且落同一个文件。服务由 `target/scratch/p135/probe_server.sh` 起与收（按「夹具目录 + 端口」反查真 PID，`docs/12` L-19），事后存活 **0**，压测批那 10 条残留服务一条没碰 |
| 来源边界 | `Host` 必须回环、`Origin`（存在时）必须回环（含拒 `null`），路由**之前**判，响应一律 `X-Frame-Options: DENY` | 见 §16 与安全边界四条 |
| `Expect` 头 | 只有值是 `100-continue`（大小写不敏感）**且服务确实要去读请求体**时，才在 `read_exact` **之前**回一行 `HTTP/1.1 100 Continue\r\n\r\n`；值里**含任何本服务没实现的期望**时直接回 **417 Expectation Failed**（JSON 里点名那一个），而且**请求体一个字节都不读**（`docs/05` P3-7，2026-10-13 裁定取 (a)、2026-10-15 落地）。判据排在读体动作**之前**、对**所有方法**生效（`GET /` 带未知期望改前是 200），并且排在 `Content-Length` 那三道拒绝与来源边界 403 **之前** —— 期望不成立就是整个请求作废，声明长度对不对已经无所谓。期望值按 RFC 9110 §10.1.1 与 §7.2 拆成**期望名列表**：逗号分隔、每个名字切在第一个 `;` 之前（`;` 后面是参数，参数值里合法地可以再有 `=`）、多个 `Expect` 头视作逗号拼接、大小写与首尾空白不敏感；空段（`Expect:` 空值、尾随逗号）**不产生期望** ⇒ 既不 417 也不 interim；要被拒的请求（缺 `Content-Length` / 声明值非法 / 超 4 MiB）**不许**先说"请发" | RFC 9110 的客户端收不到 interim 就等自己的 expect-100 超时才发体。2026-10-12 实测（同一台、同一窗、两个二进制只差那一行、同一条 curl 命令、2 MiB 体）：不回 interim 时 `time_total` min **1.2525 s**、回时 min **0.2061 s**，两臂分布不重叠；`-v` 往来多出一行 `< HTTP/1.1 100 Continue`。**这一格是"客户端那 1 秒定时器有没有被触发"，不是性能比值判定** —— 被回 interim 那一臂的轮间差 46.8% 过不了本仓库 15% 复现线，所以不声称倍数（原始读数与作废重测记录在 `docs/05` P2-③e）。浏览器 `fetch` 不发这个头 ⇒ 编辑器主路径的可见形状不变，受益的是 curl/脚本类客户端。钉在 `editor_test` 的**七条**（P2-③e 那三条：`an_expect_100_continue_gets_an_interim_before_the_body_is_read` / `a_post_without_expect_gets_no_interim_response` / `a_declared_oversized_body_with_expect_is_refused_without_an_interim`；P3-7 这四条：`an_unknown_expectation_token_gets_417_before_the_body_is_read` / `an_unknown_expectation_token_is_refused_on_get_too` / `a_mixed_expectation_list_is_refused_without_an_interim` / `an_oddly_written_100_continue_still_gets_its_interim`），期望名那一层的语法另有 `serve.rs` 的单测 `expectation_names_follow_rfc_9110_comma_list_and_semicolon_parms`；每条都做过单因素撤除打靶。**417 这一支的两臂逐格读数**（同一台、同一脚本，改前 = HEAD 二进制 sha1 `def37e49…`、改后 = 代码 commit `fe03fe5` 的树 `9059800c…`（记账那棵树上又用只差注释的 `12e72a53…` / `8e98b0a4…` 各复跑一遍，十格状态码逐字一致））：`POST /api/check` + `Expect: 999-never` **200 → 417**、`GET /api/check` + 未知 **405 → 417**、`GET /` + 未知 **200 → 417**、`Expect: 100-continue, 999-never` **200（而且客户端白等 1.0073 s 的 expect-100 超时）→ 417**、`Expect: foo=bar; x=1` **200 → 417**、非回环 `Host` + 未知令牌 **403 → 417**（两支都在副作用之前：不写文件、不起 rustc）；三格正例一字未变：`Expect: 100-continue` 与 `Expect:  100-Continue ` 都是 **interim + 200**、`Expect:` 空值仍是 **200**。**读数里 417 那几格是 0.216–0.233 s、200 是 0.011–0.022 s**：差的是**所有拒绝路径共有**的 `drain_pending` 200 ms 空闲上限（同一条「声明超 4 MiB」的 400 改前就付这一档，实测 0.2155 s），不是 417 带来的新机制；要不要按「套接字里到底有没有残留」分流属口径问题，已带数据登记为 `docs/05` **P2-⑮**。 |
| 诊断码的**字母** | `/api/check` 把 `code` 给成**数字**、`severity` 单独一个字段；前端渲染成 `RSC-<E\|W><NNN>` 时**必须按 `severity` 取字母**，不许写死 `RSC-E`（2026-10-12 修正，`docs/05` P2-⑥：改前两处模板都写死 `E`，于是同一条 W004 在页面上印成 `RSC-E004`，而 §15.2 的码表里根本没有这个码） | 「W 级诊断不能靠码值猜前缀」正是 `severity` 这个字段存在的理由；钉在 `editor_test::editor_page_takes_the_code_letter_from_severity` |

> **这里有一条被实测推翻的旧「事实」**：上一版实现把整条连接包进 `take(64 KiB)`，于是
> 请求体上限实际上是 64 KiB 而不是 4 MiB —— 表单编码会把中文注释放大近 3 倍，
> 一份 **100 KiB 的 `.rscel`（编码后 273 KiB）在 build/save/check 三条路径上全都失败**
> （实测响应 `读请求体失败（声明 273743 字节）`）。README 限制表里「请求体 4 MiB」那句
> 从本批起才是真的。

> **「4 MiB」这一档现在到底多少延迟（2026-10-13 实测，`docs/05` P0-13 关闭，commit `b22b1d0`）**：
> 上限本身一个字没改（声明值超限 → 400 带理由），补的是"接受之后多久回话"这一句。
> release 档前端：**parse 101 ns·字符⁻¹、check 88 ns·字符⁻¹**（三个尺寸 57 / 231 / 600 KB 拟合，
> 指数 1.02 / 1.09）；**4.3 MiB 合法 DSL 端到端 `rscel check` = 2.226 s**（3 轮取最小值，
> 轮间差 0.9%），其中 ≈1.4 s 是**打印 149,000 条 W001**（那部分改前改后都要付），前端本身 ≈0.85 s。
> 为什么这句话以前不能写：以前 `locate()` 每构造一个 `Span` 就从文件头数一遍换行、
> 而 E036 去重表每声明一个 cell 就整个扫一遍 ⇒ parse 是 **O(n²)**，实测 231 KB 要 4.588 s，
> 按拟合常数外推 4 MiB ≈ **26 分钟** —— 那时"4 MiB"只在"接受"意义上是真的。
> **同一批把第二种形状也收掉了（2026-10-13, `docs/05` P0-14 关闭，commit `d6196cf`）**：
> 上一段那句"线性只对 Cell 数多、单 Cell 体短成立"的边界不再成立。另一处二次在**单个 Cell
> 里堆很多语句**时的 C4 所有权检查：改前实测 2,001 条 `rscel check` 要 395.1 ms、8,001 条
> **6,831.3 ms**、16,001 条 **30,810.3 ms**（指数 2.06 / 2.17）；成因是那一趟每步把整份状态表
> 排序压成不动点键（顺带纠正登记时的判断：整表复制那一族只值 1.09–1.40×，记忆集合那一族
> 值 4.9–1326.8×）。撤掉之后：同一把尺子 **51.1 / 63.6 / 80.7 ms**（逐轮 before→after 交错取
> 最小值；出厂代码跑了两扇窗、**每格取较低的倍数**：对外 **7.7× / 107.4× / 381.4×**，
> 另一窗读 7.7× / 110.2× / 385.8×，两窗差 ≤2.8%；两臂轮间差全过本仓库 15% 复现线），
> 最大的一格实测 **4.57 MiB 全部塞进一个
> Cell（193,001 条）= 458–465 ms**（两窗各 3 轮取最小值，轮间差 ≤3.0%）⇒ 两种放大形状（Cell 数 / 单 Cell
> 体长）都是线性。**这两句不矛盾**：上面那句"4.3 MiB = 2.226 s"那份文件要为 149,000 个 Cell
> 各跑一遍 C1/C2/C6 并打印 149,000 条 W001，而这一句只有一个 Cell、零诊断 ⇒ 两批的
> ns·字符⁻¹ 不可互推（解释与逐轮读数在 `docs/06` 实验十二表 6）。另外那句"外推 9 万条 ≈ 14 分钟"是**低估**：那一格改前先炸的是内存
> （峰值 WorkingSet 实测 8,001 条 349 MiB、16,001 条 **1,440 MiB**，2× 语句 ⇒ 4.1× 内存，
> 按结构 4S² 字节外推 9 万条 ≈ **45 GB**）—— 改前的真实说法是"这一档在本机不可用"，不是"慢"。
> 诊断集合与顺序**逐字未变**（22 份 DSL 在改前/改后两个二进制下 `check` 输出逐字相同、
> 退出码相同；归因与计数器撤除实验在 `docs/06` 实验十二）。
> 编辑器路径上这些一起决定"点了 build/check 之后等多久"；几十万行告警在前端怎么渲染，仍**未测**。

> **一条被保留的历史事实**：`Expect: 100-continue` **不是**上面那三条"连接被吞"根因之一 ——
> 实测 curl 8.21 对 1301 字节的 body 根本不发这个头（`docs/05` P2-③c 的原始 `-v` 留档）。
> 它自己对 >1 MiB 的 body 确实会发，于是那种请求在 2026-10-12 之前要白等 **1.028 s**
> （curl 的 expect-100 超时）才拿到 200。这一条**已修**（`docs/05` P2-③e，commit `3ff636e`），
> 判据见上面那张表的 `Expect` 行；曾经未解的那句"未知期望令牌要不要回 417"也已有答案
> （`docs/05` P3-7：2026-10-13 裁定取 (a)、2026-10-15 落地 —— 含任何本服务没实现的期望就回 **417**，
> 且请求体一个字节都不读）。两臂逐格读数同样在那张表的 `Expect` 行里。

---

## 附录：常见模式速查

### 模式：参数聚合

```rscel
cell aggregate;
receive(values: Vec<i64>) as (vs);
let sum = vs.iter().sum::<i64>();
exit go with(sum -> total);
```

### 模式：链式计算

```rscell
cell pipeline;
receive(x: i64);
let step1 = x * 2;
let step2 = step1 + 10;
jump next go with(step2 -> y);

cell next;
receive(y: i64);
out("final = ", y);
exit go with();
```

### 模式：缓存 + 重试

```rscel
cell fetch_with_retry;
receive(url: String, max_retries: u32) as (u, n);
let mut attempts: u32 = 0;
let mut result: Option<String> = None;
loop {
    attempts = attempts + 1;
    result = try_fetch(&u);
    jump loop fetch_with_retry when result.is_none() && attempts < n;
    jump return_result when result.is_some();
    die;
}
exit go with();

cell return_result;
receive();
// ...访问 result
exit go with();
```

（注意：`let mut`、状态回滚到入口、`let` re-bind 都要在 jump loop 内每次重做；上面 `attempts` 与 `result` 也会被回滚——这里用 `cell` 的状态机模拟不严谨。**严格实现**：把可变状态显式存到 receive 参数的引用类型里，或用 `cell return_result` 接收 result。**示例仅展示语法。**）

### 模式：超时控制

```rscel
cell with_timeout;
receive(work_ms: u64, deadline_ms: u64);
let started = now();
jump worker read with(started) when work_ms > 0;
die;
```

（具体并发控制留待批次 3C 的 over + concurrent_limit。）

---

**阅读完毕**：你应该能写出任何 1-10 个 Cell 的 .rscel 程序，理解其生成的 Rust 等价代码，并诊断 RSC-E0xx 系列错误。下一步：实际动手 `rscel build` 一个你关心的例子，把 §14 的附录 A 全部跑一遍。
