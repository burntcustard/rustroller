//! JS/eval tokenizer for minified JavaScript, ported from Roadroller's no-JSX
//! js-tokens. Copyright 2014–2020 Simon Lydell, MIT license.

use unicode_id_start::{is_id_continue, is_id_start};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Kind {
    Id,
    Number,
    Quoted(char),
    Raw,
    Regex,
    Other,
}

#[derive(PartialEq)]
enum Group {
    Parens,
    Control,
    ForHeader,
    Brackets,
    Braces(Context),
    Interpolation,
}

// Track whether a slash can open a regular expression.
#[derive(Clone, Copy, PartialEq)]
enum Context {
    Start,
    // Both preserve ambiguous source verbatim. The preferred reading
    // only affects validation of the remaining tokens.
    MaybeRegex,
    MaybeDivision,
    Jump,
    ControlWord,
    ForWord,
    Member,
    Import,
    Value,
}

fn line_end(c: char) -> bool {
    matches!(c, '\r' | '\n' | '\u{2028}' | '\u{2029}')
}

fn digits(bytes: &[u8], start: usize, radix: u32) -> usize {
    let mut i = start;
    loop {
        let next = i + usize::from(i > start && bytes.get(i) == Some(&b'_'));
        if !bytes.get(next).is_some_and(|&b| (b as char).is_digit(radix)) {
            return i;
        }
        i = next + 1;
    }
}

fn number(bytes: &[u8]) -> usize {
    let mut i;
    if bytes[0] == b'0' {
        let radix = match bytes.get(1) {
            Some(b'X' | b'x') => 16,
            Some(b'O' | b'o') => 8,
            Some(b'B' | b'b') => 2,
            Some(b'n') => return 2,
            _ => 0,
        };
        if radix > 0 {
            let end = digits(bytes, 2, radix);
            if end > 2 {
                return end + usize::from(bytes.get(end) == Some(&b'n'));
            }
        }

        // A leading zero disallows separators and may introduce legacy octal.
        i = bytes.iter().take_while(|b| b.is_ascii_digit()).count();
        if i > 1 && bytes[..i].iter().all(|&b| b <= b'7') {
            return i;
        }
    } else {
        i = digits(bytes, 0, 10);
        if bytes.get(i) == Some(&b'n') {
            return i + 1;
        }
    }

    if bytes.get(i) == Some(&b'.') {
        i = digits(bytes, i + 1, 10);
    }
    if matches!(bytes.get(i), Some(b'e' | b'E')) {
        let exp = i + 1 + usize::from(matches!(bytes.get(i + 1), Some(b'+' | b'-')));
        let end = digits(bytes, exp, 10);
        if end > exp {
            return end;
        }
    }
    i
}

fn punct(bytes: &[u8]) -> Option<usize> {
    let n = match bytes {
        [b'.', b'.', b'.', ..] => return Some(3),
        [b'+', b'+', ..] | [b'-', b'-', ..] | [b'=', b'>', ..] => return Some(2),
        [b'?', b'.', ..] if !bytes.get(2).is_some_and(u8::is_ascii_digit) => return Some(2),
        [b'>', b'>', b'>', ..] => 3,
        [b'!' | b'=', b'=', ..] => 2,
        [a, b, ..] if a == b && b"&|?*<>".contains(a) => 2,
        [b'+' | b'-' | b'%' | b'&' | b'|' | b'^' | b'*' | b'<' | b'>' | b'!' | b'=' | b'/', ..] => 1,
        [b'.' | b'?' | b'~' | b',' | b':' | b';' | b'[' | b']' | b'(' | b')' | b'{' | b'}', ..] => return Some(1),
        _ => return None,
    };
    Some(n + usize::from(bytes.get(n) == Some(&b'=')))
}

fn escaped_id(bytes: &[u8]) -> Option<usize> {
    let rest = bytes.strip_prefix(b"\\u")?;
    if let Some(braced) = rest.strip_prefix(b"{") {
        let n = braced.iter().take_while(|b| b.is_ascii_hexdigit()).count();
        return (n > 0 && braced.get(n) == Some(&b'}')).then_some(n + 4);
    }
    rest.get(..4)?.iter().all(u8::is_ascii_hexdigit).then_some(6)
}

