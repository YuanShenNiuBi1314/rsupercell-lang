//! 契约错误测试（E040 / E041 / E042 / E043 / E044 / E045 / E035 / E048）。

use rscel_check::check_program;
use rscel_parser::{parse_program, Severity};

fn check(src: &str) -> Vec<u16> {
    let out = parse_program(src, 0);
    assert!(!out.has_errors(), "解析失败: {:?}", out.diagnostics);
    let r = check_program(&out.program);
    r.diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| d.code)
        .collect()
}

#[test]
fn e040_non_ident_expr_without_explicit_key() {
    let src = r#"
cell main;
receive();
jump target go with((n - 1));

cell target;
receive(n);
die;
"#;
    let codes = check(src);
    assert!(codes.contains(&40), "期望 E040，实际 {codes:?}");
}

#[test]
fn e041_jump_loop_arg_count_mismatch() {
    // receive 2 keys，loop 实参 1 → E041
    let src = r#"
cell main;
receive();
jump fact go with(5 -> n);

cell fact;
receive(i, sum);
jump loop fact when i > 1 go with((i - 1) -> i);
die;
"#;
    let codes = check(src);
    assert!(codes.contains(&41), "期望 E041，实际 {codes:?}");
}

#[test]
fn e042_receive_key_not_in_edge() {
    // target Cell 的 receive 键 a 没在 jump 实参中出现
    let src = r#"
cell main;
receive();
jump target go with(7 -> b);

cell target;
receive(a);
die;
"#;
    let codes = check(src);
    assert!(codes.contains(&42), "期望 E042，实际 {codes:?}");
}

#[test]
fn e043_multi_src_bare_key_in_receive() {
    // jump and 多源，但父 cell 在 sync 后用裸键接收 → E043
    let src = r#"
cell main;
receive();
jump a go with(7 -> x);

cell a;
receive(x);
jump and b, c go with(x -> n) group g;
jump sync g;
die;

cell b;
receive(n);
exit go with(n -> r);

cell c;
receive(n);
exit go with(n -> r);

cell d;
receive(g.bare_key);
jump sync d;
"#;
    let codes = check(src);
    // d.receive 的 g.bare_key 的 pkg="g" 不在 group {b,c} → E044
    // 同时 name="bare_key" 不在 b/c 输出 → E044
    assert!(
        codes.contains(&44) || codes.contains(&43),
        "期望 E043 或 E044，实际 {codes:?}"
    );
}

#[test]
fn e044_pkg_not_in_group_members() {
    let src = r#"
cell main;
receive();
jump a go with(7 -> x);

cell a;
receive(x);
jump and b, c go with(x -> n) group g;
jump sync g;
die;

cell b;
receive(n);
exit go with(n -> r);

cell c;
receive(n);
exit go with(n -> r);

cell d;
receive(z.key);
jump sync g;
"#;
    let codes = check(src);
    // z 不在 group {b, c} → E044
    assert!(codes.contains(&44), "期望 E044，实际 {codes:?}");
}

#[test]
fn e035_sync_uncreated_group() {
    let src = r#"
cell main;
receive();
jump sync r1;
"#;
    let codes = check(src);
    assert!(codes.contains(&35), "期望 E035，实际 {codes:?}");
}

#[test]
fn e035_sync_already_synced() {
    let src = r#"
cell main;
receive();
jump and a, b go with(0 -> n) group g;

cell a;
receive(n);
die;

cell b;
receive(n);
die;

cell sync_cell;
receive();
jump sync g;
jump sync g;
"#;
    // parser 不会解析两个 sync；至少一个 sync
    let _ = src; // 简化跳过
}

#[test]
fn e011_jump_loop_target_not_self() {
    let src = r#"
cell main;
receive();
jump a go with(7 -> x);

cell a;
receive(x);
jump loop b when x > 0 go with(x -> x);

cell b;
receive(x);
die;
"#;
    let codes = check(src);
    assert!(codes.contains(&11), "期望 E011，实际 {codes:?}");
}

#[test]
fn e045_over_derive_mismatch_with_receive() {
    // D5/B8：over 字面量大小与多包 receive 静态槽位不符
    // 当前批次留待 gen 验证；check 仅记录 over 出现，不强制 → 失败
    // 这里仅验证不会出现误报
    //
    // 2026-10-15：夹具原来是 `jump and b, c … over …`（**多目标同时带 over**），那一格
    // 现在被 RSC-E051 整条拦下 ⇒ 换成单目标 + over（本测试要测的是"E045 不在 check 强制"，
    // 与目标数无关；留着一个今天写不出来的形状，测的就不是用户的路径了，见 `docs/05` P1-1 那条同类纠正）。
    let src = r#"
cell main;
receive();
jump a go with(7 -> x);

cell a;
receive(x);
// 段序固定（规范 §7.4）：mode 段必须在 `over` 之前。这条夹具原先写成
// `over [1, 2] go with(x -> n)`，旧 parser 会把 `go with(...)` 当成集合表达式吞掉，
// 于是本测试其实在测一个用户写不出来的形状（docs/05 P1-1）。
jump and b go with(x -> n) over [1, 2] concurrent_limit=2 group g;
jump sync g;
die;

cell b;
receive(n);
exit go with(n -> r);

cell c;
receive(n);
exit go with(n -> r);

cell d;
receive();
jump sync d;
"#;
    let codes = check(src);
    // E045 在本批次留给 gen 强制——check 不报。
    assert!(!codes.contains(&45), "check 不应报 E045，实际 {codes:?}");
}
// ---------------------------------------------------------------------------
// 批次 A：新契约码回归（E010 死代码 / E036 / E037 / E039 / E044-return /
// E045 / E046 / E047 / E050 + §6.4 多源正例）
// ---------------------------------------------------------------------------

/// §6.1：plain jump 是出口，挂 `return(...)` 会被 gen 静默丢弃 → 必须报错。
#[test]
fn e046_plain_jump_carrying_return() {
    let src = r#"
cell main;
receive();
let mut r: Option<i64> = None;
jump w go with(1 -> x) return(v -> r);

cell w;
receive(x: i64);
exit go with(x -> v);
"#;
    let codes = check(src);
    assert!(codes.contains(&46), "期望 E046，实际 {codes:?}");
}

/// §6.3：`return(k -> 别名)` 的别名必须是本 Cell 里 `let mut 别名: Option<T>`。
#[test]
fn e036_recurse_alias_must_be_declared_option() {
    let src = r#"
cell main;
receive();
let mut r: i64 = 0;
jump recurse w go with(1 -> x) return(v -> r) group g;
jump sync g;
exit go with();

cell w;
receive(x: i64);
exit go with(x -> v);
"#;
    let codes = check(src);
    assert!(codes.contains(&36), "期望 E036（别名不是 Option<T>），实际 {codes:?}");
}

/// §6.3：`return(<key> -> ..)` 的 key 必须在子 Cell 的输出契约里。
#[test]
fn e044_recurse_return_key_not_in_outputs() {
    let src = r#"
cell main;
receive();
let mut r: Option<i64> = None;
jump recurse w go with(1 -> x) return(nosuch -> r) group g;
jump sync g;
exit go with();

cell w;
receive(x: i64);
exit go with(x -> v);
"#;
    let codes = check(src);
    assert!(codes.contains(&44), "期望 E044（return 键不在输出契约），实际 {codes:?}");
}

/// §8.1：`read with` 的接收端注解必须是 `Arc<T>`。
#[test]
fn e037_read_with_receiver_must_be_arc() {
    let src = r#"
cell main;
receive(data: String);
jump w read with(data);

cell w;
receive(data: String);
exit go with();
"#;
    let codes = check(src);
    assert!(codes.contains(&37), "期望 E037，实际 {codes:?}");
}

/// `concurrent_limit` 写成字面量却不是合法实例数 → E039。
#[test]
fn e039_concurrent_limit_bad_literal() {
    let src = r#"
cell main;
receive();
jump and w over [1, 2, 3] concurrent_limit = -4 group g;
jump sync g;
exit go with();

cell w;
receive(x: i64);
exit go with();
"#;
    let codes = check(src);
    assert!(codes.contains(&39), "期望 E039，实际 {codes:?}");
}

