//! `webc:scoped`: the class name `ComponentManager.getScopedStyleHash` makes
//! and the selector rewrite of `css.js` (`CssPrefixer`).
//!
//! `@11ty/webc` parses the CSS with css-tree and writes it back with its
//! generator, which drops whitespace and comments. This port covers plain
//! rules (type, class, id, `:pseudo` and `::pseudo-element` selectors, the
//! four combinators, simple declarations) and refuses the rest, rather than
//! guess at what css-tree would write.

use sha2::{Digest, Sha256};

/// The hash of several style texts, hashed one after the other.
pub(crate) fn hash_of_all(texts: &[&str]) -> String {
    let mut hasher = Sha256::new();
    for text in texts {
        hasher.update(text.as_bytes());
    }
    digest(&mut hasher)
}

/// `getDigest`: `w` and the first 8 characters of the lowercased base64url
/// SHA-256.
fn digest(hasher: &mut Sha256) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let bytes = hasher.clone().finalize();
    // 8 characters of base64 are the first 6 bytes.
    let mut out = String::from("w");
    for chunk in bytes[..6].chunks(3) {
        let n = (u32::from(chunk[0]) << 16) | (u32::from(chunk[1]) << 8) | u32::from(chunk[2]);
        for shift in [18, 12, 6, 0] {
            out.push(ALPHABET[((n >> shift) & 63) as usize].to_ascii_lowercase() as char);
        }
    }
    out
}

/// What a token is, after css-syntax-3 §4 (the part this port knows).
#[derive(Debug, PartialEq, Clone, Copy)]
enum Kind {
    Space,
    Comment,
    Ident,
    Hash,
    Number,
    Dimension,
    Percentage,
    /// A quoted string without escapes or line breaks.
    Str,
    /// A single other character (`.`, `*`, `>`, `!`, ...).
    Delim,
    Colon,
    Semicolon,
    Comma,
    OpenBrace,
    CloseBrace,
    OpenParen,
    CloseParen,
}

#[derive(Debug, Clone, Copy)]
struct Tok<'a> {
    kind: Kind,
    text: &'a str,
}

impl Tok<'_> {
    fn is_delim(&self, c: char) -> bool {
        self.kind == Kind::Delim && self.text.starts_with(c)
    }

    /// Whitespace or a comment: a comment ends a token like whitespace does.
    fn is_trivia(&self) -> bool {
        matches!(self.kind, Kind::Space | Kind::Comment)
    }
}

fn text_of(toks: &[Tok]) -> String {
    toks.iter().map(|t| t.text).collect()
}

fn trim_trivia<'a, 'b>(mut toks: &'b [Tok<'a>]) -> &'b [Tok<'a>] {
    while let [first, rest @ ..] = toks {
        if !first.is_trivia() {
            break;
        }
        toks = rest;
    }
    while let [rest @ .., last] = toks {
        if !last.is_trivia() {
            break;
        }
        toks = rest;
    }
    toks
}

/// Tokenize `css` once; every later decision reads these tokens. A character
/// the tokenizer doesn't handle (strings, escapes, brackets, parentheses,
/// non-ASCII, control characters) is refused.
fn tokenize(css: &str) -> Result<Vec<Tok<'_>>, String> {
    let mut toks = Vec::new();
    let mut i = 0;
    while i < css.len() {
        let rest = &css[i..];
        let c = rest.chars().next().unwrap();
        let second = rest[c.len_utf8()..].chars().next();
        let third = rest[c.len_utf8()..].chars().nth(1);
        let starts_number = c.is_ascii_digit()
            || (c == '.' && second.is_some_and(|d| d.is_ascii_digit()))
            || (matches!(c, '+' | '-')
                && (second.is_some_and(|d| d.is_ascii_digit())
                    || (second == Some('.') && third.is_some_and(|d| d.is_ascii_digit()))));
        let (kind, len) = if is_css_whitespace(c) {
            let len = rest.len() - rest.trim_start_matches(is_css_whitespace).len();
            (Kind::Space, len)
        } else if let Some(inner) = rest.strip_prefix("/*") {
            (
                Kind::Comment,
                inner.find("*/").map_or(rest.len(), |e| e + 4),
            )
        } else if starts_number {
            let len = number_len(rest).expect("a number starts here");
            let after = &rest[len..];
            match after.chars().next() {
                Some('%') => (Kind::Percentage, len + 1),
                Some(a) if is_name_start(a) => {
                    let unit = after.len() - after.trim_start_matches(is_name).len();
                    (Kind::Dimension, len + unit)
                }
                // `1-a` would be a dimension; not ported, so not guessed.
                Some('-') => return Err(unsupported_char(c)),
                _ => (Kind::Number, len),
            }
        } else if is_name_start(c)
            || (c == '-' && second.is_some_and(|d| is_name_start(d) || d == '-'))
        {
            (
                Kind::Ident,
                rest.len() - rest.trim_start_matches(is_name).len(),
            )
        } else if c == '#' && second.is_some_and(is_name) {
            (
                Kind::Hash,
                rest.len() - rest[1..].trim_start_matches(is_name).len(),
            )
        } else {
            let kind = match c {
                ':' => Kind::Colon,
                ';' => Kind::Semicolon,
                ',' => Kind::Comma,
                '{' => Kind::OpenBrace,
                '}' => Kind::CloseBrace,
                '(' => Kind::OpenParen,
                ')' => Kind::CloseParen,
                '"' | '\'' => {
                    // Only plain strings: an escape, a line break or a
                    // missing closing quote is refused, not guessed.
                    let Some(end) = rest[1..].find(|d: char| {
                        d == c || d == '\\' || d == '\n' || d == '\r' || d == '\x0c'
                    }) else {
                        return Err(unsupported_char(c));
                    };
                    if !rest[1 + end..].starts_with(c) {
                        return Err(unsupported_char(c));
                    }
                    toks.push(Tok {
                        kind: Kind::Str,
                        text: &rest[..end + 2],
                    });
                    i += end + 2;
                    continue;
                }
                '[' | ']' | '\\' | '|' => {
                    return Err(unsupported_char(c));
                }
                c if c.is_ascii_graphic() => Kind::Delim,
                c => return Err(unsupported_char(c)),
            };
            (kind, c.len_utf8())
        };
        toks.push(Tok {
            kind,
            text: &rest[..len],
        });
        i += len;
    }
    Ok(toks)
}

