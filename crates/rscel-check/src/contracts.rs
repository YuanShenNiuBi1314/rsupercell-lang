//! 检查 C1：契约表构建与校验（§11.1）。
//!
//! 错误码：
//! - RSC-E040：非标识符实参必须显式 `expr -> key`（§9.1；`jump … go with` 与 `exit go with` 两侧都认）；
//! - RSC-E041：`jump loop` 实参个数 != receive 键数（§9.2）；
//! - RSC-E042：receive 引用了未传入的键（§11.1）；
//! - RSC-E043：多源裸键（必须 `包.变量`）（§11.1）；
//! - RSC-E044：包名/键名不在输出契约（§11.1）；
//! - RSC-E045：`over` 派生实例数与多包 receive 静态槽位不符（§11.1 + D5）；
//! - RSC-E011：`jump loop` 目标必须为当前 Cell（§11.1）；
//! - RSC-E035：`jump sync <group>` 的作用域里看不见创建者（跨块引用与根本没创建分别点名）/ 已 sync 过（§11.1）；
//! - RSC-E036：`jump recurse` 的 return 别名未声明为 `let mut 别名: Option<T>`（§6.3）；
//! - RSC-E037：`read with` 边的接收端注解不是 `Arc<T>`（§8.1）；
//! - RSC-E039：`concurrent_limit` 字面量无法转 usize（§7.1）；
//! - RSC-E046：出口式 `jump` 上挂了 `return` / `group` / `over` / `concurrent_limit`（§6.1）；
//! - RSC-E047：同一个 recurse 返回值既用 `return(...)` 又用多包 receive 读取（§6.3）；
//! - RSC-E048：带 `when` 的 plain jump × 本 Cell 的带键出口（§6.1，`docs/05` P1-10）；
//! - RSC-E049：plain `jump` 给了多个目标（§6.1，`docs/05` P1-6）；
//! - RSC-E051：`jump and … over …` 给了多个目标（§7.1，`docs/05` P3 多目标）；
//! - RSC-E052：`jump recurse` 给了多个目标（§6.3，`docs/05` P1-16）；
//! - RSC-E053：多包 receive 别名在它的绑定作用域之外被引用（§6.5 + §3.5.2，`docs/05` P1-21）；
//! - RSC-E055：同一 Cell 内各条 `exit go with` 交回的键集不一致（§5.3 + §6.1，`docs/05` P1-37）；
//! - RSC-W002：`over` 元素数 > 多包 receive 槽位，多余结果按 D5 丢弃（§7.1）。
//! - RSC-W004：`jump and` 的实参键不在**任何**目标的 receive 键集里（多余实参，§7.1/§10.5）。

use std::collections::HashSet;

use rscel_parser::diag::{code, Diagnostic};
use rscel_parser::{
    Arg, CellDef, Ident, JumpKind, JumpStmt, OverOp, PacketKey, Program, RawBlock, RawBlockPart,
    Span, Stmt, TransMode,
};

use crate::analysis::{codes as ccode, ContractTable, EdgeKeys};

/// 构建契约表（§11.1）。同时返回诊断列表——若存在错误则 check 终止。
pub fn build_contract_table(program: &Program) -> ContractTable {
    let mut table = ContractTable::default();
    for cell in program.cells() {
        let inputs: Vec<Ident> = cell
            .receive
            .keys
            .iter()
            .map(|k| strip_pkg(&k.name))
            .collect();
        table.cell_inputs.insert(cell.name.clone(), inputs);
    }
    table
}

/// 检查 C1 契约（§11.1）。
///
/// 返回诊断列表（错误 + 警告）。
pub fn check_contracts(program: &Program, table: &ContractTable) -> Vec<Diagnostic> {
    let mut diags = Vec::new();
    let cell_names: HashSet<&str> = program.cells().map(|c| c.name.as_str()).collect();

    for cell in program.cells() {
        // 逐 Cell 的一条判据（各条出口的键集必须相同），与下面逐语句的 jump 规则同一层调用点。
        check_uniform_exit_keys(cell, &mut diags);
        // §9.1 规则 1 的 exit 侧扫描面（`docs/05` P1-39）：判据与 jump 那一支同一条，缺的只是这一半覆盖面。
        check_exit_arg_keys(cell, &mut diags);
        for (idx, stmt) in cell.body.iter().enumerate() {
            if let Stmt::Jump(j) = stmt {
                check_jump_stmt(program, cell, j, idx, table, &cell_names, &mut diags);
            } else if let Stmt::Sync { group, span } = stmt {
                check_sync_stmt(cell, group, *span, &[idx], &mut diags);
            } else if let Stmt::RustBlock { block } = stmt {
                // C1 的**全部** jump 规则都走进块语句（§3.5.2，`docs/05` P1-15）：块里的 DSL
                // `jump` 由 gen 递归走同一个 `emit_stmt`（`Stmt::Jump => emit_jump`），
                // 所以块内块外的错误形状一模一样。此前只有 E048 / E049 / E051 三条进来过
                // （各自登记时的实测都是"块里同样交不出值 / 同样只调第一个目标"）；
                // 其余规则只看顶层 ⇒ 实测幽灵目标一路走到 rustc：
                //   `if x > 0 { jump ghost when … }` → `check OK: 2 cells, 0 errors`，
                //   `build` 才红在 `RSC-E900: error[E0425]: cannot find function cell_ghost`；
                //   `jump side go with(x -> y, x -> z)` 打一个只收一键的 `side` 同理红在 E0061。
                let mut nested: Vec<&JumpStmt> = Vec::new();
                collect_block_jumps(block, &mut nested);
                for j in nested {
                    check_jump_stmt(program, cell, j, idx, table, &cell_names, &mut diags);
                }
                // 块里的 `jump sync` 同样要过 E035（§3.5.2，`docs/05` P1-18 复现 A）。
                // 判据是作用域而不是"本 Cell 里有没有"：见 [`prefix_statements`]。
                let mut nested_syncs: Vec<SyncSite> = Vec::new();
                collect_block_syncs(block, &[idx], &mut nested_syncs);
                for site in nested_syncs {
                    check_sync_stmt(cell, site.group, site.span, &site.path, &mut diags);
                }
            }
        }
    }
    // 把 jump and 创建的 group 信息写入 table 的副本（不修改原 table）
    // —— 由 caller 处理（lib.rs 在 build_contract_table 后再 fill group_members）。
    diags
}

/// 把 jump and / jump recurse 的 group 子实例集合回填到 `table`。
///
/// 调用方在 `check_contracts` 之后调用，把创建 group 的 jump 信息写入。
///
/// §6.3 明确 `jump recurse ... group <g>` 同样创建 group（附录 A.7 就是这么用的），
/// 所以两类都要登记；只登记 `and` 会让 recurse 组的多包 receive 校验整体失效。
pub fn fill_group_members(program: &Program, table: &mut ContractTable) {
    for cell in program.cells() {
        for stmt in &cell.body {
            if let Stmt::Jump(j) = stmt {
                if matches!(j.kind, JumpKind::And | JumpKind::Recurse) {
                    if let Some(g) = &j.group {
                        let entry = table.group_members.entry(g.clone()).or_default();
                        for t in &j.targets {
                            if !entry.contains(t) {
                                entry.push(t.clone());
                            }
                        }
                    }
                }
            }
        }
    }
}

/// 把每条 jump 边的传入键集回填到 `table.edge_keys`（供 gen / 拓扑报告复用）。
///
/// 之前的实现是在 `check_jump_stmt` 里 `table.edge_keys.clone()` → `insert` → 丢弃，
/// 既白拷贝整张表又什么都没留下；改为由本函数一次性填充。
pub fn fill_edge_keys(program: &Program, table: &mut ContractTable) {
    for cell in program.cells() {
        for (idx, stmt) in cell.body.iter().enumerate() {
            if let Stmt::Jump(j) = stmt {
                let edge = EdgeKeys {
                    keys: j
                        .args
                        .iter()
                        .map(|a| a.effective_key())
                        .filter(|k| !k.is_empty())
                        .collect(),
                    kind_is_loop: j.kind == JumpKind::Loop,
                };
                table.edge_keys.insert((cell.name.clone(), idx), edge);
            }
        }
    }
}

// ---------------------------------------------------------------- jump

fn check_jump_stmt(
    program: &Program,
    cell: &CellDef,
    j: &JumpStmt,
    stmt_idx: usize,
    table: &ContractTable,
    cell_names: &HashSet<&str>,
    diags: &mut Vec<Diagnostic>,
) {
    // E011：jump loop 目标必须为当前 Cell
    if j.kind == JumpKind::Loop
        && (j.targets.len() != 1 || j.targets[0] != cell.name)
    {
        diags.push(
            Diagnostic::error(
                code::E011,
                "jump loop 目标必须为当前 Cell",
                j.span,
            )
            .with_detail(format!(
                "§9.2 / §11.1：jump loop 原地循环，目标应为 `{}`，实际 `{}`",
                cell.name,
                j.targets.join(", ")
            ))
            .with_cell(cell.name.clone()),
        );
    }

    // E041：jump loop 实参个数 == receive 键数
    if j.kind == JumpKind::Loop {
        let n_recv = cell.receive.keys.len();
        if j.args.len() != n_recv {
            diags.push(
                Diagnostic::error(
                    code::E041,
                    "jump loop 实参个数与 receive 键数不一致",
                    j.span,
                )
                .with_detail(format!(
                    "§9.2 / §11.1：receive 键数 = {n_recv}，jump loop 实参数 = {}",
                    j.args.len()
                ))
                .with_cell(cell.name.clone()),
            );
        }
    }

    // E040：非标识符实参必须显式 `expr -> key`。
    // `jump loop` 按位置刷新本 Cell 的 receive 形参（§9.2），键名在这一支没有消费者 ⇒ 不收费。
    if j.kind != JumpKind::Loop {
        for arg in &j.args {
            check_arg_key(cell, arg, diags);
        }
    }

    // 处理 plain / recurse / and 三类的键名校验
    match j.kind {
        JumpKind::Plain | JumpKind::Recurse => {
            for target in &j.targets {
                if !cell_names.contains(target.as_str()) {
                    diags.push(
                        Diagnostic::error(
                            code::E042,
                            format!("jump 目标 Cell 不存在：`{target}`"),
                            j.span,
                        )
                        .with_detail("§11.1：jump 目标必须是已声明的 Cell".to_string())
                        .with_cell(cell.name.clone()),
                    );
                    continue;
                }
                check_single_target(cell, j, target, table, diags);
            }
        }
        JumpKind::And => {
            for target in &j.targets {
                if !cell_names.contains(target.as_str()) {
                    diags.push(
                        Diagnostic::error(
                            code::E042,
                            format!("jump and 目标 Cell 不存在：`{target}`"),
                            j.span,
                        )
                        .with_detail("§11.1：jump 目标必须是已声明的 Cell".to_string())
                        .with_cell(cell.name.clone()),
                    );
                }
            }
            // 多包场景下父侧 receive 检查需要等 sync 之后——由 check_multisrc_receive 处理
            check_and_arity(program, cell, j, diags);
        }
        JumpKind::Loop => {
            // loop 按位置刷新（已在 E041 处理）；不查键名
        }
    }

    // 记录 edge_keys：由 `fill_edge_keys` 在 check_contracts 之后统一回填到 table
    // （之前的实现在这里 clone 整张 edge_keys、插入后再丢弃，白拷贝且什么都没留下）。
    let _ = stmt_idx;

    // ---- 出口式 jump 的段落合法性（RSC-E046）----
    // `jump T`（plain）是**转移式出口**：本实例终止，目标自己收敛。因此
    // `return(...)` / `group` / `over` / `concurrent_limit` 挂在其上没有任何语义，
    // 而 gen 会**静默丢弃**它们（历史行为）——那是"以成功姿态交付错误代码"。
    // 现在直接报错，让用户的 `return(...)` 拼写错误在契约期暴露。
    if j.kind == JumpKind::Plain {
        let mut bad: Vec<&str> = Vec::new();
        if !j.ret_map.is_empty() { bad.push("return(...)"); }
        if j.group.is_some() { bad.push("group"); }
        if j.over.is_some() { bad.push("over"); }
        if j.concurrent_limit.is_some() { bad.push("concurrent_limit"); }
        if !bad.is_empty() {
            diags.push(
                Diagnostic::error(
                    ccode::E046,
                    format!("plain `jump` 是出口语句，不能带 {}", bad.join(" / ")),
                    j.span,
                )
                .with_detail(
                    "§6.1/§6.6：plain jump 之后本实例终止，目标 Cell 的返回包无人接收；\
                     需要拿返回值请改写 `jump recurse <T> ... return(<key> -> <别名>) group <g>;` \
                     并在随后 `jump sync <g>;`"
                        .to_string(),
                )
                .with_cell(cell.name.clone()),
            );
        }
    }

    // ---- 带 `when` 的 plain jump × 本 Cell 的带键出口（RSC-E048）----
    check_transfer_branch_ret(cell, j, diags);

    // ---- 多目标的三种写法（RSC-E049 / E051 / E052，`docs/05` P1-6 + P3 + P1-16）----
    check_plain_multi_target(cell, j, diags);
    check_and_over_multi_target(cell, j, diags);
    check_recurse_multi_target(cell, j, diags);

    // ---- jump recurse 的 return 契约（RSC-E044 / RSC-E036）----
    if j.kind == JumpKind::Recurse {
        check_recurse_return(cell, j, table, diags);
    }

    // ---- read with 的接收端类型（RSC-E037）----
    check_read_with_receiver(program, cell, j, diags);

    // ---- over 派生数 vs 多包 receive 静态槽位（D5 → RSC-E045 / W002）----
    if j.over.is_some() {
        check_over_slots(program, cell, j, diags);
    }

    // ---- concurrent_limit 字面量必须是 usize（RSC-E039）----
    if let Some(lim) = &j.concurrent_limit {
        let t = lim.text.trim();
        if is_numeric_literal(t) && t.parse::<usize>().is_err() {
            diags.push(
                Diagnostic::error(
                    ccode::E039,
                    format!("`concurrent_limit = {t}` 不是合法的实例数"),
                    lim.span,
                )
                .with_detail("§7.1：concurrent_limit 必须是可转成 usize 的非负整数表达式".to_string())
                .with_cell(cell.name.clone()),
            );
        }
    }
}

