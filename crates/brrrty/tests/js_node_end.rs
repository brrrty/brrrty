//! Once Node has run all the site's code, Brrrty doesn't wait for the system to take its memory back,
//! tens of milliseconds at the end of every build (brrrty#1337). What the site's code does as Node
//! ends is still done, and shown, by the time Brrrty has ended.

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

const LEFT: &str = "note: Node was done, and wasn't waited for";

/// A site whose config has `code` before its function and `config` in it: what the build printed with
/// the trace on, and what `ended.txt` holds right after.
fn build(code: &str, config: &str, env: &[(&str, &str)]) -> (String, String) {
    let t = tempfile::tempdir().unwrap();
    let config = format!(
        "const fs = require(\"node:fs\");\n{code}\nmodule.exports = (c) => {{\n{config}\n  return {{ dir: {{ input: \"src\" }} }};\n}};\n"
    );
    for (rel, body) in [
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        ("eleventy.config.js", config.as_str()),
        ("package.json", "{\"type\":\"commonjs\"}"),
        ("src/a.md", "{{ \"x\" | up }}\n"),
    ] {
        let p = t.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }
    let out = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .args(["build", "--no-order-check"])
        .env_remove("BRRRTY_NODE")
        .env_remove("NODE_OPTIONS")
        .env_remove("NODE_V8_COVERAGE")
        .env("BRRRTY_JS_TRACE", "1")
        .envs(env.iter().copied())
        .output()
        .expect("run brrrty");
    let err = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(out.status.success(), "{err}");
    let page = fs::read_to_string(t.path().join("_site/a/index.html")).unwrap();
    assert_eq!(page, "<p>X</p>\n");
    let ended = fs::read_to_string(t.path().join("ended.txt")).unwrap_or_default();
    (err, ended)
}

const FILTER: &str = "  c.addFilter(\"up\", (s) => s.toUpperCase());";
/// Its last words don't end their line.
const AT_EXIT: &str = "process.on(\"exit\", () => { fs.writeFileSync(\"ended.txt\", \"yes\"); process.stderr.write(\"one more line\\nand then some\"); });";

#[test]
#[cfg(unix)]
fn the_end_of_node_isnt_waited_for() {
    if !has_node() {
        return;
    }
    let (err, ended) = build(AT_EXIT, FILTER, &[]);
    assert!(err.contains(LEFT), "{err}");
    assert_eq!(ended, "yes");
    assert!(err.contains("one more line\nand then some"), "{err}");
    assert!(!err.contains('\u{1e}'), "{err}");
}

/// The handlers run once the pages are written, and Node ends after them.
#[test]
#[cfg(unix)]
fn nor_after_the_after_handlers() {
    if !has_node() {
        return;
    }
    let after = "  c.on(\"eleventy.after\", () => { setTimeout(() => fs.writeFileSync(\"ended.txt\", \"later\"), 30); });";
    let (err, ended) = build("", &format!("{FILTER}\n{after}"), &[]);
    assert!(err.contains(LEFT), "{err}");
    assert_eq!(ended, "later");
}

/// What a thread of the site's has loaded isn't known, and Node writes a profile as it ends.
#[test]
fn it_is_where_something_may_be_left_to_do() {
    if !has_node() {
        return;
    }
    let thread =
        "const { Worker } = require(\"node:worker_threads\");\nnew Worker(\"0\", { eval: true });";
    let (err, ended) = build(&format!("{thread}\n{AT_EXIT}"), FILTER, &[]);
    assert!(!err.contains(LEFT), "{err}");
    assert_eq!(ended, "yes");
    let (err, _) = build("", FILTER, &[("NODE_OPTIONS", "--trace-exit")]);
    assert!(!err.contains(LEFT), "{err}");
}
