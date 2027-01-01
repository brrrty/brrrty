//! Eleventy 3.1.8's own filters: `slug`, `slugify`, `url` and `log`.
//!
//! They are engine-neutral: each is a [`FilterImpl`], a plain function from
//! the input, the positional arguments and a [`FilterEnv`] to a result. An
//! engine adapts them into its own filter type. `url` uses a path prefix of
//! `/`.
//!
//! Ported from `Filters/Slug.js`, `Filters/Slugify.js` and `Filters/Url.js`
//! in `@11ty/eleventy`, and from the packages they call: `slugify` 1.6.9,
//! `@sindresorhus/slugify` 2.2.1 and `@sindresorhus/transliterate`. Their
//! data tables are in `eleventy_tables.rs`, which `tools/gen-eleventy.mjs`
//! generates from those packages.

use std::cell::Cell;
use std::io::Write as _;
use std::sync::Arc;

use unicode_normalization::UnicodeNormalization;

use crate::eleventy_tables::{DIACRITICS, SLUG_CHARMAP, TRANSLITERATE};
use crate::{Tz, Value, is_js_whitespace, js_number_to_string};

/// A filter's error that starts with this is a refusal: the filter can't do
/// what was asked exactly, as opposed to the call failing as it would in
/// JavaScript. Nunjucks reports it as unsupported.
pub const REFUSAL_PREFIX: &str = "Brrrty ";

/// A filter that does not depend on a template engine.
pub type FilterImpl = fn(&Value, &[Value], &FilterEnv) -> Result<Value, String>;

/// A filter that a template engine can call: the closure form of
/// [`FilterImpl`], for filters that carry state, such as one written in a
/// config script.
pub type FilterFn =
    Arc<dyn Fn(&Value, &[Value], &FilterEnv) -> Result<Value, String> + Send + Sync>;

/// The keys a template's data lacks because Brrrty can't hold their values, each with why. 11ty
/// has them, so they aren't missing: a read of one refuses the page.
pub type Lacks = [(String, String)];

/// A template's variables as 11ty's `this.ctx` (Nunjucks) or `this.context.environments` (Liquid)
/// holds them: the data plus what the template set there.
#[derive(Debug, Clone)]
pub struct TemplateVars {
    values: indexmap::IndexMap<String, Value>,
    withheld: Vec<(String, String)>,
    /// A variable that 11ty has in another place among them.
    unplaced: Option<String>,
    /// Those the template made.
    made: Vec<(String, crate::functions::Made)>,
}

impl TemplateVars {
    /// The variables of a template that renders with `data`, which lacks `lacks`. One of those
    /// that the data has after all (a computed value, a layout's `content`) was set since. A list
    /// or an object there may be only what a computed value set inside it.
    pub fn new(data: &Value, lacks: &Lacks) -> Self {
        let values = match data {
            Value::Object(o) => o.as_ref().clone(),
            // value-wildcard-ok: a template's data is an object
            _ => Default::default(),
        };
        let part = |v: &Value| matches!(v, Value::Undefined | Value::Array(_) | Value::Object(_));
        let (withheld, whole): (Vec<_>, Vec<_>) =
            (lacks.iter().cloned()).partition(|(k, _)| values.get(k).is_none_or(part));
        let unplaced = whole.into_iter().next().map(|(k, _)| k);
        Self {
            values,
            withheld,
            unplaced,
            made: Vec::new(),
        }
    }

    /// The template set `name`, whatever the data had there.
    pub fn set(&mut self, name: &str, v: Value) {
        if let Some(i) = self.withheld.iter().position(|(k, _)| k == name) {
            self.withheld.remove(i);
            self.unplaced.get_or_insert_with(|| name.to_string());
        }
        self.values.insert(name.to_string(), v);
    }

    /// The value of `name` is a list or an object the template made.
    pub fn set_made(&mut self, name: &str, made: crate::functions::Made) {
        self.made.push((name.to_string(), made));
    }

    pub fn made(&self) -> &[(String, crate::functions::Made)] {
        &self.made
    }

    /// The template set `name` to something Brrrty can't hand over.
    pub fn withhold(&mut self, name: &str, why: String) {
        self.values.shift_remove(name);
        self.withheld.retain(|(k, _)| k != name);
        self.withheld.push((name.to_string(), why));
    }

