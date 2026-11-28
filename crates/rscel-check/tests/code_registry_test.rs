//! 契约码登记处的双头定义审计（`docs/05` P3「契约码双头定义审计」，2026-10-12）。
//!
//! 审计问题：全仓库的诊断码值是不是**每个含义只有一个定义处**。答案是"曾经不是"：
//! - `rscel-check` 的 `analysis::codes` 里抄了一份 `E034`（与 parser 的 `code::E034`
//!   同值同义、零引用）和一份 `E038`（零引用，那条规则实际由 gen 侧 `compile_error!`
//!   的纯文本实现，输出里没有 `RSC-E038`），两条都已在 2026-10-12 删掉；
//! - `E900` / `E901` 有两头：parser 的**数字**常量（反映射路径不经过 `Diagnostic`，
//!   所以无人按数字引用）与 `rscel-cli` 的 `errmap` 的**字符串**常量（真正的发出方），
//!   由 `crates/rscel-cli/src/errmap.rs` 的 `two_heads_of_e900_e901_agree` 钉住一致；
//! - 剩下唯一的双头是 `E036` / `E037`：同一个数字在 parser 与 check 各代表一条不同的
//!   规则。那是 **P1-11**：2026-10-13 裁定取 (a) 统一补零（2026-10-15 落地），
//!   (b) 重编号**本轮不做**，所以本文件**不修**它，只把"撞号集合恰好是 `{36, 37}`"钉死 ——
//!   将来任何人再引入第三个双头码，这里会红。
//!   位数统一的一个副作用要写清（不是本文件的判据，是口径账）：改前 check 族打 `RSC-E36`、
//!   parse 族打 `RSC-E036`，撞号在**字符串层是看不见的**；现在两支都渲染成 `RSC-E036`，
//!   撞号第一次变成用户可见 —— 区分只能靠消息正文与 §15.2 里那两行各自的「层」列。
//!
//! 为什么两张表要在测试里手抄一遍：Rust 没有反射，`pub` 常量也不会触发 `dead_code`
//! 警告（parser 里那 14 个 `#[allow(dead_code)]` 正是因此一个都不起作用，已随本批删除），
//! 而项目零外部依赖、不许为了一张码表引入 proc-macro。新增常量时忘记登记，代价是本表
//! 与代码脱节；而**在本表里登记了却和另一头撞号**，代价是这条测试红 ——
//! 后者才是真正会咬人的那一种。

use rscel_check::analysis::codes;
use rscel_parser::diag::code;

/// parser 的 `diag::code` 全表：`(常量名, 渲染字母, 码值)`。
///
/// 字母取自 `Severity::tag()`：`E` = Error，`W` = Warning。渲染出来的码串是
/// `RSC-<字母><码值补零到三位>`，所以判撞号要看**字母 + 值**这一对，
/// 单看数字会把 `E060` 与 `W060` 误判成一次撞号（它们不是，附录 B 本来就各给了一个）。
fn parser_table() -> Vec<(&'static str, char, u16)> {
    vec![
        ("E010", 'E', code::E010),
        ("E011", 'E', code::E011),
        ("E014", 'E', code::E014),
        ("E020", 'E', code::E020),
        ("E030", 'E', code::E030),
        ("E031", 'E', code::E031),
        ("E032", 'E', code::E032),
        ("E033", 'E', code::E033),
        ("E034", 'E', code::E034),
        ("E036", 'E', code::E036),
        ("E037", 'E', code::E037),
        ("E040", 'E', code::E040),
        ("E041", 'E', code::E041),
        ("E042", 'E', code::E042),
        ("E043", 'E', code::E043),
        ("E044", 'E', code::E044),
        ("E050", 'E', code::E050),
        ("E060", 'E', code::E060),
        ("E070", 'E', code::E070),
        ("E080", 'E', code::E080),
        ("E090", 'E', code::E090),
        ("E900", 'E', code::E900),
        ("E901", 'E', code::E901),
        ("W001", 'W', code::W001),
        ("W060", 'W', code::W060),
    ]
}

