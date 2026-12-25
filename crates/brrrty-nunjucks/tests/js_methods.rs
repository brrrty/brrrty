//! JavaScript methods a template calls that depend on a locale: Brrrty
//! runs them as Node does in `en-US`, and refuses other locales and
//! options.

use brrrty_js::Value;
use brrrty_nunjucks::{Engine, EngineOptions, ErrorKind, LoadError, Loader, Tz};

struct NoIncludes;

impl Loader for NoIncludes {
    fn load(&self, _: &str) -> Result<(String, String), LoadError> {
        Err(Default::default())
    }
}

fn render(tpl: &str) -> Result<String, brrrty_nunjucks::NunjucksError> {
    let e = Engine::new(EngineOptions {
        timezone: Tz::Utc,
        autoescape: true,
        lex: Default::default(),
    });
    let data = serde_json::json!({ "n": 1234.5678, "z": -0.0004, "s": "résumé" });
    e.compile("t", tpl)
        .and_then(|t| e.render(&t, &Value::from_json(&data), &NoIncludes))
}

#[test]
fn number_to_locale_string_is_en_us() {
    // Node: (1234.5678).toLocaleString(), ('en-US'), (-0.0004).toLocaleString('en'),
    // (1234.5678).toFixed(2)
    assert_eq!(
        render("{{ n.toLocaleString() }}|{{ n.toLocaleString(\"en-US\") }}|{{ z.toLocaleString(\"en\") }}|{{ n.toFixed(2) }}")
            .unwrap(),
        "1,234.568|1,234.568|-0|1234.57"
    );
    for tpl in [
        "{{ n.toLocaleString(\"de-DE\") }}",
        "{{ n.toLocaleString(\"en-US\", { maximumFractionDigits: 1 }) }}",
    ] {
        let e = render(tpl).unwrap_err();
        assert_eq!(e.kind, ErrorKind::Unsupported, "{tpl}: {e:?}");
    }
}

#[test]
fn string_locale_compare_is_icus_root_order() {
    // Node (en-US): "résumé".localeCompare("resume"), "a".localeCompare("B"),
    // "a".localeCompare("a"), "10".localeCompare(9)
    assert_eq!(
        render("{{ s.localeCompare(\"resume\") }}|{{ \"a\".localeCompare(\"B\") }}|{{ \"a\".localeCompare(\"a\", \"en-US\") }}|{{ \"10\".localeCompare(9) }}")
            .unwrap(),
        "1|-1|0|-1"
    );
    let e = render("{{ s.localeCompare(\"x\", \"sv\") }}").unwrap_err();
    assert_eq!(e.kind, ErrorKind::Unsupported, "{e:?}");
    // Node sorts Han by radical and stroke; refused.
    let e = render("{{ \"缵\".localeCompare(\"纓\") }}").unwrap_err();
    assert_eq!(e.kind, ErrorKind::Unsupported, "{e:?}");
}

#[test]
fn date_to_utc_string_is_rfc_7231() {
    // Node: new Date("2026-09-02").toUTCString(); an offset timestamp is
    // converted to UTC first; toGMTString is the same function.
    let e = Engine::new(EngineOptions {
        timezone: Tz::Utc,
        autoescape: true,
        lex: Default::default(),
    });
    let mut m = indexmap::IndexMap::new();
    for (k, s) in [
        ("a", "2026-09-02T00:00:00Z"),
        ("b", "2026-09-02T23:30:05+05:00"),
    ] {
        m.insert(
            k.to_string(),
            Value::Date(chrono::DateTime::parse_from_rfc3339(s).unwrap().into()),
        );
    }
    let tpl = e
        .compile(
            "t",
            "{{ a.toUTCString() }}|{{ b.toUTCString() }}|{{ a.toGMTString() }}",
        )
        .unwrap();
    let out = e
        .render(&tpl, &Value::Object(std::sync::Arc::new(m)), &NoIncludes)
        .unwrap();
    assert_eq!(
        out,
        "Wed, 02 Sep 2026 00:00:00 GMT|Wed, 02 Sep 2026 18:30:05 GMT|Wed, 02 Sep 2026 00:00:00 GMT"
    );
}

