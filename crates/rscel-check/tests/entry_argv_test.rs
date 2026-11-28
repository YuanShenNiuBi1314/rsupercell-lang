//! §11.3 入口 Cell 的 argv 实参承载告警（`RSC-W003`，`docs/05` P1-5）。
//!
//! 这条缺陷的形状是「契约期零诊断 + 运行期静默丢实参」，所以测试分两侧：
//! - **该报的都报**：承载不了的键、`Vec<String>` 混用，各恰好一条，且落在键自己的 Span 上；
//! - **不该报的一条都不许多**：白名单内的键、唯一的 `Vec<String>`、非入口 Cell 的键、
//!   以及**没有注解**的键（D2 的口径是推不出就不猜类型）。

use rscel_check::check_program;
use rscel_parser::diag::Diagnostic;
use rscel_parser::Severity;

const W003: u16 = 3;

fn diags_of(src: &str) -> Vec<Diagnostic> {
    let out = rscel_parser::parse_program(src, 0);
    assert!(!out.has_errors(), "样例应当能被解析：{:?}", out.diagnostics);
    check_program(&out.program).diagnostics
}

fn w003(src: &str) -> Vec<Diagnostic> {
    diags_of(src).into_iter().filter(|d| d.code == W003).collect()
}

/// 承载不了：`Vec<i64>` 拿不到任何命令行实参。
#[test]
fn uncarryable_entry_key_warns_once() {
    let src = "entry main;\n\ncell main;\nreceive(nums: Vec<i64>);\nlet s = nums.len();\nexit go with();\n";
    let d = w003(src);
    assert_eq!(d.len(), 1, "`Vec<i64>` 键应恰好一条 W003，实际 {}", d.len());
    assert_eq!(d[0].severity, Severity::Warning, "W003 是告警级");
    assert!(d[0].message.contains("nums"), "{}", d[0].message);
    assert!(d[0].message.contains("Vec<i64>"), "{}", d[0].message);
}

/// 落点必须指到键自己，而不是 Cell 定义行（编辑器拓扑视图按 Span 挂节点）。
#[test]
fn warning_points_at_the_key_span() {
    let src = "entry main;\n\ncell main;\nreceive(nums: Vec<i64>);\nexit go with();\n";
    let d = w003(src);
    assert_eq!((d[0].span.line, d[0].span.col), (4, 9), "应指向 4:9 的 `nums`，实际 {:?}", d[0].span);
    assert_eq!(d[0].cell.as_deref(), Some("main"), "诊断要标在入口 Cell 上");
}

/// detail 里那句白名单必须与判据同源：它列得出 `String` 与 `Vec<String>`，
/// 也说清了生成物的下场（`Default::default()`）。
#[test]
fn detail_names_whitelist_and_consequence() {
    let src = "entry main;\n\ncell main;\nreceive(cfg: AppConfig);\nexit go with();\n";
    let d = w003(src);
    let detail = d[0].detail.clone().unwrap_or_default();
    for expect in ["String", "i64", "Vec<String>", "Default::default()", "§11.3"] {
        assert!(detail.contains(expect), "detail 少了 {expect}：{detail}");
    }
}

/// 白名单内的四个标量键：一个都不许多报。
///
/// 这四个恰好把 `ArgvScalar` 的四支（Text / Number / Bool / Char）都走了一遍。
#[test]
fn whitelisted_scalar_keys_warn_nothing() {
    let src = "entry main;\n\ncell main;\nreceive(s: String, n: i64, f: f64, b: bool, c: char);\nexit go with();\n";
    let d = w003(src);
    assert!(d.is_empty(), "白名单内的键不该报 W003，实际 {:?}", d.iter().map(|x| &x.message).collect::<Vec<_>>());
}

/// A.8 的写法：`Vec<String>` 作为入口 Cell **唯一**的键是合法的（附录 A 用它收全部实参）。
#[test]
fn sole_vec_string_key_warns_nothing() {
    let src = "entry main;\n\ncell main;\nreceive(argv: Vec<String>);\nlet n = argv.len();\nexit go with();\n";
    assert!(w003(src).is_empty(), "唯一的 `Vec<String>` 键不该报 W003");
}

