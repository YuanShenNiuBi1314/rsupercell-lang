//! 检查 C6：入口可达性（§11.6）。
//!
//! 错误码：
//! - RSC-E020：无入口（既无 `entry` 也无 `cell main`）。
//! - RSC-W001：不可达 Cell 告警（不阻断）。

use std::collections::{BTreeSet, HashMap, HashSet};

use rscel_parser::diag::{code, Diagnostic};
use rscel_parser::{CellDef, JumpKind, Program};

/// 检查 C6：可达性 + E020 无入口。
///
/// 返回诊断列表（错误 + 警告）。
pub fn check_reachability(program: &Program) -> (Vec<Diagnostic>, BTreeSet<String>) {
    let mut diags = Vec::new();
    let cell_names: Vec<&str> = program.cells().map(|c| c.name.as_str()).collect();
    let cell_set: HashSet<&str> = cell_names.iter().copied().collect();

    // P0-13：一趟同时建「名字 -> 定义」与「有入边的名字」两个索引。
    // 为什么：这两件事旧写法都在**每个 cell** 上做一次全表扫（`has_inbound` 内层
    // `program.cells().any(..)`，取 span 用 `program.cell(..)`，而 `Program::cell` 本身
    // 就是线性查找）⇒ 这一趟是 O(N²)。实测 2001→8001 个 cell 时 C6 从 0.182 s 涨到
    // 3.099 s（4.06× 输入 → 17.1× 时间，指数 2.0），而它占整趟 check 的 91–98%
    // （其余各 C 项同尺子下都是线性，见 `docs/06` 实验十一表 2）。
    // 只在键不存在时写入：重名 cell（E036）时保留**第一处**定义，
    // 与旧的 `cells().find(..)` 逐字同语义。
    let mut defs: HashMap<&str, &CellDef> = HashMap::with_capacity(cell_names.len());
    let mut has_inbound: HashSet<&str> = HashSet::new();
    for cell in program.cells() {
        if !defs.contains_key(cell.name.as_str()) {
            defs.insert(cell.name.as_str(), cell);
        }
        // P1-15：入边统计走 `cell_jump_stmts`，它连 §3.5.2 块语句里嵌套的 `jump` 一起收。
        // 只被块里那条 jump 指着的 Cell 以前会收到 W001 假告警（判据是"未被任何 jump 目标
        // 引用"，而引用就在同一个 Cell 的块里）。
        for j in crate::contracts::cell_jump_stmts(cell) {
            for t in &j.targets {
                has_inbound.insert(t.as_str());
            }
        }
    }

    // 入口确定
    let entry = program
        .entry
        .clone()
        .or_else(|| {
            if cell_set.contains("main") {
                Some("main".to_string())
            } else {
                None
            }
        });
    let entry = match entry {
        Some(e) => e,
        None => {
            diags.push(
                Diagnostic::error(
                    code::E020,
                    "缺少程序入口（无 `entry` 声明且无 `cell main`）",
                    rscel_parser::Span::default(),
                )
                .with_detail("§2.1 规则 3：必须有入口 Cell".to_string()),
            );
            return (diags, BTreeSet::new());
        }
    };
    if !cell_set.contains(entry.as_str()) {
        diags.push(
            Diagnostic::error(
                code::E020,
                format!("入口 Cell `{entry}` 不存在"),
                rscel_parser::Span::default(),
            )
            .with_detail("§2.1 规则 3".to_string()),
        );
        return (diags, BTreeSet::new());
    }

    // 闭包：从入口沿 jump 目标（含 plain/recurse/and/loop 目标）扩散。
    let mut reachable: BTreeSet<String> = BTreeSet::new();
    let mut stack: Vec<String> = vec![entry.clone()];
    while let Some(cur) = stack.pop() {
        if reachable.contains(&cur) {
            continue;
        }
        reachable.insert(cur.clone());
        // 找 cell
        let cell = match defs.get(cur.as_str()) {
            Some(c) => *c,
            None => continue,
        };
        // P1-15：可达闭包同样要看见块语句里的 `jump`（与上面 `has_inbound` 同一个 walker）。
        for j in crate::contracts::cell_jump_stmts(cell) {
            match j.kind {
                JumpKind::Plain | JumpKind::Recurse | JumpKind::And => {
                    for t in &j.targets {
                        if !reachable.contains(t) {
                            stack.push(t.clone());
                        }
                    }
                }
                JumpKind::Loop => {
                    // loop 目标通常 == current（已在 E011 中校验），不扩散
                }
            }
        }
    }

    // W001：不可达 Cell（无任何入边）
    for cell_name in &cell_names {
        if reachable.contains(*cell_name) {
            continue;
        }
        // 是否有任何其它 cell jump 到这里？（含自环，与旧的全表 `any` 同判据）
        if has_inbound.contains(*cell_name) {
            continue;
        }
        // 入口 Cell 总是被 entry 引用，不会到这里
        let span = defs.get(*cell_name).map(|c| c.span).unwrap_or_default();
        diags.push(
            Diagnostic::warning(
                code::W001,
                format!("Cell `{cell_name}` 不可达"),
                span,
            )
            .with_detail("§11.6 / §2.2：未被任何 jump 目标引用".to_string()),
        );
    }

    let _ = cell_set;
    (diags, reachable)
}