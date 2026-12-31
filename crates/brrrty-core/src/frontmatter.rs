//! Front matter splitting and YAML parsing.

use std::collections::HashMap;
use std::sync::Arc;

use brrrty_js::Value;
use indexmap::IndexMap;

use crate::options::{FrontMatterDelimiters, FrontMatterExcerpt};
use crate::problem::{Problem, codes};

/// Page, layout and data-file data: a JavaScript object's own properties, in insertion order.
pub type Data = IndexMap<String, Value>;

/// Evaluated `---js` front matter by canonical file path: the data, or why it didn't evaluate.
/// Each is kept with the front matter it came from and is only found for that same text: a
/// virtual template and a file can share a path.
/// Built before the pages load (the runtime is one session) and read by the page threads.
#[derive(Debug, Default, Clone)]
pub struct FrontJs {
    /// The config sets `engines.yaml`: no page or layout may read YAML front matter natively.
    yaml_engine: bool,
    delimiters: FrontMatterDelimiters,
    files: std::collections::HashMap<std::path::PathBuf, (String, Result<Data, Problem>)>,
}

impl FrontJs {
    pub fn new(yaml_engine: bool, delimiters: FrontMatterDelimiters) -> Self {
        FrontJs {
            yaml_engine,
            delimiters,
            files: Default::default(),
        }
    }

    /// Whether the site's code gave the front matter of `file`, not Brrrty's own parser.
    pub fn gave(&self, file: &std::path::Path) -> bool {
        self.yaml_engine || self.files.contains_key(&Self::key(file))
    }

    /// Keep the `data` evaluated from the front matter of `source`, the text of `file`.
    pub fn insert(&mut self, file: &std::path::Path, source: &str, data: Result<Data, Problem>) {
        let source = source.strip_prefix('\u{feff}').unwrap_or(source);
        let body = next_line(source).map_or("", |(_, r)| block_to_delimiter(r, &self.delimiters).1);
        let matter = matter_before(source, body).to_string();
        self.files.insert(Self::key(file), (matter, data));
    }

    /// The data evaluated from `matter`, the front matter of `file` with its fences.
    fn get(&self, file: &std::path::Path, matter: &str) -> Option<&Result<Data, Problem>> {
        let (from, data) = self.files.get(&Self::key(file))?;
        (from == matter).then_some(data)
    }

    fn key(file: &std::path::Path) -> std::path::PathBuf {
        file.canonicalize().unwrap_or_else(|_| file.to_path_buf())
    }
}

/// The front matter of `source`, fences included: all of it before `body`, its end.
fn matter_before<'a>(source: &'a str, body: &str) -> &'a str {
    &source[..source.len() - body.len()]
}

fn engine_unread(first: &str) -> Problem {
    Problem::error(
        codes::FRONT_MATTER_INVALID,
        format!("front matter (opening line `{first}`) was not read by the config's yaml engine"),
    )
    .at(1, 1)
}

/// What to do with a front matter block in a language that isn't YAML or JSON.
#[derive(Clone, Copy)]
enum Scripts<'a> {
    /// Refuse it: Brrrty can't run it here.
    Refuse,
    /// Data from the blocks evaluated beforehand; refuse a block that wasn't.
    Table(&'a FrontJs, &'a std::path::Path),
    /// The page's data is unknown (a scan that needs only the body). With the flag set (the
    /// config has a yaml engine), a YAML block's data is an error: it can't be known here.
    Skip(bool),
}

/// Splits `source` into its front matter map and the body that follows.
///
/// Front matter is a first line of `---` (optionally followed by whitespace)
/// through the next `---` line. Both `\n` and `\r\n` are accepted; the body is
/// returned untouched. Without front matter the map is empty and the body is
/// the whole source. A `---js` block is refused: see [`split_front_matter_js`].
pub fn split_front_matter(source: &str) -> Result<(Data, &str), Problem> {
    split(source, Scripts::Refuse, &FrontMatterDelimiters::default())
}

/// [`split_front_matter`], with the data of a `---js` block taken from `table`, by `file`.
pub fn split_front_matter_js<'a>(
    source: &'a str,
    table: &FrontJs,
    file: &std::path::Path,
) -> Result<(Data, &'a str), Problem> {
    split(source, Scripts::Table(table, file), &table.delimiters)
}

/// The body after the front matter, whatever language it is in: for scans that read only the
/// body. A `---js` block's data is left empty.
/// With `yaml_engine`, a YAML block is an error: the config's engine reads it, not Brrrty.
/// `delimiters` are the lines that fence the block.
pub fn split_front_matter_body<'a>(
    source: &'a str,
    yaml_engine: bool,
    delimiters: &FrontMatterDelimiters,
) -> Result<(Data, &'a str), Problem> {
    split(source, Scripts::Skip(yaml_engine), delimiters)
}

/// The code of a `---js` block at the top of `source` (gray-matter's `js` and `javascript`
/// languages), for the runtime to evaluate.
/// `d` is the config's fences.
pub fn front_matter_script<'a>(source: &'a str, d: &FrontMatterDelimiters) -> Option<&'a str> {
    let source = source.strip_prefix('\u{feff}').unwrap_or(source);
    let (first, rest) = next_line(source)?;
    let lang = d.language_opener(first)?;
    if !is_script_language(lang) {
        return None;
    }
    Some(block_to_delimiter(rest, d).0)
}

/// The text between the `---` lines of a YAML front matter block at the top of `source`
/// (plain `---` or `---yaml`), for the config's own YAML parser to read. The text is what
/// gray-matter calls `file.matter`: it starts with the newline that ends the opener line and
/// stops before the newline of the closing `---`; a block with no lines is empty.
/// `d` is the config's fences.
pub fn front_matter_yaml_block<'a>(source: &'a str, d: &FrontMatterDelimiters) -> Option<&'a str> {
    let source = source.strip_prefix('\u{feff}').unwrap_or(source);
    let (first, rest) = next_line(source)?;
    let plain = d.is_open(first);
    let yaml = plain
        || d.language_opener(first)
            .is_some_and(|l| l.eq_ignore_ascii_case("yaml") || l.eq_ignore_ascii_case("yml"));
    if !yaml {
        return None;
    }
    // The opener line's own terminator (`\n` or `\r\n`) belongs to the text.
    let start = source.len() - rest.len();
    let lead = source[..start].len() - source[..start].trim_end_matches(['\n', '\r']).len();
    // A plain opener's text starts right after the three dashes, trailing spaces included; a
    // language opener's, at the line's terminator.
    let begin = if plain { d.open.len() } else { start - lead };
    let mut offset = 0;
    let mut remaining = rest;
    while let Some((line, after)) = next_line(remaining) {
        if d.is_close(line) {
            if offset == 0 {
                return Some("");
            }
            // Up to, not including, the `\n` that precedes the closing line.
            return Some(&source[begin..start + offset - 1]);
        }
        offset += remaining.len() - after.len();
        remaining = after;
    }
    // Unclosed: the matter runs to the end of the file.
    Some(&source[begin..])
}

