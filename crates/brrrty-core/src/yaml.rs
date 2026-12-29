//! YAML front matter parsed the way js-yaml 4 does it, the loader behind 11ty's
//! gray-matter.
//!
//! Scalar resolution is not what YAML crates that follow the YAML 1.2 core schema
//! do: js-yaml reads `0123` as 123, `.inf` as `Infinity`, and an unquoted timestamp
//! as a `Date`. Brrrty needs the raw scalar text and its quoting style to resolve
//! scalars itself, so this builds the value tree from `saphyr-parser` events instead
//! of deserializing through a typed API that has already decided each scalar's type.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock};

use brrrty_js::Value;
use chrono::DateTime;
use indexmap::IndexMap;
use regex::Regex;
use saphyr_parser::{Event, Parser, ScalarStyle, Span, Tag};

/// A YAML error with its 1-based position inside the YAML text.
#[derive(Debug)]
pub(crate) struct YamlError {
    pub message: String,
    pub line: usize,
    pub column: usize,
}

type Events<'a> = std::iter::Peekable<Parser<'a, saphyr_parser::StrInput<'a>>>;

/// Parses a single YAML document the way `js-yaml`'s `load` does.
///
/// `keep_fold_blanks`: 11ty before 3.0.0 keeps the blanks before a line break in a
/// quoted scalar; 3.0.0 on strips them, as the YAML spec does (probed on 1.0.0, 2.0.1,
/// 3.0.0 and 3.1.8).
pub(crate) fn load(text: &str, keep_fold_blanks: bool) -> Result<Value, YamlError> {
    // js-yaml accepts a quoted scalar whose continuation lines are indented
    // less than the enclosing block (it only warns); saphyr rejects them.
    // Indenting those lines does not change the
    // value (flow scalars strip leading blanks on continuation lines), so
    // retry with them indented, once per offending scalar.
    let mut text = std::borrow::Cow::Borrowed(text);
    for _ in 0..1000 {
        match load_scanning(&text, keep_fold_blanks) {
            Err(e) if e.message.contains("invalid indentation in quoted scalar") => {
                match indent_quoted_continuations(&text, e.line, e.column) {
                    Some(fixed) => text = std::borrow::Cow::Owned(fixed),
                    None => return Err(e),
                }
            }
            // js-yaml skips a tab that follows the indentation spaces, so a block
            // sequence indented with a tab is read at the spaces' indent; saphyr refuses.
            // Once a tab-indented entry is fixed, the scalar before it reports a tab
            // on its next line instead.
            Err(e)
                if e.message.contains("tabs disallowed within this context")
                    || e.message.contains("found a tab") =>
            {
                match drop_indent_tab(&text, e.line).or_else(|| drop_indent_tab(&text, e.line + 1))
                {
                    Some(fixed) => text = std::borrow::Cow::Owned(fixed),
                    None => return Err(e),
                }
            }
            // js-yaml does not check the indentation of a flow collection's closing
            // bracket; saphyr wants it indented past the block parent.
            Err(e) if e.message.contains("invalid indentation") => {
                match indent_flow_closer(&text, e.line) {
                    Some(fixed) => text = std::borrow::Cow::Owned(fixed),
                    None => return Err(e),
                }
            }
            other => return other,
        }
    }
    load_scanning(&text, keep_fold_blanks)
}