/// 数字字面量判定（`12`、`1_000`、`8usize`，以及**非法的** `-4` —— 负号也要认出来，
/// 否则 `concurrent_limit = -4` 会被当成"运行期表达式"而放过 E039）。
/// 含标识符的一律返回 false（运行期值，不校验）。
fn is_numeric_literal(t: &str) -> bool {
    let s = t.trim_end_matches("usize").trim_end_matches("u32").trim();
    let digits = s.strip_prefix('-').unwrap_or(s);
    !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit() || c == '_')
}

/// 收集块语句（§3.5.2）里嵌套的 DSL `jump`，含再嵌套的块。
///
/// 用于 C1 的全部 jump 规则（`docs/05` P1-15）：这些规则收费的都是**这条 jump 语句自身的形状**
/// （目标存不存在、实参键集/元数、出口式段落、多目标……），而嵌套 jump 与顶层 jump 在 gen 里
/// 是同一条发射路径（`emit_stmt` 递归），所以判定面必须一起覆盖，否则留下实测可复现的漏网形状。
fn collect_block_jumps<'a>(block: &'a RawBlock, out: &mut Vec<&'a JumpStmt>) {
    for part in &block.parts {
        let RawBlockPart::Stmt(stmt) = part else { continue };
        match stmt {
            Stmt::Jump(j) => out.push(j),
            Stmt::RustBlock { block } => collect_block_jumps(block, out),
            _ => {}
        }
    }
}

/// 一条 `jump sync` 以及它站在哪儿。
///
/// `path` 是它的**作用域路径**（P1-18）：`path[0]` 是这条语句所在块语句在顶层
/// `cell.body` 里的下标，`path[k+1]` 是它在第 k 层花括号体里的语句下标（透传文本段不占
/// 下标）。顶层那条 sync 的路径就是 `[它自己的顶层下标]`，于是
/// [`prefix_statements`] 退化成本规则改前那句"只看 `cell.body[..idx]`"。
struct SyncSite<'a> {
    group: &'a Ident,
    span: rscel_parser::Span,
    path: Vec<usize>,
}

/// 一块 `RawBlock` 里的 DSL 语句，按源文本顺序（跳过透传文本段）。
fn block_stmts(block: &RawBlock) -> Vec<&Stmt> {
    block
        .parts
        .iter()
        .filter_map(|p| match p {
            RawBlockPart::Stmt(s) => Some(s),
            RawBlockPart::Text(_) => None,
        })
        .collect()
}

/// 递归收集 §3.5.2 块语句里的 `jump sync`。
///
/// `parent_path` 是那个块语句自己的路径前缀（顶层那条块语句的下标），往下每穿一层追加
/// 一个下标 —— 与 [`prefix_statements`] 读的是同一套下标口径。
fn collect_block_syncs<'a>(
    block: &'a RawBlock,
    parent_path: &[usize],
    out: &mut Vec<SyncSite<'a>>,
) {
    for (i, stmt) in block_stmts(block).into_iter().enumerate() {
        let mut path = parent_path.to_vec();
        path.push(i);
        match stmt {
            Stmt::Sync { group, span } => out.push(SyncSite { group, span: *span, path }),
            Stmt::RustBlock { block } => collect_block_syncs(block, &path, out),
            _ => {}
        }
    }
}

/// 一个 Cell 里的**全部** `jump sync`：顶层 + §3.5.2 块语句里嵌套的，按源文本顺序。
///
/// 与 [`cell_jump_stmts`] 平排：gen 对块语句是递归发射的（`emit_rust_block` → `emit_stmt`
/// → `emit_sync`），所以这条扫描也必须递归，否则块里那句 sync 两边都不管（`docs/05` P1-18
/// 复现 A 的实测：`check` 退 0、`build` 退 0、程序照常打出结果，而那句 sync 在生成物里
/// 只剩一行注释）。
fn cell_sync_stmts(cell: &CellDef) -> Vec<SyncSite<'_>> {
    let mut out = Vec::new();
    for (idx, stmt) in cell.body.iter().enumerate() {
        match stmt {
            Stmt::Sync { group, span } => out.push(SyncSite { group, span: *span, path: vec![idx] }),
            Stmt::RustBlock { block } => collect_block_syncs(block, &[idx], &mut out),
            _ => {}
        }
    }
    out
}

/// 站在这条 sync 的位置上**能看见的、排在它前面**的语句：同层在它之前的兄弟，加上每一层
/// 外层块里排在那个子块之前的语句。
///
/// 为什么判据是作用域而不是"本 Cell 里有没有"（P1-18）：组句柄 `__rsc_g_<group>` 在 gen
/// 那边是**创建它那一层块的局部变量**（`emit_jump` 就在那一层发 `let`），出了块就没了。
/// 于是"块里创建、顶层 sync"这一种确实引用不到句柄（2026-10-16 起 E035 按这个真实理由点名
/// "创建在别的块里"，不再说"未在本 Cell 创建"），而"顶层创建、块里 sync""同块创建、同块 sync"
/// 两种都真能编、真能等到子实例。
/// 这条前缀视图就是拿代码事实写成的判据：兄弟块里的语句看不见，往里的层只看见到本子块为止。
/// `docs/05` P1-20 那一族（`groups_created` / `find_group_creator` / gen 的 D2 传播）自本日起
/// 与它同一条口径，措辞里那句"等拍板"作废。
fn prefix_statements<'a>(cell: &'a CellDef, path: &[usize]) -> Vec<&'a Stmt> {
    let mut out: Vec<&'a Stmt> = Vec::new();
    let mut list: Vec<&'a Stmt> = cell.body.iter().collect();
    for &idx in path {
        out.extend(list[..idx].iter().copied());
        // 路径最后一格是这条 sync 自己的下标，不用再往里下钻。
        let Stmt::RustBlock { block } = list[idx] else { break };
        list = block_stmts(block);
    }
    out
}

/// 一个 Cell 里的**全部** DSL `jump`：顶层 + §3.5.2 块语句里嵌套的（递归）。
///
/// 给 C1 与 C6 共用。C6（[`crate::reach`]）以前只遍历顶层语句，于是**只被块里那条
/// `jump` 指着**的 Cell 会收到 W001「不可达」的**假告警** —— 用户照着它去删一个真在被调用的
/// Cell（2026-10-14 实测，`docs/05` P1-15 第 ② 项）。
pub(crate) fn cell_jump_stmts(cell: &CellDef) -> Vec<&JumpStmt> {
    let mut out: Vec<&JumpStmt> = Vec::new();
    for stmt in &cell.body {
        if let Stmt::RustBlock { block } = stmt {
            collect_block_jumps(block, &mut out);
        } else if let Stmt::Jump(j) = stmt {
            out.push(j);
        }
    }
    out
}

/// 本 Cell 里创建过的全部 group 名（`jump and` / `jump recurse` 带 `group` 的），按源文本
/// 顺序去重，**§3.5.2 块语句里的创建者一并算进来**。
///
/// 为什么扫描面是整个 Cell 而不是某个作用域（`docs/05` P1-20，2026-10-16 裁定「块语句就是
/// group 与多包 receive 别名的绑定作用域」）：`receive(g1.W1.A)` 写在 Cell 头的契约里，
/// 它根本没有语句位置，所以这一层只能问"这个包名的**形状**在本 Cell 里有没有出处"。
/// "这儿用不用得到"由另外两处分别守住：`jump sync` 那一侧是 [`prefix_statements`] 的
/// 作用域判据（E035），别名解包落在哪一层块由 gen 的 `emit_sync` 决定（引用越界是 rustc 的
/// 词法错误，反映射照样指回 DSL 行）。改前这里只看顶层 ⇒ 块里创建的 group 连形状都判非法，
/// 实测 `RSC-E044 … 本 Cell 创建的 group = []` 退 1，而同一形状写在顶层能编能跑。
fn group_creators_in_cell(cell: &CellDef) -> Vec<Ident> {
    let mut groups_created: Vec<Ident> = Vec::new();
    for j in cell_jump_stmts(cell) {
        if !matches!(j.kind, JumpKind::And | JumpKind::Recurse) {
            continue;
        }
        if let Some(g) = &j.group {
            if !groups_created.contains(g) {
                groups_created.push(g.clone());
            }
        }
    }
    groups_created
}

/// RSC-E048（§6.1，`docs/05` P1-10，2026-10-13 维护者裁定取 (a) 契约期拒绝）。
///
/// 判据：**本 Cell 的出口带键** × **体内有一条带 `when` 的 plain jump**。
/// 为什么这一格天生无解：plain jump 是**转移式**出口，命中即终止本实例、由目标 Cell
/// 自己收敛，所以那条路径永远走不到本 Cell 的 `exit go with(...)`；而本 Cell 的返回
/// 字段只由那一条 exit 决定（[`collect_output_keys`] 与 gen 侧 `collect_outputs` 是同一个
/// 键集）⇒ 该分支没有任何值可以构造那个结构体。
///
/// 改前的实际形状（2026-10-11 登记、本批复测）：`check` 放行，gen 在那一支写
/// `return Some(Ret_<本 Cell> {});`，rustc 报 `E0063: missing field`，`build` 退 2；
/// 反映射（RSC-E900）会把位置打回那条 jump，缺的只是契约期诊断。
///
/// 裁定里明令**不许**用 `Ret<X>::default()` 兜：那会把零值当成"真算出来的结果"交给
/// `jump and` / `jump recurse` 的结果槽 —— 登记这条时就否掉的静默降级。
fn check_transfer_branch_ret(cell: &CellDef, j: &JumpStmt, diags: &mut Vec<Diagnostic>) {
    if j.kind != JumpKind::Plain || j.condition.is_none() {
        return;
    }
    let outs = collect_output_keys(cell);
    if outs.is_empty() {
        return;
    }
    let keys: Vec<String> = outs.iter().map(|k| format!("`{k}`")).collect();
    diags.push(
        Diagnostic::error(
            ccode::E048,
            format!("带 `when` 的 plain jump 交不出本 Cell 出口声明的键 {}", keys.join(" / ")),
            j.span,
        )
        .with_detail(
            "§6.1：plain jump 是转移式出口，命中即终止本实例，永远走不到本 Cell 的 \
             `exit go with(...)`，而该出口是本 Cell 唯一能定出返回字段的地方 ⇒ 这一支没有值可构造\
             （改前实测：`check` 放行，`build` 由 rustc 报 E0063: missing field、退出码 2）。\
             三种改法：① 本 Cell 不需要返回值 ⇒ 出口写成 `exit go with();`；\
             ② 需要返回值 ⇒ 把这条 jump 换成 `jump recurse <T> … return(<键> -> <别名>) group <g>;` \
             并随后 `jump sync <g>;`（recurse 不是出口，命中后仍会走到 exit）；\
             ③ 让这一支走 `die`（交的是 None，不是编造的值）。\
             本 Cell 的返回键不会被 `Ret::default()` 填零兜过去：那等于把零值当成真算出来的结果\
             交给并行组的结果槽。",
        )
        .with_cell(cell.name.clone()),
    );
}

