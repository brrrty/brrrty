//! An `after` handler added while pages render runs once they are written, as in 11ty, which
//! emits the event with the handlers it has by then. Nothing need be registered at load.

use std::fs;
use std::process::{Command, Output};

fn node() -> bool {
    let ok = Command::new("node")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    if !ok {
        eprintln!("skipped: no node on PATH");
    }
    ok
}

/// A site whose `f` filter adds `handler` to `event` the first time a page calls it.
fn site(on: &str, event: &str, handler: &str) -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    let late = format!(
        "let done = false;\nmodule.exports = (c) => (v) => {{\n  if (!done) {{ done = true; c.{on}('{event}', {handler}); }}\n  return v;\n}};\n"
    );
    for (rel, text) in [
        (
            "eleventy.config.js",
            "module.exports = (c) => {\n  c.addFilter('f', require('late')(c));\n  return { dir: { input: 'src' } };\n};\n",
        ),
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        ("src/a.njk", "{{ \"a\" | f }}"),
        ("node_modules/late/index.js", late.as_str()),
    ] {
        let p = t.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
    t
}

fn build(t: &tempfile::TempDir) -> (Output, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .arg("build")
        .env_remove("BRRRTY_NODE")
        .output()
        .expect("run brrrty");
    let out = format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    (o, out)
}

#[test]
fn an_after_handler_added_by_a_page_call_runs() {
    if !node() {
        return;
    }
    for on in ["on", "once"] {
        for event in ["eleventy.after", "afterBuild"] {
            let t = site(
                on,
                event,
                "({ results }) => require('fs').appendFileSync('ran.txt', results.map((r) => r.url + r.content).join())",
            );
            let (o, out) = build(&t);
            assert!(o.status.success(), "{on} {event}: {out}");
            let ran = fs::read_to_string(t.path().join("ran.txt"))
                .unwrap_or_else(|e| panic!("{on} {event}: ran.txt: {e}\n{out}"));
            assert_eq!(ran, "/a/a", "{on} {event}: {out}");
        }
    }
}

#[test]
fn an_after_handler_added_by_a_page_call_that_throws_fails_the_build() {
    if !node() {
        return;
    }
    let t = site(
        "on",
        "eleventy.after",
        "() => { throw new Error('late boom'); }",
    );
    let (o, out) = build(&t);
    assert!(!o.status.success(), "{out}");
    assert!(
        out.contains("eleventy.after handler threw Error: late boom"),
        "{out}"
    );
}