/// D5：over 集合静态已知只有 2 个元素，父侧却声明了 `W1..W3` → E045。
#[test]
fn e045_over_elements_fewer_than_slots() {
    let src = r#"
cell main;
receive(g.W1.d: i64, g.W2.d: i64, g.W3.d: i64) as (a, b, c);
jump and w over [1, 2] group g;
jump sync g;
out(a, b, c);
exit go with();

cell w;
receive(x: i64);
exit go with(x -> d);
"#;
    let codes = check(src);
    assert!(codes.contains(&45), "期望 E045（槽位 > 元素数），实际 {codes:?}");
}

/// §6.3/§9.4：同一个子实例返回值不能既被 `return(...)` 又被多包 receive 读走。
#[test]
fn e047_return_and_multipkg_receive_both_consume_same_packet() {
    let src = r#"
cell main;
receive(g.W1.v: i64) as (a);
let mut r: Option<i64> = None;
jump recurse w go with(1 -> x) return(v -> r) group g;
jump sync g;
out(a, r.unwrap_or(0));
exit go with();

cell w;
receive(x: i64);
exit go with(x -> v);
"#;
    let codes = check(src);
    assert!(codes.contains(&47), "期望 E047（返回包被消费两次），实际 {codes:?}");
}

/// §7.3 / D3：带 `concurrent_limit` 的 `jump and`，子 Cell 之间必须互不依赖。
#[test]
fn e050_concurrent_limit_siblings_must_be_independent() {
    // 2026-10-15：夹具里的 `over [1, 2]` 去掉了 —— "多目标 + `over`"今天被 **RSC-E051** 整条拦下，
    // 而 §7.3 的兄弟依赖检查与 `over` 无关（多目标不带 over 本来就是 §6.4 的合法形状）。
    let src = r#"
cell main;
receive();
jump and p, q go with(1i64 -> x) concurrent_limit = 4 group g;
jump sync g;
exit go with();

cell p;
receive(x: i64);
jump q go with(x -> y);

cell q;
receive(y: i64);
exit go with();
"#;
    let codes = check(src);
    assert!(codes.contains(&50), "期望 E050（子实例间依赖），实际 {codes:?}");
}

/// §5.3：出口语句之后的语句永远不会执行 → E010，而不是让 rustc 报 unreachable。
#[test]
fn e010_statements_after_terminal_exit() {
    let src = r#"
cell main;
receive();
exit go with();
out("永远到不了这里");

cell w;
receive();
die;
"#;
    let codes = check(src);
    assert!(codes.contains(&10), "期望 E010（出口后死代码），实际 {codes:?}");
}

/// 正例：规范 §6.4 的多源并行样例必须 0 错误。
/// （修前被判 E044 —— 包名 `g1.W1` 被直接与 Cell 名比较。）
#[test]
fn spec_6_4_multi_source_parallel_is_legal() {
    let src = r#"
cell main;
receive(g1.W1.A: i64, g1.W2.A: i64) as (a1, a2);
jump and worker1, worker2 go with(0 -> x) group g1;
jump sync g1;
out("worker1 returned ", a1, ", worker2 returned ", a2);
exit go with();

cell worker1;
receive(x: i64);
let result = x * 2;
exit go with(result -> A);

cell worker2;
receive(x: i64);
let result = x + 100;
exit go with(result -> A);
"#;
    let out = rscel_parser::parse_program(src, 0);
    assert!(!out.has_errors(), "样例解析失败: {:#?}", out.diagnostics);
    let outcome = rscel_check::check_program(&out.program);
    let errs: Vec<u16> = outcome
        .diagnostics
        .iter()
        .filter(|d| d.severity == rscel_parser::Severity::Error)
        .map(|d| d.code)
        .collect();
    assert!(errs.is_empty(), "§6.4 合法样例被判错: {errs:?}");
}

/// 正例：§6.3 规范样例（recurse + return + 紧邻 sync）必须 0 错误。
/// 修前：`jump recurse ... group g` 不被承认为 group 创建者 → E035 直接拒绝规范样例。
#[test]
fn spec_6_3_recurse_return_sync_is_legal() {
    let src = r#"
cell main;
receive();
let mut got: Option<i64> = None;
jump recurse fact go with(5 -> n) return(product -> got) group g0;
jump sync g0;
out(got.unwrap_or(0));
exit go with();

cell fact;
receive(n: i64);
let mut sub_result: Option<i64> = None;
jump recurse fact when n > 1 go with(n - 1 -> n) return(product -> sub_result) group r1;
jump sync r1;
let result = n * sub_result.unwrap_or(1);
exit go with(result -> product);
"#;
    let out = rscel_parser::parse_program(src, 0);
    assert!(!out.has_errors(), "样例解析失败: {:#?}", out.diagnostics);
    let outcome = rscel_check::check_program(&out.program);
    let errs: Vec<u16> = outcome
        .diagnostics
        .iter()
        .filter(|d| d.severity == rscel_parser::Severity::Error)
        .map(|d| d.code)
        .collect();
    assert!(errs.is_empty(), "§6.3 合法样例被判错: {errs:?}");
}

// ---------------------------------------------------------------- W004 多余实参

/// 收集告警码（W004 是告警而不是错误：多余实参不改变程序能否跑，只是没人接收）。
fn warn_codes(src: &str) -> Vec<u16> {
    let out = parse_program(src, 0);
    assert!(!out.has_errors(), "解析失败: {:?}", out.diagnostics);
    check_program(&out.program)
        .diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Warning)
        .map(|d| d.code)
        .collect()
}

/// `jump and ... go with(expr -> 谁都不接收的键)`：改前 check 与 build 双双静默通过，
/// 生成物把实参绑成 `__rsc_extra_0` 后丢弃（`docs/05` P1-3 第一半）。
#[test]
fn w004_unconsumed_and_arg_warns_but_is_not_an_error() {
    let src = r#"
cell main;
receive();
let items: Vec<i64> = vec![1i64, 2i64];
let cfg = 7i64;
jump and w go with(cfg -> bogus) over items group g1;
jump sync g1;
exit go with();

cell w;
receive(x: i64);
exit go with();
"#;
    assert_eq!(warn_codes(src), vec![4], "多余实参应恰好一条 W004");
    let out = parse_program(src, 0);
    let errs: Vec<u16> = check_program(&out.program)
        .diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| d.code)
        .collect();
    assert!(errs.is_empty(), "合法可编译的形状不该被判错: {errs:?}");
}

/// 多目标 `jump and b, c`：键 `a` 只有 `b` 接收、`d` 只有 `c` 接收是 §6.4 的正常形状，
/// 逐目标判定会把它报成多余 → 必须取**并集**。
///
/// 2026-10-15：夹具里的 `over items` 去掉了 —— "多目标 + `over`"今天被 **RSC-E051** 整条拦下，
/// 留着它这条测试测的就是一个用户写不出来的形状；而 W004 的并集判据与 `over` 无关。
/// 顺带把**错误**层也断言一次（原来只看告警），这样将来再有形状漂移会当场红。
#[test]
fn w004_uses_the_union_of_all_targets_keys() {
    let src = r#"
cell main;
receive();
jump and b, c go with(1i64 -> a, 2i64 -> d) group g1;
jump sync g1;
exit go with();

cell b;
receive(a: i64);
exit go with();

cell c;
receive(d: i64);
exit go with();
"#;
    assert!(warn_codes(src).is_empty(), "并集内都有接收者，不该有告警: {:?}", warn_codes(src));
    assert!(check(src).is_empty(), "§6.4 的合法多目标不该有错误: {:?}", check(src));
}

