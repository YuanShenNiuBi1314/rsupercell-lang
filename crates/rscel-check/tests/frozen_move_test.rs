//! `read with` 冻结语义的落地校验（docs/05 P3 档第 1 条）。
//!
//! 规格位置：§8.2「冻结的变量后续不能再 move 也不能修改」、§10.1 状态图
//! `Frozen`（只读、禁止 move、禁止修改）、§10.3「使用已 Frozen 别名 → RSC-E061」。
//! 本文件不重复 `ownership_test.rs` 的机理测试，它回答的是另一个问题：
//! **DSL 里所有能把值交出去的位置，是不是每一个都由 E061 拦住了**——
//! 即 check 层那台状态机在 gen 侧有没有绕过路径。
//! P3 档记有原矩阵的退出码与生成物；P1-7(a) 新增格由本文件的 check 层回归验收。
//! 断言写成"码集合恰好等于"而不是"包含"，这样别的层哪天不再兜底也会在这里暴露。
//!
//! 三条"今天不报"的路径同样带断言（`extern rust`、单表达式块、`match` 臂）：它们不是被修好了，
//! 而是刻意留出的保守面，把现状钉住防止**无声变严**（误报会拦住合法程序）。

use std::collections::BTreeSet;

use rscel_check::check_program;
use rscel_parser::Severity;

/// 解析 + check，返回**错误**码集合（告警另有 `warn_codes`）。
fn codes(src: &str) -> BTreeSet<u16> {
    let out = rscel_parser::parse_program(src, 0);
    assert!(
        !out.has_errors(),
        "样例自身无法解析:\n{}",
        out.diagnostics
            .iter()
            .map(|d| d.render("test.rscel"))
            .collect::<Vec<_>>()
            .join("\n")
    );
    check_program(&out.program)
        .diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| d.code)
        .collect()
}

fn assert_only(src: &str, expected: &[u16], label: &str) {
    let want: BTreeSet<u16> = expected.iter().copied().collect();
    let got = codes(src);
    assert_eq!(got, want, "[{label}] 错误码集合不符，实际 {got:?}");
}

/// 冻结点：`jump sink when false read with(data)`。
///
/// `when false` 只为了让**运行时**真的走到后面的语句（plain jump 是转移式出口，
/// 命中就 `return`）；状态机不评 `when` 的值，冻结照样登记。
/// 别名声明成非 POD（`Vec<i64>`），否则 Copy 状态会让 move 判定直接放行。
const FROZEN_PREFIX: &str = "\
entry main;

cell main;
receive();
jump a go with(vec![1i64, 2i64] -> data);

cell a;
receive(data: Vec<i64>);
jump sink when false read with(data);
";

const SINK: &str = r#"
cell sink;
receive(data: Arc<Vec<i64>>);
die;
"#;

fn program(body: &str) -> String {
    format!("{FROZEN_PREFIX}{body}{SINK}")
}

#[test]
fn exit_go_with_moves_frozen_alias() {
    // §8.2 的标准反例形态：冻结之后 `exit go with(data -> r)`。
    // 48 不是这条样例要判的东西，它是 `FROZEN_PREFIX` 里那句 `when false` 的 plain jump
    // 撞上本条的带键出口 ⇒ P1-10（2026-10-13 裁定取 (a)）之后同时收费。
    // 本文件刻意用"集合恰好等于"，所以这一格多出来的码必须写在这里而不是被"包含"吞掉。
    assert_only(
        &program("exit go with(data -> r);\n"),
        &[48, 61],
        "exit go with",
    );
}

#[test]
fn plain_jump_go_with_moves_frozen_alias() {
    assert_only(
        &program("jump c when true go with(data -> x);\ndie;\n\n\ncell c;\nreceive(x: Vec<i64>);\ndie;\n"),
        &[61],
        "plain jump go with",
    );
}

#[test]
fn force_go_with_moves_frozen_alias() {
    // `force go with` 只是跳过各段的建议性告警，move 机理不变 → 仍是 E061。
    assert_only(
        &program("jump c when true force go with(data -> x);\ndie;\n\n\ncell c;\nreceive(x: Vec<i64>);\ndie;\n"),
        &[61],
        "force go with",
    );
}

