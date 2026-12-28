//! Page data: 11ty's deep merge, JavaScript key order, reserved names,
//! global data, directory and template data files, and the cascade.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use brrrty_js::Value;

use crate::frontmatter::Data;
use crate::options::CustomExtension;
use crate::problem::{Problem, codes};

mod cascade;
mod computed;
mod dir;
mod global;
mod js;
mod jskeys;
mod plain;
mod rhai;
pub(crate) use cascade::{clean_tags, frozen_keys, page_data};
pub(crate) use computed::{
    Added, AfterCollections, Applied, PageWrite, Plan as ComputedPlan, run_deferred, scope_with,
    set_path, without_hidden,
};
pub(crate) use dir::{DirDataIndex, Local, frozen_problem, js_help};
pub(crate) use global::{GlobalData, load_global};
pub use js::JsFileState;
pub(crate) use js::{
    JsCalls, JsFilters, JsPage, JsSession, JsTemplateLoad, calls as js_calls, first_unusable,
    keep_in_node, value_problem,
};
pub(crate) use rhai::{is_js, port_of};

pub(crate) const OVERRIDE_PREFIX: &str = "override:";

/// Data keys that change how a page is built, not only what it prints.
/// A JavaScript data file setting one of these affects every page it
/// applies to, read or not.
pub(crate) const BUILD_KEYS: &[&str] = &[
    "layout",
    "permalink",
    "date",
    "tags",
    "templateEngineOverride",
    "eleventyComputed",
    "eleventyDataSchema",
    "pagination",
    "eleventyExcludeFromCollections",
    "dynamicPermalink",
    "eleventyAllowMissingExtension",
    "permalinkBypassOutputDir",
    "page",
    "eleventy",
    "pkg",
];

/// 11ty's `Merge` (from `@11ty/eleventy-utils`), which builds the data
/// cascade with `dataDeepMerge` on, the default:
///
/// - arrays are joined, target first;
/// - plain objects merge key by key;
/// - a plain object target stays when the source is not an object;
/// - anything else is replaced by the source;
/// - a key written `override:name` replaces `name` instead of merging.
pub(crate) fn merge(target: &mut Data, source: &Data) {
    for (key, value) in source {
        let clean = key.strip_prefix(OVERRIDE_PREFIX).unwrap_or(key);
        // 11ty merges with the key as written, so an `override:` key merges
        // with nothing and replaces.
        let current = target.get(key.as_str()).cloned();
        let merged = merged_item(current, value);
        target.insert(clean.to_string(), merged);
    }
}

pub(crate) fn merged_item(target: Option<Value>, source: &Value) -> Value {
    match (target, source) {
        (Some(Value::Array(t)), Value::Array(s)) => {
            Value::Array(Arc::new(t.iter().chain(s.iter()).cloned().collect()))
        }
        (Some(Value::Object(t)), Value::Object(s)) => {
            let mut t = Arc::unwrap_or_clone(t);
            merge(&mut t, s);
            Value::Object(Arc::new(t))
        }
        (Some(t @ Value::Object(_)), _) => t,
        // A missing or falsy target takes a copy of a source object, with
        // its `override:` keys cleaned.
        (t, Value::Object(s)) if t.as_ref().is_none_or(|t| !t.js_truthy()) => {
            // Values never change in place, so a source with nothing to
            // clean is shared rather than copied: pages keep one object.
            if !has_override_keys(s) {
                return source.clone();
            }
            let mut copy = Data::new();
            merge(&mut copy, s);
            Value::Object(Arc::new(copy))
        }
        (_, s) => s.clone(),
    }
}

/// A copy of `data` in which every list and object is a new one. 11ty
/// reads a JSON data file again for each template that uses it, so two
/// templates never hold the same list from one; a JavaScript function
/// can tell (`a.data.list === b.data.list`).
pub(crate) fn fresh_copy(data: &Data) -> Data {
    data.iter()
        .map(|(k, v)| (k.clone(), fresh_value(v)))
        .collect()
}

