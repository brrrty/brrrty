//! An asynchronous call in a function Nunjucks runs synchronously (a macro, a `caller`, a
//! `{% set %}` block). The `js-config-async-in-macro` fixture compares more with real 11ty.

use std::sync::Arc;

use brrrty_js::Value;
use brrrty_nunjucks::{Engine, EngineOptions, ErrorKind, FilterEnv, LoadError, Loader, Tz};

/// `inc` waits for a filter.
struct Files;

impl Loader for Files {
    fn load(&self, name: &str) -> Result<(String, String), LoadError> {
        match name {
            "inc" => Ok(("/inc".into(), "i{{ 1 | later }}j".into())),
            "outer" => Ok(("/outer".into(), "o{% include 'inc' %}".into())),
            "back" => Ok(("/back".into(), "i{{ 1 | called_back }}j".into())),
            "plain" => Ok(("/plain".into(), "p".into())),
            "macro" => Ok((
                "/macro".into(),
                "{% macro m() %}a{{ 1 | later }}b{% endmacro %}[{{ m() }}]z".into(),
            )),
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
    let same = || Arc::new(|v: &Value, _: &[Value], _: &FilterEnv| Ok(v.clone()));
    e.register_filter("later", same());
    e.mark_async_filter("later");
    e.register_filter("called_back", same());
    e.mark_callback_filter("called_back");
    e.register_shortcode("fetch", false, same());
    e.mark_async_shortcode("fetch");
    e.register_shortcode("wrap", true, same());
    e
}

fn render(tpl: &str) -> Result<String, brrrty_nunjucks::NunjucksError> {
    let e = engine();
    e.compile("t", tpl)
        .and_then(|t| e.render(&t, &Value::from_json(&serde_json::json!({})), &Files))
}

fn in_macro(body: &str) -> String {
    format!("{{% macro m() %}}{body}{{% endmacro %}}[{{{{ m() }}}}]")
}

#[test]
fn a_macro_gives_what_it_wrote_before_the_call() {
    for (body, out) in [
        ("a{{ 1 | later }}b", "[a]"),
        ("a{% fetch 1 %}b", "[a]"),
        (
            "a{% asyncAll x in [1, 2] %}b{{ x | later }}{% endall %}c",
            "[a]",
        ),
        (
            "a{% for x in [1, 2] %}b{{ x | later }}c{% endfor %}d",
            "[ab]",
        ),
        ("a{% if false and (1 | later) %}b{% endif %}c", "[a]"),
        ("a{{ 1 if true else (2 | later) }}c", "[a]"),
        ("a{{ true or (2 | later) }}c", "[a]"),
        ("a{% set y = 1 %}{{ y }}", "[a1]"),
    ] {
        assert_eq!(render(&in_macro(body)).unwrap(), out, "{body}");
    }
}

#[test]
fn the_loop_and_the_frame_of_a_cut_macro_are_left() {
    let tpl = "{% macro m(x) %}<{% for y in [x] %}{% for z in [y] %}{{ z | later }}{% endfor %}{% endfor %}>{% endmacro %}\
               {% for i in [1, 2] %}{{ m(i) }}{{ i }}{{ loop.index }}{% endfor %}{{ i }}|{{ y }}";
    assert_eq!(render(tpl).unwrap(), "<11<22|");
}

#[test]
fn a_call_outside_a_macro_is_waited_for() {
    assert_eq!(
        render("{{ 1 | later }}{% fetch 2 %}{% set z = 3 | later %}{{ z }}{{ 4 | called_back }}")
            .unwrap(),
        "1234"
    );
}

#[test]
fn what_11ty_fails_on_or_brrrty_cannot_follow_is_refused() {
    let w = "{% macro w() %}({{ caller() }}){% endmacro %}";
    for tpl in [
        "{% set z %}a{{ 1 | later }}{% endset %}".to_string(),
        "{% filter upper %}a{{ 1 | later }}{% endfilter %}".to_string(),
        "{% filter upper %}a{% fetch 1 %}{% endfilter %}".to_string(),
        format!("{w}{{% call w() %}}{{{{ 1 | later }}}}{{% endcall %}}"),
        format!("{w}{{% call w() %}}{{% fetch 1 %}}{{% endcall %}}"),
        "{% macro m(s=1 | later) %}{{ s }}{% endmacro %}{{ m() }}".to_string(),
        in_macro("{{ 1 | called_back }}"),
    ] {
        let err = render(&tpl).unwrap_err();
        assert_eq!(err.kind, ErrorKind::Unsupported, "{tpl}");
        assert!(
            err.message.contains("later")
                || err.message.contains("fetch")
                || err.message.contains("called_back"),
            "{}",
            err.message
        );
    }
}

#[test]
fn a_set_block_around_a_shortcode_keeps_what_came_before_it() {
    assert_eq!(
        render("[{% set z %}a{% fetch 1 %}b{% endset %}{{ z }}]").unwrap(),
        "[a]"
    );
}

#[test]
fn a_cut_ends_at_the_if_or_for_nunjucks_leaves_synchronous() {
    let inc = "{% include 'inc' %}";
    for (body, out) in [
        (format!("a{{% if true %}}b{inc}c{{% endif %}}d"), "[abd]"),
        (
            format!("a{{% for i in [1, 2] %}}b{inc}c{{% endfor %}}d"),
            "[abbd]",
        ),
        // Written in the block, though it never runs, a filter makes the block wait.
        (
            format!(
                "a{{% if true %}}b{inc}c{{% if false %}}{{{{ 1 | later }}}}{{% endif %}}{{% endif %}}d"
            ),
            "[ab]",
        ),
        // So does any paired shortcode.
        (
            format!("a{{% if true %}}b{{% wrap %}}1{{% endwrap %}}{inc}c{{% endif %}}d"),
            "[ab1]",
        ),
        // An `elif` is an `if` in the `else`: what comes before it doesn't count.
        (
            format!("a{{% if false %}}{{{{ 1 | later }}}}{{% elif true %}}b{inc}c{{% endif %}}d"),
            "[abd]",
        ),
        (
            format!(
                "a{{% if false %}}{{% elif true %}}b{inc}c{{% elif 1 | later %}}{{% endif %}}d"
            ),
            "[ab]",
        ),
    ] {
        assert_eq!(render(&in_macro(&body)).unwrap(), out, "{body}");
    }
}

#[test]
fn a_set_block_leaves_every_if_and_for_in_it_synchronous() {
    for (body, out) in [
        ("a{% if true %}b{% fetch 1 %}c{% endif %}d", "[abd]"),
        (
            "a{% for i in [1, 2] %}b{% fetch i %}c{% endfor %}d",
            "[abbd]",
        ),
    ] {
        let tpl = format!("[{{% set z %}}{body}{{% endset %}}{{{{ z }}}}]");
        assert_eq!(render(&tpl).unwrap(), out, "{body}");
    }
}

#[test]
fn a_refusal_says_what_11ty_does_there() {
    let either = "11ty fails there, or writes `[object Promise]`";
    for (tpl, says) in [
        ("{% set z %}{{ 1 | later }}{% endset %}", either),
        (
            "{% set z %}{% macro k() %}{{ 1 | later }}{% endmacro %}{{ k() }}{% endset %}",
            either,
        ),
        (
            "{% macro m(s=1 | later) %}{{ s }}{% endmacro %}{{ m() }}",
            either,
        ),
        (
            "{% filter upper %}{{ 1 | later }}{% endfilter %}",
            "11ty fails there",
        ),
    ] {
        let message = render(tpl).unwrap_err().message;
        assert!(message.ends_with(says), "{tpl}: {message}");
    }
}

/// Nunjucks ends an `if` or a `for` with nothing asynchronous written in it before what an
/// include, block or import there is waiting for has finished, so 11ty leaves that out.
#[test]
fn a_file_that_waits_in_a_synchronous_if_or_for_is_refused() {
    for tpl in [
        "{% if true %}b{% include 'inc' %}c{% endif %}",
        "{% for i in [1, 2] %}b{% include 'inc' %}c{% endfor %}",
        "{% if false %}{% else %}{% include 'inc' %}{% endif %}",
        "{% if true %}b{% block x %}{% include 'inc' %}{% endblock %}c{% endif %}",
        "{% if true %}b{% from 'inc' import y %}c{% endif %}",
        "{% if true %}b{% import 'inc' as y %}c{% endif %}",
        "{% if true %}{% include 'outer' %}{% endif %}",
        "{% for i in [1] %}{% if true %}{% include 'inc' %}{% endif %}{% endfor %}",
    ] {
        let err = render(tpl).expect_err(tpl);
        assert_eq!(err.kind, ErrorKind::Unsupported, "{tpl}: {err}");
        assert!(err.to_string().contains("`later`"), "{tpl}: {err}");
    }
}

/// 11ty writes all of it when the filter calls back before it returns.
#[test]
fn a_callback_filter_in_such_a_file_is_refused_as_one_that_may_be_written() {
    for tpl in [
        "{% if true %}b{% include 'back' %}c{% endif %}",
        "{% for i in [1, 2] %}b{% include 'back' %}c{% endfor %}",
    ] {
        let err = render(tpl).expect_err(tpl);
        assert_eq!(err.kind, ErrorKind::Unsupported, "{tpl}: {err}");
        assert!(
            err.message
                .contains("`called_back`, which takes a callback, in a file or block"),
            "{tpl}: {err}"
        );
        assert!(!err.message.contains("leaves it out"), "{tpl}: {err}");
    }
}

#[test]
fn a_file_that_is_waited_for_in_an_if_or_for_is_written() {
    for (tpl, out) in [
        ("{% include 'inc' %}", "i1j"),
        ("{% block x %}{% include 'inc' %}{% endblock %}", "i1j"),
        // Something asynchronous is written in the statement.
        (
            "{% if true %}{% include 'inc' %}{{ 2 | later }}{% endif %}",
            "i1j2",
        ),
        (
            "{% for i in [1] %}{% include 'inc' %}{{ i | later }}{% endfor %}",
            "i1j1",
        ),
        (
            "{% asyncAll i in [1] %}{% include 'inc' %}{% endall %}",
            "i1j",
        ),
        // Nothing waits, or only a macro, which is cut by itself.
        ("{% if true %}{% include 'plain' %}{% endif %}", "p"),
        ("{% if true %}{% include 'macro' %}{% endif %}", "[a]z"),
        ("{% if false %}{% include 'inc' %}{% endif %}z", "z"),
        (
            "{% if true %}{% include 'plain' %}{% endif %}{% include 'inc' %}",
            "pi1j",
        ),
    ] {
        assert_eq!(render(tpl).expect(tpl), out, "{tpl}");
    }
}

/// Every item of an `asyncAll` starts before the first one's call is done, in a macro too when
/// 11ty waits there.
#[test]
fn where_11ty_waits_a_macro_in_an_async_all_is_refused_like_the_loop_itself() {
    let mut e = engine();
    e.set_waits_everywhere(true);
    let run = |tpl: &str| {
        let t = e.compile("t", tpl).unwrap();
        e.render(&t, &Value::from_json(&serde_json::json!({})), &Files)
    };
    let m = "{% macro m(x) %}a{{ x | later }}b{% endmacro %}";
    assert_eq!(run(&format!("{m}{{{{ m(1) }}}}")).unwrap(), "a1b");
    let all = format!("{m}{{% asyncAll i in [1, 2] %}}{{{{ m(i) }}}}{{% endall %}}");
    let err = run(&all).unwrap_err();
    assert_eq!(err.kind, ErrorKind::Unsupported, "{err}");
}
