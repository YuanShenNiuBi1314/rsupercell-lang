//! 检查 C2：收敛（CFG 可达性，§11.2）。
//!
//! 错误码：
//! - RSC-E010：分支可达但未收敛；
//! - RSC-E014：无限无出口 loop（只存在 loop 回边、无可达 exit/die/plain 出口）。
//!
//! **简化策略**（按 §1 文档裁定 §11.2 的简化版本）：
//! - **终止性只有一份判据**，就在 [`tail_exit`]（§5.3 认的三种出口：`exit go with` / `die` /
//!   无条件 plain `jump`；§7 那张表把 `loop` / `recurse` / `and` 明写成「非出口」）。本模块
//!   的三遍（第零遍死代码、第一遍 E014、第二遍 CFG）与两个显示面（`rscel graph` 的
//!   「终结方式」列、`rscel trace` 那句「本实例无返回包」）都读它 —— 改前第二遍自己把无条件
//!   `recurse`/`and` 当合法终点、第一遍把带 `when` 的它们算进「有出口」，同一函数内两处与
//!   §5.3 两两不同判（`docs/05` P1-40）；
//! - `jump recurse/and` 视为 fallthrough（继续下一语句），不模拟 spawn；
//! - `jump loop` 视为条件回边到入口（loop kind 且带 when 时模拟条件分支）；
//! - **块语句整体判**：无块头的 `{ … }` 中任一无条件出口都终止本实例；出口之后的块内语句
//!   由第零遍报死代码（§5.3 + `docs/05` P1-19）。带块头的 `if`/`loop`/`match` 仍按
//!   fallthrough 处理，不凭透传文本猜测分支覆盖关系。
//!
//! 注意：本模块**不**导 `pub fn converge`（撞 std prelude）。导出 `check_convergence`。

use rscel_parser::diag::{code, Diagnostic};
use rscel_parser::{CellDef, JumpKind, Stmt};