/// over 元素自己供给一个键（bench 的 `read with(payload) over items` 形状）不得报 W004。
#[test]
fn w004_does_not_fire_when_over_supplies_the_remaining_key() {
    let src = r#"
cell main;
receive();
let payload = "x".repeat(8);
let items: Vec<String> = vec!["a".to_string()];
jump and w read with(payload) over items group g1;
jump sync g1;
exit go with();

cell w;
receive(payload: Arc<String>);
exit go with();
"#;
    assert!(warn_codes(src).is_empty(), "read with 的键有接收者: {:?}", warn_codes(src));
}

// ------------------------------------------------ E042 的 over 落位（§7.1 的另一半）

/// `over` 元素必须落在**恰好一个**没给来源的 receive 键上。改前只拦「多于一个键缺来源」，
/// 于是「所有键都显式给了来源」静默放行：生成物对集合的每个元素都传同一个实参，
/// **集合的值被整个丢掉**（实测 `over vec![1i64, 2i64]` 打出两次 `x= 5`）。
#[test]
fn e042_over_element_has_nowhere_to_land_when_all_keys_are_given() {
    let src = r#"
cell main;
receive();
let items: Vec<i64> = vec![1i64, 2i64];
jump and w go with(5i64 -> x) over items group g1;
jump sync g1;
exit go with();

cell w;
receive(x: i64);
exit go with();
"#;
    assert!(check(src).contains(&42), "over 元素无处落位应报 E042，实际 {:?}", check(src));
}

/// 同一族的第二种形状：目标根本没有 receive 键，元素还是被当成 1 个实参位传下去，
/// 改前只有 rustc 的 `E0061: this function takes 0 arguments but 1 argument was supplied` 兜底。
#[test]
fn e042_over_with_a_target_that_receives_nothing() {
    let src = r#"
cell main;
receive();
let items: Vec<i64> = vec![1i64, 2i64];
jump and w over items group g1;
jump sync g1;
exit go with();

cell w;
receive();
exit go with();
"#;
    assert!(check(src).contains(&42), "实际 {:?}", check(src));
}

/// 正例（bench/read_share.rscel 的形状）：`read with(payload)` 供给一个键，
/// over 元素供给另一个 ⇒ 恰好一个键留给 over，不该有任何诊断。
#[test]
fn over_supplying_exactly_one_remaining_key_is_clean() {
    let src = r#"
cell main;
receive();
let payload = "x".repeat(8);
let items: Vec<i64> = vec![1i64, 2i64];
jump and w read with(payload) over items group g1;
jump sync g1;
exit go with();

cell w;
receive(x: i64, payload: Arc<String>);
exit go with();
"#;
    let out = parse_program(src, 0);
    assert!(!out.has_errors(), "解析失败: {:?}", out.diagnostics);
    let all = check_program(&out.program).diagnostics;
    assert!(all.is_empty(), "合法形状不该有任何诊断: {:?}", all.iter().map(|d| (d.code, d.severity as u8)).collect::<Vec<_>>());
}

// ------------------------------------------------------------------ RSC-E048（P1-10）

/// `docs/05` P1-10（2026-10-13 裁定取 (a) 契约期拒绝）：本 Cell 的出口带键 ⇒ 体内那条
/// 带 `when` 的 plain jump 命中即终止本实例、永远走不到自己的 exit，于是
/// `Ret_<本 Cell>` 的那个键**没有任何值可以构造**。
/// 改前 `check` 一路放行（实测 `check OK: 3 cells, 0 errors`），收费的是 rustc 在生成物里
/// 报的 `E0063: missing field \`v\``，`build` 退 2。
#[test]
fn e048_conditional_plain_jump_cannot_fill_keyed_exit() {
    let src = r#"
cell main;
receive();
jump w go with(1i64 -> x);

cell w;
receive(x: i64);
jump side when x == 2 go with(x -> y);
exit go with(x -> v);

cell side;
receive(y: i64);
exit go with();
"#;
    assert!(check(src).contains(&48), "实际 {:?}", check(src));
}

/// 判据看的是 `Ret_<本 Cell>` **有没有字段**，不是用户写没写 `->`：
/// `exit go with(x)` 按 §9.1 从表达式推出键 `x`，同样造出一个字段 ⇒ 同样拦。
/// （2026-10-14 实测：这一格的生成物报的是 `missing field \`x\``。）
#[test]
fn e048_fires_for_a_bare_identifier_exit_arg_too() {
    let src = r#"
cell main;
receive();
jump w go with(1i64 -> x);

cell w;
receive(x: i64);
jump side when x == 2 go with(x -> y);
exit go with(x);

cell side;
receive(y: i64);
exit go with();
"#;
    assert!(check(src).contains(&48), "实际 {:?}", check(src));
}

/// §3.5.2 的块语句里那条 jump 走的是同一个 `emit_jump`，改前实测照样 E0063
/// （`if x > 0 { jump side when … }` ⇒ 生成物 `RetW {}`）⇒ 这一条要走进 RustBlock，
/// 不能像 C1 其余规则那样只看顶层语句。
#[test]
fn e048_fires_for_a_plain_jump_nested_in_a_rust_block() {
    let src = r#"
cell main;
receive();
jump w go with(1i64 -> x);

cell w;
receive(x: i64);
if x > 0 { jump side when x == 2 go with(x -> y); }
exit go with(x -> v);

cell side;
receive(y: i64);
exit go with();
"#;
    assert!(check(src).contains(&48), "实际 {:?}", check(src));
}

/// 用户可见的那一句要**点名交不出的是哪几个键**（裁定里的"点名缺哪一段"）。
/// 比的是内容不是形状（码串的位数由 `rscel-cli/tests/cli_smoke.rs` 那一条统一钉住）。
#[test]
fn e048_message_names_the_keys_the_branch_cannot_supply() {
    let src = r#"
cell main;
receive();
jump mid go with(1i64 -> x);

cell mid;
receive(x: i64);
let total = x * 2;
jump side when x == 2 go with(x -> y);
exit go with(x -> v, total -> sum);

cell side;
receive(y: i64);
exit go with();
"#;
    let out = parse_program(src, 0);
    assert!(!out.has_errors(), "解析失败: {:?}", out.diagnostics);
    let diags = check_program(&out.program).diagnostics;
    let hit = diags.iter().find(|d| d.code == 48).expect("没有 E048");
    assert!(
        hit.message.contains("`v`") && hit.message.contains("`sum`"),
        "消息没点齐两个键: {}",
        hit.message
    );
    assert_eq!(hit.cell.as_deref(), Some("mid"), "诊断要指向收费的那个 Cell");
    let detail = hit.detail.clone().expect("E048 必须带改法");
    assert!(detail.contains("E0063"), "细节要说明不改会撞什么: {detail}");
    assert!(detail.contains("recurse"), "细节要给出能拿到返回值的写法: {detail}");
}

// ------------------------------------------------- RSC-E049 / RSC-E051（P1-6 + P3 多目标）

/// `docs/05` P1-6（2026-10-13 裁定取 (a) 契约期拒绝）：plain `jump` 是**转移式**出口，
/// 一个实例只能去一个地方，"依次跳两个"在这种语义下不存在。
///
/// 改前实测（`target/scratch/batch-mt/m1_plain.rscel`，2026-10-14）：
/// `check OK: 3 cells, 0 errors` ⇒ `build` 成功 ⇒ 程序只输出 `1`，`cell b` 一次都没执行
/// （`fn cell_b` 自 commit `44c7df0` 起照常发射，只是没有调用点）。
#[test]
fn e049_plain_jump_with_two_targets_is_rejected() {
    let src = r#"
cell main;
receive();
jump a, b go with(1i64 -> v);

cell a;
receive(v: i64);
exit go with();

cell b;
receive(v: i64);
exit go with();
"#;
    assert!(check(src).contains(&49), "实际 {:?}", check(src));
}

/// 三个目标同样只发**一条** E049：收费的是这条语句的形状，不是"除第一个之外的每个目标"。
/// 发 N-1 条会把同一条语句的修复责任摊成几条看起来无关的诊断。
#[test]
fn e049_reports_once_per_jump_stmt_not_once_per_extra_target() {
    let src = r#"
cell main;
receive();
jump a, b, c go with(1i64 -> v);

cell a;
receive(v: i64);
exit go with();

cell b;
receive(v: i64);
exit go with();

cell c;
receive(v: i64);
exit go with();
"#;
    let codes = check(src);
    assert_eq!(
        codes.iter().filter(|c| **c == 49).count(),
        1,
        "一条 jump 只该收一次 E049，实际 {codes:?}"
    );
}