/// Indents 1-based `line`, which must start with a flow closer (`]` or `}`), to one
/// space past the line that opens its flow collection. Brackets inside quotes are
/// ignored.
fn indent_flow_closer(text: &str, line: usize) -> Option<String> {
    let lines: Vec<&str> = text.split('\n').collect();
    let closer = lines.get(line.checked_sub(1)?)?;
    let lead = closer.bytes().take_while(|b| *b == b' ').count();
    let closers = closer[lead..]
        .bytes()
        .take_while(|b| matches!(b, b']' | b'}'))
        .count();
    if closers == 0 {
        return None;
    }
    let mut depth = closers - 1;
    for i in (0..line - 1).rev() {
        let mut marks = Vec::new();
        let mut quote = None;
        let mut chars = lines[i].chars().peekable();
        while let Some(c) = chars.next() {
            match (quote, c) {
                (Some('"'), '\\') => {
                    chars.next();
                }
                (Some(q), c) if c == q => quote = None,
                (Some(_), _) => {}
                (None, '"' | '\'') => quote = Some(c),
                (None, '#') => break,
                (None, '[' | '{') => marks.push(true),
                (None, ']' | '}') => marks.push(false),
                _ => {}
            }
        }
        for open in marks.into_iter().rev() {
            if !open {
                depth += 1;
            } else if depth == 0 {
                let indent = lines[i].bytes().take_while(|b| *b == b' ').count() + 1;
                if indent <= lead {
                    return None;
                }
                let mut out = String::with_capacity(text.len() + indent);
                for (n, l) in lines.iter().enumerate() {
                    if n > 0 {
                        out.push('\n');
                    }
                    if n + 1 == line {
                        out.extend(std::iter::repeat_n(' ', indent - lead));
                    }
                    out.push_str(l);
                }
                return Some(out);
            } else {
                depth -= 1;
            }
        }
    }
    None
}

/// Removes the tabs that follow the leading spaces of 1-based `line`, but only
/// when the line is a block sequence entry (`- item`), the one place js-yaml
/// takes such a tab as plain separation.
fn drop_indent_tab(text: &str, line: usize) -> Option<String> {
    let mut offset = 0;
    for _ in 1..line {
        offset += text[offset..].find('\n')? + 1;
    }
    let rest = &text[offset..];
    let spaces = rest.bytes().take_while(|b| *b == b' ').count();
    let tabs = rest[spaces..].bytes().take_while(|b| *b == b'\t').count();
    let after = &rest[spaces + tabs..];
    if tabs == 0 || !(after.starts_with("- ") || after.starts_with("-\n") || after == "-") {
        return None;
    }
    let mut out = String::with_capacity(text.len());
    out.push_str(&text[..offset + spaces]);
    out.push_str(after);
    Some(out)
}

/// Indents every continuation line of the quoted scalar that starts at 1-based
/// `line` / `column` to at least the column of its opening quote.
fn indent_quoted_continuations(text: &str, line: usize, column: usize) -> Option<String> {
    let mut offset = 0;
    for _ in 1..line {
        offset += text[offset..].find('\n')? + 1;
    }
    let start = offset + text[offset..].char_indices().nth(column.checked_sub(1)?)?.0;
    let rest = &text[start..];
    let quote = rest.chars().next().filter(|c| *c == '"' || *c == '\'')?;
    let bytes = rest.as_bytes();
    let mut i = 1;
    let end = loop {
        match *bytes.get(i)? {
            b'\\' if quote == '"' => i += 2,
            b'\'' if quote == '\'' && bytes.get(i + 1) == Some(&b'\'') => i += 2,
            b if b as char == quote => break i,
            _ => i += 1,
        }
    };
    let (body, tail) = rest.split_at(end);
    let mut out = String::with_capacity(text.len() + 8);
    out.push_str(&text[..start]);
    let mut changed = false;
    let last = body.matches('\n').count();
    for (n, l) in body.split('\n').enumerate() {
        if n > 0 {
            out.push('\n');
            let lead = l.bytes().take_while(|b| *b == b' ').count();
            // The closing quote is on the last line, so that one isn't blank.
            let blank = n < last && l.trim_matches([' ', '\r']).is_empty();
            if !blank && !l.starts_with('\t') && lead < column {
                out.extend(std::iter::repeat_n(' ', column - lead));
                changed = true;
            }
        }
        out.push_str(l);
    }
    out.push_str(tail);
    changed.then_some(out)
}

