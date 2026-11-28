//! C4 所有权测试（E060 / E061 / E063 / E064 + 告警级 W060）。
//!
//! 判据依据《RSupercell开发说明》§11.4 与附录 B：
//! - E060：变量已 move，重复使用；
//! - E061：冻结（read with 后）变量被 move；
//! - E063：小 POD 类型禁止 read with（判据是 `receive(x: i64)` 的**声明类型**）；
//! - E064：Arc 句柄出现在 go with 实参；
//! - W060：小 POD 上显式 `force read with` 的建议告警（E063 的那条豁免通道，2026-10-13
//!   裁定取 (a) 落地 ⇒ 判据与 E063 同一格，只是 severity 不同）。

use std::collections::BTreeSet;

use rscel_check::ownership::check_ownership;
use rscel_check::check_program;
use rscel_parser::Severity;

/// 解析 + check，返回**错误**码集合（告警另有 `warn_codes`，两个口径不许混用）。
fn codes(src: &str) -> Vec<u16> {
    check_codes(src, Severity::Error)
}

/// 解析 + check，返回**告警**码集合。
///
/// 与 `codes()` 同一个解析路径、只换过滤的那一半 severity —— W060 是告警级，
/// 用 `codes()` 测它永远得到空集，那条断言会假绿。
fn warn_codes(src: &str) -> Vec<u16> {
    check_codes(src, Severity::Warning)
}

fn check_codes(src: &str, severity: Severity) -> Vec<u16> {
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
        .filter(|d| d.severity == severity)
        .map(|d| d.code)
        .collect()
}

/// 断言错误码集合含 `expected`。
fn assert_has_code(src: &str, expected: u16, label: &str) {
    let got: BTreeSet<u16> = codes(src).into_iter().collect();
    assert!(
        got.contains(&expected),
        "[{label}] 期望错误码含 {expected}，实际 {got:?}"
    );
}

/// 断言错误码集合**不**含 `expected` 里的任何一个。
///
/// 这一侧的断言同等重要：C4 是**编译门禁**（`build` 遇 error 就停），
/// 误报等于拦住一个合法程序，而漏报仍有 rustc 的 E0382 兜底。
fn assert_no_codes(src: &str, expected: &[u16], label: &str) {
    let got: BTreeSet<u16> = codes(src).into_iter().collect();
    for code in expected {
        assert!(
            !got.contains(code),
            "[{label}] 期望不含 {code}，实际 {got:?}"
        );
    }
}

/// `cell a` 以 `receive(x)` 接收，`x` 在 receive 后立即被 `jump b go with(x -> y)` 移出。
const MOVE_THEN_USE: &str = r#"
cell main;
receive();
jump a go with(7 -> x);

cell a;
receive(x);
jump b go with(x -> y);

cell b;
receive(y);
exit go with(y -> r);
exit go with(y -> x);
"#;

#[test]
fn move_then_use_triggers_e060() {
    // y 在 exit go with(y -> r) 被 move，随后的 exit go with(y -> x) 再次使用 → E060。
    //
    // 注：两条 `exit` 在运行时第二条不可达，但所有权检查按模块文档的保守过近似
    // 仍然继续推进状态机，故能报出 E060（见 ownership.rs 模块文档）。
    assert_has_code(MOVE_THEN_USE, 60, "E060");
}

#[test]
fn read_with_then_move_triggers_e061() {
    // `jump b read with(x -> y)` 让 x → Frozen；随后 `jump c go with(x -> x)` move 它 → E061。
    let src = r#"
cell main;
receive();
jump a go with(7 -> x);

cell a;
receive(x);
jump b read with(x -> y);
jump c go with(x -> x);

cell c;
receive(x);
die;

cell b;
receive(y);
die;
"#;
    assert_has_code(src, 61, "E061");
}

#[test]
fn small_pod_read_with_triggers_e063() {
    // §11.4 标准样例：x 声明为 i64（小 POD / Copy），却用 read with → E063。
    let src = r#"
cell main;
receive();
jump a go with(7 -> x);

cell a;
receive(x: i64);
jump b read with(x -> n);

cell b;
receive(n);
die;
"#;
    assert_has_code(src, 63, "E063");
}

