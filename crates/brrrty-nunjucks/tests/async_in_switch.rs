//! An asynchronous call in a `{% switch %}`. Nunjucks 3.2.4's transformer doesn't look in the
//! cases, so 11ty 3.1.8 fails on a filter there (`cb is not a function`) or leaves out what a
//! shortcode wrote, and in a default what it does make asynchronous is a syntax error. From
//! 4.0.0-alpha.9, 11ty runs all of them.

use std::sync::Arc;

use brrrty_js::Value;
use brrrty_nunjucks::{Engine, EngineOptions, FilterEnv, LoadError, Loader, Tz};

struct NoFiles;

impl Loader for NoFiles {
    fn load(&self, _: &str) -> Result<(String, String), LoadError> {
        Err(Default::default())
    }
}

fn engine(waits: bool) -> Engine {
    let mut e = Engine::new(EngineOptions {
        timezone: Tz::Utc,
        autoescape: true,
        lex: Default::default(),
    });
    let same = || Arc::new(|v: &Value, _: &[Value], _: &FilterEnv| Ok(v.clone()));
    e.register_filter("later", same());
    e.mark_async_filter("later");
    e.register_shortcode("fetch", false, same());
    e.mark_async_shortcode("fetch");
    e.register_shortcode("pair", true, same());
    e.register_shortcode("apair", true, same());
    e.mark_async_shortcode("apair");
    e.set_waits_everywhere(waits);
    e
}

fn render(waits: bool, tpl: &str) -> Result<String, String> {
    let e = engine(waits);
    e.compile("t", tpl)
        .and_then(|t| e.render(&t, &Value::from_json(&serde_json::json!({})), &NoFiles))
        .map_err(|err| err.to_string())
}

fn case(value: u8, body: &str) -> String {
    format!("[{{% switch {value} %}}{{% case 1 %}}{body}{{% endswitch %}}]")
}

fn default(value: u8, body: &str) -> String {
    format!("[{{% switch {value} %}}{{% case 1 %}}q{{% default %}}{body}{{% endswitch %}}]")
}

fn in_macro(body: &str) -> String {
    format!("{{% macro m() %}}{body}{{% endmacro %}}{{{{ m() }}}}")
}

/// `tpl`, at the top and in a macro, is refused with an error naming `what`.
fn refused(tpl: &str, what: &str) {
    for tpl in [tpl.to_string(), in_macro(tpl)] {
        match render(false, &tpl) {
            Err(e) => assert!(e.contains(what), "{tpl}: {e}"),
            Ok(out) => panic!("{tpl}: wrote {out}"),
        }
    }
}

#[test]
fn a_filter_that_runs_in_a_case_is_refused_by_name() {
    for body in [
        "{{ 'x' | later }}",
        "{% if true %}{{ 'x' | later }}{% endif %}",
        "{% set y = 'x' | later %}{{ y }}",
        "{% switch 2 %}{% case 1 %}q{% default %}{{ 'x' | later }}{% endswitch %}",
    ] {
        refused(&case(1, body), "`later`");
    }
    refused(
        "{% switch 'x' | later %}{% case 'x' %}y{% endswitch %}",
        "`later`",
    );
    refused(
        "{% switch 'x' %}{% case 'x' | later %}y{% endswitch %}",
        "`later`",
    );
}

#[test]
fn a_shortcode_written_in_a_case_fails_as_in_11ty() {
    for body in [
        "{% fetch 1 %}",
        "{% pair %}p{% endpair %}",
        "{% apair %}p{% endapair %}",
    ] {
        refused(&case(2, body), "Illegal break statement");
    }
}

#[test]
fn an_asynchronous_shortcode_that_runs_under_an_if_in_a_case_is_refused_by_name() {
    for (body, name) in [
        ("{% if true %}{% fetch 1 %}{% endif %}", "`fetch`"),
        (
            "{% for i in [1] %}{% apair %}p{% endapair %}{% endfor %}",
            "`apair`",
        ),
    ] {
        refused(&case(1, body), name);
    }
}

#[test]
fn what_11ty_makes_asynchronous_in_a_default_fails_as_in_11ty() {
    for body in [
        "{{ 'x' | later }}",
        "{% set y = 'x' | later %}",
        "{% if 'x' | later %}y{% endif %}",
        "{% if true %}{{ 'x' | later }}{% endif %}",
        "{% fetch 1 %}",
        "{% pair %}p{% endpair %}",
        "{% if true %}{% fetch 1 %}{% endif %}",
    ] {
        // Written is enough: the default here never runs.
        refused(&default(1, body), "missing ) after argument list");
    }
}

#[test]
fn what_11ty_runs_is_still_written() {
    for (tpl, out) in [
        (case(2, "{{ 'x' | later }}"), "[]"),
        (
            case(1, "{% if true %}{% pair %}p{% endpair %}{% endif %}"),
            "[p]",
        ),
        (case(2, "{% if true %}{% fetch 1 %}{% endif %}"), "[]"),
        (default(2, "d"), "[d]"),
        // A macro is a function of its own, cut at the call.
        (
            default(
                2,
                "{% macro n() %}z{{ 'x' | later }}{% endmacro %}{{ n() }}",
            ),
            "[z]",
        ),
        (format!("{}{{{{ 'x' | later }}}}", case(1, "c")), "[c]x"),
    ] {
        assert_eq!(render(false, &tpl).as_deref(), Ok(out), "{tpl}");
    }
}

#[test]
fn from_alpha_9_all_of_them_run() {
    for (tpl, out) in [
        (case(1, "{{ 'x' | later }}"), "[x]"),
        (case(1, "{% if true %}{% fetch 1 %}{% endif %}"), "[1]"),
        (default(2, "{{ 'x' | later }}"), "[x]"),
    ] {
        assert_eq!(render(true, &tpl).as_deref(), Ok(out), "{tpl}");
    }
}
