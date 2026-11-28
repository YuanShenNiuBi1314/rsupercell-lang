//! 合法程序的 C1 契约校验（任务书 §3.3 矩阵第一行）。

use rscel_check::check_program;
use rscel_check::contracts::{cell_only_dies, collect_output_keys};
use rscel_parser::parse_program;

fn run(src: &str) -> rscel_check::CheckOutcome {
    let out = parse_program(src, 0);
    assert!(!out.has_errors(), "解析失败: {:?}", out.diagnostics);
    check_program(&out.program)
}

#[test]
fn legal_program_yields_no_errors() {
    // §3.3 jump 段顺序：kind → targets → [when] → [mode] → [return] → [over]
    //                 → [concurrent_limit] → [group] → ;
    // 修复点：`when` 必须出现在 `go with` 之前。
    // 注：未引入 `jump and ... group / jump sync` —— 见 contracts_err_test 中 E035 的
    // 独立用例。本测试专注于段顺序修复与单纯 plain jump 链。
    let src = r#"
cell main;
receive();
jump a go with(7 -> x);

cell a;
receive(x);
jump b go with(x -> n);

cell b;
receive(n);
exit go with(n -> result);
"#;
    let outcome = run(src);
    let errors: Vec<_> = outcome
        .diagnostics
        .iter()
        .filter(|d| d.severity == rscel_parser::Severity::Error)
        .collect();
    assert!(errors.is_empty(), "合法程序不应有错误，实际: {:#?}", errors);
}

#[test]
fn legal_program_with_loop() {
    // §9.2 / §11.1：jump loop 实参个数 == receive 键数。
    // 修复点：扩 receive 为 2 键 (n, acc)，jump loop 实参同步为 2 个
    // （贴近开发说明 §13.4 附录 A.1 的阶乘 loop 版）。
    let src = r#"
cell main;
receive();
jump fact go with(5 -> n, 1 -> acc);

cell fact;
receive(n, acc) as (num, prev_acc);
jump loop fact when num > 1 go with((num - 1) -> n, (num * prev_acc) -> acc);
exit go with(prev_acc -> res);
"#;
    let outcome = run(src);
    let errors: Vec<_> = outcome
        .diagnostics
        .iter()
        .filter(|d| d.severity == rscel_parser::Severity::Error)
        .collect();
    assert!(errors.is_empty(), "合法 loop 程序不应有错误: {:#?}", errors);
}

/// E048（`docs/05` P1-10）的**零误报**一侧：那四种都能编、都能跑的形状必须仍然干净。
/// 逐条独立成 Cell，任何一条被误拦都会让这一格红。
#[test]
fn transfer_jumps_that_can_still_be_satisfied_are_clean() {
    // ① §6.1 / 附录 A.5 的标准形状：带 `when` 的 plain jump + `die` 兜底，本 Cell 没有 exit。
    // ② 出口存在但不带键 ⇒ `Ret_<本 Cell>` 是空结构体，那条分支交得出它。
    // ③ 无条件的 plain jump 当最后一条语句 ⇒ 本 Cell 根本没有 exit 需要走。
    // ④ `jump recurse when`（非出口）+ 带键出口 ⇒ 命中之后照样走到 exit，值由 exit 交。
    let src = r#"
cell main;
receive(val: i64);
jump a when val == 1 go with(val -> n);
jump b when val == 2 go with(val -> n);
die;

cell a;
receive(n: i64);
jump side when n > 0 go with(n -> y);
exit go with();

cell b;
receive(n: i64);
exit go with();

cell side;
receive(y: i64);
jump tail go with(y -> z);

cell tail;
receive(z: i64);
let mut got: Option<i64> = None;
jump recurse side2 when z > 0 go with(z -> q) return(r -> got) group g;
jump sync g;
exit go with(z -> v);

cell side2;
receive(q: i64);
exit go with(q -> r);
"#;
    let outcome = run(src);
    let codes: Vec<u16> = outcome
        .diagnostics
        .iter()
        .filter(|d| d.severity == rscel_parser::Severity::Error)
        .map(|d| d.code)
        .collect();
    assert!(codes.is_empty(), "①②③④ 都不该收费，实际错误码 {codes:?}");
}

