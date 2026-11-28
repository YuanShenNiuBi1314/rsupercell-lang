//! 源位置基础设施（规格 §8.1 `span.rs` / §15.1 诊断定位）。
//!
//! 约定（**裁定依据**：§8.1 的 `Span` 只有 `file/line/col/len` 四个字段，没有字节偏移；
//! 而 §10.3 的"透传区重写"与 §15 的源映射都需要字节区间，故约定 `len` 为**字节长度**，
//! `line`/`col` 均 1 起始，`col` 按**字节**计（与 `len` 同单位，便于 `text` 切片回查））：
//! - `Span::join` 只在同行区间上给出精确结果，跨行时 `len` 为近似值（文档缺陷，见交付报告）。

/// 源位置区间。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct Span {
    /// 文件 id（由 `parse_program(src, file_id)` 传入）。
    pub file: u32,
    /// 行号，1 起始。
    pub line: u32,
    /// 列号，1 起始，按字节计。
    pub col: u32,
    /// 覆盖的字节长度。
    pub len: u32,
}

impl Span {
    /// 构造一个完整区间。
    pub const fn new(file: u32, line: u32, col: u32, len: u32) -> Self {
        Span { file, line, col, len }
    }

    /// 构造一个零长度（点）区间。
    pub const fn at(file: u32, line: u32, col: u32) -> Self {
        Span { file, line, col, len: 0 }
    }

    /// 结束列（1 起始）。仅在单行区间上有意义。
    pub const fn end_col(&self) -> u32 {
        self.col + self.len
    }

    /// 区间是否为空（零长度或未定位）。
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// 合并两个区间，得到覆盖二者的最小起点 + 最远终点。
    ///
    /// 跨行时无法在"行/列"空间内精确表达，故 `len` 仅取"终点列 - 起点列"（下界近似）。
    /// parser 内部所有跨行节点都走 [`span_between`]（有精确字节区间），本方法只用于
    /// 手工拼装的零散 span。
    pub fn join(self, other: Span) -> Span {
        let (line, col) = match (self.line, other.line) {
            (0, 0) => (0, 0),
            (0, l) => (l, other.col),
            (l, 0) => (l, self.col),
            (a, b) if a == b => (a, self.col.min(other.col)),
            (a, b) if a < b => (a, self.col),
            _ => (other.line, other.col),
        };
        let end = if other.line == 0 { self.end_col() } else { other.end_col() };
        Span { file: self.file, line, col, len: end.saturating_sub(col) }
    }
}

/// 行首字节索引（`docs/05` P0-13）。
///
/// 为什么要有它：[`locate`] 为算 `(line, col)` 从 **0** 扫到 `offset` 数换行，而 parser
/// 每个 item / 每条语句 / 每个 token 都构造一个 `Span` ⇒ 位于偏移 i 的那次构造收费 O(i)
/// ⇒ 整趟 parse 是 **O(n²)**。实测（`docs/06` 实验十一）2001→8001 个 cell 时
/// parse 从 0.283 s 涨到 4.588 s（4.06× 输入 → 16.2× 时间，指数 2.02），
/// 按同一常数外推 4 MiB ≈ 26 分钟 —— 而 4 MiB 正是 README / §15.10 承诺的输入上限。
/// 建表一趟 O(n)，之后每个偏移二分 ⇒ 整趟线性。
#[derive(Clone, Debug, Default)]
pub struct LineIndex {
    /// 第 i 行的首字节偏移（`starts[0] == 0`，故行号 = 下标 + 1）。
    starts: Vec<usize>,
}

impl LineIndex {
    /// 一趟 O(n) 扫描建表。
    pub fn new(src: &str) -> Self {
        let mut starts: Vec<usize> = Vec::new();
        starts.push(0usize);
        for (i, b) in src.bytes().enumerate() {
            if b == b'\n' {
                starts.push(i + 1);
            }
        }
        LineIndex { starts }
    }