fn is_script_language(lang: &str) -> bool {
    lang.eq_ignore_ascii_case("js") || lang.eq_ignore_ascii_case("javascript")
}

/// The text up to the closing `---` line (or the end of the file, as gray-matter reads an
/// unclosed block) and the body after it.
/// `d` is the config's fences.
fn block_to_delimiter<'a>(rest: &'a str, d: &FrontMatterDelimiters) -> (&'a str, &'a str) {
    let mut offset = 0;
    let mut remaining = rest;
    loop {
        match next_line(remaining) {
            Some((line, _)) if d.is_close(line) => {
                // gray-matter closes at `\n---` and strips only a `\r` and a `\n` right after
                // the fence, so spaces after it stay in the body.
                let body = &rest[offset + d.close.len()..];
                let body = body.strip_prefix('\r').unwrap_or(body);
                return (&rest[..offset], body.strip_prefix('\n').unwrap_or(body));
            }
            Some((_, after)) => {
                offset += remaining.len() - after.len();
                remaining = after;
            }
            None => return (rest, ""),
        }
    }
}

fn split<'a>(
    source: &'a str,
    scripts: Scripts<'_>,
    d: &FrontMatterDelimiters,
) -> Result<(Data, &'a str), Problem> {
    let source = source.strip_prefix('\u{feff}').unwrap_or(source);
    let Some((first, rest)) = next_line(source) else {
        return Ok((Data::new(), source));
    };
    let mut yaml_opener = d.is_open(first);
    let mut json_opener = false;
    if !yaml_opener && let Some(lang) = d.language_opener(first) {
        if lang.eq_ignore_ascii_case("yaml") || lang.eq_ignore_ascii_case("yml") {
            yaml_opener = true;
        } else if lang.eq_ignore_ascii_case("json") {
            json_opener = true;
        } else if is_script_language(lang) && !matches!(scripts, Scripts::Refuse) {
            let (_, body) = block_to_delimiter(rest, d);
            return match scripts {
                Scripts::Skip(_) => Ok((Data::new(), body)),
                Scripts::Table(t, file) => match t.get(file, matter_before(source, body)) {
                    Some(Ok(data)) => Ok((data.clone(), body)),
                    Some(Err(p)) => Err(p.clone()),
                    None => Err(unsupported(lang, first)),
                },
                Scripts::Refuse => unreachable!(),
            };
        } else if matches!(scripts, Scripts::Skip(_)) {
            return Ok((Data::new(), block_to_delimiter(rest, d).1));
        } else {
            // gray-matter reads these (`---toml`); 11ty 3 does too, and an unclosed block
            // runs to the end of the file. Writing the block as page text would be a silent
            // mismatch.
            return Err(unsupported(lang, first));
        }
    }
    if json_opener {
        let (json, body) = block_to_delimiter(rest, d);
        return Ok((
            parse_json(json).map_err(|p| unclosed_help(p, json, rest, d))?,
            body,
        ));
    }
    if !yaml_opener {
        return Ok((Data::new(), source));
    }

    // The closing line, or the end of the file: gray-matter reads an unclosed block as all
    // matter with an empty body.
    let (yaml, body) = block_to_delimiter(rest, d);
    // The config's own YAML parser reads this file's block, never Brrrty's.
    match scripts {
        Scripts::Table(t, file) => match t.get(file, matter_before(source, body)) {
            Some(done) => return done.clone().map(|data| (data, body)),
            None if t.yaml_engine => return Err(engine_unread(first)),
            None => {}
        },
        Scripts::Skip(true) => return Err(engine_unread(first)),
        _ => {}
    }
    Ok((
        parse_yaml(yaml, d.keep_fold_blanks).map_err(|p| unclosed_help(p, yaml, rest, d))?,
        body,
    ))
}

/// A block that ran to the end of the file and failed to parse is most often a forgotten
/// closing line: the prose below it was read as matter. Say so.
fn unclosed_help(p: Problem, block: &str, rest: &str, d: &FrontMatterDelimiters) -> Problem {
    if block.len() == rest.len() && p.help.is_none() {
        p.with_help(format!(
            "the front matter has no closing `{}` line, so the whole file was read as front matter; add the line after the front matter",
            d.close
        ))
    } else {
        p
    }
}

fn unsupported(lang: &str, first: &str) -> Problem {
    let help = if is_script_language(lang) {
        "turn on JavaScript data (`config.set_js_data(\"node\");`, or --js-data=node) to run it, or write the front matter as YAML, between plain `---` lines"
    } else {
        "write the front matter as YAML, between plain `---` lines"
    };
    Problem::error(
        codes::FRONT_MATTER_UNSUPPORTED,
        format!("front matter in `{lang}` (opening line `{first}`) is not supported yet"),
    )
    .at(1, 1)
    .with_help(help)
}

/// gray-matter's excerpt, as 11ty applies it (`TemplateContent`): the text of `body` before
/// the separator is set as data under the alias, and the separator and the line break after
/// it leave the body. Returns the new body when it changed. `source` is the whole file. An
/// excerpt that can't be found or set as 11ty does is the file's problem.
pub fn apply_excerpt(
    data: &mut Data,
    source: &str,
    body: &str,
    opts: &FrontMatterExcerpt,
) -> Result<Option<String>, Problem> {
    let set = |s: &Option<String>| s.as_deref().filter(|s| !s.is_empty()).map(str::to_string);
    let open = set(&opts.open).unwrap_or_else(|| "---".into());
    // gray-matter gives up on a file that opens with the delimiter and then more of it
    // (`----`), before it looks for an excerpt.
    let source = source.strip_prefix('\u{feff}').unwrap_or(source);
    if let Some(after) = source.strip_prefix(open.as_str())
        && after.chars().next() == open.chars().last()
    {
        return Ok(None);
    }
    // gray-matter lets the page's own `excerpt_separator` win for finding the excerpt, but
    // 11ty strips only the configured one.
    let configured = set(&opts.separator).unwrap_or_else(|| "---".into());
    let found = match (set(&opts.delimiter), data.get("excerpt_separator")) {
        (Some(d), _) => d,
        (None, Some(own)) if own.js_truthy() => separator_text(own).ok_or_else(|| {
            Problem::error(
                codes::FRONT_MATTER_UNSUPPORTED,
                "`excerpt_separator` can't be read as text the way JavaScript does",
            )
            .with_help("write it as text, in quotes")
        })?,
        _ => set(&opts.separator).unwrap_or(open),
    };
    let Some(idx) = body.find(&found) else {
        return Ok(None);
    };
    let excerpt = &body[..idx];
    if excerpt.is_empty() {
        return Ok(None);
    }
    let alias = set(&opts.alias).unwrap_or_else(|| "page.excerpt".into());
    let path = crate::paginate::lodash_path(&alias, data);
    set_shared(data, &path, Value::String(excerpt.into())).map_err(|why| {
        Problem::error(
            codes::FRONT_MATTER_UNSUPPORTED,
            format!("the excerpt's `excerpt_alias` `{alias}` can't be set: {why}"),
        )
        .with_help("use a plain name for the alias, like `excerpt`, that the page's front matter doesn't set")
    })?;
    let marker = format!("{excerpt}{configured}");
    let Some(rest) = body.strip_prefix(&marker) else {
        return Ok(None);
    };
    Ok(Some(match rest.strip_prefix('\n') {
        // JavaScript's `trim`.
        Some(after) => format!(
            "{}\n{after}",
            excerpt.trim_matches(|c: char| c == '\u{feff}' || (c.is_whitespace() && c != '\u{85}'))
        ),
        None => format!("{excerpt}{rest}"),
    }))
}