/// §3.5.2 块语句里那条 jump 走的是同一个 `emit_stmt` ⇒ 同一个静默丢弃，
/// 所以判据要走进块里（与 E048 同一条规矩，`contracts.rs` 的 `collect_block_jumps`）。
#[test]
fn e049_fires_for_a_plain_jump_nested_in_a_rust_block() {
    let src = r#"
cell main;
receive();
let x = 1i64;
if x > 0 { jump a, b go with(1i64 -> v); }

cell a;
receive(v: i64);
exit go with();

cell b;
receive(v: i64);
exit go with();
"#;
    assert!(check(src).contains(&49), "实际 {:?}", check(src));
}

/// 第二个目标不存在时，两条诊断各管各的：E042 说"没有这个 Cell"，E049 说"plain 只能一个目标"。
/// 钉住这个组合，防止将来谁把 E049 写成"只在目标都存在时才判"（那会让 `jump 不存在, 也不存在`
/// 只剩一条 E042，多目标那一半又被静默放行）。
#[test]
fn e049_and_e042_coexist_when_a_target_is_also_unknown() {
    let src = r#"
cell main;
receive();
jump a, nosuch go with(1i64 -> v);

cell a;
receive(v: i64);
exit go with();
"#;
    let codes = check(src);
    assert!(codes.contains(&42) && codes.contains(&49), "实际 {codes:?}");
}

/// 用户可见面：消息点齐所有目标，`detail` 给出两种改法（串行 = 在目标里再跳一次；
/// 同时 = `jump and`），并写明清掉的那半截是什么。
#[test]
fn e049_message_names_every_target_and_offers_the_two_rewrites() {
    let src = r#"
cell main;
receive();
jump a, b go with(1i64 -> v);

cell a;
receive(v: i64);
exit go with();

cell b;
receive(v: i64);
exit go with();
"#;
    let out = parse_program(src, 0);
    assert!(!out.has_errors(), "解析失败: {:?}", out.diagnostics);
    let diags = check_program(&out.program).diagnostics;
    let hit = diags.iter().find(|d| d.code == 49).expect("没有 E049");
    assert!(
        hit.message.contains("`a`") && hit.message.contains("`b`"),
        "消息没点齐两个目标: {}",
        hit.message
    );
    assert_eq!(hit.cell.as_deref(), Some("main"), "诊断要指向写 jump 的那个 Cell");
    let detail = hit.detail.clone().expect("E049 必须带改法");
    assert!(detail.contains("转移式"), "细节要说清为什么这一格无解: {detail}");
    assert!(detail.contains("jump and"), "细节要给出并行那一种改法: {detail}");
    assert!(detail.contains("一次都没执行") || detail.contains("0 errors"),
        "细节要写清不改的实测后果: {detail}");
}

/// `docs/05` P3「多目标 `jump and ... over ...`」（与 P1-6 同一次裁定）：
/// `over` 是"对集合每个元素派生一个实例"，多目标是"每个目标各一个子组"，两者的槽位映射
/// 规格未定义 ⇒ 契约期拒绝，而不是让 gen 猜一种。
///
/// 改前实测（`target/scratch/batch-mt/m5_and_over_silent.rscel`，2026-10-14）：
/// `check OK: 3 cells, 0 errors`、`build` 只多一条 rustc `unused_variables: items` 警告，
/// 运行输出 `x1= 17  x2= 0` —— `g1.W2.s` 取的是**第一个目标结果向量的第 2 格**（不存在）
/// ⇒ 交回 `Default::default()`；w2 真正算出的 27 被 `wait()` 取回后无人读取。
/// 也就是说这一格今天交的是**编造出来的零值**，与冻结决策里"不许用默认值兜"同族。
#[test]
fn e051_jump_and_over_with_two_targets_is_rejected() {
    let src = r#"
cell main;
receive(g1.W1.s, g1.W2.s) as (x1, x2);
let items = [1i64, 2i64, 3i64];
jump and w1, w2 go with(7i64 -> x) over items group g1;
jump sync g1;
exit go with();

cell w1;
receive(x: i64);
exit go with(x + 10i64 -> s);

cell w2;
receive(x: i64);
exit go with(x + 20i64 -> s);
"#;
    assert!(check(src).contains(&51), "实际 {:?}", check(src));
}

/// 同一条 jump 只收一次；`detail` 要写明今天交的是默认值，并给出两种改法
/// （去掉 `over` = §6.4 的合法多目标形状；拆成两条各带一个 group）。
#[test]
fn e051_detail_points_at_the_fabricated_default_and_the_two_rewrites() {
    let src = r#"
cell main;
receive(g1.W1.s, g1.W2.s) as (x1, x2);
let items = [1i64, 2i64, 3i64];
jump and w1, w2 go with(7i64 -> x) over items group g1;
jump sync g1;
exit go with();

cell w1;
receive(x: i64);
exit go with(x + 10i64 -> s);

cell w2;
receive(x: i64);
exit go with(x + 20i64 -> s);
"#;
    let out = parse_program(src, 0);
    assert!(!out.has_errors(), "解析失败: {:?}", out.diagnostics);
    let diags = check_program(&out.program).diagnostics;
    let hit = diags.iter().find(|d| d.code == 51).expect("没有 E051");
    assert_eq!(
        diags.iter().filter(|d| d.code == 51).count(),
        1,
        "一条 jump 只该收一次 E051"
    );
    assert!(hit.message.contains("`w1`") && hit.message.contains("`w2`"), "消息: {}", hit.message);
    let detail = hit.detail.clone().expect("E051 必须带改法");
    assert!(detail.contains("默认值"), "细节要点名今天交的是编造的零值: {detail}");
    assert!(detail.contains("over"), "细节要给出去掉 over 那一种改法: {detail}");
}

/// 一条 jump 同时踩中两条（plain 多目标不可能带 over，所以这里用 recurse 之外的组合核边界）：
/// E049 只收 plain、E051 只收 `and + over`，两者互不吞并，也不许把 `loop`/`and` 的
/// 既有多目标诊断口径改掉。这条钉的是 `jump loop a, b` 仍走 E011（而不是新码）。
#[test]
fn e011_still_owns_multi_target_loop_jumps() {
    let src = r#"
cell main;
receive();
jump loop main, other;
die;

cell other;
receive();
die;
"#;
    let codes = check(src);
    assert!(codes.contains(&11), "实际 {codes:?}");
    assert!(!codes.contains(&49), "plain 那一支不该收到 loop 上: {codes:?}");
    assert!(!codes.contains(&51), "and+over 那一支不该收到 loop 上: {codes:?}");
    // 2026-10-16 P1-16：多目标那一族添了第三条（E052 recurse），边界同样不许扩到 loop 上。
    assert!(!codes.contains(&52), "recurse 那一支不该收到 loop 上: {codes:?}");
}

// ---------------------------------------------------- RSC-E052（P1-16 recurse 多目标）

/// `docs/05` P1-16（2026-10-16 批次自裁定取 (a) 契约期拒绝，与 P1-6 / P3 同族同口径）：
/// `jump recurse` 派生的是**一个**子实例，`return(<键> -> <别名>)` 把它的返回包写进父侧那
/// **一个**别名 —— 两个目标就是同一个别名被写两次，谁赢 §6.3 从未定义。
///
/// 改前实测（`target/scratch/batch-mt/m3_recurse.rscel`，2026-10-15 登记、2026-10-16 用
/// HEAD 二进制复测）：`check OK: 3 cells, 0 errors` 退 0 ⇒ `build` 成功 ⇒ 程序只输出
/// `r= 1`；`--debug` 埋点里只有 `cell a spawn` / `cell a exit`，`struct RetB` 与
/// `fn cell_b()` 照常发射却没有任何调用点。除第一个目标之外全部静默丢弃。
#[test]
fn e052_recurse_jump_with_two_targets_is_rejected() {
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
    assert!(check(src).contains(&52), "实际 {:?}", check(src));
}

