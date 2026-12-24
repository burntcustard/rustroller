//! Locate the script in the original UTF-8 bytes. Never reserialize the page.

use html5gum::{DefaultEmitter, StartTag, Token, Tokenizer};
use std::{
    borrow::Cow,
    fs,
    path::{Component, Path, PathBuf},
};

fn is_js(tag: &StartTag<usize>) -> bool {
    let attr = |key: &[u8]| tag.attributes.get(key).map(|v| v.as_slice());
    // HTML treats other script types (e.g. JSON, import maps and shaders) as data.
    let kind = match attr(b"type") {
        Some(value) => value.trim_ascii().to_ascii_lowercase(),
        None => match attr(b"language") {
            Some(value) if !value.is_empty() => [b"text/", value].concat().to_ascii_lowercase(),
            _ => return true,
        },
    };

    matches!(
        kind.as_slice(),
        b"" | b"module"
            | b"text/javascript"
            | b"application/javascript"
            | b"text/ecmascript"
            | b"application/ecmascript"
            | b"text/jscript"
            | b"text/livescript"
            | b"text/x-javascript"
            | b"application/x-javascript"
            | b"text/x-ecmascript"
            | b"application/x-ecmascript"
    ) || matches!(kind.strip_prefix(b"text/javascript1."), Some([b'0'..=b'5']))
}

// A script URL is relative to the input page. Decode its path only, without
// allowing absolute paths or links to files outside that directory.
fn local_file(dir: &Path, src: &str) -> Result<PathBuf, String> {
    let path = src.split(['?', '#']).next().unwrap();
    let mut decoded = Vec::with_capacity(path.len());
    let mut bytes = path.bytes();
    while let Some(b) = bytes.next() {
        if b == b'%' {
            let mut hex = || bytes.next().and_then(|b| (b as char).to_digit(16)).ok_or("invalid escape in script src");
            decoded.push((hex()? * 16 + hex()?) as u8);
        } else {
            decoded.push(b);
        }
    }

    let name = std::str::from_utf8(&decoded).map_err(|_| "expected a UTF-8 script path")?;
    let invalid = "expected a relative script src inside the HTML directory";
    if name.is_empty() || name.contains([':', '\\', '\0']) || name.starts_with('/') {
        return Err(invalid.into());
    }

    let mut relative = PathBuf::new();
    for part in Path::new(name).components() {
        match part {
            Component::Normal(seg) => relative.push(seg),
            Component::CurDir => {}
            Component::ParentDir if relative.pop() => {}
            _ => return Err(invalid.into()),
        }
    }

    let dir = dir.canonicalize().map_err(|e| format!("{}: {e}", dir.display()))?;
    let file = dir.join(relative).canonicalize().map_err(|e| format!("script {src}: {e}"))?;
    if !file.starts_with(dir) || !file.is_file() {
        return Err(invalid.into());
    }
    Ok(file)
}

// Attribute values can be quoted, unquoted or absent. Use the next
// attribute's start as the boundary to preserve all other markup verbatim.
fn inline_prefix(html: &str, tag: &StartTag<usize>) -> String {
    let mut attrs: Vec<_> = tag.attributes.iter().collect();
    attrs.sort_by_key(|(_, value)| value.span.start);

    let mut prefix = html.to_owned();
    let mut end = tag.span.end - 1;
    for (name, value) in attrs.into_iter().rev() {
        let start = html[..value.span.start].trim_ascii_end().len();
        if *name == b"src" || *name == b"defer" {
            prefix.replace_range(start..end, "");
        }
        end = start;
    }
    prefix
}

pub(crate) enum Execution {
    Eval,
    Classic,
    Deferred,
}

/// A page split at the script to pack. Keep the local path for output collision checks.
pub struct Page<'a> {
    pub(crate) prefix: Cow<'a, str>,
    pub(crate) suffix: &'a str,
    pub(crate) source: Cow<'a, str>,
    pub(crate) execution: Execution,
    path: Option<PathBuf>,
}