fn load_scanning(text: &str, scan: bool) -> Result<Value, YamlError> {
    let mut events: Events<'_> = Parser::new_from_str(text).peekable();
    let mut builder = Builder {
        text: (scan && has_blank_before_break(text)).then(|| {
            // Char index -> byte offset, built once.
            let mut offsets: Vec<usize> = text.char_indices().map(|(i, _)| i).collect();
            offsets.push(text.len());
            (text, offsets)
        }),
        ..Builder::default()
    };
    let mut result = Value::Null;
    let mut documents = 0;
    while let Some(event) = events.next() {
        let (event, span) = event.map_err(|e| YamlError {
            message: e.info().to_string(),
            line: e.marker().line(),
            column: e.marker().col() + 1,
        })?;
        if matches!(event, Event::DocumentStart(_)) {
            documents += 1;
            if documents > 1 {
                return Err(error(
                    span,
                    "expected a single document in the stream, but found more",
                ));
            }
            builder.anchors.clear();
            builder.merged = 0;
            builder.size = 0;
            if let Some(Ok((next, _))) = events.peek()
                && matches!(next, Event::DocumentEnd)
            {
                continue;
            }
            result = builder.node(&mut events, 0)?;
        }
    }
    if builder.kept.is_empty() {
        return Ok(result);
    }
    // js-yaml keeps the blanks before a line break in a quoted scalar (the spec
    // strips them): rewrite those scalars so the parser keeps them, read again.
    let (src, _) = builder.text.take().expect("kept ranges come from a scan");
    let rewritten = rewrite_kept_blanks(src, &builder.kept);
    load_scanning(&rewritten, false)
}

fn has_blank_before_break(text: &str) -> bool {
    [" \n", "\t\n", " \r\n", "\t\r\n"]
        .iter()
        .any(|p| text.contains(p))
}

fn blank_before_break(raw: &str) -> bool {
    let b = raw.as_bytes();
    (1..b.len()).any(|i| {
        (b[i] == b'\n' || (b[i] == b'\r' && b.get(i + 1) == Some(&b'\n')))
            && matches!(b[i - 1], b' ' | b'\t')
    })
}

/// The byte range of the quoted token inside a scalar's span: the span may
/// start with properties (tag, anchor) and may run past the closing quote.
/// `None` when no well-formed quoted token is found; the parser's value stays.
fn quoted_token(raw: &str) -> Option<(usize, usize)> {
    let mut start = 0;
    loop {
        let rest = raw[start..].trim_start();
        start = raw.len() - rest.len();
        if rest.starts_with(['!', '&']) {
            start += rest.find(char::is_whitespace)?;
        } else {
            break;
        }
    }
    let quote = raw[start..]
        .chars()
        .next()
        .filter(|c| matches!(c, '"' | '\''))?;
    let mut chars = raw[start + 1..].char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        if quote == '"' && c == '\\' {
            chars.next();
        } else if c == quote {
            if quote == '\'' && matches!(chars.peek(), Some((_, '\''))) {
                chars.next();
            } else {
                return Some((start, start + 1 + i + 1));
            }
        }
    }
    None
}

/// Rewrites each quoted scalar at `ranges` (byte ranges of the quoted tokens)
/// as a double-quoted one whose blanks before a line break are escapes, which
/// the parser keeps. Other text is copied as is, so no input can collide.
fn rewrite_kept_blanks(text: &str, ranges: &[(usize, usize)]) -> String {
    let mut out = String::with_capacity(text.len() + 16);
    let mut at = 0;
    for &(start, end) in ranges {
        out.push_str(&text[at..start]);
        at = end;
        let raw = &text[start..end];
        let double = raw.starts_with('"');
        let inner = &raw[1..raw.len() - 1];
        out.push('"');
        let chars: Vec<char> = inner.chars().collect();
        let mut i = 0;
        // True when the previous char is content on its line (the opening
        // quote counts), so blanks after it that end the line are kept.
        let mut content = true;
        while i < chars.len() {
            let c = chars[i];
            if c == '\\' && double {
                out.push(c);
                // An escaped line break skips the next line's blanks, blank lines too.
                let skip = match (chars.get(i + 1), chars.get(i + 2)) {
                    (Some('\n'), _) => 1,
                    (Some('\r'), Some('\n')) => 2,
                    _ => 0,
                };
                if skip > 0 {
                    out.extend(&chars[i + 1..=i + skip]);
                    i += skip + 1;
                    content = false;
                } else {
                    if let Some(&n) = chars.get(i + 1) {
                        out.push(n);
                    }
                    i += 2;
                    content = true;
                }
            } else if c == ' ' || c == '\t' {
                let mut j = i;
                while j < chars.len() && matches!(chars[j], ' ' | '\t') {
                    j += 1;
                }
                let at_break = chars.get(j) == Some(&'\n')
                    || (chars.get(j) == Some(&'\r') && chars.get(j + 1) == Some(&'\n'));
                for &b in &chars[i..j] {
                    match (content && at_break, b) {
                        (true, ' ') => out.push_str("\\ "),
                        (true, _) => out.push_str("\\t"),
                        (false, _) => out.push(b),
                    }
                }
                i = j;
                content = true;
            } else {
                match c {
                    '\n' => content = false,
                    '\r' => {}
                    _ => content = true,
                }
                if double {
                    out.push(c);
                } else {
                    match c {
                        '\'' if chars.get(i + 1) == Some(&'\'') => {
                            out.push('\'');
                            i += 1;
                        }
                        '\\' => out.push_str("\\\\"),
                        '"' => out.push_str("\\\""),
                        _ => out.push(c),
                    }
                }
                i += 1;
            }
        }
        out.push('"');
    }
    out.push_str(&text[at..]);
    out
}

