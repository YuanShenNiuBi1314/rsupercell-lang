//! 拓扑模型测试（§16.4 调用链路报告 + 编辑器数据源）。

use rscel_check::topology::{self, EdgeKind};
use rscel_parser::parse_program;

const JUMP_AND: &str = include_str!("../../rscel-gen/examples/jump_and_worker.rscel");

#[test]
fn topology_covers_nodes_edges_and_groups() {
    let out = parse_program(JUMP_AND, 0);
    assert!(!out.has_errors(), "样例解析失败: {:#?}", out.diagnostics);
    let t = topology::topology_of(&out.program);

    assert_eq!(t.entry.as_deref(), Some("start"), "entry 应被识别");
    let names: Vec<&str> = t.nodes.iter().map(|n| n.name.as_str()).collect();
    assert!(names.contains(&"start") && names.contains(&"worker"), "{names:?}");

    let start = t.nodes.iter().find(|n| n.name == "start").unwrap();
    assert!(start.is_entry);
    assert!(start.reachable, "入口必然可达");
    // 多包 receive 的三个槽位都要出现在节点上（编辑器靠它画 ⇩ 列表）
    assert_eq!(start.receive.len(), 3, "{:?}", start.receive);
    assert!(start.receive.iter().all(|s| s.pkg.is_some()), "g1.Wn.* 必须保留包前缀");

    let worker = t.nodes.iter().find(|n| n.name == "worker").unwrap();
    assert_eq!(worker.outputs.iter().map(|o| o.key.as_str()).collect::<Vec<_>>(), vec!["d"]);

    // 边：一条 and（start→worker）+ 一条 sync（start→⏚g1）
    let and = t
        .edges
        .iter()
        .find(|e| e.kind == EdgeKind::And)
        .expect("应有 jump and 边");
    assert_eq!((and.from.as_str(), and.to.as_str()), ("start", "worker"));
    assert_eq!(and.group.as_deref(), Some("g1"));
    assert_eq!(and.limit.as_deref(), Some("2"), "concurrent_limit 必须进图");
    assert_eq!(and.over.as_deref(), Some("items"), "over 集合必须进图");
    let sync = t
        .edges
        .iter()
        .find(|e| e.kind == EdgeKind::Sync)
        .expect("应有 jump sync 等待边");
    assert_eq!(sync.to, "⏚g1");

    // group 汇总：3 个槽位 + 有 sync
    let g = t.groups.iter().find(|g| g.name == "g1").expect("group g1");
    assert_eq!(g.slots, 3, "D5 静态槽位数");
    assert!(g.synced);
    assert_eq!(g.targets, vec!["worker".to_string()]);
}

#[test]
fn mermaid_export_is_renderable_text() {
    let out = parse_program(JUMP_AND, 0);
    let t = topology::topology_of(&out.program);
    let m = topology::to_mermaid(&t);
    assert!(m.starts_with("graph TD\n"), "必须是 mermaid graph TD：{m}");
    assert!(m.contains("\"worker\""), "{m}");
    // 边标签里带上形态、传输模式、键名、group 与 limit（§16.4 要求标注这些）
    assert!(m.contains("and"), "{m}");
    assert!(m.contains("lim=2"), "并发上限要标在边上：{m}");
    assert!(m.contains("group g1"), "{m}");
    // 管道字符在 mermaid 边标签里是分隔符，必须被替换掉
    assert!(!m.contains("|>"), "over 管道文本里的 `|` 会破坏 mermaid 边标签：{m}");
}

#[test]
fn text_report_walks_from_entry_and_lists_groups() {
    let out = parse_program(JUMP_AND, 0);
    let t = topology::topology_of(&out.program);
    let r = topology::to_text_report(&t);
    assert!(r.contains("入口: start"), "{r}");
    assert!(r.contains("并发组:"), "{r}");
    assert!(r.contains("g1 ← start"), "{r}");
    assert!(r.contains("limit=2"), "{r}");
    assert!(r.contains("父侧槽位 3 个"), "{r}");
}