    /// Those Brrrty can hand over.
    pub fn values(&self) -> &indexmap::IndexMap<String, Value> {
        &self.values
    }

    /// Variables it can't (a function in the data, a macro, a `SafeString` inside an object): the
    /// name and why. Reading one refuses the page.
    pub fn withheld(&self) -> &Lacks {
        &self.withheld
    }

    /// A variable that 11ty lists elsewhere: the data's was withheld, so its place isn't known,
    /// and it was set since. Listing the variables refuses the page.
    pub fn unplaced(&self) -> Option<&str> {
        self.unplaced.as_deref()
    }
}

/// Builds a template's [`TemplateVars`] when a call needs them: most functions never read
/// `this.ctx`, so nothing is built (or sent to Node) until one does.
#[derive(Clone)]
pub struct VarsSource(std::rc::Rc<dyn Fn() -> Arc<TemplateVars>>);

impl VarsSource {
    pub fn new(f: impl Fn() -> Arc<TemplateVars> + 'static) -> Self {
        Self(std::rc::Rc::new(f))
    }

    /// The variables as they are now: the same `Arc` as before where the template knows that
    /// none changed, so that who reads them needn't again.
    pub fn build(&self) -> Arc<TemplateVars> {
        (self.0)()
    }
}

impl std::fmt::Debug for VarsSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("VarsSource")
    }
}

/// What an engine-neutral filter can see of the build and of the call.
///
/// Liquid builds one with [`FilterEnv::new`], which leaves everything past
/// the time zone empty, so its filters behave as before. Nunjucks fills in
/// the rest.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct FilterEnv {
    /// The zone a `Date` input is printed in, as JavaScript's `String(date)`
    /// prints it.
    pub timezone: Tz,
    /// The page's data, which a JavaScript filter reads as `this.page`.
    pub page: Option<Value>,
    /// The page's `eleventy` data.
    pub eleventy: Option<Value>,
    /// The template's variables, which a Nunjucks JavaScript filter or shortcode reads as
    /// `this.ctx`.
    pub vars: Option<VarsSource>,
    /// The `this` a Nunjucks JavaScript filter shares.
    pub this: Option<std::sync::Arc<crate::functions::FilterThis>>,
    /// The keyword arguments of the call, in the order written. Nunjucks
    /// also passes them as a last object argument, with `__keywords: true`,
    /// which stays in the arguments a filter gets; this is the same data
    /// taken apart. Liquid passes none here.
    pub kwargs: Vec<(String, Value)>,
    /// The input is a `SafeString` (from `safe`, `escape` or a macro). The
    /// filter gets its text as a string, as `String(input)` would give it.
    pub input_safe: bool,
    /// Which of the arguments are `SafeString`s, by position.
    pub args_safe: Vec<bool>,
    returned_input: Cell<bool>,
    returned_safe: Cell<bool>,
}

impl FilterEnv {
    pub fn new(timezone: Tz) -> Self {
        FilterEnv {
            timezone,
            page: None,
            eleventy: None,
            vars: None,
            this: None,
            kwargs: Vec::new(),
            input_safe: false,
            args_safe: Vec::new(),
            returned_input: Cell::new(false),
            returned_safe: Cell::new(false),
        }
    }

    /// A filter calls this when what it returns is the text of a Nunjucks `SafeString`,
    /// which Nunjucks doesn't escape.
    pub fn returns_safe(&self) {
        self.returned_safe.set(true);
    }

    /// Whether the filter called [`FilterEnv::returns_safe`].
    pub fn did_return_safe(&self) -> bool {
        self.returned_safe.get()
    }

    /// Whether any of the input and the arguments is a `SafeString`.
    pub fn any_safe(&self) -> bool {
        self.input_safe || self.args_safe.iter().any(|s| *s)
    }

    /// A filter calls this when the value it returns is the input object
    /// itself, as JavaScript's `return input` is. Nunjucks then keeps a
    /// `SafeString` input safe. A filter that builds a new string, even an
    /// equal one, must not call it.
    pub fn returns_input(&self) {
        self.returned_input.set(true);
    }

    /// Whether the filter called [`FilterEnv::returns_input`].
    pub fn did_return_input(&self) -> bool {
        self.returned_input.get()
    }
}

