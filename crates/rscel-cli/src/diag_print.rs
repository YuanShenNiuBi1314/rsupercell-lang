//! 诊断格式化（§15.1）：`RSC-<E|W><NNN>: <消息>；<细节>；位置: cell <name> @ <行>:<列>`。
//!
//! 与 rscel-parser 的 `Diagnostic::render` 略有差异：本模块接受外部 cell 名（避免
//! 依赖诊断里的 cell 字段，CLI 拿到 check_outcome 的 diagnostics 时 cell 字段已填）。
//!
//! ## 这里是 check 层诊断的**唯一**渲染口径（docs/05 P2-⑤）
//!
//! 改前同一份 `rscel_check` 的诊断有三套文本：`check`/`build` 走 [`format_diag`]、
//! `graph`/`trace` 走 parser 的 `Diagnostic::render`、而 `rscel graph` stdout 的
//! 「风险点」那一行是 `api::report` 里手抄的 `format!("RSC-W{:03}: …")`。
//! 三份文本彼此不同的地方不是排版偏好，而是**信息丢失**：那一行手抄的既没有
//! `detail`（「目标可接收的键：[…]」这半句用户就看不到）也没有行列。
//! 现在 `check`/`build`/`graph`/`trace` 四个子命令对同一条 check 诊断逐字同形，
//! 码串的位数也与 parser 的 `render` 统一（都补零到三位，docs/05 P1-11 的 2026-10-13
//! 裁定取 (a)：`docs/02` §15.2 与 README 的码表按三位登记，用户从终端复制出来的码
//! 必须能在码表里搜到 —— 改前 check 族打 `RSC-E37`，表里只有 `RSC-E037`，检索是断的）。
//!
//! parser 自己发射的**词法/语法**诊断仍走 `Diagnostic::render`（四个子命令的 parse
//! 分支本来就用它，不在本条范围内）。

use rscel_parser::Diagnostic;

/// 一批 check 层诊断 → 用户可见文本行，逐条 [`format_diag`]。
///
/// cell 名取诊断自带的 `d.cell`（顶层诊断为 `None` → 位置段退化成 `<文件> @ 行:列`），
/// 所以调用方只要把 DSL 路径的展示文本给进来就行，不必自己认哪条在哪个 Cell。
pub fn format_diags(dsl_display: &str, diagnostics: &[Diagnostic]) -> Vec<String> {
    diagnostics
        .iter()
        .map(|d| format_diag(dsl_display, d.cell.as_deref().unwrap_or(""), d))
        .collect()
}

/// 一条 check 层诊断 → 用户可见文本（口径见模块头）。
///
/// 码值补零到三位（`{:03}`）与 parser 的 `Diagnostic::render` 同形：两族诊断在同一个
/// 终端里出现，位数不同就等于同一个码有两个字符串，而用户复制的那一串查不到文档。
pub fn format_diag(file_name: &str, cell_name: &str, d: &Diagnostic) -> String {
    let kind = match d.severity {
        rscel_parser::Severity::Error => "E",
        rscel_parser::Severity::Warning => "W",
    };
    let detail = d
        .detail
        .as_ref()
        .map(|s| format!("；{s}"))
        .unwrap_or_default();
    format!(
        "RSC-{kind}{code:03}: {msg}{detail}；位置: {file} @ {line}:{col}",
        kind = kind,
        code = d.code,
        msg = d.message,
        detail = detail,
        file = if cell_name.is_empty() { file_name.to_string() } else { format!("cell {cell_name}") },
        line = d.span.line,
        col = d.span.col,
    )
}

/// 仅供单元测试暴露：可注入 mock Diagnostic
pub fn format_diag_for_test(d: &Diagnostic) -> String {
    format_diag("test.rscel", d.cell.as_deref().unwrap_or(""), d)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rscel_parser::{Severity, Span};

    fn diag(code: u16, severity: Severity, cell: Option<&str>) -> Diagnostic {
        Diagnostic {
            code,
            severity,
            message: "示例消息".to_string(),
            detail: Some("示例细节".to_string()),
            span: Span::new(0, 7, 20, 3),
            cell: cell.map(str::to_string),
        }
    }

    /// 码串一律三位（`docs/05` P1-11 裁定取 (a)）：不足补零，已经三位及以上的
    /// 原样保留 —— `RSC-E900` 是反映射码，它本来就不是"补零"的对象。
    #[test]
    fn code_is_padded_to_exactly_three_digits() {
        let cases: [(u16, Severity, &str); 6] = [
            (4, Severity::Warning, "RSC-W004: "),
            (10, Severity::Error, "RSC-E010: "),
            (48, Severity::Error, "RSC-E048: "),
            (60, Severity::Error, "RSC-E060: "),
            (900, Severity::Error, "RSC-E900: "),
            (901, Severity::Error, "RSC-E901: "),
        ];
        for (code, severity, want) in cases {
            let line = format_diag_for_test(&diag(code, severity, Some("main")));
            assert!(line.starts_with(want), "码 {code} 应渲染成 `{want}…`，实际: {line}");
        }
    }

    /// **根不变式**：check 族（这里）与 parse 族（parser 的 `Diagnostic::render`）
    /// 对同一条诊断必须产出**逐字相同**的一行。P1-11 的缺陷不是"位数不好看"，而是
    /// 同一个码在一条终端输出里有两种字符串 —— 用户从终端复制 `RSC-E37` 去搜
    /// `docs/02` §15.2（表里写 `RSC-E037`）会一无所获。改前这一条对每个
    /// C1/C2/C4 诊断都红（cell 名有无会走位置段的两支，所以两支各钉一次）。
    #[test]
    fn check_layer_rendering_equals_the_parser_renderer() {
        for (code, severity) in [
            (4u16, Severity::Warning),
            (10, Severity::Error),
            (37, Severity::Error),
            (900, Severity::Error),
        ] {
            for cell in [Some("w"), None] {
                let d = diag(code, severity, cell);
                let here = format_diag("t.rscel", d.cell.as_deref().unwrap_or(""), &d);
                assert_eq!(here, d.render("t.rscel"), "两族渲染器对同一条诊断长得不一样");
            }
        }
    }
}