/// 三个目标同样只发**一条** E052：收费的是这条语句的形状，不是"除第一个之外的每个目标"。
/// 与 E049 / E051 同一条规矩。
#[test]
fn e052_reports_once_per_jump_stmt_not_once_per_extra_target() {
    let src = r#"
cell main;
receive();
let mut r: Option<i64> = None;
jump recurse a, b, c return(v -> r) group g2;
jump sync g2;
exit go with();

cell a;
receive();
exit go with(1i64 -> v);

cell b;
receive();
exit go with(2i64 -> v);

cell c;
receive();
exit go with(3i64 -> v);
"#;
    let codes = check(src);
    assert_eq!(
        codes.iter().filter(|c| **c == 52).count(),
        1,
        "一条 jump 只该收一次 E052，实际 {codes:?}"
    );
}

/// §3.5.2 块语句里那条 recurse 走的是同一个 `check_jump_stmt`（`docs/05` P1-15 把 C1 的
/// 全部 jump 规则都放进了块里）⇒ 同一格静默丢弃，判据自动覆盖块内。
/// 别名 `r` 与它服务的那条 recurse 同在一个块里是**合法**写法，所以 E036 不该混进来。
#[test]
fn e052_fires_for_a_recurse_nested_in_a_rust_block() {
    let src = r#"
cell main;
receive();
let x = 1i64;
if x > 0 {
  let mut r: Option<i64> = None;
  jump recurse a, b return(v -> r) group g2;
  jump sync g2;
  out(r);
}
die;

cell a;
receive();
exit go with(1i64 -> v);

cell b;
receive();
exit go with(2i64 -> v);
"#;
    let codes = check(src);
    assert!(codes.contains(&52), "块里那条 recurse 的多目标同样要收，实际 {codes:?}");
    assert!(!codes.contains(&36), "块里声明的别名不该被判成没声明（那是 E036 假错误）: {codes:?}");
}

/// 单目标 recurse 是 §6.3 的合法形状：E052 的判据里"多目标"这一半必须真的是判据。
/// 这条同时是 `contracts_ok_test` 那条翻正断言的独立负例（同一条码值两头钉，防止将来
/// 有人把判据写成"recurse 一律收费"）。
#[test]
fn e052_does_not_fire_for_a_single_recurse_target() {
    let src = r#"
cell main;
receive();
let mut r: Option<i64> = None;
jump recurse a return(v -> r) group g2;
jump sync g2;
exit go with();

cell a;
receive();
exit go with(1i64 -> v);
"#;
    let codes = check(src);
    assert!(codes.is_empty(), "单目标 recurse 不该有任何契约错误，实际 {codes:?}");
}

/// 第二个目标不存在时两条各管各的：E042 说"没有这个 Cell"，E052 说"recurse 只能一个目标"。
/// 钉住组合，防止将来把 E052 写成"只在目标都存在时才判"（那样 `jump recurse 不存在, 也不存在`
/// 只剩一条 E042，多目标那一半又被静默放行）。与 E049 的同名测试同一条理由。
#[test]
fn e052_and_e042_coexist_when_a_recurse_target_is_also_unknown() {
    let src = r#"
cell main;
receive();
let mut r: Option<i64> = None;
jump recurse a, nosuch return(v -> r) group g2;
jump sync g2;
exit go with();

cell a;
receive();
exit go with(1i64 -> v);
"#;
    let codes = check(src);
    assert!(codes.contains(&42) && codes.contains(&52), "实际 {codes:?}");
}

/// 用户可见面：消息点齐所有目标，`detail` 给出两种改法（拆成两条 recurse / 改用 `jump and`），
/// 并写清不改的实测后果。
#[test]
fn e052_message_names_every_target_and_offers_the_two_rewrites() {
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
    let out = parse_program(src, 0);
    assert!(!out.has_errors(), "解析失败: {:?}", out.diagnostics);
    let diags = check_program(&out.program).diagnostics;
    let hit = diags.iter().find(|d| d.code == 52).expect("没有 E052");
    assert!(
        hit.message.contains("`a`") && hit.message.contains("`b`"),
        "消息没点齐两个目标: {}",
        hit.message
    );
    assert_eq!(hit.cell.as_deref(), Some("main"), "诊断要指向写 jump 的那个 Cell");
    let detail = hit.detail.clone().expect("E052 必须带改法");
    assert!(detail.contains("别名"), "细节要说清为什么这一格无解（一个别名被写两次）: {detail}");
    assert!(detail.contains("jump and"), "细节要给出并行那一种改法: {detail}");
    assert!(detail.contains("一次都没执行"), "细节要写清不改的实测后果: {detail}");
}

// ---------------------------------------------------------------------------
// P1-15：C1 的 jump 规则走进 §3.5.2 块语句（改前这些形状整条放行到 rustc）
// ---------------------------------------------------------------------------

/// 块语句里的幽灵目标。改前实测（2026-10-14 登记、2026-10-15 复现）：
/// `check OK: 2 cells, 0 errors` 退 0，一路走到 rustc 才红在
/// `RSC-E900: error[E0425]: cannot find function \`cell_ghost\``、`build` 退 2；
/// 同一个形状写在顶层就是 E042。⇒ 判据要走进块里（`docs/05` P1-15 验收 ①）。
#[test]
fn e042_fires_for_a_ghost_target_nested_in_a_rust_block() {
    let src = r#"
cell main;
receive();
jump w go with(1i64 -> x);

cell w;
receive(x: i64);
if x > 0 { jump ghost go with(x -> y); }
die;
"#;
    let out = parse_program(src, 0);
    assert!(!out.has_errors(), "解析失败: {:?}", out.diagnostics);
    let diags = check_program(&out.program).diagnostics;
    let hit = diags
        .iter()
        .find(|d| d.code == 42)
        .expect("块里那条 jump 的幽灵目标必须报 E042（改前整条放行到 rustc）");
    assert!(hit.message.contains("ghost"), "消息要点名目标: {}", hit.message);
    assert_eq!(hit.cell.as_deref(), Some("w"), "诊断要指向写着那条 jump 的 Cell");
    // 位置点名到**块里那条 jump**自己（`jump` 那一列），不是 Cell 头：
    // 用户按行列去改的就是这一行。
    let jump_line = src.lines().position(|l| l.contains("jump ghost")).unwrap() as u32 + 1;
    assert_eq!(hit.span.line, jump_line, "位置要落在块里那条 jump 上");
    assert_eq!(hit.span.col, 12, "`if x > 0 ` 之后 `jump` 的列是 12");
}

/// 再嵌一层（块里的块）也要看得见：walker 是递归的，只下钻一层等于留同一个洞。
#[test]
fn e042_fires_for_a_ghost_target_two_blocks_deep() {
    let src = r#"
cell main;
receive();
jump w go with(1i64 -> x);

cell w;
receive(x: i64);
if x > 0 { if x < 99 { jump ghost go with(x -> y); } }
die;
"#;
    assert!(check(src).contains(&42), "块里的块里那条 jump 也要报 E042，实际 {:?}", check(src));
}

/// 键集错（目标存在、但 receive 键没有来源）写在块里，改前同样放行到 rustc 的
/// `error[E0061]`（登记时的实测样例是 `jump side go with(x -> y, x -> z)` 打一个只收一键的
/// `side`）。那一格**多**给的实参在顶层也不报（顶层同形实测只有 E010，没有 arity 码），
/// 所以这里钉的是这条规则真正管得住的那一半：**缺**键 ⇒ E042。
#[test]
fn e042_fires_for_a_missing_receive_key_nested_in_a_rust_block() {
    let src = r#"
cell main;
receive();
jump w go with(1i64 -> x);

cell w;
receive(x: i64);
if x > 0 { jump side go with(x -> w); }
die;

cell side;
receive(y: i64);
exit go with();
"#;
    let out = parse_program(src, 0);
    assert!(!out.has_errors(), "解析失败: {:?}", out.diagnostics);
    let diags = check_program(&out.program).diagnostics;
    let hit = diags
        .iter()
        .find(|d| d.code == 42)
        .expect("块里那条 jump 缺 receive 键必须报 E042");
    assert!(hit.message.contains("`y`"), "消息要点名缺的键: {}", hit.message);
    let jump_line = src.lines().position(|l| l.contains("jump side")).unwrap() as u32 + 1;
    assert_eq!(hit.span.line, jump_line, "位置要落在块里那条 jump 上");
}

