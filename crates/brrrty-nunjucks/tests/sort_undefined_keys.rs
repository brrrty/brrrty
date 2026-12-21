//! `sort` by an attribute that is `undefined` on some items. Nunjucks'
//! comparator returns 0 whenever either key is `undefined`, which is not a
//! consistent order, so the result is whatever V8's TimSort makes of it.

use std::cmp::Ordering;

use brrrty_js::Value;
use brrrty_nunjucks::{Engine, EngineOptions, LoadError, Loader, Tz};

struct NoIncludes;

impl Loader for NoIncludes {
    fn load(&self, _: &str) -> Result<(String, String), LoadError> {
        Err(Default::default())
    }
}

fn render(tpl: &str, data: serde_json::Value) -> Result<String, brrrty_nunjucks::NunjucksError> {
    let e = Engine::new(EngineOptions {
        timezone: Tz::Utc,
        autoescape: true,
        lex: Default::default(),
    });
    e.compile("t", tpl)
        .and_then(|t| e.render(&t, &Value::from_json(&data), &NoIncludes))
}

const TPL: &str = "{% for e in items | sort(false, false, \"title\") %}{{ e.id }},{% endfor %}";
const TPL_REV: &str = "{% for e in items | sort(true, false, \"title\") %}{{ e.id }},{% endfor %}";

#[test]
fn a_few_items_with_a_missing_title() {
    // Binary insertion: Apple goes before Banana; the item without a title
    // compares as 0 against both and stays last.
    let items = serde_json::json!([
        {"id": "a", "title": "Banana"},
        {"id": "b", "title": "Apple"},
        {"id": "c"},
    ]);
    assert_eq!(
        render(TPL, serde_json::json!({"items": items})).unwrap(),
        "b,a,c,"
    );
}

/// What Nunjucks' comparator makes of two titles (`undefined` is `None`).
fn nunjucks_cmp(x: &Option<String>, y: &Option<String>, reversed: bool) -> Ordering {
    let (Some(x), Some(y)) = (x, y) else {
        return Ordering::Equal;
    };
    let (x, y) = (x.to_lowercase(), y.to_lowercase());
    match (x.encode_utf16().cmp(y.encode_utf16()), reversed) {
        (Ordering::Less, false) | (Ordering::Greater, true) => Ordering::Less,
        (Ordering::Equal, _) => Ordering::Equal,
        _ => Ordering::Greater,
    }
}

#[test]
fn more_than_32_items_run_through_v8s_merges() {
    for reversed in [false, true] {
        let titles: Vec<Option<String>> = (0..100u32)
            .map(|i| (i % 3 != 0).then(|| format!("T{:03}", (i * 37) % 101)))
            .collect();
        let items: Vec<_> = titles
            .iter()
            .enumerate()
            .map(|(i, t)| match t {
                Some(t) => serde_json::json!({"id": i, "title": t}),
                None => serde_json::json!({"id": i}),
            })
            .collect();
        let mut order: Vec<usize> = (0..titles.len()).collect();
        brrrty_js::timsort::sort::<usize, std::convert::Infallible>(&mut order, &mut |a, b| {
            Ok(nunjucks_cmp(&titles[*a], &titles[*b], reversed))
        })
        .unwrap();
        let want: String = order.iter().map(|i| format!("{i},")).collect();
        let got = render(
            if reversed { TPL_REV } else { TPL },
            serde_json::json!({"items": items}),
        )
        .unwrap();
        assert_eq!(got, want, "reversed: {reversed}");
    }
}