/// `docs/05` P1-6 + P3 的两条新码（E049 plain 多目标 / E051 `and … over …` 多目标）
/// 只收"语义不存在"的那两格，其余多目标形状必须一字不动。
///
/// 为什么分开写三份而不是堆进一份程序：`and` 的多包 receive 会连带触发 E043/E045/W004，
/// 堆在一起就分不清红的是哪一格。
///
/// ①是 §6.4 的合法多目标（每个目标各 1 个实例，W1 = targets[0]）—— 2026-10-14 实测生成物
/// 运行输出 `x1= 17  x2= 27`，两条新码都不该碰它。
#[test]
fn multi_target_shapes_that_stay_legal_after_e049_and_e051() {
    let and_two_targets_no_over = r#"
cell main;
receive(g1.W1.s, g1.W2.s) as (x1, x2);
jump and w1, w2 go with(7i64 -> x) group g1;
jump sync g1;
exit go with();

cell w1;
receive(x: i64);
exit go with(x + 10i64 -> s);

cell w2;
receive(x: i64);
exit go with(x + 20i64 -> s);
"#;
    // ②单目标 + over：§7.1 的批量派生（`crates/rscel-gen/examples/jump_and_worker.rscel` 同款）。
    let and_one_target_with_over = r#"
cell main;
receive(g1.W1.d, g1.W2.d, g1.W3.d) as (a, b, c);
let items = [1, 2, 3];
jump and worker over items concurrent_limit=2 group g1;
jump sync g1;
exit go with();

cell worker;
receive(x: i64);
exit go with(x * 2 -> d);
"#;
    // ③plain 单目标：E049 的负例（"多目标"这一半必须真的是判据）。
    let plain_one_target = r#"
cell main;
receive();
jump a go with(1i64 -> v);

cell a;
receive(v: i64);
exit go with();
"#;
    for (name, src) in [
        ("and 多目标不带 over", and_two_targets_no_over),
        ("and 单目标带 over", and_one_target_with_over),
        ("plain 单目标", plain_one_target),
    ] {
        let outcome = run(src);
        let codes: Vec<u16> = outcome
            .diagnostics
            .iter()
            .filter(|d| d.severity == rscel_parser::Severity::Error)
            .map(|d| d.code)
            .collect();
        assert!(codes.is_empty(), "{name} 是合法形状，实际错误码 {codes:?}");
    }
}

/// **这一格的历史记录**（`docs/05` P1-16）：2026-10-14 到 2026-10-15 之间，
/// `jump recurse a, b return(v -> r) group g2;` 是 `check OK: 3 cells, 0 errors`、`build` 成功、
/// 运行只调用第一个目标（trace 里只有 `cell a`，`fn cell_b` 发射了却无人引用，实测输出 `r= 1`），
/// 与 P1-6 修前的 plain 那一格同根。当时 2026-10-13 那次裁定只点了两种写法
/// （plain 多目标 / `and … over …` 多目标），recurse 多目标**没有授权** ⇒ 批次不擅自扩面，
/// 这条测试断言的是"当前不收费"，用来防止有人在裁定之前顺手把判据扩过来。
///
/// 2026-10-16 按批次自裁定落地 **RSC-E052**（依据与 P1-6 / P3 那两条同族同口径：语义不存在 ⇒
/// 契约期拒绝，而不是让 gen 猜一种），按登记时写下的那句话**把它翻成正向断言而不是删掉** ——
/// 这一段留的是"这一格曾经放行"的记录，删了就没有人知道 52 号为什么存在。
/// 逐字实测读数（改前 / 改后两臂）在 `docs/05` P1-16 的关闭记录里。
#[test]
fn multi_target_recurse_was_pinned_legal_until_p1_16_landed_e052() {
    let src = r#"
cell main;
receive();
let mut r: Option<i64> = None;
jump recurse a, b return(v -> r) group g2;
jump sync g2;
exit go with();

cell a;
receive();
exit go with(1i64 -> v);

cell b;
receive();
exit go with(2i64 -> v);
"#;
    let outcome = run(src);
    let codes: Vec<u16> = outcome
        .diagnostics
        .iter()
        .filter(|d| d.severity == rscel_parser::Severity::Error)
        .map(|d| d.code)
        .collect();
    assert!(codes.contains(&52),
        "recurse 多目标今天由 E052 收费（P1-16 已裁定为契约期拒绝），实际 {codes:?}");
    // 三条多目标码互不吞并：这一格只该有它自己那一条，E049 的消息里印着 "plain"、
    // E051 管的是 `and … over …`，都不许出现在 recurse 上。
    assert!(!codes.contains(&49) && !codes.contains(&51),
        "E049/E051 只收 plain 与 and+over 两种写法，recurse 那一格归 E052，实际 {codes:?}");
}

/// P1-15 的反面闸门 ①：块语句里的**合法** jump 不许被新规则误伤。
/// 这一格专门钉 `find_option_let` 跟着走进块语句：别名 `r` 声明在同一条 `if` 块里，
/// 而 C1 的 recurse 规则（E036）现在会看块里那条 jump —— 只扫顶层就会对这个合法写法
/// 报"E036 别名没声明"的假错误（2026-10-15 本批实测：C1 扩面先落地、`find_option_let`
/// 后落地的那一步就是这么红的）。
#[test]
fn nested_recurse_with_a_block_local_option_alias_is_clean() {
    let src = r#"
cell main;
receive();
if true {
  let mut r: Option<i64> = None;
  jump recurse w go with(1i64 -> x) return(a -> r) group g1;
  jump sync g1;
  out(r);
}
die;

cell w;
receive(x: i64);
let a = x + 4i64;
exit go with(a -> a);
"#;
    let outcome = run(src);
    let bad: Vec<String> = outcome
        .diagnostics
        .iter()
        .map(|d| format!("RSC-E{:03}/W{:03} {}", d.code, d.code, d.message))
        .collect();
    assert!(bad.is_empty(), "合法嵌套 recurse 不该有任何诊断，实际: {bad:?}");
}