/// RSC-E049（§6.1，`docs/05` P1-6，2026-10-13 维护者裁定取 (a) 契约期拒绝）。
///
/// 判据：**plain** × **目标数 > 1**。plain 是转移式出口：本实例命中即终止、由目标 Cell
/// 自己收敛，一个实例只能去一个地方，所以"依次跳两个"在这种语义下**不存在** ——
/// 文法里的 `<目标列表>` 对 plain 而言是个写得出来的非法形状（§6.6 那条速查没排除它）。
///
/// 改前的实际形状（2026-10-11 登记、2026-10-14 复测 `target/scratch/batch-mt/m1_plain.rscel`）：
/// `check OK: 3 cells, 0 errors` ⇒ `build` 成功 ⇒ 程序只输出 `1`，`cell b` 一次都没执行
/// （`emit_jump` 只取 `targets.first()`；自 commit `44c7df0` 起 `fn cell_b` 照常发射，
/// 只是没有调用点）。那不是"另一种语义"，是**除第一个目标外全部静默丢弃**。
///
/// 只收 plain：`jump loop a, b` 由 E011 管（目标必须是当前 Cell），
/// `jump and a, b` 不带 `over` 是 §6.4 的合法多源形状（实测 `x1= 17  x2= 27`），
/// `jump recurse a, b` 是同根的另一格、由 **E052** 管（`docs/05` P1-16，2026-10-16 落地）。
/// 三条码值互不吞并，由 `contracts_ok_test` 的合法形状闸门与 `contracts_err_test` 的
/// 「只发一条」断言共同钉住。
fn check_plain_multi_target(cell: &CellDef, j: &JumpStmt, diags: &mut Vec<Diagnostic>) {
    if j.kind != JumpKind::Plain || j.targets.len() < 2 {
        return;
    }
    let listed: Vec<String> = j.targets.iter().map(|t| format!("`{t}`")).collect();
    diags.push(
        Diagnostic::error(
            ccode::E049,
            format!("plain `jump` 只能有一个目标，实际给了 {} 个 {}", j.targets.len(), listed.join(" / ")),
            j.span,
        )
        .with_detail(
            "§6.1：plain jump 是转移式出口，命中即终止本实例，一个实例去不了两个地方\
             （改前实测：`check OK` 放行、`build` 成功，程序只对第一个目标发射调用，\
             其余目标一次都没执行）。两种改法：① 要依次进入 ⇒ 写成一条 jump 链\
             （`jump a go with(…);`，由 `cell a` 在收敛前再 `jump b go with(…);`）；\
             ② 要同时派生 ⇒ `jump and a, b go with(…) group <g>;` + `jump sync <g>;`，\
             这是 §6.4 的合法形状：多目标不带 `over`，`g.W1` = 第一个目标、`g.W2` = 第二个目标。",
        )
        .with_cell(cell.name.clone()),
    );
}

/// RSC-E051（§7.1，`docs/05` P3「多目标 `jump and … over …`」，与 P1-6 同一次裁定）。
///
/// 判据：**and** × **带 `over`** × **目标数 > 1**。`over` 说的是"集合的每个元素派生一个
/// 实例"，多目标说的是"每个目标各自一个子组"，两者的槽位映射（target-major 还是
/// instance-major）§7 从未定义 ⇒ 拒绝比让 gen 猜一种安全。
///
/// 改前的实际形状（2026-10-14 实测 `target/scratch/batch-mt/m5_and_over_silent.rscel`，
/// `jump and w1, w2 go with(7i64 -> x) over items group g1`，`items` 三个元素）：
/// `check OK: 3 cells, 0 errors`，`build` 只多一条 rustc `unused_variables: items` 警告，
/// 运行输出 `x1= 17  x2= 0`。生成物里两个目标各只派生 **1** 个实例（`over` 集合根本没进
/// `__rsc_items`），而父侧 `g1.W2.s` 取的是**第一个目标结果向量的第 2 格** —— 那一格不存在，
/// 于是交回 `Default::default()`；w2 真正算出的 27 被 `wait()` 取回后没有任何人读。
/// 也就是这一格交的是**编造出来的零值**，与裁定 P1-10 时明令禁止的 `Ret::default()` 兜底同族。
///
/// 不带 `over` 的多目标 `jump and`（§6.4）与单目标带 `over`（§7.1）两种合法形状都不碰，
/// 由 `contracts_ok_test::multi_target_shapes_that_stay_legal_after_e049_and_e051` 钉住。
fn check_and_over_multi_target(cell: &CellDef, j: &JumpStmt, diags: &mut Vec<Diagnostic>) {
    if j.kind != JumpKind::And || j.over.is_none() || j.targets.len() < 2 {
        return;
    }
    let listed: Vec<String> = j.targets.iter().map(|t| format!("`{t}`")).collect();
    diags.push(
        Diagnostic::error(
            ccode::E051,
            format!(
                "`jump and … over …` 不支持多目标：{} 个目标 {} 与一个 over 集合的槽位映射未定义",
                j.targets.len(),
                listed.join(" / ")
            ),
            j.span,
        )
        .with_detail(
            "§7.1：`over` 是「集合每个元素派生一个实例」，多目标是「每个目标各一个子组」，\
             这两种编号怎么对齐规格里没有定义（改前实测：`check OK`、`build` 成功，运行输出 \
             `x1= 17  x2= 0` —— 每个目标只派生 1 个实例、`over` 集合被整个丢弃，\
             而第二个槽位读的是第一个目标结果向量的第 2 格，那一格不存在 ⇒ \
             交回该类型的默认值（`Default::default()`），第二个目标真算出的结果没人读）。\
             两种改法：① 不需要批量派生 ⇒ 去掉 `over`，`jump and a, b go with(…) group <g>;` \
             是 §6.4 的合法形状（实测 `x1= 17  x2= 27`）；\
             ② 需要批量 ⇒ 拆成两条 `jump and <单个目标> … over … group <各自 g>;`，\
             各自 `jump sync`，槽位就只剩「集合顺序」这一个维度（D5/W002 管的那种）。",
        )
        .with_cell(cell.name.clone()),
    );
}

/// RSC-E052（§6.3，`docs/05` P1-16，2026-10-16 批次自裁定取 (a) 契约期拒绝）。
///
/// 判据：**recurse** × **目标数 > 1**。`jump recurse` 派生的是**一个**子实例，
/// `return(<键> -> <别名>)` 把它的返回包写进父侧那**一个**别名；两个目标意味着同一个别名
/// 要被写两次，谁赢 §6.3 从未定义 —— 与 E049（plain）、E051（`and … over …`）同族：
/// 文法的 `<目标列表>` 写得出来，语义却不存在，而 gen 只取 `targets.first()`。
///
/// 为什么不复用 E049：那条消息写的是「plain `jump` 只能有一个目标」，把 "plain" 印在
/// recurse 的诊断上是假话；且 E049 已在 `docs/02` §15.2 / README / `docs/07` 按 plain 登记，
/// 复用等于悄悄扩一张已发出去的码表。52 在两张表里都空闲（50 属 parser 的 `code::E050`）。
///
/// 改前的实际形状（2026-10-15 实测 `target/scratch/batch-mt/m3_recurse.rscel`）：
/// `check OK: 3 cells, 0 errors` ⇒ `build` 成功 ⇒ 程序只输出 `r= 1`，`cell b` 一次都没跑
/// （`--debug` 埋点里只有 `cell a spawn` / `cell a exit`；`struct RetB` 与 `fn cell_b()`
/// 照常发射，只是没有任何调用点）。那不是"另一种语义"，是**除第一个目标外全部静默丢弃**。
///
/// 只收 recurse 多目标：单目标 recurse（§6.3 的合法形状，含 §3.5.2 块语句里那一格）不碰，
/// 由 `contracts_ok_test::nested_recurse_with_a_block_local_option_alias_is_clean` 钉住；
/// `jump and a, b` 不带 `over` 仍是 §6.4 的合法多源形状。
fn check_recurse_multi_target(cell: &CellDef, j: &JumpStmt, diags: &mut Vec<Diagnostic>) {
    if j.kind != JumpKind::Recurse || j.targets.len() < 2 {
        return;
    }
    let listed: Vec<String> = j.targets.iter().map(|t| format!("`{t}`")).collect();
    diags.push(
        Diagnostic::error(
            ccode::E052,
            format!(
                "`jump recurse` 只能有一个目标，实际给了 {} 个 {}",
                j.targets.len(),
                listed.join(" / ")
            ),
            j.span,
        )
        .with_detail(
            "§6.3：recurse 派生**一个**子实例、`return(<键> -> <别名>)` 写进父侧那**一个**别名，\
             多个目标就是同一个别名被写两次，谁赢规格从未定义\
             （改前实测：`check OK` 放行、`build` 成功，程序只对第一个目标发射调用，\
             其余目标一次都没执行 —— 实测 `r= 1`，`fn cell_b` 发射后无人引用）。\
             两种改法：① 要两个子结果 ⇒ 拆成两条 `jump recurse <单个目标> … return(… -> <各自别名>) \
             group <g>;` + `jump sync <g>;`，每个别名各收一个返回包（§6.3 的合法形状）；\
             ② 要一次派生一批、按槽位取回 ⇒ `jump and a, b go with(…) group <g>;` + `jump sync <g>;`，\
             多目标**不带** `over` 时 `g.W1` = 第一个目标、`g.W2` = 第二个\
             （§6.4 的合法形状，实测 `x1= 17  x2= 27`）。",
        )
        .with_cell(cell.name.clone()),
    );
}

/// `jump recurse ... return(<key> -> <别名>)` 的契约校验。
///
/// - RSC-E044：`key` 必须在目标 Cell 的输出契约里；
/// - RSC-E036：`别名` 必须是本 Cell 里已经声明的 `let mut 别名: Option<T> = ...;`
///   —— 子实例可能 `die`（返回 `None`），所以别名只能是 `Option<T>`；且 gen 生成的是
///   **赋值**（不是声明），没有 `mut` 会撞 rustc E0594。
///
/// gen 侧据此生成 `别名 = match __rsc_sub { Some(o) => Some(o.key), None => None }`，
/// 类型完全由用户注解决定，编译器不猜（D2 精神）。
fn check_recurse_return(cell: &CellDef, j: &JumpStmt, table: &ContractTable, diags: &mut Vec<Diagnostic>) {
    if j.ret_map.is_empty() {
        return;
    }
    // RSC-E047：`return(k -> 别名)` 与 `receive(g.W1.k)` 是**同一个返回包的两个消费者**。
    // 子实例的 `Ret_T` 只能被移动一次（Rust 的所有权），gen 无论怎么排都会出现
    // "第二个读者拿到默认值"这种静默错误数据 —— 所以两种写法只能选一种。
    if let Some(g) = &j.group {
        let slots = group_slot_count(cell, g);
        if slots > 0 {
            diags.push(
                Diagnostic::error(
                    ccode::E047,
                    format!("group `{g}` 的子实例返回值同时被 `return(...)` 和多包 receive 读取"),
                    j.span,
                )
                .with_detail(format!(
                    "§6.3 / §9.4：返回包只能被消费一次。请二选一——\
                     要么只用 `return({} -> 别名)`，要么只用 `receive({g}.W1..W{slots}.<key>)`",
                    j.ret_map.iter().map(|(k, _)| k.name.clone()).collect::<Vec<_>>().join(", ")
                ))
                .with_cell(cell.name.clone()),
            );
        }
    }
    let Some(target) = j.targets.first() else { return };
    let outs: Vec<String> = table.cell_outputs.get(target).cloned().unwrap_or_default();
    for (key, alias) in &j.ret_map {
        let key_name = key.name.clone();
        if !outs.iter().any(|o| o == &key_name) {
            diags.push(
                Diagnostic::error(
                    code::E044,
                    format!("return 键 `{key_name}` 不在子 Cell `{target}` 的输出契约中"),
                    j.span,
                )
                .with_detail(format!(
                    "§6.3：`{target}` 的输出键集 = {outs:?}；`exit go with(<expr> -> {key_name})` 才能被 return 映射取到"
                ))
                .with_cell(cell.name.clone()),
            );
        }
        if find_option_let(cell, alias).is_none() {
            diags.push(
                Diagnostic::error(
                    ccode::E036,
                    format!("return 别名 `{alias}` 必须先在 Cell 内声明为 `let mut {alias}: Option<T> = ...;`"),
                    j.span,
                )
                .with_detail(format!(
                    "§6.3：子实例可能 die（无返回包），故别名类型必须是 Option<T>；\
                     gen 生成的是对 `{alias}` 的赋值，声明必须带 mut。请在 jump recurse 之前补一行 \
                     `let mut {alias}: Option<T> = None;`"
                ))
                .with_cell(cell.name.clone()),
            );
        }
    }
}