/// 对单个 Cell 做收敛检查（§11.2）。
///
/// 返回诊断列表（错误）。
pub fn check_convergence(cell: &CellDef) -> Vec<Diagnostic> {
    let body = &cell.body;
    let mut diags = Vec::new();

    // 第零遍：**出口语句之后的死代码**（§5.3「所有可达路径收敛到恰好一个出口」）。
    //
    // `exit go with` / `die` / 无条件 `jump` 都会终止本实例；它们后面还挂着语句，
    // 意味着那段代码**永远不会执行**。修前 gen 照样把它生成出来，rustc 报
    // `unreachable_code`/`unreachable_statements`——用户在一个 `-D warnings` 的
    // 流水线里看到的是一条指向生成物的 Rust 错误，而不是一句「你这行写晚了」。
    diags.extend(check_dead_code_after_terminal(cell));

    // 第一遍：检测死循环（只有 jump loop，无 exit/die/plain）
    //
    // 「有没有出口」要连着块语句一起看：`{ die; }` 收尾的 Cell 明明有出口，改前这一格读成
    // 「本 Cell 没有任何出口」，于是报出 E014（无限 jump loop）而不是第零遍那条 E010 ——
    // 同一件事在顶层与块里的码集必须相等（`converge_test::block_terminal_and_toplevel_terminal_agree_on_e014`）。
    // 这里**不**换成 `is_terminal`：那条认无条件的 plain jump，而 plain jump 走 `has_plain`
    // 那一支，换过去会让 `jump a; jump loop a;` 这一格的 E014 一起消失，超出本批的口径。
    let has_exit = body
        .iter()
        .any(|s| matches!(s, Stmt::Exit { .. } | Stmt::Die { .. }) || terminates_as_block(s));
    let has_plain = body.iter().any(|s| {
        // 这一判问的是「有没有一条路径能把本实例交出去」。§7 把 `recurse` / `and` 明写成
        // **非出口**（内联 await / 并行派生之后本实例继续往下跑），带 `when` 也不改变这一点；
        // 改前这一支把它们算了进去 ⇒ `jump loop w; jump and t when …;` 整程序零诊断
        // （实测夹具 `p140_c9_two_lines.rscel`，`docs/05` P1-40 ② 的另一半）。
        matches!(s, Stmt::Jump(j) if j.kind == JumpKind::Plain && j.condition.is_some())
    });
    let has_loop = body.iter().any(|s| matches!(s, Stmt::Jump(j) if j.kind == JumpKind::Loop));

    // E014：无限无出口 loop（无 when 的 jump loop 且无其它出口）
    if has_loop {
        let loop_with_when = body.iter().any(|s| {
            matches!(s, Stmt::Jump(j) if j.kind == JumpKind::Loop && j.condition.is_some())
        });
        if !loop_with_when && !has_exit && !has_plain {
            // 找出第一个 loop 的 span
            let first_loop_span = body
                .iter()
                .find_map(|s| match s {
                    Stmt::Jump(j) if j.kind == JumpKind::Loop => Some(j.span),
                    _ => None,
                })
                .unwrap_or_default();
            diags.push(
                Diagnostic::error(
                    code::E014,
                    "无法抵达出口的无限 jump loop 路径",
                    first_loop_span,
                )
                .with_detail("§11.2：jump loop 无 when 条件且 Cell 内无 exit/die/plain 出口".to_string())
                    .with_cell(cell.name.clone()),
            );
        }
    }

    // 第二遍：CFG 模拟（活跃路径）
    let initial = vec![Frame { idx: 0, has_loop_exit: false }];
    let mut stack: Vec<Frame> = initial;
    while let Some(frame) = stack.pop() {
        if frame.idx >= body.len() {
            // 走到 body 末尾但未出口 → E010
            let span = body.last().map(stmt_span).unwrap_or_default();
            let message = match body.last().and_then(non_terminal_shape) {
                Some(shape) => format!(
                    "分支可达但未收敛（末尾语句：{shape}，非出口；走到 Cell body 末尾）"
                ),
                None => "分支可达但未收敛（走到 Cell body 末尾）".to_string(),
            };
            diags.push(
                Diagnostic::error(code::E010, message, span)
                    .with_detail(format!(
                        "§11.2：路径条件：无；位置 cell {}",
                        cell.name
                    ))
                    .with_cell(cell.name.clone()),
            );
            continue;
        }
        let stmt = &body[frame.idx];
        match stmt {
            Stmt::RawRust(_) | Stmt::Out { .. } | Stmt::ExternRustBlock { .. } | Stmt::Sync { .. } => {
                // 透传 / out / extern / sync：fallthrough
                stack.push(Frame { idx: frame.idx + 1, has_loop_exit: frame.has_loop_exit });
            }
            Stmt::Die { .. } | Stmt::Exit { .. } => {
                // 合法出口
            }
            Stmt::Jump(j) => match j.kind {
                // §5.3 认的三种出口里，jump 只有一种：无条件 plain（本实例整体交出去）。
                JumpKind::Plain if j.condition.is_none() => {}
                // 带 `when` 的 plain：真分支离开、假分支继续 ⇒ 只画假分支那一条。
                //
                // `recurse`（D3 默认内联 await）与 `and`（并行派生）**两条分支都继续**，
                // 带不带 `when` 都一样。改前这两支被合并成「无 when ⇒ 直接出口（合法终点）」，
                // 于是末尾一条 `jump and` / `jump recurse` 读成已收敛、整程序零诊断
                // （实测夹具 `p140_c4_and.rscel` / `p140_c5_recurse.rscel`），而同一份
                // converge 的第零遍用 [`is_terminal`] 判它们「不终止」——同一个函数内部
                // 两处对同一句话两两不同判（`docs/05` P1-40 ②，本批按 §5.3 一侧收口）。
                JumpKind::Plain | JumpKind::Recurse | JumpKind::And => {
                    stack.push(Frame { idx: frame.idx + 1, has_loop_exit: frame.has_loop_exit });
                }
                JumpKind::Loop => {
                    if j.condition.is_some() {
                        // when 假 → fallthrough；当 → 回边到入口（视为出口）
                        stack.push(Frame { idx: frame.idx + 1, has_loop_exit: true });
                    } else {
                        // 无 when 的 loop：回到入口；若是唯一路径，会被 E014 检测
                        // 不再压栈
                    }
                }
            },
            Stmt::RustBlock { .. } => {
                // 无块头且以无条件出口收尾（`{ die; }`）⇒ 整块就是出口，与顶层同判，
                // 所以这一条路径到此为止，不再往下压栈。
                //
                // 其余块语句按「整块走完后回到正文下一条语句」近似：块内各句的收敛不在这一遍
                // 的视野里（`Frame.idx` 只数顶层语句）。**改前这里写的是**
                // `if block.has_dsl() { push } else { push }` —— 两条臂做的是同一件事，
                // 「含 DSL 语句」这个判断从来没有效果，看起来像判据其实不是
                // （`docs/05` P1-19 条目里那条代码事实，落地时同批要清掉的就是它）。
                if !terminates_as_block(stmt) {
                    stack.push(Frame { idx: frame.idx + 1, has_loop_exit: frame.has_loop_exit });
                }
            }
        }
    }

    diags


}