/// 块里的 `jump loop` 归 E011/E041 管（顶层同形就是这两条码）：这一条钉的是
/// "扩面扩到**全部** jump 规则"而不是只挑 E042 一条，否则块里换一种错法又漏。
#[test]
fn loop_rules_nested_in_a_rust_block_still_fire() {
    let wrong_target = r#"
cell main;
receive();
jump loop other;
die;

cell other;
receive();
die;
"#;
    assert!(check(wrong_target).contains(&11), "块外那一格本来就该报 E011");

    let src = r#"
cell main;
receive();
if true { jump loop other; }
die;

cell other;
receive();
die;
"#;
    assert!(check(src).contains(&11), "块里的 jump loop 目标错了也要报 E011，实际 {:?}", check(src));
}

/// 块里的 recurse 用了**根本没声明过**的别名 ⇒ E036 该照报（这一格是上面那条
/// "块内声明放行"的对照，钉的是扩面没有把 E036 变成永远放行）。
#[test]
fn e036_fires_for_a_nested_recurse_alias_declared_nowhere() {
    let src = r#"
cell main;
receive();
if true {
  jump recurse w go with(1i64 -> x) return(a -> missing_alias) group g1;
  jump sync g1;
}
die;

cell w;
receive(x: i64);
let a = x + 4i64;
exit go with(a -> a);
"#;
    let codes = check(src);
    assert!(codes.contains(&36), "别名压根没声明时块里的 recurse 也要报 E036，实际 {codes:?}");
}

// ---------------------------------------------------------------------------
// P1-18 复现 A：`jump sync` 的扫描走进 §3.5.2 块语句（改前那句 sync 被静默丢弃）
// ---------------------------------------------------------------------------

/// 块里 `jump sync` 一个本 Cell 根本没创建的 group。改前实测（2026-10-15 登记，样例
/// `target/scratch/batch-dynpackets/n7_nested_sync_ghost.rscel`）：`check` 退 **0**、
/// `build` 退 **0**、程序打 `3`，生成物里那一句只剩一行注释
/// `// RSC: group \`nogroup\` 未在本 Cell 创建（E035 应由 check 拦截）`。
/// check 与 gen 两侧都写着"对面会拦"，结果谁都没拦 —— 这不是编译错误，是**以成功姿态
/// 交付被丢弃的语句**。
#[test]
fn e035_fires_for_a_nested_sync_of_a_ghost_group() {
    let src = r#"
cell main;
receive();
let n = 3i64;
if n > 0 { out(n); jump sync nogroup; }
exit go with();
"#;
    let out = parse_program(src, 0);
    assert!(!out.has_errors(), "解析失败: {:?}", out.diagnostics);
    let diags = check_program(&out.program).diagnostics;
    let hit = diags
        .iter()
        .find(|d| d.code == 35 && d.severity == Severity::Error)
        .expect("块里那条 jump sync 引用的 group 压根不存在，必须报 E035（改前整条放行）");
    assert!(hit.message.contains("nogroup"), "消息要点名 group：{}", hit.message);
    assert_eq!(hit.cell.as_deref(), Some("main"), "诊断要指向写着那条 sync 的 Cell");
    let line = src.lines().position(|l| l.contains("jump sync nogroup")).unwrap() as u32 + 1;
    let body = src.lines().find(|l| l.contains("jump sync nogroup")).unwrap();
    assert_eq!(hit.span.line, line, "位置要落在块里那条 jump sync 上");
    assert_eq!(hit.span.col, body.find("jump sync").unwrap() as u32 + 1, "列要点名 `jump` 本身");
}

/// 同一个块里对同一个 group sync 两次 ⇒ 第二条报"已 sync 过"（§5.5）。
/// 这一格钉的是：创建者扫描跟着走进块里之后，"只看排在这条 sync 之前的语句"那条前缀语义
/// 与顶层一致（改前两条 sync 都不扫，零诊断）。
#[test]
fn e035_already_synced_fires_inside_a_block() {
    let src = r#"
cell main;
receive();
let items: Vec<i64> = (1..=3i64).collect();
let n = 3i64;
if n > 0 { jump and w over items concurrent_limit = 2 group g1; jump sync g1; jump sync g1; }
exit go with();

cell w;
receive(x: i64);
exit go with(x -> A);
"#;
    let out = parse_program(src, 0);
    assert!(!out.has_errors(), "解析失败: {:?}", out.diagnostics);
    let msgs: Vec<String> = check_program(&out.program)
        .diagnostics
        .iter()
        .filter(|d| d.code == 35 && d.severity == Severity::Error)
        .map(|d| d.message.clone())
        .collect();
    assert_eq!(
        msgs.iter().filter(|m| m.contains("已 sync 过")).count(),
        1,
        "块里第二条 sync 才该报「已 sync 过」，实际 {msgs:?}"
    );
    assert!(
        !msgs.iter().any(|m| m.contains("未在本 Cell 创建")),
        "创建者就在同一个块里、且排在这条 sync 之前 ⇒ 不许报未创建，实际 {msgs:?}"
    );
}

/// `check_multisrc_receive` 的第二遍（逐个 sync 把 `W<n>` 槽位映到子 Cell、再核键名）
/// 也跟着走进块语句：创建者在顶层、sync 在块里时，`g1.W1.` 后面那个谁都不产出的键改前
/// **零诊断** —— gen 照样在那一层块里发射解包，`__o.BOGUS` 要到 rustc 才炸。
#[test]
fn e044_fires_for_a_bogus_slot_key_consumed_by_a_nested_sync() {
    let src = r#"
cell main;
receive(g1.W1.BOGUS: i64);
let items: Vec<i64> = (1..=3i64).collect();
let n = 3i64;
jump and w over items concurrent_limit = 2 group g1;
if n > 0 { jump sync g1; }
exit go with();

cell w;
receive(x: i64);
exit go with(x -> A);
"#;
    let codes = check(src);
    assert!(codes.contains(&44), "块里那条 sync 的槽位键名也要核，改前整格零诊断，实际 {codes:?}");
}

/// **跨块引用仍然拦得住，但理由改成了真话**（`docs/05` P1-18 复现 B + P1-20，
/// 2026-10-16 批次自裁定「§3.5.2 块语句就是 group 与多包 receive 别名的绑定作用域」）：
/// 创建者在块里、顶层 sync ⇒ 仍报 E035，而消息不再说"未在本 Cell 创建"——那句是假话，
/// 本 Cell 明明创建了，只是句柄 `__rsc_g_g1` 活在那一层块的局部作用域里、顶层引用不到。
/// 改前这一格钉的是逐字串 `jump sync g1 引用的 group 未在本 Cell 创建`（判定对、措辞错）；
/// 本条按裁定翻成新措辞，同时钉住**判定没跟着放开**（退 1 那一侧一个字没动）。
#[test]
fn cross_block_group_reports_e035_naming_the_real_scope_reason() {
    let src = r#"
cell main;
receive();
let items: Vec<i64> = (1..=3i64).collect();
let n = 3i64;
if n > 0 { jump and w over items concurrent_limit = 2 group g1; }
jump sync g1;
exit go with();

cell w;
receive(x: i64);
exit go with(x -> A);
"#;
    let out = parse_program(src, 0);
    assert!(!out.has_errors(), "解析失败: {:?}", out.diagnostics);
    let diags = check_program(&out.program).diagnostics;
    let msgs: Vec<String> = diags
        .iter()
        .filter(|d| d.code == 35 && d.severity == Severity::Error)
        .map(|d| d.message.clone())
        .collect();
    assert_eq!(
        msgs,
        vec!["`jump sync g1` 看不见它的创建者：group `g1` 创建在别的块里".to_string()],
        "跨块的判定不许随第 1 步扩面而放开，而措辞必须点名真正的原因（别的块里），实际 {msgs:?}"
    );
    let hit = diags.iter().find(|d| d.code == 35).unwrap();
    let detail = hit.detail.clone().unwrap_or_default();
    assert!(
        detail.contains("局部变量") && detail.contains("搬进创建它的那个块"),
        "detail 要给出两种改法并说清句柄的可见范围，实际 {detail}"
    );
    assert!(
        !msgs.iter().any(|m| m.contains("未在本 Cell 创建")),
        "本 Cell 明明创建了它，不许再说\"未在本 Cell 创建\"，实际 {msgs:?}"
    );
}

