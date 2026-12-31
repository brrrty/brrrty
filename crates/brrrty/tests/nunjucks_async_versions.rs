//! From 4.0.0-alpha.9, 11ty waits for an asynchronous filter or shortcode wherever Nunjucks runs
//! it. Before, one in a macro, a `{% set %}` block or a file an `if` loads is left out, along
//! with what follows. The expected pages are what real 11ty 3.1.8 and 4.0.0-alpha.8, .9 and .13
//! write for these files.

use std::fs;
use std::process::{Command, Output};

const CONFIG: &str = r#"module.exports = (c) => {
  c.addFilter("later", async (s) => s + "!");
  c.addAsyncShortcode("fetch", async (s) => s + "?");
  c.addNunjucksAsyncFilter("cbs", (s, cb) => cb(null, s + "!"));
  return { dir: { input: "src" } };
};
"#;

/// The versions that cut, and those that wait.
const CUT: [&str; 2] = ["3.1.8", "4.0.0-alpha.8"];
const WAIT: [&str; 3] = ["4.0.0-alpha.9", "4.0.0-alpha.13", "4.0.0"];

/// Files an `if` or a `for` loads, and what they give where 11ty waits. Refused where it cuts.
const LOADED: [(&str, &str, &str); 5] = [
    (
        "if",
        "[a{% if true %}b{% include 'inc.njk' %}c{% endif %}d]Z",
        "[abix!jcd]Z",
    ),
    (
        "for",
        "[a{% for i in [1,2] %}b{% include 'inc.njk' %}c{% endfor %}d]Z",
        "[abix!jcbix!jcd]Z",
    ),
    (
        "block",
        "[a{% if true %}b{% block q %}{% include 'inc.njk' %}{% endblock %}c{% endif %}d]Z",
        "[abix!jcd]Z",
    ),
    (
        "from",
        "[a{% if true %}b{% from 'mact.njk' import k %}{{ k() }}c{% endif %}d]Z",
        "[abkcd]Z",
    ),
    (
        "cbs",
        "[a{% if true %}b{% include 'cbs.njk' %}c{% endif %}d]Z",
        "[abix!jcd]Z",
    ),
];

/// Functions Nunjucks writes: what they give where 11ty cuts them, and where it waits.
const FUNCTIONS: [(&str, &str, &str, &str); 7] = [
    (
        "macro",
        "{% macro m() %}a{{ 1 | later }}b{% endmacro %}[{{ m() }}]",
        "[a]",
        "[a1!b]",
    ),
    (
        "macrofor",
        "{% macro m() %}a{% for x in [1,2] %}b{{ x | later }}c{% endfor %}d{% endmacro %}[{{ m() }}]",
        "[ab]",
        "[ab1!cb2!cd]",
    ),
    (
        "macroif",
        "{% macro m() %}a{% if true %}b{% include 'inc.njk' %}c{% endif %}d{% endmacro %}[{{ m() }}]",
        "[abd]",
        "[abix!jcd]",
    ),
    (
        "macrofilter",
        "{% macro m() %}a{{ 1 | later }}b{% endmacro %}[{{ m() | upper }}|{{ m() | length }}]",
        "[A|1]",
        "[A1!B|4]",
    ),
    (
        "setshortcode",
        "{% set v %}s{% fetch 2 %}t{% endset %}[{{ v }}]",
        "[s]",
        "[s2?t]",
    ),
    (
        "setinclude",
        "[a{% if true %}b{% set v %}{% include 'inc.njk' %}{% endset %}{{ v }}c{% endif %}d]Z",
        "[abcd]Z",
        "[abix!jcd]Z",
    ),
    (
        "callmacro",
        "{% macro w() %}({{ caller() }}{{ 2 | later }}){% endmacro %}[{% call w() %}a{% endcall %}]",
        "[(a]",
        "[(a2!)]",
    ),
];