/// P1-15 的反面闸门 ②：块里的 plain / and 合法形状（目标存在、键集齐）不得新增诊断。
/// `jump and` 不带 `over` 时多目标本来就合法（§6.4），这一格同时钉住"扩面没有把
/// E049/E051 的判据顺手扩到 and 不带 over 上"。
#[test]
fn legal_nested_plain_and_and_multi_target_jumps_stay_clean() {
    let plain_in_block = r#"
cell main;
receive();
let items: Vec<i64> = (1..=3i64).collect();
if items.len() > 0 { jump side go with(1i64 -> y); }
die;

cell side;
receive(y: i64);
exit go with();
"#;
    let outcome = run(plain_in_block);
    assert!(
        outcome.diagnostics.iter().all(|d| d.severity != rscel_parser::Severity::Error),
        "块里的合法 plain jump 不该报错: {:?}",
        outcome.diagnostics
    );

    let multi_target_and_without_over = r#"
cell main;
receive();
let items: Vec<i64> = (1..=3i64).collect();
if items.len() > 0 { jump and a, b go with(1i64 -> n); }
die;

cell a;
receive(n: i64);
exit go with();

cell b;
receive(n: i64);
exit go with();
"#;
    let outcome = run(multi_target_and_without_over);
    let errs: Vec<u16> = outcome
        .diagnostics
        .iter()
        .filter(|d| d.severity == rscel_parser::Severity::Error)
        .map(|d| d.code)
        .collect();
    assert!(errs.is_empty(), "and 不带 over 的多目标本来就合法，实际 {errs:?}");
}

/// P1-18 复现 A 的反面闸门 ①：**创建者在顶层、`jump sync` 在块里** ⇒ 零诊断。
/// gen 在这一格本来就能交出可运行的代码（2026-10-15 实测
/// `target/scratch/batch-p118/n5b_block_sync_of_top_group.rscel`：子实例真跑了、trace 打出
/// `group g1 done … @ 8:12`，行号就是块里那条 sync），所以作用域判据不许把它误伤成 E035。
#[test]
fn nested_sync_of_a_top_level_group_is_clean() {
    let src = r#"
cell main;
receive();
let items: Vec<i64> = (1..=3i64).collect();
let n = 3i64;
jump and w over items concurrent_limit = 2 group g1;
if n > 0 { jump sync g1; }
exit go with();

cell w;
receive(x: i64);
exit go with(x -> A);
"#;
    let outcome = run(src);
    let errs: Vec<u16> = outcome
        .diagnostics
        .iter()
        .filter(|d| d.severity == rscel_parser::Severity::Error)
        .map(|d| d.code)
        .collect();
    assert!(errs.is_empty(), "顶层创建的 group 在块里 sync 是合法形状，实际 {errs:?}");
}

/// P1-18 复现 A 的反面闸门 ②：**创建者与 `jump sync` 都在同一个块里** ⇒ 契约期零诊断。
/// 组句柄活在那一层块的局部作用域里，sync 也在那一层，两者匹配；把它判成"未在本 Cell 创建"
/// 就是往合法程序上盖假错误（与 `docs/05` P1-15 那批的 E036 假错误同一个形状）。
///
/// 登记时这一格还欠 **gen 那一半**（`group_layout` 只看顶层创建者 ⇒ `build` 退 0 而子实例
/// 一次都没跑，实测 `n9_block_creator_block_sync.rscel` 的 trace 只有 `group g1 derive`、
/// 没有 `done`）—— 那一半已随 `b560cb5` 落地，本条与下一条一起把它钉回正面断言。
#[test]
fn nested_sync_with_its_creator_in_the_same_block_is_clean() {
    let src = r#"
cell main;
receive();
let items: Vec<i64> = (1..=3i64).collect();
let n = 3i64;
if n > 0 { jump and w over items concurrent_limit = 2 group g1; jump sync g1; }
out("done");
exit go with();

cell w;
receive(x: i64);
exit go with(x -> A);
"#;
    let outcome = run(src);
    let errs: Vec<u16> = outcome
        .diagnostics
        .iter()
        .filter(|d| d.severity == rscel_parser::Severity::Error)
        .map(|d| d.code)
        .collect();
    assert!(errs.is_empty(), "同块创建 + 同块 sync 是合法形状，实际 {errs:?}");
}

/// `docs/05` P1-20（2026-10-16 批次自裁定：§3.5.2 块语句**就是** group 与多包 receive
/// 别名的绑定作用域）：**组创建者、`jump sync`、别名读三条都在同一个块里** ⇒ 契约期零诊断。
/// 关键是那个多包键**没写注解** —— 类型只能从块里那条 `jump and … group g1` 的目标 Cell
/// 推出来（gen 的 `multi_pkg_types` 改前只扫顶层，这一格会落到 D2 那句"推不出就要求注解"）。
/// 改前实测（样例 `target/scratch/batch-p120/n8_block_alias_unannot.rscel`，HEAD 臂二进制
/// `0f7fd385e4…`）：`RSC-E044: 包名 \`g1.W1\` 不是本 Cell 任何 group 的合法槽位 …
/// 本 Cell 创建的 group = []`、`check: 2 cells, 1 errors` 退 **1**；而同一形状把三条 jump/sync
/// 搬到顶层（`p20_toplevel_alias.rscel`）改前改后都是 `check OK` + 跑出 `A= 2`。
#[test]
fn unannotated_multi_pkg_receive_bound_at_a_block_level_sync_is_clean() {
    let src = r#"
cell main;
receive(g1.W1.A) as (a);
let items: Vec<i64> = (1..=3i64).collect();
let n = items.len();
if n > 0 { jump and w over items concurrent_limit = 2 group g1; jump sync g1; out("A=", a); }
exit go with();

cell w;
receive(x: i64);
let v = x + 1i64;
exit go with(v -> A);
"#;
    let outcome = run(src);
    let diags: Vec<String> = outcome
        .diagnostics
        .iter()
        .filter(|d| d.severity == rscel_parser::Severity::Error)
        .map(|d| format!("RSC-E{:03}: {}", d.code, d.message))
        .collect();
    assert!(diags.is_empty(), "块里创建的组、块里 sync、块里读别名是合法形状，实际 {diags:?}");
}

