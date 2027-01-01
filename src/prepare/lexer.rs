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
    Parens { async_arrow: bool },
    Parameters(Function),
    Control,
    ForHeader,
    Brackets(Option<Function>),
    Block,
    Object,
    Function(Function),
    Arrow(Function),
    Conditional,
    Heritage { expression: bool },
    Class { expression: bool },
    Interpolation,
}

#[derive(Clone, Copy, Default, PartialEq)]
struct Function {
    expression: bool,
    asynchronous: bool,
    generator: bool,
}

impl Function {
    fn keyword(self, word: &str) -> bool {
        if word == "await" { self.asynchronous } else { self.generator }
    }
}

// Track whether a slash can open a regular expression.
#[derive(Clone, Copy, PartialEq)]
enum Context {
    Statement,
    Expression,
    FunctionHead(Function),
    FunctionBody(Function),
    ClassHead { expression: bool },
    Jump,
    ControlWord,
    ForWord,
    Member,
    Property,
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

// After a complete value, calls, indexing, tagged templates and binary
// operators can continue on a new line. Postfix ++ and -- cannot.
fn starts_statement(s: &str) -> bool {
    let bytes = s.as_bytes();
    match punct(bytes) {
        Some(n) => match &s[..n] {
            "{" | "++" | "--" | "!" | "~" => true,
            "." => bytes.get(1).is_some_and(u8::is_ascii_digit),
            _ => false,
        },
        None => !s.starts_with('`') && !matches!(&s[..identifier(s, false)], "in" | "instanceof"),
    }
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
    let mut context = Statement;
    let mut modifiers = Function::default();
    let mut async_arrow = false;
    let mut declarations = Vec::new();
    let mut previous_statement = false;
    let mut previous = "";
    let mut binding = false;
    let mut ambiguous = false;
    let mut verbatim = false;
    let mut newline = false;
    let mut i = 0;

    while i < input.len() {
        let s = &input[i..];
        let bytes = s.as_bytes();
        let c = s.chars().next().unwrap();
        let error = || format!("invalid or unclosed JavaScript token at byte {i}");

        // Classic scripts accept <!-- anywhere, but --> only before a line's first token.
        if s.starts_with("//")
            || s.starts_with("<!--")
            || ((newline || previous.is_empty()) && s.starts_with("-->"))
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
                if context == Jump || matches!(previous, "return" | "yield") && context == Expression {
                    context = Statement;
                } else if context == Value {
                    // After a bare declaration a slash starts a new statement
                    // (let x\n/re/). After an expression it may still divide.
                    ambiguous = true;
                    if binding {
                        context = Statement;
                    }
                }
            }
            i += n;
            continue;
        }

        // Delay until the next token to collapse blank lines and drop trailing newlines.
        if newline && !verbatim {
            emit(Kind::Other, "\n", stack.len());
        }

        // Keep the ambiguous suffix verbatim, but use the enclosing grammar
        // to scan it for import.meta outside strings, comments and regexes.
        let can_start_regex = matches!(context, Statement | Expression);
        let pattern = if c == '/' && (can_start_regex || ambiguous && !verbatim) {
            let pattern = regex(s);
            if ambiguous && !verbatim && pattern.is_some() {
                emit(Kind::Raw, s, stack.len());
                if !s.contains("import") {
                    return Ok(());
                }
                verbatim = true;
            }
            if can_start_regex { Some(pattern.ok_or_else(error)?) } else { None }
        } else {
            None
        };

        // A delimiter or an inserted semicolon ends an expression-bodied
        // arrow. Nested groups and ternary arms shield their own delimiters.
        let statement = context == Statement || newline && context == Value && starts_statement(s);
        if previous == "=>" && c != '{' {
            stack.push(Group::Arrow(modifiers));
        }
        if statement || matches!(c, ',' | ';' | ')' | ']' | '}' | ':') {
            while matches!(stack.last(), Some(Group::Arrow(_))) {
                stack.pop();
            }
        }

