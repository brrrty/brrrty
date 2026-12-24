//! A config filter that changes a collection after it returned (in a timer, or a promise nothing
//! waits for) ends the build with a refusal that says so. The worker may give the filter frozen
//! values, where such a write throws outside any call: Node must not end over it.

use std::fs;
use std::process::Command;

fn has_node() -> bool {
    let ok = Command::new("node").arg("--version").output().is_ok();
    if !ok {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node");
        eprintln!("skipped: no node on PATH");
    }
    ok
}

/// What building three posts prints, and whether it passed, where the layout runs the
/// collection through a filter with this body (`l` is the collection).
fn build(before: &str, filter: &str) -> (bool, String) {
    let t = tempfile::tempdir().unwrap();
    let config = format!(
        "export default function (c) {{\n  {before}\n  c.addFilter(\"f\", {filter});\n  return {{ dir: {{ input: \"src\" }} }};\n}}\n"
    );
    let mut files = vec![
        ("eleventy.config.js".to_string(), config),
        (
            "package.json".to_string(),
            r#"{"type":"module"}"#.to_string(),
        ),
        (
            "brrrty.config.rhai".to_string(),
            "config.set_js_config(\"node\");\n".to_string(),
        ),
        (
            "src/_includes/l.njk".to_string(),
            "{{ collections.post | f }}{{ content | safe }}".to_string(),
        ),
    ];
    for i in 0..3 {
        files.push((
            format!("src/p{i}.md"),
            format!("---\ntags: post\nlayout: l.njk\n---\np{i}\n"),
        ));
    }
    for (rel, body) in files {
        let p = t.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .arg("build")
        .env_remove("BRRRTY_NODE")
        .output()
        .expect("run brrrty");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    (o.status.success(), text)
}

const LATE: &str = "changes the data it was given after it returns";

fn refused_cleanly(before: &str, filter: &str, why: &str) {
    let (ok, out) = build(before, filter);
    assert!(!ok, "{filter}: built\n{out}");
    assert!(out.contains(why), "{filter}:\n{out}");
    for bad in ["js-worker-failed", "TypeError", "bug in Brrrty"] {
        assert!(!out.contains(bad), "{filter}: `{bad}` in\n{out}");
    }
}

#[test]
fn a_write_in_a_timer_is_refused_and_node_goes_on() {
    if !has_node() {
        return;
    }
    refused_cleanly(
        "",
        "(l) => { setTimeout(() => { l[0].url = \"changed\"; }, 0); return l[0].url; }",
        LATE,
    );
}

#[test]
fn a_write_in_a_promise_nothing_waits_for_is_refused_and_node_goes_on() {
    if !has_node() {
        return;
    }
    refused_cleanly(
        "",
        "(l) => { Promise.resolve().then(() => { l[0].url = \"changed\"; }); return l[0].url; }",
        LATE,
    );
}

/// The write throws before the timer settles what the call waits for: the call must not wait on.
#[test]
fn a_write_in_a_timer_the_call_waits_for_is_refused() {
    if !has_node() {
        return;
    }
    refused_cleanly(
        "",
        "async (l) => { await new Promise((done) => setTimeout(() => { l[0].url = \"changed\"; done(); }, 0)); return l[0].url; }",
        "changes the data it is given",
    );
}

/// The site's own handler doesn't run for an error only the frozen values cause.
#[test]
fn the_sites_own_handler_never_sees_the_frozen_values_error() {
    if !has_node() {
        return;
    }
    refused_cleanly(
        "process.on(\"uncaughtException\", (e) => { console.error(String(e)); process.exit(3); });",
        "(l) => { setTimeout(() => { l[0].url = \"changed\"; }, 0); return l[0].url; }",
        LATE,
    );
}

/// Nor does its handler for a promise nothing waits for.
#[test]
fn the_sites_own_rejection_handler_never_sees_it_either() {
    if !has_node() {
        return;
    }
    refused_cleanly(
        "process.on(\"unhandledRejection\", () => process.exit(3));",
        "(l) => { Promise.resolve().then(() => { l[0].url = \"changed\"; }); return l[0].url; }",
        LATE,
    );
}

/// An error of the site's own outside a call still ends Node, as it ends 11ty.
#[test]
fn an_error_of_the_sites_own_in_a_timer_still_fails_the_build() {
    if !has_node() {
        return;
    }
    let (ok, out) = build(
        "",
        "async (l) => { setTimeout(() => { throw new Error(\"own mistake\"); }, 0); await new Promise((r) => setTimeout(r, 300)); return l.length; }",
    );
    assert!(!ok, "built\n{out}");
    assert!(out.contains("own mistake"), "{out}");
}
