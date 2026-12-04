//! `cargo xtask upstream-import`: turn the recorded LiquidJS and Nunjucks
//! test cases (`liquid.json`, `nunjucks.json`) into conformance case files.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

/// What an import did, for the summary line.
#[derive(Debug, Default, PartialEq)]
pub struct Imported {
    pub toml: String,
    pub cases: usize,
    /// Skipped cases, counted by the option they use that the runner doesn't support.
    pub skipped: std::collections::BTreeMap<String, usize>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Engine {
    Liquid,
    Nunjucks,
}

/// One recorded case. Every field is typed and unknown fields are refused:
/// the artifact is data, never executed.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Recorded {
    #[allow(dead_code)]
    kind: Kind,
    source: String,
    /// LiquidJS records `undefined` as null, which renders like `{}`.
    context: Option<serde_json::Map<String, serde_json::Value>>,
    options: serde_json::Map<String, serde_json::Value>,
    templates: BTreeMap<String, String>,
    #[serde(default)]
    root: Option<OneOrMany>,
    output: Option<String>,
    error: Option<RecordedError>,
    from: From,
}

#[derive(Deserialize)]
enum Kind {
    #[serde(rename = "parseAndRender")]
    ParseAndRender,
    #[serde(rename = "parseAndRenderSync")]
    ParseAndRenderSync,
    #[serde(rename = "renderFile")]
    RenderFile,
    #[serde(rename = "renderFileSync")]
    RenderFileSync,
    #[serde(rename = "render")]
    Render,
    #[serde(rename = "renderSync")]
    RenderSync,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum OneOrMany {
    One(String),
    Many(Vec<String>),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RecordedError {
    #[allow(dead_code)]
    name: String,
    message: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct From {
    file: String,
    test: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Artifact {
    #[allow(dead_code)]
    engine: String,
    #[allow(dead_code)]
    version: String,
    cases: Vec<Recorded>,
}

#[derive(Serialize)]
struct OutFile {
    case: Vec<OutCase>,
}

#[derive(Serialize)]
struct OutCase {
    name: String,
    group: String,
    template: String,
    data: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    strict_filters: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    autoescape: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    output: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    includes: BTreeMap<String, String>,
}

/// The settings the runners support, from a case's recorded options. An
/// `Err` names the option that makes the case unrunnable.
fn settings(
    engine: Engine,
    options: &serde_json::Map<String, serde_json::Value>,
) -> Result<(Option<bool>, Option<bool>), Vec<String>> {
    let (mut strict, mut autoescape, mut unsupported) = (None, None, Vec::new());
    for (name, value) in options {
        match (engine, name.as_str(), value) {
            (Engine::Liquid, "strictFilters", serde_json::Value::Bool(b)) => strict = Some(*b),
            (Engine::Nunjucks, "autoescape", serde_json::Value::Bool(b)) => autoescape = Some(*b),
            // Only changes the detail in error output.
            (Engine::Nunjucks, "dev", serde_json::Value::Bool(_)) => {}
            // Off is the default, and what the runner does.
            (
                Engine::Nunjucks,
                "throwOnUndefined" | "trimBlocks" | "lstripBlocks",
                serde_json::Value::Bool(false),
            ) => {}
            _ => unsupported.push(name.clone()),
        }
    }
    if unsupported.is_empty() {
        Ok((strict, autoescape))
    } else {
        Err(unsupported)
    }
}

fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('_') {
            out.push('_');
        }
    }
    out.trim_matches('_').to_string()
}

/// An include's name as a template would write it: relative to the root.
fn include_name(key: &str, roots: &[String]) -> String {
    const RUNNER: &[&str] = &[
        "/home/runner/work/corpus/corpus/upstream/tests/templates/",
        "/home/runner/work/corpus/corpus/upstream/",
    ];
    let mut name = key;
    for root in roots
        .iter()
        .map(String::as_str)
        .chain(RUNNER.iter().copied())
    {
        let root = root.trim_end_matches('/');
        if root.is_empty() || root == "." {
            continue;
        }
        if let Some(rest) = name.strip_prefix(root).and_then(|r| r.strip_prefix('/')) {
            name = rest;
            break;
        }
    }
    name.trim_start_matches('/').to_string()
}

/// JavaScript strings can hold a lone surrogate, which JSON can write and a
/// Rust string cannot. Each one becomes [`LONE_SURROGATE`], and the case that
/// holds it is skipped.
const LONE_SURROGATE: char = '\u{FFFF}';

fn replace_lone_surrogates(json: &str) -> String {
    let b = json.as_bytes();
    let hex = |at: usize| -> Option<u32> { u32::from_str_radix(json.get(at..at + 4)?, 16).ok() };
    let mut out = String::with_capacity(json.len());
    let (mut i, mut last) = (0, 0);
    while i < b.len() {
        if b[i] != b'\\' {
            i += 1;
            continue;
        }
        if b.get(i + 1) == Some(&b'u')
            && let Some(u) = hex(i + 2)
            && (0xD800..0xE000).contains(&u)
        {
            let paired = u < 0xDC00
                && b.get(i + 6) == Some(&b'\\')
                && b.get(i + 7) == Some(&b'u')
                && hex(i + 8).is_some_and(|l| (0xDC00..0xE000).contains(&l));
            if paired {
                i += 12;
                continue;
            }
            out.push_str(&json[last..i]);
            out.push(LONE_SURROGATE);
            i += 6;
            last = i;
            continue;
        }
        i += 2;
    }
    out.push_str(&json[last..]);
    out
}

/// The filters whose result changes from run to run, so no recorded output
/// can be matched: random picks and the current time.
fn nondeterministic<'a>(
    engine: Engine,
    source: &'a str,
    templates: impl Iterator<Item = &'a String>,
) -> Option<&'static str> {
    let words: &[&str] = match engine {
        Engine::Liquid => &[
            "sample",
            "shuffle",
            "'now'",
            "\"now\"",
            "'today'",
            "\"today\"",
        ],
        Engine::Nunjucks => &["random", "'now'", "\"now\""],
    };
    let sources: Vec<&str> = std::iter::once(source)
        .chain(templates.map(String::as_str))
        .collect();
    words
        .iter()
        .find(|w| sources.iter().any(|s| s.contains(**w)))
        .map(|w| w.trim_matches(|c| c == '\'' || c == '"'))
        .map(|w| match w {
            "sample" => "sample",
            "shuffle" => "shuffle",
            "random" => "random",
            _ => "current time",
        })
}