fn unsupported_char(c: char) -> String {
    format!("the character `{}`", show(&c.to_string()))
}

/// Prefix every selector in `css` with `.prefix`, as `CssPrefixer.process`.
/// `Err` names what isn't supported.
pub(crate) fn prefix_css(css: &str, prefix: &str) -> Result<String, String> {
    let toks = tokenize(css)?;
    prefix_rules(&toks, prefix, 0)
}

/// How deep `@media` may nest: css-tree handles any depth; this stays small.
const MAX_AT_DEPTH: usize = 4;

/// A list of rules and `@media` rules.
fn prefix_rules(toks: &[Tok], prefix: &str, depth: usize) -> Result<String, String> {
    let mut out = String::new();
    let mut pos = 0;
    // Statements (`@import`, `@namespace`) only come first, imports before
    // namespaces, as CSS orders them.
    let mut statements = Statements::Imports;
    loop {
        while toks.get(pos).is_some_and(Tok::is_trivia) {
            pos += 1;
        }
        let Some(first) = toks.get(pos) else { break };
        if first.is_delim('@') {
            let end = toks[pos..]
                .iter()
                .position(|t| matches!(t.kind, Kind::Semicolon | Kind::OpenBrace))
                .map(|i| i + pos)
                .filter(|&i| toks[i].kind == Kind::Semicolon);
            if let Some(end) = end {
                let head = trim_trivia(&toks[pos..end]);
                let (text, next) = statement(head, depth, statements)?;
                statements = next;
                out.push_str(&text);
                pos = end + 1;
                continue;
            }
            statements = Statements::None;
            let open = toks[pos..]
                .iter()
                .position(|t| t.kind == Kind::OpenBrace)
                .ok_or("an at-rule without a block")?
                + pos;
            let close = matching_brace(toks, open).ok_or("an unclosed block")?;
            let head = &toks[pos..open];
            let refused =
                |what: &str| format!("the {what} `{}`", show(&text_of(trim_trivia(head))));
            let name = match head {
                [at, name, ..] if at.is_delim('@') && name.kind == Kind::Ident => name.text,
                _ => "",
            };
            if !matches!(
                name,
                "media"
                    | "supports"
                    | "keyframes"
                    | "font-face"
                    | "layer"
                    | "container"
                    | "page"
                    | "counter-style"
                    | "starting-style"
                    | "property"
            ) || depth >= MAX_AT_DEPTH
            {
                return Err(refused("at-rule"));
            }
            let inner = &toks[open + 1..close];
            match name {
                "media" => {
                    let query = media_query(&head[2..]).ok_or_else(|| refused("media query"))?;
                    let inner = prefix_rules(inner, prefix, depth + 1)?;
                    out.push_str(&format!("@media {query}{{{inner}}}"));
                }
                "supports" => {
                    let query =
                        supports_query(&head[2..]).ok_or_else(|| refused("supports condition"))?;
                    let inner = prefix_rules(inner, prefix, depth + 1)?;
                    out.push_str(&format!("@supports {query}{{{inner}}}"));
                }
                "container" => {
                    // css-tree keeps the prelude as raw text: written as is.
                    let query =
                        container_prelude(&head[2..]).ok_or_else(|| refused("container query"))?;
                    let inner = prefix_rules(inner, prefix, depth + 1)?;
                    out.push_str(&format!("@container {query}{{{inner}}}"));
                }
                "layer" => {
                    let names = layer_names(&head[2..]).ok_or_else(|| refused("layer name"))?;
                    let inner = prefix_rules(inner, prefix, depth + 1)?;
                    let space = if names.is_empty() { "" } else { " " };
                    out.push_str(&format!("@layer{space}{names}{{{inner}}}"));
                }
                "starting-style" => {
                    // No prelude; the rules inside are prefixed.
                    if !trim_trivia(&head[2..]).is_empty() {
                        return Err(refused("at-rule"));
                    }
                    let inner = prefix_rules(inner, prefix, depth + 1)?;
                    out.push_str(&format!("@starting-style{{{inner}}}"));
                }
                "page" => {
                    // Top level only. Real webc writes a bare `@page` as is and
                    // puts the scope class into the prelude of `@page :first`.
                    let selector = match trim_trivia(&head[2..]) {
                        [] => String::new(),
                        [colon, name]
                            if colon.kind == Kind::Colon
                                && name.kind == Kind::Ident
                                && matches!(name.text, "first" | "left" | "right" | "blank") =>
                        {
                            format!(".{prefix} :{}", name.text)
                        }
                        _ => return Err(refused("at-rule")),
                    };
                    if depth > 0 {
                        return Err(refused("at-rule"));
                    }
                    let body = declarations(inner, false)?;
                    out.push_str(&format!("@page{selector}{{{body}}}"));
                }
                "counter-style" => {
                    // Top level only, with a plain name; written as is.
                    let name = match trim_trivia(&head[2..]) {
                        [n] if n.kind == Kind::Ident
                            && !matches!(
                                n.text.to_ascii_lowercase().as_str(),
                                "none" | "initial" | "inherit" | "unset" | "revert" | "default"
                            ) =>
                        {
                            n.text
                        }
                        _ => return Err(refused("at-rule")),
                    };
                    if depth > 0 {
                        return Err(refused("at-rule"));
                    }
                    let body = declarations(inner, false)?;
                    out.push_str(&format!("@counter-style {name}{{{body}}}"));
                }
                "property" => {
                    // Top level only, with a custom property name. The
                    // `syntax` string is written with double quotes.
                    let name = match trim_trivia(&head[2..]) {
                        [n] if n.kind == Kind::Ident
                            && n.text.len() > 2
                            && n.text.starts_with("--") =>
                        {
                            n.text
                        }
                        _ => return Err(refused("at-rule")),
                    };
                    if depth > 0 {
                        return Err(refused("at-rule"));
                    }
                    let body = declarations(inner, true)?;
                    out.push_str(&format!("@property {name}{{{body}}}"));
                }
                "font-face" => {
                    // Only at the top level, bare, and written as is.
                    if depth > 0 || !trim_trivia(&head[2..]).is_empty() {
                        return Err(refused("at-rule"));
                    }
                    let body = declarations(inner, false)?;
                    out.push_str(&format!("@font-face{{{body}}}"));
                }
                _ => {
                    // Only at the top level, with a plain animation name.
                    let name = match trim_trivia(&head[2..]) {
                        [n] if n.kind == Kind::Ident
                            && !matches!(
                                n.text.to_ascii_lowercase().as_str(),
                                "none" | "initial" | "inherit" | "unset" | "revert" | "default"
                            ) =>
                        {
                            n.text
                        }
                        _ => return Err(refused("at-rule")),
                    };
                    if depth > 0 {
                        return Err(refused("at-rule"));
                    }
                    let body = keyframes_body(inner)?;
                    out.push_str(&format!("@keyframes {name}{{{body}}}"));
                }
            }
            pos = close + 1;
            continue;
        }
        statements = Statements::None;
        let open = toks[pos..]
            .iter()
            .position(|t| t.kind == Kind::OpenBrace)
            .ok_or("CSS that isn't a list of rules")?
            + pos;
        let close = toks[open + 1..]
            .iter()
            .position(|t| matches!(t.kind, Kind::OpenBrace | Kind::CloseBrace))
            .map(|i| i + open + 1)
            .filter(|&i| toks[i].kind == Kind::CloseBrace)
            .ok_or("nested CSS")?;
        // A comment ends a token, and a selector can't be written back with
        // one in it: refuse those. (One before the selector, or after the
        // rule, is just dropped.)
        let prelude = &toks[pos..open];
        if prelude.iter().any(|t| t.kind == Kind::Comment) {
            return Err(format!(
                "a comment inside the selector `{}`",
                show(&text_of(trim_trivia(prelude)))
            ));
        }
        // Parentheses are only ported for `@media` queries.
        if let Some(t) = toks[pos..close]
            .iter()
            .find(|t| matches!(t.kind, Kind::OpenParen | Kind::CloseParen))
        {
            return Err(unsupported_char(t.text.chars().next().unwrap_or('(')));
        }
        let selectors = prefix_selectors(trim_trivia(prelude), prefix)?;
        let body = declarations(&toks[open + 1..close], false)?;
        out.push_str(&format!("{selectors}{{{body}}}"));
        pos = close + 1;
    }
    Ok(out)
}

