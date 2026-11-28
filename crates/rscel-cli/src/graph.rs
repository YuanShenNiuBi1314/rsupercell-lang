//! `rscel graph <file> [--mermaid]` —— §16.4 的调用链路报告。
//!
//! **直接复用 `rscel_check::topology`，不再走一遍 gen**：§16.4 要的是前端语义层
//! 的图（Cell / jump 形态 / 键名 / group / 并发上限 / 风险点），而 codegen 的产物
//! 是 Rust 文本 —— 从生成物反推图既慢又会丢信息（比如 `when` 条件在生成物里
//! 已经变成 `if` 表达式）。报告里唯一比 topology 多出来的东西（警告级风险点）
//! 在 [`api::report`] 里包了一层，没有改动 topology。
//!
//! 退出码（§4.2「1 前端错误（check/build/trace 均适用）」）：
//! parse 失败 → 只报诊断，退 1；有 error 级诊断 → **诊断进 stderr、报告仍进 stdout**，
//! 退 1。为什么报告照打：链路报告正是用来排查这类错误的，藏着不给人看等于
//! 让读者对着一个退出码猜图。
//!
//! ## 两族诊断走两套既有文本，各自与 `check` 的同族逐字相同
//!
//! 这里刻意**不**统一成一套，因为项目里本来就有两份渲染器，而统一它是另一件事：
//!
//! - **parse 族**（词法 / 语法，由 `rscel-parser` 发射）→ parser 自己的
//!   `Diagnostic::render`。`run_check` 与 `run_build_with_policy` 的 parse 分支用的
//!   就是同一个方法，四个子命令本来就一致，本模块不改动它。
//! - **check 族**（契约 / 所有权 / 可达性，由 `rscel-check` 发射）→
//!   [`crate::diag_print::format_diags`]，也就是 `check_report` 那一份（docs/05 P2-④ 先
//!   收拢 check/build，P2-⑤ 把 graph / trace 也接上）。
//!
//! **改前的形状**（实测，`docs/05` P2-⑤）：一个 `print_diagnostics` 同时服务两族，
//! 两族都走 parser 的 `render`，于是同一条 W004 在 `rscel check` 里是 `RSC-W4: …`、
//! 在 `rscel graph` / `rscel trace` 里是 `RSC-W004: …`（同一个码两种位数）。
//! 一个函数服务两族正是它没法「与 check 同形」的结构原因，所以拆成
//! [`print_parse_diagnostics`] / [`print_check_diagnostics`]，各自的口径各自可核对。
//!
//! ## 诊断文本按「哪一层发射」分两族，各自与 `rscel check` 的同族逐字同形
//!
//! - **parse 族**（词法/语法）→ parser 自己的 `Diagnostic::render`。`run_check` 与
//!   `run_build_with_policy` 的 parse 分支用的就是同一个方法，四个子命令本来就一致。
//! - **check 族**（契约 / 所有权 / 可达性）→ [`crate::diag_print::format_diags`]，
//!   即 `check_report` 那一份（docs/05 P2-④ 先收拢 check/build，P2-⑤ 把这里也接上）。
//!
//! 改前这里只有**一个** `print_diagnostics`，两族混着走 parser 的 `render`：同一条 W004
//! 在 `rscel check` 里是 `RSC-W4: …`，在 `rscel graph` / `rscel trace` 里却是
//! `RSC-W004: …`（改前逐字读数记在 docs/05 P2-⑤）。一个函数服务两族正是它没法
//! 「与 check 同形」的结构原因，所以拆成 [`print_parse_diagnostics`] /
//! [`print_check_diagnostics`]，各自的口径各自可核对。

use crate::api;
use rscel_parser::{parse_program, Diagnostic, Severity};
use std::io::Write;
use std::path::Path;

