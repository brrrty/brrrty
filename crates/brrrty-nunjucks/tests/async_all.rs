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

/// Every name Nunjucks 3.2.4's `compiler.js` and `transformer.js` write into the code that a
/// template's own expressions can meet, one per numbered or prefixed kind.
const GENERATED_NAMES: &[&str] = &[
    // The parameters and variables of a template's or a block's function.
    "env",
    "context",
    "frame",
    "runtime",
    "cb",
    "lineno",
    "colno",
    "output",
    "parentTemplate",
    // A loop's function, and a numbered variable.
    "next",
    "t_1",
    // A macro and a `call` body.
    "l_xs",
    "kwargs",
    "callerFrame",
    "macro_t_1",
    // `include`.
    "tasks",
    "callback",
    // `super()` and asynchronous filters, and a block's function.
    "hole_0",
    "b_main",
    // JavaScript's own.
    "Error",
    "Infinity",
    "Math",
    "Object",
    "arguments",
    "undefined",
    // Not a parameter's name in JavaScript.
    "class",
    "a@b",
    "1a",
];

#[test]
fn a_loop_name_the_generated_code_uses_is_refused() {
    let mut run = Vec::new();
    for name in GENERATED_NAMES {
        for tpl in [
            format!("{{% asyncAll {name} in [1, 2] %}}{{% endall %}}"),
            format!("{{% asyncAll x, {name} in [[1, 2]] %}}{{% endall %}}"),
            format!(
                "{{% for {name} in [1, 2] %}}{{% asyncAll x in [3] %}}{{% endall %}}{{% endfor %}}"
            ),
            format!(
                "{{% macro f(xs) %}}{{% asyncAll {name} in [1, 2] %}}{{% endall %}}{{% endmacro %}}{{{{ f(1) }}}}"
            ),
        ] {
            match render(&tpl) {
                Err(e) if e.kind == ErrorKind::Unsupported => {}
                other => run.push(format!("{tpl}: {other:?}")),
            }
        }
    }
    assert!(run.is_empty(), "not refused:\n{}", run.join("\n"));
}

#[test]
fn a_loop_name_like_a_generated_one_is_run() {
    for name in [
        "item", "outputs", "label", "next_", "$x", "_", "é", "object",
    ] {
        assert_eq!(
            render(&format!(
                "{{% for {name} in [1, 2] %}}{{% asyncAll x in [3] %}}{{{{ {name} }}}}{{{{ x }}}}{{% endall %}}{{% endfor %}}{{% asyncAll {name} in [4] %}}{{{{ {name} }}}}{{% endall %}}"
            ))
            .unwrap(),
            "13234",
            "{name}"
        );
    }
}

#[test]
fn a_plain_for_can_use_any_name() {
    assert_eq!(
        render("{% for output in [1, 2] %}{{ output }}{% endfor %}").unwrap(),
        "12"
    );
}
