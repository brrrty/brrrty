//! Node answers the steps of a page with computed data in the turn it reads them, as it does a
//! filter's call: a site has several of them per page, and each one that waits costs a chain of
//! promises (#1186).

use std::fs;
use std::process::Command;

fn has_node() -> bool {
    let has = Command::new("node")
        .args([
            "-p",
            "typeof require('node:module').registerHooks === 'function'",
        ])
        .output()
        .is_ok_and(|o| o.stdout.starts_with(b"true"));
    if !has {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node 22.15");
        eprintln!("skipped: no Node with module hooks on PATH");
    }
    has
}

/// Build twelve pages whose folder has `computed` as its `eleventyComputed`, check what they say,
/// and give the trace.
fn build(computed: &str) -> String {
    let t = tempfile::tempdir().unwrap();
    let write = |rel: &str, body: &str| {
        let path = t.path().join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, body).unwrap();
    };
    write("eleventy.config.js", "module.exports = () => {};\n");
    write("brrrty.config.rhai", "config.set_js_config(\"node\");\n");
    write(
        "posts/posts.11tydata.js",
        &format!("module.exports = {{ eleventyComputed: {computed} }};\n"),
    );
    for n in 0..12 {
        write(
            &format!("posts/p{n}.md"),
            &format!("---\nsummary: page {n}\n---\n{{{{ label }}}} / {{{{ loud }}}}\n"),
        );
    }
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .args(["build", "--js-data", "node"])
        .env("XDG_CACHE_HOME", t.path().join(".cache-home"))
        .env("BRRRTY_JS_TRACE", "1")
        .env_remove("BRRRTY_NODE")
        .output()
        .expect("run brrrty");
    let err = String::from_utf8_lossy(&o.stderr).into_owned();
    assert!(o.status.success(), "{err}");
    for n in 0..12 {
        let page = fs::read_to_string(t.path().join(format!("_site/posts/p{n}/index.html")));
        assert_eq!(page.unwrap(), format!("<p>page {n}! / PAGE {n}!</p>\n"));
    }
    err
}

/// The counts of the trace's line: answered at once, and waited.
fn steps(err: &str) -> (usize, usize) {
    let line = err
        .lines()
        .find(|l| l.contains("steps of pages with computed data"))
        .unwrap_or_else(|| panic!("no count of page steps in:\n{err}"));
    let mut n = line.split_whitespace().filter_map(|w| w.parse().ok());
    (n.next().unwrap(), n.next().unwrap())
}

#[test]
fn page_steps_are_answered_at_once() {
    if !has_node() {
        return;
    }
    let err = build("{ label: (d) => `${d.summary}!`, loud: (d) => d.label.toUpperCase() }");
    let (at_once, waited) = steps(&err);
    assert_eq!(waited, 0, "{err}");
    assert!(at_once >= 36, "{err}");
}

#[test]
fn a_function_that_returns_a_promise_is_still_waited_for() {
    if !has_node() {
        return;
    }
    build(
        "{ label: async (d) => { await null; return `${d.summary}!`; }, \
           loud: (d) => d.label.toUpperCase() }",
    );
}