fn identifier(s: &str, flags: bool) -> usize {
    let mut i = 0;
    while let Some(c) = s[i..].chars().next() {
        let valid = if i == 0 && !flags { is_id_start(c) } else { is_id_continue(c) };
        if valid || matches!(c, '$' | '_') {
            i += c.len_utf8();
        } else if c == '\\' && !flags {
            let Some(n) = escaped_id(&s.as_bytes()[i..]) else { break };
            i += n;
        } else {
            break;
        }
    }
    i
}

fn regex(s: &str) -> Option<usize> {
    let mut class = false;
    let mut chars = s.char_indices().skip(1);
    while let Some((i, c)) = chars.next() {
        match c {
            '\\' => {
                if line_end(chars.next()?.1) {
                    return None;
                }
            }
            '[' => class = true,
            ']' => class = false,
            '/' if !class => return Some(i + 1 + identifier(&s[i + 1..], true)),
            _ if line_end(c) => return None,
            _ => {}
        }
    }
    None
}

fn quoted(bytes: &[u8], quote: u8) -> Option<usize> {
    let mut i = 1;
    while let Some(&b) = bytes.get(i) {
        i += 1;
        match b {
            _ if b == quote => return Some(i),
            b'$' if quote == b'`' && bytes.get(i) == Some(&b'{') => return Some(i + 1),
            b'\r' | b'\n' if quote != b'`' => return None,
            b'\\' => i += if bytes[i..].starts_with(b"\r\n") { 2 } else { 1 },
            _ => {}
        }
    }
    None
}