/// 在本 Cell 的透传文本里找 `let mut <name>: Option<...> = ...;`，返回其内部类型文本。
///
/// 只认**显式注解**的 Option 声明——没有注解时无法判定 `Option<T>`（D2：绝不猜）。
///
/// 扫描面 = 顶层透传语句 **+ §3.5.2 块语句里的透传文本**（`docs/05` P1-15）。为什么必须一起扫：
/// 别名声明和它服务的那条 `jump recurse` 可以同在一个块语句里
/// （`if … { let mut r: Option<i64> = None; jump recurse … return(a -> r) group g; jump sync g; }`），
/// 只扫顶层就会对这种合法写法报 E036 假错误（2026-10-15 本批实测：该形状改前 `check` 零错误，
/// 而 C1 的块内规则一落地就红在 E036 ⇒ 两处必须同批）。
/// 已知松处：不区分"声明在甲块、使用在乙块"，那种写法由 rustc 的作用域规则兜住（E0425）。
fn find_option_let(cell: &CellDef, name: &str) -> Option<String> {
    for stmt in &cell.body {
        if let Some(ty) = option_let_in_stmt(stmt, name) {
            return Some(ty);
        }
    }
    None
}

/// [`find_option_let`] 的递归体：一条语句（含块语句里的全部透传文本）中找那个 Option 声明。
fn option_let_in_stmt(stmt: &Stmt, name: &str) -> Option<String> {
    match stmt {
        Stmt::RawRust(r) => option_let_in_text(&r.text, name),
        Stmt::RustBlock { block } => {
            for part in &block.parts {
                let found = match part {
                    RawBlockPart::Text(t) => option_let_in_text(&t.text, name),
                    RawBlockPart::Stmt(s) => option_let_in_stmt(s, name),
                };
                if found.is_some() {
                    return found;
                }
            }
            None
        }
        _ => None,
    }
}

/// 在一段透传 Rust 文本里逐行找 `let mut <name>: Option<...> = ...;`。
fn option_let_in_text(text: &str, name: &str) -> Option<String> {
    for line in text.lines() {
        let t = line.trim();
        let Some(rest) = t.strip_prefix("let ") else { continue };
        let Some(rest) = rest.strip_prefix("mut ") else { continue };
        let ident: String = rest
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        if ident != name {
            continue;
        }
        let after = rest[ident.len()..].trim_start();
        let Some(ty) = after.strip_prefix(':') else { continue };
        let Some(inner) = ty.trim_start().strip_prefix("Option<") else { continue };
        // 取 `Option<` 之后到匹配的 `>` 为止的内层类型文本
        let Some(end) = find_matching_angle(inner, '<') else { continue };
        let inner_ty = inner[..end].trim();
        if inner_ty.is_empty() {
            continue;
        }
        return Some(inner_ty.to_string());
    }
    None
}

/// 在 `s` 中找到与已消费的 `<` 匹配的 `>` 的下标（支持嵌套 `<`/`>`）。
fn find_matching_angle(s: &str, open: char) -> Option<usize> {
    let close = match open { '<' => '>', _ => '>' };
    let mut depth = 1i32;
    for (i, c) in s.char_indices() {
        if c == open {
            depth += 1;
        } else if c == close {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
        }
    }
    None
}

/// `read with` 边的接收端类型检查（RSC-E037）。
///
/// §8.1：`read with(x)` 生成 `Arc::clone(&x)`，因此接收端 `receive(k: T)` 的**注解**
/// 必须写成 `Arc<T>`。历史上 gen 完全忽略 mode，把原值直接按位置传 → 接收端注解
/// `Arc<String>` 时撞 rustc 的 "expected Arc, found String"，报错信息指不到 DSL。
/// 现在在契约期就报出来。
///
/// 只在接收键**有显式注解**时判定；无注解时类型由 gen 的 D2 传播决定，这里不猜。
fn check_read_with_receiver(program: &Program, cell: &CellDef, j: &JumpStmt, diags: &mut Vec<Diagnostic>) {
    if !matches!(j.mode, Some(TransMode::ReadWith) | Some(TransMode::ForceReadWith)) {
        return;
    }
    for target in &j.targets {
        let Some(tc) = program.cell(target) else { continue };
        for arg in &j.args {
            let key = arg.effective_key();
            if key.is_empty() { continue }
            let Some(pk) = tc.receive.keys.iter().find(|k| k.name == key) else { continue };
            let Some(ty) = &pk.ty else { continue };
            let ty_text = ty.text.trim();
            if !starts_with_arc(ty_text) {
                diags.push(
                    Diagnostic::error(
                        ccode::E037,
                        format!("`read with({key})` 要求接收端 `{target}` 的键 `{key}` 注解为 Arc<T>"),
                        arg.span,
                    )
                    .with_detail(format!(
                        "§8.1：read with 生成 `Arc::clone(..)`，接收端应写 `receive({key}: Arc<..>)`，\
                         当前是 `{ty_text}`；只读共享请保持 Arc，独占所有权请改 `go with`"
                    ))
                    .with_cell(cell.name.clone()),
                );
            }
        }
    }
}

/// 类型文本是否以 `Arc <` 开头（允许任意空白、`std::sync::Arc`、以及 `&Arc<` 之外的形式）。
fn starts_with_arc(ty: &str) -> bool {
    let t: String = ty.chars().filter(|c| !c.is_whitespace()).collect();
    t.starts_with("Arc<") || t.ends_with("::Arc<") || t.contains("::Arc<")
}

/// D5：`over` 派生数与多包 receive 静态槽位的匹配检查。
///
/// - 槽位 > 静态元素数 → RSC-E045（多出来的 `g.Wk.key` 永远取不到值；gen 会用
///   `Default::default()` 兜底，那是静默的错误数据）；
/// - 静态元素数 > 槽位 → RSC-W002（"取前 N 并告警"，D5 裁定的告警分支）；
/// - 集合大小运行期未知 → 不报（否则每个真实并行程序都自带警告）。
fn check_over_slots(program: &Program, cell: &CellDef, j: &JumpStmt, diags: &mut Vec<Diagnostic>) {
    let Some(group) = &j.group else { return };
    let Some(over) = &j.over else { return };
    let slots = group_slot_count(cell, group);
    if slots == 0 {
        return; // 父侧不读多包 → 无槽位可比
    }
    let Some(n) = static_collection_len(program, cell, over.collection.text.trim()) else { return };
    if slots > n {
        diags.push(
            Diagnostic::error(
                ccode::E045,
                format!("group `{group}` 的多包 receive 声明了 {slots} 个槽位，但 over 集合只有 {n} 个元素"),
                over.collection.span,
            )
            .with_detail(
                "§7.1 / D5：槽位多于元素时，超出的 `g.Wk.key` 取不到真实值。\
                 请把 receive 的 W 槽位减到元素个数，或让 over 集合至少提供 slots 个元素"
                    .to_string(),
            )
            .with_cell(cell.name.clone()),
        );
    } else if n > slots {
        diags.push(
            Diagnostic::warning(
                ccode::W002,
                format!("over 集合有 {n} 个元素，group `{group}` 只接收前 {slots} 个包"),
                over.collection.span,
            )
            .with_detail("§7.1 / D5：多出来的实例结果按 D4 增量回收直接丢弃".to_string())
                .with_cell(cell.name.clone()),
        );
    }
}

/// `group` 在本 Cell 多包 receive 里占用的最大槽位下标 + 1（与 gen 的 `group_slots` 同语义）。
fn group_slot_count(cell: &CellDef, group: &str) -> usize {
    cell.receive
        .keys
        .iter()
        .filter_map(|k| {
            let pkg = k.pkg.as_deref()?;
            let mut it = pkg.split('.');
            if it.next()? != group { return None; }
            let n: usize = it.next()?.strip_prefix('W')?.parse().ok()?;
            if n == 0 { None } else { Some(n) }
        })
        .max()
        .unwrap_or(0)
}

/// 静态可知的集合长度：字面数组 `[a, b, c]`（空数组 = 0）；`(a..=b)` 数字闭区间。
///
/// 其他形态（标识符、`collect()`、函数调用…）返回 `None` = 运行期未知。
fn static_collection_len(_program: &Program, _cell: &CellDef, text: &str) -> Option<usize> {
    let t = text.trim();
    if let Some(inner) = t.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        let inner = inner.trim();
        if inner.is_empty() {
            return Some(0);
        }
        return count_top_level_commas(inner).map(|c| c + 1);
    }
    if let Some(inner) = t.strip_prefix('(').and_then(|s| s.strip_suffix(')')) {
        let inner = inner.trim();
        if let Some(idx) = inner.find("..=") {
            let lo = inner[..idx].trim().parse::<i128>().ok()?;
            let hi = inner[idx + 3..].trim().parse::<i128>().ok()?;
            return if hi >= lo { Some((hi - lo + 1) as usize) } else { Some(0) };
        }
    }
    None
}

/// 数**顶层**逗号（忽略嵌套 `[] () {} <>` 与字符串字面量内部）。
fn count_top_level_commas(inner: &str) -> Option<usize> {
    let mut depth = 0i32;
    let mut commas = 0usize;
    let mut in_str = false;
    let mut prev_backslash = false;
    for c in inner.chars() {
        if in_str {
            if c == '"' && !prev_backslash {
                in_str = false;
            }
            prev_backslash = c == '\\' && !prev_backslash;
            continue;
        }
        match c {
            '"' => in_str = true,
            '[' | '(' | '{' => depth += 1,
            ']' | ')' | '}' => depth -= 1,
            ',' if depth == 0 => commas += 1,
            _ => {}
        }
    }
    if depth != 0 || in_str {
        return None; // 不合法/不可解析 → 当作运行期未知
    }
    Some(commas)
}

/// 单源跨边校验（Plain / Recurse）。
fn check_single_target(
    cell: &CellDef,
    j: &JumpStmt,
    target: &str,
    table: &ContractTable,
    diags: &mut Vec<Diagnostic>,
) {
    let recv_keys = match table.cell_inputs.get(target) {
        Some(v) => v,
        None => return, // 已在上层报 E042
    };

    // jump.args 的键集 → 目标 cell 的 receive 必须被覆盖
    let edge_keys: HashSet<String> = j
        .args
        .iter()
        .map(|a| a.effective_key())
        .filter(|k| !k.is_empty())
        .collect();

    // 单源场景：每个 recv_keys 必须在 edge_keys 里
    for k in recv_keys {
        if !edge_keys.contains(k) {
            diags.push(
                Diagnostic::error(
                    code::E042,
                    format!("目标 Cell `{target}` 的 receive 键 `{k}` 未在 jump 实参中出现"),
                    j.span,
                )
                .with_detail(format!(
                    "§11.1：jump 实参键集 = {:?}",
                    edge_keys.iter().collect::<Vec<_>>()
                ))
                .with_cell(cell.name.clone()),
            );
        }
    }
    let _ = cell;
}

/// `jump and` 的实参元数检查（§7.1 等价展开：over 元素 = 那一个 `go with(arg)` 实参）。
///
/// 规则：目标 Cell 的 receive 键中，**恰好一个** 由 over 元素供给，其余必须由
/// `go with` / `read with` 显式给出。历史上 gen 只会 `{callee}(item)`（单参），
/// 多参目标要么撞 rustc 元数错误、要么静默丢参数。现在契约期就报清。
fn check_and_arity(program: &Program, cell: &CellDef, j: &JumpStmt, diags: &mut Vec<Diagnostic>) {
    let edge_keys: HashSet<String> = j
        .args
        .iter()
        .map(|a| a.effective_key())
        .filter(|k| !k.is_empty())
        .collect();
    for target in &j.targets {
        let Some(tc) = program.cell(target) else { continue };
        let unfilled: Vec<String> = tc
            .receive
            .keys
            .iter()
            .map(|k| k.name.clone())
            .filter(|k| !edge_keys.contains(k))
            .collect();
        if j.over.is_some() {
            if unfilled.len() > 1 {
                diags.push(
                    Diagnostic::error(
                        code::E042,
                        format!("`jump and {target}` 的 over 只能供给 1 个实参，`{target}` 还有 {} 个 receive 键没有来源", unfilled.len()),
                        j.span,
                    )
                    .with_detail(format!(
                        "§7.1：over 元素对应单个实参；其余键请用 `go with(..)` / `read with(..)` 给出。缺：{unfilled:?}"
                    ))
                    .with_cell(cell.name.clone()),
                );
            } else if unfilled.is_empty() && j.targets.len() == 1 {
                // 同一个 §7.1 规则的**另一个方向**：over 元素必须落在恰好一个键上，
                // 键全被显式供给（或目标干脆没有 receive）时它就没地方去了。改前这条静默放行，
                // 实测两种后果都真实存在（`docs/05` P1-3 渗出的新缺陷，命令见该条）：
                //   1. 键全给了 ⇒ 生成物对每个元素都传**同一个实参**，集合的值被整个丢掉
                //      （`over vec![1i64, 2i64]` + `go with(5i64 -> x)` 实测打出 `x= 5` 两次）；
                //   2. 目标没有 receive ⇒ 元素还是被当成 1 个实参位传下去，rustc E0061。
                // 多目标 + over 不在这里报：那个形状的 `over` 语义 §7 根本没定义，
                // 生成物走的是「每目标各 1 个实例」的元组路径，已单独登记在 P3。
                diags.push(
                    Diagnostic::error(
                        code::E042,
                        format!("`jump and {target}` 的 over 元素没有可落位的 receive 键"),
                        j.span,
                    )
                    .with_detail(
                        "§7.1：over 元素就是那一个实参，目标的 receive 必须**恰好留一个键**不给 \
                         `go with` / `read with`。这里所有键都已有来源（或目标没有 receive 键），\
                         于是集合的值会被整个丢掉，或让生成物多出 1 个实参位（rustc E0061）。\
                         请给目标留一个由 over 供给的键，或者删掉 `over`"
                            .to_string(),
                    )
                    .with_cell(cell.name.clone()),
                );
            }
        } else if !unfilled.is_empty() {
            diags.push(
                Diagnostic::error(
                    code::E042,
                        format!("`jump and {target}` 没有 over，且 {target} 的 receive 键 {unfilled:?} 无来源"),
                    j.span,
                )
                .with_detail("§7.1：无 over 时所有 receive 键都必须由 go with / read with 显式传入".to_string())
                .with_cell(cell.name.clone()),
            );
        }
    }

    // ---- 多余实参（RSC-W004）----
    //
    // **口径与上面的 unfilled 反方向**：缺来源是错误（子实例会拿到默认值 = 静默的错误数据），
    // 而多给的实参只是没人接收，程序照跑、`jump and` 的语义也不依赖它，所以按 D5/W002
    // 同一族处理成**告警**（拦住合法程序比漏报更糟，见 `docs/05` 的「零误报核查」）。
    for key in unconsumed_and_args(program, j) {
        let consumed = target_receive_keys(program, j);
        diags.push(
            Diagnostic::warning(
                ccode::W004,
                format!("`jump and` 的实参键 `{key}` 不在任何目标的 receive 键里"),
                arg_span_of(j, &key),
            )
            .with_detail(format!(
                "§7.1/§10.5：该实参仍会求值（副作用保留）但不进任何子实例；\
                 无 over 时它还会让生成物多出一个实参位（rustc E0061）。\
                 目标可接收的键：{consumed:?}"
            ))
            .with_cell(cell.name.clone()),
        );
    }
}

