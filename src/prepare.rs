//! JavaScript input preparation, ported from Roadroller's JS/eval path.
//! Copyright 2021 Kang Seonghoon, MIT license. See LICENSE.txt.

#[path = "lexer.rs"]
mod lexer;

use lexer::Kind;
use std::borrow::Cow;
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::fmt::Write;

#[derive(Clone, Debug)]
pub struct Prepared {
    /// ASCII packed stream before prediction (dictionary followed by program).
    pub code: String,
    /// Dictionary entries in decoding order, without the separator spaces.
    pub abbrs: Vec<(String, u8)>,
    pub max_abbreviations: usize,
    /// Restore NUL-prefixed UTF-16 units after expanding the dictionary.
    pub restore_unicode: bool,
}

// Keep raw source, including regexes and tagged templates, intact through
// the ASCII predictor. Transport non-ASCII and NUL as marked UTF-16 units.
fn normalize(kind: Kind, text: &str, quotes: bool) -> Cow<'_, str> {
    if matches!(kind, Kind::Number | Kind::Other)
        || (kind == Kind::Id && text.is_ascii())
        || (matches!(kind, Kind::Raw | Kind::Regex) && text.is_ascii() && !text.contains('\0'))
    {
        return Cow::Borrowed(text);
    }

    let mut out = String::new();
    let mut from = 0;
    let mut escaped = false;
    for (i, c) in text.char_indices() {
        if quotes && escaped && kind == Kind::Quoted(c) {
            out.push_str(&text[from..i - 1]);
            write!(out, "\\x{:02x}", c as u8).unwrap();
        } else if !c.is_ascii() || c == '\0' {
            out.push_str(&text[from..i]);
            if kind == Kind::Id && c.len_utf16() == 2 {
                write!(out, "\\u{{{:x}}}", c as u32).unwrap();
            } else {
                let raw = escaped || matches!(kind, Kind::Raw | Kind::Regex);
                let prefix = if raw { "\0" } else { "\\u" };
                for unit in c.encode_utf16(&mut [0; 2]) {
                    write!(out, "{prefix}{unit:04x}").unwrap();
                }
            }
        } else {
            escaped = !escaped && c == '\\';
            continue;
        }
        escaped = false;
        from = i + c.len_utf8();
    }

    if from == 0 {
        return Cow::Borrowed(text);
    }
    out.push_str(&text[from..]);
    Cow::Owned(out)
}

fn separator(kind: Kind, left: &str, next: Kind, right: &str) -> bool {
    (next == Kind::Id && matches!(kind, Kind::Id | Kind::Number | Kind::Regex))
        || (kind == Kind::Id && next == Kind::Number && !right.starts_with('.'))
        || (kind == Kind::Number && right == "." && left.bytes().all(|b| b.is_ascii_digit() || b == b'_'))
        || (left == "/" && right.starts_with('/'))
        || matches!((left, right), ("+", "+" | "++") | ("-", "-" | "--") | ("!", "--") | ("--", ">"))
}

// One dictionary space separates every occurrence of a pair. Pick the most
// useful space first, breaking ties by character then preferring trailing.
fn after(c: u8) -> usize {
    c as usize * 2
}

fn before(c: u8) -> usize {
    after(c) + 1
}

fn cover(mut pairs: HashSet<(usize, usize)>, spaces: &mut [bool; 256]) {
    loop {
        pairs.retain(|&(a, b)| !spaces[a] && !spaces[b]);
        if pairs.is_empty() {
            return;
        }

        let mut hits = [0; 256];
        for &(a, b) in &pairs {
            hits[a] += 1;
            hits[b] += 1;
        }
        let best = (0..hits.len()).rev().max_by_key(|&i| hits[i]).unwrap();
        spaces[best] = true;
    }
}

