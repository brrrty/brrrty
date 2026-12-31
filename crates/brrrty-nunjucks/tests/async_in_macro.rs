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
            "pushes" => Ok(("/pushes".into(), "{{ 1 | later }}{{ arr.push(1) }}".into())),
            "sets_in_loop" => Ok((
                "/sets_in_loop".into(),
                "{{ 1 | later }}{% for i in [1] %}{% set y = i %}{% endfor %}".into(),
            )),
            "sets" => Ok((
                "/sets".into(),
                "{% set y = 0 %}{{ 1 | later }}{% set y = 1 %}{% for i in [1] %}{% set y = i %}{% endfor %}".into(),
            )),
            "waits_first" => Ok((
                "/waits_first".into(),
                "{{ 1 | later }}{% macro p() %}P{% endmacro %}{% macro calls(f) %}{{ f() }}{% endmacro %}{% macro looks() %}{{ far() }}{% endmacro %}".into(),
            )),
            "reads" => Ok(("/reads".into(), "{{ y }}".into())),
            "macros" => Ok((
                "/macros".into(),
                "{% macro calls(f) %}{{ f() }}{% endmacro %}{% macro box(t) %}({{ t | upper }}{{ caller() if caller }}){% endmacro %}".into(),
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

/// 11ty runs the rest of a cut function once the call finishes, so a change there shows up
/// after a later asynchronous call. Brrrty never runs it, and says so.
#[test]
fn a_change_a_cut_off_part_makes_is_refused() {
    let arr = "{% set arr = [] %}";
    let read = "[{{ m() }}{{ 'q' | later }}{{ arr.length }}]";
    let m = |body: &str| format!("{arr}{{% macro m() %}}{body}{{% endmacro %}}{read}");
    let push = "{{ arr.push(1) }}";
    let call = "{{ 'x' | later }}";
    let p = "{% macro p() %}{{ arr.push(1) }}{% endmacro %}";
    let y = |body: &str| {
        format!(
            "{{% set y = 0 %}}{{% macro m() %}}{body}{{% endmacro %}}[{{{{ m() }}}}{{{{ 'q' | later }}}}{{{{ y }}}}]"
        )
    };
    let set_block = "{% set z %}a{% fetch 1 %}{% set y = 1 %}{% endset %}";
    let mut wrong = Vec::new();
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
        // The rest of a macro has its caller's variables.
        y("{{ 'x' | later }}{% set y = 1 %}"),
        y("{% set y = 'x' | later %}"),
        y("{{ 'x' | later }}{% set y %}1{% endset %}"),
        y("{{ 'x' | later }}{% if true %}{% set y = 1 %}{% endif %}"),
        y("{{ 'x' | later }}{% for i in [1] %}{% set y = i %}{% endfor %}"),
        y("{% set y = 5 %}{{ 'x' | later }}{% set y = 1 %}"),
        y("{{ 'x' | later }}{% macro y() %}{% endmacro %}"),
        y("{% include 'sets_in_loop' %}"),
        format!("{{% set y = 0 %}}{set_block}{{{{ z }}}}{{{{ 'q' | later }}}}{{{{ y }}}}"),
        format!("{{% set y = 0 %}}{{% macro r() %}}{{{{ y }}}}{{% endmacro %}}{set_block}{{{{ 'q' | later }}}}{{{{ r() }}}}"),
        format!("{{% set y = 0 %}}{set_block}{{{{ 'q' | later }}}}{{% include 'reads' %}}"),
        format!("{{% set y = 0 %}}{{% for i in [1] %}}{set_block}{{% endfor %}}{{{{ 'q' | later }}}}{{{{ y }}}}"),
        // Every way to change a list.
        m(&format!("{call}{{{{ arr.splice(0, 0, 'a') }}}}")),
        m(&format!("{call}{{{{ arr.sort() }}}}")),
        m(&format!("{call}{{{{ arr.fill(7) }}}}")),
        m(&format!("{call}{{{{ arr.copyWithin(0, 1) }}}}")),
        m(&format!("{call}{{{{ arr['pu' + 'sh'](1) }}}}")),
        "{% set k = 'push' %}".to_string() + &m(&format!("{call}{{{{ arr[k](1) }}}}")),
        m(&format!("{call}{{{{ [1, 2].forEach(arr.push) }}}}")),
        m(&format!("{call}{{{{ 'a'.replace('a', arr.push) }}}}")),
        // A function that isn't known by its name.
        format!("{p}{{% macro w() %}}{{{{ p() }}}}{{% endmacro %}}") + &m(&format!("{call}{{{{ w() }}}}")),
        format!("{p}{{% macro w() %}}{{{{ caller() }}}}{{% endmacro %}}")
            + &m(&format!("{call}{{% call w() %}}{{{{ p() }}}}{{% endcall %}}")),
        format!("{p}{{% macro w(f) %}}{{{{ f() }}}}{{% endmacro %}}") + &m(&format!("{call}{{{{ w(p) }}}}")),
        format!("{p}{{% macro w() %}}{{{{ caller() }}}}{{% endmacro %}}")
            + &m(&format!("{call}{{{{ w(caller=p) }}}}")),
        format!("{p}{{% macro w(o) %}}{{{{ o.at() }}}}{{% endmacro %}}")
            + &m(&format!("{call}{{{{ w({{ at: p }}) }}}}")),
        "{% macro w(f) %}{{ f() }}{% endmacro %}{% set s = joiner() %}\
         {% macro m() %}{{ 'x' | later }}{{ w(s) }}{% endmacro %}{{ m() }}{{ 'q' | later }}{{ s() }}"
            .to_string(),
        format!("{p}{{% set f = p %}}") + &m(&format!("{call}{{{{ f() }}}}")),
        p.to_string() + &m(&format!("{call}{{% set f = p %}}{{{{ f() }}}}")),
        format!("{p}{{% macro h() %}}{{% endmacro %}}{{% set f = h %}}{{% macro m() %}}{call}{{{{ f() }}}}{{% endmacro %}}{{{{ m() }}}}{{% set f = p %}}{{{{ 'q' | later }}}}{{{{ arr.length }}}}"),
        format!("{p}{{% import 'macros' as ns %}}") + &m(&format!("{call}{{{{ ns.calls(p) }}}}")),
        "{% macro w(x=arr.push(1)) %}{% endmacro %}".to_string() + &m(&format!("{call}{{{{ w() }}}}")),
        // One from a file that waits, which gives its names in the rest.
        p.to_string() + &m("{% from 'waits_first' import calls %}{{ calls(p) }}"),
        p.to_string() + &m("{% import 'waits_first' as w %}{{ w.calls(p) }}"),
        m("{% from 'waits_first' import looks %}{{ looks() }}"),
        p.to_string() + &m("{% from 'waits_first' import p as g %}{% set g = p %}{{ g() }}"),
        m("{% for i in [1, 2] %}{% from 'waits_first' import p %}{{ p() }}{% endfor %}"),
        m(&format!("{call}{{% block b %}}{push}{{% endblock %}}")),
        "{% set c = cycler(1, 2) %}{% macro m() %}{{ 'x' | later }}{{ c.next() }}{% endmacro %}{{ m() }}"
            .to_string(),
    ] {
        let err = match render(&tpl) {
            Ok(out) => {
                wrong.push(format!("{tpl}: wrote {out}"));
                continue;
            }
            Err(e) => e,
        };
        assert_eq!(err.kind, ErrorKind::Unsupported, "{tpl}: {}", err.message);
        assert!(
            err.message.contains("later") || err.message.contains("fetch"),
            "{tpl}: {}",
            err.message
        );
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A variable the rest sets shows only once the page waits for something after it.
#[test]
fn a_variable_a_cut_off_part_sets_is_refused_when_the_page_waits() {
    let m = "{% set y = 0 %}{% macro m() %}a{{ 'x' | later }}{% set y = 1 %}{% endmacro %}";
    for (rest, out) in [
        ("{{ y }}", "a0"),
        ("{% if false %}{{ 'q' | later }}{% endif %}{{ y }}", "a0"),
        ("{% set z %}{% fetch 1 %}{% endset %}{{ y }}", "a0"),
    ] {
        assert_eq!(
            render(&format!("{m}{{{{ m() }}}}{rest}")).unwrap(),
            out,
            "{rest}"
        );
    }
    assert_eq!(
        render(&format!("{{{{ 'q' | later }}}}{m}{{{{ m() }}}}{{{{ y }}}}")).unwrap(),
        "qa0"
    );
    for waits in [
        "{{ 'q' | later }}",
        "{% fetch 1 %}",
        "{{ 1 if true else ('q' | later) }}",
        "{{ true or ('q' | later) }}",
        "{% include 'inc' %}",
        "{% block b %}{{ 'q' | later }}{% endblock %}",
    ] {
        let err = render(&format!("{m}{{{{ m() }}}}{waits}{{{{ y }}}}")).unwrap_err();
        assert_eq!(err.kind, ErrorKind::Unsupported, "{waits}: {}", err.message);
        assert!(
            err.message.contains("`later` in a macro"),
            "{waits}: {}",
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
        "{% include 'sets' %}",
        // An import that came before the call is done.
        "{% import 'macros' as ns %}{{ 'x' | later }}{{ arr.length }}",
        "{% set y = 1 %}{{ 'x' | later }}{{ y }}",
        // Functions that can be read.
        "{% from 'waits_first' import p %}{{ p() }}",
        "{% import 'waits_first' as w %}{{ w.p() }}",
        "{{ 'x' | later }}{{ b.box('t') }}{{ ok(arr) }}",
        "{{ 'x' | later }}{% call b.box('t') %}{{ arr | length }}{% endcall %}",
        "{{ 'x' | later }}{{ 'a'.replace('a', 'b').trim() }}{{ arr.slice(0, 1).join(', ') }}",
        "{{ 'x' | later }}{{ r/a/g.test('a') }}",
        "{{ 'x' | later }}{% for i in arr %}{{ loop.index }}{{ i.toString() }}{% endfor %}",
        "{{ 'x' | later }}{% if false %}{% setAsync 'q' %}1{% endsetAsync %}{% endif %}",
    ] {
        let tpl = format!(
            "{{% set arr = [] %}}{{% import 'macros' as b %}}{{% macro ok(x) %}}{{% set n = x.length %}}{{{{ n }}}}{{% endmacro %}}{{% macro m() %}}{body}{{% endmacro %}}[{{{{ m() }}}}]"
        );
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

/// Nothing is cut when 11ty waits there, so a change after the call is made in its turn.
#[test]
fn where_11ty_waits_a_change_after_the_call_is_made() {
    let mut e = engine();
    e.set_waits_everywhere(true);
    let tpl = "{% set arr = [] %}{% macro m() %}a{{ 'x' | later }}{{ arr.push(1) }}b{% endmacro %}\
               [{{ m() }}{{ 'q' | later }}{{ arr.length }}]";
    let t = e.compile("t", tpl).unwrap();
    let out = e.render(&t, &Value::from_json(&serde_json::json!({})), &Files);
    assert_eq!(out.unwrap(), "[ax1bq1]");
}