/// §6.4 多目标：一条 and 边**每个目标一条**（修前 gen 只派生第一个目标，
/// 图上也只画一条边，读图的人看不出少了一路）。
#[test]
fn multi_target_and_creates_one_edge_per_target() {
    let src = r#"
cell main;
receive(g1.W1.A: i64, g1.W2.A: i64) as (a, b);
jump and p, q go with(0 -> x) group g1;
jump sync g1;
out(a, b);
exit go with();

cell p;
receive(x: i64);
exit go with(x -> A);

cell q;
receive(x: i64);
exit go with(x -> A);
"#;
    let out = parse_program(src, 0);
    assert!(!out.has_errors(), "{:#?}", out.diagnostics);
    let t = topology::topology_of(&out.program);
    let targets: Vec<&str> = t
        .edges
        .iter()
        .filter(|e| e.kind == EdgeKind::And)
        .map(|e| e.to.as_str())
        .collect();
    assert_eq!(targets, vec!["p", "q"], "多目标必须各出一条边：{targets:?}");
    let g = t.groups.iter().find(|g| g.name == "g1").unwrap();
    assert_eq!(g.targets, vec!["p".to_string(), "q".to_string()]);
}

/// fire-and-forget（`jump and` 不命名 group）不是错误，但必须在图上标注；
/// 不可达 Cell 也不能被报告"假装"成链路的一部分。
#[test]
fn fire_and_forget_and_unreachable_are_marked() {
    let src = r#"
cell main;
receive();
jump and w over [1, 2];
exit go with();

cell w;
receive(x: i64);
exit go with();

cell orphan;
receive();
die;
"#;
    let out = parse_program(src, 0);
    assert!(!out.has_errors(), "{:#?}", out.diagnostics);
    let t = topology::topology_of(&out.program);
    let main = t.nodes.iter().find(|n| n.name == "main").unwrap();
    assert!(
        main.risks.iter().any(|r| r.contains("fire-and-forget")),
        "无 group 的 jump and 必须标注：{:?}",
        main.risks
    );
    assert_eq!(t.groups.len(), 0, "没有 group 名就不该有组记录");
    let orphan = t.nodes.iter().find(|n| n.name == "orphan").unwrap();
    assert!(!orphan.reachable, "orphan 不可达");
    let report = topology::to_text_report(&t);
    assert!(
        report.contains("未从入口抵达的 Cell") && report.contains("orphan（"),
        "不可达 Cell 必须单列，而不是混进链路里：{report}"
    );
}

/// 图上列出的输出键与 §6.1 的返回契约读**同一张表**（`docs/05` P1-24）：子 Cell 只在块里
/// 交回 `v` ⇒ 图上必须列出它。少列一个键，读图的人（终极目标 2 的拓扑调试就是读图的）会以为
/// 那个字段不存在，而生成物里它真的会被构造。
#[test]
fn node_outputs_include_a_key_exited_from_inside_a_block() {
    let src = r#"
cell main;
receive();
jump w go with(1i64 -> x);

cell w;
receive(x: i64);
let y = x + 1i64;
{ exit go with(y -> v); }
"#;
    let out = parse_program(src, 0);
    assert!(!out.has_errors(), "样例解析失败: {:#?}", out.diagnostics);
    let t = topology::topology_of(&out.program);
    let w = t.nodes.iter().find(|n| n.name == "w").unwrap();
    assert_eq!(
        w.outputs.iter().map(|o| o.key.as_str()).collect::<Vec<_>>(),
        vec!["v"],
        "块里那条 exit 的键要出现在图上（与 collect_output_keys 同一张表）"
    );
}