fn error(span: Span, message: impl Into<String>) -> YamlError {
    YamlError {
        message: message.into(),
        line: span.start.line(),
        column: span.start.col() + 1,
    }
}

#[derive(Default)]
struct Builder<'a> {
    /// Anchored values with their nesting height and expanded size.
    anchors: HashMap<usize, (Value, usize, usize)>,
    /// Nesting height of the value `node` returned last (0 for a scalar).
    height: usize,
    /// Nodes in the value `node` returned last, counting what aliases
    /// repeat in full: the size of the tree every walk of it visits.
    size: usize,
    /// Entries copied by `<<` merges so far.
    merged: usize,
    /// The source, while quoted scalars are still checked for blanks before a fold.
    text: Option<(&'a str, Vec<usize>)>,
    /// Byte ranges of quoted scalars with a blank before a line break.
    kept: Vec<(usize, usize)>,
}

/// The most entries `<<` merges may copy in one document. Chained merges copy
/// quadratically, and real front matter needs a handful.
const MAX_MERGED: usize = 100_000;

/// The most nodes a document may expand to, counting each alias as the
/// whole value it repeats. Aliases share their value, so parsing stays
/// cheap, but everything that walks the data (copying it into a page,
/// merging, `json`, comparing) visits the expanded tree: nested aliases
/// ("billion laughs") would never finish. Real front matter has hundreds.
pub(crate) const MAX_NODES: usize = 1_000_000;

fn too_big(span: Span) -> YamlError {
    error(
        span,
        format!("this YAML expands to more than {MAX_NODES} values through aliases (`*name`)"),
    )
}

/// Adds `n` nodes to `total`, refusing past the budget at `span`.
fn grow(total: &mut usize, n: usize, span: Span) -> Result<(), YamlError> {
    *total = total.saturating_add(n);
    if *total > MAX_NODES {
        return Err(too_big(span));
    }
    Ok(())
}