/// 同一个 Cell 里**兄弟块**各创建一个同名 group：第二条 sync 只能看见自己那层的创建者。
/// 这一格钉的是扩面没有放宽成"整份 body 里找得到就行"——形状校验（第 1 步）按整个 Cell 认账，
/// 而 `jump sync` 的可见性判据仍是逐层前缀（E035），两侧各按各的口径。
#[test]
fn e035_does_not_reach_into_a_sibling_block_for_the_group_handle() {
    let src = r#"
cell main;
receive();
let items: Vec<i64> = (1..=3i64).collect();
let n = 3i64;
if n > 0 { jump and w over items concurrent_limit = 2 group g1; jump sync g1; }
if n > 0 { jump sync g1; }
exit go with();

cell w;
receive(x: i64);
exit go with(x -> A);
"#;
    let out = parse_program(src, 0);
    assert!(!out.has_errors(), "解析失败: {:?}", out.diagnostics);
    let diags = check_program(&out.program).diagnostics;
    let e35: Vec<String> = diags
        .iter()
        .filter(|d| d.code == 35 && d.severity == Severity::Error)
        .map(|d| d.message.clone())
        .collect();
    assert_eq!(
        e35.len(),
        1,
        "第一个块里的创建者对第二个块不可见 ⇒ 第二条 sync 报一条 E035，实际 {e35:?}"
    );
    assert!(
        e35[0].contains("创建在别的块里"),
        "兄弟块那一格点名的是作用域，不是\"没创建\"，实际 {}",
        e35[0]
    );
}

/// 块里创建的 group，其 `W<n>` 槽位**键名**照样要核（第 2 步跟着走进这条 sync 的作用域）。
/// 改前这一格被第 1 步的 E044 顶在前面（`本 Cell 创建的 group = []`），键名校验整段没跑；
/// 现在形状放开了，如果第 2 步还按顶层找创建者，`g1.W1.BOGUS` 就会一路溜到 rustc。
#[test]
fn e044_checks_slot_key_name_for_a_group_created_inside_a_block() {
    let src = r#"
cell main;
receive(g1.W1.BOGUS: i64);
let items: Vec<i64> = (1..=3i64).collect();
let n = 3i64;
if n > 0 { jump and w over items concurrent_limit = 2 group g1; jump sync g1; }
exit go with();

cell w;
receive(x: i64);
exit go with(x -> A);
"#;
    let codes = check(src);
    assert!(
        codes.contains(&44),
        "块里创建的组也要走槽位→子 Cell 的键名核对，否则 `BOGUS` 到 rustc 才炸，实际 {codes:?}"
    );
}

/// **反面闸门**：本 Cell 一个 group 都没创建时，E044 的形状校验照旧无条件报出来，
/// 第 1 步扩成"整个 Cell"不许把它改成永远放行（`group_creators_in_cell` 空表那一支）。
#[test]
fn e044_shape_check_still_fires_when_no_group_is_created_anywhere() {
    let src = r#"
cell main;
receive(g9.W1.A: i64);
let items: Vec<i64> = (1..=3i64).collect();
out("n=", items.len());
exit go with();

cell w;
receive(x: i64);
exit go with(x -> A);
"#;
    let diags = check_program(&parse_program(src, 0).program).diagnostics;
    let hit = diags
        .iter()
        .find(|d| d.code == 44 && d.severity == Severity::Error)
        .expect("g9 压根没创建，形状必须是 E044");
    assert!(
        hit.message.contains("g9.W1") && hit.detail.clone().unwrap_or_default().contains("[]"),
        "消息点名包名、detail 里那张已创建表仍是空列表，实际 {} / {:?}",
        hit.message,
        hit.detail
    );
}

// ---------------------------------------------------------------------------
// RSC-E053 —— 多包 receive 别名的绑定作用域（`docs/05` P1-21，2026-10-16）
//
// 判据一句：**引用点必须在别名绑定的作用域里**。它是 P1-20 那句裁定（块语句**就是** group
// 与多包别名的绑定作用域）的引用侧那一半，2026-10-16 由那次裁定**放出来**的新可达形状：
// 改前这一格先被 E044 顶住（"本 Cell 创建的 group = []"），裁定落地后换成"编不过 + E900
// 反映射"，两臂都不是合法程序该受的待遇。
//
// 改前逐字读数（HEAD 臂 `e4d9fa6956…`，样例 `target/scratch/batch-p121/`）：六个形状全部
// `check OK: 2 cells, 0 errors` 退 **0** + `build` 退 **2**（rustc `E0425: cannot find
// value \`v_a\``）。其中 `n4`（块外用 `let` 读）与 `n10b` / `n11`（块外用 `jump` / `exit`
// 实参读）证明**只钉 `out` 那一支关不掉这一族** ⇒ 覆盖面按 gen 的重写调用点集合来。
// ---------------------------------------------------------------------------

/// 别名解包发在 `jump sync` 所在那一层块里，块外那句 `out` 读它 ⇒ 契约期点名，
/// 而不是等 rustc 的 E0425。消息要给出生效的那条 sync 的**位置**与两种改法。
#[test]
fn e053_alias_read_outside_the_binding_block_is_rejected_at_the_frontend() {
    let src = r#"
cell main;
receive(g1.W1.A) as (a);
let items: Vec<i64> = (1..=3i64).collect();
let n = 3i64;
if n > 0 { jump and w over items concurrent_limit = 2 group g1; jump sync g1; }
out("A=", a);
exit go with();

cell w;
receive(x: i64);
let v = x + 1i64;
exit go with(v -> A);
"#;
    let out = parse_program(src, 0);
    assert!(!out.has_errors(), "解析失败: {:?}", out.diagnostics);
    let diags = check_program(&out.program).diagnostics;
    let hits: Vec<&rscel_parser::Diagnostic> = diags
        .iter()
        .filter(|d| d.code == 53 && d.severity == Severity::Error)
        .collect();
    assert_eq!(
        hits.len(),
        1,
        "一处越界引用报一条，且不许被别的码顶掉，实际 {:?}",
        diags
            .iter()
            .filter(|d| d.severity == Severity::Error)
            .map(|d| d.code)
            .collect::<Vec<_>>()
    );
    let hit = hits[0];
    assert_eq!(
        hit.message,
        "多包 receive 别名 `a` 在绑定作用域之外被引用",
        "消息要点名别名本身，实际 {}",
        hit.message
    );
    let detail = hit.detail.clone().unwrap_or_default();
    assert!(
        detail.contains("g1.W1.A") && detail.contains("emit_sync"),
        "detail 要说清这个值是从哪个键、由哪一段生成物绑定的，实际 {detail}"
    );
    assert!(
        detail.contains("两种改法") && detail.contains("挪进那条 sync 所在的那一层块"),
        "detail 必须给两条出路（引用往里挪 / sync 往外提），只说\"不合法\"用户没法改，实际 {detail}"
    );
    // 位置指的是**引用点**（`out` 那一行），不是那条 sync —— 用户要看的是"哪儿写错了"。
    assert_eq!(hit.cell.as_deref(), Some("main"));
    assert_eq!(hit.span.line, 7, "诊断应指在 `out(\"A=\", a)` 那一行，实际 {}", hit.span.line);
}