#[test]
fn positional_go_with_moves_frozen_alias() {
    // 不带 `-> 键` 的位置实参（§6.2 的 jump loop 风格写法）走同一条 note_move。
    assert_only(
        &program("jump c when true go with(data);\ndie;\n\n\ncell c;\nreceive(data: Vec<i64>);\ndie;\n"),
        &[61],
        "位置实参 go with",
    );
}

#[test]
fn jump_loop_go_with_moves_frozen_alias() {
    // `jump loop` 的实参按位置刷新本 Cell 的 receive 槽位，仍然是一次 move。
    assert_only(
        &program("jump loop a when true go with(data);\ndie;\n"),
        &[61],
        "jump loop go with",
    );
}

#[test]
fn over_collection_moves_frozen_alias() {
    // §10.1 / §7.1：`over <集合>` 把集合 move 进组，冻结后再用它是同一件事。
    // 载体自己收 items：`read with` 那条挂 `when false`，否则 plain jump 是转移式
    // 出口，`over` 就成了它后面的死代码（会额外招来 E010，掩盖本条要判的东西）。
    let src = "\
entry main;

cell main;
receive();
jump a go with(vec![1i64, 2i64] -> items);

cell a;
receive(items: Vec<i64>);
jump sink when false read with(items);
jump and b over items group g1;
jump sync g1;
exit go with();

cell b;
receive(x: i64);
exit go with();

cell sink;
receive(items: Arc<Vec<i64>>);
die;
";
    assert_only(src, &[61], "over 集合");
}

#[test]
fn read_with_twice_is_idempotent() {
    // 第二次 `read with` 是 `Arc::clone`，不消耗、也不该重复定罪。
    assert_only(
        &program("jump sink when false read with(data);\nexit go with();\n"),
        &[],
        "双次 read with",
    );
}

#[test]
fn recurse_return_cannot_land_on_frozen_alias() {
    // 冻结别名被 `return(k -> 别名)` 落位 = 修改，§8.2 同样禁止。
    // 这一格**不是** E061：所有权状态机看不见 ret_map，拦住它的是 E036
    // （return 别名必须先声明成 `let mut a: Option<T>`）。补出来正好是 E070
    // 的"let 遮蔽 receive 别名"，所以 gen 那句 `v_<id> = __rsc_b0;` 不存在
    // "写进冻结变量"的通路 —— 登记时担心的绕过路径由此关闭。
    let src = "\
entry main;

cell main;
receive();
jump a go with(vec![1i64, 2i64] -> data);

cell a;
receive(data: Option<Vec<i64>>);
jump sink when false read with(data);
jump recurse c when true go with(1i64 -> k) return(r -> data) group g1;
jump sync g1;
exit go with();

cell c;
receive(k: i64);
let v: Option<Vec<i64>> = None;
exit go with(v -> r);

cell sink;
receive(data: Arc<Option<Vec<i64>>>);
die;
";
    assert_only(src, &[36], "recurse return 落在冻结别名");
}

#[test]
fn passthrough_read_of_frozen_alias_is_legal() {
    // §8.2 的 Frozen 是只读，不是禁用；E062 从此只表示 Moved 后的引用。
    assert_only(
        &program("out(\"len={}\", data.len());\nexit go with();\n"),
        &[],
        "透传区读冻结别名",
    );
}

fn let_read_with_program(body: &str) -> String {
    format!(
        "\
entry main;

cell main;
receive();
let data: Vec<i64> = vec![1i64, 2i64];
jump sink when false read with(data);
{body}
die;

cell sink;
receive(data: Arc<Vec<i64>>);
die;
"
    )
}

#[test]
fn read_with_freezes_let_binding_and_go_with_is_e061() {
    let src = format!(
        "{}\ncell c;\nreceive(x: Vec<i64>);\ndie;\n",
        let_read_with_program("jump c when true go with(data -> x);")
    );
    assert_only(&src, &[61], "let 绑定冻结后 go with");
}