pub(super) fn tokenize<'a>(input: &'a str, mut emit: impl FnMut(Kind, &'a str, usize)) -> Result<(), String> {
    use Context::*;

    let mut stack = Vec::new();
    let mut context = Start;
    let mut previous = "";
    let mut binding = false;
    let mut verbatim = false;
    let mut newline = false;
    let mut line_start = true;
    let mut postfix = false;
    let mut i = 0;

    while i < input.len() {
        let s = &input[i..];
        let bytes = s.as_bytes();
        let c = s.chars().next().unwrap();
        let error = || format!("invalid or unclosed JavaScript token at byte {i}");

        // Classic scripts accept <!-- anywhere, but --> only before a line's first token.
        if s.starts_with("//")
            || s.starts_with("<!--")
            || (line_start && s.starts_with("-->"))
            || (i == 0 && s.starts_with("#!"))
        {
            i += s.find(line_end).unwrap_or(s.len());
            continue;
        }

        if c == '\u{feff}' || (c.is_whitespace() && c != '\u{85}') || s.starts_with("/*") {
            let n = match s.strip_prefix("/*") {
                Some(comment) => 4 + comment.find("*/").ok_or_else(error)?,
                None => c.len_utf8(),
            };

            // A line terminator inside a block comment also triggers semicolon insertion.
            if s[..n].contains(line_end) {
                newline = true;
                line_start = true;
                postfix = false;
                if context == Jump {
                    context = Start;
                } else if context == Value {
                    // After a bare declaration a slash starts a new statement
                    // (let x\n/re/). After an expression it may still divide.
                    context = if binding { MaybeRegex } else { MaybeDivision };
                }
            }
            i += n;
            continue;
        }

        // Delay until the next token to collapse blank lines and drop trailing newlines.
        if newline && !verbatim {
            emit(Kind::Other, "\n", stack.len());
        }
        line_start = false;

        // A closing brace may end a statement or an expression. Likewise
        // await and yield may be identifiers. If both slash readings are
        // possible, preserve the suffix once. Keep scanning for import.meta
        // with the same rules for comments, strings and template expressions.
        let pattern = match (c, context) {
            ('/', Start) => Some(regex(s).ok_or_else(error)?),
            ('/', MaybeRegex | MaybeDivision) => {
                let n = regex(s);
                if !verbatim && n.is_some() {
                    emit(Kind::Raw, s, stack.len());
                    if !s.contains("import") {
                        return Ok(());
                    }
                    verbatim = true;
                }
                n.filter(|_| context == MaybeRegex)
            }
            _ => None,
        };

        let depth = stack.len();
        let (n, kind, next) = if let Some(n) = pattern {
            (n, Kind::Regex, Value)
        } else if c == '\'' || c == '"' {
            (quoted(bytes, bytes[0]).ok_or_else(error)?, Kind::Quoted(c), Value)
        } else if c == '`' || (c == '}' && stack.last() == Some(&Group::Interpolation)) {
            let n = quoted(bytes, b'`').ok_or_else(error)?;
            if c == '}' {
                stack.pop();
            }
            if bytes[n - 1] == b'{' {
                stack.push(Group::Interpolation);
                (n, Kind::Raw, Start)
            } else {
                (n, Kind::Raw, Value)
            }
        } else if c.is_ascii_digit() || (c == '.' && bytes.get(1).is_some_and(u8::is_ascii_digit)) {
            (number(bytes), Kind::Number, Value)
        } else if let Some(n) = punct(bytes) {
            let next = match &s[..n] {
                "(" => {
                    stack.push(match context {
                        ForWord => Group::ForHeader,
                        ControlWord => Group::Control,
                        _ => Group::Parens,
                    });
                    Start
                }
                ")" => match stack.pop() {
                    Some(Group::ForHeader | Group::Control) => Start,
                    Some(Group::Parens) => Value,
                    _ => return Err(error()),
                },

                "[" => {
                    stack.push(Group::Brackets);
                    Start
                }
                "]" => match stack.pop() {
                    Some(Group::Brackets) => Value,
                    _ => return Err(error()),
                },

                "{" => {
                    // A slash after an object literal can divide by import.meta.
                    // A newline after return starts a new statement instead.
                    let after = match previous {
                        "return" if !newline => MaybeDivision,
                        "=" | "(" | "[" | "," | "?" | "throw" => MaybeDivision,
                        _ => MaybeRegex,
                    };
                    stack.push(Group::Braces(after));
                    Start
                }
                "}" => match stack.pop() {
                    Some(Group::Braces(after)) => after,
                    _ => return Err(error()),
                },

                ";" => {
                    if let Some(group @ Group::ForHeader) = stack.last_mut() {
                        *group = Group::Control;
                    }
                    Start
                }
                "." if context == Import => {
                    return Err("bundle import.meta before packing: eval cannot access module metadata".into());
                }
                "." | "?." => Member,
                "++" | "--" if !postfix => Start,
                "++" | "--" => Value,
                _ => Start,
            };
            (n, Kind::Other, next)
        } else {
            let private = usize::from(c == '#');
            let n = private + identifier(&s[private..], false);
            if n == private {
                return Err(error());
            }

            let next = match &s[..n] {
                _ if context == Member => Value,
                _ if context == Jump => Start,
                "import" => Import,
                "for" => ForWord,
                "await" if context == ForWord => ForWord,
                "if" | "while" | "with" => ControlWord,
                "var" | "let" | "const" if stack.last() == Some(&Group::ForHeader) => Start,
                "of" | "in"
                    if matches!(context, Value | MaybeRegex | MaybeDivision)
                        && stack.last() == Some(&Group::ForHeader) =>
                {
                    *stack.last_mut().unwrap() = Group::Control;
                    Start
                }
                "break" | "continue" => Jump,
                "await" | "yield" => MaybeRegex,
                "return" | "throw" | "else" | "debugger" | "extends" | "case" | "default" | "delete" | "do" | "in"
                | "instanceof" | "new" | "typeof" | "void" => Start,
                _ => Value,
            };
            (n, Kind::Id, next)
        };

        newline = false;
        context = next;
        postfix = matches!(context, Value | MaybeRegex | MaybeDivision | ControlWord | ForWord);
        binding = kind == Kind::Id && matches!(previous, "let" | "var" | ",");
        previous = &s[..n];
        if !verbatim {
            emit(kind, previous, depth);
        }
        i += n;
    }

    if !stack.is_empty() {
        return Err("unterminated JavaScript group or template".into());
    }
    Ok(())
}