pub fn prepare(source: &str, dynamic_models: bool, num_abbreviations: usize) -> Result<Prepared, String> {
    let mut free = [true; 128];
    free[b' ' as usize] = false;
    if dynamic_models {
        for &c in b"'\"`" {
            free[c as usize] = false;
        }
    }

    let mut parts = Vec::with_capacity(source.len() / 2);
    lexer::tokenize(source, |kind, raw| {
        let text = normalize(kind, raw, dynamic_models);
        for b in text.bytes() {
            free[b as usize] = false;
        }
        parts.push((kind, text));
    })?;

    // Rank the same ASCII spelling the dictionary replaces. Break ties by source order.
    let mut ids = HashMap::new();
    for (kind, text) in &parts {
        if *kind == Kind::Id && text.len() > 1 {
            let order = ids.len();
            ids.entry(text.as_ref()).or_insert((0usize, order)).0 += 1;
        }
    }

    let mut words: Vec<_> = ids
        .into_iter()
        .filter_map(|(id, (count, order))| (count > 1).then_some((Reverse(id.len() * (count - 1)), order, id)))
        .collect();
    words.sort_unstable();

    let chars = (0..128u8).filter(|&b| free[b as usize]);
    let max_abbreviations = words.len().min(chars.clone().count());
    let limit = num_abbreviations.min(max_abbreviations);
    let mut entries = HashMap::with_capacity(limit);
    let mut abbrs = Vec::with_capacity(limit);
    for ((_, _, id), b) in words.into_iter().zip(chars).take(limit) {
        entries.insert(id, b);
        abbrs.push((id.to_string(), b));
    }

    let mut program = String::with_capacity(source.len());
    let (mut last_kind, mut last, mut last_abbr) = (Kind::Other, "", None);
    let mut spaces = [false; 256];
    let mut pairs = HashSet::new();
    for (kind, text) in &parts {
        let abbr = if *kind == Kind::Id && text.len() > 1 { entries.get(text.as_ref()).copied() } else { None };
        if separator(last_kind, last, *kind, text) {
            match (last_abbr, abbr) {
                (Some(a), Some(b)) => {
                    pairs.insert((after(a), before(b)));
                }
                (Some(a), None) => spaces[after(a)] = true,
                (None, Some(b)) => spaces[before(b)] = true,
                (None, None) => program.push(' '),
            }
        }

        if let Some(b) = abbr {
            program.push(b as char);
        } else {
            program.push_str(text);
        }
        (last_kind, last, last_abbr) = (*kind, text, abbr);
    }
    cover(pairs, &mut spaces);

    let mut code = String::with_capacity(program.len() + 8 * abbrs.len());
    for (id, b) in &abbrs {
        if spaces[before(*b)] {
            code.push(' ');
        }
        code.push_str(id);
        if spaces[after(*b)] {
            code.push(' ');
        }
        code.push(*b as char);
    }
    code.push_str(&program);

    if code.is_empty() {
        return Err("No JavaScript to pack".into());
    }
    debug_assert!(code.is_ascii());
    Ok(Prepared { code, abbrs, max_abbreviations, restore_unicode: !free[0] })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expression_context_and_token_boundaries() {
        for (raw, expected) in [
            (
                "const value = a + +b / /a/.test(c); const value = a - -b;",
                "const value=a+ +b/ /a/.test(c);const value=a- -b;",
            ),
            (
                "a / b / c; if (x) /foo/ in obj; obj.if(x) / 2; value = {} / 3;",
                "a/b/c;if(x)/foo/ in obj;obj.if(x)/2;value={}/3;",
            ),
            (r#"if(a) /["'\/]/g.test(b); x/=3"#, r#"if(a)/["'\/]/g.test(b);x/=3"#),
            (
                "const c=[0xffn,1_000.2_0e-2,0b1_1n,.5,007]; c?.[0] ?? 1",
                "const c=[0xffn,1_000.2_0e-2,0b1_1n,.5,007];c?.[0]??1",
            ),
            ("x + ++y; x - --y", "x+ ++y;x- --y"),
            ("1 in a; 42 .toString(); 42..toString()", "1 in a;42 .toString();42..toString()"),
            ("/x/i instanceof RegExp", "/x/i instanceof RegExp"),
            ("return/*\n*/42; x/*\u{2028}*/++y", "return\n42;x\n++y"),
            ("for (const of of /a +b/.source) f(of)", "for(const of of/a +b/.source)f(of)"),
            (r"x?.default / 2; \u{61} / 2", r"x?.default/2;\u{61}/2"),
            ("class A { #x=4; y(){return this.#x / 2} }", "class A{#x=4;y(){return this.#x/2}}"),
            ("`x${a ? `${b}` : {c:d}.c}a${y}z`", "`x${a?`${b}`:{c:d}.c}a${y}z`"),
        ] {
            assert_eq!(prepare(raw, true, 0).unwrap().code, expected);
        }
    }

    #[test]
    fn dictionary_ties_and_adjacent_identifiers() {
        let src = "var key = 3;var key = 2;";
        let packed = prepare(src, true, 64).unwrap();
        assert_eq!(packed.abbrs, [("var".into(), 0), ("key".into(), 1)]);
        assert_eq!(packed.code, "var \0key\x01\0\x01=3;\0\x01=2;");

        let limited = prepare(src, true, 1).unwrap();
        assert_eq!(limited.max_abbreviations, 2);
        assert_eq!(limited.code, "var \0\0key=3;\0key=2;");

        let ranked = prepare("for(key in target){}for(key in target){}", false, 4).unwrap();
        assert_eq!(ranked.abbrs, [("target".into(), 0), ("for".into(), 1), ("key".into(), 2), ("in".into(), 3)]);
    }

    #[test]
    fn unicode_normalization_and_quote_modes() {
        let code = |s, quotes| prepare(s, quotes, 0).unwrap().code;
        let s = "// abc\n\nconst a=\"☕🚀\"; /* ignore */\r\n\r\nlet b=1;\n";
        assert_eq!(code(s, true), "\nconst a=\"\\u2615\\ud83d\\ude80\";\nlet b=1;");
        assert_eq!(code(r"var \u0061=2;let π=3;let 𝔘=4;", false), r"var \u0061=2;let \u03c0=3;let \u{1d518}=4;");

        let repeated = prepare("let café=1;café", true, 64).unwrap();
        assert_eq!(repeated.abbrs, [(r"caf\u00e9".into(), 0)]);
        assert!(!repeated.restore_unicode);

        let q = r#"const q="a\"b";const s='foo\'bar';"#;
        assert_eq!(code(q, true), r#"const q="a\x22b";const s='foo\x27bar';"#);
        assert_eq!(code(q, false), q);
    }

    #[test]
    fn observable_literal_spelling() {
        let source = "String.raw`α${1}\0abcd${2}🚀\\``+/π'/u.source+\"\\π\"";
        for quotes in [false, true] {
            let p = prepare(source, quotes, 0).unwrap();
            assert!(p.restore_unicode);
            assert_eq!(
                p.code.replace('\0', "|"),
                r#"String.raw`|03b1${1}|0000abcd${2}|d83d|de80\``+/|03c0'/u.source+"\|03c0""#
            );
        }
    }

    #[test]
    fn rejects_unclosed_tokens_and_empty_programs() {
        for input in ["/*", "/*empty*/", "/*/", "'unfinished", "`unterminated", "`a${x", "let x=/[abc/;"] {
            assert!(prepare(input, true, 0).is_err(), "{input}");
        }
    }
}