/// 同一族的另一格：**创建者在顶层、sync 与别名读都在块里** ⇒ 契约期零诊断。
/// 这一格改前也是干净的（第 1 步的 `groups_created` 看得见顶层那条创建者），本条钉的是
/// 扩面没有把它反向弄坏 —— 作用域判据只往里看，不看兄弟块。
#[test]
fn multi_pkg_receive_read_inside_a_block_of_a_top_level_group_is_clean() {
    let src = r#"
cell main;
receive(g1.W1.A) as (a);
let items: Vec<i64> = (1..=3i64).collect();
let n = 3i64;
jump and w over items concurrent_limit = 2 group g1;
if n > 0 { jump sync g1; out("A=", a); }
exit go with();

cell w;
receive(x: i64);
let v = x + 1i64;
exit go with(v -> A);
"#;
    let outcome = run(src);
    let errs: Vec<u16> = outcome
        .diagnostics
        .iter()
        .filter(|d| d.severity == rscel_parser::Severity::Error)
        .map(|d| d.code)
        .collect();
    assert!(errs.is_empty(), "顶层创建 + 块里 sync/读别名是合法形状，实际 {errs:?}");
}

// ---------------------------------------------------------------------------
// RSC-E053 的反面闸门（`docs/05` P1-21，2026-10-16）
//
// E053 的判据是"引用点必须在别名绑定的作用域里"，而**误报会拦住合法程序**（比漏报更坏：
// 漏报那一侧还有 rustc + 反映射兜住）。下面三格是逐字对着 gen 的发射层次挑出来的合法形状，
// 每一格今天都能真编得过、跑得出值（改前臂 `e4d9fa6956…` 与改后臂 `8526743067…` 的
// `build`/运行读数逐字相同：`A= 2` 与 `x= 2  y= 4`，样例 `target/scratch/batch-p121/n2/n5/n8`）。
// ---------------------------------------------------------------------------

/// 创建者、sync、别名读三条都在同一层块里 ⇒ 契约期零诊断（这条是 P1-20 裁定的正面）。
#[test]
fn creator_sync_and_alias_read_in_one_block_is_clean() {
    let src = r#"
cell main;
receive(g1.W1.A) as (a);
let items: Vec<i64> = (1..=3i64).collect();
let n = 3i64;
if n > 0 { jump and w over items concurrent_limit = 2 group g1; jump sync g1; out("A=", a); }
exit go with();

cell w;
receive(x: i64);
let v = x + 1i64;
exit go with(v -> A);
"#;
    let errs: Vec<u16> = run(src)
        .diagnostics
        .iter()
        .filter(|d| d.severity == rscel_parser::Severity::Error)
        .map(|d| d.code)
        .collect();
    assert!(errs.is_empty(), "同块内\"先 sync 后读\"是最普通的合法形状，实际 {errs:?}");
}

/// 两条兄弟块各创建一个同名 group、各自 sync、各自读别名 ⇒ 两块互不干扰，都不许报。
/// 这一格钉的是"绑定作用域取并集"没有放宽成整份 body，也没有紧成"一个别名只许绑一次"。
#[test]
fn two_sibling_blocks_each_binding_and_reading_their_own_alias_are_clean() {
    let src = r#"
cell main;
receive(g1.W1.A) as (a);
let items_a: Vec<i64> = vec![1i64, 2i64];
let items_b: Vec<i64> = vec![3i64, 4i64];
let n = 3i64;
if n > 0 { jump and w over items_a concurrent_limit = 2 group g1; jump sync g1; out("x=", a); }
if n > 1 { jump and w over items_b concurrent_limit = 2 group g1; jump sync g1; out("y=", a); }
exit go with();

cell w;
receive(x: i64);
let v = x + 1i64;
exit go with(v -> A);
"#;
    let errs: Vec<u16> = run(src)
        .diagnostics
        .iter()
        .filter(|d| d.severity == rscel_parser::Severity::Error)
        .map(|d| d.code)
        .collect();
    assert!(errs.is_empty(), "两个块各自绑定、各自引用是合法的，实际 {errs:?}");
}

