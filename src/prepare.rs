//! JavaScript input preparation, ported from Roadroller's JS/eval path.
//! Copyright 2021 Kang Seonghoon, MIT license. See LICENSE.txt.

mod lexer;

use lexer::Kind;
use std::borrow::Cow;
use std::cmp::Reverse;
use std::collections::HashMap;
use std::fmt::Write;

#[derive(Clone, Debug)]
pub struct Prepared {
    /// ASCII packed stream before prediction (dictionary followed by program).
    pub code: String,
    /// Dictionary entries in decoding order.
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
        // Use one delimiter for simple keys and values without introducing escapes.
        if kind == Kind::Quoted('\'') && !text.contains(['"', '\\']) {
            return Cow::Owned(text.replace('\'', "\""));
        }
        return Cow::Borrowed(text);
    }
    out.push_str(&text[from..]);
    Cow::Owned(out)
}

fn separator(kind: Kind, left: &str, next: Kind, right: &str) -> bool {
    (next == Kind::Id && matches!(kind, Kind::Id | Kind::Number | Kind::Regex))
        // Give destructuring declarations the same prefix as ordinary declarations.
        || (matches!(right, "{" | "[") && matches!(left, "var" | "let" | "const"))
        || (kind == Kind::Id && next == Kind::Number && !right.starts_with('.'))
        || (kind == Kind::Number && right == "." && left.bytes().all(|b| b.is_ascii_digit() || b == b'_'))
        || (left == "/" && right.starts_with('/'))
        || matches!((left, right), ("+", "+" | "++") | ("-", "-" | "--") | ("!", "--") | ("--", ">"))
}

// Count literal spellings in strings and templates as well as executable code.
// Rank repeated words by bytes saved, breaking ties by first appearance.
fn rank_words(text: &str, limit: usize) -> Vec<String> {
    let mut counts = HashMap::new();
    for part in text.split(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '$' | '_' | '\\')) {
        let word = part.trim_start_matches(|c: char| c.is_ascii_digit());
        if word.len() > 1 {
            let order = counts.len();
            counts.entry(word).or_insert((0usize, order)).0 += 1;
        }
    }
    let mut ranked: Vec<_> = counts
        .into_iter()
        .filter_map(|(word, (count, order))| {
            (count > 1).then_some((Reverse((word.len() - 1) * (count - 1)), order, word))
        })
        .collect();
    ranked.sort_unstable();
    ranked.into_iter().take(limit).map(|(_, _, word)| word.to_owned()).collect()
}

// Normalization and word ranking depend on the quote model, but every
// dictionary size for that model can start from the same program.
pub(crate) struct Program {
    text: String,
    words: Vec<String>,
    free: Vec<u8>,
    restore_unicode: bool,
}