/// 混用：`Vec<String>` 不消费自己的位置 ⇒ 后面的键与它读到同一批实参。
#[test]
fn vec_string_mixed_with_other_keys_warns() {
    let src = "entry main;\n\ncell main;\nreceive(rest: Vec<String>, n: i64, flag: bool);\nexit go with();\n";
    let d = w003(src);
    assert_eq!(d.len(), 1, "混用应恰好一条 W003，实际 {}", d.len());
    assert!(d[0].message.contains("rest"), "{}", d[0].message);
    // 被牵连的键名逐个点名，用户不用回头数 receive 里有几个键。
    assert!(d[0].message.contains("[\"n\", \"flag\"]"), "{}", d[0].message);
    assert_eq!((d[0].span.line, d[0].span.col), (4, 9), "落点应是 `rest` 自己");
}

/// 混用那条 detail 里「运行期会怎样」那句必须与生成物一致（`docs/05` P1-13 裁定取 (c)）。
///
/// 为什么值得单独立条：detail 原来写的是「`n` 解析失败后静默变 `0`」，而 2026-10-15
/// 数值支改成了点名键与实参并退 2。诊断消息里的这句"后果"也算判据的第二份副本 ——
/// P1-5 那批修的正是副本漂移（白名单两份、各说一套），所以副本要跟行为一起改、并钉住。
#[test]
fn mixing_detail_states_the_run_consequence_after_p1_13() {
    let src = "entry main;\n\ncell main;\nreceive(rest: Vec<String>, n: i64, flag: bool);\nexit go with();\n";
    let d = w003(src);
    let detail = d[0].detail.clone().unwrap_or_default();
    assert!(detail.contains("点名键与实参"), "detail 要说出失败会点名：{detail}");
    assert!(detail.contains("退出码 2"), "…并给出退出码：{detail}");
    assert!(!detail.contains("静默"), "旧口径「静默变 0」不许留在消息里：{detail}");
}

/// 混用与承载不了是两件事，同一份程序里两条都要报，各自指到自己的键上。
#[test]
fn mixing_and_uncarryable_are_two_separate_warnings() {
    let src = "entry main;\n\ncell main;\nreceive(rest: Vec<String>, nums: Vec<i64>);\nexit go with();\n";
    let d = w003(src);
    assert_eq!(d.len(), 2, "一条混用 + 一条承载不了，实际 {}", d.len());
    assert!(d.iter().any(|x| x.message.contains("承载不了")), "{:?}", d.iter().map(|x| &x.message).collect::<Vec<_>>());
    assert!(d.iter().any(|x| x.message.contains("混用")), "{:?}", d.iter().map(|x| &x.message).collect::<Vec<_>>());
}

/// 只有入口 Cell 的键由 argv 喂；下游 Cell 的 `Vec<i64>` 与命令行实参无关。
#[test]
fn non_entry_cell_is_not_judged() {
    let src = "entry main;\n\ncell main;\nreceive();\njump w go with();\n\ncell w;\nreceive(nums: Vec<i64>);\ndie;\n";
    assert!(w003(src).is_empty(), "非入口 Cell 的键不该报 W003");
}

/// D2：没有注解的键类型由入边传播决定，check 层看不见 `TypeEnv`，**不许替它猜一个类型**。
/// 这一格钉的是「不猜」，不是「这样的程序没问题」——无注解的入口键在 build 侧由
/// `compile_error!` 拦（§12.2），那一格的静默面另立 `docs/05` **P1-13**（从 P1-5 分出来）。
#[test]
fn unannotated_key_is_not_judged() {
    let src = "entry main;\n\ncell main;\nreceive(nums);\ndie;\n";
    assert!(w003(src).is_empty(), "无注解的键不该由 check 猜类型后报 W003");
}

/// 没有 `entry` 声明时退到 `cell main`，与 gen 的 `emit_main`、C6 的入口判定同一个口径。
#[test]
fn entry_falls_back_to_cell_main() {
    let src = "cell main;\nreceive(nums: Vec<i64>);\ndie;\n";
    assert_eq!(w003(src).len(), 1, "`cell main` 就是入口，应报一条");
}

/// 告警**不阻断**：把这两条升成错误会拦住今天能编译、能跑的程序（P1-5 的口径决定）。
#[test]
fn warning_never_makes_check_fail() {
    let src = "entry main;\n\ncell main;\nreceive(nums: Vec<i64>, rest: Vec<String>);\nexit go with();\n";
    let d = diags_of(src);
    assert!(d.iter().any(|x| x.code == W003), "样例应触发 W003");
    assert!(
        !d.iter().any(|x| x.severity == Severity::Error),
        "W003 不许顺带产生错误，实际 {:?}",
        d.iter().filter(|x| x.severity == Severity::Error).map(|x| &x.message).collect::<Vec<_>>()
    );
}