impl Builder<'_> {
    fn next<'a>(&self, events: &mut Events<'a>) -> Result<(Event<'a>, Span), YamlError> {
        match events.next() {
            Some(Ok(pair)) => Ok(pair),
            Some(Err(e)) => Err(YamlError {
                message: e.info().to_string(),
                line: e.marker().line(),
                column: e.marker().col() + 1,
            }),
            None => Err(YamlError {
                message: "unexpected end of the YAML".into(),
                line: 1,
                column: 1,
            }),
        }
    }

    fn node(&mut self, events: &mut Events<'_>, depth: usize) -> Result<Value, YamlError> {
        let (event, span) = self.next(events)?;
        let (value, anchor) = match event {
            Event::Alias(id) => {
                let (value, height, size) = self
                    .anchors
                    .get(&id)
                    .cloned()
                    .ok_or_else(|| error(span, "unidentified alias"))?;
                // An alias is the anchored value at this depth, so it counts in full.
                check_depth(depth + height, span)?;
                self.height = height;
                self.size = size;
                return Ok(value);
            }
            Event::Scalar(text, style, anchor, tag) => {
                if let Some((src, offsets)) = &self.text
                    && matches!(style, ScalarStyle::DoubleQuoted | ScalarStyle::SingleQuoted)
                {
                    let (from, to) = (offsets[span.start.index()], offsets[span.end.index()]);
                    if let Some((a, b)) = quoted_token(&src[from..to])
                        && blank_before_break(&src[from + a..from + b])
                    {
                        self.kept.push((from + a, from + b));
                    }
                }
                self.height = 0;
                self.size = 1;
                (scalar(&text, style, tag.as_deref(), span)?, anchor)
            }
            Event::SequenceStart(anchor, tag) => {
                check_collection_tag(tag.as_deref(), "seq", span)?;
                check_depth(depth + 1, span)?;
                let mut items = Vec::new();
                let mut deepest = 0;
                let mut total = 1;
                while !matches!(events.peek(), Some(Ok((Event::SequenceEnd, _)))) {
                    let at = peek_span(events);
                    items.push(self.node(events, depth + 1)?);
                    deepest = deepest.max(self.height);
                    grow(&mut total, self.size, at)?;
                }
                self.next(events)?;
                self.height = deepest + 1;
                self.size = total;
                (Value::Array(Arc::new(items)), anchor)
            }
            Event::MappingStart(anchor, tag) => {
                check_collection_tag(tag.as_deref(), "map", span)?;
                check_depth(depth + 1, span)?;
                (self.mapping(events, depth + 1)?, anchor)
            }
            _ => return Err(error(span, "unexpected YAML structure")),
        };
        if anchor != 0 {
            self.anchors
                .insert(anchor, (value.clone(), self.height, self.size));
        }
        Ok(value)
    }

    fn mapping(&mut self, events: &mut Events<'_>, depth: usize) -> Result<Value, YamlError> {
        let mut map: IndexMap<String, Value> = IndexMap::new();
        // Keys that came from a `<<` merge; an explicit key may replace those.
        let mut overridable: HashSet<String> = HashSet::new();
        let mut deepest = 0;
        let mut total = 1;
        while !matches!(events.peek(), Some(Ok((Event::MappingEnd, _)))) {
            let is_merge = matches!(
                events.peek(),
                Some(Ok((Event::Scalar(t, ScalarStyle::Plain, _, None), _))) if t == "<<"
            );
            let key_span = peek_span(events);
            if matches!(events.peek(), Some(Ok((Event::Alias(_), _)))) {
                // js-yaml hangs on these, so 11ty never finishes.
                return Err(error(key_span, "an alias can't be used as a mapping key"));
            }
            let key = self.node(events, depth)?;
            deepest = deepest.max(self.height);
            let value_span = peek_span(events);
            let value = self.node(events, depth)?;
            deepest = deepest.max(self.height);
            // A merge copies the source's entries, so it adds at most the
            // source's size.
            grow(&mut total, self.size.saturating_add(1), value_span)?;
            if is_merge {
                let sources: Vec<Value> = match &value {
                    Value::Array(items) => items.iter().cloned().collect(),
                    other => vec![other.clone()],
                };
                for source in sources {
                    let Value::Object(source) = source else {
                        return Err(error(
                            key_span,
                            "cannot merge mappings; the provided source object is unacceptable",
                        ));
                    };
                    self.merged += source.len();
                    if self.merged > MAX_MERGED {
                        return Err(error(key_span, "too many keys merged with `<<`"));
                    }
                    for (k, v) in source.iter() {
                        if !map.contains_key(k) {
                            map.insert(k.clone(), v.clone());
                            overridable.insert(k.clone());
                        }
                    }
                }
                continue;
            }
            let key = key_text(&key, key_span)?;
            if map.contains_key(&key) && !overridable.contains(&key) {
                return Err(error(key_span, "duplicated mapping key"));
            }
            overridable.remove(&key);
            map.insert(key, value);
        }
        self.next(events)?;
        self.height = deepest + 1;
        self.size = total;
        Ok(Value::Object(Arc::new(map)))
    }
}

/// Where the next event starts.
fn peek_span(events: &mut Events<'_>) -> Span {
    match events.peek() {
        Some(Ok((_, span))) => *span,
        _ => Span::empty(saphyr_parser::Marker::new(0, 1, 0)),
    }
}

