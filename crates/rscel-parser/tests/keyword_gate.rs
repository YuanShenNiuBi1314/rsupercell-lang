//! 关键字分派的两道提前退出（首字母位图 + 词边界）的回归 —— `docs/05` P0-12。
//!
//! 覆盖两件事，各自独立：
//! 1. **判定等价**：提前退出只许排除"必然失败"的位置，不许让任何关键字认不出来，
//!    也不许让非词边界上的词片段被认成关键字；
//! 2. **复杂度**：错误恢复循环逐字符调用分派，两道退出各撤掉一条，超大源就要按
//!    微秒/字符计价 —— 这一条只能用时间上界钉住（阈值口径见测试里的注释）。

use rscel_parser::lexer::Lexer;
use rscel_parser::parse_program;
use std::time::Instant;

/// 在 `needle` 的**字节下标**处问一次"这里是哪条语句起始关键字"。
/// `#` 前缀用来保证 needle 落在词边界上（`#` 不是标识符续写字符）。
fn start_at(src: &str, needle: &str) -> Option<&'static str> {
    let idx = src.find(needle).unwrap_or_else(|| panic!("源 {src:?} 里找不到 {needle:?}"));
    let mut lx = Lexer::new(src, 0);
    lx.restore(idx);
    lx.peek_stmt_start().ok().flatten()
}

/// 词边界与大小写/词尾的判定表：这一组逐字钉住"哪些位置**能**认成关键字"。
/// 撤掉 `match_word` 里原有的词边界判据 → `acell` / `_cell` / `cell1` 那几格会变；
/// 把 `maybe_keyword_start` 写窄（漏掉某个首字母）或把边界判据提到分派入口时写反
/// → 对应格子立刻红。
#[test]
fn keyword_start_is_still_recognised_only_at_word_boundaries() {
    // —— 能认出的位置（前一个字符不是标识符续写字符，词尾也不是）——
    assert_eq!(start_at("cell a;", "cell"), Some("cell"));
    assert_eq!(start_at(".cell", "cell"), Some("cell"));
    assert_eq!(start_at(";cell", "cell"), Some("cell"));
    assert_eq!(start_at("了 cell", "cell"), Some("cell"), "空白之后仍是词边界");
    assert_eq!(start_at(".go\twith", "go"), Some("go with"), "多词词组内部允许制表符");
    assert_eq!(start_at("go\nwith", "go"), Some("go with"));
    assert_eq!(start_at(".fn f() {}", "fn"), Some("fn"), "Rust item 关键字同样只看词边界");
    assert_eq!(start_at("9 as Vec<i64>", "as"), Some("as"));

    // —— 认不出的位置：连写内部（前一个是标识符续写字符）——
    assert_eq!(start_at("acell", "cell"), None, "cell 是 acell 的词尾片段，不是关键字");
    assert_eq!(start_at("_cell", "cell"), None);
    assert_eq!(start_at("1cell", "cell"), None, "数字也算标识符续写字符");
    assert_eq!(start_at("了cell", "cell"), None, "汉字是 alphabetic ⇒ 同属连写");
    assert_eq!(start_at("ago with", "go"), None, "多词词组也受词边界约束");

    // —— 认不出的位置：词尾接了续写字符，或大小写不符 ——
    assert_eq!(start_at("cell1", "cell"), None);
    assert_eq!(start_at("reading", "read"), None);
    assert_eq!(start_at("CELL a;", "CELL"), None, "关键字一律 ASCII 小写");
    assert_eq!(start_at("Async f();", "Async"), None);
}

/// **首字母位图不许吞掉任何一条关键字**：DSL 的 27 条词组（§7.2 / §3.2）与 15 条 Rust
/// item 起始词（§3.5.4 + 文档扩展）逐条放到 `#` 之后问一次分派。
/// 位表由 `KEYWORD_PHRASES` + `RUST_ITEM_ALL` 在 const 求值里导出，所以新增关键字会自动
/// 进位表；这条测试防的是反过来那一类错 —— 把预筛写成"只认某几个字母"。
#[test]
fn every_documented_keyword_survives_the_first_letter_prefilter() {
    let dsl = [
        "extern rust",
        "exit go with",
        "force go with",
        "force read with",
        "go with",
        "read with",
        "concurrent_limit",
        "cell",
        "receive",
        "as",
        "jump",
        "loop",
        "recurse",
        "and",
        "sync",
        "group",
        "when",
        "return",
        "die",
        "out",
        "over",
        "force",
        "entry",
        "go",
        "with",
        "exit",
        "read",
    ];
    for kw in dsl {
        let src = format!("#{kw};");
        assert_eq!(start_at(&src, kw), Some(kw), "DSL 关键字 {kw} 被首字母预筛漏掉了");
    }
    for &kw in rscel_parser::lexer::RUST_ITEM_ALL {
        let src = format!("#{kw};");
        assert_eq!(start_at(&src, kw), Some(kw), "Rust item 起始词 {kw} 被首字母预筛漏掉了");
    }
}

