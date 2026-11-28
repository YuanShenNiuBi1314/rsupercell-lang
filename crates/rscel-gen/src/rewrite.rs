//! 标识符重写（§10.3）。
//!
//! 在 Cell body 的 RawRust 透传文本里，把**当前 Cell 的 receive 别名**替换为
//! `v_<id>`；其他标识符（含 `let` 绑定的局部变量）一律不动。
//!
//! **必须**做精细扫描的词法单元（P1-4 修了以前是 bug）：
//!   - 字符串字面量 `"..."` 与字节串 `b"..."`：内容整体透传，**不重写**；
//!   - 原始字符串 `r"..."` / `r#"..."#` / `br"..."` 等：同上；
//!   - 字符字面量 `'.'`（含 `\` 转义）：同上；
//!   - 生命周期 `'ident`：不会被误认为进来（`'` 不是标识符起始），但为对称起见
//!     也走同一路径；
//!   - 行注释 `//...`    + 块注释 `/* ... */`：透传；
//!   - 数字字面量 `123`、`0xFF`、`1.0e10`：透传。
//!
//! 参考 rscel-parser §3.5.3 的状态机实现思路（`skip_string` / `skip_raw_string` /
//! `skip_block_comment` / `skip_char_or_lifetime` / `skip_number`），
//! 但本函数是「原样复制 + 必要时改写」而不是「跳过」，所以单独实现。
//!
//! P1-4 真实触发路径（修复前静默错误）：
//!   receive 别名 k  ─┐
//!   `exit go with("k" -> result)` ─ rewrite ─> `exit go with("v_a" -> result)`
//! 类型不变、rustc 零告警、语义已变（结构体里 result: v_a 而不是 "k"）。

/// 把 receive 别名集合映射到 `v_<id>` 的改写函数。
///
/// `alias_to_var`：`&str`（别名）→ `&str`（形如 `v_a` / `v_b` …，由 caller 按 §10.4 的
/// 26 进制 VarId 算法生成）。
pub fn rewrite(raw_text: &str, alias_to_var: &[(String, String)]) -> String {
    if alias_to_var.is_empty() {
        return raw_text.to_string();
    }
    let mut out = String::with_capacity(raw_text.len());
    let bytes = raw_text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];

        // ---- 行注释 //...<newline> ----
        if b == b'/' && peek1(bytes, i) == Some(b'/') {
            while i < bytes.len() && bytes[i] != b'\n' {
                out.push(bytes[i] as char);
                i += 1;
            }
            continue;
        }
        // ---- 块注释 /* ... */ ----
        if b == b'/' && peek1(bytes, i) == Some(b'*') {
            out.push('/');
            out.push('*');
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                out.push(bytes[i] as char);
                i += 1;
            }
            if i + 1 < bytes.len() {
                out.push('*');
                out.push('/');
                i += 2;
            }
            continue;
        }

        // ---- b"..." / b'..' / br"..." ----
        if b == b'b' {
            if peek1(bytes, i) == Some(b'"') {
                out.push('b');
                i += 1;
                copy_str_literal(bytes, &mut i, &mut out);
                continue;
            }
            if peek1(bytes, i) == Some(b'\'') {
                out.push('b');
                i += 1;
                copy_char_or_lifetime(bytes, &mut i, &mut out);
                continue;
            }
            // br"..." / br#"..."#
            if peek1(bytes, i) == Some(b'r')
                && matches!(peek2(bytes, i), Some(c) if c == b'"' || c == b'#')
            {
                copy_byte_raw_string(bytes, &mut i, &mut out);
                continue;
            }
        }

        // ---- r"..." / r#"..."# / r##"..."## ----
        if b == b'r' && matches!(peek1(bytes, i), Some(c) if c == b'"' || c == b'#') {
            copy_raw_string(bytes, &mut i, &mut out);
            continue;
        }

        // ---- 普通字符串 "..." ----
        if b == b'"' {
            copy_str_literal(bytes, &mut i, &mut out);
            continue;
        }

        // ---- 字符字面量 '.' / 生命周期 'ident ----
        if b == b'\'' {
            copy_char_or_lifetime(bytes, &mut i, &mut out);
            continue;
        }

        // ---- 数字字面量 ----
        if b.is_ascii_digit() {
            while i < bytes.len() && is_ident_cont(bytes[i]) {
                out.push(bytes[i] as char);
                i += 1;
            }
            continue;
        }

        // ---- 标识符（含别名、含 §6.5 的多包点号读法）----
        if is_ident_start(b) {
            let start = i;
            while i < bytes.len() && is_ident_cont(bytes[i]) {
                i += 1;
            }
            // §6.5 那句「后续可访问 `g.W1.<key>`」读的是**整串**，所以映射表里除了别名还
            // 有 `g1.W1.A` 这种带包前缀的全路径。按「从本段起点算的最长前缀」匹配：
            // `a.iter()` 仍然只换 `a`，`g1.W1.A.len()` 只换掉前三段。
            match longest_path_hit(raw_text, bytes, start, i, alias_to_var) {
                Some((end, repl)) => {
                    out.push_str(repl);
                    i = end;
                    continue;
                }
                // 整串不命中时，排在 `.` 之后的那一段**不**单独当别名换掉：那是真 Rust 的
                // 字段访问（`ret.A`），换了就凭空造出一个不存在的名字 —— 本函数以前的
                // 「只换末段、前缀原样留下」正是 P1-22 那半条编译不过的生成物的成因。
                None => {
                    out.push_str(&raw_text[start..i]);
                    continue;
                }
            }
        }

        // ---- 默认：原样复制 ----
        out.push(b as char);
        i += 1;
    }
    out
}