    /// 与 [`locate`] 逐字同解的 `(line, col)`（行列 1 起始、列按字节、越界夹到
    /// `src.len()`、非字符边界向内对齐）。
    pub fn locate(&self, src: &str, offset: usize) -> (u32, u32) {
        let mut off = offset.min(src.len());
        while off > 0 && !src.is_char_boundary(off) {
            off -= 1;
        }
        // `starts` 严格升序且首元素是 0，所以"最后一个 <= off 的下标"必存在，
        // 其下标 + 1 就等于旧实现里"已数到的换行数 + 1"。
        let idx = self.starts.partition_point(|&s| s <= off) - 1;
        // 行号饱和到 u32::MAX 的口径与旧实现的 `saturating_add` 一致。
        let line = u32::try_from(idx + 1).unwrap_or(u32::MAX);
        (line, (off - self.starts[idx] + 1) as u32)
    }
}

/// 字节偏移 -> `(行, 列)`，行列均 1 起始，列按字节计。
///
/// 越界偏移会被夹到 `src.len()`；非字符边界偏移会向内对齐到最近的字符边界
/// （**裁定依据**：所有扫描器都按 `char` 推进，正常路径不会产生非法边界；此处向内对齐
/// 是"绝不 panic"的兜底，对齐本身不改变行号）。
///
/// 本函数为一次性调用保留（每次建一趟索引，O(n)）；重复构造 `Span` 的热路径
/// 请持有 [`LineIndex`] 走 [`Lexer::span`](crate::lexer::Lexer::span)。
pub fn locate(src: &str, offset: usize) -> (u32, u32) {
    LineIndex::new(src).locate(src, offset)
}

/// 由字节区间 `[start, end)` 构造精确的 [`Span`]（`len` = `end - start` 字节）。
///
/// 同样做字符边界向内对齐，保证 `&src[start..end]` 永不在 UTF-8 字符中间切开。
pub fn span_between(src: &str, file: u32, start: usize, end: usize) -> Span {
    span_between_indexed(src, &LineIndex::new(src), file, start, end)
}

/// [`span_between`] 的"手里已有行首索引"版本（parser 的热路径走这一条）。
pub fn span_between_indexed(src: &str, lines: &LineIndex, file: u32, start: usize, end: usize) -> Span {
    let (s, e) = align_range(src, start, end);
    let (line, col) = lines.locate(src, s);
    Span { file, line, col, len: (e - s) as u32 }
}

/// 把字节区间向内对齐到字符边界（内部工具，`pub(crate)`）。
pub fn align_range(src: &str, start: usize, end: usize) -> (usize, usize) {
    let mut s = start.min(src.len());
    let mut e = end.min(src.len());
    if s > e {
        std::mem::swap(&mut s, &mut e);
    }
    while s > 0 && !src.is_char_boundary(s) {
        s -= 1;
    }
    while e < src.len() && !src.is_char_boundary(e) {
        e += 1;
    }
    (s, e)
}

/// 裁掉字节区间两端的 ASCII 空白（**裁定依据**：主会话裁定 A1 "禁止做任何 trim 以外的
/// 加工"——trim 被明确允许）。
///
/// 返回裁剪后的 `(start, end)`，**保证 `start <= end`**：整段都是空白时返回空区间
/// `(e, e)`，而不是让两端各自往中间越过。这不是防御性代码 —— 2026-10-13 的健壮性打靶
/// 实测到旧写法（`lead` 与 `trail` 都按整段长度计）对合法 DSL 会返回 `start > end`
/// 的反区间，下游 `src[start..end]` 当场 panic：`extern rust{ }`、`extern rust read{ }`
/// 与 `jump b when` 后只跟空白这三格，`check`/`build`/`graph`/`trace` 四个子命令全崩。
pub fn trim_range(src: &str, start: usize, end: usize) -> (usize, usize) {
    let (s, e) = align_range(src, start, end);
    let slice = &src[s..e];
    let lead = slice.len() - slice.trim_start_matches(is_ws).len();
    // 尾随量在"剥掉前导之后"的那一段上数，两段因此天然不相交；在同一整段上两头各数一次
    // 就是上面注释里那个反区间。
    let after = &slice[lead..];
    let trail = after.len() - after.trim_end_matches(is_ws).len();
    let s = s + lead;
    (s, s + after.len() - trail)
}