/// The deepest nesting of mappings and sequences accepted.
const MAX_DEPTH: usize = 128;

fn check_depth(depth: usize, span: Span) -> Result<(), YamlError> {
    if depth > MAX_DEPTH {
        return Err(error(
            span,
            format!("nesting is deeper than {MAX_DEPTH} levels"),
        ));
    }
    Ok(())
}

/// A mapping key as JavaScript turns it into a property name.
fn key_text(key: &Value, span: Span) -> Result<String, YamlError> {
    if matches!(key, Value::Date(_)) {
        // `String(date)` depends on the machine's time zone.
        return Err(error(span, "a timestamp can't be used as a mapping key"));
    }
    Ok(key.to_js_string())
}

fn check_collection_tag(tag: Option<&Tag>, kind: &str, span: Span) -> Result<(), YamlError> {
    match tag {
        None => Ok(()),
        Some(t) if t.is_yaml_core_schema() && t.suffix == kind => Ok(()),
        Some(t) => Err(error(span, format!("unsupported YAML tag {t}"))),
    }
}

fn scalar(
    text: &str,
    style: ScalarStyle,
    tag: Option<&Tag>,
    span: Span,
) -> Result<Value, YamlError> {
    if let Some(tag) = tag {
        if !tag.is_yaml_core_schema() {
            return Err(error(span, format!("unknown tag {tag}")));
        }
        let expect = |ok: bool| {
            if ok {
                Ok(())
            } else {
                Err(error(span, format!("cannot resolve `{text}` as {tag}")))
            }
        };
        let resolved = resolve_plain(text);
        return match tag.suffix.as_str() {
            "str" => Ok(Value::String(text.into())),
            "null" => expect(matches!(resolved, Value::Null)).map(|()| Value::Null),
            "bool" => expect(matches!(resolved, Value::Bool(_))).map(|()| resolved),
            "int" | "float" => expect(matches!(resolved, Value::Number(_))).map(|()| resolved),
            "timestamp" => expect(matches!(resolved, Value::Date(_))).map(|()| resolved),
            _ => Err(error(span, format!("unsupported YAML tag {tag}"))),
        };
    }
    match style {
        ScalarStyle::Plain => Ok(resolve_plain(text)),
        _ => Ok(Value::String(text.into())),
    }
}

/// Resolves an unquoted scalar with js-yaml's default schema.
pub(crate) fn resolve_plain(text: &str) -> Value {
    if matches!(text, "" | "~" | "null" | "Null" | "NULL") {
        return Value::Null;
    }
    match text {
        "true" | "True" | "TRUE" => return Value::Bool(true),
        "false" | "False" | "FALSE" => return Value::Bool(false),
        _ => {}
    }
    if let Some(n) = resolve_int(text) {
        return Value::Number(n);
    }
    if let Some(n) = resolve_float(text) {
        return Value::Number(n);
    }
    if let Some(d) = resolve_timestamp(text) {
        return d;
    }
    Value::String(text.into())
}

/// js-yaml's `int`: decimal (leading zeros allowed and read as decimal), and
/// `0b`, `0o` and `0x` with an optional sign. No `_` separators.
fn resolve_int(text: &str) -> Option<f64> {
    let (sign, rest) = match text.as_bytes().first()? {
        b'-' => (-1.0, &text[1..]),
        b'+' => (1.0, &text[1..]),
        _ => (1.0, text),
    };
    if rest == "0" {
        return Some(0.0);
    }
    let radix = match rest.as_bytes() {
        [b'0', b'b', ..] => Some(2),
        [b'0', b'o', ..] => Some(8),
        [b'0', b'x', ..] => Some(16),
        _ => None,
    };
    let value = match radix {
        Some(radix) => {
            let digits = &rest[2..];
            if digits.is_empty() || !digits.chars().all(|c| c.is_digit(radix)) {
                return None;
            }
            digits.chars().fold(0.0_f64, |acc, c| {
                acc * f64::from(radix) + f64::from(c.to_digit(radix).unwrap_or(0))
            })
        }
        None => {
            if rest.is_empty() || !rest.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            rest.parse::<f64>().ok()?
        }
    };
    (value.is_finite()).then_some(sign * value)
}