fn fresh_value(v: &Value) -> Value {
    match v {
        Value::Array(a) => Value::Array(Arc::new(a.iter().map(fresh_value).collect())),
        Value::Object(o) => Value::Object(Arc::new(fresh_copy(o))),
        other => other.clone(),
    }
}

/// Whether an object, or one inside it (not through a list), has an
/// `override:` key that a merge would clean.
fn has_override_keys(o: &Data) -> bool {
    o.iter().any(|(k, v)| {
        k.starts_with(OVERRIDE_PREFIX)
            || matches!(v, Value::Object(inner) if has_override_keys(inner))
    })
}

/// The config's `addGlobalData` values as 11ty sets them: each name in
/// JavaScript key order, with lodash's `set`, so `a.b` sets `b` inside `a`.
pub(crate) fn config_global(added: &Data) -> Result<Data, Problem> {
    let mut out = Data::new();
    for (name, value) in Value::js_entries(added) {
        let refuse = |why: String| {
            Problem::error(
                codes::CONFIG_UNSUPPORTED,
                format!("global data `{name}` can't be set: {why}"),
            )
            .with_help("name the value with plain keys separated by dots, like `site.title`")
        };
        if name.contains(['[', ']', '"', '\'']) {
            return Err(refuse(
                "Brrrty doesn't read brackets or quotes in a key path".into(),
            ));
        }
        let path: Vec<String> = name.split('.').map(str::to_string).collect();
        set_path(&mut out, &path, value.clone()).map_err(refuse)?;
    }
    Ok(out)
}

/// `v` with every object's keys in JavaScript order: integer-like keys first
/// in ascending order, then the other keys in insertion order, as JavaScript
/// objects do; 11ty's data is a JavaScript object.
#[cfg(test)]
pub(crate) fn js_value(v: &Value) -> Value {
    reordered(v).unwrap_or_else(|| v.clone())
}

pub(crate) fn js_object(o: &Data) -> Data {
    reordered_object(o).unwrap_or_else(|| o.clone())
}

/// Lists and objects found in JavaScript key order all the way down, by
/// address. Every template's data holds the global data, and looking
/// through all of it again for each template costs what the data weighs,
/// per template; a value found in order once is in order for as long as it
/// lives, since values don't change. The weak reference keeps the address
/// from being used again while it is listed.
enum Ordered {
    Object(std::sync::Weak<Data>),
    Array(std::sync::Weak<Vec<Value>>),
}

static ORDERED: std::sync::LazyLock<std::sync::RwLock<std::collections::HashMap<usize, Ordered>>> =
    std::sync::LazyLock::new(Default::default);

/// How many values a look through one must cover for it to be remembered.
const WORTH_REMEMBERING: usize = 64;

fn known_ordered(v: &Value) -> bool {
    let Ok(known) = ORDERED.read() else {
        return false;
    };
    match v {
        Value::Object(o) => matches!(
            known.get(&(Arc::as_ptr(o) as usize)),
            Some(Ordered::Object(w)) if w.strong_count() > 0
        ),
        Value::Array(a) => matches!(
            known.get(&(Arc::as_ptr(a) as usize)),
            Some(Ordered::Array(w)) if w.strong_count() > 0
        ),
        _ => false,
    }
}

fn remember_ordered(v: &Value) {
    let Ok(mut known) = ORDERED.write() else {
        return;
    };
    // Values that are gone leave only their entry: drop those now and then.
    if known.len() >= 4096 && known.len().is_power_of_two() {
        known.retain(|_, w| match w {
            Ordered::Object(w) => w.strong_count() > 0,
            Ordered::Array(w) => w.strong_count() > 0,
        });
    }
    match v {
        Value::Object(o) => {
            known.insert(Arc::as_ptr(o) as usize, Ordered::Object(Arc::downgrade(o)));
        }
        Value::Array(a) => {
            known.insert(Arc::as_ptr(a) as usize, Ordered::Array(Arc::downgrade(a)));
        }
        _ => {}
    }
}

