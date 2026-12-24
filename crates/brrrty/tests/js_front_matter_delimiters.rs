//! `setFrontMatterParsingOptions({ delimiters })` in the JS config: front matter is fenced by
//! the config's lines, as gray-matter reads it.

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

fn has_node() -> bool {
    let ok = Command::new("node").arg("--version").output().is_ok();
    if !ok {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node");
        eprintln!("skipped: no node on PATH");
    }
    ok
}

fn site(config: &str, files: &[(&str, &str)]) -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    let rhai = "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n";
    let mut all = vec![("brrrty.config.rhai", rhai), ("eleventy.config.js", config)];
    all.extend_from_slice(files);
    for (rel, body) in all {
        let p = t.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }
    t
}

fn build(dir: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(dir)
        .args(["build", "--input", "src"])
        .env_remove("BRRRTY_NODE")
        .env_remove("SOURCE_DATE_EPOCH")
        .output()
        .expect("run brrrty")
}

fn text(o: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

fn config(delimiters: &str) -> String {
    format!(
        "module.exports = function (c) {{\n  c.setFrontMatterParsingOptions({{ delimiters: {delimiters} }});\n}};\n"
    )
}

#[test]
fn a_page_fenced_by_custom_delimiters_reads_its_front_matter() {
    if !has_node() {
        return;
    }
    let t = site(
        &config("['/*---', '---*/']"),
        &[
            (
                "src/index.html",
                "/*---\ntitle: Hello\n---*/\n<h1>{{ title }}</h1>\n",
            ),
            (
                "src/_includes/l.njk",
                "/*---\ntag: L\n---*/\n[{{ tag }}]{{ content | safe }}",
            ),
            ("src/b.njk", "/*---\nlayout: l.njk\n---*/\n<p>b</p>\n"),
        ],
    );
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "<h1>Hello</h1>\n"
    );
    assert_eq!(
        fs::read_to_string(t.path().join("_site/b/index.html")).unwrap(),
        "[L]<p>b</p>\n"
    );
}

#[test]
fn the_default_fence_is_plain_text_under_custom_delimiters() {
    if !has_node() {
        return;
    }
    let t = site(
        &config("['/*---', '---*/']"),
        &[(
            "src/index.html",
            "---\ntitle: Hello\n---\n<h1>{{ title }}</h1>\n",
        )],
    );
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    // gray-matter finds no front matter: the fence lines are page text, `title` is unset.
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "---\ntitle: Hello\n---\n<h1></h1>\n"
    );
}

#[test]
fn one_delimiter_fences_both_ends() {
    if !has_node() {
        return;
    }
    let t = site(
        &config("'~~~'"),
        &[(
            "src/index.html",
            "~~~\ntitle: Hi\n~~~\n<h1>{{ title }}</h1>\n",
        )],
    );
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "<h1>Hi</h1>\n"
    );
}
