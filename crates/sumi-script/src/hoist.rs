//! Static `import` declarations cannot live inside the async wrapper, so they are lifted out
//! of the user's code into a module header. Newlines are kept in the body so line numbers hold.

pub struct Hoisted {
    /// Import declarations joined on one line (comments removed).
    pub header: String,
    /// The code with each declaration replaced by its newlines.
    pub body: String,
}

pub fn hoist_imports(code: &str) -> Option<Hoisted> {
    let ranges = find_imports(code);
    if ranges.is_empty() {
        return None;
    }
    let mut header = String::new();
    let mut body = String::new();
    let mut last = 0;
    for (s, e) in ranges {
        body.push_str(&code[last..s]);
        for c in code[s..e].chars().filter(|c| *c == '\n') {
            body.push(c);
        }
        header.push_str(&strip_comments(&code[s..e]));
        header.push(' ');
        last = e;
    }
    body.push_str(&code[last..]);
    Some(Hoisted { header, body })
}

fn strip_comments(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = String::new();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            q @ (b'"' | b'\'') => {
                let end = skip_string(b, i, q);
                out.push_str(&s[i..end]);
                i = end;
            }
            b'/' if b.get(i + 1) == Some(&b'/') => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
            }
            b'/' if b.get(i + 1) == Some(&b'*') => {
                i = skip_block_comment(b, i);
                out.push(' ');
            }
            b'\n' | b'\r' => {
                out.push(' ');
                i += 1;
            }
            _ => {
                let ch = s[i..].chars().next().unwrap();
                out.push(ch);
                i += ch.len_utf8();
            }
        }
    }
    out
}

fn skip_string(b: &[u8], start: usize, q: u8) -> usize {
    let mut i = start + 1;
    while i < b.len() {
        match b[i] {
            b'\\' => i += 2,
            c if c == q => return i + 1,
            b'\n' => return i,
            _ => i += 1,
        }
    }
    b.len()
}

fn skip_block_comment(b: &[u8], start: usize) -> usize {
    let mut i = start + 2;
    while i + 1 < b.len() {
        if b[i] == b'*' && b[i + 1] == b'/' {
            return i + 2;
        }
        i += 1;
    }
    b.len()
}

fn is_ident_start(c: u8) -> bool {
    c.is_ascii_alphabetic() || c == b'_' || c == b'$' || c >= 0x80
}

fn is_ident_part(c: u8) -> bool {
    is_ident_start(c) || c.is_ascii_digit()
}

const REGEX_AFTER_KEYWORD: &[&str] = &[
    "return",
    "typeof",
    "case",
    "do",
    "else",
    "in",
    "of",
    "yield",
    "await",
    "void",
    "delete",
    "throw",
    "new",
    "instanceof",
];

#[derive(Clone, Copy, PartialEq)]
enum Prev {
    /// Start of input or an operator/punctuator after which an expression begins.
    Operator,
    /// An identifier, number, `)` or `]`: a following `/` divides.
    Operand,
    Dot,
}

