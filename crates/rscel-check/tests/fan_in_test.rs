//! 多源汇入同一 Cell（fan-in）的契约校验 + `go with` 同名糖。
//!
//! 钉住 `docs/07-语法手册.md` §1「多个 Cell 汇入同一个 Cell」的四条实测口径：
//! `receive` 是节点级一份、每条边各自补齐全部键、认领凭据是键名、整段 `go with`
//! 省略不算同名匹配。

use rscel_check::check_program;
use rscel_parser::parse_program;

fn run(src: &str) -> rscel_check::CheckOutcome {
    let out = parse_program(src, 0);
    assert!(!out.has_errors(), "解析失败: {:?}", out.diagnostics);
    check_program(&out.program)
}

fn errors(src: &str) -> Vec<u16> {
    run(src)
        .diagnostics
        .iter()
        .filter(|d| d.severity == rscel_parser::Severity::Error)
        .map(|d| d.code)
        .collect()
}

/// 一/二 两个源各传 A、B、C、D 进入同一个三：一份 receive 服务两条边。
const TWO_SOURCES: &str = r#"
cell main;
receive();
let A = 1i64;
let B = 2i64;
let C = 3i64;
let D = 4i64;
jump one go with(A, B, C, D);

cell one;
receive(A: i64, B: i64, C: i64, D: i64);
let a = A + 1;
let b = B + 1;
let c = C + 1;
let d = D + 1;
jump three go with(a -> A, b -> B, c -> C, d -> D);

cell two;
receive(A: i64, B: i64, C: i64, D: i64);
jump three go with(A -> A, B -> B, C -> C, D -> D);

cell three;
receive(A: i64, B: i64, C: i64, D: i64);
out("sum=", A + B + C + D);
exit go with();
"#;

#[test]
fn fan_in_with_one_cell_level_declaration_is_legal() {
    assert!(errors(TWO_SOURCES).is_empty(), "两条边都补齐键集时应无错");
}

#[test]
fn bare_identifiers_bind_by_key_name() {
    // `go with(A, B, C, D)` == `go with(A -> A, B -> B, C -> C, D -> D)`。
    // 若这条退化（解析成位置绑定或要求显式 `->`），本用例先红。
    let src = r#"
cell main;
receive();
let A = 1i64;
let B = 2i64;
jump three go with(A, B);

cell three;
receive(A: i64, B: i64);
exit go with();
"#;
    assert!(errors(src).is_empty(), "裸标识符按名字认领应无错");
}

#[test]
fn one_edge_missing_one_key_is_e042() {
    // 只让 `二` 少给 `D`：报错应落在**那条边**上，而不是"所有入边都没有"。
    let src = TWO_SOURCES.replace(
        "jump three go with(A -> A, B -> B, C -> C, D -> D);",
        "jump three go with(A -> A, B -> B, C -> C);",
    );
    assert_ne!(src, TWO_SOURCES, "替换必须命中");
    let diags = run(&src).diagnostics;
    let hits: Vec<_> = diags
        .iter()
        .filter(|d| d.severity == rscel_parser::Severity::Error)
        .collect();
    assert_eq!(hits.len(), 1, "只应一条边被点名，实际: {diags:#?}");
    assert_eq!(hits[0].code, 42, "应报 E042");
    assert!(
        hits[0].message.contains('D'),
        "诊断应点名缺失的键，实际: {}",
        hits[0].message
    );
}

#[test]
fn receive_annotations_may_be_omitted() {
    // 糖 ②：`receive(A, B)` 不写类型 —— D2 由入边实参反向传播（手册 §1 形态表第 4 行）。
    let src = r#"
cell main;
receive();
jump three go with(1i64 -> A, 2i64 -> B);

cell three;
receive(A, B);
out("s=", A + B);
exit go with();
"#;
    assert!(errors(src).is_empty(), "省略类型注解应被契约层接受");
}

#[test]
fn dropping_the_whole_go_with_clause_is_not_name_matching() {
    // `jump three;` 不算"按同名自动匹配"：每个键各报一次 E042。
    let src = r#"
cell main;
receive();
let A = 1i64;
let B = 2i64;
jump three;

cell three;
receive(A: i64, B: i64);
exit go with();
"#;
    let codes = errors(src);
    assert_eq!(codes.len(), 2, "两个键应各报一次，实际: {codes:?}");
    assert!(codes.iter().all(|c| *c == 42), "全是 E042，实际: {codes:?}");
}