/// Eleventy's filters, by name.
pub fn eleventy_filters() -> Vec<(&'static str, FilterImpl)> {
    vec![
        ("slug", slug_filter),
        ("slugify", slugify_filter),
        ("url", url_filter),
        ("log", log_filter),
    ]
}

/// [`eleventy_filters`] for a config whose `pathPrefix` is `path_prefix`
/// (`None` is 11ty's `/`): the one place the prefixed `url` filter is made.
pub fn eleventy_filters_with(path_prefix: Option<&str>) -> Vec<(&'static str, FilterFn)> {
    eleventy_filters()
        .into_iter()
        .map(|(name, f)| {
            let f: FilterFn = match (name, path_prefix) {
                ("url", Some(prefix)) => url_filter_for(prefix),
                _ => Arc::new(f),
            };
            (name, f)
        })
        .collect()
}

fn string(s: String) -> Value {
    Value::String(Arc::from(s))
}

// ---- slug: slugify 1.6.9 with `{ replacement: "-", lower: true }` ----

fn slug_filter(input: &Value, _args: &[Value], env: &FilterEnv) -> Result<Value, String> {
    Ok(string(slug(&input.to_js_string_in(env.timezone))))
}

/// Characters slugify keeps: `[\w\s$*_+~.()'"!\-:@]`.
fn slug_allowed(c: char) -> bool {
    c.is_ascii_alphanumeric()
        || is_js_whitespace(c)
        || matches!(
            c,
            '_' | '$' | '*' | '+' | '~' | '.' | '(' | ')' | '\'' | '"' | '!' | '-' | ':' | '@'
        )
}

fn slug(text: &str) -> String {
    let mut out = String::new();
    // JS splits into UTF-16 units; a character above the BMP is two lone
    // surrogates, neither in the map, and both removed. So it is dropped.
    for c in text.nfc() {
        if c as u32 > 0xFFFF {
            continue;
        }
        let mapped = SLUG_CHARMAP
            .binary_search_by_key(&c, |(k, _)| *k)
            .map(|i| SLUG_CHARMAP[i].1);
        let mut buf = [0u8; 4];
        let piece = mapped.unwrap_or_else(|_| c.encode_utf8(&mut buf));
        let piece = if piece == "-" { " " } else { piece };
        out.extend(piece.chars().filter(|c| slug_allowed(*c)));
    }
    let trimmed = out.trim_matches(is_js_whitespace);
    let mut slug = String::new();
    let mut in_space = false;
    for c in trimmed.chars() {
        if is_js_whitespace(c) {
            if !in_space {
                slug.push('-');
            }
            in_space = true;
        } else {
            slug.push(c);
            in_space = false;
        }
    }
    slug.to_lowercase()
}

// ---- slugify: @sindresorhus/slugify 2.2.1 with `{ decamelize: false }` ----

fn slugify_filter(input: &Value, _args: &[Value], env: &FilterEnv) -> Result<Value, String> {
    Ok(string(slugify(&input.to_js_string_in(env.timezone))))
}

fn is_diacritic(c: char) -> bool {
    let c = c as u32;
    DIACRITICS
        .binary_search_by(|&(lo, hi)| {
            if c < lo {
                std::cmp::Ordering::Greater
            } else if c > hi {
                std::cmp::Ordering::Less
            } else {
                std::cmp::Ordering::Equal
            }
        })
        .is_ok()
}

fn transliterate(text: &str) -> String {
    let mut s: String = text.nfc().collect();
    for (key, value) in TRANSLITERATE {
        if s.contains(key) {
            s = s.replace(key, value);
        }
    }
    s.nfd().filter(|c| !is_diacritic(*c)).nfc().collect()
}

/// `@sindresorhus/slugify` 2.2.1 with `{ decamelize: false }`: 11ty's `slugify` filter.
pub fn slugify(text: &str) -> String {
    let lowered = transliterate(text).to_lowercase();
    let lowered = drop_contraction_apostrophes(&lowered);
    // `[^a-z\d]+` becomes one separator, and a separator at either end goes.
    let mut out = String::new();
    let mut pending = false;
    for c in lowered.chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            if pending && !out.is_empty() {
                out.push('-');
            }
            pending = false;
            out.push(c);
        } else {
            pending = true;
        }
    }
    out
}

