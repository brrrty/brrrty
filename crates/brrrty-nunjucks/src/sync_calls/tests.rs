use brrrty_js::Value;

use crate::jsops::{ARRAY_PROTO, DATE_PROTO};
use crate::{Engine, EngineOptions, ErrorKind, LoadError, Loader, Tz};

struct None;

impl Loader for None {
    fn load(&self, _: &str) -> Result<(String, String), LoadError> {
        Err(Default::default())
    }
}

/// The array methods that change nothing. A new one Brrrty knows goes here or in `REFUSED`.
const READING: &[&str] = &[
    "at",
    "concat",
    "flat",
    "includes",
    "indexOf",
    "join",
    "lastIndexOf",
    "slice",
    "toLocaleString",
    "toReversed",
    "toSpliced",
    "toString",
    "with",
];

/// Those that change the array, call a function or give an iterator.
const REFUSED: &[&str] = &[
    "constructor",
    "copyWithin",
    "entries",
    "every",
    "fill",
    "filter",
    "find",
    "findIndex",
    "findLast",
    "findLastIndex",
    "flatMap",
    "forEach",
    "keys",
    "map",
    "pop",
    "push",
    "reduce",
    "reduceRight",
    "reverse",
    "shift",
    "some",
    "sort",
    "splice",
    "toSorted",
    "unshift",
    "values",
];

/// Whether a macro that calls `x.method()` after an asynchronous call is refused.
fn refused(method: &str) -> bool {
    let mut e = Engine::new(EngineOptions {
        timezone: Tz::Utc,
        autoescape: true,
        lex: Default::default(),
    });
    e.register_filter(
        "later",
        std::sync::Arc::new(|v: &Value, _: &[Value], _: &crate::FilterEnv| Ok(v.clone())),
    );
    e.mark_async_filter("later");
    let tpl = format!(
        "{{% set x = [2, 1] %}}{{% macro m() %}}{{{{ 1 | later }}}}{{{{ x.{method}(0) }}}}{{% endmacro %}}{{{{ m() }}}}"
    );
    let data = Value::from_json(&serde_json::json!({}));
    match e
        .compile("t", &tpl)
        .and_then(|t| e.render(&t, &data, &None))
    {
        Ok(_) => false,
        Err(e) => {
            assert_eq!(e.kind, ErrorKind::Unsupported, "{method}: {}", e.message);
            assert!(e.message.contains("`later`"), "{method}: {}", e.message);
            true
        }
    }
}

#[test]
fn every_array_method_after_a_cut_reads_or_is_refused() {
    let mut wrong = Vec::new();
    for method in ARRAY_PROTO {
        assert!(
            READING.contains(method) != REFUSED.contains(method),
            "say whether `{method}` changes the array or calls a function"
        );
        if refused(method) != REFUSED.contains(method) {
            wrong.push(method);
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

#[test]
fn a_method_that_sets_a_date_is_refused() {
    let wrong: Vec<_> = DATE_PROTO
        .iter()
        .filter(|m| m.starts_with("set") && !refused(m))
        .collect();
    assert!(wrong.is_empty(), "{wrong:?}");
}