#[test]
fn date_to_locale_date_string_en_us_and_en_gb() {
    // Node 24 (full ICU), TZ=UTC; d = 2024-03-05 (a Tuesday), s = 2024-09-05.
    let e = Engine::new(EngineOptions {
        timezone: Tz::Utc,
        autoescape: true,
        lex: Default::default(),
    });
    let mut m = indexmap::IndexMap::new();
    for (k, s) in [("d", "2024-03-05T00:00:00Z"), ("s", "2024-09-05T00:00:00Z")] {
        m.insert(
            k.to_string(),
            Value::Date(chrono::DateTime::parse_from_rfc3339(s).unwrap().into()),
        );
    }
    let data = Value::Object(std::sync::Arc::new(m));
    let run = |tpl: &str| {
        e.compile("t", tpl)
            .and_then(|t| e.render(&t, &data, &NoIncludes))
    };
    let cases = [
        (
            r#"d.toLocaleDateString('en-GB', { day: "numeric", month: "long" })"#,
            "5 March",
        ),
        (
            r#"d.toLocaleDateString('en-US', { day: "numeric", month: "long" })"#,
            "March 5",
        ),
        (
            r#"d.toLocaleDateString('en-GB', { year: "numeric", month: "long", day: "numeric" })"#,
            "5 March 2024",
        ),
        (
            r#"d.toLocaleDateString('en-US', { year: "numeric", month: "long", day: "numeric" })"#,
            "March 5, 2024",
        ),
        (
            r#"d.toLocaleDateString('en-US', { weekday: "long", year: "numeric", month: "short", day: "numeric" })"#,
            "Tuesday, Mar 5, 2024",
        ),
        (
            r#"d.toLocaleDateString('en-US', { month: "long", year: "numeric" })"#,
            "March 2024",
        ),
        (
            r#"d.toLocaleDateString('en-GB', { weekday: "long" })"#,
            "Tuesday",
        ),
        (
            r#"d.toLocaleDateString('en-US', { day: "2-digit", month: "long" })"#,
            "March 05",
        ),
        (
            r#"d.toLocaleDateString('en-US', { timeZone: "UTC", month: "long" })"#,
            "March",
        ),
        // Only a time zone: the numeric date, as with no options (11ty probe `url-transform`).
        (
            r#"d.toLocaleDateString(undefined, { timeZone: 'UTC' })"#,
            "3/5/2024",
        ),
        (
            r#"d.toLocaleDateString('en-GB', { timeZone: "UTC" })"#,
            "05/03/2024",
        ),
        ("d.toLocaleDateString('en-GB', {})", "05/03/2024"),
        ("d.toLocaleDateString()", "3/5/2024"),
        ("d.toLocaleDateString('en-GB')", "05/03/2024"),
    ];
    for (expr, want) in cases {
        assert_eq!(run(&format!("{{{{ {expr} }}}}")).unwrap(), want, "{expr}");
    }
    for expr in [
        r#"d.toLocaleDateString('de-DE', { month: "long" })"#,
        r#"d.toLocaleDateString('en-US', { month: "narrow" })"#,
        r#"d.toLocaleDateString('en-US', { hour: "numeric" })"#,
        r#"d.toLocaleDateString('en-US', { timeZone: "Asia/Tokyo" })"#,
        r#"s.toLocaleDateString('en-GB', { month: "short" })"#,
        r#"d.toLocaleDateString('en-GB', { weekday: "long", day: "numeric", month: "long" })"#,
    ] {
        let err = run(&format!("{{{{ {expr} }}}}")).unwrap_err();
        assert_eq!(err.kind, ErrorKind::Unsupported, "{expr}: {err:?}");
    }
}

#[test]
fn date_to_locale_date_string_ar_eg() {
    // Node 24 (full ICU), TZ=UTC: Arabic-Indic digits, U+200F after day and month.
    let e = Engine::new(EngineOptions {
        timezone: Tz::Utc,
        autoescape: true,
        lex: Default::default(),
    });
    let mut m = indexmap::IndexMap::new();
    m.insert(
        "d".to_string(),
        Value::Date(
            chrono::DateTime::parse_from_rfc3339("2024-03-05T00:00:00Z")
                .unwrap()
                .into(),
        ),
    );
    let data = Value::Object(std::sync::Arc::new(m));
    let run = |tpl: &str| {
        e.compile("t", tpl)
            .and_then(|t| e.render(&t, &data, &NoIncludes))
    };
    assert_eq!(
        run(r#"{{ d.toLocaleDateString("ar-EG") }}"#).unwrap(),
        "\u{665}\u{200f}/\u{663}\u{200f}/\u{662}\u{660}\u{662}\u{664}"
    );
    let err = run(r#"{{ d.toLocaleDateString("ar-EG", { month: "long" }) }}"#).unwrap_err();
    assert_eq!(err.kind, ErrorKind::Unsupported);
}

#[test]
fn sort_of_dates_with_an_invalid_date_follows_v8s_sort() {
    // `[3, 1, NaN, 2]` has an inconsistent comparator (NaN compares as 0), so
    // the order is V8's TimSort's: [1,3] run, NaN lands last, 2 goes between.
    use brrrty_js::JsDate;
    let d = |ms: i64| {
        Value::Date(
            chrono::DateTime::from_timestamp_millis(ms)
                .unwrap()
                .fixed_offset()
                .into(),
        )
    };
    let e = Engine::new(EngineOptions {
        timezone: Tz::Utc,
        autoescape: true,
        lex: Default::default(),
    });
    let mut data = indexmap::IndexMap::new();
    data.insert(
        "d".to_string(),
        Value::Array(std::sync::Arc::new(vec![
            d(3),
            d(1),
            Value::Date(JsDate::INVALID),
            d(2),
        ])),
    );
    let t = e
        .compile("t", "{% for x in d | sort %}{{ x.getTime() }},{% endfor %}")
        .unwrap();
    let out = e.render(&t, &Value::Object(std::sync::Arc::new(data)), &NoIncludes);
    assert_eq!(out.unwrap(), "1,2,3,NaN,");
}
