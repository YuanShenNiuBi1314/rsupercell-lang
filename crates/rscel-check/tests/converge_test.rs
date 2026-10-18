//! C2 收敛测试（E010 分支不收敛 / E011 jump loop 跨 cell / E014 无出口无限循环）。
//!
//! 收敛定义（开发说明 §11.2）：cell body 的所有路径都必须到达 `exit` / `die`
//! 或跨 cell 转移；走到 body 末尾即报 E010。

use std::collections::BTreeSet;

use rscel_check::check_program;
use rscel_parser::Severity;

fn codes(src: &str) -> Vec<u16> {
    let out = rscel_parser::parse_program(src, 0);
    assert!(
        !out.has_errors(),
        "测试源码自身无法解析:\n{}",
        out.diagnostics
            .iter()
            .map(|d| d.render("test.rscel"))
            .collect::<Vec<_>>()
            .join("\n")
    );
    let r = check_program(&out.program);
    r.diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| d.code)
        .collect()
}

#[test]
fn two_conditional_branches_then_die_converge() {
    // 互斥双分支 + 末尾 die：两条 when 都可能落空 → 必须由 die 兜底收敛。
    let src = r#"
cell main;
receive();
jump a go with(7 -> x);

cell a;
receive(x) as (v);
jump b when v > 0 go with(v -> n);
jump b when v <= 0 go with((-v) -> n);
die;

cell b;
receive(n);
exit go with(n -> r);
"#;
    let got: BTreeSet<u16> = codes(src).into_iter().collect();
    assert!(!got.contains(&10), "合法互斥分支不应报 E010，实际 {got:?}");
}

/// 规格附录 A.5 的标准多分支互斥写法：N 条 `jump ... when` + 末尾 `die`。
#[test]
fn spec_a5_multi_branch_converges() {
    let src = r#"
entry start;

cell start;
receive(val: i64);
jump one when val == 1 go with(val -> n);
jump two when val == 2 go with(val -> n);
jump three when val == 3 go with(val -> n);
die;

cell one;
receive(n: i64);
exit go with();

cell two;
receive(n: i64);
exit go with();

cell three;
receive(n: i64);
exit go with();
"#;
    let got: BTreeSet<u16> = codes(src).into_iter().collect();
    assert!(!got.contains(&10), "A.5 多分支不应报 E010，实际 {got:?}");
}

/// if / else 形式：条件 jump 落空后走无条件的第二条（else 分支）。
#[test]
fn if_else_form_converges() {
    let src = r#"
cell main;
receive();
jump a go with(7 -> x);

cell a;
receive(x) as (v);
jump b when v > 0 go with(v -> n);
jump b go with((-v) -> n);

cell b;
receive(n);
exit go with(n -> r);
"#;
    let got: BTreeSet<u16> = codes(src).into_iter().collect();
    assert!(!got.contains(&10), "if/else 形式不应报 E010，实际 {got:?}");
}

#[test]
fn fall_through_triggers_e010() {
    // cell 没有任何 exit/die/plain jump；走到末尾 → E010
    let src = r#"
cell main;
receive();
jump a;

cell a;
receive(x);
let z = 1;
"#;
    let got: BTreeSet<u16> = codes(src).into_iter().collect();
    assert!(got.contains(&10), "期望 E010，实际 {got:?}");
}

#[test]
fn conditional_branches_without_fallback_trigger_e010() {
    // 与 `two_conditional_branches_then_die_converge` 对照：去掉末尾 die 后，
    // 两条 when 同时落空 → 走到 body 末尾 → E010。
    let src = r#"
cell main;
receive();
jump a go with(7 -> x);

cell a;
receive(x) as (v);
jump b when v > 0 go with(v -> n);
jump b when v <= 0 go with((-v) -> n);

cell b;
receive(n);
exit go with(n -> r);
"#;
    let got: BTreeSet<u16> = codes(src).into_iter().collect();
    assert!(got.contains(&10), "缺少兜底 die 应报 E010，实际 {got:?}");
}

#[test]
fn jump_loop_to_other_cell_triggers_e011() {
    let src = r#"
cell main;
receive();
jump a;

cell a;
receive(x);
jump loop b when x > 0 go with(x -> x);

cell b;
receive(x);
die;
"#;
    let got: BTreeSet<u16> = codes(src).into_iter().collect();
    assert!(got.contains(&11), "期望 E011，实际 {got:?}");
}