/// `cell b` 的接收端刻意写成 `receive(n)`（无注解）：本文件测的是**发出侧**的判据，
/// 接收端标成 `Arc<i64>` 那一格另有 CLI 用例（要真跑 rustc）。
///
/// 这一份是 `docs/05` P3-6 复现命令里的那份样例（小 POD + `force read with`）。
/// 2026-10-13 裁定取 (a) 之前它对 check 完全静默（实测 `check OK: 3 cells, 0 errors`，
/// 一条告警都没有），而 `docs/02` §8.3 早就写了 `⚠ RSC-W060`。
const POD_FORCE_READ_WITH: &str = r#"
entry main;

cell main;
receive();
jump a go with(7i64 -> x);

cell a;
receive(x: i64);
jump b force read with(x -> n);

cell b;
receive(n);
die;
"#;

#[test]
fn force_read_with_on_small_pod_is_not_e063() {
    // `force read with` 是用户对 E063 的显式豁免（改为 W060 告警），不应再报 E063。
    let src = POD_FORCE_READ_WITH;
    let got: BTreeSet<u16> = codes(src).into_iter().collect();
    assert!(
        !got.contains(&63),
        "force read with 不应报 E063，实际 {got:?}"
    );
}

/// P3-6 (a)：小 POD 上的 `force read with` 发**告警级** RSC-W060（不阻断）。
///
/// 断言写成"恰好这一支告警"而不是"包含"：`docs/02` §15.2 把 W060 登记成 C4 那一条，
/// 同格再冒出别的告警（或哪天 E063 复活）都会在这里红。
#[test]
fn force_read_with_on_small_pod_warns_w060() {
    assert_eq!(
        warn_codes(POD_FORCE_READ_WITH),
        vec![60],
        "小 POD 上的 force read with 应恰好发一条 RSC-W060"
    );
    assert_no_codes(POD_FORCE_READ_WITH, &[60], "W060 是告警，不许升成错误码");
}

/// W060 与 E063 共用同一判据（**声明类型**是 POD），所以判据不成立的三格必须继续静默。
///
/// 为什么这一条值得单独立：告警级不等于无害 —— 误报会往用户每次 `build` 的输出里
/// 塞一行没人能修的建议（`docs/05` P3-6 的代价那一句就是这个意思）。
#[test]
fn w060_stays_silent_when_the_pod_judgement_does_not_hold() {
    // 1. 非 POD：`read with` 走 Arc 转发本来就是正当用法。
    let non_pod = r#"
entry main;

cell main;
receive();
jump a go with(vec![1i64, 2i64] -> data);

cell a;
receive(data: Vec<i64>);
jump b force read with(data -> n);

cell b;
receive(n);
die;
"#;
    assert!(
        warn_codes(non_pod).is_empty(),
        "非 POD 的 force read with 不该挨一句建议，实际 {:?}",
        warn_codes(non_pod)
    );

    // 2. `force go with`：W060 归 read with 族（§8.3 的原话是"用了 force 也建议改用 go with"），
    //    本来就在走 move 的那一支没有"建议改用 go with"可说。
    let force_go = r#"
entry main;

cell main;
receive();
jump a go with(7i64 -> x);

cell a;
receive(x: i64);
jump b force go with(x -> n);

cell b;
receive(n);
die;
"#;
    assert!(
        warn_codes(force_go).is_empty(),
        "force go with 不该发 W060，实际 {:?}",
        warn_codes(force_go)
    );

    // 3. 无类型注解：POD 判据要问声明类型，推不出就不猜（D2 在这里的口径与
    //    `pod_read_with_allowed_when_type_unannotated` 那条对 E063 的断言完全一致）。
    let unannotated = r#"
entry main;

cell main;
receive();
jump a go with(7i64 -> x);

cell a;
receive(x);
jump b force read with(x -> n);

cell b;
receive(n);
die;
"#;
    assert!(
        warn_codes(unannotated).is_empty(),
        "未标注类型的 force read with 不该发 W060，实际 {:?}",
        warn_codes(unannotated)
    );
}

#[test]
fn pod_read_with_allowed_when_type_unannotated() {
    // 无类型注解 → 不做 POD 判定（类型交给 rustc 的 Copy/move 规则），不应报 E063。
    let src = r#"
cell main;
receive();
jump a go with(7 -> x);

cell a;
receive(x);
jump b read with(x -> n);

cell b;
receive(n);
die;
"#;
    let got: BTreeSet<u16> = codes(src).into_iter().collect();
    assert!(
        !got.contains(&63),
        "未标注类型不应报 E063，实际 {got:?}"
    );
}

