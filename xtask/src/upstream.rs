//! `cargo xtask upstream-import`: turn the recorded LiquidJS and Nunjucks
//! test cases (`liquid.json`, `nunjucks.json`) into conformance case files.

use std::path::Path;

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

pub fn convert(_engine: Engine, _json: &str) -> Result<Imported, String> {
    Err("not implemented".into())
}

pub fn run(_artifact: &Path, _root: &Path) -> Result<bool, String> {
    Err("not implemented".into())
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
        assert!(
            convert(Engine::Liquid, &bad)
                .unwrap_err()
                .contains("source")
        );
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