/// `String(v)`, for the values whose text is the same everywhere: a date's depends on the
/// build's time zone and a function's is its source.
fn separator_text(v: &Value) -> Option<String> {
    match v {
        Value::Array(items) => {
            for item in items.iter() {
                separator_text(item)?;
            }
            Some(v.to_js_string())
        }
        Value::Undefined
        | Value::Null
        | Value::Bool(_)
        | Value::Number(_)
        | Value::String(_)
        | Value::Object(_) => Some(v.to_js_string()),
        _ => None,
    }
}

/// [`lodash_set`] as JavaScript does it: in the object itself. A YAML alias (`*name`) is the
/// same object as its anchor, so the change shows under every name that reaches it.
fn set_shared(data: &mut Data, path: &[String], value: Value) -> Result<(), String> {
    // The object lodash changes: the deepest one on the path that is already there. The
    // data itself has no other name.
    let mut target = None;
    let mut next = path.first().and_then(|k| data.get(k));
    for (depth, key) in path.iter().enumerate().skip(1) {
        let Some(object) = next.filter(|v| container(v).is_some()) else {
            break;
        };
        target = Some((object.clone(), depth));
        next = child(object, key);
    }
    let Some((old, depth)) = target else {
        return lodash_set(data, path, value);
    };
    let before = data.clone();
    lodash_set(data, path, value)?;
    let new = path[1..depth]
        .iter()
        .try_fold(&data[&path[0]], |v, k| child(v, k))
        .cloned();
    if let (Some(address), Some(new)) = (container(&old).map(|c| c.address()), new) {
        let mut seen = HashMap::from([(address, Some(new))]);
        *data = before
            .iter()
            .map(|(k, v)| (k.clone(), replaced(v, &mut seen).unwrap_or(v.clone())))
            .collect();
    }
    Ok(())
}

/// An object or list, which front matter can share through a YAML alias.
enum Container<'a> {
    Object(&'a Arc<Data>),
    Array(&'a Arc<Vec<Value>>),
}

impl Container<'_> {
    /// Which object or list this is.
    fn address(&self) -> usize {
        match self {
            Container::Object(o) => Arc::as_ptr(o) as usize,
            Container::Array(a) => Arc::as_ptr(a) as usize,
        }
    }
}

fn container(v: &Value) -> Option<Container<'_>> {
    match v {
        Value::Object(o) => Some(Container::Object(o)),
        Value::Array(a) => Some(Container::Array(a)),
        // Nothing YAML makes: lodash can't set a property on a date, and the rest only
        // come from JavaScript.
        Value::Undefined
        | Value::Null
        | Value::Bool(_)
        | Value::Number(_)
        | Value::String(_)
        | Value::Date(_)
        | Value::Map(_)
        | Value::Function(_)
        | Value::Url(_)
        | Value::Printable(_)
        | Value::Refused(_) => None,
    }
}

fn child<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    match container(v)? {
        Container::Object(o) => o.get(key),
        Container::Array(a) => a.get(brrrty_js::array_index(key)? as usize),
    }
}

/// `v` rebuilt around the objects `seen` replaces, or `None` if it holds none of them. Each
/// object is rebuilt once, so what was shared stays shared (and aliases of aliases stay
/// cheap).
fn replaced(v: &Value, seen: &mut HashMap<usize, Option<Value>>) -> Option<Value> {
    let found = container(v)?;
    let address = found.address();
    if let Some(done) = seen.get(&address) {
        return done.clone();
    }
    let mut changed = false;
    let mut visit = |v: &Value| match replaced(v, seen) {
        Some(new) => {
            changed = true;
            new
        }
        None => v.clone(),
    };
    let new = match found {
        Container::Object(o) => Value::Object(Arc::new(
            o.iter().map(|(k, v)| (k.clone(), visit(v))).collect(),
        )),
        Container::Array(a) => Value::Array(Arc::new(a.iter().map(visit).collect())),
    };
    let new = changed.then_some(new);
    seen.insert(address, new.clone());
    new
}

/// `lodash.set`, lists included. `Err` says why when the result has no [`Value`]: a named
/// property on a list, date or function, or a list with holes.
fn lodash_set(data: &mut Data, path: &[String], value: Value) -> Result<(), String> {
    let Some((key, rest)) = path.split_first() else {
        return Ok(());
    };
    if matches!(key.as_str(), "__proto__" | "constructor" | "prototype") {
        return Err(format!("lodash doesn't set `{key}`"));
    }
    let new = lodash_child(data.get(key), key, rest, value)?;
    data.insert(key.clone(), new);
    Ok(())
}

/// What `old`, the value at `key`, becomes when `rest` is set inside it.
fn lodash_child(
    old: Option<&Value>,
    key: &str,
    rest: &[String],
    value: Value,
) -> Result<Value, String> {
    let Some(next) = rest.first() else {
        return Ok(value);
    };
    let index = brrrty_js::array_index(next).map(|i| i as usize);
    let mut list = match old {
        Some(Value::Object(o)) => {
            let mut o = o.as_ref().clone();
            lodash_set(&mut o, rest, value)?;
            return Ok(Value::Object(Arc::new(o)));
        }
        Some(Value::Array(a)) => a.as_ref().clone(),
        // lodash replaces a missing value or a primitive, by what the next key looks like.
        None
        | Some(
            Value::Undefined | Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_),
        ) => {
            if index.is_none() {
                let mut o = Data::new();
                lodash_set(&mut o, rest, value)?;
                return Ok(Value::Object(Arc::new(o)));
            }
            Vec::new()
        }
        Some(_) => return Err(format!("`{key}` is not a plain object or a list")),
    };
    let Some(i) = index else {
        return Err(format!(
            "`{key}` is a list, and `{next}` is not a position in it"
        ));
    };
    if i > list.len() {
        return Err(format!(
            "`{key}` would be a list with empty places before {i}"
        ));
    }
    let new = lodash_child(list.get(i), next, &rest[1..], value)?;
    if i == list.len() {
        list.push(new);
    } else {
        list[i] = new;
    }
    Ok(Value::Array(Arc::new(list)))
}

