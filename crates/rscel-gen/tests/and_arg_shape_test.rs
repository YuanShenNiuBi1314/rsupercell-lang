//! `jump and` 的实参形状判定（[`rscel_gen::codegen::per_instance_args`]）。
//!
//! 这张表决定「哪些实参在生成物里被逐实例 `clone()`」，`rscel-cli` 的 rustc 反映射靠它
//! 把 `E0599: no method named 'clone' found …` 说成 DSL 作者看得懂的话（`docs/05` P1-3）。
//! 判定必须与 `codegen.rs` 实际发的形状**逐条对齐**：多报会让用户在类型不符时听到一句
//! 「你要 Clone」的误导，漏报等于这条解释从没生效。

use rscel_gen::codegen::{per_instance_args, PerInstanceArg};
use rscel_parser::parse_program;

/// 解析并返回判定表（先断言解析本身没失败，免得「空表」是解析崩了的假象）。
fn sites(src: &str) -> Vec<PerInstanceArg> {
    let parsed = parse_program(src, 0);
    assert!(!parsed.has_errors(), "解析失败: {:?}", parsed.diagnostics);
    per_instance_args(&parsed.program)
}

/// `needle` 那一行的行号（1 起始）——断言里不写死数字，样例增删行不会假红。
fn line_of(src: &str, needle: &str) -> u32 {
    src.lines()
        .position(|l| l.trim() == needle)
        .unwrap_or_else(|| panic!("DSL 源里找不到 {needle:?}")) as u32
        + 1
}

/// 单目标 + `over` + 键被接收 ⇒ 这个键每实例各一份。
#[test]
fn a_received_arg_of_a_single_target_over_derive_is_cloned_per_instance() {
    let src = "\
cell main;
receive();
let items: Vec<i64> = vec![1i64, 2i64];
let cfg = String::from(\"x\");
jump and w go with(cfg -> payload) over items group g1;
jump sync g1;
exit go with();

cell w;
receive(x: i64, payload: String);
exit go with();
";
    let jump = "jump and w go with(cfg -> payload) over items group g1;";
    let got = sites(src);
    assert_eq!(got.len(), 1, "只该有一条: {got:?}");
    assert_eq!(got[0].cell, "main");
    assert_eq!(got[0].line, line_of(src, jump), "位置要指到这条 jump 自己");
    assert_eq!(got[0].col, 1);
    assert_eq!(got[0].keys, vec!["payload".to_string()]);
}

/// 多目标 + `over`：每个目标各 1 个实例（`from_tuple = true`），实参按元组字段 move
/// 一次、**不**逐元素复制 ⇒ 不该出现在表里（否则元数类失败会被说成 Clone 要求）。
///
/// 2026-10-15：这一格从 CLI 已经走不到了 —— `rscel-check` 的 **RSC-E051** 把「多目标 + `over`」
/// 整条拦在契约期（`docs/05` P3 关闭，裁定取"拒绝"，因为那一格的 `over` 集合根本没进 spawn、
/// 第二个槽位交的是默认值）。本条**继续留着**：`per_instance_args` 是 `rscel-gen` 的公开 API，
/// 它自己对输入形状的判定不该依赖上游有没有拦，而这张表一旦把这种形状说成「要 Clone」，
/// 用户拿到的就是一句假话。
#[test]
fn multi_target_derive_gives_each_target_one_instance_and_never_clones() {
    let src = "\
cell main;
receive();
let items: Vec<i64> = vec![1i64, 2i64];
let cfg = String::from(\"x\");
jump and b, c go with(cfg -> a, cfg -> d) over items group g1;
jump sync g1;
exit go with();

cell b;
receive(a: String);
exit go with();

cell c;
receive(d: String);
exit go with();
";
    assert!(sites(src).is_empty(), "多目标走的是元组路径: {:?}", sites(src));
}

/// 没有 `over` 的 `jump and`：同样一次派生一份，不 clone。
#[test]
fn and_without_over_does_not_clone_args() {
    let src = "\
cell main;
receive();
let cfg = String::from(\"x\");
jump and w go with(cfg -> payload) group g1;
jump sync g1;
exit go with();

cell w;
receive(payload: String);
exit go with();
";
    assert!(sites(src).is_empty(), "无 over 不该逐实例复制: {:?}", sites(src));
}

/// `read with` 共享的是 `Arc`，`Arc::clone` 只加引用计数、与元素类型是否 Clone 无关
/// （§8.1）⇒ 这些键**不**在「要求 Clone」的名单里。
#[test]
fn read_with_keys_are_shared_by_arc_not_cloned() {
    let src = "\
cell main;
receive();
let items: Vec<i64> = vec![1i64, 2i64];
let cfg = String::from(\"x\");
jump and w read with(cfg) over items group g1;
jump sync g1;
exit go with();

cell w;
receive(cfg: Arc<String>);
exit go with();
";
    assert!(sites(src).is_empty(), "read with 走 Arc 共享: {:?}", sites(src));
}

/// 没人接收的键（契约期 RSC-W004 的领地）不会被装进调用，因此也不要求 Clone。
#[test]
fn unconsumed_key_is_not_a_clone_site() {
    let src = "\
cell main;
receive();
let items: Vec<i64> = vec![1i64, 2i64];
let cfg = String::from(\"x\");
jump and w go with(cfg -> nobody) over items group g1;
jump sync g1;
exit go with();

cell w;
receive(x: i64);
exit go with();
";
    assert!(sites(src).is_empty(), "无人接收的键不进 parts: {:?}", sites(src));
}

/// 同一个 Cell 里两条 jump：各自按自己的位置登记，互不合并。
#[test]
fn every_matching_jump_gets_its_own_site() {
    let src = "\
cell main;
receive();
let items: Vec<i64> = vec![1i64, 2i64];
let a = String::from(\"x\");
let b = String::from(\"y\");
jump and w go with(a -> payload) over items group g1;
jump sync g1;
jump and w go with(b -> payload) over items group g2;
jump sync g2;
exit go with();

cell w;
receive(x: i64, payload: String);
exit go with();
";
    let first = "jump and w go with(a -> payload) over items group g1;";
    let second = "jump and w go with(b -> payload) over items group g2;";
    let got = sites(src);
    assert_eq!(got.len(), 2, "两条 jump 各一条: {got:?}");
    assert_eq!(got[0].line, line_of(src, first));
    assert_eq!(got[1].line, line_of(src, second));
    assert_eq!(got[0].keys, vec!["payload".to_string()]);
    assert_eq!(got[1].keys, vec!["payload".to_string()]);
}
