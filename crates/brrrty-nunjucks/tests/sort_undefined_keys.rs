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

/// Items `{id, date}` where `date` is a Date (milliseconds) or missing.
fn dated_items(dates: &[Option<i64>]) -> Value {
    use std::sync::Arc;
    let items = dates
        .iter()
        .enumerate()
        .map(|(i, d)| {
            let mut o = indexmap::IndexMap::new();
            o.insert("id".to_string(), Value::Number(i as f64));
            if let Some(ms) = d {
                o.insert(
                    "date".to_string(),
                    Value::Date(
                        chrono::DateTime::from_timestamp_millis(*ms)
                            .unwrap()
                            .fixed_offset()
                            .into(),
                    ),
                );
            }
            Value::Object(Arc::new(o))
        })
        .collect();
    let mut data = indexmap::IndexMap::new();
    data.insert("items".to_string(), Value::Array(Arc::new(items)));
    Value::Object(Arc::new(data))
}

fn render_dated(tpl: &str, dates: &[Option<i64>]) -> String {
    let e = Engine::new(EngineOptions {
        timezone: Tz::Utc,
        autoescape: true,
        lex: Default::default(),
    });
    e.compile("t", tpl)
        .and_then(|t| e.render(&t, &dated_items(dates), &NoIncludes))
        .unwrap()
}

const DATE_TPL: &str = "{% for e in items | sort(false, false, \"date\") %}{{ e.id }},{% endfor %}";
const DATE_TPL_REV: &str =
    "{% for e in items | sort(true, false, \"date\") %}{{ e.id }},{% endfor %}";

#[test]
fn dates_with_a_missing_date() {
    // Like the titles case: the item without a date compares as 0 against
    // both, so it stays where binary insertion puts it (last).
    assert_eq!(
        render_dated(DATE_TPL, &[Some(2_000), Some(1_000), None]),
        "1,0,2,"
    );
}

#[test]
fn more_than_32_dates_run_through_v8s_merges() {
    for reversed in [false, true] {
        let dates: Vec<Option<i64>> = (0..100i64)
            .map(|i| (i % 3 != 0).then_some(((i * 37) % 101) * 1000))
            .collect();
        let mut order: Vec<usize> = (0..dates.len()).collect();
        brrrty_js::timsort::sort::<usize, std::convert::Infallible>(&mut order, &mut |a, b| {
            let (Some(x), Some(y)) = (dates[*a], dates[*b]) else {
                return Ok(Ordering::Equal);
            };
            Ok(match (x.cmp(&y), reversed) {
                (Ordering::Less, false) | (Ordering::Greater, true) => Ordering::Less,
                (Ordering::Equal, _) => Ordering::Equal,
                _ => Ordering::Greater,
            })
        })
        .unwrap();
        let want: String = order.iter().map(|i| format!("{i},")).collect();
        let tpl = if reversed { DATE_TPL_REV } else { DATE_TPL };
        assert_eq!(render_dated(tpl, &dates), want, "reversed: {reversed}");
    }
}