/// 恢复路径没因为提前退出而**越过**下一个 item 起始：坏内容之后的 `cell` 仍要接得住，
/// 而连写内部的 `cell` 片段永远不算声明。
#[test]
fn recovery_still_stops_at_the_next_item_start() {
    // 坏内容与 `cell` 之间没有分号：恢复循环必须停在词边界上的 `cell`
    let parsed = parse_program("bogus cell a;\nreceive();\ndie;\n", 0);
    assert_eq!(parsed.diagnostics.len(), 1, "坏内容只该发一条 RSC-E032，实得 {:?}", parsed.diagnostics);
    let names: Vec<String> = parsed.program.cells().map(|c| c.name.clone()).collect();
    assert_eq!(names, vec!["a".to_string()], "分号之前的 cell 声明也要接住");
    // 体长度 1：`receive();` 进 body，`die;` 是 Cell 终止符（§3.3），不占一条语句
    assert_eq!(parsed.program.cell("a").unwrap().body.len(), 1);

    // `acell` 是一个连写：撤掉词边界判据它就会变成一条 cell 声明
    let parsed = parse_program("acell a;\nreceive();\ndie;\n", 0);
    assert_eq!(parsed.program.cells().count(), 0, "`acell` 不该被切成 `a` + `cell` 声明");
    assert!(!parsed.diagnostics.is_empty());
}

/// 复杂度护栏。口径写死，防止后续批次误删：
///
/// **判据是无量纲比值，不是绝对毫秒。** 绝对上界在这台机器上不可复现 —— 2026-10-14
/// 实测同一棵树、同一份输入：空闲读数 标点 0.574 / 连写 0.854 µs/字符，`vmware-vmx`
/// 与整棵 `cargo test` 并发时同一段代码涨到 1.10 / 1.44，单次读数还因为 1 MB 输入首次
/// 触碰页面而再翻倍。绝对阈值 1.5 s 于是变成"这台机器现在忙不忙"的探针，而不是算法探针
/// （旧注释要求"红了就查是不是逐字符全表尝试"——但负载一样能把它顶红，那是假红）。
///
/// 负载会把三条腿**一起**放大，比值不动，所以改成对着同一次运行里的控制腿计价：
/// - 控制腿 = 空白 blob（纯跳过，不进恢复分派），量出"每字符的框架成本"；
/// - 承重腿 = 连续标点（首字母位图）、标识符连写（词边界提前退出）；
/// - 三条腿都取 3 轮最小值并**交错**测，避免后测的腿白捡预热。
///
/// 读数（2026-10-14，本机）：控制 0.224 µs/字符，标点比值 **2.56**，连写比值 **3.81**。
/// 杀伤力是同一天实测的，不是推的：把 `maybe_keyword_start` 的位图撤掉 ⇒ 标点腿读到
/// **94.18 倍**（20.484 vs 0.218 µs/字符）；把 `word_boundary_before` 撤掉 ⇒ 连写腿读到
/// **51.00 倍**（8.040 vs 0.158）。阈值 8 ⇒ 对现值留 2 倍以上余量，对两条撤除各留 6 倍
/// 以上（旧口径里改前的 3.1 / 5.9 µs/字符 对应比值 14–26，同样在阈值之上）。
#[test]
fn huge_blobs_do_not_make_keyword_dispatch_run_per_character() {
    const RATIO_MAX: f64 = 8.0;
    const N: usize = 1_000_000;
    let legs = [
        ("控制(空白)", mk_blob(' ', N)),
        ("连续标点", mk_blob('+', N)),
        ("标识符连写", mk_blob('a', N)),
    ];
    // 每腿 3 轮、轮次交错 ⇒ 取最小值，且预热成本不由后测的腿独自承担。
    let mut best = [f64::MAX; 3];
    let mut diag_counts = [0usize; 3];
    for _ in 0..3 {
        for (i, (_, src)) in legs.iter().enumerate() {
            let t = Instant::now();
            let parsed = parse_program(src, 0);
            let per_char = t.elapsed().as_secs_f64() * 1e6 / src.len() as f64;
            best[i] = best[i].min(per_char);
            diag_counts[i] = parsed.diagnostics.len();
        }
    }
    for (i, (label, _)) in legs.iter().enumerate() {
        assert_eq!(diag_counts[i], 1, "{label} 应当只发一条顶层 RSC-E032");
    }
    let control = best[0];
    assert!(control > 0.0, "控制腿读出 0 ⇒ 计时失效");
    for (i, (label, _)) in legs.iter().enumerate().skip(1) {
        let ratio = best[i] / control;
        assert!(
            ratio < RATIO_MAX,
            "{label} 每字符成本是控制腿的 {ratio:.2} 倍（{:.3} vs {control:.3} µs/字符），\
             超过 {RATIO_MAX} 倍上界 —— 关键字分派又回到逐字符全表尝试（docs/05 P0-12）",
            best[i]
        );
    }
}

/// 构造 `n` 个连续 `c` 字符。
fn mk_blob(c: char, n: usize) -> String {
    let mut s = String::from("source=");
    s.extend(std::iter::repeat(c).take(n));
    s
}