/// 引用在**更深一层**的块里，但那条块语句整体排在 sync 之后 ⇒ 词法作用域往里穿透，看得见。
/// 这一格是 E053 最容易误伤的方向（把"同一层"读成"紧跟一条"），所以单独钉住。
#[test]
fn alias_read_deeper_inside_a_block_that_follows_the_sync_is_clean() {
    let src = r#"
cell main;
receive(g1.W1.A) as (a);
let items: Vec<i64> = (1..=3i64).collect();
let n = 3i64;
if n > 0 { jump and w over items concurrent_limit = 2 group g1; jump sync g1; if n > 1 { out("A=", a); } }
exit go with();

cell w;
receive(x: i64);
let v = x + 1i64;
exit go with(v -> A);
"#;
    let errs: Vec<u16> = run(src)
        .diagnostics
        .iter()
        .filter(|d| d.severity == rscel_parser::Severity::Error)
        .map(|d| d.code)
        .collect();
    assert!(errs.is_empty(), "作用域判据要往里穿透（sync 之后的块语句体里读别名是合法的），实际 {errs:?}");
}

#[test]
fn block_expression_closure_param_shadowing_the_alias_is_clean() {
    let src = r#"
cell main;
receive(g1.W1.A) as (a);
let items: Vec<i64> = vec![1i64, 2i64];
let n = 3i64;
if n > 0 { jump and w over items concurrent_limit = 2 group g1; jump sync g1; }
let z = { |a| a + 1i64 }(2i64);
out("z=", z);
exit go with();

cell w;
receive(x: i64);
let v = x + 1i64;
exit go with(v -> A);
"#;
    let errs: Vec<u16> = run(src)
        .diagnostics
        .iter()
        .filter(|d| d.severity == rscel_parser::Severity::Error)
        .map(|d| d.code)
        .collect();
    assert!(errs.is_empty(), "块表达式里的闭包形参遮蔽别名，实际 {errs:?}");
}

#[test]
fn alias_read_inside_a_block_expression_after_the_sync_is_clean() {
    let src = r#"
cell main;
receive(g1.W1.A) as (a);
let items: Vec<i64> = vec![1i64, 2i64];
let n = 3i64;
if n > 0 { jump and w over items concurrent_limit = 2 group g1; jump sync g1; out("z=", { a + 1i64 }); }
exit go with();

cell w;
receive(x: i64);
let v = x + 1i64;
exit go with(v -> A);
"#;
    let errs: Vec<u16> = run(src)
        .diagnostics
        .iter()
        .filter(|d| d.severity == rscel_parser::Severity::Error)
        .map(|d| d.code)
        .collect();
    assert!(errs.is_empty(), "同块内 sync 之后的块表达式读别名是合法的，实际 {errs:?}");
}

#[test]
fn match_pattern_binding_shadowing_the_alias_is_clean() {
    let src = r#"
cell main;
receive(g1.W1.A) as (a);
let items: Vec<i64> = vec![1i64, 2i64];
let n = 3i64;
if n > 0 { jump and w over items concurrent_limit = 2 group g1; jump sync g1; }
let z = match n { a if a > 0 => a + 1i64, _ => 0i64 };
out("z=", z);
exit go with();

cell w;
receive(x: i64);
let v = x + 1i64;
exit go with(v -> A);
"#;
    let errs: Vec<u16> = run(src)
        .diagnostics
        .iter()
        .filter(|d| d.severity == rscel_parser::Severity::Error)
        .map(|d| d.code)
        .collect();
    assert!(errs.is_empty(), "match 模式绑定遮蔽别名，守卫和臂体读的都是绑定，实际 {errs:?}");
}

#[test]
fn match_arm_block_binding_stays_local() {
    let src = r#"
cell main;
receive(g1.W1.A) as (a);
let items: Vec<i64> = vec![1i64, 2i64];
let n = 3i64;
if n > 0 { jump and w over items concurrent_limit = 2 group g1; jump sync g1; }
let z = match n { _ => { let local = 1i64; local + 1i64 } };
out("z=", z);
exit go with();

cell w;
receive(x: i64);
let v = x + 1i64;
exit go with(v -> A);
"#;
    let errs: Vec<u16> = run(src)
        .diagnostics
        .iter()
        .filter(|d| d.severity == rscel_parser::Severity::Error)
        .map(|d| d.code)
        .collect();
    assert!(errs.is_empty(), "臂块里的普通 let 绑定是合法形状，实际 {errs:?}");
}

/// P1-25 ① 的反面闸门（一）：闭包**形参**与别名同名 ⇒ 体里读的是形参，不是别名 ⇒ 不许报。
/// 这一格钉的是新识别"只放读取进来、不把绑定算进来"：把形参表里的名字当引用，
/// 就会拦住下面这种最常见的合法写法（改前臂 `74ef091e…` 与改后臂都退 0、跑出 `sum= 13`）。
#[test]
fn closure_param_shadowing_the_alias_is_clean() {
    let src = r#"
cell main;
receive(g1.W1.A) as (a);
let items: Vec<i64> = vec![1i64, 2i64];
let once: Vec<i64> = vec![5i64, 6i64];
let n = 3i64;
if n > 0 { jump and w over items concurrent_limit = 2 group g1; jump sync g1; }
let sum = once.iter().map(|a| a + 1i64).sum::<i64>();
out("sum=", sum);
exit go with();

cell w;
receive(x: i64);
let v = x + 1i64;
exit go with(v -> A);
"#;
    let errs: Vec<u16> = run(src)
        .diagnostics
        .iter()
        .filter(|d| d.severity == rscel_parser::Severity::Error)
        .map(|d| d.code)
        .collect();
    assert!(
        errs.is_empty(),
        "`|a| a + 1i64` 读的是形参 `a`（遮蔽外层），不是那个块里绑定的别名，实际 {errs:?}"
    );
}