        let depth = stack.len();
        // A comma can introduce another bare binding only within a declaration
        // at the same depth. In a sequence expression the next slash can divide.
        if declarations.last() == Some(&depth)
            && (matches!(c, ';' | '}') || statement && !matches!(previous, "let" | "var") && !matches!(c, ',' | '='))
        {
            declarations.pop();
        }
        // Keywords can name methods. Only treat a name as a key at the
        // start of a member or after a modifier, never in its initializer.
        let property = context == Property
            || match stack.last() {
                Some(Group::Object) => matches!(previous, "{" | ","),
                Some(Group::Class { .. }) => statement,
                _ => false,
            };
        let name = if property { Property } else { Value };
        let mut next_modifiers = match previous {
            "async" if !newline => Function { asynchronous: true, ..Function::default() },
            "*" => Function { generator: true, ..modifiers },
            _ => Function::default(),
        };
        let (n, kind, next) = if let Some(n) = pattern {
            (n, Kind::Regex, Value)
        } else if c == '\'' || c == '"' {
            (quoted(bytes, bytes[0]).ok_or_else(error)?, Kind::Quoted(c), name)
        } else if c == '`' || (c == '}' && stack.last() == Some(&Group::Interpolation)) {
            let n = quoted(bytes, b'`').ok_or_else(error)?;
            if c == '}' {
                stack.pop();
            }
            if bytes[n - 1] == b'{' {
                stack.push(Group::Interpolation);
                (n, Kind::Raw, Expression)
            } else {
                (n, Kind::Raw, Value)
            }
        } else if c.is_ascii_digit() || (c == '.' && bytes.get(1).is_some_and(u8::is_ascii_digit)) {
            (number(bytes), Kind::Number, name)
        } else if let Some(n) = punct(bytes) {
            let next = match &s[..n] {
                "(" => {
                    stack.push(match context {
                        FunctionHead(f) => Group::Parameters(f),
                        Property => Group::Parameters(modifiers),
                        ForWord => Group::ForHeader,
                        ControlWord => Group::Control,
                        _ => Group::Parens { async_arrow: previous == "async" && !newline },
                    });
                    Expression
                }
                ")" => match stack.pop() {
                    Some(Group::ForHeader | Group::Control) => Statement,
                    Some(Group::Parameters(f)) => FunctionBody(f),
                    Some(Group::Parens { async_arrow: arrow }) => {
                        async_arrow = arrow;
                        Value
                    }
                    _ => return Err(error()),
                },

                "[" => {
                    stack.push(Group::Brackets(property.then_some(next_modifiers)));
                    Expression
                }
                "]" => match stack.pop() {
                    Some(Group::Brackets(Some(f))) => {
                        next_modifiers = f;
                        Property
                    }
                    Some(Group::Brackets(None)) => Value,
                    _ => return Err(error()),
                },

                "{" => {
                    let group = match context {
                        FunctionBody(f) => Group::Function(f),
                        ClassHead { expression } => Group::Class { expression },
                        _ if let Some(&Group::Heritage { expression }) = stack.last() => {
                            stack.pop();
                            Group::Class { expression }
                        }
                        _ if previous == "=>" => Group::Function(modifiers),
                        Expression => Group::Object,
                        _ => Group::Block,
                    };
                    let next = if group == Group::Object { Expression } else { Statement };
                    stack.push(group);
                    next
                }
                "}" => match stack.pop() {
                    Some(
                        Group::Object
                        | Group::Class { expression: true }
                        | Group::Function(Function { expression: true, .. }),
                    ) => Value,
                    Some(Group::Block | Group::Class { .. } | Group::Function(_)) => Statement,
                    _ => return Err(error()),
                },

                "=>" => {
                    // Distinguish an async arrow from a method named async.
                    next_modifiers = if previous == ")" {
                        Function { asynchronous: async_arrow, ..Function::default() }
                    } else {
                        modifiers
                    };
                    Expression
                }
                "?" => {
                    stack.push(Group::Conditional);
                    Expression
                }
                // Colons in labels and switch clauses introduce statements.
                // A property or a ternary arm instead expects an expression.
                ":" if stack.last() == Some(&Group::Conditional) => {
                    stack.pop();
                    Expression
                }
                ":" if stack.last() != Some(&Group::Object) => Statement,
                "*" => match context {
                    FunctionHead(f) => FunctionHead(Function { generator: true, ..f }),
                    _ if property => Property,
                    _ => Expression,
                },
                ";" => {
                    if let Some(group @ Group::ForHeader) = stack.last_mut() {
                        *group = Group::Control;
                    }
                    if stack.last() == Some(&Group::Control) { Expression } else { Statement }
                }
                "." if context == Import => {
                    return Err("bundle import.meta before packing: eval cannot access module metadata".into());
                }
                "." | "?." => Member,
                "++" | "--" if !newline && matches!(context, Value | ControlWord | ForWord) => Value,
                _ => Expression,
            };
            (n, Kind::Other, next)
        } else {
            let private = usize::from(c == '#');
            let n = private + identifier(&s[private..], false);
            if n == private {
                return Err(error());
            }

            let next = match &s[..n] {
                _ if property => Property,
                _ if context == Member => Value,
                // Keep the jump context through its label so a following
                // line terminator still inserts the semicolon.
                _ if context == Jump => Jump,
                "extends" if let ClassHead { expression } = context => {
                    stack.push(Group::Heritage { expression });
                    Expression
                }
                // Keep the declaration/expression distinction across a name.
                _ if matches!(context, FunctionHead(_) | ClassHead { .. }) => context,
                "function" => {
                    let asynchronous = previous == "async" && !newline;
                    let declaration = if asynchronous { previous_statement } else { statement };
                    FunctionHead(Function { expression: !declaration, asynchronous, generator: false })
                }
                "class" => ClassHead { expression: !statement },
                "import" => Import,
                "for" => ForWord,
                "await" if context == ForWord => ForWord,
                "if" | "while" | "with" | "switch" | "catch" => ControlWord,
                "var" | "let" | "const" if stack.last() == Some(&Group::ForHeader) => Expression,
                "var" | "let" if statement => {
                    declarations.push(depth);
                    Value
                }
                "of" | "in" if context == Value && stack.last() == Some(&Group::ForHeader) => {
                    *stack.last_mut().unwrap() = Group::Control;
                    Expression
                }
                "break" | "continue" => Jump,
                word @ ("await" | "yield") => {
                    let function = stack.iter().rev().find_map(|group| match group {
                        Group::Parameters(f) | Group::Function(f) | Group::Arrow(f) => Some(*f),
                        _ => None,
                    });
                    if function.is_some_and(|f| f.keyword(word)) { Expression } else { Value }
                }
                "else" | "do" | "try" | "finally" | "debugger" => Statement,
                "return" | "throw" | "extends" | "case" | "default" | "delete" | "in" | "instanceof" | "new"
                | "typeof" | "void" => Expression,
                _ => Value,
            };
            (n, Kind::Id, next)
        };

        ambiguous = &s[..n] == "}" || context != Member && matches!(&s[..n], "await" | "yield");
        newline = false;
        previous_statement = statement;
        context = next;
        binding = kind == Kind::Id && matches!(previous, "let" | "var" | ",") && declarations.last() == Some(&depth);
        modifiers = next_modifiers;
        previous = &s[..n];
        if !verbatim {
            emit(kind, previous, depth);
        }
        i += n;
    }

    if stack.iter().any(|group| !matches!(group, Group::Arrow(_))) {
        return Err("unterminated JavaScript group or template".into());
    }
    Ok(())
}