/// `v` in JavaScript key order, or `None` when it already is, so data that
/// pages share (a global data list) stays one shared value.
#[cfg(test)]
fn reordered(v: &Value) -> Option<Value> {
    reordered_counting(v, &mut 0)
}

/// [`reordered`], adding the values it looks at to `seen`.
fn reordered_counting(v: &Value, seen: &mut usize) -> Option<Value> {
    if !matches!(v, Value::Object(_) | Value::Array(_)) {
        return None;
    }
    if known_ordered(v) {
        return None;
    }
    let mut inside = 1;
    let out = match v {
        Value::Object(o) => {
            reordered_object_counting(o, &mut inside).map(|d| Value::Object(Arc::new(d)))
        }
        Value::Array(a) => {
            let mut out: Option<Vec<Value>> = None;
            for (i, x) in a.iter().enumerate() {
                match (reordered_counting(x, &mut inside), &mut out) {
                    (Some(y), None) => {
                        let mut list = a[..i].to_vec();
                        list.push(y);
                        out = Some(list);
                    }
                    (Some(y), Some(list)) => list.push(y),
                    (None, Some(list)) => list.push(x.clone()),
                    (None, None) => {}
                }
            }
            inside += a.len();
            out.map(|list| Value::Array(Arc::new(list)))
        }
        _ => None,
    };
    if out.is_none() && inside >= WORTH_REMEMBERING {
        remember_ordered(v);
    }
    *seen += inside;
    out
}

fn reordered_object(o: &Data) -> Option<Data> {
    reordered_object_counting(o, &mut 0)
}

fn reordered_object_counting(o: &Data, seen: &mut usize) -> Option<Data> {
    let has_index = o.keys().any(|k| brrrty_js::array_index(k).is_some());
    let inner: Vec<Option<Value>> = o.values().map(|v| reordered_counting(v, seen)).collect();
    *seen += o.len();
    // In order already (index-like keys first, ascending, as JavaScript
    // lists them), and nothing inside changed: the same object.
    let ordered = !has_index || {
        let mut last: Option<u32> = None;
        let mut after_index = false;
        o.keys().all(|k| match brrrty_js::array_index(k) {
            Some(i) => {
                let rising = !after_index && last.is_none_or(|l| l < i);
                last = Some(i);
                rising
            }
            None => {
                after_index = true;
                true
            }
        })
    };
    if ordered && inner.iter().all(Option::is_none) {
        return None;
    }
    let fresh: Data = o
        .iter()
        .zip(inner)
        .map(|((k, v), r)| (k.clone(), r.unwrap_or_else(|| v.clone())))
        .collect();
    Some(
        Value::js_entries(&fresh)
            .into_iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
    )
}

/// `v` the way `JSON.stringify` writes it, for messages: dates are ISO strings and
/// non-finite numbers are `null`. A refused part records its trap.
pub(crate) fn json_text(v: &Value) -> String {
    fn to_json(v: &Value) -> serde_json::Value {
        use serde_json::Value as J;
        match v {
            Value::Undefined | Value::Null | Value::Function(_) => J::Null,
            Value::Bool(b) => J::Bool(*b),
            Value::Number(n) => serde_json::Number::from_f64(*n).map_or(J::Null, J::Number),
            Value::String(s) | Value::Url(s) => J::String(s.to_string()),
            Value::Printable(p) => J::String(p.text.to_string()),
            // A message that prints a part that can't cross must not call it
            // `null`: record the refusal so the page fails with that instead.
            Value::Refused(what) => {
                brrrty_js::functions::used_refused(what, "prints");
                J::Null
            }
            Value::Array(a) => J::Array(a.iter().map(to_json).collect()),
            Value::Object(o) => J::Object(o.iter().map(|(k, v)| (k.clone(), to_json(v))).collect()),
            Value::Map(_) => J::Object(serde_json::Map::new()),
            // `toJSON` of an Invalid Date is `null`.
            Value::Date(d) => d.time().map_or(J::Null, |d| {
                J::String(
                    d.with_timezone(&chrono::Utc)
                        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
                )
            }),
        }
    }
    serde_json::to_string(&to_json(v)).unwrap_or_default()
}