#[test]
fn non_pod_read_with_is_allowed() {
    // String 是非 POD（非 Copy），`read with` 语义正确 → 不报 E063。
    let src = r#"
cell main;
receive();
jump a go with(String::new() -> x);

cell a;
receive(x: String);
jump b read with(x -> n);

cell b;
receive(n);
die;
"#;
    let got: BTreeSet<u16> = codes(src).into_iter().collect();
    assert!(
        !got.contains(&63),
        "非 POD 的 read with 不应报 E063，实际 {got:?}"
    );
}

#[test]
fn arc_handle_in_go_with_triggers_e064() {
    // `Arc::new(0)` 含 "Arc::" → go with 实参是 Arc 句柄 → E064。
    let src = r#"
cell main;
receive();
jump a go with(7 -> x);

cell a;
receive(x);
jump b go with(Arc::new(0) -> h);

cell b;
receive(h);
die;
"#;
    assert_has_code(src, 64, "E064");
}

#[test]
fn pod_move_twice_is_allowed() {
    // §10.2：POD 是 Copy，可反复 `go with`，**不触发 E060**。
    let src = r#"
cell main;
receive();
jump a go with(7 -> x);

cell a;
receive(x: i64);
jump b go with(x -> y);
jump c go with(x -> z);

cell b;
receive(y);
die;

cell c;
receive(z);
die;
"#;
    let got: BTreeSet<u16> = codes(src).into_iter().collect();
    assert!(
        !got.contains(&60),
        "Copy 类型重复 go with 不应报 E060，实际 {got:?}"
    );
}

// ---------------------------------------------------------------------------
// P1-2（docs/05）：`let` 绑定入状态表 + `over` 的集合是 move
// ---------------------------------------------------------------------------

/// `bench/pipeline_and.rscel` / `bench/read_share.rscel` 在 2026-10-10 之前的写法：
/// `over items` 之后又取 `items.len()`。§10.1 说 `over` 把集合 move 进组，所以这是
/// use-after-move —— 改前 `rscel check` **零诊断**，只有 rustc 的 E0382 会拒绝生成物。
const OVER_THEN_LEN: &str = r#"
cell main;
receive();
let items: Vec<i64> = (1..=4i64).collect();
jump and w over items concurrent_limit = 2 group g1;
jump sync g1;
let total = items.len();
exit go with();

cell w;
receive(x: i64);
exit go with();
"#;

#[test]
fn over_moves_the_collection_and_a_later_let_is_e062() {
    assert_has_code(OVER_THEN_LEN, 62, "E062");
}

#[test]
fn over_before_the_read_is_clean() {
    // 同一份程序把 `len()` 挪到 `over` **之前**（两个 bench 场景现在的写法）必须零诊断，
    // 否则 `over` 那条 move 就是在误报。
    let src = r#"
cell main;
receive();
let items: Vec<i64> = (1..=4i64).collect();
let total = items.len();
jump and w over items concurrent_limit = 2 group g1;
jump sync g1;
exit go with();

cell w;
receive(x: i64);
exit go with();
"#;
    assert_no_codes(src, &[60, 61, 62], "over 之前先读");
}

#[test]
fn over_twice_triggers_e060() {
    // 同一个集合被两次 `over` 消费：第二次是"使用已 Moved 的名字"（§10.3）→ E060。
    let src = r#"
cell main;
receive();
let items: Vec<i64> = (1..=4i64).collect();
jump and a over items group g1;
jump sync g1;
jump and b over items group g2;
jump sync g2;
exit go with();

cell a;
receive(x: i64);
exit go with();

cell b;
receive(x: i64);
exit go with();
"#;
    assert_has_code(src, 60, "E060");
}

#[test]
fn over_frozen_alias_triggers_e061() {
    // `read with(items)` 让别名冻结，此后 `over items` 是"冻结变量被 move"→ E061。
    let src = r#"
cell main;
receive(items: Vec<i64>);
jump a read with(items);
jump and b over items group g1;
jump sync g1;
exit go with();

cell a;
receive(items: Arc<Vec<i64>>);
exit go with();

cell b;
receive(x: i64);
exit go with();
"#;
    assert_has_code(src, 61, "E061");
}