/// P1-25 ① 的反面闸门（二）：闭包体在**绑定作用域里**读别名 ⇒ 合法，不许报。
/// 这一格钉的是"补上读取识别"没有顺手把作用域判据收紧（改前臂与改后臂都退 0、跑出 `sum= 15`）。
#[test]
fn alias_read_inside_a_closure_after_the_sync_in_the_same_block_is_clean() {
    let src = r#"
cell main;
receive(g1.W1.A) as (a);
let items: Vec<i64> = vec![1i64, 2i64];
let once: Vec<i64> = vec![5i64, 6i64];
let n = 3i64;
if n > 0 { jump and w over items concurrent_limit = 2 group g1; jump sync g1; let sum = once.iter().map(|q| a + q).sum::<i64>(); out("sum=", sum); }
exit go with();

cell w;
receive(x: i64);
let v = x + 1i64;
exit go with(v -> A);
"#;
    let errs: Vec<u16> = run(src)
        .diagnostics
        .iter()
        .filter(|d| d.severity == rscel_parser::Severity::Error)
        .map(|d| d.code)
        .collect();
    assert!(
        errs.is_empty(),
        "同块内 sync 之后的闭包体读别名是合法的（只是那句读取今天才刚被认出来），实际 {errs:?}"
    );
}

// ---------------------------------------------------------------------------
// E053 第二拼法（点号全路径）的反面闸门（`docs/05` P1-36，2026-10-19）
//
// 新识别只许把 **gen 真会整串换掉**的那一串算成读取。词法走法逐字对着 `rscel-gen` 的
// `rewrite` / `longest_path_hit`：注释与各类字面量整体跳过、只在标识符 token 起点试匹配、
// 起点前（跳过空白）是 `.` 就不试、段与段之间不跨空白、命中取最长前缀。
// 下面每一格都是"gen 不动它"的形状 ⇒ 契约期也不许动它；误报会拦住合法程序，而漏报那一侧
// 还有 rustc + 反映射兜住（与 `ownership.rs` 模块文档、`push_block_ref_sites` 里那两句
// "宁可漏报"同口径）。
// ---------------------------------------------------------------------------

/// 只取错误码集合：下面几格程序本身编不过（`ret` 那种标识符是故意留空的），
/// 判据要的只是"新识别没把非读取算进来" ⇒ 按码断言，不按"零诊断"断言。
fn error_codes(src: &str) -> Vec<u16> {
    run(src)
        .diagnostics
        .iter()
        .filter(|d| d.severity == rscel_parser::Severity::Error)
        .map(|d| d.code)
        .collect()
}

/// 正面那一半（新识别的对照组）：点号读法排在**同块那条 sync 之后** ⇒ 零诊断。
/// 这一格改前改后**逐字相同**（P1-22 落地后它本来就能编过、跑出 `A= 2`，
/// 见 `crates/rscel-gen/tests/gen_smoke.rs` 与 `cli_smoke` 那两条），它钉的是
/// "越界"判据没被写成"点号读法一律不许"。
#[test]
fn dotted_read_after_the_sync_in_the_same_block_is_clean() {
    let src = r#"
cell main;
receive(g1.W1.A);
let items: Vec<i64> = (1..=3i64).collect();
let n = 3i64;
if n > 0 { jump and w over items concurrent_limit = 2 group g1; jump sync g1; out("A=", g1.W1.A); }
exit go with();

cell w;
receive(x: i64);
let v = x + 1i64;
exit go with(v -> A);
"#;
    let errs = error_codes(src);
    assert!(
        errs.is_empty(),
        "同块内\"先 sync 后点号读\"是 §6.5 承诺的合法写法，实际 {errs:?}"
    );
}

/// **反面闸门 ①**（P1-36 明写要钉的那一格）：别名恰好叫 `A`，而文本里那个 `A` 排在 `.` 之后
/// ——那是真 Rust 的字段访问，不是槽位读取。gen 的 `rewrite` 对它就判不命中（改了 gen 那一半
/// 才编得过，见 `docs/05` P1-22），所以契约期也必须只当没看见。
#[test]
fn field_access_named_like_the_alias_is_not_a_dotted_read() {
    let src = r#"
cell main;
receive(g1.W1.A);
let items: Vec<i64> = (1..=3i64).collect();
let n = 3i64;
if n > 0 { jump and w over items concurrent_limit = 2 group g1; jump sync g1; }
let total = ret.A + 1i64;
out("total=", total);
exit go with();

cell w;
receive(x: i64);
let v = x + 1i64;
exit go with(v -> A);
"#;
    let errs = error_codes(src);
    assert!(
        !errs.contains(&53),
        "`ret.A` 的 `A` 是字段名，与 `g1.W1.A` 那个末段同字纯属巧合（识别末段就会拦住合法程序），实际 {errs:?}"
    );
}