struct Frame {
    idx: usize,
    #[allow(dead_code)]
    has_loop_exit: bool,
}

fn stmt_span(s: &Stmt) -> rscel_parser::Span {
    match s {
        Stmt::RawRust(r) => r.span,
        Stmt::Jump(j) => j.span,
        Stmt::Exit { span, .. } => *span,
        Stmt::Die { span } => *span,
        Stmt::Out { span, .. } => *span,
        Stmt::ExternRustBlock { span, .. } => *span,
        Stmt::Sync { span, .. } => *span,
        Stmt::RustBlock { block } => block.span,
    }
}

/// 出口语句（终止本实例）。`jump loop` / `jump and` / `jump recurse` / 带 `when`
/// 的 plain jump 都**不是**出口：前两者继续往下跑，后者条件不成立时也要继续。
///
/// 判据只有一份，就在 [`tail_exit`]；这里只是把「哪一条出口」这个信息丢掉。
/// 块语句那一格（`docs/05` P1-19，2026-10-15）见 [`terminates_as_block`]。
fn is_terminal(stmt: &Stmt) -> bool {
    tail_exit(stmt).is_some()
}

fn non_terminal_shape(stmt: &Stmt) -> Option<&'static str> {
    if is_terminal(stmt) {
        return None;
    }
    Some(match stmt {
        Stmt::Jump(j) => match j.kind {
            JumpKind::And => "jump and",
            JumpKind::Recurse => "jump recurse",
            JumpKind::Loop => "jump loop",
            JumpKind::Plain if j.condition.is_some() => "带 when 的 jump",
            JumpKind::Plain => "无条件 jump",
        },
        Stmt::RustBlock { block } => {
            if block.headless_body().is_some() {
                "无块头块"
            } else {
                "带块头的块"
            }
        }
        Stmt::RawRust(_) => "透传 Rust 语句",
        Stmt::Out { .. } => "out",
        Stmt::ExternRustBlock { .. } => "extern rust 块",
        Stmt::Sync { .. } => "jump sync",
        Stmt::Exit { .. } | Stmt::Die { .. } => "出口语句",
    })
}

/// §5.3 那条「末尾出口」判据在本 crate 里的**唯一一份**实现：返回这条语句走到收尾时
/// 真正终止本实例的那条出口语句**本身**（无块头的块逐层下钻），`None` = fallthrough。
///
/// 为什么要把「是哪一条」也返回：`rscel graph` 的「终结方式」一列与 `rscel trace` 那句
/// 「末尾不是出口语句（fallthrough），本实例无返回包」都在回答同一个问题，改前它们各自
/// 对 `body.last()` 做一次字面 `matches!`，于是 `{ exit go with(y -> v); }` 收尾的 Cell
/// 在三张表里给出三个答案 —— E010 与键集（`docs/05` P1-24/P1-37）认它已收敛并且真交出
/// 带 `v` 的包，图上却写「末尾非出口」、trace 里写「本实例无返回包」，而**同一份 trace
/// 自己刚画出的那条 Exit step 就带着 `v`**（`docs/05` P1-38 ①②）。
pub(crate) fn tail_exit(stmt: &Stmt) -> Option<&Stmt> {
    match stmt {
        Stmt::Exit { .. } | Stmt::Die { .. } => Some(stmt),
        Stmt::Jump(j) if j.kind == JumpKind::Plain && j.condition.is_none() => Some(stmt),
        Stmt::RustBlock { block } => {
            block.headless_body()?;
            block_exit(block)
        }
        _ => None,
    }
}

fn block_exit(block: &rscel_parser::RawBlock) -> Option<&Stmt> {
    let body = nested_block_body(block)?;
    body.parts.iter().find_map(|part| match part {
        rscel_parser::RawBlockPart::Stmt(Stmt::RustBlock { block }) => block_exit(block),
        rscel_parser::RawBlockPart::Stmt(stmt) => tail_exit(stmt),
        rscel_parser::RawBlockPart::Text(_) => None,
    })
}

fn nested_block_body(block: &rscel_parser::RawBlock) -> Option<&rscel_parser::RawBlock> {
    if let Some(body) = block.headless_body() {
        return Some(body);
    }
    match block.parts.first() {
        Some(rscel_parser::RawBlockPart::Text(text)) if !text.text.trim().is_empty() => None,
        _ => Some(block),
    }
}