/// Byte ranges of top-level static import declarations.
fn find_imports(code: &str) -> Vec<(usize, usize)> {
    let b = code.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    let mut depth = 0usize;
    let mut prev = Prev::Operator;
    // Stack of brace depths at which an enclosing template literal resumes after `${ ... }`.
    let mut tmpl: Vec<usize> = Vec::new();
    while i < b.len() {
        let c = b[i];
        match c {
            b' ' | b'\t' | b'\r' | b'\n' => i += 1,
            b'/' if b.get(i + 1) == Some(&b'/') => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
            }
            b'/' if b.get(i + 1) == Some(&b'*') => i = skip_block_comment(b, i),
            b'/' if prev == Prev::Operator => {
                i = skip_regex(b, i);
                prev = Prev::Operand;
            }
            b'"' | b'\'' => {
                i = skip_string(b, i, c);
                prev = Prev::Operand;
            }
            b'`' => {
                i = skip_template(b, i + 1, &mut tmpl, depth);
                prev = Prev::Operand;
            }
            b'{' => {
                depth += 1;
                prev = Prev::Operator;
                i += 1;
            }
            b'}' => {
                if tmpl.last() == Some(&depth) {
                    tmpl.pop();
                    i = skip_template(b, i + 1, &mut tmpl, depth - 1);
                    prev = Prev::Operand;
                } else {
                    depth = depth.saturating_sub(1);
                    prev = Prev::Operator;
                    i += 1;
                }
            }
            b'(' | b'[' => {
                depth += 1;
                prev = Prev::Operator;
                i += 1;
            }
            b')' | b']' => {
                depth = depth.saturating_sub(1);
                prev = Prev::Operand;
                i += 1;
            }
            b'.' => {
                prev = Prev::Dot;
                i += 1;
            }
            c if c.is_ascii_digit() => {
                while i < b.len() && (is_ident_part(b[i]) || b[i] == b'.') {
                    i += 1;
                }
                prev = Prev::Operand;
            }
            c if is_ident_start(c) => {
                let s = i;
                while i < b.len() && is_ident_part(b[i]) {
                    i += 1;
                }
                let word = &code[s..i];
                if word == "import"
                    && depth == 0
                    && tmpl.is_empty()
                    && prev != Prev::Dot
                    && let Some(end) = import_decl_end(code, i)
                {
                    out.push((s, end));
                    i = end;
                    prev = Prev::Operator;
                    continue;
                }
                prev = if prev != Prev::Dot && REGEX_AFTER_KEYWORD.contains(&word) {
                    Prev::Operator
                } else {
                    Prev::Operand
                };
            }
            _ => {
                prev = Prev::Operator;
                i += 1;
            }
        }
    }
    out
}

fn skip_regex(b: &[u8], start: usize) -> usize {
    let mut i = start + 1;
    let mut class = false;
    while i < b.len() {
        match b[i] {
            b'\\' => i += 1,
            b'[' => class = true,
            b']' => class = false,
            b'/' if !class => {
                i += 1;
                while i < b.len() && is_ident_part(b[i]) {
                    i += 1;
                }
                return i;
            }
            b'\n' => return i,
            _ => {}
        }
        i += 1;
    }
    b.len()
}

/// Scan template text from just after a backtick or `}`; returns the index after the closing
/// backtick, or just after `${` (pushing `depth + 1` so the matching `}` resumes the template).
fn skip_template(b: &[u8], mut i: usize, tmpl: &mut Vec<usize>, depth: usize) -> usize {
    while i < b.len() {
        match b[i] {
            b'\\' => i += 2,
            b'`' => return i + 1,
            b'$' if b.get(i + 1) == Some(&b'{') => {
                tmpl.push(depth + 1);
                return i + 2;
            }
            _ => i += 1,
        }
    }
    b.len()
}

fn skip_ws(code: &str, mut i: usize) -> usize {
    let b = code.as_bytes();
    loop {
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        if b.get(i) == Some(&b'/') && b.get(i + 1) == Some(&b'/') {
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
        } else if b.get(i) == Some(&b'/') && b.get(i + 1) == Some(&b'*') {
            i = skip_block_comment(b, i);
        } else {
            return i;
        }
    }
}

fn word_at(code: &str, i: usize) -> &str {
    let b = code.as_bytes();
    let mut j = i;
    while j < b.len() && is_ident_part(b[j]) {
        j += 1;
    }
    &code[i..j]
}