/// Functions where 11ty fails or writes a promise before it waits. Refused there.
const FAILING: [(&str, &str, &str); 7] = [
    (
        "set",
        "{% set v %}s{{ 2 | later }}t{% endset %}[{{ v }}]",
        "[s2!t]",
    ),
    (
        "setcallback",
        "{% set v %}s{{ 2 | cbs }}t{% endset %}[{{ v }}]",
        "[s2!t]",
    ),
    (
        "filter",
        "[{% filter upper %}a{{ 'x' | later }}b{% endfilter %}]",
        "[AX!B]",
    ),
    (
        "filterinclude",
        "[{% filter upper %}a{% include 'inc.njk' %}b{% endfilter %}]",
        "[AIX!JB]",
    ),
    (
        "call",
        "{% macro w() %}({{ caller() }}){% endmacro %}[{% call w() %}a{{ 1 | later }}b{% endcall %}]",
        "[(a1!b)]",
    ),
    (
        "callshortcode",
        "{% macro w() %}({{ caller() }}){% endmacro %}[{% call w() %}a{% fetch 1 %}b{% endcall %}]",
        "[(a1?b)]",
    ),
    (
        "default",
        "{% macro m(s=1 | later) %}{{ s }}{% endmacro %}[{{ m() }}]",
        "[1!]",
    ),
];

/// Builds `pages` with the 11ty `version` installed.
fn build(version: &str, pages: &[(&str, &str)]) -> (tempfile::TempDir, Output) {
    let t = tempfile::tempdir().unwrap();
    let write = |rel: &str, body: &str| {
        let p = t.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    };
    write(
        "node_modules/@11ty/eleventy/package.json",
        &format!(r#"{{"name":"@11ty/eleventy","version":"{version}"}}"#),
    );
    write("package.json", "{}");
    write("eleventy.config.js", CONFIG);
    write("brrrty.config.rhai", "config.set_js_config(\"node\");\n");
    write("src/_includes/inc.njk", r#"i{{ "x" | later }}j"#);
    write("src/_includes/cbs.njk", r#"i{{ "x" | cbs }}j"#);
    write(
        "src/_includes/mact.njk",
        "{{ 1 | later }}{% macro k() %}k{% endmacro %}",
    );
    for (name, body) in pages {
        write(
            &format!("src/{name}.njk"),
            &format!("---\npermalink: /{name}.xml\n---\n{body}"),
        );
    }
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .arg("build")
        .env_remove("SOURCE_DATE_EPOCH")
        .output()
        .expect("run brrrty");
    (t, o)
}

fn assert_writes(version: &str, pages: &[(&str, &str, &str)]) {
    let sources: Vec<_> = pages.iter().map(|(n, body, _)| (*n, *body)).collect();
    let (t, o) = build(version, &sources);
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(o.status.success(), "{version}: {err}");
    for (name, _, want) in pages {
        let got = fs::read_to_string(t.path().join(format!("_site/{name}.xml"))).unwrap();
        assert_eq!(got, *want, "{version}: {name}");
    }
}

fn assert_refuses(version: &str, pages: &[(&str, &str, &str)]) {
    for (name, body, _) in pages {
        let (_t, o) = build(version, &[(name, body)]);
        let err = String::from_utf8_lossy(&o.stderr);
        assert!(!o.status.success(), "{version}: {name} was written");
        assert!(
            err.contains("Brrrty doesn't run "),
            "{version}: {name}: {err}"
        );
    }
}

#[test]
fn from_eleventy_4_alpha_9_a_file_an_if_or_for_loads_is_written() {
    for version in WAIT {
        assert_writes(version, &LOADED);
    }
}

#[test]
fn before_it_such_a_file_is_refused() {
    for version in CUT {
        assert_refuses(version, &LOADED);
    }
}

#[test]
fn from_eleventy_4_alpha_9_a_function_is_written_whole() {
    let waits = FUNCTIONS.map(|(name, body, _, whole)| (name, body, whole));
    for version in WAIT {
        assert_writes(version, &waits);
        assert_writes(version, &FAILING);
    }
}

#[test]
fn before_it_a_function_is_cut_or_refused() {
    let cut = FUNCTIONS.map(|(name, body, cut, _)| (name, body, cut));
    for version in CUT {
        assert_writes(version, &cut);
        assert_refuses(version, &FAILING);
    }
}