/// `jump and` 的实参里**没有任何目标 Cell 的 receive 键接收**的那些键名（RSC-W004 的判定）。
///
/// 公开给 `rscel-cli` 的 rustc 反映射复用：元数类失败（rustc E0061）的根因就是这同一件事，
/// 两处各抄一份口径迟早漂移（本仓库为「同一个数字两处定义」记过账，见 `docs/02` §15.2 末尾）。
///
/// 判定用**所有目标键名的并集**：`jump and b, c go with(a -> x, b_key -> y)` 里
/// `x` 可能只有 `c` 接收，逐目标判会把它报成多余（多目标各取自己那份是 §6.4 的正常形状）。
/// 键名来源与 [`check_and_arity`] 的 `unfilled` 同一个（`receive.keys[].name`，不剥包前缀）。
pub fn unconsumed_and_args(program: &Program, j: &JumpStmt) -> Vec<String> {
    let consumed = target_receive_keys(program, j);
    j.args
        .iter()
        .map(|a| a.effective_key())
        .filter(|k| !k.is_empty() && !consumed.contains(k))
        .collect()
}

/// 一条 jump 的所有目标 Cell 的 receive 键名（保序去重）。
fn target_receive_keys(program: &Program, j: &JumpStmt) -> Vec<String> {
    let mut consumed: Vec<String> = Vec::new();
    for target in &j.targets {
        let Some(tc) = program.cell(target) else { continue };
        for k in &tc.receive.keys {
            if !consumed.contains(&k.name) {
                consumed.push(k.name.clone());
            }
        }
    }
    consumed
}

/// 键名对应的实参位置（诊断指到具体那个实参，而不是整条 jump）。
///
/// 找不到时退回 `j.span`：`unconsumed_and_args` 的键名本来就来自 `j.args`，
/// 走不到这一支，留兜底只是为了不让诊断没有位置可指。
fn arg_span_of(j: &JumpStmt, key: &str) -> rscel_parser::Span {
    j.args
        .iter()
        .find(|a| a.effective_key() == key)
        .map(|a| a.span)
        .unwrap_or(j.span)
}

/// 处理 sync 的 E035。
///
/// `path` 是这条 sync 的**作用域路径**（[`SyncSite::path`]），判据由
/// [`prefix_statements`] 给出：只看它**能看见**且排在它前面的语句 ——
/// - group 是否在更早的 `jump and ... group <g>` **或** `jump recurse ... group <g>`
///   中创建过（§6.3 明确 `jump recurse` 也创建 group——spec §6.3 / 附录 A.7 用例）
/// - 该 group 是否已经被更早的 `jump sync <g>` sync 过
///
/// 顶层那条 sync 的路径是 `[它的顶层下标]`，于是本函数与改前的"扫 `cell.body[..stmt_idx]`"
/// 逐字等价；块语句里那条以前**根本不进这个函数**（P1-18 复现 A 的漏报就是这一格）。
///
/// 之前的实现 bug：把整个 body 的所有 sync 都算入 synced 集合，导致合法程序误报 E035
/// "已 sync 过"。修法是只看当前 sync 之前的部分。
fn check_sync_stmt(cell: &CellDef, group: &Ident, span: rscel_parser::Span, path: &[usize], diags: &mut Vec<Diagnostic>) {
    let mut created = false;
    let mut synced = false;
    for stmt in prefix_statements(cell, path) {
        match stmt {
            Stmt::Jump(j) if matches!(j.kind, JumpKind::And | JumpKind::Recurse) => {
                if j.group.as_deref() == Some(group.as_str()) {
                    created = true;
                }
            }
            Stmt::Sync { group: g, .. } if g == group => {
                synced = true;
            }
            _ => {}
        }
    }
    if !created {
        // 两种形状分开说（`docs/05` P1-20 的措辞那一格，2026-10-16 随作用域裁定一起收）：
        // 本 Cell 压根没写过这个 group 是拼写错误；写过、但写在**别的作用域**里是另一回事，
        // 说它"未在本 Cell 创建"是假话，而假话会把用户往"补一条 group 创建"那个错方向引。
        let created_elsewhere = group_creators_in_cell(cell).iter().any(|g| g == group);
        let (message, detail) = if created_elsewhere {
            (
                format!("`jump sync {group}` 看不见它的创建者：group `{group}` 创建在别的块里"),
                "§6.5 / §3.5.2：组句柄是**创建它那一层块**的局部变量，出了那层块就没了，\
                 所以同层或外层（排在它之前）的 `jump sync` 才引用得到它。两种改法：\
                 ① 把这条 `jump sync` 搬进创建它的那个块里；② 把创建它的那条 jump 提到与这条 \
                 sync 同一层（或顶层，前提是那里没有需要它先成立的条件）".to_string(),
            )
        } else {
            (
                format!("`jump sync {group}` 引用的 group 未在本 Cell 创建"),
                "§6.3/§6.5：`jump and ... group <g>` 或 `jump recurse ... group <g>` \
                 必须先于 `jump sync <g>` 出现"
                    .to_string(),
            )
        };
        diags.push(
            Diagnostic::error(ccode::E035, message, span)
                .with_detail(detail)
                .with_cell(cell.name.clone()),
        );
        return;
    }
    if synced {
        diags.push(
            Diagnostic::error(
                ccode::E035,
                format!("`jump sync {group}` 已 sync 过"),
                span,
            )
            .with_detail("§5.5：同一 group 只能 sync 一次".to_string())
            .with_cell(cell.name.clone()),
        );
    }
}

// ---------------------------------------------------------------- receive 多包校验（E043 / E044）

/// 校验多包 receive（E043 / E044）。
///
/// 包名形态是 `<group>.W<n>`（§9.4 / D5），所以：
/// 1. 在本 Cell 里找到创建 `group` 的那条 jump（`jump and` 或 `jump recurse`），
///    拿到它的目标列表与是否有 `over`；
/// 2. 槽位 `W<n>` → 子 Cell：多目标按**入组顺序**（`W1` = 第 1 个目标，§6.4）；
///    单目标（含 `over` 派生 N 个同 Cell 实例）时所有槽位都指向该目标；
/// 3. 键名必须在所选子 Cell 的输出契约里，否则 E044。
///
/// 修前的两个缺陷：
/// - 用**全局** `table.group_members`（按 group 名合并了不同 Cell 的同名 group），
///   且把 `pkg`（`g1.W1`）直接与 Cell 名比较 → 规范 §6.4 的合法样例被判 E044；
/// - `children.len() >= 2` 的门槛让**单目标** group（最常见形态）完全不校验键名，
///   于是 `g1.W1.不存在的键` 一路溜到 rustc 才炸。
pub fn check_multisrc_receive(
    cell: &CellDef,
    table: &ContractTable,
    diags: &mut Vec<Diagnostic>,
) {
    // 本 Cell 创建过的 group（`jump and` / `jump recurse` 带 group 的，块语句里的也算）。
    let groups_created = group_creators_in_cell(cell);

    // 1) 包名**形状**校验：`<group>.W<n>` 必须是本 Cell 某个已创建 group 的槽位。
    //    这一步与 `jump sync` 无关 —— `receive(z.key)` / `receive(g9.W1.a)`（g9 没创建）
    //    这类拼写错误要无条件报出来，而不是因为"本地找不到创建者"就整段跳过。
    for k in &cell.receive.keys {
        let Some(pkg) = &k.pkg else { continue };
        let matched = groups_created.iter().any(|g| parse_slot(pkg, g).is_some());
        if !matched {
            diags.push(
                Diagnostic::error(
                    code::E044,
                    format!("包名 `{pkg}` 不是本 Cell 任何 group 的合法槽位"),
                    k.span,
                )
                .with_detail(format!(
                    "§9.4 / D5：形态必须是 `<group>.W<n>`（n 从 1 开始）。本 Cell 创建的 group = {groups_created:?}"
                ))
                .with_cell(cell.name.clone()),
            );
        }
    }

    // 2) 逐个 `jump sync`（顶层 + §3.5.2 块语句里嵌套的，`docs/05` P1-18）：槽位 → 子 Cell，
    //    键名必须在该子 Cell 的输出契约里。gen 对块语句是递归发射的，块里那条 sync 照样会
    //    发解包代码，所以这一遍也必须递归 —— 改前只扫顶层，"创建者在顶层、sync 在块里"
    //    这一格的键名校验整格空转（实测 `g1.W1.BOGUS` 零诊断，要到 rustc 才炸）。
    //    创建者的查找按**这条 sync 自己的作用域**（[`find_group_creator`]，`docs/05` P1-20
    //    2026-10-16 随「块就是绑定作用域」那条裁定扩面，改前只看顶层）：解包代码发在这条
    //    sync 所在的那一层块里，所以"这个槽位对应哪个子 Cell"只能问这一处看得见的创建者，
    //    兄弟块里那个同名 group 会给另一张目标表。
    for site in cell_sync_stmts(cell) {
        let g = site.group;
        let Some(creator) = find_group_creator(cell, g, &site.path) else { continue };
        let targets = &creator.targets;
        // 多源（≥2 个目标且非 over 派生）时，裸键必须包限定（E043）。
        let multi_source = targets.len() >= 2;
        for k in &cell.receive.keys {
            match &k.pkg {
                None => {
                    if multi_source {
                        diags.push(
                            Diagnostic::error(
                                code::E043,
                                "多源并行组 receive 必须使用 `包.变量` 限定",
                                k.span,
                            )
                            .with_detail(format!(
                                "§9.4：group `{g}` 的目标为 {:?}，裸键 `{}` 无法判定来源",
                                targets, k.name
                            ))
                            .with_cell(cell.name.clone()),
                        );
                    }
                }
                Some(pkg) => {
                    // 不属于本 group 的包名由第 1 步（形状校验）或它自己的 sync 处理，
                    // 这里直接跳过，避免同一个键被双重诊断。
                    let Some(slot) = parse_slot(pkg, g) else { continue };
                    let Some(child) = slot_to_child(targets, slot, multi_source) else {
                        diags.push(
                            Diagnostic::error(
                                code::E044,
                                format!("槽位 `{pkg}` 超出 group `{g}` 的目标数 {}", targets.len()),
                                k.span,
                            )
                            .with_detail(format!(
                                "§6.4：多目标 `jump and` 的 W 编号按入组顺序对应目标 {:?}；\
                                 over 派生的 N 个实例共用一个目标",
                                targets
                            ))
                            .with_cell(cell.name.clone()),
                        );
                        continue;
                    };
                    let outs = table.cell_outputs.get(child).cloned().unwrap_or_default();
                    if !outs.iter().any(|o| o == &k.name) {
                        diags.push(
                            Diagnostic::error(
                                code::E044,
                                format!("键 `{}` 不在子 Cell `{child}` 的输出契约中", k.name),
                                k.span,
                            )
                            .with_detail(format!(
                                "§9.4：子 Cell `{child}` 输出键集 = {outs:?}"
                            ))
                            .with_cell(cell.name.clone()),
                        );
                    }
                }
            }
        }
    }
}