/// Top-level names 11ty sets itself and refuses from data.
pub(crate) const RESERVED: &[&str] = &["content", "collections"];
/// `page` properties 11ty sets itself and refuses from data.
const RESERVED_PAGE: &[&str] = &[
    "date",
    "inputPath",
    "fileSlug",
    "filePathStem",
    "outputFileExtension",
    "templateSyntax",
    "url",
    "outputPath",
];

/// The reserved names `data` sets, as 11ty's `ReservedData` finds them.
pub(crate) fn reserved_keys(data: &Data) -> Vec<String> {
    let mut keys: Vec<String> = RESERVED
        .iter()
        .filter(|k| data.contains_key(**k))
        .map(|k| k.to_string())
        .collect();
    match data.get("page") {
        None => {}
        Some(Value::Object(page)) => keys.extend(
            RESERVED_PAGE
                .iter()
                .filter(|k| page.contains_key(**k))
                .map(|k| format!("page.{k}")),
        ),
        // `typeof null` is "object" in JavaScript, so 11ty lets null through.
        Some(Value::Null) => {}
        Some(_) => keys.push("page".to_string()),
    }
    keys
}

pub(crate) fn reserved_problem(keys: &[String]) -> Problem {
    let list = keys
        .iter()
        .map(|k| format!("`{k}`"))
        .collect::<Vec<_>>()
        .join(", ");
    let (noun, verb) = if keys.len() == 1 {
        ("name", "is")
    } else {
        ("names", "are")
    };
    Problem::error(
        codes::DATA_RESERVED,
        format!("{list} {verb} set by 11ty and can't be set in data"),
    )
    .with_help(format!(
        "rename or remove the {noun}; 11ty stops the whole build here"
    ))
}

/// The 1-based line of the top-level `key:` in front matter `text`, the
/// whole file, if there is one.
pub(crate) fn key_line(text: &str, key: &str) -> Option<usize> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut lines = text.lines();
    lines.next()?; // the opening `---`
    for (i, line) in lines.enumerate() {
        let line = line.trim_end_matches('\r');
        if line.starts_with("---") && line[3..].trim().is_empty() {
            return None;
        }
        let Some(rest) = line.strip_prefix(key) else {
            continue;
        };
        let rest = rest.trim_start_matches([' ', '\t']);
        if rest.starts_with(':') {
            return Some(i + 2);
        }
    }
    None
}

/// Template and directory data files that apply to the template at `rel`
/// (relative to the input folder), as 11ty's `getLocalDataPaths` lists
/// them: `<name>.11tydata.{rhai,js,cjs,mjs,json}` and `<name>.json` for the
/// template itself, each folder above it inside the input folder, and the
/// input folder itself unless it is the project root.
pub(crate) fn local_data_files(input: &Path, input_rel: &Path, rel: &Path) -> Vec<PathBuf> {
    local_data_files_custom(input, input_rel, rel, ConfigFormats::default())
}

/// The file formats the config added.
#[derive(Clone, Copy, Default)]
pub(crate) struct ConfigFormats<'a> {
    /// `addDataExtension`, in registration order.
    pub data: &'a [String],
    /// `addExtension`, in registration order.
    pub templates: &'a [CustomExtension],
}