#[test]
fn let_binding_sent_twice_is_e060() {
    // 非 Copy 的 `let` 变量被两次 `go with`：与未注解的 receive 别名同口径 → E060。
    let src = r#"
cell main;
receive();
let data: Vec<i64> = vec![1i64, 2i64];
jump a go with(data -> x);
jump b go with(data -> y);

cell a;
receive(x);
die;

cell b;
receive(y);
die;
"#;
    assert_has_code(src, 60, "E060");
}

#[test]
fn pod_annotated_let_is_not_move_tracked() {
    // §10.2 的豁免要能落在 `let` 上：写了 `let n: i64` 就是 Copy，反复传值不报。
    // 这条同时钉住"Copy 是状态而不是回头查 receive 表"这个实现选择——只查 receive
    // 的话，`let n: i64` 会被当成非 Copy，第二次 `go with` 就成了误报。
    let src = r#"
cell main;
receive();
let n: i64 = 5;
jump a go with(n -> x);
jump b go with(n -> y);
println!("n={}", n);
exit go with();

cell a;
receive(x);
die;

cell b;
receive(y);
die;
"#;
    assert_no_codes(src, &[60, 62], "POD 注解的 let");
}

#[test]
fn rebinding_a_moved_let_restores_usability() {
    // `let` 重新绑定 = Rust 的遮蔽，此后引用的是新值，不该再报。
    let src = r#"
cell main;
receive();
let data: Vec<i64> = vec![1i64];
jump a go with(data -> x);
let data: Vec<i64> = vec![2i64];
println!("len={}", data.len());
exit go with();

cell a;
receive(x);
die;
"#;
    assert_no_codes(src, &[60, 62], "重新绑定");
}

#[test]
fn lookalike_identifiers_are_not_uses() {
    // 引用判定必须是**词**级别的。旧实现用 `text.contains(alias)`，于是别名 `x` 会被
    // `max`、`holder.x`、字符串 `"x"`、注释里的 `x` 命中 —— 那是拦住合法程序的误报。
    let src = r#"
cell main;
receive();
let x: Vec<i64> = vec![1i64];
jump a go with(x -> v);
let max = 3i64;
let x2 = max;
let holder = RawData { x: 0 };
let s = "x";
println!("{} {} {}", max + x2, holder.x, s);
exit go with();

cell a;
receive(v);
die;
"#;
    assert_no_codes(src, &[60, 62], "同形不同词");
}

#[test]
fn compound_go_with_arg_reading_a_moved_value_is_e062() {
    // `go with(items -> v)` 之后 `go with(items.len() -> n)`：复合表达式不移动任何东西，
    // 但它是一次**读取**，读的是已经移出去的名字。
    let src = r#"
cell main;
receive();
let items: Vec<i64> = (1..=4i64).collect();
jump a go with(items -> v);
jump b go with(items.len() -> n);

cell a;
receive(v);
die;

cell b;
receive(n);
die;
"#;
    assert_has_code(src, 62, "E062");
}

#[test]
fn out_after_over_is_e062() {
    // `out(...)` 的实参也是透传文本。
    let src = r#"
cell main;
receive();
let items: Vec<i64> = (1..=4i64).collect();
jump and w over items group g1;
jump sync g1;
out("left=", items.len());
exit go with();

cell w;
receive(x: i64);
exit go with();
"#;
    assert_has_code(src, 62, "E062");
}

#[test]
fn jump_loop_when_condition_is_not_a_use_after_move() {
    // §10.4 的标准样例：`let` 变量每轮重新绑定，`jump loop .. when next > 0
    // go with(next, next_acc)` 的 `when` 在本轮 move **之前**求值，而 fallthrough 走的是
    // "条件为假"那条路——`go with(...)` 根本没执行，所以循环后的 `next_acc` 仍是可用值。
    // 这条钉住两件事：引用判定用移动前的状态、`jump loop` 的 fallthrough 回滚到语句之前。
    let src = r#"
cell main;
receive();
jump fact go with(3i64 -> n, 1i64 -> acc);

cell fact;
receive(n: i64, acc: i64) as (cur, sum);
let next = cur - 1;
let next_acc = sum * cur;
jump loop fact when next > 0 go with(next, next_acc);
println!("r={}", next_acc);
exit go with(next_acc -> result);
"#;
    assert_no_codes(src, &[60, 62], "jump loop 的 when 与 fallthrough");
}