/// 站在 `path` 那条 `jump sync` 的作用域里，找创建 `group` 的 jump 语句
/// （`jump and` / `jump recurse`）。
///
/// 走 [`prefix_statements`] 而不是「本 Cell 里随便找一条」，两侧读的是同一条判据：
/// 只认**排在这条 sync 之前、且同一层或外层**的创建者 —— 与组句柄 `__rsc_g_<group>`
/// 在生成物里的可见范围逐字一致（gen 的 `CreatedGroups` 出块即丢）。
fn find_group_creator<'a>(cell: &'a CellDef, group: &str, path: &[usize]) -> Option<&'a JumpStmt> {
    prefix_statements(cell, path).into_iter().find_map(|s| match s {
        Stmt::Jump(j)
            if matches!(j.kind, JumpKind::And | JumpKind::Recurse)
                && j.group.as_deref() == Some(group) =>
        {
            Some(j)
        }
        _ => None,
    })
}

/// 校验多包 receive 别名的**绑定作用域**（RSC-E053，§6.5 + §3.5.2，`docs/05` P1-21）。
///
/// 判据只有一句：**引用点必须在别名绑定的作用域里**。它与 P1-20 那句裁定（「§3.5.2 块语句
/// 就是 group 与多包 receive 别名的绑定作用域」）读的是同一条代码事实，只是补上**引用者**
/// 那一侧 —— P1-18 复现 A 与 P1-20 收的是**创建者 / sync** 那一侧（E035、E044）。
///
/// 为什么缺它就是 P1：`emit_sync` 把解包 `let v_<id>` 发在**这条 `jump sync` 所在的那一层块
/// 里**，而 gen 的 `rewrite` 按整段透传文本换名字、不看语句在哪一层 ⇒ 块外那句读法被换成
/// 一个在那一层根本不存在的变量。改前臂（`e4d9fa6956…`）实测：形状 `n1` / `n3` / `n4` / `n6`
/// 全部 `check OK: 2 cells, 0 errors` 退 **0** + `build` 退 **2**（rustc `E0425: cannot find
/// value \`v_a\``，反映射指得回 `cell main @ 8:1`），契约期一条自己的诊断都不发。
/// 那四个形状里没有一个是合法程序该受的待遇，而其中 `n4`（`let b = a + 1i64;`）证明
/// **只钉 `out` 那一支关不掉这一族** ⇒ 本条按整族的判据落地，覆盖面 = gen 侧重写调用点集合。
pub fn check_multisrc_alias_scope(cell: &CellDef, diags: &mut Vec<Diagnostic>) {
    let aliases = block_scoped_aliases(cell);
    if aliases.is_empty() {
        return;
    }
    // 包名形状非法（`g9.W1` 而 g9 从没创建）由 E044 点名，这里不叠第二条；
    // 形状合法但**跨块**的那一格同样已由 E035 在 sync 处拒掉 ⇒ 两处都按"本 Cell 创建过的
    // group"这一集合放行判定，避免同一根因三个码。
    let groups_created = group_creators_in_cell(cell);
    let syncs = cell_sync_stmts(cell);
    // §6.5 的第二种拼法（点号全路径）：`pkg.name` → 它所属的那个别名。这一串与 gen 的
    // `collect_inputs` 往 `alias_to_var` 末尾追加的 `pkg_paths` 逐字同一条，两侧覆盖面才对得上。
    let dotted: Vec<(String, &str)> = aliases
        .iter()
        .map(|a| (slot_path(a), a.alias))
        .collect();
    let sites = collect_alias_ref_sites(cell, &dotted);
    for a in &aliases {
        if !groups_created.iter().any(|g| g == a.group) {
            continue;
        }
        let bindings: Vec<&SyncSite> = syncs.iter().filter(|s| s.group == a.group).collect();
        for site in &sites {
            if !site.refs.contains(a.alias) {
                continue;
            }
            if bindings.iter().any(|b| binding_reaches(&b.path, &site.chain)) {
                continue;
            }
            let key = slot_path(a);
            let (message, detail) = if bindings.is_empty() {
                (
                    format!("多包 receive 别名 `{}` 从未绑定：本 Cell 没有 `jump sync {}`", a.alias, a.group),
                    format!(
                        "§6.5：`{key}` 的值只在 `jump sync {}` 处从组结果解包成局部变量，\
                         本 Cell 一条都没有 ⇒ 这处引用在生成物里指向一个不存在的变量\
                         （rustc `E0425`、`build` 退 2）。改法：在创建 `group {}` 之后、与这处\
                         引用同一层（或更外层、且排在这处引用之前）补一条 `jump sync {}`",
                        a.group, a.group, a.group
                    ),
                )
            } else {
                let positions: Vec<String> = bindings
                    .iter()
                    .map(|b| format!("{}:{}", b.span.line, b.span.col))
                    .collect();
                (
                    format!("多包 receive 别名 `{}` 在绑定作用域之外被引用", a.alias),
                    format!(
                        "§6.5 / §3.5.2：`{key}` 由 `jump sync {}` 解包成**那一条 sync 所在那一层块**\
                         的局部变量（gen 的 `emit_sync`），出了那层块、或同块里排在它之前的语句都\
                         看不见它（rustc `E0425`、`build` 退 2）。本 Cell 里 `jump sync {}` 在 \
                         {}，这处引用在 {}:{}。两种改法：① 把这处引用挪进那条 sync 所在的那一层块里、\
                         且排在它之后；② 把 `jump sync {}` 提到与这处引用同一层（或更外层、且排在\
                         这处引用之前）",
                        a.group,
                        a.group,
                        positions.join(" / "),
                        site.span.line,
                        site.span.col,
                        a.group,
                    ),
                )
            };
            diags.push(
                Diagnostic::error(ccode::E053, message, site.span)
                    .with_detail(detail)
                    .with_cell(cell.name.clone()),
            );
        }
    }
}

/// 本 Cell 里那些**要到 `jump sync` 才在块内绑定**的 receive 别名（= 带包前缀的键）。
///
/// 裸键不在这一族：gen 在 Cell 入口就把它们绑成 `v_<id>`（`emit_receive_bindings`），
/// 整个 Cell 都看得见。别名取法与 gen 的 `collect_inputs` 逐字同一条 —— `as` 的个数与键数
/// 相等才用 `as` 里的名字，否则用键名（`g1.W1.A` 的键名是去掉包前缀的 `A`）。
fn block_scoped_aliases(cell: &CellDef) -> Vec<ScopedAlias<'_>> {
    let use_alias_clause = cell.receive.aliases.len() == cell.receive.keys.len();
    cell.receive
        .keys
        .iter()
        .enumerate()
        .filter_map(|(i, k)| {
            let pkg = k.pkg.as_deref()?;
            let group = pkg.split('.').next()?;
            Some(ScopedAlias {
                alias: if use_alias_clause {
                    cell.receive.aliases[i].as_str()
                } else {
                    k.name.as_str()
                },
                group,
                pkg,
                key_name: k.name.as_str(),
            })
        })
        .collect()
}

/// 一个块作用域绑定的多包别名（都是 `&str`，指向 `cell` 里的文本）。
struct ScopedAlias<'a> {
    alias: &'a str,
    /// 包前缀第一个点之前那一段（`g1.W1` → `g1`），与 [`parse_slot`] 比的是同一个名字。
    group: &'a str,
    pkg: &'a str,
    key_name: &'a str,
}

/// 一个槽位的 §6.5 点号全路径拼法（`pkg` = `g1.W1`、`key_name` = `A` → `g1.W1.A`）。
///
/// 同一个字符串有两处要用：诊断正文里点名槽位、以及 [`dotted_alias_reads`] 那张匹配表。
/// 由一个函数给出，免得"消息里的名字"与"识别用的名字"长歪（`docs/02` §15.2 末尾那句
/// 「同一个口径不许在两处各写一遍」登记的正是这一族）。
fn slot_path(a: &ScopedAlias<'_>) -> String {
    format!("{}.{}", a.pkg, a.key_name)
}

/// 一个可能被重写成 `v_<id>` 的透传文本单元，以及它**站在哪一层、排在哪一条**。
struct RefSite {
    /// 下标链，与 [`SyncSite::path`] 逐字同口径：最后一格是这条语句（这段文本）在**它自己
    /// 那一层块**里的语句下标，前面各格是外层块语句的下标；透传文本段不占下标。
    chain: Vec<usize>,
    span: rscel_parser::Span,
    /// 这段文本里作为**值**被读取的标识符：别名名来自与 C4 共用的
    /// [`crate::ownership::read_idents`]（漏报方向的词法判据），点号全路径那一半来自
    /// [`dotted_alias_reads`]（本码独有，理由写在那条函数的文档里）。
    refs: std::collections::BTreeSet<Ident>,
}

/// 绑定在下标链 `binding` 那条 `jump sync` 处发生，引用点 `r` 看得见它吗。
///
/// 判据就是 Rust 的词法作用域，与 gen 的发射顺序一一对应（`emit_rust_block` 把块间胶水发在
/// 本层、把花括号体发进 `{}` 里；`emit_sync` 的 `let v_<id>` 落在**这条 sync 所在那一层**）：
/// - 同层：引用必须排在 sync **之后**（排在之前那一格实测 `build` 退 2，`docs/05` P1-21 的 `n3`）；
/// - 引用在更深的层：外层下标逐格对齐，第一处分叉定胜负 —— 分叉处引用那条语句必须**排在**
///   sync 之后，兄弟块与 sync 之前那个语句体里的引用都看不见；
/// - 引用在更外的层（`r` 比 `binding` 短）：出块即失效 ⇒ 看不见。
fn binding_reaches(binding: &[usize], r: &[usize]) -> bool {
    if binding.is_empty() || r.len() < binding.len() {
        return false;
    }
    for j in 0..binding.len() - 1 {
        if r[j] != binding[j] {
            return false;
        }
    }
    r[binding.len() - 1] > binding[binding.len() - 1]
}

/// 收集本 Cell 全部**会被 gen 做别名重写**的透传文本单元，各带它的下标链。
///
/// 覆盖面是逐条对着 gen 的 `emit_stmt` / `emit_rust_block` 核出来的：透传语句、`out` 实参、
/// `exit` 实参、`jump` 的条件 / 实参 / `over` 集合与算子 / `concurrent_limit`、Cell 内
/// `extern rust{}` 的块体、块语句的透传文本。**不含** `return(<key> -> <alias>)` 那两支名字：
/// `emit_jump` 原样发 `{alias} = …` 与 `Some(__o.{key})`，那里没有重写，扫它就是自造误报。
///
/// `dotted` 是本 Cell 那些槽位的点号全路径拼法（`g1.W1.A` → 别名），识别方式见 [`alias_reads`]。
fn collect_alias_ref_sites(cell: &CellDef, dotted: &[(String, &str)]) -> Vec<RefSite> {
    let mut out = Vec::new();
    for (idx, stmt) in cell.body.iter().enumerate() {
        push_alias_ref_sites(&[], idx, stmt, dotted, &mut out);
    }
    out
}

/// 一条语句在 `prefix + [idx]` 这个位置上贡献的文本单元，然后往块语句里下钻。
fn push_alias_ref_sites(
    prefix: &[usize],
    idx: usize,
    stmt: &Stmt,
    dotted: &[(String, &str)],
    out: &mut Vec<RefSite>,
) {
    let mut chain = prefix.to_vec();
    chain.push(idx);
    for (text, span) in stmt_text_units(stmt) {
        out.push(RefSite { chain: chain.clone(), span, refs: alias_reads(text, dotted) });
    }
    if let Stmt::RustBlock { block } = stmt {
        push_block_ref_sites(&chain, block, dotted, out);
    }
}

/// 一块 `RawBlock` 的 `parts`：语句按 [`block_stmts`] 的下标记账，块间胶水单独记。
fn push_block_ref_sites(
    block_chain: &[usize],
    block: &RawBlock,
    dotted: &[(String, &str)],
    out: &mut Vec<RefSite>,
) {
    // 胶水的下标取「本层语句条数」，即记成排在所有语句**之后**。块头（`if c `）其实排在
    // 第一条语句之前，这样记会漏掉它那一格 —— 刻意选择：漏报仍由 rustc + 反映射兜住，
    // 误报会拦住合法程序，是更坏的那一侧（与 `ownership.rs` 模块文档里那两句"宁可漏报"同口径）。
    let glue_pos = block_stmts(block).len();
    let mut idx = 0usize;
    for part in &block.parts {
        match part {
            RawBlockPart::Text(t) => {
                let mut chain = block_chain.to_vec();
                chain.push(glue_pos);
                out.push(RefSite {
                    chain,
                    span: t.span,
                    refs: alias_reads(&t.text, dotted),
                });
            }
            RawBlockPart::Stmt(s) => {
                push_alias_ref_sites(block_chain, idx, s, dotted, out);
                idx += 1;
            }
        }
    }
}