/// [`local_data_files`], plus the data files of the formats `addDataExtension` added
/// (`<name>.11tydata.<ext>` and `<name>.<ext>`), found in the same places. 11ty's `_addBaseToPaths` lists the added formats latest first, the
/// `.11tydata.` ones after `.11tydata.json` and the bare ones after `.json`.
pub(crate) fn local_data_files_custom(
    input: &Path,
    input_rel: &Path,
    rel: &Path,
    formats: ConfigFormats<'_>,
) -> Vec<PathBuf> {
    let custom = formats.data;
    // The suffixes of one base, highest priority first, built in one place.
    let suffixes: Vec<String> = [
        ".11tydata.rhai",
        ".11tydata.js",
        ".11tydata.cjs",
        ".11tydata.mjs",
        ".11tydata.json",
    ]
    .iter()
    .map(|s| s.to_string())
    .chain(custom.iter().rev().map(|e| format!(".11tydata.{e}")))
    .chain(std::iter::once(".json".to_string()))
    .chain(custom.iter().rev().map(|e| format!(".{e}")))
    .collect();
    let mut bases: Vec<PathBuf> = Vec::new();
    let dir = rel.parent().unwrap_or(Path::new(""));
    // `removeTemplateExtension`: `c.11ty.js` is `c`, not `c.11ty`, and `c.mod.css` is `c`
    // when the config added `mod.css`.
    let name = rel.file_name().map(|n| n.to_string_lossy().into_owned());
    let whole = |name| {
        let added = formats.templates.iter().find(|c| c.matches(name));
        crate::page::without_js_extension(name)
            .or_else(|| crate::page::without_extension(name, &added?.name))
    };
    let stem = match name.as_deref().and_then(whole) {
        Some(base) => Some(std::ffi::OsString::from(base)),
        None => rel.file_stem().map(|s| s.to_os_string()),
    };
    if let Some(stem) = stem {
        bases.push(dir.join(stem));
    }
    let mut d = Some(dir);
    while let Some(here) = d {
        if let Some(last) = here.file_name() {
            bases.push(here.join(last));
        }
        d = here.parent().filter(|p| !p.as_os_str().is_empty());
    }
    let mut found = Vec::new();
    let in_root = input_rel.file_name().map(|last| (input_rel, last));
    let mut check = |base_full: PathBuf, shown: PathBuf| {
        for suffix in &suffixes {
            let mut full = base_full.clone().into_os_string();
            full.push(suffix);
            if Path::new(&full).is_file() {
                let mut s = shown.clone().into_os_string();
                s.push(suffix);
                found.push(PathBuf::from(s));
            }
        }
    };
    for base in bases {
        check(input.join(&base), input_rel.join(&base));
    }
    if let Some((shown_root, last)) = in_root {
        check(input.join(last), shown_root.join(last));
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn map(v: serde_json::Value) -> Data {
        match Value::from_json(&v) {
            Value::Object(m) => Arc::unwrap_or_clone(m),
            _ => unreachable!(),
        }
    }

    fn val(v: serde_json::Value) -> Value {
        Value::from_json(&v)
    }

    /// Probed: layout `{list: [l1, l2], obj: {a: 1, b: 2}, author: {name: lay}}`
    /// under page `{list: [p1], obj: {b: 3, c: 4}, author: Bob}`.
    #[test]
    fn merges_like_11ty() {
        let mut t = Data::new();
        merge(
            &mut t,
            &map(
                json!({"list": ["l1", "l2"], "obj": {"a": 1, "b": 2}, "author": {"name": "lay"}, "arr": [1], "str": "s"}),
            ),
        );
        merge(
            &mut t,
            &map(
                json!({"list": ["p1"], "obj": {"b": 3, "c": 4}, "author": "Bob", "arr": {"k": "v"}, "str": {"k": "v"}}),
            ),
        );
        assert_eq!(
            Value::Object(Arc::new(t)),
            val(
                json!({"list": ["l1", "l2", "p1"], "obj": {"a": 1, "b": 3, "c": 4}, "author": {"name": "lay"}, "arr": {"k": "v"}, "str": {"k": "v"}})
            )
        );
    }

    #[test]
    fn override_prefix_replaces() {
        let mut t = map(json!({"tags": ["a"], "o": {"x": 1}}));
        merge(
            &mut t,
            &map(json!({"override:tags": ["b"], "override:o": {"y": 2}, "n": {"override:z": [1]}})),
        );
        assert_eq!(
            Value::Object(Arc::new(t)),
            val(json!({"tags": ["b"], "o": {"y": 2}, "n": {"z": [1]}}))
        );
    }

    #[test]
    fn javascript_key_order() {
        let v = js_value(&val(
            json!({"b": "B", "2": "two", "a": "A", "1": "one", "01": "x"}),
        ));
        let Value::Object(o) = v else { unreachable!() };
        assert_eq!(o.keys().collect::<Vec<_>>(), ["1", "2", "b", "a", "01"]);
    }

    #[test]
    fn reserved() {
        assert_eq!(
            reserved_keys(&map(json!({"content": 1, "page": {"url": "/", "mine": 1}}))),
            ["content", "page.url"]
        );
        assert_eq!(reserved_keys(&map(json!({"page": "x"}))), ["page"]);
        assert!(reserved_keys(&map(json!({"page": {"mine": 1}}))).is_empty());
    }

    #[test]
    fn key_lines() {
        let text = "---\ntitle: x\nlayout : base\n---\nlayout: body\n";
        assert_eq!(key_line(text, "layout"), Some(3));
        assert_eq!(key_line(text, "title"), Some(2));
        assert_eq!(key_line(text, "nope"), None);
        assert_eq!(key_line("---\nlayouts: x\n---\n", "layout"), None);
    }

    #[test]
    fn a_javascript_templates_own_data_file_drops_the_whole_extension() {
        let t = tempfile::tempdir().unwrap();
        let input = t.path().join("src");
        std::fs::create_dir_all(input.join("posts")).unwrap();
        for f in ["c.11tydata.json", "c.11ty.11tydata.json"] {
            std::fs::write(input.join("posts").join(f), "{}").unwrap();
        }
        let found = local_data_files(&input, Path::new("src"), Path::new("posts/c.11ty.js"));
        assert_eq!(found, vec![PathBuf::from("src/posts/c.11tydata.json")]);
        let found = local_data_files(&input, Path::new("src"), Path::new("posts/c.11ty.mjs"));
        assert_eq!(found, vec![PathBuf::from("src/posts/c.11tydata.json")]);
    }

    /// 11ty's `_addBaseToPaths`: `.11tydata.<added>` sits after `.11tydata.json` and
    /// before `.json`; added formats are listed latest registered first.
    #[test]
    fn added_formats_follow_11ty_order() {
        let t = tempfile::tempdir().unwrap();
        let input = t.path().join("src");
        std::fs::create_dir_all(&input).unwrap();
        for f in [
            "a.json",
            "a.11tydata.yaml",
            "a.yaml",
            "a.11tydata.toml",
            "a.toml",
            "a.11tydata.json",
        ] {
            std::fs::write(input.join(f), "").unwrap();
        }
        let custom = vec!["yaml".to_string(), "toml".to_string()];
        let formats = ConfigFormats {
            data: &custom,
            templates: &[],
        };
        let found = local_data_files_custom(&input, Path::new("src"), Path::new("a.md"), formats);
        let names: Vec<String> = found
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            names,
            [
                "a.11tydata.json",
                "a.11tydata.toml",
                "a.11tydata.yaml",
                "a.json",
                "a.toml",
                "a.yaml"
            ]
        );
    }

    #[test]
    fn local_data_files_follow_11ty() {
        let t = tempfile::tempdir().unwrap();
        let input = t.path().join("src");
        for f in [
            "src.json",
            "sub/sub.json",
            "sub/p.json",
            "sub/p.11tydata.js",
            "sub/deeper/deeper.11tydata.json",
            "sub/other.json",
        ] {
            let p = input.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, "{}").unwrap();
        }
        let found = local_data_files(&input, Path::new("src"), Path::new("sub/p.md"));
        assert_eq!(
            found,
            [
                PathBuf::from("src/sub/p.11tydata.js"),
                PathBuf::from("src/sub/p.json"),
                PathBuf::from("src/sub/sub.json"),
                PathBuf::from("src/src.json"),
            ]
        );
        assert_eq!(
            local_data_files(&input, Path::new("src"), Path::new("sub/deeper/q.md")),
            [
                PathBuf::from("src/sub/deeper/deeper.11tydata.json"),
                PathBuf::from("src/sub/sub.json"),
                PathBuf::from("src/src.json"),
            ]
        );
        // The input folder's own data file needs a named input folder.
        assert!(local_data_files(t.path(), Path::new(""), Path::new("x.md")).is_empty());
    }
}