pub fn convert(engine: Engine, json: &str) -> Result<Imported, String> {
    let json = replace_lone_surrogates(json);
    let artifact: Artifact =
        serde_json::from_str(&json).map_err(|e| format!("bad artifact: {e}"))?;
    let mut out = Imported::default();
    let mut cases = Vec::new();
    let mut names: BTreeMap<String, usize> = BTreeMap::new();
    for (i, c) in artifact.cases.into_iter().enumerate() {
        let context = serde_json::to_string(&c.context.clone().unwrap_or_default())
            .map_err(|e| e.to_string())?;
        let has_surrogate = [&c.source, &context]
            .into_iter()
            .chain(c.templates.values())
            .chain(c.output.iter())
            .any(|s| s.contains(LONE_SURROGATE));
        if has_surrogate {
            *out.skipped.entry("lone-surrogate".into()).or_default() += 1;
            continue;
        }
        if let Some(what) = nondeterministic(engine, &c.source, c.templates.values()) {
            *out.skipped
                .entry(format!("nondeterministic ({what})"))
                .or_default() += 1;
            continue;
        }
        let (strict_filters, autoescape) = match settings(engine, &c.options) {
            Ok(s) => s,
            Err(options) => {
                for o in options {
                    *out.skipped.entry(o).or_default() += 1;
                }
                continue;
            }
        };
        let (output, error) = match (c.output, c.error) {
            (Some(o), None) => (Some(o), None),
            (None, Some(e)) => (None, Some(e.message)),
            _ => {
                return Err(format!(
                    "case {i} ({}): needs exactly one of output and error",
                    c.from.test
                ));
            }
        };
        let file = Path::new(&c.from.file)
            .file_stem()
            .map_or(String::new(), |s| s.to_string_lossy().into_owned());
        let base = format!("{}_{}", slug(&file), slug(&c.from.test));
        let n = names.entry(base.clone()).or_default();
        *n += 1;
        let name = if *n == 1 { base } else { format!("{base}_{n}") };
        let roots = match c.root {
            None => Vec::new(),
            Some(OneOrMany::One(r)) => vec![r],
            Some(OneOrMany::Many(r)) => r,
        };
        let data =
            serde_json::to_string(&c.context.unwrap_or_default()).map_err(|e| e.to_string())?;
        cases.push(OutCase {
            name,
            group: c.from.file,
            template: c.source,
            data,
            strict_filters,
            autoescape,
            output,
            error,
            includes: c
                .templates
                .into_iter()
                .map(|(k, v)| (include_name(&k, &roots), v))
                .collect(),
        });
    }
    out.cases = cases.len();
    out.toml = toml::to_string(&OutFile { case: cases }).map_err(|e| e.to_string())?;
    Ok(out)
}

