//! 行首索引（`LineIndex`）的回归 —— `docs/05` P0-13。
//!
//! 覆盖三件事，各自独立：
//! 1. **逐字同解**：`(line, col)` 的口径（1 起始、列按字节、越界夹回、非字符边界向内对齐）
//!    必须和旧的"从头数换行"实现在每个偏移上完全一致 —— 全仓库大量测试钉的就是 line/col；
//! 2. **两条构造路径同解**：热路径 `Lexer::span`（共享索引）与一次性 `span_between`
//!    （就地建索引）对同一段区间给出逐字相同的 `Span`；
//! 3. **复杂度**：`locate` 逐次全量扫描 ⇒ 整趟 parse O(n²)，这一条只能用时间上界钉住
//!    （阈值口径见注释）。

use std::time::Instant;

use rscel_parser::lexer::Lexer;
use rscel_parser::span::{locate, span_between, LineIndex, Span};
use rscel_parser::parse_program;

/// 旧实现（`docs/05` P0-13 之前 `span.rs` 里的那段循环）逐字搬来当参照物。
/// 测试不许复用被测代码自己的算法，所以这里独立实现一遍"从 0 数换行"。
fn reference_locate(src: &str, offset: usize) -> (u32, u32) {
    let mut off = offset.min(src.len());
    while off > 0 && !src.is_char_boundary(off) {
        off -= 1;
    }
    let mut line: u32 = 1;
    let mut line_start: usize = 0;
    for (i, b) in src.as_bytes()[..off].iter().enumerate() {
        if *b == b'\n' {
            line = line.saturating_add(1);
            line_start = i + 1;
        }
    }
    (line, (off - line_start + 1) as u32)
}

/// 各种会让行/列算错的形状凑在一起：`\r\n`、空行、多字节字符、末行无换行。
fn torture_src() -> String {
    let mut s = String::new();
    s.push_str("cell a;\n// 中文注释 里\nlet x = 1;\r\n\njump b go with(z);\n");
    s.push_str("\"中文字符串\"\n");
    s.push_str("die;\n没有结尾换行");
    s
}

#[test]
fn line_index_matches_the_reference_scan_at_every_offset() {
    let src = torture_src();
    let idx = LineIndex::new(&src);
    // 覆盖到 EOF 之后 3 个字节，钉住"越界夹到 src.len()"这一条。
    for off in 0..=src.len() + 3 {
        let want = reference_locate(&src, off);
        assert_eq!(idx.locate(&src, off), want, "LineIndex 在偏移 {off} 处与参照物不符");
        assert_eq!(locate(&src, off), want, "一次性 locate 在偏移 {off} 处与参照物不符");
    }
}

#[test]
fn line_index_handles_empty_and_newline_only_sources() {
    for src in ["", "\n", "\n\n", "a", "\na", "a\n", "a\n\nb"] {
        let idx = LineIndex::new(src);
        for off in 0..=src.len() + 1 {
            assert_eq!(idx.locate(src, off), reference_locate(src, off), "{src:?} @ {off}");
        }
    }
}

/// 两趟同解：热路径（共享索引）与一次性构造（就地建索引）必须逐字相同。
/// 含故意不对齐到字符边界的区间 —— `align_range` 的向内兜底也在比对范围内。
#[test]
fn lexer_span_and_one_shot_span_between_agree() {
    let src = torture_src();
    let lex = Lexer::new(&src, 7);
    let mut checked = 0usize;
    for start in 0..=src.len() {
        for end in (start..=src.len()).step_by(7) {
            let via_lexer = lex.span(start, end);
            let via_one_shot = span_between(&src, 7, start, end);
            assert_eq!(via_lexer, via_one_shot, "区间 [{start},{end}) 两条构造路径不同解");
            checked += 1;
        }
    }
    assert!(checked > 500, "比对样本太少（{checked}），这条测试就没在测东西");
    // 故意留一条"区间两端都落在多字节字符内部"的样本，确认上面那轮真的覆盖到它。
    let mid = torture_src();
    let at = mid.find('中').unwrap();
    assert_eq!(Lexer::new(&mid, 7).span(at + 1, at + 2), span_between(&mid, 7, at + 1, at + 2));
}

