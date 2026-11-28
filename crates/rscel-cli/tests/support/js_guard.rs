use std::collections::BTreeSet;

#[derive(Debug, PartialEq)]
enum Token<'a> {
    Ident(&'a str),
    String(&'a str),
    Punct(char),
}

struct Lexer<'a> {
    src: &'a str,
    pos: usize,
}

impl<'a> Lexer<'a> {
    fn code(&mut self, stop: Option<u8>) -> Vec<Token<'a>> {
        let bytes = self.src.as_bytes();
        let mut out = Vec::new();
        while self.pos < bytes.len() {
            let b = bytes[self.pos];
            if Some(b) == stop {
                self.pos += 1;
                break;
            }
            if b.is_ascii_whitespace() {
                self.pos += 1;
            } else if !b.is_ascii() {
                let ch = self.src[self.pos..].chars().next().expect("必须有字符");
                out.push(Token::Punct(ch));
                self.pos += ch.len_utf8();
            } else if self.src[self.pos..].starts_with("//") {
                self.pos += 2;
                while self.pos < bytes.len() && !matches!(bytes[self.pos], b'\n' | b'\r') {
                    self.pos += 1;
                }
            } else if self.src[self.pos..].starts_with("/*") {
                let end =
                    self.src[self.pos + 2..].find("*/").expect("块注释必须闭合") + self.pos + 4;
                self.pos = end;
            } else if matches!(b, b'\'' | b'"') {
                let quote = b;
                self.pos += 1;
                let start = self.pos;
                while bytes[self.pos] != quote {
                    if bytes[self.pos] == b'\\' {
                        self.pos += 1;
                    }
                    self.pos += 1;
                }
                out.push(Token::String(&self.src[start..self.pos]));
                self.pos += 1;
            } else if b == b'`' {
                self.template(&mut out);
                out.push(Token::String(""));
            } else if b == b'/' && regex_can_start(&out) {
                if let Some(end) = regex_end(self.src, self.pos) {
                    self.pos = end;
                    out.push(Token::Punct('/'));
                } else {
                    out.push(Token::Punct('/'));
                    self.pos += 1;
                }
            } else if is_ident_start(b) {
                let start = self.pos;
                self.pos += 1;
                while self.pos < bytes.len() && is_ident_part(bytes[self.pos]) {
                    self.pos += 1;
                }
                out.push(Token::Ident(&self.src[start..self.pos]));
            } else {
                out.push(Token::Punct(b as char));
                self.pos += 1;
            }
        }
        out
    }

    fn template(&mut self, out: &mut Vec<Token<'a>>) {
        let bytes = self.src.as_bytes();
        self.pos += 1;
        loop {
            while self.pos < bytes.len() && !matches!(bytes[self.pos], b'`' | b'$') {
                if bytes[self.pos] == b'\\' {
                    self.pos += 1;
                }
                self.pos += 1;
            }
            if self.pos >= bytes.len() {
                panic!("模板字符串必须闭合");
            }
            if bytes[self.pos] == b'`' {
                self.pos += 1;
                return;
            }
            if self.src[self.pos..].starts_with("${") {
                self.pos += 2;
                out.extend(self.code(Some(b'}')));
                // 插值后的模板原文不是 JS 表达式，重置上下文避免把 </...> 当正则开头。
                out.push(Token::String(""));
            } else {
                self.pos += 1;
            }
        }
    }
}

fn regex_end(src: &str, start: usize) -> Option<usize> {
    let bytes = src.as_bytes();
    let mut pos = start + 1;
    let mut class = false;
    while pos < bytes.len() {
        match bytes[pos] {
            b'\\' => pos += 2,
            b'[' => {
                class = true;
                pos += 1;
            }
            b']' => {
                class = false;
                pos += 1;
            }
            b'/' if !class => {
                pos += 1;
                while pos < bytes.len() && bytes[pos].is_ascii_alphabetic() {
                    pos += 1;
                }
                return Some(pos);
            }
            b'\n' | b'\r' => return None,
            _ => pos += 1,
        }
    }
    None
}

fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || matches!(b, b'_' | b'$')
}

fn is_ident_part(b: u8) -> bool {
    is_ident_start(b) || b.is_ascii_digit()
}

fn regex_can_start(tokens: &[Token<'_>]) -> bool {
    match tokens.last() {
        None => true,
        Some(Token::Punct(c)) => !matches!(c, ')' | ']' | '}' | '.' | '+'),
        Some(Token::Ident(s)) => matches!(
            *s,
            "return" | "throw" | "case" | "delete" | "typeof" | "void" | "in" | "of"
        ),
        Some(Token::String(_)) => false,
    }
}

fn tokenize(src: &str) -> Vec<Token<'_>> {
    let html = src.split("<script>").nth(1).expect("页面必须有 script");
    let html = html.split("</script>").next().expect("script 必须闭合");
    Lexer { src: html, pos: 0 }.code(None)
}