/// `cargo xtask upstream-import <artifact dir>`: writes
/// `tests/conformance/{liquid,nunjucks}/upstream.toml`.
pub fn run(artifact: &Path, root: &Path) -> Result<bool, String> {
    for (engine, dir) in [(Engine::Liquid, "liquid"), (Engine::Nunjucks, "nunjucks")] {
        let src = artifact.join(format!("{dir}.json"));
        if !src.is_file() && artifact.join("eleventy.json").is_file() {
            continue;
        }
        let json = std::fs::read_to_string(&src).map_err(|e| format!("{}: {e}", src.display()))?;
        let got = convert(engine, &json).map_err(|e| format!("{dir}: {e}"))?;
        let dest = root
            .join("tests/conformance")
            .join(dir)
            .join("upstream.toml");
        std::fs::write(&dest, &got.toml).map_err(|e| format!("{}: {e}", dest.display()))?;
        println!("{dir}: {} cases imported to {}", got.cases, dest.display());
        for (option, n) in &got.skipped {
            println!("  skipped {n}: {option}");
        }
    }
    if let Some(got) = crate::upstream_builds::run(artifact, root)? {
        println!(
            "eleventy {}: {} builds recorded, {} imported as tests/fixtures/upstream-*",
            got.version,
            got.recorded,
            got.imported.len()
        );
        for (reason, n) in &got.skipped {
            println!("  skipped {n}: {reason}");
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIQUID: &str = r#"{"engine":"liquidjs","version":"v1","cases":[
      {"kind":"parseAndRender","source":"{{ a }}","context":{"a":1},"options":{},"templates":{},"root":["."],
       "output":"1","from":{"file":"test/integration/filters/array.spec.ts","test":"filters/array first"}},
      {"kind":"parseAndRender","source":"{% include 'p' %}","context":{},"options":{},"templates":{"/root/p":"hi"},"root":["/root/"],
       "output":"hi","from":{"file":"test/integration/filters/array.spec.ts","test":"filters/array first"}},
      {"kind":"parseAndRender","source":"{% x %}","context":{},"options":{"strictFilters":true},"templates":{},"root":["."],
       "error":{"name":"ParseError","message":"bad, line:1"},"output":null,"from":{"file":"a.ts","test":"t"}},
      {"kind":"parseAndRender","source":"x","context":{},"options":{"extname":".html","locale":"de"},"templates":{},"root":["."],
       "output":"x","from":{"file":"a.ts","test":"u"}}]}"#;

    #[test]
    fn imports_cases_and_counts_skips_by_option() {
        let got = convert(Engine::Liquid, LIQUID).unwrap();
        assert_eq!(got.cases, 3);
        assert_eq!(
            got.skipped
                .iter()
                .map(|(k, v)| (k.as_str(), *v))
                .collect::<Vec<_>>(),
            [("extname", 1), ("locale", 1)]
        );
        let parsed: toml::Table = toml::from_str(&got.toml).unwrap();
        let cases = parsed["case"].as_array().unwrap();
        assert_eq!(
            cases[0]["name"].as_str(),
            Some("array_spec_filters_array_first")
        );
        assert_eq!(
            cases[0]["group"].as_str(),
            Some("test/integration/filters/array.spec.ts")
        );
        assert_eq!(cases[0]["data"].as_str(), Some("{\"a\":1}"));
        assert_eq!(cases[0]["output"].as_str(), Some("1"));
        // Same test title twice: the second name is numbered. Includes are
        // named relative to the root.
        assert_eq!(
            cases[1]["name"].as_str(),
            Some("array_spec_filters_array_first_2")
        );
        assert_eq!(cases[1]["includes"]["p"].as_str(), Some("hi"));
        assert_eq!(cases[2]["error"].as_str(), Some("bad, line:1"));
        assert_eq!(cases[2]["strict_filters"].as_bool(), Some(true));
    }

    #[test]
    fn refuses_a_field_of_the_wrong_type() {
        let bad = LIQUID.replace("\"source\":\"{{ a }}\"", "\"source\":5");
        assert!(convert(Engine::Liquid, &bad).is_err());
        let extra = LIQUID.replace(
            "\"kind\":\"parseAndRender\"",
            "\"kind\":\"parseAndRender\",\"run\":\"x\"",
        );
        assert!(convert(Engine::Liquid, &extra).is_err());
        let neither = r#"{"engine":"e","version":"v","cases":[{"kind":"render","source":"x","context":{},"options":{},"templates":{},"output":null,"from":{"file":"a","test":"b"}}]}"#;
        assert!(
            convert(Engine::Nunjucks, neither)
                .unwrap_err()
                .contains("output")
        );
    }

    #[test]
    fn nunjucks_options() {
        let json = r#"{"engine":"n","version":"v","cases":[
          {"kind":"render","source":"x","context":{},"options":{"dev":true,"autoescape":false,"throwOnUndefined":false,"trimBlocks":false,"lstripBlocks":false},"templates":{},"output":"x","from":{"file":"a.js","test":"t"}},
          {"kind":"render","source":"x","context":{},"options":{"dev":true,"autoescape":true,"throwOnUndefined":true,"trimBlocks":true,"lstripBlocks":false},"templates":{},"output":"x","from":{"file":"a.js","test":"u"}}]}"#;
        let got = convert(Engine::Nunjucks, json).unwrap();
        assert_eq!(got.cases, 1);
        assert_eq!(got.skipped.get("throwOnUndefined"), Some(&1));
        assert_eq!(got.skipped.get("trimBlocks"), Some(&1));
        let parsed: toml::Table = toml::from_str(&got.toml).unwrap();
        assert_eq!(parsed["case"][0]["autoescape"].as_bool(), Some(false));
    }
}