impl<'a> Page<'a> {
    pub fn script_path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Select one inline or local script. Resolve local files relative to `dir`.
    pub fn parse(html: &'a str, dir: &Path) -> Result<Self, String> {
        Self::parse_with_dir(html, Some(dir))
    }

    /// Parse pasted HTML without resolving URLs or reading files.
    pub fn parse_inline(html: &'a str) -> Result<Self, String> {
        Self::parse_with_dir(html, None)
    }

    fn parse_with_dir(html: &'a str, dir: Option<&Path>) -> Result<Self, String> {
        let mut emitter = DefaultEmitter::<usize>::new_with_span();
        emitter.naively_switch_states(true);
        let mut templates = 0usize;
        let mut open = None;
        let mut found = None;
        let mut base = false;
        let mut duplicate = None;
        let mut handlers = false;

        for token in Tokenizer::new_with_emitter(html, emitter).flatten() {
            if let Token::StartTag(tag) = &token {
                handlers |= tag.attributes.keys().any(|name| name.starts_with(b"on"));
            }
            match token {
                Token::StartTag(tag) if tag.name == b"template" => templates += 1,
                Token::EndTag(tag) if tag.name == b"template" => templates = templates.saturating_sub(1),
                _ if templates != 0 => continue,
                Token::StartTag(tag) if tag.name == b"base" && tag.attributes.contains_key(&b"href"[..]) => base = true,
                Token::Error(e) if e.value == html5gum::Error::DuplicateAttribute => duplicate = Some(e.span.start),
                Token::StartTag(tag) if tag.name == b"script" && is_js(&tag) => {
                    if duplicate.is_some_and(|at| at >= tag.span.start) {
                        return Err("duplicate attribute on script tag".into());
                    }
                    open = Some(tag);
                }
                Token::EndTag(tag) if tag.name == b"script" => {
                    let Some(start) = open.take() else { continue };
                    if !start.attributes.contains_key(&b"src"[..])
                        && html[start.span.end..tag.span.start].trim().is_empty()
                    {
                        continue;
                    }
                    if found.is_some() {
                        let kind = if dir.is_some() { "inline or local" } else { "inline" };
                        return Err(format!("multiple scripts: bundle the JavaScript into one {kind} script"));
                    }
                    found = Some((start, tag.span.start, base));
                }
                _ => {}
            }
        }

        if open.is_some() {
            return Err("missing </script> for JavaScript".into());
        }

        let (tag, end, base) = found.ok_or(if dir.is_some() {
            "expected one inline script or a local <script src=...></script>"
        } else {
            "expected one inline <script> containing JavaScript"
        })?;
        let prefix = &html[..tag.span.end];
        let suffix = &html[end..];
        let attr = |key: &[u8]| tag.attributes.get(key);
        let module = attr(b"type").is_some_and(|v| v.trim_ascii().eq_ignore_ascii_case(b"module"));
        // A classic script's global lexical bindings must outlive eval for HTML handlers.
        let execution = if handlers && !module { Execution::Classic } else { Execution::Eval };
        let Some(src) = attr(b"src") else {
            // The HTML parser replaces NUL in script data before JavaScript sees it.
            let text = &html[tag.span.end..end];
            let source = if text.contains('\0') { text.replace('\0', "\u{fffd}").into() } else { text.into() };
            return Ok(Self { prefix: prefix.into(), suffix, source, path: None, execution });
        };

        let dir = dir.ok_or("paste the JavaScript inside <script> instead of using a src attribute")?;
        if base {
            return Err("remove <base href> and use a script path relative to the HTML file".into());
        }
        if !module && attr(b"async").is_some() {
            return Err("cannot preserve async timing when inlining a classic script: remove async or use defer".into());
        }

        let src_url = std::str::from_utf8(src).map_err(|_| "invalid script src")?.trim_ascii();
        let file = local_file(dir, src_url)?;
        let source = fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;

        Ok(Self {
            prefix: inline_prefix(prefix, &tag).into(),
            suffix,
            source: source.into(),
            path: Some(file),
            execution: if !module && attr(b"defer").is_some() { Execution::Deferred } else { execution },
        })
    }
}