/// 本 Cell 末尾那条出口的出处（见 [`cell_tail_exit`]）。
pub(crate) struct CellTail<'a> {
    /// 真正终止本实例的那条出口语句。
    pub stmt: &'a Stmt,
    /// 它写在 Cell 体最后那条**无块头块**的花括号体里，而不是 Cell 体的最后一条。
    pub inside_block: bool,
}

/// Cell 末尾语句中的出口（含下钻无块头的块）；`None` = 走到 body 末尾仍未收敛。
///
/// 只看末尾：中间那条出口归 [`check_dead_code_after_terminal`] 管（§5.3「恰好一个出口」）。
pub(crate) fn cell_tail_exit(cell: &CellDef) -> Option<CellTail<'_>> {
    let last = cell.body.last()?;
    let stmt = tail_exit(last)?;
    Some(CellTail {
        stmt,
        inside_block: matches!(last, Stmt::RustBlock { .. }),
    })
}

/// 无块头的块语句中任一无条件出口都终止本实例；出口后的语句由第零遍报死代码。
///
/// 只分析无块头块的直线代码。带块头的 `if`/`loop`/`match` 仍判非出口，避免把
/// 透传 Rust 的分支覆盖关系猜成终止性证明。
fn terminates_as_block(stmt: &Stmt) -> bool {
    matches!(stmt, Stmt::RustBlock { .. }) && tail_exit(stmt).is_some()
}

/// §5.3：出口语句之后不允许还有语句。
fn check_dead_code_after_terminal(cell: &CellDef) -> Vec<Diagnostic> {
    for (i, stmt) in cell.body.iter().enumerate() {
        let diag = match stmt {
            Stmt::RustBlock { block } if block.headless_body().is_some() => {
                dead_code_in_block(block, cell)
            }
            _ => None,
        };
        let diag = diag.or_else(|| {
            if is_terminal(stmt) {
                cell.body
                    .get(i + 1)
                    .map(|next| dead_code_diagnostic(cell, i + 1, stmt_span(next)))
            } else {
                None
            }
        });
        if let Some(diag) = diag {
            return vec![diag];
        }
    }
    Vec::new()
}

fn dead_code_in_block(block: &rscel_parser::RawBlock, cell: &CellDef) -> Option<Diagnostic> {
    let body = nested_block_body(block)?;
    for (i, part) in body.parts.iter().enumerate() {
        let diag = match part {
            rscel_parser::RawBlockPart::Stmt(Stmt::RustBlock { block }) => {
                dead_code_in_block(block, cell)
            }
            _ => None,
        };
        let diag = diag.or_else(|| match part {
            rscel_parser::RawBlockPart::Stmt(stmt) if nested_is_terminal(stmt) => body
                .parts
                .iter()
                .skip(i + 1)
                .find(|part| part_has_code(part))
                .map(|next| dead_code_diagnostic(cell, i + 1, part_span(next))),
            _ => None,
        });
        if diag.is_some() {
            return diag;
        }
    }
    None
}

fn nested_is_terminal(stmt: &Stmt) -> bool {
    match stmt {
        Stmt::RustBlock { block } => block_exit(block).is_some(),
        _ => is_terminal(stmt),
    }
}

fn part_has_code(part: &rscel_parser::RawBlockPart) -> bool {
    match part {
        rscel_parser::RawBlockPart::Stmt(_) => true,
        rscel_parser::RawBlockPart::Text(text) => !text.text.trim().is_empty(),
    }
}

fn part_span(part: &rscel_parser::RawBlockPart) -> rscel_parser::Span {
    match part {
        rscel_parser::RawBlockPart::Text(text) => text.span,
        rscel_parser::RawBlockPart::Stmt(stmt) => stmt_span(stmt),
    }
}

fn dead_code_diagnostic(cell: &CellDef, ordinal: usize, span: rscel_parser::Span) -> Diagnostic {
    Diagnostic::error(
        code::E010,
        format!("出口语句（第 {ordinal} 条）之后还有语句，永远不会执行"),
        span,
    )
    .with_detail(
        "§5.3：每个 Cell 的所有可达路径必须收敛到**恰好一个**出口（`exit go with` / `die` / 无条件 `jump`）。把后续逻辑移到出口之前，或用 `jump recurse`（非出口）替代 `jump`。"
            .to_string(),
    )
    .with_cell(cell.name.clone())
}