/// `i` is just after the `import` keyword. Returns the end of the declaration, or None when it
/// is `import(...)`, `import.meta` or not a declaration at all.
fn import_decl_end(code: &str, i: usize) -> Option<usize> {
    let b = code.as_bytes();
    let mut j = skip_ws(code, i);
    match b.get(j)? {
        b'(' | b'.' => return None,
        b'"' | b'\'' => {
            j = skip_string(b, j, b[j]);
            return Some(finish_decl(code, j));
        }
        c if *c == b'{' || *c == b'*' || is_ident_start(*c) => {}
        _ => return None,
    }
    // Import clause up to the `from` keyword that precedes the specifier.
    let mut brace = 0usize;
    while j < b.len() {
        j = skip_ws(code, j);
        match b.get(j)? {
            b'{' => {
                brace += 1;
                j += 1;
            }
            b'}' => {
                brace = brace.saturating_sub(1);
                j += 1;
            }
            b'"' | b'\'' if brace > 0 => j = skip_string(b, j, b[j]),
            c if is_ident_start(*c) => {
                let w = word_at(code, j);
                j += w.len();
                if w == "from" && brace == 0 {
                    j = skip_ws(code, j);
                    let q = *b.get(j)?;
                    if q != b'"' && q != b'\'' {
                        return None;
                    }
                    j = skip_string(b, j, q);
                    return Some(finish_decl(code, j));
                }
            }
            b';' => return None,
            _ => j += 1,
        }
    }
    None
}

/// After the specifier: optional `with {...}` / `assert {...}`, optional `;`.
fn finish_decl(code: &str, i: usize) -> usize {
    let b = code.as_bytes();
    let mut end = i;
    let j = skip_ws(code, i);
    let w = word_at(code, j);
    if w == "with" || w == "assert" {
        let k = skip_ws(code, j + w.len());
        if b.get(k) == Some(&b'{') {
            let mut depth = 0;
            let mut m = k;
            while m < b.len() {
                match b[m] {
                    b'{' => depth += 1,
                    b'}' => {
                        depth -= 1;
                        if depth == 0 {
                            m += 1;
                            break;
                        }
                    }
                    _ => {}
                }
                m += 1;
            }
            end = m;
        }
    }
    let j = skip_ws(code, end);
    if b.get(j) == Some(&b';') {
        return j + 1;
    }
    end
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(code: &str) -> Option<(String, String)> {
        hoist_imports(code).map(|h| (h.header.trim().to_string(), h.body))
    }

    #[test]
    fn hoists_named_default_namespace_and_bare_side_effect() {
        let (hd, body) = h("import {f} from './h.js';\nreturn f(2);").unwrap();
        assert_eq!(hd, "import {f} from './h.js';");
        assert_eq!(body, "\nreturn f(2);");
        let (hd, _) =
            h("import a, {b as c} from \"./x.js\"\nimport * as ns from './y.js'\n").unwrap();
        assert_eq!(
            hd,
            "import a, {b as c} from \"./x.js\" import * as ns from './y.js'"
        );
        let (hd, _) = h("import './side.js';").unwrap();
        assert_eq!(hd, "import './side.js';");
    }

    #[test]
    fn multiline_clause_keeps_line_numbers() {
        let code = "import {\n  a,\n  b,\n} from './m.js';\nreturn a;";
        let (_, body) = h(code).unwrap();
        assert_eq!(body.matches('\n').count(), code.matches('\n').count());
    }

    #[test]
    fn leaves_dynamic_meta_nested_and_quoted() {
        assert!(h("const m = await import('./h.js'); return m;").is_none());
        assert!(h("return import.meta;").is_none());
        assert!(h("const s = \"import {x} from 'y'\"; return s;").is_none());
        assert!(h("const s = `import {x} from 'y' ${1}`; return s;").is_none());
        assert!(h("// import {x} from 'y'\nreturn 1;").is_none());
        assert!(h("/* import {x} from 'y' */ return 1;").is_none());
        assert!(h("if (a) { import_ = 1 } return o.import;").is_none());
        assert!(h("const r = /import 'x'/; return r;").is_none());
    }

    #[test]
    fn import_attributes_are_included() {
        let (hd, _) = h("import d from './d.json' with { type: 'json' };").unwrap();
        assert!(hd.contains("with"));
    }
}