/// **反面闸门 ②**（P1-36 明写要钉的第二格）：`g1 . W1 . A` 带空格的写法**不是**点号读法
/// ——P1-22 明写"段与段之间不跨空白"，gen 原样透传（rustc 会报 `g1` 未定义，那是另一码事）。
/// 这一格钉的是新识别没有写成"按 `.` 切一刀去空格再比"。
#[test]
fn a_dotted_path_spaced_across_the_dots_is_not_a_dotted_read() {
    let src = r#"
cell main;
receive(g1.W1.A);
let items: Vec<i64> = (1..=3i64).collect();
let n = 3i64;
if n > 0 { jump and w over items concurrent_limit = 2 group g1; jump sync g1; }
out("A=", g1 . W1 . A);
exit go with();

cell w;
receive(x: i64);
let v = x + 1i64;
exit go with(v -> A);
"#;
    let errs = error_codes(src);
    assert!(
        !errs.contains(&53),
        "带空格的三段在 gen 那里根本不构成一条路径，契约期不许凭空把它认成读法，实际 {errs:?}"
    );
}

/// **反面闸门 ③**：路径头部是别的值（`rec.g1.W1.A` 要的是 `rec` 的字段）⇒ gen 的
/// `longest_path_hit` 有一句"起点排在 `.` 之后一律判不命中"，这里必须同一条。
/// 少了那句，任何带 `g1.W1.A` 字段的真实结构体都会被拦住。
#[test]
fn a_dotted_path_reached_through_another_value_is_not_a_dotted_read() {
    let src = r#"
cell main;
receive(g1.W1.A);
let items: Vec<i64> = (1..=3i64).collect();
let n = 3i64;
if n > 0 { jump and w over items concurrent_limit = 2 group g1; jump sync g1; }
out("A=", rec.g1.W1.A);
exit go with();

cell w;
receive(x: i64);
let v = x + 1i64;
exit go with(v -> A);
"#;
    let errs = error_codes(src);
    assert!(
        !errs.contains(&53),
        "`rec.g1.W1.A` 整条是 `rec` 的字段链，gen 不换它 ⇒ E053 也不认它是读取，实际 {errs:?}"
    );
}

/// **反面闸门 ④**：全路径出现在**字符串字面量与注释**里 ⇒ 不是读取。gen 的 `rewrite` 从 P1-4
/// 起就整体透传这些词法单元（`out("g1.W1.A", …)` 里的引号内容是给用户看的文本）。
#[test]
fn a_dotted_path_inside_a_string_or_comment_is_not_a_dotted_read() {
    let src = r#"
cell main;
receive(g1.W1.A);
let items: Vec<i64> = (1..=3i64).collect();
let n = 3i64;
if n > 0 { jump and w over items concurrent_limit = 2 group g1; jump sync g1; }
let label = "g1.W1.A";
// g1.W1.A 这一行只是说明
out(label, 1i64);
exit go with();

cell w;
receive(x: i64);
let v = x + 1i64;
exit go with(v -> A);
"#;
    let errs = error_codes(src);
    assert!(
        !errs.contains(&53),
        "引号里与注释里的点号全路径都不参与重写，把它们算成读取就是自造误报，实际 {errs:?}"
    );
}

// ---------------------------------------------------------------------------
// `docs/05` P1-24（2026-10-19 批次裁定）：§3.5.2 块语句里那条 `exit go with` 的**键集**。
//
// gen 对块语句是递归发射的（`emit_stmt` 里 `Stmt::Exit` 那一支照样写
// `return Some(Ret_<名> { 键: 实参 })`），而改前两侧键集都只扫顶层 ⇒ 字段表少一个键：
// `{ exit go with(9i64 -> v); }` 收尾的合法程序拿到的是 rustc
// `E0560: struct `RetMain` has no field named `v``（实测 `check` 退 0、`build` 退 2）；
// 父侧按多包 receive 读它那一格更早就被拦住 —— 改前实测
// `RSC-E044: 键 `v` 不在子 Cell `w` 的输出契约中 …… 子 Cell `w` 输出键集 = []` 退 **1**（拒真）。
// 裁定（键集 = 全递归并集；终止性判据一字不动）与依据写在 docs/05 那条的关闭记录里。
// ---------------------------------------------------------------------------

/// 复现那一格的**契约侧**：子 Cell 的出口只写在无块头的块里（以出口收尾 ⇒ 整块就是出口，§3.7），
/// 父侧按多包 receive 读它 ⇒ 零诊断。
#[test]
fn a_keyed_exit_in_a_headless_tail_block_is_part_of_the_output_contract() {
    let src = r#"
cell main;
receive(g1.W1.v) as (got);
let items: Vec<i64> = vec![1i64, 2i64];
jump and w over items concurrent_limit = 2 group g1;
jump sync g1;
out("got=", got);
exit go with();

cell w;
receive(x: i64);
let y = x + 1i64;
{ exit go with(y -> v); }
"#;
    let errs = error_codes(src);
    assert!(errs.is_empty(), "块里那条 exit 的键必须进输出契约，实际 {errs:?}");
}

/// 递归而不是只多认一层：`{ { exit go with(y -> v); } }` 那份键照样要进契约
/// （`collect_block_exits` 与 gen 的 `walk_block` 共用同一条"逐层下钻"形状）。
#[test]
fn exit_keys_collect_from_a_nested_block() {
    let src = r#"
cell main;
receive(g1.W1.v) as (got);
let items: Vec<i64> = vec![1i64, 2i64];
jump and w over items concurrent_limit = 2 group g1;
jump sync g1;
out("got=", got);
exit go with();

cell w;
receive(x: i64);
let y = x + 1i64;
{ { exit go with(y -> v); } }
"#;
    let errs = error_codes(src);
    assert!(errs.is_empty(), "嵌套块里那条 exit 的键也要进契约，实际 {errs:?}");
}