fn is_ws(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\r' | '\n' | '\u{0b}' | '\u{0c}')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locate_counts_lines_from_one() {
        let src = "cell a;\nreceive(x);\n";
        assert_eq!(locate(src, 0), (1, 1));
        assert_eq!(locate(src, 7), (1, 8));
        assert_eq!(locate(src, 8), (2, 1));
        assert_eq!(locate(src, 10), (2, 3));
    }

    #[test]
    fn locate_is_byte_based_on_multibyte_line() {
        // 注释含中文时列号按字节计（与 len 同单位）
        let src = "// 注释\nlet x = 1;";
        let (line, col) = locate(src, src.find("let").unwrap());
        assert_eq!(line, 2);
        assert_eq!(col, 1);
    }

    #[test]
    fn span_between_multiline_keeps_byte_len() {
        let src = "if c {\n  die;\n}\n";
        let start = 7;
        let end = src.find("die").unwrap();
        let s = span_between(src, 1, start, end);
        assert_eq!((s.line, s.col), (2, 1));
        assert_eq!(s.len as usize, end - start);
    }

    #[test]
    fn join_same_line_is_exact() {
        let a = Span::new(1, 3, 5, 4);
        let b = Span::new(1, 3, 10, 2);
        let j = a.join(b);
        assert_eq!(j, Span::new(1, 3, 5, 7));
    }

    #[test]
    fn join_uses_min_start() {
        let a = Span::new(1, 9, 1, 3);
        let b = Span::new(1, 2, 4, 3);
        assert_eq!(a.join(b), Span::new(1, 2, 4, 3));
    }

    #[test]
    fn align_range_never_splits_char() {
        let src = "中文abc";
        let (s, e) = align_range(src, 1, 5);
        assert!(src.is_char_boundary(s) && src.is_char_boundary(e));
        assert_eq!(&src[s..e], "中文", "两端向内对齐到字符边界");
    }

    #[test]
    fn trim_range_never_returns_an_inverted_range() {
        // 区间整段都是空白时，lead 与 trail 各按整段长度计 ⇒ 两端向中间越过，
        // 返回 `start > end` 的反区间，下游 `src[start..end]` 当场 panic。
        // 触发面是**合法 DSL**：`extern rust{ }`（块内只有一个空格）。
        let src = "a b \t\n c";
        for (start, end) in [(1, 2), (3, 6), (4, 5), (0, src.len()), (2, 2), (8, 8)] {
            let (s, e) = trim_range(src, start, end);
            assert!(s <= e, "反区间 {s}..{e}（原区间 {start}..{end}）");
            assert!(
                src.is_char_boundary(s) && src.is_char_boundary(e),
                "裁剪后落在字符边界内: {s}..{e}"
            );
        }
    }

    #[test]
    fn trim_range_of_all_whitespace_is_empty_slice() {
        let src = "  a\t b  ";
        assert_eq!(trim_range(src, 0, 2), (2, 2), "整段空白 ⇒ 收成空区间");
        assert_eq!(trim_range(src, 3, 5), (5, 5), "\\t 与空格同样");
        assert_eq!(&src[trim_range(src, 0, 2).0..trim_range(src, 0, 2).1], "");
        // 非全空白的形状一个字都不许变（透传区逐字相等，A1）
        assert_eq!(trim_range(src, 0, src.len()), (2, 6), "两端各裁两个");
        assert_eq!(&src[2..6], "a\t b");
        assert_eq!(trim_range(src, 1, 6), (2, 6), "只裁得动前导的那一半");
        assert_eq!(trim_range(src, 2, 3), (2, 3), "单字符非空白原样");
        assert_eq!(trim_range(src, 5, 7), (5, 6), "只裁掉尾随空白");
    }

    #[test]
    fn trim_range_keeps_char_boundaries_when_blank_run_sits_between_multibyte() {
        // 空白段夹在两个中文字之间：两端都要对齐到字符边界，且不许返回反区间。
        let src = "中 \t文";
        let (s, e) = trim_range(src, 1, src.len());
        assert!(s <= e, "反区间 {s}..{e}");
        assert!(src.is_char_boundary(s) && src.is_char_boundary(e));
    }
}