#[test]
fn read_with_after_move_triggers_e060() {
    // 已移出的名字再走 `read with`（要生成 `Arc::clone(&x)`）同样是 use-after-move。
    let src = r#"
cell main;
receive();
let data: Vec<i64> = vec![1i64, 2i64];
jump a go with(data -> x);
jump b read with(data);

cell a;
receive(x);
die;

cell b;
receive(data: Arc<Vec<i64>>);
die;
"#;
    assert_has_code(src, 60, "E060");
}

/// 只跑 C4，返回**有序**错误码列表。
///
/// 为什么不用上面的 `codes()`：那个走整条流水线，顺序里混着 C6/C1/C2 的产出，
/// 拿它钉"一趟内部的顺序"会连带钉住别的检查项。P0-14 改的正是"这一趟怎么走"，
/// 所以这里直接调 [`check_ownership`]。
fn own_codes(src: &str, cell: &str) -> Vec<u16> {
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
    let def = out
        .program
        .cell(cell)
        .unwrap_or_else(|| panic!("测试源码必须有 cell `{cell}`"));
    let diags = check_ownership(def);
    assert!(
        diags.iter().all(|d| d.severity == Severity::Error),
        "C4 目前只发错误级诊断，实际 {diags:?}"
    );
    diags.iter().map(|d| d.code).collect()
}

/// 一个 Cell 里五种 C4 诊断各命中一次，顺序 = 源码顺序。
///
/// 改前那一趟靠 `visited: BTreeSet<(整份状态的键, 语句号)>` 做不动点记忆，改后是
/// `idx` 单调递增的单趟；这条把"一趟之内"的顺序钉成字面顺序，防止将来有人把
/// 诊断改成按码值或按变量名排（那是 diff 里看不见的重排）。
/// 期望向量的逐条出处：`Arc::new(..)` 走 `go with` → E064；`read with(buf)` 冻结后
/// 再 `go with(buf -> ..)` → E061；`tag` 连着两次 `go with` → 第二次 E060；
/// `let z = tag.len();` 读已 move 的 `tag` → E062；`read with(n)`（`n: i64` 是 POD）→ E063。
#[test]
fn ownership_diagnostics_come_out_in_source_order() {
    let src = r#"
entry main;

cell main;
receive();
jump holder go with(3i64 -> n);
exit go with();

cell holder;
receive(buf: Vec<i64>, tag: String, n: i64);
jump s go with(Arc::new(vec![1i64]) -> h);
jump r read with(buf);
jump s go with(buf -> b2);
jump s go with(tag -> t1);
jump s go with(tag -> t2);
let z = tag.len();
jump s read with(n);
exit go with(z -> done);

cell s;
receive(any);
die;

cell r;
receive(b: Arc<Vec<i64>>);
die;
"#;
    assert_eq!(own_codes(src, "holder"), vec![64, 61, 60, 62, 63]);
}

/// 条件 `jump loop` 回滚的是"**这条语句之前**的值"，不是"把这个键删掉"。
///
/// `n` 在上一句就被 `go with` 移出（状态 Moved），本句的 `when` 与 `go with` 各自再撞一次，
/// fallthrough 回滚之后 `n` 必须**仍是 Moved**：写成"删除键"的话 `n` 就不受跟踪了，
/// 第三句 `let m = n + 1` 的读取从 E062 变成漏报（漏报的兜底只剩 rustc，而 C4 是编译门禁）。
#[test]
fn rolling_back_restores_the_state_from_before_the_statement() {
    let src = r#"
entry main;

cell main;
receive();
jump holder go with(3i64 -> n);
exit go with();

cell holder;
receive(n);
jump sink go with(n -> gone);
jump loop holder when n > 0 go with(n -> again);
let m = n + 1;
exit go with(m -> result);

cell sink;
receive(gone: i64);
die;
"#;
    // 60 = `n` 已 move 还再交出一次；62 = `when` 与 `let m` 各读了一次已 move 的 `n`
    assert_eq!(own_codes(src, "holder"), vec![62, 60, 62]);
}

