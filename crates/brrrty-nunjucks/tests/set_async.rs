//! 11ty's `setAsync` tag: a paired tag that renders its body and sets the result on the
//! template context (`this.ctx[name] = content`), so it is visible after the tag's block,
//! in includes and in the layout, and prints escaped unless marked safe.

use std::sync::Arc;

use brrrty_js::Value;
use brrrty_nunjucks::{Engine, EngineOptions, ErrorKind, FilterEnv, LoadError, Loader, Tz};

struct Includes;

impl Loader for Includes {
    fn load(&self, name: &str) -> Result<(String, String), LoadError> {
        match name {
            "inc.njk" => Ok((name.into(), "[inc:{{ v }}]".into())),
            _ => Err(Default::default()),
        }
    }
}

fn engine() -> Engine {
    let mut e = Engine::new(EngineOptions {
        timezone: Tz::Utc,
        autoescape: true,
        lex: Default::default(),
    });
    e.register_shortcode(
        "card",
        false,
        Arc::new(|_: &Value, args: &[Value], _: &FilterEnv| {
            Ok(Value::String(
                format!("/img/{}.png", args[0].to_js_string()).into(),
            ))
        }),
    );
    e
}

fn render(e: &Engine, tpl: &str) -> Result<String, brrrty_nunjucks::NunjucksError> {
    e.compile("t", tpl)
        .and_then(|t| e.render(&t, &Value::from_json(&serde_json::json!({})), &Includes))
}

#[test]
fn it_is_refused_until_the_embedder_enables_it() {
    let e = engine();
    let err = render(&e, "{% setAsync \"x\" %}a{% endsetAsync %}").unwrap_err();
    assert_eq!(err.kind, ErrorKind::Unsupported);
}

#[test]
fn it_sets_a_variable_from_a_shortcode_body() {
    let mut e = engine();
    e.enable_set_async();
    let out = render(
        &e,
        "{%- setAsync \"cardPath\" %}{% card \"a\" %}{% endsetAsync -%}\n<p>{{ cardPath }}</p>",
    )
    .unwrap();
    assert_eq!(out, "<p>/img/a.png</p>");
}

#[test]
fn the_variable_outlives_an_if_and_reaches_includes() {
    let mut e = engine();
    e.enable_set_async();
    let out = render(
        &e,
        "{% if true %}{% setAsync \"v\" %}<b>{% endsetAsync %}{% endif %}{{ v }}{{ v | safe }}{% include \"inc.njk\" %}",
    )
    .unwrap();
    assert_eq!(out, "&lt;b&gt;<b>[inc:&lt;b&gt;]");
}

#[test]
fn the_tag_itself_writes_nothing() {
    let mut e = engine();
    e.enable_set_async();
    assert_eq!(
        render(&e, "a{% setAsync \"v\" %}x{% endsetAsync %}b").unwrap(),
        "ab"
    );
}