fn matching(tokens: &[Token<'_>], open: usize) -> usize {
    let mut depth = 0;
    for (i, token) in tokens.iter().enumerate().skip(open) {
        match token {
            Token::Punct('(') => depth += 1,
            Token::Punct(')') => {
                depth -= 1;
                if depth == 0 {
                    return i;
                }
            }
            _ => {}
        }
    }
    panic!("括号必须闭合");
}

fn block_end(tokens: &[Token<'_>], open: usize) -> usize {
    let mut depth = 0;
    for (i, token) in tokens.iter().enumerate().skip(open) {
        match token {
            Token::Punct('{') => depth += 1,
            Token::Punct('}') => {
                depth -= 1;
                if depth == 0 {
                    return i;
                }
            }
            _ => {}
        }
    }
    panic!("块必须闭合");
}

fn handler_bodies<'a>(tokens: &'a [Token<'a>]) -> Vec<&'a [Token<'a>]> {
    let mut bodies = Vec::new();
    for (i, token) in tokens.iter().enumerate() {
        if token == &Token::Ident("function") && tokens.get(i + 1) == Some(&Token::Ident("save")) {
            let open = (i + 2..)
                .find(|&j| tokens[j] == Token::Punct('{'))
                .expect("save 必须有函数体");
            bodies.push(&tokens[open..=block_end(tokens, open)]);
        }
        if token == &Token::String("#example") {
            let arrow = (i..)
                .find(|&j| tokens[j..].starts_with(&[Token::Punct('='), Token::Punct('>')]))
                .expect("example 处理器必须是箭头函数");
            let open = (arrow + 2..)
                .find(|&j| tokens[j] == Token::Punct('{'))
                .expect("example 处理器必须有块体");
            bodies.push(&tokens[open..=block_end(tokens, open)]);
        }
    }
    bodies
}

fn collect_binding(tokens: &[Token<'_>], names: &mut BTreeSet<String>) {
    let mut value = false;
    for token in tokens {
        match token {
            Token::Punct(',') => value = false,
            Token::Punct('=') => value = true,
            Token::Ident(s) if !value => {
                names.insert((*s).to_string());
            }
            _ => {}
        }
    }
}

fn declarations(tokens: &[Token<'_>]) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for (i, token) in tokens.iter().enumerate() {
        match token {
            Token::Ident(s) if matches!(*s, "const" | "let" | "var") => {
                if let Some(Token::Ident(name)) = tokens.get(i + 1) {
                    names.insert((*name).to_string());
                }
            }
            Token::Ident(s) if *s == "function" => {
                if let Some(Token::Ident(name)) = tokens.get(i + 1) {
                    names.insert((*name).to_string());
                }
                if let Some(open) = (i + 2..).find(|&j| tokens[j] == Token::Punct('(')) {
                    collect_binding(&tokens[open + 1..matching(tokens, open)], &mut names);
                }
            }
            Token::Ident(s) if *s == "catch" && tokens.get(i + 1) == Some(&Token::Punct('(')) => {
                collect_binding(&tokens[i + 2..matching(tokens, i + 1)], &mut names);
            }
            _ => {}
        }
    }
    for i in 0..tokens.len().saturating_sub(2) {
        if tokens[i] == Token::Punct('=')
            && tokens[i + 1] == Token::Punct('>')
            && tokens[i + 2] == Token::Punct('{')
        {
            let params = if i > 0 && tokens[i - 1] == Token::Punct(')') {
                let open = (0..i)
                    .rev()
                    .find(|&j| tokens[j] == Token::Punct('('))
                    .unwrap_or_else(|| panic!("箭头函数参数必须有左括号：{tokens:?}"));
                &tokens[open + 1..i - 1]
            } else {
                &tokens[i.saturating_sub(1)..i]
            };
            collect_binding(params, &mut names);
        }
    }
    names
}

fn dom_ids(html: &str) -> BTreeSet<String> {
    let mut ids = BTreeSet::new();
    let bytes = html.as_bytes();
    for (i, _) in html.match_indices("id=") {
        let mut pos = i + 3;
        if pos >= bytes.len() || !matches!(bytes[pos], b'\'' | b'"') {
            continue;
        }
        let quote = bytes[pos];
        pos += 1;
        let start = pos;
        while bytes[pos] != quote {
            pos += 1;
        }
        ids.insert(html[start..pos].to_string());
    }
    ids
}

fn undefined_references(tokens: &[Token<'_>], allowed: &BTreeSet<String>) -> Vec<String> {
    const KEYWORDS: &[&str] = &[
        "async",
        "await",
        "break",
        "case",
        "catch",
        "class",
        "const",
        "continue",
        "default",
        "delete",
        "do",
        "else",
        "export",
        "extends",
        "finally",
        "for",
        "function",
        "if",
        "import",
        "in",
        "instanceof",
        "let",
        "new",
        "of",
        "return",
        "switch",
        "throw",
        "try",
        "typeof",
        "var",
        "void",
        "while",
        "yield",
        "true",
        "false",
        "null",
        "this",
    ];
    const BUILTINS: &[&str] = &[
        "Array",
        "ArrayBuffer",
        "BigInt",
        "Boolean",
        "DataView",
        "Date",
        "Error",
        "Infinity",
        "JSON",
        "Map",
        "Math",
        "NaN",
        "Number",
        "Object",
        "Promise",
        "Proxy",
        "Reflect",
        "RegExp",
        "Set",
        "String",
        "Symbol",
        "WeakMap",
        "WeakSet",
        "console",
        "document",
        "window",
        "globalThis",
        "prompt",
        "fetch",
        "performance",
        "undefined",
        "setTimeout",
        "clearTimeout",
        "setInterval",
        "clearInterval",
        "parseInt",
        "parseFloat",
        "isNaN",
        "isFinite",
        "alert",
        "confirm",
        "encodeURIComponent",
        "decodeURIComponent",
    ];
    let mut missing = BTreeSet::new();
    for (i, token) in tokens.iter().enumerate() {
        let Token::Ident(name) = token else { continue };
        if KEYWORDS.contains(name) || BUILTINS.contains(name) || allowed.contains(*name) {
            continue;
        }
        if matches!(tokens.get(i.wrapping_sub(1)), Some(Token::Punct('.'))) {
            continue;
        }
        if matches!(tokens.get(i + 1), Some(Token::Punct(':')))
            && matches!(tokens.get(i.wrapping_sub(1)), Some(Token::Punct('{' | ',')))
        {
            continue;
        }
        missing.insert((*name).to_string());
    }
    missing.into_iter().collect()
}

pub fn undefined_handler_references(html: &str) -> Vec<String> {
    let tokens = tokenize(html);
    let mut allowed = declarations(&tokens);
    allowed.extend(dom_ids(html));
    let bodies = handler_bodies(&tokens);
    assert_eq!(
        bodies.len(),
        2,
        "必须恰好找到 save() 与 #example 两个处理器"
    );
    let mut missing = BTreeSet::new();
    for body in bodies {
        missing.extend(undefined_references(body, &allowed));
    }
    missing.into_iter().collect()
}

fn refs(code: &str) -> Vec<String> {
    let tokens = Lexer { src: code, pos: 0 }.code(None);
    let allowed = declarations(&tokens);
    undefined_references(&tokens, &allowed)
}

#[cfg(test)]
mod tests {
    use super::refs;
    use crate::js_guard::undefined_handler_references;

    #[test]
    fn handler_guard_ignores_literals_comments_members_and_property_keys() {
        let missing = refs(
            r#"const known = 1; const obj = {}; function f(arg) { const local = 2;
            // missing_comment(arg)
            /* missing_block */
            known.trim(); obj?.property; obj["missing_string"];
            const text = `literal ${known}`; const rx = /missing_regex/;
            const object = { missing_key: known }; return local + arg + known + text;
        }"#,
        );
        assert!(missing.is_empty(), "{missing:?}");
    }

    #[test]
    fn handler_guard_reports_bare_and_template_references_once() {
        assert_eq!(
            refs("const known = 1; known(unknown); return `value ${inside}` + unknown;"),
            vec!["inside".to_string(), "unknown".to_string()]
        );
    }

    #[test]
    fn handler_guard_recognizes_binding_forms_and_global_names() {
        let missing = refs(
            "var a; let b; const c = 1; function named(p = 0, q) { return p + q; }
            const arrow = (x, y = 0, z) => { return x + y + z; }; try {} catch (err) { return err; }
            prompt(''); fetch(''); document.querySelector('#present'); Math.max(a, b);",
        );
        assert!(missing.is_empty(), "{missing:?}");
    }

    #[test]
    fn handler_guard_accepts_the_registered_page() {
        assert_eq!(
            undefined_handler_references(include_str!("../../assets/editor.html")),
            Vec::<String>::new()
        );
    }

    #[test]
    fn handler_guard_catches_the_registered_save_mutation() {
        let page = include_str!("../../assets/editor.html").replace("let dest = state.file;", "");
        assert_eq!(
            undefined_handler_references(&page),
            vec!["dest".to_string()]
        );
    }

    #[test]
    fn handler_guard_catches_an_undeclared_example_reference() {
        let page = include_str!("../../assets/editor.html")
            .replace("codeEl.value = EXAMPLES[k]", "mystery.value = EXAMPLES[k]");
        assert_eq!(
            undefined_handler_references(&page),
            vec!["mystery".to_string()]
        );
    }
}