/// `s.replace(/([a-zA-Z\d]+)'([ts])(\s|$)/g, "$1$2$3")`.
fn drop_contraction_apostrophes(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < chars.len() {
        if !chars[i].is_ascii_alphanumeric() {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        let start = i;
        while i < chars.len() && chars[i].is_ascii_alphanumeric() {
            i += 1;
        }
        out.extend(&chars[start..i]);
        if chars.get(i) == Some(&'\'')
            && matches!(chars.get(i + 1), Some('t' | 's'))
            && chars.get(i + 2).is_none_or(|c| is_js_whitespace(*c))
        {
            out.push(chars[i + 1]);
            i += 2;
            if let Some(c) = chars.get(i) {
                out.push(*c);
                i += 1;
            }
        }
    }
    out
}

// ---- url ----

fn url_filter(input: &Value, args: &[Value], env: &FilterEnv) -> Result<Value, String> {
    url_filter_with(input, args, env, "/")
}

/// The `url` filter for a config whose `pathPrefix` is `configured`, which
/// replaces the filter [`eleventy_filters`] has (it assumes `/`).
pub fn url_filter_for(configured: &str) -> FilterFn {
    let configured = configured.to_string();
    Arc::new(move |input, args, env| url_filter_with(input, args, env, &configured))
}

/// The `url` filter on a string `url` with `prefix` as the path prefix: what the HTML `<base>`
/// plugin gives a URL under a base that is not a full URL.
pub fn url_with_prefix(url: &str, prefix: &str) -> String {
    if is_valid_url(url) || (url.starts_with("//") && url != "//") {
        return url.to_string();
    }
    add_path_prefix(url, prefix)
}

fn url_filter_with(
    input: &Value,
    args: &[Value],
    env: &FilterEnv,
    configured: &str,
) -> Result<Value, String> {
    // The registered filter takes a truthy string argument as the path
    // prefix, and uses the configured one otherwise. A `SafeString`
    // is an object, not a string.
    let prefix = match args.first() {
        Some(Value::String(s)) if !s.is_empty() && !env.args_safe.first().is_some_and(|x| *x) => {
            s.to_string()
        }
        _ => configured.to_string(),
    };
    if env.input_safe {
        // A `SafeString` is truthy. `new URL(it)` and `startsWith` read its
        // text, so a URL comes back as the same object; anything else
        // reaches `path.posix.join`, which wants a string.
        let text = input.to_js_string_in(env.timezone);
        return if is_valid_url(&text) || text.starts_with("//") {
            env.returns_input();
            Ok(input.clone())
        } else {
            Err(
                "The \"path\" argument must be of type string. Received an instance of String"
                    .to_string(),
            )
        };
    }
    if !input.js_truthy() {
        return Ok(string(add_path_prefix("", &prefix)));
    }
    let Value::String(s) = input else {
        // Only a string has `startsWith`. `new URL(value)` still runs first
        // on the value's string form, so an array holding a URL passes.
        // A `Date` never parses as a URL, so it throws, as in Eleventy.
        return if is_valid_url(&input.to_js_string_in(env.timezone)) {
            env.returns_input();
            Ok(input.clone())
        } else {
            Err("url.startsWith is not a function".to_string())
        };
    };
    if is_valid_url(s) || (s.starts_with("//") && &**s != "//") {
        env.returns_input();
        return Ok(input.clone());
    }
    Ok(string(add_path_prefix(s, &prefix)))
}

fn is_valid_url(s: &str) -> bool {
    url::Url::parse(s).is_ok()
}

fn add_path_prefix(url: &str, prefix: &str) -> String {
    let norm_url = normalize_url_path(&[url]);
    let norm_root = normalize_url_path(&["/", prefix]);
    let norm_full = normalize_url_path(&["/", prefix, url]);
    if norm_url == "/" || norm_url == norm_root {
        let slash = if norm_root.ends_with('/') { "" } else { "/" };
        format!("{norm_root}{slash}")
    } else if norm_url.starts_with('/') {
        norm_full
    } else {
        norm_url
    }
}

/// `TemplatePath.normalizeUrlPath`: `path.posix.join`, then trailing
/// slashes collapse to one.
fn normalize_url_path(parts: &[&str]) -> String {
    let joined = posix_join(parts);
    match joined.trim_end_matches('/').len() {
        n if n == joined.len() => joined,
        n => format!("{}/", &joined[..n]),
    }
}

fn posix_join(parts: &[&str]) -> String {
    let joined = parts
        .iter()
        .filter(|p| !p.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join("/");
    if joined.is_empty() {
        ".".to_string()
    } else {
        posix_normalize(&joined)
    }
}

/// Node's `path.posix.normalize`.
fn posix_normalize(path: &str) -> String {
    let absolute = path.starts_with('/');
    let trailing = path.ends_with('/');
    let mut stack: Vec<&str> = Vec::new();
    for seg in path.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if stack.last().is_some_and(|l| *l != "..") {
                    stack.pop();
                } else if !absolute {
                    stack.push("..");
                }
            }
            s => stack.push(s),
        }
    }
    let mut out = stack.join("/");
    if out.is_empty() {
        return if absolute {
            "/".to_string()
        } else if trailing {
            "./".to_string()
        } else {
            ".".to_string()
        };
    }
    if trailing {
        out.push('/');
    }
    if absolute { format!("/{out}") } else { out }
}