/// Returns the next line (without its line ending) and the text after it.
fn next_line(text: &str) -> Option<(&str, &str)> {
    if text.is_empty() {
        return None;
    }
    match text.find('\n') {
        Some(i) => Some((text[..i].trim_end_matches('\r'), &text[i + 1..])),
        None => Some((text, "")),
    }
}

/// Parses `---json` front matter. Like a JSON data file, a blank block is `{}`; a list or a
/// scalar is not data.
fn parse_json(text: &str) -> Result<Data, Problem> {
    if text.trim().is_empty() {
        return Ok(Data::new());
    }
    match serde_json::from_str::<serde_json::Value>(text) {
        Ok(v) => match Value::from_json(&v) {
            Value::Object(map) => Ok(Arc::unwrap_or_clone(map)),
            _ => Ok(Data::new()),
        },
        Err(e) => Err(Problem::error(
            codes::FRONT_MATTER_INVALID,
            format!(
                "invalid JSON front matter: {}",
                e.to_string()
                    .rsplit_once(" at line ")
                    .map_or_else(|| e.to_string(), |(m, _)| m.to_string())
            ),
        )
        .at(e.line() + 1, e.column().max(1))),
    }
}

/// Parses front matter YAML as js-yaml does (see [`crate::yaml`]), so scalars such as
/// `0123`, `.inf` and `2020-01-02` resolve to the numbers and dates 11ty sees.
/// With `keep_fold_blanks` (the site runs 11ty before 3.0.0) blanks before a fold in a quoted
/// scalar are kept: see `crate::yaml::load`.
fn parse_yaml(yaml: &str, keep_fold_blanks: bool) -> Result<Data, Problem> {
    match crate::yaml::load(yaml, keep_fold_blanks) {
        Ok(Value::Object(map)) => Ok(Arc::unwrap_or_clone(map)),
        // Lists and scalars are not data; 11ty renders the page with none.
        Ok(_) => Ok(Data::new()),
        // +1 for the opening `---` line.
        Err(e) => Err(Problem::error(
            codes::FRONT_MATTER_INVALID,
            format!("invalid YAML front matter: {}", e.message),
        )
        .at(e.line + 1, e.column.max(1))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::DateTime;

    fn s(x: &str) -> Value {
        Value::String(x.into())
    }
    fn n(x: f64) -> Value {
        Value::Number(x)
    }
    fn date(rfc3339: &str) -> Value {
        Value::Date(DateTime::parse_from_rfc3339(rfc3339).unwrap().into())
    }
    /// The value of `v:` in front matter.
    fn v(text: &str) -> Value {
        let (m, _) = split_front_matter(&format!("---\nv: {text}\n---\n")).unwrap();
        m["v"].clone()
    }
    /// [`v`], read as 11ty before 3.0.0 does: blanks before a fold in a quoted scalar kept.
    fn vk(text: &str) -> Value {
        let d = FrontMatterDelimiters {
            keep_fold_blanks: true,
            ..Default::default()
        };
        let (m, _) = split(&format!("---\nv: {text}\n---\n"), Scripts::Refuse, &d).unwrap();
        m["v"].clone()
    }

    /// The closing quote alone on its line, indented less than the block: what 11ty 2.0.1 and
    /// 3.1.8 give. 2.0.1 also keeps the blank before the break.
    #[test]
    fn closing_quote_alone_at_column_zero() {
        for (text, old, new) in [
            ("\"one two. \n\"", "one two.  ", "one two. "),
            ("'one two. \n'", "one two.  ", "one two. "),
            ("\"one two.\n\"", "one two. ", "one two. "),
            ("'one two.\n'", "one two. ", "one two. "),
            ("\"one\ntwo\n\"", "one two ", "one two "),
            ("\"one\n\n\"", "one\n", "one\n"),
            ("\"one\r\n\"", "one ", "one "),
            ("\n  e: \"one\n\"", "one ", "one "),
            ("\n  - \"one\n\"\n  - two", "one ", "one "),
        ] {
            // The string itself, or the one in the object or list that holds it.
            let scalar = |v: Value| {
                [v.get("e"), v.index(&Value::Number(0.0)), v]
                    .into_iter()
                    .find(|v| matches!(v, Value::String(s) if s.len() > 1))
                    .unwrap()
            };
            assert_eq!(scalar(vk(text)), Value::String(old.into()), "2.x: {text:?}");
            assert_eq!(scalar(v(text)), Value::String(new.into()), "3.x: {text:?}");
        }
    }

    #[test]
    fn multiline_flow_scalar_continuation_at_column_zero() {
        let (m, _) = split_front_matter(
            "---\ntitle: t\nd: \"First line.\nSecond line.\"\ns: 'one\ntwo'\n---\nhi\n",
        )
        .unwrap();
        assert_eq!(m["d"], s("First line. Second line."));
        assert_eq!(m["s"], s("one two"));
    }

    #[test]
    fn multiline_flow_scalar_under_indented_when_nested() {
        let (m, _) = split_front_matter(
            "---\nseo:\n  desc: \"First line.\nSecond line.\"\nseo2:\n  desc: \"A.\n B.\"\nlist:\n  - \"one\ntwo\"\n---\nhi\n",
        )
        .unwrap();
        assert_eq!(m["seo"].get("desc"), s("First line. Second line."));
        assert_eq!(m["seo2"].get("desc"), s("A. B."));
        assert_eq!(m["list"].index(&Value::Number(0.0)), s("one two"));
    }

    #[test]
    fn invalid_yaml_message_has_no_relative_positions() {
        let p = split_front_matter("---\ntitle: [oops\n---\nbody\n").unwrap_err();
        assert!(!p.message.contains("at line"), "{}", p.message);
        assert!(p.line.is_some() && p.column.is_some());
    }

    #[test]
    fn splits_lf_and_crlf_identically() {
        let (a, body_a) = split_front_matter("---\ntitle: Hi\n---\nBody\n").unwrap();
        let (b, body_b) = split_front_matter("---\r\ntitle: Hi\r\n---\r\nBody\r\n").unwrap();
        assert_eq!(a, b);
        assert_eq!(a["title"], s("Hi"));
        assert_eq!(body_a, "Body\n");
        assert_eq!(body_b, "Body\r\n");
    }

    #[test]
    fn no_front_matter_returns_whole_source() {
        let (m, body) = split_front_matter("no front matter\n").unwrap();
        assert!(m.is_empty());
        assert_eq!(body, "no front matter\n");
    }

    #[test]
    fn invalid_yaml_reports_file_line() {
        let p = split_front_matter("---\ntitle: [unclosed\n---\nbad\n").unwrap_err();
        assert_eq!(p.code, codes::FRONT_MATTER_INVALID);
        assert_eq!(p.line, Some(3));
    }

    #[test]
    fn ignores_unknown_keys_like_disqus() {
        let (m, _) = split_front_matter("---\ndisqus: true\ntitle: X\n---\n").unwrap();
        assert_eq!(m["disqus"], Value::Bool(true));
    }

    /// Probed with 11ty 3.1.8: `date: 2020-01-02` is a `Date` (it prints as
    /// `Wed Jan 01 2020 ...` and `| date: "%s"` is 1577923200), not a string.
    #[test]
    fn unquoted_timestamps_are_dates() {
        assert_eq!(v("2020-01-02"), date("2020-01-02T00:00:00Z"));
        assert_eq!(v("2020-01-02T03:04:05+02:00"), date("2020-01-02T01:04:05Z"));
        assert_eq!(v("2020-01-02 03:04:05"), date("2020-01-02T03:04:05Z"));
        assert_eq!(v("2020-01-02T03:04:05Z"), date("2020-01-02T03:04:05Z"));
        assert_eq!(v("2020-01-02t03:04:05Z"), date("2020-01-02T03:04:05Z"));
        assert_eq!(
            v("2020-01-02 03:04:05 +02:00"),
            date("2020-01-02T01:04:05Z")
        );
        assert_eq!(v("2020-01-02 03:04:05 Z"), date("2020-01-02T03:04:05Z"));
        assert_eq!(v("2020-1-2 3:04:05"), date("2020-01-02T03:04:05Z"));
        assert_eq!(v("2020-01-02T03:04:05-5"), date("2020-01-02T08:04:05Z"));
        // Fractions keep three digits, truncated.
        assert_eq!(
            v("2020-01-02T03:04:05.123456Z"),
            date("2020-01-02T03:04:05.123Z")
        );
        assert_eq!(v("2020-01-02 03:04:05.5"), date("2020-01-02T03:04:05.500Z"));
        // `Date.UTC` rolls fields over.
        assert_eq!(v("2020-13-45"), date("2021-02-14T00:00:00Z"));
        assert_eq!(v("2020-02-30"), date("2020-03-01T00:00:00Z"));
        assert_eq!(v("2020-01-02T25:61:61"), date("2020-01-03T02:02:01Z"));
        // Quoted, or not shaped like a timestamp: strings.
        assert_eq!(v("'2020-01-02'"), s("2020-01-02"));
        assert_eq!(v("\"2020-01-02\""), s("2020-01-02"));
        assert_eq!(v("2020-1-2"), s("2020-1-2"));
        assert_eq!(v("2020-01-02T03:04:05+0200"), s("2020-01-02T03:04:05+0200"));
        assert_eq!(v("2020-01-02t03:04:05z"), s("2020-01-02t03:04:05z"));
        // Nested values resolve too.
        assert_eq!(
            split_front_matter("---\nk: [1, 2020-01-02]\n---\n")
                .unwrap()
                .0["k"],
            Value::Array(Arc::new(vec![n(1.0), date("2020-01-02T00:00:00Z")]))
        );
    }

    /// js-yaml (11ty before 3.0.0, probed on 1.0.0 and 2.0.1) keeps the blanks before a line break in a quoted scalar (the YAML
    /// spec strips them); a plain scalar still strips them. Seen in a corpus
    /// site (brrrty#942).
    #[test]
    fn trailing_blanks_before_fold_in_quoted_scalars() {
        assert_eq!(vk("\"one two.  \n  three\""), s("one two.   three"));
        assert_eq!(vk("'one two.  \n  three'"), s("one two.   three"));
        assert_eq!(vk("\"a \\ \n b\""), s("a   b"));
        assert_eq!(vk("one two.  \n  three"), s("one two. three"));
        assert_eq!(vk("\"a\\ \n b\""), s("a  b"));
        // Tabs are blanks too, and so is a first line of only blanks.
        assert_eq!(vk("\"one\t\n three\""), s("one\t three"));
        assert_eq!(vk("\"  \n three\""), s("   three"));
        assert_eq!(vk("'it''s \\ \"x\"  \n b'"), s("it's \\ \"x\"   b"));
        // A blank line in the middle is indentation, not content.
        assert_eq!(vk("\"a\n  \n b\""), s("a\nb"));
    }

    /// The rewrite only touches the quoted token: tags, anchors, a span that
    /// runs past the closing quote, and an escaped break then a blank line.
    #[test]
    fn fold_fix_works_on_the_quoted_token_only() {
        assert_eq!(vk("!!str \"one  \n three\""), s("one   three"));
        assert_eq!(vk("&a \"one  \n three\""), s("one   three"));
        assert_eq!(vk("!!str 'one  \n three'"), s("one   three"));
        assert_eq!(
            vk("[ 'x  \n y', \"p  \n q\" ]"),
            Value::Array(Arc::new(vec![s("x   y"), s("p   q")]))
        );
        assert_eq!(vk("\"a\\\n   \n b\""), s("a\nb"));
        assert_eq!(vk("\"a \\\n  b  \n c\""), s("a b   c"));
    }

    /// A private-use char (icon fonts) next to a fold is left alone.
    #[test]
    fn private_use_char_survives_fold_fix() {
        let doc = "[\"\u{E000} home\", \"one two.  \n three\"]";
        assert_eq!(
            vk(doc),
            Value::Array(Arc::new(vec![s("\u{E000} home"), s("one two.   three")]))
        );
    }

    /// 11ty 3.0.0 and later (probed on 3.0.0 and 3.1.8) strip the blanks before a
    /// fold, as the YAML spec does, and so does the default.
    #[test]
    fn blanks_before_fold_are_stripped_from_11ty_3() {
        for (src, want) in [
            ("\"one two.  \n  three\"", "one two. three"),
            ("'one two.  \n  three'", "one two. three"),
            ("\"one\t\n three\"", "one three"),
            ("\"  \n three\"", " three"),
            ("!!str \"one  \n three\"", "one three"),
            ("&a \"one  \n three\"", "one three"),
            ("\"a\\\n   \n b\"", "a\nb"),
        ] {
            assert_eq!(v(src), s(want), "{src:?}");
        }
        assert_eq!(
            v("[ 'x  \n y', \"p  \n q\" ]"),
            Value::Array(Arc::new(vec![s("x y"), s("p q")]))
        );
    }

    /// Probed with 11ty 3.1.8: `0123`, `08` and `02134` print as `123`, `8`
    /// and `2134`; `0777` is decimal 777; `0x1F` is 31; `0o17` is 15.
    #[test]
    fn integers_like_js_yaml() {
        assert_eq!(v("0123"), n(123.0));
        assert_eq!(v("08"), n(8.0));
        assert_eq!(v("02134"), n(2134.0));
        assert_eq!(v("0777"), n(777.0));
        assert_eq!(v("0"), n(0.0));
        assert_eq!(v("00"), n(0.0));
        assert_eq!(v("0x1F"), n(31.0));
        assert_eq!(v("-0x1F"), n(-31.0));
        assert_eq!(v("0o17"), n(15.0));
        assert_eq!(v("0b101"), n(5.0));
        assert_eq!(v("+12"), n(12.0));
        assert_eq!(v("-08"), n(-8.0));
        assert_eq!(v("99999999999999999999"), n(1e20));
        // Not integers.
        assert_eq!(v("1_000"), s("1_000"));
        assert_eq!(v("1,000"), s("1,000"));
        assert_eq!(v("0b2"), s("0b2"));
        assert_eq!(v("0x"), s("0x"));
        assert_eq!(v("12:30:45"), s("12:30:45"));
        assert_eq!(v("'0123'"), s("0123"));
        // `-0` is read as plain 0.
        assert!(matches!(v("-0"), Value::Number(x) if x == 0.0 && x.is_sign_positive()));
    }

    /// Probed with 11ty 3.1.8: `.inf` prints `Infinity`, `.nan` prints `NaN`.
    #[test]
    fn floats_like_js_yaml() {
        assert_eq!(v(".inf"), n(f64::INFINITY));
        assert_eq!(v(".Inf"), n(f64::INFINITY));
        assert_eq!(v("+.INF"), n(f64::INFINITY));
        assert_eq!(v("-.inf"), n(f64::NEG_INFINITY));
        assert_eq!(v("-.INF"), n(f64::NEG_INFINITY));
        assert!(matches!(v(".nan"), Value::Number(x) if x.is_nan()));
        assert!(matches!(v(".NaN"), Value::Number(x) if x.is_nan()));
        assert_eq!(v("1e3"), n(1000.0));
        assert_eq!(v("1.5e3"), n(1500.0));
        assert_eq!(v(".5"), n(0.5));
        assert_eq!(v("5."), n(5.0));
        assert_eq!(v("09.5"), n(9.5));
        // Not floats.
        assert_eq!(v("+.5"), s("+.5"));
        assert_eq!(v("-.nan"), s("-.nan"));
        assert_eq!(v("1e400"), s("1e400"));
    }

    /// Probed with 11ty 3.1.8 (`{{ x | json }}`): front matter numbers that
    /// overflow to infinity stay strings, as js-yaml leaves them, however
    /// they are spelled. Underflow is 0, and a binary number too long for
    /// 64 bits but still finite is a number.
    #[test]
    fn overflowing_numbers_stay_strings() {
        let big_dec = format!("1{}", "0".repeat(400));
        let big_hex = format!("0x1{}", "0".repeat(300));
        for text in [
            "1e400", "-1e400", "+1e400", "1E400", "1e+400", "1.5e999", ".5e400", &big_dec, &big_hex,
        ] {
            assert_eq!(v(text), s(text), "{text}");
        }
        assert_eq!(v("1e-400"), n(0.0));
        assert!(
            matches!(v(&format!("0b{}", "1".repeat(836))), Value::Number(x) if x.is_finite() && x > 1e251)
        );
    }

    /// Probed with 11ty 3.1.8: only `~`, `null`, `Null` and `NULL` are null and
    /// only `true`/`false` in three spellings are booleans. `yes`, `no`, `on`
    /// and `off` are strings.
    #[test]
    fn null_and_booleans_like_js_yaml() {
        for text in ["~", "null", "Null", "NULL", ""] {
            assert_eq!(v(text), Value::Null, "{text:?}");
        }
        assert_eq!(v("true"), Value::Bool(true));
        assert_eq!(v("True"), Value::Bool(true));
        assert_eq!(v("FALSE"), Value::Bool(false));
        for text in ["yes", "no", "on", "off", "Yes", "y", "tRue", "nULL"] {
            assert_eq!(v(text), s(text), "{text}");
        }
        assert_eq!(v("'null'"), s("null"));
        assert_eq!(v("\"true\""), s("true"));
    }

    #[test]
    fn structure_like_js_yaml() {
        let load = |t: &str| split_front_matter(&format!("---\n{t}\n---\n")).map(|(m, _)| m);
        // Duplicate keys are an error.
        assert!(load("a: 1\na: 2").is_err());
        // Merge keys: explicit keys win, in either order.
        let m = load("base: &b {x: 1, y: 2}\nm:\n  <<: *b\n  y: 3").unwrap();
        let Value::Object(o) = &m["m"] else { panic!() };
        assert_eq!(o.keys().collect::<Vec<_>>(), ["x", "y"]);
        assert_eq!(o["y"], n(3.0));
        let m = load("base: &b {x: 1, y: 2}\nm:\n  y: 3\n  <<: *b").unwrap();
        let Value::Object(o) = &m["m"] else { panic!() };
        assert_eq!(o.keys().collect::<Vec<_>>(), ["y", "x"]);
        assert_eq!(o["y"], n(3.0));
        // Aliases copy the anchored value; non-string keys become strings.
        let m = load("a: &x [1, 2]\nb: *x\n1: one\ntrue: t").unwrap();
        assert_eq!(m["a"], m["b"]);
        assert_eq!(m["1"], s("one"));
        assert_eq!(m["true"], s("t"));
        // Block scalars and `!!str` are strings.
        let m = load("a: |\n  x\nb: !!str 123").unwrap();
        assert_eq!(m["a"], s("x\n"));
        assert_eq!(m["b"], s("123"));
        // Unknown tags are refused.
        assert!(load("a: !custom x").is_err());
        // A second document is an error, as in js-yaml.
        assert!(crate::yaml::load("a: 1\n---\nb: 2", false).is_err());
    }

    #[test]
    fn empty_front_matter_and_trailing_whitespace_delimiter() {
        let (m, body) = split_front_matter("---  \n---\nx").unwrap();
        assert!(m.is_empty());
        assert_eq!(body, "x");
    }

    #[test]
    fn text_after_the_closing_fence_stays_in_the_body() {
        // gray-matter closes at `\n---` and strips only a `\r` and `\n` right after it.
        let (m, body) = split_front_matter("---\na: 1\n--- \n\nx").unwrap();
        assert_eq!(m.len(), 1);
        assert_eq!(body, " \n\nx");
        let (_, body) = split_front_matter("---\na: 1\r\n---  \r\nx").unwrap();
        assert_eq!(body, "  \r\nx");
        // The plain case is unchanged.
        assert_eq!(split_front_matter("---\na: 1\n---\nx").unwrap().1, "x");
        assert_eq!(split_front_matter("---\na: 1\r\n---\r\nx").unwrap().1, "x");
        assert_eq!(split_front_matter("---\na: 1\n---").unwrap().1, "");
    }

    #[test]
    fn language_front_matter_is_refused_not_rendered() {
        let p =
            split_front_matter("---js\nconst title = \"T\";\n---\n# {{ title }}\n").unwrap_err();
        assert_eq!(p.code, codes::FRONT_MATTER_UNSUPPORTED);
        assert_eq!(p.line, Some(1));
        assert!(p.message.contains("`js`"), "{}", p.message);
        let p = split_front_matter("---toml\na = 1\n---\nx").unwrap_err();
        assert_eq!(p.code, codes::FRONT_MATTER_UNSUPPORTED);
        // Not front matter: no closing line, or not a language name.
        assert!(
            split_front_matter("---js-x y\nno close\n")
                .unwrap()
                .0
                .is_empty()
        );
        assert_eq!(
            split_front_matter("-----\na\n---\nx").unwrap().1,
            "-----\na\n---\nx"
        );
        // yaml is parsed.
        let (m, body) = split_front_matter("---yaml\na: 1\n---\nx").unwrap();
        assert_eq!(m.len(), 1);
        assert_eq!(body, "x");
    }

    #[test]
    fn json_front_matter_is_parsed() {
        let (m, body) =
            split_front_matter("---json\n{\"title\": \"T\", \"n\": 2}\n---\n# x\n").unwrap();
        assert_eq!(m.get("title"), Some(&Value::String("T".into())));
        assert_eq!(m.len(), 2);
        assert_eq!(body, "# x\n");
        // A space after the dashes still names the language.
        let (m, _) = split_front_matter("--- json\n{\"a\": 1}\n---\nx").unwrap();
        assert_eq!(m.len(), 1);
        let p = split_front_matter("---json\n{oops\n---\nx").unwrap_err();
        assert_eq!(p.code, codes::FRONT_MATTER_INVALID);
    }

    #[test]
    fn unclosed_and_spaced_language_openers_are_front_matter() {
        // gray-matter: an unclosed block runs to the end of the file.
        let p = split_front_matter("---js\nconst a = 1;\n").unwrap_err();
        assert_eq!(p.code, codes::FRONT_MATTER_UNSUPPORTED);
        let p = split_front_matter("--- js\nconst a = 1;\n---\nx").unwrap_err();
        assert_eq!(p.code, codes::FRONT_MATTER_UNSUPPORTED);
        assert!(p.message.contains("`js`"), "{}", p.message);
        let (m, body) = split_front_matter("--- yaml\na: 1\n---\nx").unwrap();
        assert_eq!(m.len(), 1);
        assert_eq!(body, "x");
    }

    #[test]
    fn unclosed_front_matter_runs_to_the_end_of_the_file() {
        // gray-matter: no closing line means the rest of the file is the matter, body empty.
        let (m, body) = split_front_matter("---\ntitle: A\ntags:\n  - x\n").unwrap();
        assert_eq!(m.len(), 2);
        assert_eq!(body, "");
        let (m, body) = split_front_matter("---\ntitle: A").unwrap();
        assert_eq!(m.len(), 1);
        assert_eq!(body, "");
        // A forgotten closer above a prose body: the parse error says so.
        let p = split_front_matter("---\ntitle: P\n\nSome body text.\n").unwrap_err();
        assert!(p.help.as_deref().unwrap_or("").contains("no closing `---`"));
        // A closed block with bad YAML gets no such help.
        let p = split_front_matter("---\ntitle: [x\n---\nbody\n").unwrap_err();
        assert!(p.help.is_none());
        // Still an error when the matter itself is bad.
        let p = split_front_matter("---\ntitle: [unclosed\n").unwrap_err();
        assert_eq!(p.code, codes::FRONT_MATTER_INVALID);
    }

    #[test]
    fn non_mapping_yaml_is_empty_data() {
        let (m, body) = split_front_matter("---\n- a\n- b\n---\nlist fm\n").unwrap();
        assert!(m.is_empty());
        assert_eq!(body, "list fm\n");
        let (m, body) = split_front_matter("---\njust a scalar\n---\nx").unwrap();
        assert!(m.is_empty());
        assert_eq!(body, "x");
    }

    #[test]
    fn bom_is_stripped() {
        let (m, body) = split_front_matter("\u{feff}---\ntitle: bom\n---\nbom body").unwrap();
        assert_eq!(m["title"], s("bom"));
        assert_eq!(body, "bom body");
        let (m, body) = split_front_matter("\u{feff}plain").unwrap();
        assert!(m.is_empty());
        assert_eq!(body, "plain");
    }

    /// js-yaml skips a tab after the indentation spaces, so a tab-indented block
    /// sequence under a key is the same list as an unindented one.
    #[test]
    fn tab_indented_block_sequence_under_a_key() {
        let (m, body) =
            split_front_matter("---\ntitle: \"x\"\ntags: \n\t- website\n\t- two\n---\nhello")
                .unwrap();
        assert_eq!(m["title"], s("x"));
        assert_eq!(
            m["tags"],
            Value::Array(Arc::new(vec![s("website"), s("two")]))
        );
        assert_eq!(body, "hello");
        // Still refused where js-yaml refuses: a tab can't start a nested mapping key.
        assert!(split_front_matter("---\na:\n\tb: 1\n---\n").is_err());
    }

    /// js-yaml does not check the indentation of a flow collection's closing
    /// bracket, so `]` or `}` at column 0 under a block key is accepted.
    #[test]
    fn flow_collection_closer_at_column_zero() {
        let (m, _) = split_front_matter(
            "---\ntitle: T\nitems: [\n  {\n    \"a\": \"x\"\n  },\n  {\n    \"a\": \"y\"\n  }\n]\nafter: 1\n---\nbody",
        )
        .unwrap();
        let Value::Array(items) = &m["items"] else {
            panic!("not a list: {:?}", m["items"]);
        };
        assert_eq!(items.len(), 2);
        assert_eq!(m["after"], n(1.0));
        let (m, _) =
            split_front_matter("---\nk: {\n  a: 1,\n  b: [\n    2\n]\n}\nz: 3\n---\n").unwrap();
        assert_eq!(m["z"], n(3.0));
        let Value::Object(o) = &m["k"] else {
            panic!("not a map: {:?}", m["k"]);
        };
        assert_eq!(o.len(), 2);
    }

    #[test]
    fn closing_delimiter_without_body_newline() {
        let (m, body) = split_front_matter("---\na: 1\n---").unwrap();
        assert_eq!(m["a"], n(1.0));
        assert_eq!(body, "");
    }

    /// Nesting is capped so a hostile file is a Problem, not a stack overflow.
    #[test]
    fn deep_nesting_is_a_problem_not_an_abort() {
        let run = || {
            let mut block = String::from("---\n");
            for i in 0..10_000 {
                block.push_str(&"  ".repeat(i));
                block.push_str("k:\n");
            }
            let mut seq = String::from("---\nk:\n");
            for i in 0..10_000 {
                seq.push_str(&" ".repeat(i + 1));
                seq.push_str("-\n");
            }
            let flow = format!("---\nk: {}{}\n", "[".repeat(10_000), "]".repeat(10_000));
            for text in [block, seq, flow] {
                let p = split_front_matter(&format!("{text}---\n")).unwrap_err();
                assert_eq!(p.code, codes::FRONT_MATTER_INVALID);
                assert!(p.line.is_some());
            }
        };
        std::thread::Builder::new()
            .stack_size(2 << 20)
            .spawn(run)
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn depth_cap_allows_128_levels() {
        let nested = |n: usize| {
            let mut t = String::from("---\n");
            for i in 0..n {
                t.push_str(&"  ".repeat(i));
                t.push_str("k:\n");
            }
            t.push_str(&"  ".repeat(n));
            t.push_str("v: 1\n---\n");
            split_front_matter(&t).map(|_| ())
        };
        assert!(nested(127).is_ok());
        assert!(nested(128).is_err());
        let flow = |n: usize| {
            split_front_matter(&format!(
                "---\nk: {}{}\n---\n",
                "[".repeat(n),
                "]".repeat(n)
            ))
            .map(|_| ())
        };
        assert!(flow(127).is_ok());
        assert!(flow(128).is_err());
    }

    /// js-yaml hangs on `? *alias` (11ty never finishes); Brrrty refuses it.
    #[test]
    fn alias_as_mapping_key_is_refused_without_hanging() {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let r = split_front_matter("---\na: &a x\n? *a\n: y\n---\n");
            let _ = tx.send(r.map(|_| ()));
        });
        let r = rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("timed out");
        let p = r.unwrap_err();
        assert_eq!(p.code, codes::FRONT_MATTER_INVALID);
        assert!(p.message.contains("alias"), "{}", p.message);
    }

    /// Aliases count at their anchored depth, so a chain of them is capped too.
    #[test]
    fn alias_chains_are_depth_capped() {
        let mut t = String::from("---\nl0: &a0 [x]\n");
        for i in 1..30_000 {
            t.push_str(&format!("l{i}: &a{i} [*a{}]\n", i - 1));
        }
        t.push_str("---\n");
        std::thread::Builder::new()
            .stack_size(2 << 20)
            .spawn(move || {
                let p = split_front_matter(&t).unwrap_err();
                assert_eq!(p.code, codes::FRONT_MATTER_INVALID);
                assert!(p.line.is_some());
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn merge_chains_are_bounded_and_fast() {
        let mut t = String::from("---\nm0: &a0 {k0: 1}\n");
        for i in 1..3000 {
            t.push_str(&format!("m{i}: &a{i} {{<<: [*a{}], k{i}: 1}}\n", i - 1));
        }
        t.push_str("---\n");
        let start = std::time::Instant::now();
        let p = split_front_matter(&t).unwrap_err();
        assert_eq!(p.code, codes::FRONT_MATTER_INVALID);
        assert!(p.line.is_some());
        assert!(start.elapsed() < std::time::Duration::from_secs(1));
    }

    #[test]
    fn shallow_aliases_and_billion_laughs_stay_fast() {
        let mut t = String::from("---\na: &a [x, y]\n");
        for i in 0..1000 {
            t.push_str(&format!("k{i}: *a\n"));
        }
        let (m, _) = split_front_matter(&format!("{t}---\n")).unwrap();
        assert_eq!(m.len(), 1001);
        let mut laughs = String::from("---\nl0: &l0 [x, x, x, x, x, x, x, x, x]\n");
        for i in 1..10 {
            let p = i - 1;
            laughs.push_str(&format!(
                "l{i}: &l{i} [*l{p}, *l{p}, *l{p}, *l{p}, *l{p}, *l{p}, *l{p}, *l{p}, *l{p}]\n"
            ));
        }
        laughs.push_str("---\n");
        let start = std::time::Instant::now();
        // `l6` is 9^7 values: refused at its second `*l5`, which goes over.
        let p = split_front_matter(&laughs).unwrap_err();
        assert!(start.elapsed() < std::time::Duration::from_secs(1));
        assert_eq!(p.code, codes::FRONT_MATTER_INVALID);
        assert_eq!(
            p.message,
            "invalid YAML front matter: this YAML expands to more than 1000000 values through aliases (`*name`)"
        );
        assert_eq!((p.line, p.column), (Some(8), Some(15)));
        // Up to `l5` (597871 values with the lists) is fine.
        let six: String = laughs.lines().take(7).map(|l| format!("{l}\n")).collect();
        let (m, _) = split_front_matter(&format!("{six}---\n")).unwrap();
        assert_eq!(m.len(), 6);
        // A few merges are normal.
        let (m, _) = split_front_matter("---\nb: &b {x: 1}\nc:\n  <<: *b\n---\n").unwrap();
        assert_eq!(m.len(), 2);
    }

    #[test]
    fn evaluated_data_is_found_only_for_the_text_it_came_from() {
        let file = std::path::Path::new("/nonexistent/l.njk");
        for (opener, yaml_engine) in [("---js", false), ("---", true)] {
            let disk = format!("\u{feff}{opener}\nz: 1\n---\ndisk");
            let mut table = FrontJs::new(yaml_engine, Default::default());
            let data = Data::from_iter([("z".to_string(), Value::Bool(true))]);
            table.insert(file, &disk, Ok(data.clone()));
            let (found, body) = split_front_matter_js(&disk, &table, file).unwrap();
            assert_eq!((found, body), (data, "disk"));
            let other = format!("{opener}\nz: 2\n---\ndisk");
            assert!(split_front_matter_js(&other, &table, file).is_err());
        }
    }

    #[test]
    fn with_a_yaml_engine_brrrty_never_parses_yaml_front_matter_itself() {
        let src = "---\na: 1\n---\nx";
        let file = std::path::Path::new("/nonexistent/p.md");
        // No table entry for the file: native parsing is unreachable.
        assert!(split_front_matter_js(src, &FrontJs::new(true, Default::default()), file).is_err());
        assert!(split_front_matter_js(src, &FrontJs::new(false, Default::default()), file).is_ok());
        assert!(split_front_matter_body(src, true, &Default::default()).is_err());
        assert!(split_front_matter_body(src, false, &Default::default()).is_ok());
    }
}