#[test]
fn infinite_loop_triggers_e014() {
    // 无 when 的 jump loop + 无 exit/die/plain → E014
    let src = r#"
cell main;
receive();
jump a;

cell a;
receive();
jump loop a;
"#;
    let got: BTreeSet<u16> = codes(src).into_iter().collect();
    assert!(got.contains(&14), "期望 E014，实际 {got:?}");
}

// ---------------------------------------------------------------------------
// `docs/05` P1-19 的最小那一格（2026-10-15 登记，顺位 5490 段）：
// **无块头**的块语句 `{ … }`，若花括号体的最后一条顶层语句是无条件出口，整块就终止本实例。
// 改前 converge.rs 对 [`rscel_parser::Stmt::RustBlock`] 只有 fallthrough 一条臂（那句
// `if block.has_dsl()` 的两臂做的是同一件事），于是同一件事在块里与块外**两条方向都判错**：
//   · `{ die; }` 收尾 → 假 E010「走到 Cell body 末尾」（合法程序被盖上的假错误）；
//   · `{ die; } out(7i64);` → `check OK`、`build` 退 0，只剩 rustc 一条 `unreachable_code`
//     （顶层同形是 E010 退 1，而 P1-5 要求生成物零告警 ⇒ 这一格今天进不了任何端到端回归）。
// 带块头的块（`if c { die; }` / `loop { die; }` / 各臂都发散的 `match`）算不算出口**要拍板**
// （条目里写明只登记口径），所以反面闸门同样必须钉住。
// ---------------------------------------------------------------------------

/// E010 的逐字诊断文本（`render` 自带 `；位置: cell <名> @ 行:列`）。
///
/// 位置要一起断：这一格改的就是「判定落在哪一条语句上」，只断码值的话，
/// 把位置指到 Cell 头那种错照样绿。
fn e010_text(src: &str) -> Vec<String> {
    let out = rscel_parser::parse_program(src, 0);
    assert!(
        !out.has_errors(),
        "测试源码自身无法解析:\n{}",
        out.diagnostics
            .iter()
            .map(|d| d.render("test.rscel"))
            .collect::<Vec<_>>()
            .join("\n")
    );
    check_program(&out.program)
        .diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Error && d.code == 10)
        .map(|d| d.render("test.rscel"))
        .collect()
}

/// 假错误那一面：`{ die; }` 收尾 ⇒ 整块是出口，不能再报「走到 Cell body 末尾」。
/// 改前实测（`target/scratch/batch-p119/die_end.rscel`）：
/// `RSC-E010: 分支可达但未收敛（走到 Cell body 末尾）… 位置: cell main @ 6:1`、退 **1**。
#[test]
fn headless_block_ending_in_die_converges() {
    let src = r#"
entry main;

cell main;
receive();
out(1i64);
{ die; }
"#;
    let got: BTreeSet<u16> = codes(src).into_iter().collect();
    assert!(
        !got.contains(&10),
        "{{ die; }} 收尾是合法出口，不该报 E010，实际 {got:?}"
    );
}

/// 同一格的转移式那一面：`{ jump a; }` 收尾（无条件 plain jump 在 §6.1 里终结本实例）。
#[test]
fn headless_block_ending_in_unconditional_plain_jump_converges() {
    let src = r#"
entry main;

cell main;
receive();
out(1i64);
{ jump a; }

cell a;
receive();
exit go with();
"#;
    let got: BTreeSet<u16> = codes(src).into_iter().collect();
    assert!(
        !got.contains(&10),
        "{{ jump a; }} 收尾是合法出口，不该报 E010，实际 {got:?}"
    );
}

/// 逐层那一格：`{ { die; } }`（外层的花括号体最后一条顶层语句又是一个无块头块）。
#[test]
fn nested_headless_block_ending_in_die_converges() {
    let src = r#"
entry main;

cell main;
receive();
{ { die; } }
"#;
    let got: BTreeSet<u16> = codes(src).into_iter().collect();
    assert!(
        !got.contains(&10),
        "{{ {{ die; }} }} 收尾应逐层判成出口，实际 {got:?}"
    );
}