/// 一段透传文本里所有**可能被 gen 换成 `v_<id>`** 的名字：别名本名 + 点号全路径。
///
/// 两半合起来才是 gen 那张 `alias_to_var` 的覆盖面（`collect_inputs` 既登记别名、
/// 又在表尾追加 `pkg.name`）。只留其中一半就是 P1-22 那批结尾登记的那一格：别名那一拼
/// 契约期退 1，点号那一拼契约期退 0、`build` 才退 2。
fn alias_reads(text: &str, dotted: &[(String, &str)]) -> std::collections::BTreeSet<Ident> {
    let mut refs = crate::ownership::read_idents(text);
    refs.extend(dotted_alias_reads(text, dotted));
    refs
}

/// §6.5 的第二种拼法：这段文本里有没有**整串等于某个已登记点号全路径**的读取。
///
/// 为什么不并进 `ownership::read_idents`（那里是 E053 与 C4 共用的那份词法扫描）：把
/// 「`.` 之后的标识符算读取」改进去会同时动所有权那一族的判定面（`ret.A` 会被记成一次
/// 对 `A` 的读取，`over` 管道闭包那一族首当其冲），那是第二个因素 ⇒ 本码单独扫一遍，
/// C4 一个字不动（`docs/05` P1-36「为什么本批不修」那条给的正是这个理由）。
///
/// 词法走法逐字对着 gen 的 `rewrite` / `longest_path_hit`，因为两侧认的必须是同一批文本：
/// - 行注释、块注释、`"…"` / `b"…"` / `r"…"` / `br"…"` / `'c'` / 生命周期整体跳过 ⇒ gen
///   不重写它们，这里把它们算成读取就是拦合法程序（`out("g1.W1.A", …)` 那格）；
/// - 数字开头的一串标识符字节整体跳过 ⇒ gen 主循环把 `12g1` 当数字透传，`12cur` 那一族
///   自 P1-4 起就是它的反面闸门；
/// - 只在**标识符 token 起点**试匹配，且起点前（跳过空白）是 `.` 就不试 ⇒ 那是别人的字段链
///   （`x.g1.W1.A`），gen 的 `longest_path_hit` 第一句就判不命中；
/// - 段与段之间不跨空白 ⇒ `g1 . W1 . A` 在 gen 那里不构成一条路径（`next_path_segment`
///   要的是「`.` 紧跟标识符起始」）；
/// - 命中取**最长前缀**并从此处之后接着走 ⇒ `g1.W1.A.abs()` 换前三段（P1-22 的第一格）。
fn dotted_alias_reads(text: &str, dotted: &[(String, &str)]) -> std::collections::BTreeSet<Ident> {
    let mut out = std::collections::BTreeSet::new();
    if dotted.is_empty() {
        return out;
    }
    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    while i < len {
        let b = bytes[i];

        // ---- 注释 ----
        if b == b'/' && i + 1 < len && bytes[i + 1] == b'/' {
            i += 2;
            while i < len && bytes[i] != b'\n' {
                i += 1;
            }
            if i < len {
                i += 1;
            }
            continue;
        }
        if b == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < len && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = if i + 1 < len { i + 2 } else { len };
            continue;
        }

        // ---- b"…" / b'…' / br#"…"# ----
        if b == b'b' && i + 1 < len {
            match bytes[i + 1] {
                b'"' => {
                    i = skip_str_literal(bytes, i + 1);
                    continue;
                }
                b'\'' => {
                    i = skip_char_or_lifetime(bytes, i + 1);
                    continue;
                }
                b'r' if i + 2 < len && matches!(bytes[i + 2], b'"' | b'#') => {
                    i = skip_raw_string(bytes, i + 1);
                    continue;
                }
                _ => {}
            }
        }
        // ---- r"…" / r#"…"# ----
        if b == b'r' && i + 1 < len && matches!(bytes[i + 1], b'"' | b'#') {
            i = skip_raw_string(bytes, i);
            continue;
        }
        // ---- "…" ----
        if b == b'"' {
            i = skip_str_literal(bytes, i);
            continue;
        }
        // ---- 'c' / 'ident ----
        if b == b'\'' {
            i = skip_char_or_lifetime(bytes, i);
            continue;
        }
        // ---- 数字字面量：紧跟的一串标识符字节一起当数字吞掉（与 gen 主循环同一条）----
        if b.is_ascii_digit() {
            while i < len && is_ident_cont(bytes[i]) {
                i += 1;
            }
            continue;
        }

        // ---- 标识符 token ----
        if !path_ident_start(b) {
            i += 1;
            continue;
        }
        let start = i;
        let mut tok_end = i;
        while tok_end < len && is_ident_cont(bytes[tok_end]) {
            tok_end += 1;
        }
        if preceded_by_dot(bytes, start) {
            i = tok_end;
            continue;
        }
        let mut hit: Option<&str> = None;
        let mut hit_end = tok_end;
        let mut seg_end = tok_end;
        loop {
            let token = &text[start..seg_end];
            if let Some((_, alias)) = dotted.iter().find(|(p, _)| p == token) {
                hit = Some(alias);
                hit_end = seg_end;
            }
            match next_path_segment(bytes, seg_end) {
                Some(next) => seg_end = next,
                None => break,
            }
        }
        i = match hit {
            Some(alias) => {
                out.insert(alias.to_string());
                hit_end
            }
            None => tok_end,
        };
    }
    out
}

/// `end` 处若是「`.` 紧跟标识符起始」，返回那一段结束的字节下标，否则 `None`。
/// 与 gen 的 `next_path_segment` 同一条：不跨空格，`a . b` / `a..b` / `t.0` 都不续接。
fn next_path_segment(bytes: &[u8], end: usize) -> Option<usize> {
    if bytes.get(end).copied()? != b'.' {
        return None;
    }
    let mut j = end + 1;
    if !matches!(bytes.get(j), Some(c) if path_ident_start(*c)) {
        return None;
    }
    while matches!(bytes.get(j), Some(c) if is_ident_cont(*c)) {
        j += 1;
    }
    Some(j)
}

/// `start` 之前（跳过空白）是不是一个 `.` —— gen 的 `preceded_by_dot` 同一条。
fn preceded_by_dot(bytes: &[u8], start: usize) -> bool {
    let mut k = start;
    while k > 0 {
        k -= 1;
        if !bytes[k].is_ascii_whitespace() {
            return bytes[k] == b'.';
        }
    }
    false
}

/// 跳过 `"…"`（含转义）：`at_quote` 落在开引号上，返回闭引号之后；未闭合时停在那个换行前。
fn skip_str_literal(bytes: &[u8], at_quote: usize) -> usize {
    let mut i = at_quote + 1;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b'"' => return i + 1,
            b'\n' => return i,
            _ => i += 1,
        }
    }
    i
}

/// 跳过原始字符串：`at_r` 落在那个 `r` 上（`br#"…"#` 的调用方传 `r` 的下标）。
fn skip_raw_string(bytes: &[u8], at_r: usize) -> usize {
    let mut i = at_r + 1;
    let mut hashes = 0usize;
    while i < bytes.len() && bytes[i] == b'#' {
        hashes += 1;
        i += 1;
    }
    if i >= bytes.len() || bytes[i] != b'"' {
        return i; // 不是原始字符串（主循环下一步按标识符处理），与 gen 同一条退路
    }
    i += 1;
    while i < bytes.len() {
        if bytes[i] == b'"' {
            let mut k = 0usize;
            while k < hashes && i + 1 + k < bytes.len() && bytes[i + 1 + k] == b'#' {
                k += 1;
            }
            if k == hashes {
                return i + 1 + hashes;
            }
        }
        i += 1;
    }
    i
}

/// 跳过字符字面量 `'c'`（含转义）或生命周期 `'ident`：`at_quote` 落在开引号上。
fn skip_char_or_lifetime(bytes: &[u8], at_quote: usize) -> usize {
    let mut i = at_quote + 1;
    if i >= bytes.len() {
        return i;
    }
    if bytes[i] == b'\\' {
        i += 1;
        if i < bytes.len() {
            i += 1;
        }
        if i < bytes.len() && bytes[i] == b'\'' {
            i += 1;
        }
    }
    while i < bytes.len() && is_ident_cont(bytes[i]) {
        i += 1;
    }
    if i < bytes.len() && bytes[i] == b'\'' {
        i += 1;
    }
    i
}

#[inline]
fn path_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

#[inline]
fn is_ident_cont(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// 一条语句**自身**携带的透传文本（块语句的花括号体不在此列，由上面那个 walker 下钻）。
fn stmt_text_units(stmt: &Stmt) -> Vec<(&str, rscel_parser::Span)> {
    fn unit(r: &rscel_parser::RawRust) -> (&str, rscel_parser::Span) {
        (r.text.as_str(), r.span)
    }
    let mut out = Vec::new();
    match stmt {
        Stmt::RawRust(r) => out.push(unit(r)),
        Stmt::Out { args, .. } => out.extend(args.iter().map(unit)),
        Stmt::Exit { args, .. } => out.extend(args.iter().map(|a| unit(&a.expr))),
        Stmt::ExternRustBlock { body, span, .. } => out.push((body.text.as_str(), *span)),
        Stmt::Jump(j) => {
            if let Some(c) = &j.condition {
                out.push(unit(c));
            }
            out.extend(j.args.iter().map(|a| unit(&a.expr)));
            if let Some(o) = &j.over {
                out.push(unit(&o.collection));
                for op in &o.ops {
                    let c = match op {
                        OverOp::Filter(c)
                        | OverOp::Map(c)
                        | OverOp::FlatMap(c)
                        | OverOp::Take(c)
                        | OverOp::Skip(c) => c,
                    };
                    out.push(unit(c));
                }
            }
            if let Some(lim) = &j.concurrent_limit {
                out.push(unit(lim));
            }
        }
        // `die` / `jump sync` 不带透传文本；块语句由 `push_block_ref_sites` 往里下钻。
        Stmt::Die { .. } | Stmt::Sync { .. } | Stmt::RustBlock { .. } => {}
    }
    out
}

/// `g1.W3` + group `g1` → `Some(3)`；不匹配 group 或非 W 形态 → `None`。
fn parse_slot(pkg: &str, group: &str) -> Option<usize> {
    let mut it = pkg.split('.');
    if it.next()? != group {
        return None;
    }
    let n: usize = it.next()?.strip_prefix('W')?.parse().ok()?;
    if n == 0 || it.next().is_some() {
        return None;
    }
    Some(n)
}

/// 槽位 → 子 Cell 名。多目标按入组顺序（`W1` = targets[0]）；单目标全部指向它。
fn slot_to_child(targets: &[Ident], slot: usize, multi_source: bool) -> Option<&str> {
    if !multi_source {
        return targets.first().map(String::as_str);
    }
    targets.get(slot - 1).map(String::as_str)
}

/// 收集块语句（§3.5.2）里嵌套的 DSL `exit go with`，含再嵌套的块；每条**带上它自己的位置**。
///
/// 与 [`collect_block_jumps`] 同一条理由（`docs/05` P1-15 定下的那族）：收费的是这条 `exit`
/// **交回来的那些键**，而 gen 对块语句是递归发射的（`emit_stmt` → `Stmt::Exit` 那一支照样写
/// `return Some(Ret_<名> { 键: 实参 })`）⇒ 返回契约的键集必须一起覆盖，否则字段表少一个键，
/// 用户拿到的是 rustc 的 `E0560`（改前实测见 `docs/02` §3.7 那张表最后那一行）。
///
/// 位置那一半是 `docs/05` P1-37 加的：键集不一致那条判据要**逐条**点名"本条交回什么、缺哪个键、
/// 缺的那个键由第几行那条 `exit` 供"，只回实参表就退化成"一条诊断概括整个 Cell"，行列还得用户
/// 自己数——而改前 rustc 那两条读数（`s11.rs:305` / `s11.rs:308`）本来就是各自带位置的。
fn collect_block_exit_sites<'a>(block: &'a RawBlock, out: &mut Vec<(&'a Span, &'a [Arg])>) {
    for part in &block.parts {
        let RawBlockPart::Stmt(stmt) = part else { continue };
        match stmt {
            Stmt::Exit { args, span } => out.push((span, args)),
            Stmt::RustBlock { block } => collect_block_exit_sites(block, out),
            _ => {}
        }
    }
}