/// check 的 `analysis::codes` 全表（同口径）。
///
/// `E054` 是**登记在这里、由 `rscel-cli` 发出**的一支（判据证据出自 gen 的 D2 求解器，
/// check 不许依赖 gen，见 `analysis.rs` 的模块头）—— 本表登记的是"码值的定义处"，
/// 不是"发出诊断的那个 crate"。
fn check_table() -> Vec<(&'static str, char, u16)> {
    vec![
        ("E035", 'E', codes::E035),
        ("E036", 'E', codes::E036),
        ("E037", 'E', codes::E037),
        ("E039", 'E', codes::E039),
        ("E045", 'E', codes::E045),
        ("E046", 'E', codes::E046),
        ("E047", 'E', codes::E047),
        ("E048", 'E', codes::E048),
        ("E049", 'E', codes::E049),
        ("E051", 'E', codes::E051),
        ("E052", 'E', codes::E052),
        ("E053", 'E', codes::E053),
        ("E054", 'E', codes::E054),
        ("E055", 'E', codes::E055),
        ("E061", 'E', codes::E061),
        ("E062", 'E', codes::E062),
        ("E063", 'E', codes::E063),
        ("E064", 'E', codes::E064),
        ("W002", 'W', codes::W002),
        ("W003", 'W', codes::W003),
        ("W004", 'W', codes::W004),
    ]
}

/// 同一张表内部不许出现"同一个码串两个名字"（`docs/02` §15.2 里 E042 那两行
/// 曾被误读成双头定义，实际是同 crate 同常量的两个方向；这张表要一直保持干净）。
fn dupes_within(table: &[(&'static str, char, u16)]) -> Vec<String> {
    let mut seen: Vec<(char, u16, &'static str)> = Vec::new();
    let mut out = Vec::new();
    for (name, tag, value) in table {
        if let Some((_, _, other)) = seen.iter().find(|(t, v, _)| t == tag && v == value) {
            out.push(format!("{name} 与 {other} 都是 RSC-{tag}{value:03}"));
        }
        seen.push((*tag, *value, *name));
    }
    out
}

#[test]
fn parser_registry_has_no_duplicate_code_strings() {
    assert!(dupes_within(&parser_table()).is_empty(), "{:?}", dupes_within(&parser_table()));
}

#[test]
fn check_registry_has_no_duplicate_code_strings() {
    assert!(dupes_within(&check_table()).is_empty(), "{:?}", dupes_within(&check_table()));
}

/// 跨 crate 的双头集合必须**恰好**是 P1-11 登记的那两个。
#[test]
fn cross_crate_double_heads_are_exactly_the_p1_11_collision() {
    let mut overlap: Vec<String> = Vec::new();
    for (check_name, tag, value) in check_table() {
        for (parser_name, ptag, pvalue) in parser_table() {
            if tag == ptag && value == pvalue {
                overlap.push(format!("RSC-{tag}{value:03}: parser::{parser_name} ↔ check::{check_name}"));
            }
        }
    }
    overlap.sort();
    assert_eq!(
        overlap,
        vec![
            "RSC-E036: parser::E036 ↔ check::E036".to_string(),
            "RSC-E037: parser::E037 ↔ check::E037".to_string(),
        ],
        "双头定义集合变了：多出来的是新撞号（必须避免），少掉了说明 P1-11 已拍板重编号，\
         那种情况下要把本测试与 `docs/02` §15.2 一起改"
    );
}

/// 两张表合起来覆盖 **44** 个互不相同的码串（25 + 21 行，减去撞号的 36/37 各算一次）。
/// 这个数字是 2026-10-12 审计当日的快照 36，2026-10-13 随 P1-5 落地 `RSC-W003` 变成 37，
/// 同日随 P1-10 落地 `RSC-E048` 变成 38，2026-10-15 随 P1-6 + P3 多目标落地
/// `RSC-E049` / `RSC-E051` 变成 40，2026-10-16 随 P1-16 落地 `RSC-E052` 变成 41，
/// 同日随 P1-21 落地 `RSC-E053` 变成 42，2026-10-17 随 P1-28 落地 `RSC-E054` 变成 43，
/// 2026-10-19 随 P1-37 落地 `RSC-E055` 变成 44；
/// 新增/删除码时两处一起改，目的是"改码这件事必须路过一次审计"。
#[test]
fn registry_union_size_matches_audit_snapshot() {
    let mut all: Vec<(char, u16)> = Vec::new();
    for (name, tag, value) in parser_table().into_iter().chain(check_table()) {
        let pair = (tag, value);
        if !all.contains(&pair) {
            all.push(pair);
        } else if name != "E036" && name != "E037" {
            panic!("{name} 的码值 {tag}{value:03} 与另一张表撞号，但不在 P1-11 登记的例外里");
        }
    }
    assert_eq!(all.len(), 44, "登记的码串总数变了：{all:?}");
}