/// 漏报那一面：`{ die; }` 之后还写语句 ⇒ 与顶层同形，必须 E010，且位置钉在**那条后续语句
/// 自己**上（@ 6:1 = `out(7i64);` 那一行），不是 Cell 头、也不是块语句那一行。
/// 改前实测（`target/scratch/batch-p119/die_then.rscel`）：`check OK: 1 cells, 0 errors` 退 **0**，
/// `build` 也退 **0**，只把 rustc 的 `unreachable_code` 经 E900 反映射成一条警告。
#[test]
fn dead_code_after_headless_block_terminal_is_e010() {
    // 行号与 `docs/05` P1-19 条目里那条复现命令逐字同形（`entry main;` 就在第 1 行），
    // 这样断言里的 `@ 6:1` 与账目里的读数能直接对上。
    let src = r#"entry main;

cell main;
receive();
{ die; }
out(7i64);
exit go with();
"#;
    let got: BTreeSet<u16> = codes(src).into_iter().collect();
    assert!(
        got.contains(&10),
        "{{ die; }} 之后还写语句应报 E010，实际 {got:?}"
    );
    let lines = e010_text(src);
    assert_eq!(lines.len(), 1, "只报第一处死代码，实际 {} 条:\n{lines:#?}", lines.len());
    assert!(
        lines[0].contains("出口语句（第 1 条）之后还有语句，永远不会执行"),
        "措辞要与顶层那一格同一条（第零遍只有一处），实际: {}",
        lines[0]
    );
    assert!(
        lines[0].ends_with("位置: cell main @ 6:1"),
        "位置必须落在块后那条 `out` 自己身上（第 6 行第 1 列），实际: {}",
        lines[0]
    );
}

/// 反面闸门（不许误报）：`if c { die; }` **不**终止 —— 那一支不命中就往下走，
/// 之后写 `out` 与 `exit` 都是合法的。这一格改前就是 `check OK`，改后必须仍然干净。
#[test]
fn conditional_block_with_die_does_not_terminate() {
    let src = r#"
entry main;

cell main;
receive(x: i64);
let c = x > 0i64;
if c { die; }
out(1i64);
exit go with();
"#;
    let got: BTreeSet<u16> = codes(src).into_iter().collect();
    assert!(
        !got.contains(&10),
        "带块头的 if {{ die; }} 不是无条件出口，块后写语句合法，实际 {got:?}"
    );
}

/// 反面闸门第二格（口径边界，钉住本批**没有**收紧到的那一格）：无块头块语句里
/// **中间**有 `die` 而最后一条不是出口 —— 那一块按语义当然发散，但「部分发散的块算不算
/// 出口」是要拍板的那一格（P1-19 条目 line 2490），本批不动它。
/// 2026-10-15 实测：这一格报的是「分支可达但未收敛（走到 Cell body 末尾）」，退 **1**，
/// 与顶层 `die; out(1i64);` 报的「出口语句之后还有语句」**不是同一条**诊断。
#[test]
fn headless_block_with_terminal_before_the_last_statement_is_a_recorded_boundary() {
    let src = r#"
entry main;

cell main;
receive();
{ die; out(1i64); }
"#;
    let got: BTreeSet<u16> = codes(src).into_iter().collect();
    assert!(got.contains(&10), "块里有出口但最后一条不是 ⇒ 仍报 E010，实际 {got:?}");
    let lines = e010_text(src);
    assert_eq!(lines.len(), 1, "这一格只报一条，实际 {} 条:\n{lines:#?}", lines.len());
    assert!(
        lines[0].contains("分支可达但未收敛"),
        "口径边界那一格走的是第二遍（未收敛），不是第零遍（死代码），实际: {lines:#?}"
    );
}

/// 与 E014 的同形同判：同一件事写在顶层与写在块里，**码集必须逐字相等**。
/// 改前两臂分别是 `{10}`（顶层）与 `{14}`（块里）—— 块里那一格把「有出口」读成了
/// 「本 Cell 没有任何出口」，于是报出一条完全不相干的无限循环诊断。
#[test]
fn block_terminal_and_toplevel_terminal_agree_on_e014() {
    let tmpl = r#"
entry main;

cell main;
receive();
__TERM__;
jump loop main;
"#;
    let top = tmpl.replace("__TERM__", "die;");
    let blk = tmpl.replace("__TERM__", "{ die; }");
    let top_codes: BTreeSet<u16> = codes(&top).into_iter().collect();
    let blk_codes: BTreeSet<u16> = codes(&blk).into_iter().collect();
    assert!(
        top_codes.contains(&10) && !top_codes.contains(&14),
        "顶层那一臂（本批不动它）应当只有 E010，实际 {top_codes:?}"
    );
    assert_eq!(
        blk_codes, top_codes,
        "块里那一臂必须与顶层同判，实际块里 {blk_codes:?} vs 顶层 {top_codes:?}"
    );
}