/// 一个 Cell 里的**全部** `exit go with`，每条带自己的 `Span`：顶层 + §3.5.2 块语句里嵌套的
/// （递归，按源文本顺序）。
///
/// [`cell_exit_args`] 是本函数的投影（抹掉位置那一半）。分成两个扫描器就是"同一个键集在几个
/// 地方各写一份"那种走歪，所以这张递归表只此一份。
pub(crate) fn cell_exit_sites(cell: &CellDef) -> Vec<(&Span, &[Arg])> {
    let mut out: Vec<(&Span, &[Arg])> = Vec::new();
    for stmt in &cell.body {
        match stmt {
            Stmt::Exit { args, span } => out.push((span, args)),
            Stmt::RustBlock { block } => collect_block_exit_sites(block, &mut out),
            _ => {}
        }
    }
    out
}

/// 一个 Cell 里的**全部** `exit go with` 的实参表：顶层 + §3.5.2 块语句里嵌套的（递归，
/// 按源文本顺序）。
///
/// 三个消费方共用它，为的是让"同一个键集在几个地方各写一份"这种走歪不再有地方发生：
/// [`collect_output_keys`]（§6.1 的输出契约，E044 / E048 / §9.4 都读它）、
/// [`cell_only_dies`]（"本 Cell 有没有 `exit`"）与 `topology.rs` 的图上输出键列表。
/// gen 侧对应的那一份是 `rscel-gen/src/ty.rs::cell_exit_args`，依赖方向是
/// check→parser、gen→parser，两侧只能各写一份同一条判据。
pub(crate) fn cell_exit_args(cell: &CellDef) -> Vec<&[Arg]> {
    cell_exit_sites(cell).into_iter().map(|(_, args)| args).collect()
}

/// 收集 cell 的输出契约（exit go with 键集并集，**含 §3.5.2 块语句里那条 `exit`**）。
pub fn collect_output_keys(cell: &CellDef) -> Vec<Ident> {
    use std::collections::BTreeSet;
    let mut set: BTreeSet<Ident> = BTreeSet::new();
    for args in cell_exit_args(cell) {
        for a in args {
            let k = a.effective_key();
            if !k.is_empty() {
                set.insert(k);
            }
        }
    }
    set.into_iter().collect()
}

/// 收集 cell 是否只能 die（整个 body 里没有 `exit go with`，**含 §3.5.2 块语句里那条**）。
///
/// 判据与 [`collect_output_keys`] 读的是同一张表（[`cell_exit_args`]）：只放宽后者会让一个
/// 只在块里 `exit` 的 Cell 同时读成"输出键集 = {v}"和"只能 die"，而 S3（子实例 die 时父侧
/// 多包 receive 缺键 ⇒ 契约期静态拒绝）吃的正是这一问。
pub fn cell_only_dies(cell: &CellDef) -> bool {
    cell_exit_args(cell).is_empty()
}

/// §9.1 规则 1 的唯一发出点（RSC-E040）：推不出键名的实参必须显式写 `expr -> key`。
///
/// 两侧共用一条判据（改前只有 jump 那一侧，`docs/05` P1-39）：后果也是同一条 —— gen 的字段表
/// 按 `Arg::effective_key()` **跳过**空键、发射那一句却写成位置名 `_{i}`，于是用户拿到的是 rustc
/// 的 `error[E0560]: struct `RetMain` has no field named `_0``：既不说这是语言错误，那串码在
/// `docs/02` §15.2 里也搜不到。**只动判据这一侧**：让 gen 也去猜一个 `_0` 字段名是两侧一起猜，
/// §9.1 那句「推不出来就要求写键名」永远落不了地（D2「绝不猜」同一条红线）。
///
/// 消息、位置与 `detail` 只在这里写一次；扫描面（jump 实参 / `exit` 实参）归各自的调用方。
fn check_arg_key(cell: &CellDef, arg: &Arg, diags: &mut Vec<Diagnostic>) {
    if !arg.needs_explicit_key() {
        return;
    }
    diags.push(
        Diagnostic::error(
            code::E040,
            "非标识符实参必须显式指定键名 `expr -> key`",
            arg.span,
        )
        .with_detail(format!(
            "§9.1 规则 1：表达式 `{}` 不是简单标识符，必须写 `-> <key>`",
            arg.expr.text
        ))
        .with_cell(cell.name.clone()),
    );
}

/// E040 的 **exit 侧**扫描面：本 Cell 全部 `exit go with` 的实参，顶层与 §3.5.2 块语句里嵌套的
/// （含再嵌套）都算 ⇒ 读的就是 [`cell_exit_sites`] 那一张递归表，不另开第二份扫描。
///
/// 为什么只看顶层不够：块里的 `exit` 由 gen 递归发射（`emit_stmt` 的 `Stmt::Exit` 那一支），
/// 填的是**同一个** `Ret_<名>` 的字段表 ⇒ 键名推不出来时红在 rustc 而不是红在 DSL。P1-24 把
/// 「块里那条 `exit` 进键集」、P1-37 把「逐条收费」都裁完了，这一条是同一族里剩下的最后一半。
/// 实测两种块形（顶层那一形 / `if … { exit go with(n - 1); }` 那一形）改前读数逐字相同 ⇒
/// 扫描面本来不是原因，缺的是判据没覆盖 `exit` 实参；现在两侧都覆盖，形状差异也一起钉住。
fn check_exit_arg_keys(cell: &CellDef, diags: &mut Vec<Diagnostic>) {
    for (_, args) in cell_exit_sites(cell) {
        for arg in args {
            check_arg_key(cell, arg, diags);
        }
    }
}

/// 同一 Cell 内各条 `exit go with` 交回的键集必须相同（RSC-E055，§5.3 + §6.1，`docs/05` P1-37）。
///
/// **为什么这条判据归契约期**：`Ret_<名>` 的字段表是本 Cell **全部**出口的键并集（P1-24 起
/// 并集也认 §3.5.2 块语句里那些），而每一条 `exit` 只构造自己那几个键 ⇒ 只要一个 Cell 里存在
/// 两条键集不等的 `exit`，就必然有至少一句 `return` 交不齐字段。gen 不替用户补：把缺的字段做成
/// `Option<…>` 改的是 §6.1 的返回契约，用 `Ret::default()` 填零是 E048 那次裁定明令禁止的静默
/// 降级（D2「绝不猜」同一条红线）⇒ 剩下唯一自洽的处置是把它挡在 rustc 之前。
///
/// 改前实测（样例 `target/scratch/p124/samples/s11_diff_keys_both.rscel`，2026-10-19，
/// 二进制 `target/p137/debug/rscel.exe`）：`check OK: 1 cells, 0 errors` 退 **0**；`build` 退
/// **2**，两条 rustc `error[E0063]: missing field`（6:10 缺 `w`、8:1 缺 `v`）—— 报的是编译器、
/// 既不说这是语言错误也没点名"另一条出口在哪"。所以**逐条**发诊断、位置落在各自的 `exit` 那一行，
/// 与 rustc 那两条一一对应；合成一条就逼用户自己去数。
///
/// 三条边界（都各有反面闸门钉着）：
/// - **只比键集**：同键不同类型是 gen 的 D2 求解器那一族（E054 管入边那一侧），不归这里；
/// - **不管终止性**：一条 `exit` 终不终止本 Cell 归 §3.7 / E010（P1-24 的 (a)① 已裁），
///   与本判据不相干 —— 不终止的那条照样发射、照样要填字段表；
/// - **键名推不出来的那一条不参与比较**（`exit go with(n - 1)` 这种既不是标识符又没写 `-> 键`）：
///   它自己的键集还没定，拿它去比并集会歪报成"键集不对"。这一格今天先由 [`check_arg_key`] 那条
///   **E040** 拦在门外（`docs/05` P1-39，2026-10-19 落地；改前它契约期零诊断、`build` 退 2 红在
///   `E0560: no field named \`_0\``），而这条排除照旧留着：键集未定的那条不许顶掉它自己该收的
///   那一条 —— 反面闸门 `e055_does_not_charge_a_site_whose_key_is_not_derivable` 钉的正是
///   "发了 E040 也不许再叠一条 E055"。
fn check_uniform_exit_keys(cell: &CellDef, diags: &mut Vec<Diagnostic>) {
    use std::collections::BTreeSet;

    /// 一条 `exit` 的参与比较所需信息。
    struct Site<'a> {
        span: &'a Span,
        /// 本条交回的键集（已去掉推不出键名的实参）。
        keys: BTreeSet<String>,
        /// 本条里存在推不出键名的实参 ⇒ 整条退出比较（见函数文档第三条边界）。
        undecidable: bool,
    }

    let sites = cell_exit_sites(cell);
    if sites.len() < 2 {
        // 一条出口没有可比的第二侧；零条（只能 die）连并集都不存在。
        return;
    }
    let rows: Vec<Site<'_>> = sites
        .iter()
        .map(|(span, args)| Site {
            span,
            keys: args
                .iter()
                .map(|a| a.effective_key())
                .filter(|k| !k.is_empty())
                .collect(),
            undecidable: args.iter().any(|a| a.effective_key().is_empty()),
        })
        .collect();

    let mut union: BTreeSet<String> = BTreeSet::new();
    for row in &rows {
        if !row.undecidable {
            for k in &row.keys {
                union.insert(k.clone());
            }
        }
    }

    let fmt_keys = |set: &BTreeSet<String>| -> String {
        if set.is_empty() {
            "（空）".to_string()
        } else {
            set.iter().map(|k| format!("`{k}`")).collect::<Vec<_>>().join(", ")
        }
    };

    for row in &rows {
        if row.undecidable {
            continue;
        }
        let missing: Vec<&String> = union.difference(&row.keys).collect();
        if missing.is_empty() {
            continue;
        }
        let missing_txt = missing
            .iter()
            .map(|k| {
                let who = rows
                    .iter()
                    .find(|r| !r.undecidable && r.keys.contains(*k))
                    .map(|r| r.span.line)
                    .unwrap_or(row.span.line);
                format!("`{k}`（第 {who} 行那条 `exit` 交回它）")
            })
            .collect::<Vec<_>>()
            .join("、");
        diags.push(
            Diagnostic::error(
                ccode::E055,
                format!(
                    "同一 Cell 内各条 `exit go with` 交回的键集不一致：本条交回 {}，字段表按本 Cell \
                     全部出口的并集 {} 生成，本条缺 {missing_txt}",
                    fmt_keys(&row.keys),
                    fmt_keys(&union)
                ),
                *row.span,
            )
            .with_detail(
                "§5.3：所有可达路径收敛到恰好一个出口；§6.1：返回契约只有一个键集。\
                 生成器不会把缺的字段补成 `Option<…>`（那改的是 §6.1 的返回契约本身），\
                 也不会用 `Ret::default()` 填零（E048 那次裁定明令禁止的静默降级，D2「绝不猜」\
                 同一条红线）。改法：让每条 `exit` 交回同一组键（缺的值先在上面 `let` 出来再交）；\
                 走不到那条出口的那一支改成 `die;`。"
                    .to_string(),
            )
            .with_cell(cell.name.clone()),
        );
    }
}

/// 收集 `over ...` 中过滤算子是否含 DSL 关键字（用于 C7）。
pub fn over_op_dsl_kinds(op: &OverOp) -> Vec<&'static str> {
    let text = match op {
        OverOp::Filter(r) | OverOp::Map(r) | OverOp::FlatMap(r) | OverOp::Take(r) | OverOp::Skip(r) => &r.text,
    };
    let mut kinds = Vec::new();
    for kw in &["jump", "exit go with", "go with", "read with", "die", "receive"] {
        if text.contains(kw) {
            kinds.push(*kw);
        }
    }
    kinds
}

/// 去掉包前缀后的键名（g1.W1.A → A）。
pub fn strip_pkg(name: &str) -> String {
    match name.rfind('.') {
        Some(i) => name[i + 1..].to_string(),
        None => name.to_string(),
    }
}

/// 简化：判定 receive 键是否裸键（无包前缀）。
pub fn is_bare_key(k: &PacketKey) -> bool {
    k.pkg.is_none()
}

/// 工具：从 arg 提取"有效键名"（E040 检查已用，这里做"是否提供键"判断）。
#[allow(dead_code)]
pub fn arg_key(arg: &Arg) -> String {
    arg.effective_key()
}

/// 是否存在强制 read with（小 POD 报 E063 的入口在 ownership.rs）。
pub fn is_force_read_with(mode: Option<TransMode>) -> bool {
    matches!(mode, Some(TransMode::ForceReadWith))
}

// 注：`Severity::Error` 通过 Diagnostic::error() 隐式使用；导出以便外部模块引用。
pub use rscel_parser::diag::Severity as _DiagSeverity;
#[doc(hidden)]
pub use rscel_parser::diag::Severity as SeverityReexport;
// 公开 CellId 别名供其他模块使用
pub use crate::analysis::CellId as _CellIdReexport;