/// 从 `start` 起沿 `.` 分隔的路径往后走，返回映射表里存在的**最长前缀**
/// （命中段的结束字节下标 + 替换文本）。
///
/// 起点排在 `.` 之后时一律判不命中：那说明这条路径的头部已经在主循环里处理过一轮
/// （`x.g1.W1.A` 里用户要的是 `x` 的字段，不是本 Cell 的槽位）。
fn longest_path_hit<'a>(
    raw_text: &str,
    bytes: &[u8],
    start: usize,
    first_end: usize,
    alias_to_var: &'a [(String, String)],
) -> Option<(usize, &'a str)> {
    if preceded_by_dot(bytes, start) {
        return None;
    }
    let mut hit: Option<(usize, &'a str)> = None;
    let mut end = first_end;
    loop {
        let token = &raw_text[start..end];
        if let Some((_, repl)) = alias_to_var.iter().find(|(a, _)| *a == token) {
            hit = Some((end, repl.as_str()));
        }
        match next_path_segment(bytes, end) {
            Some(next) => end = next,
            None => break,
        }
    }
    hit
}

/// `end` 处若是「`.` 紧跟标识符起始」，返回那一段结束的字节下标，否则 `None`。
/// 不跨空格 ⇒ `a . b`、`a..b`、`t.0` 都不算一条路径。
fn next_path_segment(bytes: &[u8], end: usize) -> Option<usize> {
    if bytes.get(end).copied()? != b'.' {
        return None;
    }
    let mut j = end + 1;
    if !matches!(bytes.get(j), Some(c) if is_ident_start(*c)) {
        return None;
    }
    while matches!(bytes.get(j), Some(c) if is_ident_cont(*c)) {
        j += 1;
    }
    Some(j)
}

/// `start` 之前（跳过空白）是不是一个 `.`。
fn preceded_by_dot(bytes: &[u8], start: usize) -> bool {
    let mut k = start;
    while k > 0 {
        k -= 1;
        if !bytes[k].is_ascii_whitespace() {
            return bytes[k] == b'.';
        }
    }
    false
}

#[inline]
fn peek1(bytes: &[u8], i: usize) -> Option<u8> {
    bytes.get(i + 1).copied()
}

#[inline]
fn peek2(bytes: &[u8], i: usize) -> Option<u8> {
    bytes.get(i + 2).copied()
}

/// 复制一段普通字符串 `"..."`（含转义）到 out；`i` 落在开 `"` 上，
/// 结束时 `i` 落在闭 `"` 之后或末尾 / 换行（未闭合）。
fn copy_str_literal(bytes: &[u8], i: &mut usize, out: &mut String) {
    debug_assert_eq!(bytes[*i], b'"');
    out.push('"');
    *i += 1;
    while *i < bytes.len() {
        let b = bytes[*i];
        if b == b'\\' && *i + 1 < bytes.len() {
            out.push(b as char);
            out.push(bytes[*i + 1] as char);
            *i += 2;
            continue;
        }
        if b == b'"' {
            out.push('"');
            *i += 1;
            return; // 见 if 后的 push —— 不可去掉这个 return
        }
        if b == b'\n' {
            return; // 未闭合 —— 不消费它，留给上层主循环。
        }
        out.push(b as char);
        *i += 1;
    }
}

/// 复制一段原始字符串 `r"..."` / `r#"..."#` / `r##"..."##` 到 out。
/// `i` 落在 `r` 上。
fn copy_raw_string(bytes: &[u8], i: &mut usize, out: &mut String) {
    debug_assert_eq!(bytes[*i], b'r');
    out.push('r');
    *i += 1;
    let mut hashes = 0;
    while *i < bytes.len() && bytes[*i] == b'#' {
        out.push('#');
        hashes += 1;
        *i += 1;
    }
    if *i >= bytes.len() || bytes[*i] != b'"' {
        return; // 不是原始字符串（主循环下次按标识符处理）
    }
    out.push('"');
    *i += 1;
    while *i < bytes.len() {
        let b = bytes[*i];
        if b == b'"' {
            let mut k = 0;
            while k < hashes && *i + 1 + k < bytes.len() && bytes[*i + 1 + k] == b'#' {
                k += 1;
            }
            if k == hashes {
                out.push('"');
                *i += 1;
                for _ in 0..hashes {
                    out.push('#');
                    *i += 1;
                }
            }
        }
        out.push(b as char);
        *i += 1;
    }
}

/// 复制一段字节原始字符串 `br"..."` / `br#"..."#` 到 out。`i` 落在 `b` 上。
fn copy_byte_raw_string(bytes: &[u8], i: &mut usize, out: &mut String) {
    debug_assert_eq!(bytes[*i], b'b');
    debug_assert_eq!(bytes[*i + 1], b'r');
    out.push('b');
    out.push('r');
    *i += 2;
    let mut hashes = 0;
    while *i < bytes.len() && bytes[*i] == b'#' {
        out.push('#');
        hashes += 1;
        *i += 1;
    }
    if *i >= bytes.len() || bytes[*i] != b'"' {
        return;
    }
    out.push('"');
    *i += 1;
    while *i < bytes.len() {
        let b = bytes[*i];
        if b == b'"' {
            let mut k = 0;
            while k < hashes && *i + 1 + k < bytes.len() && bytes[*i + 1 + k] == b'#' {
                k += 1;
            }
            if k == hashes {
                out.push('"');
                *i += 1;
                for _ in 0..hashes {
                    out.push('#');
                    *i += 1;
                }
            }
        }
        out.push(b as char);
        *i += 1;
    }
}

/// 复制字符字面量 `'.'`（含转义）或生命周期 `'ident` 到 out。
/// `i` 落在 `'` 上。
///
/// 区分两者的关键是：字符字面量是 `'X'`（'X' 后紧跟闭 `'`），
/// 生命周期是 `'ident`（ident 后是上下文终结符 `>` / `,` / 空格 / 等）。
/// 简单的「扫到下一个 `'`」会让生命周期跨到下一个 `'`（如 `&'cur` 误吃
/// 到下一个 lifetime 的开 `'`），所以本版本用 ident 边界判定。
fn copy_char_or_lifetime(bytes: &[u8], i: &mut usize, out: &mut String) {
    debug_assert_eq!(bytes[*i], b'\'');
    out.push('\'');
    *i += 1;
    if *i >= bytes.len() {
        return;
    }
    let b = bytes[*i];

    // 转义序列：'\\n'、'\\xFF'、'\\u{...}' 等。
    if b == b'\\' {
        out.push(b as char);
        *i += 1;
        if *i < bytes.len() {
            out.push(bytes[*i] as char);
            *i += 1;
        }
        if *i < bytes.len() && bytes[*i] == b'\'' {
            out.push('\'');
            *i += 1;
        }
    }

    // 复制 ident 字节（生命周期或单字符 char literal 的 ident 部分）。
    while *i < bytes.len() && is_ident_cont(bytes[*i]) {
        out.push(bytes[*i] as char);
        *i += 1;
    }
    // 若紧跟闭 `'`，说明是字符字面量：闭合即可。
    if *i < bytes.len() && bytes[*i] == b'\'' {
        out.push('\'');
        *i += 1;
    }
    // 否则是生命周期（如 'cur 或 'static）：ident 已逐字复制，
    // 下一个 token（`>` / `,` / 空格 等）由主循环按默认路径处理。
}

#[inline]
fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

#[inline]
fn is_ident_cont(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// §10.4 的 VarId 26 进制编码。
pub fn var_id(n: usize) -> String {
    // n=0→"a", 1→"b", ..., 25→"z", 26→"aa", 27→"ab", ..., 701→"zz", 702→"aaa"
    let mut s = String::new();
    let mut n = n;
    loop {
        s.insert(0, (b'a' + (n % 26) as u8) as char);
        n /= 26;
        if n == 0 { break; }
        n -= 1;
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewrite_alias_to_var() {
        let map = vec![("cur".to_string(), "v_a".to_string()), ("sum".to_string(), "v_b".to_string())];
        assert_eq!(rewrite("let x = cur - 1;", &map), "let x = v_a - 1;");
        assert_eq!(rewrite("let y = sum * cur;", &map), "let y = v_b * v_a;");
        let map2 = vec![("cur".to_string(), "v_a".to_string())];
        assert_eq!(rewrite("next_acc", &map2), "next_acc"); // 别名未命中，原样
    }

    /// P1-4 修复后：字符串字面量必须透传，**不**改写内部标识符。
    /// 行/块注释、数字、字符字面量、原始字符串、生命周期同理。
    #[test]
    fn rewrite_preserves_strings_and_idents() {
        // map 同时含 `cur` 和 `sum`，方便测试「注释里不重写，但代码里重写」。
        let map = vec![
            ("cur".to_string(), "v_a".to_string()),
            ("sum".to_string(), "v_b".to_string()),
        ];
        assert_eq!(rewrite(r#"let s = "cur";"#, &map), r#"let s = "cur";"#);
        assert_eq!(
            rewrite(r#"let s = "cur is cur and cur";"#, &map),
            r#"let s = "cur is cur and cur";"#
        );
        assert_eq!(
            rewrite(r#"let s = b"cur";"#, &map),
            r#"let s = b"cur";"#
        );
        assert_eq!(
            rewrite(r##"let s = r#"cur"  (a);"##, &map),
            r##"let s = r#"cur"  (a);"##
        );
        assert_eq!(
            rewrite("// cur comment\nlet x = sum;", &map),
            "// cur comment\nlet x = v_b;"
        );
        assert_eq!(
            rewrite("/* cur */ let x = sum;", &map),
            "/* cur */ let x = v_b;"
        );
        assert_eq!(rewrite("let x = 12cur;", &map), "let x = 12cur;");
        assert_eq!(
            rewrite(r"let x = '\n' + cur;", &map),
            r"let x = '\n' + v_a;"
        );
        assert_eq!(
            rewrite("fn f<'cur>(x: &'cur i64) {}", &map),
            "fn f<'cur>(x: &'cur i64) {}"
        );
    }

    /// §6.5 承诺的多包点号读法（`g1.W1.A`）按**整串**换成槽位变量（`docs/05` P1-22）。
    /// 映射表由 gen 的 `collect_inputs` 同时给出别名与全路径两种写法。
    #[test]
    fn rewrite_multipkg_dotted_path_is_replaced_whole() {
        let map = vec![
            ("A".to_string(), "v_a".to_string()),
            ("g1.W1.A".to_string(), "v_a".to_string()),
        ];
        assert_eq!(rewrite(r#"out("A=", g1.W1.A);"#, &map), r#"out("A=", v_a);"#);
        // 整串换成变量之后，后面还能接着是真 Rust 的方法链（只换前三段）。
        assert_eq!(rewrite("let m = g1.W1.A.abs();", &map), "let m = v_a.abs();");
        // 算术位置同样命中（这一格是 P1-22 复现里 `out` 之外的那一类读法）。
        assert_eq!(rewrite("let d = g1.W1.A * 2i64;", &map), "let d = v_a * 2i64;");
    }

    /// **反面闸门**（P1-22 的第二半）：整串不命中时，排在 `.` 之后的那一段不许单独当别名换掉。
    /// 那是真 Rust 的字段访问，换了就凭空造出一个不存在的名字（改前 `r.start` ⇒ `r.v_a`，
    /// rustc `E0609: no field \`v_a\``）。
    #[test]
    fn rewrite_leaves_field_access_after_a_dot() {
        let map = vec![
            ("start".to_string(), "v_a".to_string()),
            ("g1.W1.A".to_string(), "v_a".to_string()),
        ];
        assert_eq!(rewrite("let n = r.end - r.start;", &map), "let n = r.end - r.start;");
        // 同一个名字不在点号之后时照旧是别名。
        assert_eq!(rewrite("out(start);", &map), "out(v_a);");
        // 路径头部不是本 Cell 的 group（`x.g1.W1.A` 要的是 `x` 的字段）⇒ 整条原样透传。
        let map2 = vec![("g1.W1.A".to_string(), "v_a".to_string())];
        assert_eq!(rewrite("let q = x.g1.W1.A;", &map2), "let q = x.g1.W1.A;");
    }

    /// 点号读法与 `as` 别名是同一个槽位的两种写法：两个名字都得换成同一个 `v_<id>`，
    /// 而**方法名/字段名不能被误认成路径**（`a.iter()` 只换 `a`）。
    #[test]
    fn rewrite_prefers_longest_registered_path() {
        let map = vec![
            ("a".to_string(), "v_a".to_string()),
            ("g1.W1.A".to_string(), "v_a".to_string()),
        ];
        assert_eq!(rewrite(r#"out("dotted=", g1.W1.A, "alias=", a);"#, &map),
            r#"out("dotted=", v_a, "alias=", v_a);"#);
        assert_eq!(rewrite("let s: i64 = a.iter().sum();", &map), "let s: i64 = v_a.iter().sum();");
        // 注释与字符串里的点号读法整体透传（P1-4 那条规矩对新形状同样成立）。
        assert_eq!(rewrite("// g1.W1.A\nlet k = 2i64;", &map), "// g1.W1.A\nlet k = 2i64;");
        assert_eq!(rewrite(r#"let s = "g1.W1.A";"#, &map), r#"let s = "g1.W1.A";"#);
    }

    #[test]
    fn var_id_26_base() {
        assert_eq!(var_id(0), "a");
        assert_eq!(var_id(25), "z");
        assert_eq!(var_id(26), "aa");
        assert_eq!(var_id(27), "ab");
        assert_eq!(var_id(701), "zz");
        assert_eq!(var_id(702), "aaa");
    }
}