// ---- log ----

/// Eleventy's `log` is `console.log(input, ...messages)`, then returns the
/// input. This prints to stderr, so a build's own output stays clean.
fn log_filter(input: &Value, args: &[Value], env: &FilterEnv) -> Result<Value, String> {
    let mut all = Vec::with_capacity(args.len() + 1);
    all.push(input.clone());
    all.extend_from_slice(args);
    // A closed stderr (`2>&1 | head -1`) must not panic mid-render.
    let _ = writeln!(std::io::stderr(), "{}", console_format(&all));
    env.returns_input();
    Ok(input.clone())
}

/// What `console.log(...values)` prints: strings as they are, other values
/// as `util.inspect` shows them, joined by spaces. Format specifiers such
/// as `%s` are not interpreted, and nested values print in the single-line
/// form Node uses when they fit in 80 columns.
pub fn console_format(values: &[Value]) -> String {
    values
        .iter()
        .map(|v| match v {
            Value::String(s) => s.to_string(),
            v => inspect(v, 0),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn inspect(v: &Value, depth: usize) -> String {
    match v {
        Value::String(s) => quote(s),
        Value::Number(n) if *n == 0.0 && n.is_sign_negative() => "-0".to_string(),
        Value::Number(n) => js_number_to_string(*n),
        Value::Array(a) => {
            if a.is_empty() {
                "[]".to_string()
            } else if depth > 2 {
                "[Array]".to_string()
            } else {
                let items: Vec<String> = a.iter().map(|x| inspect(x, depth + 1)).collect();
                wrap('[', ']', &items, depth)
            }
        }
        Value::Object(o) => {
            if o.is_empty() {
                "{}".to_string()
            } else if depth > 2 {
                "[Object]".to_string()
            } else {
                let items: Vec<String> = Value::js_entries(o)
                    .into_iter()
                    .map(|(k, x)| format!("{}: {}", key(k), inspect(x, depth + 1)))
                    .collect();
                wrap('{', '}', &items, depth)
            }
        }
        v => v.to_js_string(),
    }
}

fn wrap(open: char, close: char, items: &[String], depth: usize) -> String {
    let total: usize = items.iter().map(|s| s.len()).sum::<usize>() + items.len();
    let start = items.len() + depth * 2 + 1 + 10;
    if total + start <= 80 && items.iter().all(|s| !s.contains('\n')) {
        format!("{open} {} {close}", items.join(", "))
    } else {
        let pad = "  ".repeat(depth);
        format!(
            "{open}\n{pad}  {}\n{pad}{close}",
            items.join(&format!(",\n{pad}  "))
        )
    }
}

fn key(k: &str) -> String {
    let mut chars = k.chars();
    let ident = chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_');
    if ident { k.to_string() } else { quote(k) }
}

fn quote(s: &str) -> String {
    let q = if !s.contains('\'') {
        '\''
    } else if !s.contains('"') {
        '"'
    } else if !s.contains('`') {
        '`'
    } else {
        '\''
    };
    let mut out = String::from(q);
    for c in s.chars() {
        match c {
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            '\\' => out.push_str("\\\\"),
            c if c == q => {
                out.push('\\');
                out.push(c);
            }
            c => out.push(c),
        }
    }
    out.push(q);
    out
}