// ---------------------------------------------------------------------------
// `docs/05` P1-38 ①（2026-10-19 批次裁定）：图上「终结方式」那一列改读 E010 那同一张表。
//
// 判据本身（无块头的块以无条件出口收尾 ⇒ 整块就是那条出口）早在 P1-19 就裁完并落在
// `converge.rs`。本批动的只有显示面：改前这里对 `body.last()` 又做一次字面 `matches!`，
// 于是 `{ exit go with(y -> v); }` 收尾的 Cell 在**同一份输出**里自相矛盾 ——
// 上一列（键集，P1-24 拉的齐）明明列出 `v`，`terminal` 却写「末尾非出口，fallthrough」。

/// 取某个 Cell 的 `terminal` 标签，顺带取 converge 第二遍有没有报「分支可达但未收敛」。
/// 两个面一起返回，是为了让「谁单独改了判据」立刻红，而不是只改显示面就自洽。
fn terminal_and_unconverged(src: &str, name: &str) -> (String, bool) {
    let out = parse_program(src, 0);
    assert!(!out.has_errors(), "样例解析失败: {:#?}", out.diagnostics);
    let cell = out
        .program
        .items
        .iter()
        .find_map(|it| match it {
            rscel_parser::Item::Cell(c) if c.name == name => Some(c),
            _ => None,
        })
        .unwrap_or_else(|| panic!("样例里没有 cell {name}"));
    let unconverged = rscel_check::converge::check_convergence(cell)
        .iter()
        .any(|d| d.message.contains("分支可达但未收敛"));
    let label = topology::topology_of(&out.program)
        .nodes
        .iter()
        .find(|n| n.name == name)
        .unwrap_or_else(|| panic!("图上没有节点 {name}"))
        .terminal
        .clone();
    (label, unconverged)
}

/// 同一份骨架，但取的是 converge 那一遍**报出来的码集**（E010 / E014 两条都是「这个 Cell
/// 没走到出口」，只是无条件 `jump loop` 那一格由 E014 管）。
/// 与 [`terminal_and_unconverged`] 分开写：那一支只问 E010，横断言要同时容下两种码。
fn terminal_and_converge_codes(src: &str, name: &str) -> (String, Vec<u16>) {
    let out = parse_program(src, 0);
    assert!(!out.has_errors(), "样例解析失败: {:#?}", out.diagnostics);
    let cell = out
        .program
        .items
        .iter()
        .find_map(|it| match it {
            rscel_parser::Item::Cell(c) if c.name == name => Some(c),
            _ => None,
        })
        .unwrap_or_else(|| panic!("样例里没有 cell {name}"));
    let codes: Vec<u16> = rscel_check::converge::check_convergence(cell)
        .iter()
        .map(|d| d.code)
        .collect();
    let label = topology::topology_of(&out.program)
        .nodes
        .iter()
        .find(|n| n.name == name)
        .unwrap_or_else(|| panic!("图上没有节点 {name}"))
        .terminal
        .clone();
    (label, codes)
}

const TAIL_PROBE: &str = r#"
cell main;
receive();
jump w go with(1i64 -> x);

cell w;
receive(x: i64);
let y = x + 1i64;
__TAIL__
"#;

/// 九格形状矩阵：每格同时钉**图上那一列的逐字读数**与**converge 同不同判**。
/// 前两格（顶层写出口）改前就是这个读数；3–5 格是本批的正面（块里写 ⇒ 只差「（块内）」
/// 这一处出处标注）；第 6 格钉无条件 plain jump 那一臂没被动到；7–9 是反面闸门
/// （带块头、`out` 收尾 ⇒ 两处照旧都说没收敛）。块中出口那一格仍报死代码，但不再报未收敛。
#[test]
fn terminal_column_and_converge_agree_on_the_tail_shape() {
    let cases: [(&str, &str, bool); 9] = [
        ("exit go with(y -> v);", "exit go with", false),
        ("die;", "die", false),
        ("{ exit go with(y -> v); }", "exit go with（块内）", false),
        ("{ die; }", "die（块内）", false),
        ("{ { exit go with(y -> v); } }", "exit go with（块内）", false),
        ("jump main go with(y -> v);", "plain", false),
        ("if y > 0i64 { die; }", "（末尾非出口，fallthrough）", true),
        ("{ die; out(y); }", "die（块内）", false),
        ("out(y);", "（末尾非出口，fallthrough）", true),
    ];
    for (tail, want_label, want_unconverged) in cases {
        let src = TAIL_PROBE.replace("__TAIL__", tail);
        let (label, unconverged) = terminal_and_unconverged(&src, "w");
        assert_eq!(label, want_label, "尾句 `{tail}` 在图上那一列的读数");
        assert_eq!(
            unconverged, want_unconverged,
            "尾句 `{tail}` 的 converge 读数（图上是 `{label}`）"
        );
        // 这一句才是"同一张表"那一问本身：标签说 fallthrough ⇔ E010 说走到末尾未收敛。
        assert_eq!(
            label.contains("fallthrough"),
            unconverged,
            "尾句 `{tail}`：graph 与 E010 读的是两张表 ⇒ 图上 `{label}` / 未收敛={unconverged}"
        );
    }
}

