//! `setFrontMatterParsingOptions` in the JS config: what Brrrty can't do as 11ty does is refused,
//! by name and once, never dropped.

use std::fs;
use std::process::{Command, Output};

fn has_node() -> bool {
    let ok = Command::new("node").arg("--version").output().is_ok();
    if !ok {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node");
        eprintln!("skipped: no node on PATH");
    }
    ok
}

/// Builds a one-page site whose config makes these calls, one per line from line 2.
fn build(calls: &[&str], page: &str) -> Output {
    let t = tempfile::tempdir().unwrap();
    let calls: String = calls
        .iter()
        .map(|c| format!("  c.setFrontMatterParsingOptions({c});\n"))
        .collect();
    for (rel, body) in [
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\n".to_string(),
        ),
        (
            "eleventy.config.js",
            format!("module.exports = function (c) {{\n{calls}}};\n"),
        ),
        ("index.md", page.to_string()),
    ] {
        fs::write(t.path().join(rel), body).unwrap();
    }
    Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .arg("build")
        .env_remove("BRRRTY_NODE")
        .output()
        .expect("run brrrty")
}

/// The refusals in `o`, each whole: where, and what.
fn refusals(o: &Output) -> Vec<String> {
    let stderr = String::from_utf8_lossy(&o.stderr);
    assert_eq!(o.status.code(), Some(1), "{stderr}");
    stderr
        .lines()
        .filter_map(|l| l.split_once(" is not supported by Brrrty yet, so it was skipped"))
        .map(|(l, _)| l[l.find("eleventy.config.js:").expect("a place")..].to_string())
        .collect()
}

#[test]
fn a_refused_option_is_named() {
    if !has_node() {
        return;
    }
    for (options, what) in [
        ("{ language: 'json' }", "option `language`"),
        ("{ excerpt: () => {} }", "option `excerpt` as a function"),
        (
            "{ excerpt: true, excerpt_alias: ['a'] }",
            "option `excerpt_alias`",
        ),
        ("{ engines: { toml: () => ({}) } }", "option `engines.toml`"),
        ("{ engines: { yaml: 5 } }", "option `engines.yaml`"),
    ] {
        let found = refusals(&build(&[options], "hi\n"));
        assert_eq!(
            found,
            [format!(
                "eleventy.config.js:2: eleventyConfig.setFrontMatterParsingOptions ({what})"
            )],
            "{options}"
        );
    }
}

/// Later calls merge into the refused one: it is still one refusal, at the call that made it.
#[test]
fn a_refused_option_is_reported_once() {
    if !has_node() {
        return;
    }
    let found = refusals(&build(
        &[
            "{ language: 'json' }",
            "{ excerpt: true }",
            "{ engines: { toml: () => ({}) } }",
        ],
        "hi\n",
    ));
    assert_eq!(
        found,
        [
            "eleventy.config.js:2: eleventyConfig.setFrontMatterParsingOptions (option `language`)",
            "eleventy.config.js:4: eleventyConfig.setFrontMatterParsingOptions (option `engines.toml`)",
        ]
    );
}

/// An excerpt that can't be set, or a separator that can't be converted, refuses the page.
#[test]
fn an_excerpt_brrrty_cant_apply_refuses_the_page() {
    if !has_node() {
        return;
    }
    for (alias, front, why) in [
        // JavaScript sets a property on the list or the date.
        ("a.b", "a: [1, 2]", "`excerpt_alias` `a.b` can't be set"),
        ("a.b", "a: 2026-01-02", "`excerpt_alias` `a.b` can't be set"),
        // A list with holes.
        ("a[3]", "a: [1]", "`excerpt_alias` `a[3]` can't be set"),
        ("a[3]", "b: 1", "`excerpt_alias` `a[3]` can't be set"),
        // lodash's `set` stops at these names.
        (
            "a.constructor",
            "b: 1",
            "`excerpt_alias` `a.constructor` can't be set",
        ),
        (
            "ex",
            "excerpt_separator: 2026-01-02",
            "`excerpt_separator` can't be read as text",
        ),
    ] {
        let o = build(
            &[&format!("{{ excerpt: true, excerpt_alias: '{alias}' }}")],
            &format!("---\n{front}\n---\nIn\n---\nrest\n"),
        );
        let stderr = String::from_utf8_lossy(&o.stderr);
        assert_eq!(o.status.code(), Some(1), "{alias}, {front}: {stderr}");
        assert!(stderr.contains(why), "{alias}, {front}: {stderr}");
        assert!(stderr.contains("index.md"), "{alias}, {front}: {stderr}");
    }
}

/// 11ty sets the excerpt in the object itself, so every YAML alias of that object has it.
#[test]
fn an_excerpt_set_in_a_shared_map_shows_under_every_name() {
    if !has_node() {
        return;
    }
    for (alias, front, show) in [
        ("meta.ex", "meta: &m\n  k: 1\nnested: *m", "nested.ex"),
        ("nested.ex", "meta: &m\n  k: 1\nnested: *m", "meta.ex"),
        // The map is shared because the one holding it is.
        ("a.b.ex", "a: &a\n  b: {}\nc: *a", "c.b.ex"),
        // The same map at two depths.
        ("a.ex", "a: &a {}\nb: [{ c: *a }]", "b[0].c.ex"),
        // lodash makes the missing map inside the shared one.
        ("a.new.ex", "a: &a {}\nb: *a", "b.new.ex"),
        ("a[0]", "a: &a []\nb: *a", "b[0]"),
    ] {
        let t = tempfile::tempdir().unwrap();
        let config = format!(
            "module.exports = function (c) {{\n  c.setFrontMatterParsingOptions({{ excerpt: true, excerpt_alias: '{alias}' }});\n}};\n"
        );
        let page = format!("---\n{front}\n---\nin\n---\nout [{{{{ {show} }}}}]\n");
        for (rel, body) in [
            (
                "brrrty.config.rhai",
                "config.set_js_config(\"node\");\n".to_string(),
            ),
            ("eleventy.config.js", config),
            ("a.md", page),
        ] {
            fs::write(t.path().join(rel), body).unwrap();
        }
        let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
            .current_dir(t.path())
            .arg("build")
            .env_remove("BRRRTY_NODE")
            .output()
            .expect("run brrrty");
        let stderr = String::from_utf8_lossy(&o.stderr);
        assert_eq!(o.status.code(), Some(0), "{alias}: {stderr}");
        let html = fs::read_to_string(t.path().join("_site/a/index.html")).unwrap();
        assert_eq!(html, "<p>in\nout [in\n]</p>\n", "{alias}");
    }
}