/// 跑 `rscel graph`。返回退出码。
pub fn run_graph(file: &Path, mermaid: bool) -> i32 {
    let src = match std::fs::read_to_string(file) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("RSC: cannot read {}: {e}", file.display());
            return 3;
        }
    };
    let parsed = parse_program(&src, 0);
    if parsed.has_errors() {
        // 残缺 AST 画出来的链报告会误导，所以这里只交语法诊断。
        print_parse_diagnostics(file, &parsed.diagnostics);
        eprintln!("graph: parse 失败，未输出链路报告");
        return 1;
    }
    // 诊断走 `crate::check_all`（= C1–C8 + gen 侧 D2 的 `RSC-E054`），与 `check`/`build` 同一批；
    // **报告**仍只由 check 的拓扑模型出（`api::report` 的风险点一节只取 warning 级），
    // 所以下面那句「never the code generator」对报告本身仍然成立。
    let outcome = crate::check_all(&parsed.program);
    let errors = print_check_diagnostics(file, &outcome.diagnostics);
    // 报告写 stdout（§4.2：stdout 只放命令结果）。诊断把同一份 `outcome.diagnostics`
    // 交给 report，于是 stdout 的「风险点」行与 stderr 的诊断行是同一批字符串的两次渲染。
    let report = api::report(&parsed.program, &file.display().to_string(), &outcome.diagnostics, mermaid);
    let out = std::io::stdout();
    let mut lock = out.lock();
    // 写失败（管道被关闭，比如 `| head`）不该让命令变成「静默成功」：
    // 报错并退 3（IO 错误）。
    if let Err(e) = write!(lock, "{report}") {
        eprintln!("RSC: 写 stdout 失败: {e}");
        return 3;
    }
    let _ = lock.flush();
    if errors > 0 {
        eprintln!("graph: {} 个前端错误（报告已输出，退出码按 §4.1 取 1）", errors);
        return 1;
    }
    0
}

/// parse 族（词法/语法）诊断 → 文本行：parser 自己的 `Diagnostic::render`。
pub fn parse_diag_lines(file: &Path, diags: &[Diagnostic]) -> Vec<String> {
    let name = file.display().to_string();
    diags.iter().map(|d| d.render(&name)).collect()
}

/// check 族诊断 → 文本行：**与 `rscel check` / `rscel build` 逐字同形**（同一份
/// [`crate::diag_print::format_diags`]）。
pub fn check_diag_lines(file: &Path, diags: &[Diagnostic]) -> Vec<String> {
    crate::diag_print::format_diags(&file.display().to_string(), diags)
}

/// error 级条数（供调用方决定退出码；警告族永远不计进来）。
fn count_errors(diags: &[Diagnostic]) -> usize {
    diags.iter().filter(|d| d.severity == Severity::Error).count()
}

/// 把 parse 族诊断打到 stderr，返回 error 级条数（口径见 [`parse_diag_lines`]）。
pub fn print_parse_diagnostics(file: &Path, diags: &[Diagnostic]) -> usize {
    let errors = count_errors(diags);
    for line in parse_diag_lines(file, diags) {
        eprintln!("{line}");
    }
    errors
}

/// 把 check 族诊断打到 stderr，返回 error 级条数（口径见 [`check_diag_lines`]）。
pub fn print_check_diagnostics(file: &Path, diags: &[Diagnostic]) -> usize {
    let errors = count_errors(diags);
    for line in check_diag_lines(file, diags) {
        eprintln!("{line}");
    }
    errors
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mixed() -> Vec<Diagnostic> {
        let span = rscel_parser::Span::new(0, 3, 1, 4);
        vec![
            Diagnostic::error(42, "错一条", span),
            Diagnostic::warning(7, "警一条", span),
            Diagnostic::error(43, "再错一条", span),
        ]
    }

    #[test]
    fn print_diagnostics_counts_only_errors() {
        // 两族都只按 error 级计数：警告不许影响退出码。
        assert_eq!(print_parse_diagnostics(Path::new("t.rscel"), &mixed()), 2);
        assert_eq!(print_check_diagnostics(Path::new("t.rscel"), &mixed()), 2);
    }

    #[test]
    fn check_layer_lines_come_from_the_one_shared_renderer() {
        // P2-⑤ 的不变式：graph/trace 的 check 族行 = 全项目唯一那份 `format_diags` 的输出。
        // 刻意不写死码的位数 —— 补零口径是 P1-11，还等用户拍板。
        let diags = mixed();
        assert_eq!(check_diag_lines(Path::new("t.rscel"), &diags), crate::diag_print::format_diags("t.rscel", &diags));
        // 位置段必须带行列（改前 graph 的 stdout 风险点那一行只有 `位置: main`）。
        // 行列从 span 自己的字段取，免得和 `Span::new` 的形参顺序较劲。
        let span = rscel_parser::Span::new(0, 3, 7, 20);
        let one = Diagnostic::warning(4, "多余实参", span).with_cell("main");
        let line = &check_diag_lines(Path::new("t.rscel"), std::slice::from_ref(&one))[0];
        assert!(line.ends_with(&format!("位置: cell main @ {}:{}", span.line, span.col)), "{line}");
        assert!(line.contains("@ "), "位置段丢了行列: {line}");
    }
}