/// **反面闸门**（合法程序不许变红）：块里那条与顶层那条交**同一个键** ⇒ 今天就编得过、
/// 跑得动（实测两臂 `check` 退 0 / `build` 退 0 且退出码与输出逐字相同）。
/// 键集并集在这一格里两侧都是 `{v}`，放宽扫描面不改变它。
#[test]
fn a_block_exit_sharing_the_toplevel_key_stays_legal() {
    let src = r#"
cell main;
receive();
let n = 1i64;
if n > 0 { exit go with(9i64 -> v); }
out("n=", n);
exit go with(7i64 -> v);
"#;
    let errs = error_codes(src);
    assert!(errs.is_empty(), "两臂同键的写法本来就合法，实际 {errs:?}");
}

/// 键集那一问与"本 Cell 有没有 `exit`"那一问读的是**同一张表**：只在块里 `exit` 的 Cell，
/// 两问必须同时改口。只放宽 `collect_output_keys` 而漏掉 `cell_only_dies`，这个 Cell 就会
/// 同时读成"输出键集 = {v}"和"只能 die"—— 而 S3（子实例 die 时父侧缺键 ⇒ 契约期静态拒绝）
/// 吃的正是后一问。这一格是 `only_dies` 唯一的可观察面（`check_program` 的输出里没有它）。
#[test]
fn output_keys_and_only_dies_agree_on_a_block_only_exit() {
    let src = r#"
cell main;
receive();
let n = 1i64;
out("n=", n);
{ exit go with(9i64 -> v); }
"#;
    let out = parse_program(src, 0);
    assert!(!out.has_errors(), "解析失败: {:?}", out.diagnostics);
    let cell = out.program.cells().next().expect("本样例应有一个 Cell");
    assert_eq!(
        collect_output_keys(cell),
        vec!["v".to_string()],
        "块里那条 exit 的键要进输出契约"
    );
    assert!(
        !cell_only_dies(cell),
        "块里那条 exit 也是 exit：本 Cell 不许读成「只能 die」（S3 读的就是这一问）"
    );
}

#[test]
fn output_keys_include_exit_before_dead_code_in_a_headless_block() {
    let src = r#"
cell main;
receive();
{ exit go with(9i64 -> v);
out(2i64); }
"#;
    let out = parse_program(src, 0);
    assert!(!out.has_errors(), "解析失败: {:?}", out.diagnostics);
    let cell = out.program.cells().next().expect("本样例应有一个 Cell");
    assert_eq!(collect_output_keys(cell), vec!["v".to_string()]);
    assert!(!cell_only_dies(cell));
    assert!(check_program(&out.program).diagnostics.iter().any(|d| {
        d.severity == rscel_parser::Severity::Error
            && d.code == 10
            && d.message.contains("出口语句（第 1 条）之后还有语句")
    }));
}

// ---------------------------------------------------------------------------
// `docs/05` P1-37 ⇒ **RSC-E055** 的反面：键集相同的两条出口是合法形状（改前改后都能编能跑）。
// 这两格钉的是"新判据不许把 P1-24 刚放行的形状又收回去"——P1-24 认的是"块里那条 exit 的键
// 进字段表"，如果 E055 写成"一个 Cell 只许有一条出口"，s10 那一格就从退 0 变退 1。
// ---------------------------------------------------------------------------

fn no_errors(src: &str) {
    let outcome = run(src);
    let errors: Vec<_> = outcome
        .diagnostics
        .iter()
        .filter(|d| d.severity == rscel_parser::Severity::Error)
        .collect();
    assert!(errors.is_empty(), "合法程序不应有错误，实际: {:#?}", errors);
}

/// P1-24 的 s10 那一格（块里 `{ exit go with(… -> v); }` + 顶层 `exit go with(… -> v)`）：
/// 键集逐字相同 ⇒ 并集就是它自己 ⇒ 没有 E055，也没有别的。
#[test]
fn a_block_exit_and_a_toplevel_exit_sharing_one_key_set_is_legal() {
    no_errors(
        r#"cell main;
receive();
let n = 1i64;
if n > 0 { exit go with(9i64 -> v); }
out("n=", n);
exit go with(7i64 -> v);
"#,
    );
}

/// 三条出口、两层嵌套、键集都相同 ⇒ 仍然合法。这一格挡住的是"只比前两条"或"只比顶层那条"
/// 那种实现：并集比较必须走完整张递归扫描表。
#[test]
fn three_exits_across_two_block_levels_with_one_key_set_is_legal() {
    no_errors(
        r#"cell main;
receive();
let n = 1i64;
if n > 0 {
    if n > 0 { exit go with(1i64 -> v, 2i64 -> w); }
    out("n=", n);
    exit go with(3i64 -> v, 4i64 -> w);
}
out("n=", n);
exit go with(5i64 -> v, 6i64 -> w);
"#,
    );
}