/// The names of an `@layer` block, written as css-tree does: plain
/// identifiers separated by `,` (or none, for an anonymous layer). `None`
/// for anything else, including dotted names (css-tree keeps those raw).
/// Which statements may still come: `@import`s, then `@namespace`s, then
/// none (after any rule).
#[derive(Clone, Copy, PartialEq)]
enum Statements {
    Imports,
    Namespaces,
    None,
}

/// `@import "x";`, `@namespace "x";` and `@namespace p "x";`, written as
/// css-tree does (a space before a string after `@import` or `@namespace`,
/// none between a prefix and its string). Anything else (a media list,
/// `url()`, escapes, a statement after a rule) is refused.
fn statement(
    head: &[Tok],
    depth: usize,
    allowed: Statements,
) -> Result<(String, Statements), String> {
    let refused = || format!("the at-rule `{}`", show(&text_of(head)));
    let words: Vec<&Tok> = head.iter().filter(|t| !t.is_trivia()).collect();
    let (name, rest) = match words.as_slice() {
        [at, name, rest @ ..] if at.is_delim('@') && name.kind == Kind::Ident => (name.text, rest),
        _ => return Err(refused()),
    };
    // Nothing may sit between `@` and the name, or inside, but whitespace.
    if depth > 0 || head.iter().any(|t| t.kind == Kind::Comment) {
        return Err(refused());
    }
    let string = |t: &Tok| -> Result<String, String> {
        let inner = &t.text[1..t.text.len() - 1];
        if t.kind != Kind::Str || inner.contains('"') {
            return Err(refused());
        }
        Ok(format!("\"{inner}\""))
    };
    match (name, rest, allowed) {
        ("import", [s], Statements::Imports) => {
            Ok((format!("@import {};", string(s)?), Statements::Imports))
        }
        ("namespace", [s], Statements::Imports | Statements::Namespaces) => Ok((
            format!("@namespace {};", string(s)?),
            Statements::Namespaces,
        )),
        ("namespace", [p, s], Statements::Imports | Statements::Namespaces)
            if p.kind == Kind::Ident =>
        {
            Ok((
                format!("@namespace {}{};", p.text, string(s)?),
                Statements::Namespaces,
            ))
        }
        _ => Err(refused()),
    }
}

fn layer_names(toks: &[Tok]) -> Option<String> {
    let toks = trim_trivia(toks);
    let mut out = String::new();
    let mut expect_name = true;
    // Comments, and spaces inside a name, aren't ported.
    for t in toks.iter().filter(|t| t.kind != Kind::Space) {
        match t.kind {
            Kind::Ident if expect_name => {
                out.push_str(t.text);
                expect_name = false;
            }
            Kind::Comma if !expect_name => {
                out.push(',');
                expect_name = true;
            }
            _ => return None,
        }
    }
    (!expect_name || toks.is_empty()).then_some(out)
}