#[test]
fn read_with_freezes_let_binding_and_over_is_e061() {
    let src = format!(
        "{}\ncell b;\nreceive(x: i64);\nexit go with();\n",
        let_read_with_program("jump and b over data group g1;\njump sync g1;")
    );
    assert_only(&src, &[61], "let 绑定冻结后 over");
}

#[test]
fn frozen_let_binding_can_be_read_and_forwarded_twice() {
    let src = format!(
        "{}\ncell other;\nreceive(data: Arc<Vec<i64>>);\ndie;\n",
        let_read_with_program(
            "jump other when false read with(data);\nout(\"len={}\", data.len());"
        )
    );
    assert_only(&src, &[], "let 绑定冻结后读取与重复转发");
}

#[test]
fn moved_let_binding_still_reports_e062() {
    let src = "\
entry main;

cell main;
receive();
let data: Vec<i64> = vec![1i64, 2i64];
jump c when true go with(data -> x);
out(\"len={}\", data.len());
die;

cell c;
receive(x: Vec<i64>);
die;
";
    assert_only(src, &[62], "let 绑定 move 后读取");
}

#[test]
fn move_inside_extern_rust_block_is_undetected() {
    // `extern rust {}` 整块在 apply_stmt 里是空分支，不做任何引用/移动记账。
    // 已知保守面，实测**能编过并跑出 consumed=2**：gen 已把别名提升成 Arc，
    // 这里交出去的是 Arc 句柄，按值 move 在 Rust 里合法 ⇒ 规格常说的
    // "漏报仍有 rustc E0382 兜底"在这一格**不成立**（docs/02 §10.3 的这句话有界）。
    let src = "\
entry main;

cell main;
receive();
extern rust {
    fn __frozen_consume(v: std::sync::Arc<Vec<i64>>) -> usize { v.len() }
};
jump a go with(vec![1i64, 2i64] -> data);

cell a;
receive(data: Vec<i64>);
jump sink when false read with(data);
extern rust {
    let __n = __frozen_consume(data);
}
exit go with();

cell sink;
receive(data: Arc<Vec<i64>>);
die;
";
    assert_only(src, &[], "extern rust 块里交出冻结别名");
}

#[test]
fn frozen_alias_in_braced_passthrough_is_left_to_rustc() {
    // 透传文本分不出读取与 move；Frozen 不按引用收费，Arc 句柄按值 move 可能合法，
    // 不能假设 rustc 一定兜住。
    assert_only(
        &program("let __moved = { data };\nexit go with();\n"),
        &[],
        "单表达式块里的冻结别名",
    );
}

#[test]
fn frozen_alias_in_match_arm_is_left_to_rustc() {
    assert_only(
        &program("let __moved = match true { _ => { data } };\nexit go with();\n"),
        &[],
        "match 臂里的冻结别名",
    );
}

#[test]
fn moved_alias_in_braced_passthrough_is_still_e062() {
    let src = "\
entry main;

cell main;
receive();
jump a go with(vec![1i64, 2i64] -> data);

cell a;
receive(data: Vec<i64>);
jump c when true go with(data -> x);
let __moved = { data };
die;

cell c;
receive(x: Vec<i64>);
die;
";
    assert_only(src, &[62], "Moved 别名在单表达式块里仍报 E062");
}

#[test]
fn pod_force_read_with_then_go_with_has_rustc_backstop() {
    // POD 别名被标成 Copy，`note_move` 对 Copy 放行 ⇒ check 零诊断；
    // 但 gen 为发 Arc 已把 `x` 提升成 `Arc<i64>`，随后的 `go with(x -> y)`
    // 类型不符，rustc E0308 且反映射打回 DSL 位置 —— 这一格兜底成立，
    // 所以它不是"静默错译"，只是把报错交给了 rustc。
    let src = "\
entry main;

cell main;
receive();
jump a go with(7i64 -> x);

cell a;
receive(x: i64);
jump sink when false force read with(x);
jump c when true go with(x -> y);
die;

cell c;
receive(y: i64);
die;

cell sink;
receive(x: Arc<i64>);
die;
";
    assert_only(src, &[], "POD force read with 后 go with");
}