/// D8 的 `Stmt::RustBlock`（块内含嵌套 DSL 语句）：块里那次 move **不外泄**到块后语句。
///
/// 外泄 = 把"只在这条分支里发生的 move"记成无条件发生，后面的合法使用就变成误报，
/// 而误报会直接拦住合法程序。改前用 `state.clone()` 出一份 scratch 再丢弃，
/// 改后用撤销日志回滚 —— 两者同解由这条钉住（嵌套两层的 `deeper` 走的是同一机制）。
#[test]
fn a_move_inside_a_nested_rust_block_does_not_leak_to_later_statements() {
    let src = r#"
entry main;

cell main;
receive();
jump holder go with(3i64 -> n);
exit go with();

cell holder;
receive(n);
if n > 0 {
    jump sink go with(n -> gone);
}
let m = n + 1;
if m > 1 {
    let deeper = m * 2;
    if deeper > 4 {
        jump sink go with(deeper -> gone);
    }
    let after_inner = deeper;
}
exit go with(m -> result);

cell sink;
receive(gone: i64);
die;
"#;
    assert_eq!(own_codes(src, "holder"), Vec::<u16>::new());
}

/// 无条件 `jump loop` 是回边：它之后的语句永不执行，C4 不在那里重复定罪。
///
/// 那种写法由 C2 的 E010 报。改前是"不往下压栈"，改后是 `break`，同解由这条钉住：
/// 若单趟改成继续往下走，`let m = n + 1` 就会多出一条 E062（`n` 已在上一句被移出）。
#[test]
fn an_unconditional_jump_loop_ends_the_forward_walk() {
    let src = r#"
entry main;

cell main;
receive();
jump holder go with(3i64 -> n);
exit go with();

cell holder;
receive(n);
jump sink go with(n -> gone);
jump loop holder;
let m = n + 1;
exit go with(m -> result);

cell sink;
receive(gone: i64);
die;
"#;
    assert_eq!(own_codes(src, "holder"), Vec::<u16>::new());
}

/// 时间上界护栏（口径与 `reach_test.rs`、`rscel-parser/tests/line_index.rs` 那两条一致）：
/// - 输入 = **一个** Cell 里 20,001 条 `let`（约 430 KB，合法 DSL、零诊断）；
/// - **改后**实测：debug 档 C4 单趟 **92 ms**（本机 12 个 Qoder 进程并发；release 档整趟
///   `rscel check` 在 16,001 条那一格是 81.5 ms、32,001 条是 121.9 ms ⇒ 每多一条语句 2.1 µs）；
/// - **改前**实测（release，整趟 `rscel check`，5 轮取最小值）：2,001 条 395.1 ms /
///   8,001 条 6,831.3 ms / 16,001 条 30,810.3 ms ⇒ 指数 2.06 / 2.17；debug 档再乘十倍以上，
///   外推到 20,001 条 ≈ **400 s**。
///
/// 阈值 2.5 s：对改后留 **27 倍**余量，对改前那个二次形状是 **160 倍**挡住。
/// 选它而不是更紧的值：这条测试跑在 debug 档，而 debug 的绝对量对并发负载敏感
/// （`docs/05`「环境坑」），紧阈值会变成偶发红；能挡住"退回整表复制 / 整表排序"就够了。
#[test]
fn a_long_cell_body_does_not_make_ownership_quadratic() {
    const BUDGET: std::time::Duration = std::time::Duration::from_millis(2500);
    let mut src = String::from("entry main;\n\ncell main;\nreceive(x);\n");
    for i in 1..=20_000usize {
        src.push_str(&format!("let a{i} = x + {i};\n"));
    }
    src.push_str("die;\n");
    let out = rscel_parser::parse_program(&src, 0);
    assert!(!out.has_errors(), "样本必须是合法 DSL");
    let def = out.program.cell("main").expect("样本必须有 main");
    let t = std::time::Instant::now();
    let diags = check_ownership(def);
    let elapsed = t.elapsed();
    assert!(diags.is_empty(), "样本应当零诊断，实际 {diags:?}");
    assert!(
        elapsed < BUDGET,
        "单个 Cell 20,001 条语句的 C4 用了 {} ms，超过 {BUDGET:?} 上界 \
         —— 所有权那一趟又回到了按语句数的二次（docs/05 P0-14）",
        elapsed.as_millis()
    );
}