impl Program {
    pub fn new(source: &str, dynamic_models: bool) -> Result<Self, String> {
        let mut text = String::with_capacity(source.len());
        let (mut previous, mut start) = (Kind::Other, 0);
        let mut after_return = false;
        let mut returns = Vec::new();
        lexer::tokenize(source, |kind, raw, depth| {
            // A uniform return(...) gives the mixer a predictable context.
            // Wait for an unambiguous end at the same nesting depth. A line
            // break could end the statement before the next semicolon.
            if raw == "\n" {
                returns.clear();
            } else if let Some(&(level, from)) = returns.last()
                && depth == level
                && matches!(raw, ";" | "}")
            {
                text.replace_range(from..from + 1, "(");
                text.push(')');
                returns.pop();
            }
            let word = normalize(kind, raw, dynamic_models);
            // Reserve one space in place of each opening parenthesis.
            // Nested returns can then be wrapped without shifting text.
            if after_return && (kind != Kind::Other || matches!(raw, "[" | "{" | "!" | "+" | "-" | "~")) {
                returns.push((depth, text.len()));
                text.push(' ');
            } else if separator(previous, &text[start..], kind, &word) {
                text.push(' ');
            }
            // Exclude member names, property keys, fields and methods.
            after_return = raw == "return" && matches!(&text[start..], "{" | "}" | ";" | ")");
            previous = kind;
            start = text.len();
            text.push_str(&word);
        })?;
        if text.is_empty() {
            return Err("No JavaScript to pack".into());
        }
        debug_assert!(text.is_ascii());

        let reserved = if dynamic_models { " '\"`" } else { " " };
        let mut used = [false; 128];
        for b in text.bytes().chain(reserved.bytes()) {
            used[b as usize] = true;
        }
        let free: Vec<_> = (0..128u8).filter(|&b| !used[b as usize]).collect();
        let words = rank_words(&text, free.len());
        Ok(Self { text, words, free, restore_unicode: used[0] })
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn word_count(&self) -> usize {
        self.words.len()
    }

    pub fn abbreviate(&self, n: usize, order: &[u8]) -> Prepared {
        // Resolve saved ranks against the current input. An edit may remove
        // words or use formerly free markers. Empty order means rank order.
        let count = if order.is_empty() { self.words.len() } else { order.len() };
        let n = n.min(self.words.len());
        let mut abbrs = Vec::with_capacity(n);
        let mut program = Cow::Borrowed(self.text.as_str());
        let mut code = String::with_capacity(program.len());
        for i in 0..count {
            if abbrs.len() == n {
                break;
            }
            let rank = order.get(i).map_or(i, |&rank| usize::from(rank));
            let Some(word) = self.words.get(rank) else { continue };
            // An earlier replacement may have consumed part of this word.
            // Markers are absent from both the program and all dictionary entries.
            if program.matches(word).nth(1).is_none() {
                continue;
            }
            let byte = self.free[abbrs.len()];
            let marker = char::from(byte);
            program = Cow::Owned(program.replace(word, marker.encode_utf8(&mut [0; 4])));
            code.push_str(word);
            code.push(marker);
            abbrs.push((word.clone(), byte));
        }
        code.push_str(&program);
        Prepared { code, abbrs, max_abbreviations: self.words.len(), restore_unicode: self.restore_unicode }
    }
}

pub fn prepare(source: &str, dynamic_models: bool, num_abbreviations: usize) -> Result<Prepared, String> {
    Ok(Program::new(source, dynamic_models)?.abbreviate(num_abbreviations, &[]))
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
            ("let{x}=a;const[y]=b", "let {x}=a;const [y]=b"),
            ("return/*\n*/42; x/*\u{2028}*/++y", "return\n42;x\n++y"),
            ("function f(){return x\n++y}", "function f(){return x\n++y}"),
            ("function f(){return x=>{return x}}", "function f(){return(x=>{return(x)})}"),
            ("function f(s){if(s)return {a:/}/.test(s)};return}", "function f(s){if(s)return({a:/}/.test(s)});return}"),
            ("class C{return=0; x(){return (this.return)}}", "class C{return=0;x(){return(this.return)}}"),
            ("obj.return[key];({return:1,return(){return;}})", "obj.return[key];({return:1,return(){return;}})"),
            ("var x/*\n*/ /[' ]/.test(x)", "var x\n/[' ]/.test(x)"),
            ("x=12\n/3/2", "x=12\n/3/2"),
            ("x=12\n/(3/2); import('x')", "x=12\n/(3/2); import('x')"),
            ("let x\n/import.meta/.test(x); obj?.import.meta", "let x\n/import.meta/.test(x); obj?.import.meta"),
            ("function f(){return\n{}/import.meta/}", "function f(){return\n{}/import.meta/}"),
            (r#"var await=6;var n=await/(3/2);"import";n"#, r#"var await=6;var n=await/(3/2);"import";n"#),
            (r#"var yield=6;yield/(3/2);"import""#, r#"var yield=6;yield/(3/2);"import""#),
            ("for (const of of /a +b/.source) f(of)", "for(const of of/a +b/.source)f(of)"),
            (r"x?.default / 2; \u{61} / 2", r"x?.default/2;\u{61}/2"),
            ("class A { #x=4; y(){return this.#x / 2} }", "class A{#x=4;y(){return(this.#x/2)}}"),
            ("`x${a ? `${b}` : {c:d}.c}a${y}z`", "`x${a?`${b}`:{c:d}.c}a${y}z`"),
        ] {
            assert_eq!(prepare(raw, true, 0).unwrap().code, expected);
        }
    }

    #[test]
    fn dictionary_ties_and_adjacent_identifiers() {
        let program = Program::new("var key = 3;var key = 2;", true).unwrap();
        let packed = program.abbreviate(64, &[]);
        assert_eq!(packed.abbrs, [("var".into(), 0), ("key".into(), 1)]);
        assert_eq!(packed.code, "var\0key\x01\0 \x01=3;\0 \x01=2;");

        let limited = program.abbreviate(1, &[]);
        assert_eq!(limited.max_abbreviations, 2);
        assert_eq!(limited.code, "var\0\0 key=3;\0 key=2;");

        let custom = program.abbreviate(64, &[255, 1, 1, 0]);
        assert_eq!(custom.abbrs, [("key".into(), 0), ("var".into(), 1)]);
        assert_eq!(custom.code, "key\0var\x01\x01 \0=3;\x01 \0=2;");
        assert_eq!(program.abbreviate(1, &[1, 0]).abbrs, [("key".into(), 0)]);
        let edited = Program::new("key+key+String.raw`\0`", true).unwrap().abbreviate(64, &[1, 0]);
        assert_eq!(edited.abbrs, [("key".into(), 1)]);
        assert!(edited.restore_unicode);

        let ranked = prepare("for(key in target){}for(key in target){}", false, 4).unwrap();
        assert_eq!(ranked.abbrs, [("target".into(), 0), ("for".into(), 1), ("key".into(), 2), ("in".into(), 3)]);
    }

    #[test]
    fn unicode_normalization_and_quote_modes() {
        let code = |s, quotes| prepare(s, quotes, 0).unwrap().code;
        let s = "// abc\n\nconst a=\"☕🚀\"; /* ignore */\r\n\r\nlet b=1;\n";
        assert_eq!(code(s, true), "\nconst a=\"\\u2615\\ud83d\\ude80\";\nlet b=1;");
        assert_eq!(code(r"var \u0061=2;let π=3;let 𝔘=4;", false), r"var \u0061=2;let \u03c0=3;let \u{1d518}=4;");
        assert_eq!(code("let \u{558}\u{5c8}=1;", false), r"let \u0558\u05c8=1;");

        let repeated = prepare("let café=1;café", true, 64).unwrap();
        assert_eq!(repeated.abbrs, [(r"caf\u00e9".into(), 0)]);
        assert!(!repeated.restore_unicode);

        let q = r#"const q="a\"b";const s='foo\'bar';"#;
        assert_eq!(code(r#"x={'key':'value',y:'"'}"#, true), r#"x={"key":"value",y:'"'}"#);
        assert_eq!(code(q, true), r#"const q="a\x22b";const s='foo\x27bar';"#);
        assert_eq!(code(q, false), q);
    }

    #[test]
    fn observable_literal_spelling() {
        let source = "String.raw`α${1}\0abcd${2}🚀\\``+/π'/u.source+\"\\π\"";
        for quotes in [false, true] {
            // An ambiguous slash preserves the entire suffix, including whitespace and comments.
            for raw in [
                "if(x){}/import.meta/.test('import.meta');  /* import.meta */\n`import.meta`; obj.import.meta",
                "function f(){}/import.meta/.test('x')",
                "label:{}/import.meta/.test('x')",
                "switch(x){case 1:{}/import.meta/.test('x')}",
                "async function f(){await/import.meta/.test('x')}",
                "function*f(){yield/import.meta/.test('x')}",
                "var await\n/import.meta/.test('x')",
                "var x,y\n/import.meta/.test('x')",
                "const o={async(){var await=6;await/(3/2);'import.meta'}}",
                "const f=async()=>await/import.meta/.test('x')",
                "const f=async x=>{await/import.meta/.test(x)}",
                "async function f(){const g=()=>0\nawait/import.meta/.test('x')}",
                "function*f(){let g=()=>()=>0\nyield/import.meta/.test('x')}",
                "const f=async()=>x\n+(await/import.meta/.test(x))",
                "const f=async()=>x\n.method(await/import.meta/.test(x))",
                "const f=async()=>x\ninstanceof(await/import.meta/)",
                "const f=async()=>x\nin(await/import.meta/)",
                "async function f(){const o={x:g(await/import.meta/)}}",
                "const o={async catch(){await/import.meta/.test('x')},*switch(){yield/import.meta/}}",
                "class C{static async for(){await/import.meta/}*if(){yield/import.meta/}}",
                "class C{async*while(){await/import.meta/;yield/import.meta/}}",
                "async function f(){if(x){await/import.meta/}try{}catch(e){await/import.meta/}}",
                "const o={async f(){await/import.meta/.test('x')},*g(){yield/import.meta/}}",
                "class C{async*[f](){await/import.meta/.test('x');yield/import.meta/}}",
                "class C extends mixin(B){}/import.meta/.test('x')",
            ] {
                assert_eq!(prepare(raw, quotes, 0).unwrap().code, raw);
            }
            let p = prepare(source, quotes, 0).unwrap();
            assert!(p.restore_unicode);
            assert_eq!(
                p.code.replace('\0', "|"),
                r#"String.raw`|03b1${1}|0000abcd${2}|d83d|de80\``+/|03c0'/u.source+"\|03c0""#
            );
        }
    }

    #[test]
    fn rejects_invalid_eval_input() {
        for input in ["/*", "/*empty*/", "/*/", "'unfinished", "`unterminated", "`a${x", "let x=/[abc/;"] {
            assert!(prepare(input, true, 0).is_err(), "{input}");
        }
        for input in [
            "import.meta.url",
            "if(true){} /x/.test('x'); console.log(import.meta.url)",
            "async function f(){const g=()=>0\nawait /import.meta/.test('x');import.meta.url}",
            "const o={async catch(){await /import.meta/.test('x');return import.meta.url}}",
            "async function f(){function g(x=import.meta.url){}}",
            "let x\n/a/.test(x); if(x){} /b/.test(x); import /* gap */ .meta",
            "async function f(){await /a/.test('a'); return `${import.meta.url}`}",
            "x=12\n/3/2; import.meta.url",
            "x=12\n/import.meta.url.length/2",
            "const n={}/import.meta.url.length/2",
            "function f(){return {} / import.meta.url.length / 2}",
            "const result = false ? 1 : {} / import.meta.url.length / 2;",
            "const n=function(){} / import.meta.url.length / 2",
            "const n=async function* f(x=foo()){} / import.meta.url.length / 2",
            "const n=class {} / import.meta.url.length / 2",
            "const n=class A extends mixin(B){} / import.meta.url.length / 2",
            "class A extends import.meta.Base {}",
            "const n={x:{} / import.meta.url.length / 2}",
            "const n=1 + {} / import.meta.url.length / 2",
            "const n=(x,y\n/import.meta.url.length/2)",
            "function f(){return x,y\n/import.meta.url.length/2}",
            "for(;{} / import.meta.url.length / 2;)break",
            "async function f(){return await {} / import.meta.url.length / 2}",
            "function* f(){yield {} / import.meta.url.length / 2}",
            "if(x){} /x/.test(x); const n=function(){} / import /* comment */ .meta.url.length / 2",
        ] {
            assert!(prepare(input, true, 0).unwrap_err().contains("bundle import.meta"), "{input}");
        }
    }
}
