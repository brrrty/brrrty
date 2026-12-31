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
            "pushes" => Ok(("/pushes".into(), "{{ 1 | later }}{{ arr.push(1) }}".into())),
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
    e.enable_set_async();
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

/// 11ty runs the rest of a cut function once the call finishes, so a change there shows up
/// after a later asynchronous call. Brrrty never runs it, and says so.
#[test]
fn a_change_a_cut_off_part_makes_is_refused() {
    let arr = "{% set arr = [] %}";
    let read = "[{{ m() }}{{ 'q' | later }}{{ arr.length }}]";
    let m = |body: &str| format!("{arr}{{% macro m() %}}{body}{{% endmacro %}}{read}");
    let push = "{{ arr.push(1) }}";
    let call = "{{ 'x' | later }}";
    for tpl in [
        m(&format!("{call}{push}")),
        m(&format!("{{% fetch 1 %}}{push}")),
        m("{{ arr.push('x' | later) }}"),
        m(&format!("{{% if true %}}{call}{push}{{% endif %}}")),
        m(&format!("{{% if true %}}{call}{{% endif %}}{push}")),
        m(&format!("{{% if 'x' | later %}}{push}{{% endif %}}")),
        m(&format!(
            "{{% for i in [1, 2] %}}{push}{call}{{% endfor %}}"
        )),
        m(&format!(
            "{{% asyncAll i in [1, 2] %}}{push}{call}{{% endall %}}"
        )),
        m(&format!("{{% for i in [1] %}}{{% fetch i %}}{{% endfor %}}{push}")),
        m(&format!("{call}{{{{ arr['unshift'](1) }}}}")),
        m(&format!("{call}{{% set y = arr.pop() %}}")),
        m(&format!("a{{% include 'inc' %}}{push}")),
        m("{% include 'pushes' %}"),
        m(&format!("{{% block b %}}{call}{push}{{% endblock %}}")),
        m(&format!("{call}{{% setAsync 'k' %}}v{{% endsetAsync %}}")),
        m(&format!("{call}{{% set z %}}{push}{{% endset %}}")),
        format!("{arr}{{% macro p() %}}{push}{{% endmacro %}}") + &m(&format!("{call}{{{{ p() }}}}")),
        format!("{arr}{{% macro w() %}}{{{{ caller() }}}}{{% endmacro %}}")
            + &m(&format!("{call}{{% call w() %}}{push}{{% endcall %}}")),
        "{% set s = joiner() %}{% macro m() %}{{ 'x' | later }}{{ s() }}{% endmacro %}{{ m() }}"
            .to_string(),
        "{% set c = cycler(1, 2) %}{% macro m() %}{{ 'x' | later }}{{ c.next() }}{% endmacro %}{{ m() }}"
            .to_string(),
    ] {
        let err = match render(&tpl) {
            Ok(out) => panic!("{tpl}: wrote {out}"),
            Err(e) => e,
        };
        assert_eq!(err.kind, ErrorKind::Unsupported, "{tpl}: {}", err.message);
        assert!(
            err.message.contains("later") || err.message.contains("fetch"),
            "{tpl}: {}",
            err.message
        );
    }
}

/// What runs before the call, what changes nothing and what changes only a value made on the
/// spot are written as before.
#[test]
fn a_cut_off_part_that_changes_nothing_outside_is_still_cut() {
    for body in [
        "{{ arr.push(1) }}{{ 'x' | later }}",
        "{% if true %}{% include 'inc' %}{% endif %}{{ arr.push(1) }}",
        "{{ 'x' | later }}{{ 'a b'.split(' ').pop() }}",
        "{{ 'x' | later }}{{ 'a b'.split(' ').reverse().pop() }}",
        "{{ 'x' | later }}{{ [1, 2].pop() }}",
        "{{ 'x' | later }}{{ 'A'.toLowerCase() }}{{ range(2) }}",
        "{{ 'x' | later }}{% set z = joiner() %}",
        "{{ 'x' | later }}{% if false %}{% setAsync 'q' %}1{% endsetAsync %}{% endif %}",
    ] {
        let tpl =
            format!("{{% set arr = [] %}}{{% macro m() %}}{body}{{% endmacro %}}[{{{{ m() }}}}]");
        render(&tpl).unwrap_or_else(|e| panic!("{body}: {}", e.message));
    }
    // A cut inside one macro does not cut the one that calls it.
    assert_eq!(
        render(
            "{% set arr = [] %}{% macro k() %}a{{ 1 | later }}{% endmacro %}\
             {% macro m() %}{{ k() }}{{ arr.push(1) }}{% endmacro %}{{ m() }}{{ arr.length }}"
        )
        .unwrap(),
        "a11"
    );
}
