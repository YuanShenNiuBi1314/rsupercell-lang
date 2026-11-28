//! C6 可达性测试（E020 / W001）。

use rscel_check::check_program;
use rscel_parser::Severity;

fn codes(src: &str) -> Vec<u16> {
    let out = rscel_parser::parse_program(src, 0);
    let r = check_program(&out.program);
    r.diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| d.code)
        .collect()
}

fn warnings(src: &str) -> Vec<u16> {
    let out = rscel_parser::parse_program(src, 0);
    let r = check_program(&out.program);
    r.diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Warning)
        .map(|d| d.code)
        .collect()
}

#[test]
fn no_entry_triggers_e020() {
    let src = r#"
cell a;
receive();
die;
"#;
    let c = codes(src);
    assert!(c.contains(&20), "期望 E020，实际 {c:?}");
}

#[test]
fn entry_decl_triggers_no_e020() {
    let src = r#"
entry a;
cell a;
receive();
die;
"#;
    let c = codes(src);
    assert!(!c.contains(&20), "合法 entry 不应报 E020，实际 {c:?}");
}

#[test]
fn unreachable_cell_triggers_w001() {
    // b 无任何入边，且不在 main 闭包中 → W001
    let src = r#"
cell main;
receive();
die;

cell orphan;
receive();
die;
"#;
    let w = warnings(src);
    assert!(w.contains(&1), "期望 W001，实际 {w:?}");
}

#[test]
fn reachable_cell_no_w001() {
    let src = r#"
cell main;
receive();
jump a;

cell a;
receive();
die;
"#;
    let w = warnings(src);
    assert!(!w.contains(&1), "可达 cell 不应报 W001，实际 {w:?}");
}
/// P0-13：W001 的定位必须仍然指向**第一处**定义。
/// 旧写法用 `program.cell(name)`（内部是 `cells().find(..)`，取第一个匹配）；
/// 换成"名字 -> 定义"索引时如果写成后来者覆盖，这里的行号会跳到第二处。
#[test]
fn w001_on_duplicated_cell_name_points_at_the_first_definition() {
    // 行号数法：第 1 行是 raw string 开头的那个换行之前的空行。
    // 7 = 第一处 `cell d;`，11 = 第二处。
    let src = r#"
entry main;
cell main;
receive();
die;

cell d;
receive(x);
die;

cell d;
receive(y);
die;
"#;
    let out = rscel_parser::parse_program(src, 0);
    let r = check_program(&out.program);
    let w: Vec<(u32, u32)> = r
        .diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Warning && d.code == 1)
        .map(|d| (d.span.line, d.span.col))
        .collect();
    assert_eq!(w.len(), 2, "两个同名不可达 Cell 应各发一条 W001，实际 {w:?}");
    assert_eq!(w, vec![(7, 1), (7, 1)], "两条 W001 都必须指向第一处定义 @ 7:1");
}

/// 构造 `n` 个唯一命名的不可达 cell（加一个入口 main，共 `n + 1` 个 cell）。
fn many_orphans(n: usize) -> String {
    let mut s = String::with_capacity(n * 29 + 64);
    s.push_str("entry main;\n\ncell main;\nreceive();\ndie;\n");
    for i in 0..n {
        s.push_str(&format!("cell w{};\nreceive(x);\ndie;\n", i));
    }
    s
}

/// 时间上界护栏（口径与 `rscel-parser/tests/line_index.rs` 那条一致，理由写在这里）：
/// - 输入 20,001 个 cell（约 589 KB，全部不可达 ⇒ W001 那一圈每格都要问"有没有入边"）；
/// - **改后**实测整趟 check ≈ 0.20 s（debug、本机 12 个 Qoder 进程并发；release ≈ 0.052 s）；
/// - **改前**实测同一把尺子：57 KB 的 check 要 0.195 s、231 KB 要 **3.147 s**（指数 2.0），
///   其中 C6 reach 占 98.5%；外推到 589 KB ≈ 20 s（`docs/06` 实验十一表 1）。
///
/// 阈值 2.5 s：对"改后"留 12 倍余量，对"退回每个 cell 全表扫一遍"是 8 倍挡住。
#[test]
fn many_unreachable_cells_do_not_make_reach_quadratic() {
    const BUDGET: std::time::Duration = std::time::Duration::from_millis(2500);
    let src = many_orphans(20_000);
    let out = rscel_parser::parse_program(&src, 0);
    assert!(!out.has_errors(), "样本必须是合法 DSL");
    let t = std::time::Instant::now();
    let r = check_program(&out.program);
    let elapsed = t.elapsed();
    let w001 = r.diagnostics.iter().filter(|d| d.severity == Severity::Warning && d.code == 1).count();
    assert_eq!(w001, 20_000, "每个不可达 Cell 各一条 W001");
    assert!(
        elapsed < BUDGET,
        "{} 个不可达 cell 的 check 用了 {} ms，超过 {BUDGET:?} 上界 —— \
         C6 又回到了对每个 cell 全表扫描入边（docs/05 P0-13）",
        20_001,
        elapsed.as_millis()
    );
}

/// P1-15 验收 ②：只被 **§3.5.2 块语句里**那条 `jump` 指着的 Cell，不许再收 W001。
/// 改前实测（2026-10-14 登记）那份样例给的是
/// `RSC-W001: Cell \`side\` 不可达；…未被任何 jump 目标引用`，而引用就写在同一个
/// `cell w` 的 `if x > 0 { jump side … }` 里 —— C6 看不见它 ⇒ 这不是漏报而是**假告警**，
/// 用户照着删掉的就是一个真在被调用的 Cell。
#[test]
fn cell_targeted_only_by_a_nested_jump_is_not_unreachable() {
    let src = r#"
cell main;
receive();
jump w go with(1i64 -> x);

cell w;
receive(x: i64);
if x > 0 { jump side go with(x -> y); }
exit go with();

cell side;
receive(y: i64);
exit go with();
"#;
    let out = rscel_parser::parse_program(src, 0);
    assert!(!out.has_errors(), "解析失败: {:?}", out.diagnostics);
    let r = check_program(&out.program);
    let w001: Vec<String> = r
        .diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Warning && d.code == 1)
        .map(|d| d.message.clone())
        .collect();
    assert!(w001.is_empty(), "块里的 jump 也是入边，不该发 W001: {w001:?}");
    // 可达集里必须真的有 `side`（编辑器拓扑与 trace 用的是同一个集合）。
    let reachable: Vec<String> = r
        .analysis
        .reachable
        .iter()
        .cloned()
        .collect();
    assert!(reachable.contains(&"side".to_string()), "side 要在可达集里，实际 {reachable:?}");
}

/// 反面对照：块里那条 jump 指的是**不存在**的目标时，那个目标当然进不了可达集，
/// 而 E042 会替用户点名（`contracts_err_test` 那两条钉它）——这一条钉的是
/// "补上块内入边"没有顺手把可达性变成"谁都可达"。
#[test]
fn a_nested_jump_to_a_missing_target_does_not_mark_anything_reachable() {
    let src = r#"
cell main;
receive();
if true { jump ghost go with(); }
die;

cell orphan;
receive();
die;
"#;
    let w = warnings(src);
    assert!(w.contains(&1), "orphan 仍该收 W001，实际 {w:?}");
    assert!(codes(src).contains(&42), "幽灵目标该在契约期报 E042");
}