/// §5.3 那条终止性判据收到**一个面**上（`docs/05` **P1-40**，2026-10-19 批次裁定）。
///
/// 改前两格**方向相反**：带 `when` 的 plain 这里 converge 报未收敛、图上却印 `plain`（看着像
/// 出口）；无条件 `jump and` 反过来 —— converge 第二遍自己把它当合法终点（整程序零诊断）、
/// 而 §5.3 与 `is_terminal` 不认。本批按 §5.3 一侧收口 ⇒ 不终止本实例的 jump 收尾全部读成
/// fallthrough，且「图上说没出口 ⇔ converge 报收敛码」这条横断言在六格上成立。
/// 两条控制格（`exit` / 无条件 plain）逐字不动 —— 那是 §5.3 认账的两种出口，也是撤除打靶
/// 时红点**不该**落下来的地方。
#[test]
fn non_terminating_jump_at_tail_reads_as_fallthrough_on_every_face() {
    let cases: [(&str, &str, u16); 6] = [
        ("jump main when y > 0i64 go with(y -> v);", "（末尾非出口，fallthrough）", 10),
        ("jump and main go with(y -> v) group g;", "（末尾非出口，fallthrough）", 10),
        ("jump recurse main go with(y -> v) group g;", "（末尾非出口，fallthrough）", 10),
        (
            "jump and main when y > 0i64 go with(y -> v) group g;",
            "（末尾非出口，fallthrough）",
            10,
        ),
        ("jump loop main when y > 0i64 go with(y -> v);", "（末尾非出口，fallthrough）", 10),
        // 无条件自跳 loop：不终止本实例，但那一格由 E014（无限无出口）管，不是 E010。
        ("jump loop w go with(y -> y);", "（末尾非出口，fallthrough）", 14),
    ];
    for (tail, want_label, want_code) in cases {
        let src = TAIL_PROBE.replace("__TAIL__", tail);
        let (label, codes) = terminal_and_converge_codes(&src, "w");
        assert_eq!(label, want_label, "尾句 `{tail}` 在图上那一列的读数，实际码集 {codes:?}");
        assert!(
            codes.contains(&want_code),
            "尾句 `{tail}`：converge 要报 RSC-E{want_code:03}，实际 {codes:?}（图上 `{label}`）"
        );
        assert!(
            label.contains("fallthrough"),
            "尾句 `{tail}`：图上不许再印 kind（`{label}`）—— kind 由那条出边标"
        );
    }

    for (tail, want_label) in [
        ("exit go with(y -> v);", "exit go with"),
        ("jump main go with(y -> v);", "plain"),
    ] {
        let src = TAIL_PROBE.replace("__TAIL__", tail);
        let (label, codes) = terminal_and_converge_codes(&src, "w");
        assert_eq!(label, want_label, "控制格 `{tail}` 的读数不许动，实际码集 {codes:?}");
        assert!(
            codes.is_empty(),
            "控制格 `{tail}` 是 §5.3 认账的出口，整遍不该有收敛码，实际 {codes:?}"
        );
    }
}