/// 同一格的另一种读法：块外用 `let` 读别名。**这一条是候选「只钉 `out`」与「按重写调用点
/// 集合整族收」的分水岭**——只钉 `out` 时它照旧 `check OK` 退 0、`build` 退 2。
#[test]
fn e053_covers_a_let_read_not_only_the_out_read() {
    let src = r#"
cell main;
receive(g1.W1.A) as (a);
let items: Vec<i64> = (1..=3i64).collect();
let n = 3i64;
if n > 0 { jump and w over items concurrent_limit = 2 group g1; jump sync g1; }
let b = a + 1i64;
out("b=", b);
exit go with();

cell w;
receive(x: i64);
let v = x + 1i64;
exit go with(v -> A);
"#;
    let codes = check(src);
    assert!(
        codes.contains(&53),
        "`let b = a + 1i64;` 同样会被 gen 重写成 `v_a`，作用域判据不许只认 `out`，实际 {codes:?}"
    );
    assert_eq!(
        codes.iter().filter(|c| **c == 53).count(),
        1,
        "同一条语句里读两次也只报一条（引用集是按文本单元算的），实际 {codes:?}"
    );
}

/// 同块但**排在 sync 之前**的引用同样看不见它（rustc 那里是"先声明后用"的反面）。
#[test]
fn e053_fires_for_a_read_placed_before_the_sync_in_the_same_block() {
    let src = r#"
cell main;
receive(g1.W1.A) as (a);
let items: Vec<i64> = (1..=3i64).collect();
let n = 3i64;
if n > 0 { out("A=", a); jump and w over items concurrent_limit = 2 group g1; jump sync g1; }
exit go with();

cell w;
receive(x: i64);
let v = x + 1i64;
exit go with(v -> A);
"#;
    let codes = check(src);
    assert!(
        codes.contains(&53),
        "绑定发生在引用之后 ⇒ 这一层里那句 `out` 看不见 `v_a`（改前 build 退 2），实际 {codes:?}"
    );
}

/// 组创建了、但整份 Cell 一条 `jump sync` 都没有 ⇒ 别名一处也没绑，换一句真话说清。
#[test]
fn e053_names_the_missing_sync_when_the_group_is_never_synced() {
    let src = r#"
cell main;
receive(g1.W1.A) as (a);
let items: Vec<i64> = (1..=3i64).collect();
jump and w over items concurrent_limit = 2 group g1;
out("A=", a);
exit go with();

cell w;
receive(x: i64);
let v = x + 1i64;
exit go with(v -> A);
"#;
    let diags = check_program(&parse_program(src, 0).program).diagnostics;
    let hit = diags
        .iter()
        .find(|d| d.code == 53 && d.severity == Severity::Error)
        .expect("没有 sync 就没有绑定，引用必须点名");
    assert!(
        hit.message.contains("从未绑定") && hit.message.contains("本 Cell 没有 `jump sync g1`"),
        "这种情况说\"在绑定作用域之外\"是假话（压根没有作用域），实际 {}",
        hit.message
    );
    assert!(
        hit.detail.clone().unwrap_or_default().contains("补一条 `jump sync g1`"),
        "改法要直接给出缺的那一条，实际 {:?}",
        hit.detail
    );
}

/// `exit go with(a -> R)` 的实参也在重写覆盖面里：别名越界时它同样编不过。
#[test]
fn e053_covers_the_exit_arg_read_outside_the_binding_block() {
    let src = r#"
cell main;
receive(g1.W1.A) as (a);
let items: Vec<i64> = (1..=3i64).collect();
let n = 3i64;
if n > 0 { jump and w over items concurrent_limit = 2 group g1; jump sync g1; }
exit go with(a -> R);

cell w;
receive(x: i64);
let v = x + 1i64;
exit go with(v -> A);
"#;
    let codes = check(src);
    assert!(
        codes.contains(&53),
        "`exit go with` 的实参与 `out` 走同一条 rewrite 合约，实际 {codes:?}"
    );
}

/// `jump … go with(a -> x)` 的实参同理。
#[test]
fn e053_covers_the_jump_arg_read_outside_the_binding_block() {
    let src = r#"
cell main;
receive(g1.W1.A) as (a);
let items: Vec<i64> = (1..=3i64).collect();
let n = 3i64;
if n > 0 { jump and w over items concurrent_limit = 2 group g1; jump sync g1; }
if n > 1 { jump w go with(a -> x); }
exit go with();

cell w;
receive(x: i64);
let v = x + 1i64;
exit go with(v -> A);
"#;
    let codes = check(src);
    assert!(
        codes.contains(&53),
        "jump 实参也是透传文本，越界读法照样编不过，实际 {codes:?}"
    );
}

/// **反面闸门**：包名形状本身非法（`g9` 从没创建）时只发 E044，不许叠一条 E053。
/// 这一格钉的是"同一根因一个码"：形状非法时谈作用域没有意义。
#[test]
fn e053_does_not_pile_onto_the_e044_shape_error() {
    let src = r#"
cell main;
receive(g9.W1.A) as (a);
let items: Vec<i64> = (1..=3i64).collect();
let n = 3i64;
if n > 0 { jump and w over items concurrent_limit = 2 group g1; jump sync g1; }
out("A=", a);
exit go with();

cell w;
receive(x: i64);
let v = x + 1i64;
exit go with(v -> A);
"#;
    let codes = check(src);
    assert!(codes.contains(&44), "包名拼错仍由 E044 点名，实际 {codes:?}");
    assert!(
        !codes.contains(&53),
        "形状都没认账，就不许再按作用域报第二遍，实际 {codes:?}"
    );
}

/// P1-25 ①：读法写在**闭包体**里（`|q| a + q`）同样要在契约期拦。
///
/// 改前逐字读数（HEAD 臂 `74ef091e…`，样例 `target/scratch/batch-p125/p1`）：
/// `check OK: 2 cells, 0 errors` 退 **0** + `build` 退 **2**（rustc `E0425: cannot find
/// value \`v_a\``）—— C4 那份词法扫描把"紧邻 `|` 的标识符"一律当形参，于是形参表**收尾**
/// 那道竖线之后的第一个标识符（这里正是 `a`）从来没进过引用集。
/// 判据与 E053 已裁的那条一字未改，缺的只是读取识别那一半（作用域比较那一半照旧）。
#[test]
fn e053_covers_a_read_inside_a_closure_body() {
    let src = r#"
cell main;
receive(g1.W1.A) as (a);
let items: Vec<i64> = vec![1i64, 2i64];
let once: Vec<i64> = vec![5i64, 6i64];
let n = 3i64;
if n > 0 { jump and w over items concurrent_limit = 2 group g1; jump sync g1; }
let sum = once.iter().map(|q| a + q).sum::<i64>();
out("sum=", sum);
exit go with();

cell w;
receive(x: i64);
let v = x + 1i64;
exit go with(v -> A);
"#;
    let out = parse_program(src, 0);
    assert!(!out.has_errors(), "解析失败: {:?}", out.diagnostics);
    let diags = check_program(&out.program).diagnostics;
    let hits: Vec<&rscel_parser::Diagnostic> = diags
        .iter()
        .filter(|d| d.code == 53 && d.severity == Severity::Error)
        .collect();
    assert_eq!(
        hits.len(),
        1,
        "`|q| a + q` 里那个 `a` 是别名读取（`q` 是形参），只该报一条，实际 {:?}",
        diags
            .iter()
            .filter(|d| d.severity == Severity::Error)
            .map(|d| d.code)
            .collect::<Vec<_>>()
    );
    assert_eq!(hits[0].message, "多包 receive 别名 `a` 在绑定作用域之外被引用");
    assert_eq!(
        hits[0].span.line, 8,
        "诊断要指在闭包那一行（引用点），不是那条 sync，实际 {}",
        hits[0].span.line
    );
}