static FLOAT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(?:[-+]?[0-9]+(?:\.[0-9]*)?(?:[eE][-+]?[0-9]+)?|\.[0-9]+(?:[eE][-+]?[0-9]+)?|[-+]?\.(?:inf|Inf|INF)|\.(?:nan|NaN|NAN))$",
    )
    .expect("float pattern is valid")
});

/// js-yaml's `float`, including `.inf`, `-.inf` and `.nan`. Finite-looking
/// text that overflows (`1e400`) stays a string.
fn resolve_float(text: &str) -> Option<f64> {
    if !FLOAT.is_match(text) {
        return None;
    }
    let lower = text.to_ascii_lowercase();
    let (sign, body) = match lower.as_bytes()[0] {
        b'-' => (-1.0, &lower[1..]),
        b'+' => (1.0, &lower[1..]),
        _ => (1.0, lower.as_str()),
    };
    match body {
        ".inf" => Some(sign * f64::INFINITY),
        ".nan" => Some(f64::NAN),
        _ => {
            let n: f64 = body.parse().ok()?;
            n.is_finite().then_some(sign * n)
        }
    }
}

static DATE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^([0-9]{4})-([0-9]{2})-([0-9]{2})$").expect("valid"));
static TIMESTAMP: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^([0-9]{4})-([0-9][0-9]?)-([0-9][0-9]?)(?:[Tt]|[ \t]+)([0-9][0-9]?):([0-9]{2}):([0-9]{2})(?:\.([0-9]*))?(?:[ \t]*(Z|([-+])([0-9][0-9]?)(?::([0-9]{2}))?))?$",
    )
    .expect("valid")
});

/// js-yaml's `timestamp`: a date, or a date and time with an optional zone. No
/// zone means UTC. `Date.UTC` rolls out-of-range fields over (month 13 is next
/// January), and the instant has millisecond precision.
fn resolve_timestamp(text: &str) -> Option<Value> {
    let num = |c: &regex::Captures<'_>, i: usize| -> f64 {
        c.get(i).map_or(0.0, |m| m.as_str().parse().unwrap_or(0.0))
    };
    let (year, month, day, hour, minute, second, millis, delta) =
        if let Some(c) = DATE.captures(text) {
            (num(&c, 1), num(&c, 2), num(&c, 3), 0.0, 0.0, 0.0, 0.0, 0.0)
        } else {
            let c = TIMESTAMP.captures(text)?;
            let mut fraction = c.get(7).map_or("", |m| m.as_str()).to_string();
            fraction.truncate(3);
            while !fraction.is_empty() && fraction.len() < 3 {
                fraction.push('0');
            }
            let delta = c.get(9).map_or(0.0, |sign| {
                let minutes = num(&c, 10) * 60.0 + num(&c, 11);
                let ms = minutes * 60_000.0;
                if sign.as_str() == "-" { -ms } else { ms }
            });
            (
                num(&c, 1),
                num(&c, 2),
                num(&c, 3),
                num(&c, 4),
                num(&c, 5),
                num(&c, 6),
                fraction.parse().unwrap_or(0.0),
                delta,
            )
        };
    let ms = date_utc(year, month - 1.0, day, hour, minute, second, millis) - delta;
    DateTime::from_timestamp_millis(ms as i64).map(|d| Value::Date(d.fixed_offset().into()))
}

/// JavaScript's `Date.UTC`, in milliseconds. Years 0 to 99 mean 1900 to 1999.
fn date_utc(year: f64, month: f64, day: f64, h: f64, m: f64, s: f64, ms: f64) -> f64 {
    let year = if (0.0..=99.0).contains(&year) {
        1900.0 + year
    } else {
        year
    };
    let y = year + (month / 12.0).floor();
    let mo = month.rem_euclid(12.0);
    let days = days_from_civil(y as i64, mo as i64 + 1, 1) as f64 + (day - 1.0);
    ((days * 24.0 + h) * 60.0 + m) * 60_000.0 + s * 1000.0 + ms
}

/// Days since 1970-01-01 of a proleptic Gregorian date (Howard Hinnant's algorithm).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}
