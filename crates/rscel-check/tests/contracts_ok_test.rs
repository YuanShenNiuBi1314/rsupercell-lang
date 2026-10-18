//! 合法程序的 C1 契约校验（任务书 §3.3 矩阵第一行）。

use rscel_check::check_program;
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
