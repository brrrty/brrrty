//! `{% asyncAll %}` where Brrrty refuses it. What it writes is compared with real 11ty in the
//! `njk-async-all` fixture.

use std::sync::Arc;

use brrrty_js::Value;
use brrrty_nunjucks::{Engine, EngineOptions, ErrorKind, FilterEnv, LoadError, Loader, Tz};

struct NoFiles;

impl Loader for NoFiles {
    fn load(&self, _: &str) -> Result<(String, String), LoadError> {
        Err(Default::default())
    }
}

fn engine() -> Engine {
    let mut e = Engine::new(EngineOptions {
        timezone: Tz::Utc,
        autoescape: true,
        lex: Default::default(),
    });
    e.register_filter(
        "later",
        Arc::new(|v: &Value, _: &[Value], _: &FilterEnv| Ok(v.clone())),
    );
    e.mark_async_filter("later");
    e.register_shortcode(
        "fetch",
        false,
        Arc::new(|v: &Value, _: &[Value], _: &FilterEnv| Ok(v.clone())),
    );
    e.mark_async_shortcode("fetch");
    e.enable_set_async();
    e
}

fn render(tpl: &str) -> Result<String, brrrty_nunjucks::NunjucksError> {
    let e = engine();
    e.compile("t", tpl)
        .and_then(|t| e.render(&t, &Value::from_json(&serde_json::json!({})), &NoFiles))
}

#[test]
fn an_asynchronous_call_in_a_loop_over_several_items_is_refused() {
    for body in [
        "{{ x | later }}",
        "{% fetch x %}",
        "{% setAsync \"y\" %}{% endsetAsync %}",
        "{% for y in [x] %}{{ y | later }}{% endfor %}",
        "{% asyncAll y in [x] %}{% fetch y %}{% endall %}",
    ] {
        let err = render(&format!("{{% asyncAll x in [1, 2] %}}{body}{{% endall %}}")).unwrap_err();
        assert_eq!(err.kind, ErrorKind::Unsupported, "{body}");
    }
}

#[test]
fn an_asynchronous_call_with_no_other_item_to_start_is_run() {
    assert_eq!(
        render("{% asyncAll x in [1] %}{{ x | later }}{% endall %}{{ 2 | later }}").unwrap(),
        "12"
    );
    assert_eq!(
        render("{% asyncAll x in [1, 2] %}{{ x }}{% endall %}{% fetch 3 %}").unwrap(),
        "123"
    );
}

#[test]
fn what_nunjucks_fails_on_or_brrrty_cannot_follow_is_refused() {
    for tpl in [
        "{% asyncAll x in {a: 1} %}{% endall %}",
        "{% asyncAll x in \"ab\" %}{% endall %}",
        "{% asyncAll x in missing %}{% else %}e{% endall %}",
        "{% set l = [1, 2] %}{% asyncAll x in l %}{% set _ = l.push(x) %}{% endall %}",
        "{% asyncAll next in [1] %}{% endall %}",
        "{% asyncAll a, b, c, d in [] %}{% endall %}",
        "{% asyncEach x in [1] %}{% endeach %}",
    ] {
        assert_eq!(
            render(tpl).unwrap_err().kind,
            ErrorKind::Unsupported,
            "{tpl}"
        );
    }
}