/// `Span::len` 仍然是字节长度、`end_col` 仍是 `col + len`（§8.1 四字段口径没动）。
#[test]
fn span_still_reports_byte_len() {
    let src = "cell 中文;\n";
    let lex = Lexer::new(src, 0);
    let s: Span = lex.span(5, 5 + "中文".len());
    assert_eq!((s.line, s.col), (1, 6));
    assert_eq!(s.len as usize, "中文".len(), "len 必须是字节长度");
    assert_eq!(s.end_col(), 6 + s.len);
}

/// 构造 `n` 个唯一命名的合法 cell（每个 4 行），尺寸 ≈ `n × 29` 字节。
fn many_cells(n: usize) -> String {
    let mut s = String::with_capacity(n * 29 + 64);
    s.push_str("entry main;\n\ncell main;\nreceive();\ndie;\n");
    for i in 0..n {
        s.push_str(&format!("cell w{};\nreceive(x);\ndie;\n", i));
    }
    s
}

/// 复杂度护栏。**判据是同窗比值，不是绝对毫秒** —— 口径由 `docs/05` P2-⑫ 的假红读数逼出来。
///
/// 为什么不用毫秒：这条的旧上界是 1.5 s，而"改后"标定读数是 0.30 s，负载窗里实测 1.63 s
/// 就直接假红（同一棵树四遍全量：第一遍 564/0，后三遍 562/2，红的就是这条与
/// `keyword_gate` 那条）。更糟的是半程退化挡不住 —— E036 去重退回 `Vec` 全表 `find`
/// 实测约 2 s，只比阈值大 0.5 s，机器空闲一下就漏过。绝对阈值同时在两端都不可靠。
///
/// 比值把两条腿放在同一次运行里，负载一起放大、判据不动：
/// - 控制腿 = 5,000 个 cell，承重腿 = 20,000 个（输入 4 倍）；
/// - **线性（现状）** ⇒ 比值 4.0。本机实测（debug 构建、`vmware-vmx` 在跑）：
///   5k **188 ms** / 20k **723 ms** / 40k 1465 ms，每 cell 成本 34–37 µs 恒定；
/// - **`locate` 退回逐次从文件头数换行**（P0-13 改前实测 589 KB 要 342 s）⇒ 该趟按
///   cell 数二次增长，比值趋近 16；
/// - **E036 去重退回 `Vec` 全表 `find`**（旧口径记的是"约 2 s@20k"，只比旧阈值大 0.5 s）
///   ⇒ 同样随 cell 数二次增长，比值也趋近 16。
///   这两条退化在本判据下同形：绝对毫秒分不开"慢 0.5 s 的半程退化"与"负载"，比值能。
///
/// 阈值 8 卡在 4（线性）与 16（二次）正中间的对数中点上。这条红的正确做法仍是查哪一趟
/// 又变成"每个偏移从文件头数一遍"，但比值红意味着复杂度真的变了，不再可能是"机器今天忙"。
#[test]
fn a_large_legal_source_does_not_make_parse_quadratic() {
    const RATIO_MAX: f64 = 8.0;
    let legs = [("控制(5k)", many_cells(5_000)), ("承重(20k)", many_cells(20_000))];
    // 3 轮、轮次交错、每腿取最小值。
    let mut best = [f64::MAX; 2];
    for _ in 0..3 {
        for (i, (label, src)) in legs.iter().enumerate() {
            let t = Instant::now();
            let parsed = parse_program(src, 0);
            let ms = t.elapsed().as_secs_f64() * 1e3;
            assert!(!parsed.has_errors(), "{label} 的样本必须是合法 DSL");
            best[i] = best[i].min(ms);
        }
    }
    let ratio = best[1] / best[0];
    assert!(
        ratio < RATIO_MAX,
        "20k（4 倍输入）用了 {:.0} ms，是 5k 控制腿 {:.0} ms 的 {ratio:.2} 倍 \
         —— 超过 {RATIO_MAX} 倍上界（线性 = 4.0，二次 = 16），Span 构造又回到了\
         逐次从文件头数换行（docs/05 P0-13）",
        best[1],
        best[0]
    );
}