/// The `}` that closes the `{` at `open`.
fn matching_brace(toks: &[Tok], open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (i, t) in toks.iter().enumerate().skip(open) {
        match t.kind {
            Kind::OpenBrace => depth += 1,
            Kind::CloseBrace => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

/// The `(name:value)` at `words[open]` (a dimension or an identifier as the
/// value) written as css-tree does, and the index after its `)`.
fn feature(words: &[&Tok], open: usize) -> Option<(String, usize)> {
    let inner: Vec<&Tok> = words[open + 1..]
        .iter()
        .copied()
        .take_while(|t| t.kind != Kind::CloseParen)
        .collect();
    let end = open + 1 + inner.len();
    words.get(end).filter(|t| t.kind == Kind::CloseParen)?;
    let inner: Vec<&Tok> = inner
        .into_iter()
        .filter(|t| t.kind != Kind::Space)
        .collect();
    let [name, colon, value] = inner[..] else {
        return None;
    };
    if name.kind != Kind::Ident
        || colon.kind != Kind::Colon
        || !matches!(value.kind, Kind::Dimension | Kind::Ident)
        || name.text.starts_with("--")
    {
        return None;
    }
    Some((format!("({}:{})", name.text, value.text), end + 1))
}

/// An `@supports` prelude: one `(name:value)` and nothing else (`not`,
/// `and`, `or`, `selector()` and comments are refused).
fn supports_query(toks: &[Tok]) -> Option<String> {
    let words: Vec<&Tok> = trim_trivia(toks).iter().collect();
    if words.first()?.kind != Kind::OpenParen {
        return None;
    }
    let (feature, next) = feature(&words, 0)?;
    (next == words.len()).then_some(feature)
}

/// The body of `@keyframes`: `from`, `to` or `N%` blocks of declarations,
/// copied as css-tree writes them (their selectors are never prefixed).
fn keyframes_body(toks: &[Tok]) -> Result<String, String> {
    let mut out = String::new();
    let mut pos = 0;
    loop {
        while toks.get(pos).is_some_and(Tok::is_trivia) {
            pos += 1;
        }
        let Some(sel) = toks.get(pos) else { break };
        let ok = match sel.kind {
            Kind::Ident => matches!(sel.text, "from" | "to"),
            Kind::Percentage => true,
            _ => false,
        };
        let open = toks[pos + 1..]
            .iter()
            .position(|t| !t.is_trivia())
            .map(|i| i + pos + 1)
            .filter(|&i| toks[i].kind == Kind::OpenBrace);
        let (true, Some(open)) = (ok, open) else {
            return Err(format!(
                "the keyframe selector `{}`",
                show(&text_of(trim_trivia(&toks[pos..])))
            ));
        };
        let close = toks[open + 1..]
            .iter()
            .position(|t| matches!(t.kind, Kind::OpenBrace | Kind::CloseBrace))
            .map(|i| i + open + 1)
            .filter(|&i| toks[i].kind == Kind::CloseBrace)
            .ok_or("nested CSS")?;
        if let Some(t) = toks[open..close]
            .iter()
            .find(|t| matches!(t.kind, Kind::OpenParen | Kind::CloseParen))
        {
            return Err(unsupported_char(t.text.chars().next().unwrap_or('(')));
        }
        let body = declarations(&toks[open + 1..close], false)?;
        out.push_str(&format!("{}{{{body}}}", sel.text));
        pos = close + 1;
    }
    Ok(out)
}

/// An `@container` prelude, which css-tree keeps as raw text: only words,
/// numbers, parentheses, `:` and `,` separated by single spaces (the raw
/// text is then the same as the source), and not empty.
fn container_prelude(toks: &[Tok]) -> Option<String> {
    if toks.iter().any(|t| t.kind == Kind::Comment) {
        return None;
    }
    let toks = trim_trivia(toks);
    let simple = |t: &Tok| match t.kind {
        Kind::Space => t.text == " ",
        Kind::Ident
        | Kind::Number
        | Kind::Dimension
        | Kind::OpenParen
        | Kind::CloseParen
        | Kind::Colon
        | Kind::Comma => true,
        _ => false,
    };
    if toks.is_empty() || !toks.iter().all(simple) {
        return None;
    }
    Some(text_of(toks))
}

/// An `@media` prelude css-tree writes as `a and (b:c),d`: comma separated
/// queries, each a `screen`/`print`/`all` or a `(feature:value)` (a
/// dimension or an identifier) first, then `and (feature:value)`s. `None`
/// for anything else (comments, `not`, `only`, range syntax, ...).
fn media_query(toks: &[Tok]) -> Option<String> {
    if toks.iter().any(|t| t.kind == Kind::Comment) {
        return None;
    }
    let mut queries = Vec::new();
    for query in trim_trivia(toks).split(|t| t.kind == Kind::Comma) {
        let words: Vec<&Tok> = trim_trivia(query).iter().collect();
        if words.iter().any(|t| t.kind == Kind::Comment) {
            return None;
        }
        let mut parts: Vec<String> = Vec::new();
        let mut i = 0;
        let mut expect_feature = false;
        while i < words.len() {
            if words[i].kind == Kind::Space {
                i += 1;
                continue;
            }
            let first = parts.is_empty();
            match words[i] {
                t if first
                    && t.kind == Kind::Ident
                    && matches!(t.text, "screen" | "print" | "all") =>
                {
                    parts.push(t.text.to_string());
                    i += 1;
                }
                t if !first && !expect_feature && t.kind == Kind::Ident && t.text == "and" => {
                    parts.push("and".to_string());
                    expect_feature = true;
                    i += 1;
                }
                t if t.kind == Kind::OpenParen && (first || expect_feature) => {
                    let (feature, next) = feature(&words, i)?;
                    parts.push(feature);
                    expect_feature = false;
                    i = next;
                }
                _ => return None,
            }
        }
        // A query can't end after `and`; and must have something in it.
        if parts.is_empty() || expect_feature {
            return None;
        }
        // Two things in a row need an `and` between them.
        for pair in parts.windows(2) {
            if pair[0] != "and" && pair[1] != "and" {
                return None;
            }
        }
        queries.push(parts.join(" "));
    }
    Some(queries.join(","))
}

/// `s` for an error message: whitespace other than a plain space and control
/// characters as `\u{..}`, so what was refused can be seen.
fn show(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_control() || (c.is_whitespace() && c != ' ') {
                c.escape_unicode().to_string()
            } else {
                c.to_string()
            }
        })
        .collect()
}

/// css-syntax-3 whitespace: space, tab, LF, CR and FF. Not Rust's Unicode
/// set: NBSP and U+3000 are name code points and VT is a delim to the CSS
/// tokenizer, so they never separate tokens (they are refused).
fn is_css_whitespace(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0c')
}

fn prefix_selectors(list: &[Tok], prefix: &str) -> Result<String, String> {
    let mut selectors = Vec::new();
    for selector in list.split(|t| t.kind == Kind::Comma) {
        selectors.push(prefix_selector(trim_trivia(selector), prefix)?);
    }
    Ok(selectors.join(","))
}

/// One compound selector from the start of `toks`: one or more of a type
/// (`a`), `*`, `#id`, `.class`, `:pseudo` and `::pseudo-element`, with
/// nothing between them. Returns its text and how many tokens it took.
fn compound(toks: &[Tok]) -> Option<(String, usize)> {
    let mut at = 0;
    let mut text = String::new();
    while let Some(t) = toks.get(at) {
        let next = |n: usize| toks.get(at + n).map(|t| t.kind);
        let len = match t.kind {
            Kind::Ident | Kind::Hash => 1,
            Kind::Delim if t.text == "*" => 1,
            Kind::Delim if t.text == "." && next(1) == Some(Kind::Ident) => 2,
            Kind::Colon if next(1) == Some(Kind::Ident) => 2,
            Kind::Colon if next(1) == Some(Kind::Colon) && next(2) == Some(Kind::Ident) => 3,
            _ => break,
        };
        text.push_str(&text_of(&toks[at..at + len]));
        at += len;
    }
    (at > 0).then_some((text, at))
}

fn prefix_selector(selector: &[Tok], prefix: &str) -> Result<String, String> {
    let unsupported = || format!("the selector `{}`", show(&text_of(selector)));
    // Compounds, each with the combinator in front of it as css-tree writes
    // it: exactly one between two compounds, none repeated.
    let mut compounds: Vec<String> = Vec::new();
    let mut at = 0;
    while at < selector.len() {
        let mut space = false;
        let mut combinator = None;
        while let Some(t) = selector.get(at) {
            if t.kind == Kind::Space {
                space = true;
            } else if matches!(t.text, ">" | "+" | "~") && t.kind == Kind::Delim {
                if combinator.replace(t.text).is_some() {
                    return Err(unsupported());
                }
            } else {
                break;
            }
            at += 1;
        }
        let combinator = match combinator {
            Some(c) => c,
            None if space && !compounds.is_empty() => " ",
            None => "",
        };
        let (text, len) = compound(&selector[at..]).ok_or_else(unsupported)?;
        compounds.push(format!("{combinator}{text}"));
        at += len;
    }
    if compounds.is_empty() {
        return Err(unsupported());
    }
    let first = &compounds[0];
    // from/to are keyframe selectors, which only live in at-rules; webc
    // leaves any selector that starts with that type unprefixed.
    let starts_with_keyframe_type = selector
        .iter()
        .find(|t| !t.is_trivia())
        .is_some_and(|t| t.kind == Kind::Ident && matches!(t.text, "from" | "to"));
    if starts_with_keyframe_type {
        return Err(unsupported());
    }
    if let Some(after) = first.strip_prefix(":host") {
        // `:host` becomes the class; `:host-context` and `:host(...)` aren't ported.
        if after.is_empty() || after.starts_with([':', '.', '#']) {
            return Ok(format!(".{prefix}{after}{}", compounds[1..].concat()));
        }
        return Err(unsupported());
    }
    Ok(format!(".{prefix} {}", compounds.concat()))
}

/// A value's whitespace as css-tree's generator writes it: whitespace around
/// commas goes, and between two tokens it stays only where the tokenizer needs
/// it to keep them apart. The join is decided by the token pair:
/// - a name or number followed by a name or number: a space;
/// - an ident or dimension followed by a `-` led word: a space (without it
///   the `-` would continue the name);
/// - a number followed by a `-` led number, dimension or percentage: joined
///   (`0 -1px` is `0-1px`);
/// - a name or number followed by a `+` led number, dimension or percentage:
///   joined (`x +1` is `x+1`).
///
/// The pairs live in `join_space`. Any other pair with whitespace between it, and any run of tokens with
/// nothing between them, is `None`: not known, so not guessed.
fn join_value(value: &[Tok]) -> Option<String> {
    use Kind::*;
    let mut out = String::new();
    for (i, part) in value.split(|t| t.kind == Comma).enumerate() {
        if i > 0 {
            out.push(',');
        }
        let mut prev: Option<Kind> = None;
        for word in part.split(Tok::is_trivia).filter(|w| !w.is_empty()) {
            let [word] = word else { return None };
            if !matches!(word.kind, Ident | Number | Dimension | Percentage | Hash) {
                return None;
            }
            let kind = word.kind;
            if let Some(prev_kind) = prev
                && join_space(prev_kind, kind, word.text)?
            {
                out.push(' ');
            }
            out.push_str(word.text);
            prev = Some(kind);
        }
    }
    Some(out)
}

/// Whether css-tree's generator puts a space between two value tokens that
/// had whitespace between them in the source: `Some(true)` a space,
/// `Some(false)` joined, `None` a pair that isn't in the table (refused).
/// Keyed on the previous token's kind and the next token's kind and sign.
fn join_space(prev: Kind, next: Kind, next_text: &str) -> Option<bool> {
    use Kind::*;
    let sign = match next_text.as_bytes().first() {
        Some(b'+') => Some('+'),
        Some(b'-') => Some('-'),
        _ => None,
    };
    let numeric = matches!(next, Number | Dimension | Percentage);
    match (prev, next, sign) {
        // `+1` never needs a space before it.
        (Ident | Number | Dimension, _, Some('+')) if numeric => Some(false),
        // A `-` led word would continue a name.
        (Ident | Dimension, Ident | Number | Dimension | Percentage, Some('-')) => Some(true),
        // A number can't be continued by `-`.
        (Number, Number | Dimension | Percentage, Some('-')) => Some(false),
        (Ident | Number | Dimension, Ident | Number | Dimension, None) => Some(true),
        _ => None,
    }
}

fn is_name_start(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_'
}

fn is_name(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-'
}

/// The length of the number at the start of `s` (optional sign, digits,
/// optional `.digits`, optional exponent), as css-syntax-3 consumes one.
fn number_len(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    let digits = |from: usize| b[from..].iter().take_while(|c| c.is_ascii_digit()).count();
    let mut i = usize::from(matches!(b.first(), Some(b'+' | b'-')));
    let int = digits(i);
    i += int;
    let mut has_digits = int > 0;
    if b.get(i) == Some(&b'.') && digits(i + 1) > 0 {
        i += 1 + digits(i + 1);
        has_digits = true;
    }
    if !has_digits {
        return None;
    }
    if matches!(b.get(i), Some(b'e' | b'E')) {
        let sign = usize::from(matches!(b.get(i + 1), Some(b'+' | b'-')));
        let exp = digits(i + 1 + sign);
        if exp > 0 {
            i += 1 + sign + exp;
        }
    }
    Some(i)
}

/// The declarations of a rule body, written as css-tree does. A comment
/// inside ends a token like whitespace; an empty declaration is refused
/// unless it's the last. `strings` allows a plain `syntax` string (for
/// `@property`), and any other string is refused.
fn declarations(body: &[Tok], strings: bool) -> Result<String, String> {
    let parts: Vec<&[Tok]> = body.split(|t| t.kind == Kind::Semicolon).collect();
    let mut out = Vec::new();
    for (i, declaration) in parts.iter().enumerate() {
        let declaration = trim_trivia(declaration);
        let unsupported = || format!("the declaration `{}`", show(&text_of(declaration)));
        if declaration.is_empty() {
            if i + 1 == parts.len() {
                continue;
            }
            return Err("an empty declaration (`;;`)".to_string());
        }
        let [property, rest @ ..] = declaration else {
            return Err(unsupported());
        };
        if property.kind != Kind::Ident || property.text.starts_with("--") {
            return Err(unsupported());
        }
        let rest = trim_trivia(rest);
        let Some((colon, value)) = rest.split_first() else {
            return Err(unsupported());
        };
        if colon.kind != Kind::Colon {
            return Err(unsupported());
        }
        let value = trim_trivia(value);
        let (value, important) = match value {
            [rest @ .., bang, word] if bang.is_delim('!') && word.text == "important" => {
                (trim_trivia(rest), "!important")
            }
            _ => (value, ""),
        };
        if value.is_empty() {
            return Err(unsupported());
        }
        let value = match value {
            [s] if strings && s.kind == Kind::Str && property.text == "syntax" => {
                let inner = &s.text[1..s.text.len() - 1];
                // A `"` inside would need an escape on output: refuse.
                if inner.contains('"') {
                    return Err(unsupported());
                }
                format!("\"{inner}\"")
            }
            _ => join_value(value).ok_or_else(unsupported)?,
        };
        out.push(format!("{}:{value}{important}", property.text));
    }
    Ok(out.join(";"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefixes_selectors_and_minifies() {
        let css =
            "/* c */ .a , b > c { color : red ; margin:0 auto !important }\n:host{display:block}";
        assert_eq!(
            prefix_css(css, "wx").unwrap(),
            ".wx .a,.wx b>c{color:red;margin:0 auto!important}.wx{display:block}"
        );
    }

    #[test]
    fn prefixes_inside_media() {
        assert_eq!(
            prefix_css(
                "@media screen and ( min-width : 600px ) , print { a , :host { b : c } }",
                "wx"
            )
            .unwrap(),
            "@media screen and (min-width:600px),print{.wx a,.wx{b:c}}"
        );
    }

    #[test]
    fn keyframes_are_copied_and_supports_rules_are_prefixed() {
        assert_eq!(
            prefix_css(
                "@keyframes  k { from { a : b } 50.5% { c : d } to { e : f } } @supports ( a : b ) { x { c : d } }",
                "wx"
            )
            .unwrap(),
            "@keyframes k{from{a:b}50.5%{c:d}to{e:f}}@supports (a:b){.wx x{c:d}}"
        );
    }

    #[test]
    fn anonymous_layer_has_no_space_and_dotted_names_are_refused() {
        // Real @11ty/webc 0.11.3 writes `@layer{...}` for an anonymous layer.
        assert_eq!(
            prefix_css("@layer{a{b:c}}", "wx").unwrap(),
            "@layer{.wx a{b:c}}"
        );
        // It keeps a dotted list raw (`a.b , c.d.e`), which isn't ported.
        for css in ["@layer a.b{x{y:z}}", "@layer a.b , c.d.e{x{y:z}}"] {
            assert!(prefix_css(css, "wx").is_err(), "{css}");
        }
    }

    #[test]
    fn import_and_namespace_statements_are_written_like_css_tree_or_refused() {
        let ok = prefix_css(
            "@import 'a.css';@namespace svg 'u';@namespace 'v';.a{b:c}",
            "w",
        )
        .unwrap();
        assert_eq!(
            ok,
            "@import \"a.css\";@namespace svg\"u\";@namespace \"v\";.w .a{b:c}"
        );
        for bad in [
            "@import \"a.css\" screen;",
            "@import url(a.css);",
            ".a{b:c}@import \"a.css\";",
            "@namespace 'v';@import \"a.css\";",
            "@import \"a.css\"",
            "@import /*x*/ \"a.css\";",
            "@media screen{@import \"a.css\";}",
            "@import \"a\\\"b\";",
        ] {
            assert!(prefix_css(bad, "w").is_err(), "{bad}");
        }
    }

    #[test]
    fn property_writes_syntax_with_double_quotes_and_refuses_other_strings() {
        assert_eq!(
            prefix_css("@property --a{syntax:'<length>';inherits:false}", "wx").unwrap(),
            "@property --a{syntax:\"<length>\";inherits:false}"
        );
        for css in [
            "@property a{syntax:'*'}",
            "@property --a{syntax:'a\\'b'}",
            "@property --a{syntax:'it\"s'}",
            "@property --a{syntax:'x}",
            "@property --a{syntax:'x'  'y'}",
            "@property --a{initial-value:'x'}",
            "@property --a b{syntax:'*'}",
            "@property{syntax:'*'}",
            "@media print{@property --a{syntax:'*'}}",
            "a{content:'x'}",
            "a{b:c}@property --a{syntax:'*';;}",
        ] {
            assert!(prefix_css(css, "wx").is_err(), "{css}");
        }
    }

    #[test]
    fn refuses_what_it_cannot_write_like_css_tree() {
        for css in [
            "@supports not (a:b){a{b:c}}",
            "@supports (a:b) and (c:d){a{b:c}}",
            "@supports (a:b) (c:d){a{b:c}}",
            "@supports selector(a){a{b:c}}",
            "@supports{a{b:c}}",
            "@keyframes{from{a:b}}",
            "@container{a{b:c}}",
            "@container (a:b)  and (c:d){a{b:c}}",
            "@container a\n(b:c){a{b:c}}",
            "@container /* c */ (a:b){a{b:c}}",
            "@container (width>=1px){a{b:c}}",
            "@container (a:b){b:c}",
            "@font-face a{b:c}",
            "@counter-style{a:b}",
            "@counter-style a b{c:d}",
            "@counter-style none{a:b}",
            "@media print{@counter-style a{b:c}}",
            "@page a{b:c}",
            "@page :first :left{b:c}",
            "@page :nth(1){b:c}",
            "@page :first{b:c;;d:e}",
            "@media print{@page{b:c}}",
            "@starting-style a{b{c:d}}",
            "@font-face{b:c(d)}",
            "@font-face{b:c;;d:e}",
            "@font-face{b:c",
            "@media print{@font-face{b:c}}",
            "@supports (a:b){@font-face{b:c}}",
            "@keyframes none{from{a:b}}",
            "@keyframes a b{from{a:b}}",
            "@keyframes a{from,to{a:b}}",
            "@keyframes a{x{a:b}}",
            "@keyframes a{from{a:b(c)}}",
            "@keyframes a{@media print{from{a:b}}}",
            "@media print{@keyframes a{from{a:b}}}",
            "@keyframes a{from{a:b}",
            "@media not print{a{b:c}}",
            "@media only screen{a{b:c}}",
            "@media (width>=600px){a{b:c}}",
            "@media (min-width:600px) (max-width:700px){a{b:c}}",
            "@media screen and{a{b:c}}",
            "@media and (a:b){a{b:c}}",
            "@media (a:b) and screen{a{b:c}}",
            "@media (a:b),{a{b:c}}",
            "@media /* c */ print{a{b:c}}",
            "@media print{a:not(.b){c:d}}",
            "@media print{a{b:calc(1px + 2px)}}",
            "@media print{@media print{@media print{@media print{@media print{a{b:c}}}}}}",
            "@media print",
            "@media print{a{b:c}",
            "a:not(.b){c:d}",
            "a{b:calc(1px + 2px)}",
            "a{--x:1}",
            // Pairs whose generator spacing isn't known.
            "a{b:50% 50%}",
            "a{b:solid #fff}",
        ] {
            assert!(prefix_css(css, "wx").is_err(), "{css}");
        }
    }

    #[test]
    fn hash_is_w_and_eight_lowercase_base64url_characters() {
        let h = hash_of_all(&[""]);
        assert_eq!(h.len(), 9);

        assert_eq!(hash_of_all(&["a", "b"]), hash_of_all(&["ab"]));
    }

    #[test]
    fn tokenizes_like_the_css_tokenizer() {
        use Kind::*;
        for (word, kind) in [
            ("inf", Some(Ident)),
            ("nan", Some(Ident)),
            ("Infinity", Some(Ident)),
            ("-x", Some(Ident)),
            ("1e3", Some(Number)),
            ("1E3", Some(Number)),
            ("1e-3", Some(Number)),
            (".5", Some(Number)),
            ("-1", Some(Number)),
            ("-1px", Some(Dimension)),
            ("1e", Some(Dimension)),
            ("10%", Some(Percentage)),
            ("#fff", Some(Hash)),
            // More than one token, or one that isn't known.
            ("1.", None),
            ("-", None),
            ("1.e3", None),
            ("#", None),
        ] {
            let toks = tokenize(word).unwrap();
            let got = (toks.len() == 1 && toks[0].kind != Delim).then(|| toks[0].kind);
            assert_eq!(got, kind, "{word}");
        }
    }

    #[test]
    fn idents_before_signed_numbers_keep_their_space() {
        for (css, out) in [
            ("a{b:inf -1px}", "a{b:inf -1px}"),
            (
                "a{b:nan -1px;c:infinity -2px}",
                "a{b:nan -1px;c:infinity -2px}",
            ),
            ("a{b:0 -1px}", "a{b:0-1px}"),
            ("a{b:1E3 -1px}", "a{b:1E3-1px}"),
        ] {
            assert_eq!(prefix_css(css, "w").unwrap(), format!(".w {out}"), "{css}");
        }
    }

    #[test]
    fn a_comment_ends_a_token_in_a_value_and_is_refused_in_a_selector() {
        for (css, out) in [
            ("a{b:1px/**/solid}", "a{b:1px solid}"),
            ("a{b:a/**/-1px}", "a{b:a -1px}"),
            ("a{b:0/**/-1px}", "a{b:0-1px}"),
            ("/* c */a{b:c}/* d */e{f:g}", "a{b:c}.w e{f:g}"),
        ] {
            let want = out.replacen("a{", ".w a{", 1);
            assert_eq!(prefix_css(css, "w").unwrap(), want, "{css}");
        }
        for css in [
            "a/**/b{c:d}",
            "a/**/{c:d}",
            "a{co/**/lor:red}",
            "a /**/ b{c:d}",
        ] {
            assert!(prefix_css(css, "w").is_err(), "{css}");
        }
    }

    #[test]
    fn only_css_whitespace_separates_tokens() {
        for css in [
            "a{b:x\u{a0}y}",
            "a{b:1px\u{a0}solid}",
            "a\u{a0}b{c:d}",
            "a{b\u{a0}:c}",
            "a{b:1px\u{3000}solid}",
            "a{b:x\u{2028}y}",
            "a{b:x\u{b}y}",
        ] {
            assert!(prefix_css(css, "w").is_err(), "{css:?}");
        }
    }

    #[test]
    fn crlf_in_a_value_is_one_space() {
        // The token-table fixture row lost its CR in git, so check it here
        // with escapes: CR LF is CSS whitespace, like a plain space.
        assert_eq!(prefix_css("a{b:x\r\ny}", "wx").unwrap(), ".wx a{b:x y}");
        assert_eq!(prefix_css("a{b:x\ry}", "wx").unwrap(), ".wx a{b:x y}");
    }

    #[test]
    fn a_literal_control_character_is_not_a_comment() {
        // U+0001 used to mark comment positions; it is ordinary input.
        for css in ["a{b:x\u{1}y}", "a{b:x\u{1}}", "\u{1}a{b:c}"] {
            assert!(prefix_css(css, "w").is_err(), "{css:?}");
        }
    }

    #[test]
    fn empty_declarations_are_refused_unless_trailing() {
        for css in ["a{b:x;;c:d}", "a{;b:c}", "a{b:c;;}", "a{b:c; ;d:e}", "a{;}"] {
            assert!(prefix_css(css, "w").is_err(), "{css}");
        }
        for (css, out) in [
            ("a{}", "a{}"),
            ("a{b:c;}", "a{b:c}"),
            ("a{ b:c ; }", "a{b:c}"),
        ] {
            assert_eq!(prefix_css(css, "w").unwrap(), format!(".w {out}"), "{css}");
        }
    }

    #[test]
    fn refusals_escape_non_printing_characters() {
        let err = prefix_css("a{b:1px\u{b}solid}", "w").unwrap_err();
        assert!(err.contains("\\u{b}"), "{err}");
        assert!(!err.contains('\u{b}'), "{err:?}");
    }

    #[test]
    fn selectors_css_tree_keeps_raw_or_doubles_are_refused() {
        // css-tree can't parse these preludes and keeps them as Raw, which
        // webc writes unprefixed; and it keeps repeated combinators that a
        // hand join would lose. Refused, not guessed.
        for selector in [
            "a.", "a#", "a:", "a::", ".", "#", ":", "a..b", ".1a", "-1a", "a:1", "a:b:", ":::a",
            ".-1", "a.-", "-", ":host:", ":host.", "a>>b", "a > > b", "a>+b",
        ] {
            let css = format!("{selector}{{b:c}}");
            assert!(prefix_css(&css, "w").is_err(), "{css}");
        }
        // A property css-tree can't parse is Raw too, and webc keeps its spaces.
        assert!(prefix_css("a{1b : c}", "w").is_err());
    }

    #[test]
    fn plus_led_numbers_join_like_css_tree() {
        // css-tree 0.11.3 writes no space before a `+` led number.
        for (value, out) in [
            ("1 +1", "1+1"),
            ("x +1", "x+1"),
            ("1px +1px", "1px+1px"),
            ("1 +1px", "1+1px"),
            ("x +1px", "x+1px"),
            ("1px +1", "1px+1"),
            ("1 +.5", "1+.5"),
        ] {
            let css = format!("a{{b:{value}}}");
            assert_eq!(
                prefix_css(&css, "w").unwrap(),
                format!(".w a{{b:{out}}}"),
                "{css}"
            );
        }
        // Pairs the table doesn't know are refused, not guessed.
        assert!(prefix_css("a{b:#fff +1}", "w").is_err());
        assert!(prefix_css("a{b:x +y}", "w").is_err());
    }

    #[test]
    fn from_and_to_types_are_not_prefixed_or_accepted() {
        // webc skips selectors that start with the type `from`/`to`; Brrrty
        // refuses every such selector, whatever follows the type.
        for selector in ["to.a", "from:hover", "to#x", "from", "to", "to b", "from>b"] {
            let css = format!("{selector}{{b:c}}");
            assert!(prefix_css(&css, "w").is_err(), "{css}");
        }
        // Not at the start of the selector, or a different case: prefixed.
        assert_eq!(prefix_css("a from{b:c}", "w").unwrap(), ".w a from{b:c}");
        assert_eq!(prefix_css("TO{b:c}", "w").unwrap(), ".w TO{b:c}");
    }
}
