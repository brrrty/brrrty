//! `setFrontMatterParsingOptions({ excerpt: true, excerpt_separator, excerpt_alias })` in the
//! JS config, as gray-matter does it (the Rhai `set_front_matter_excerpt` has the same effect).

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

fn site(config: &str) -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    let files = [
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        ("eleventy.config.js", config),
        (
            "src/a.md",
            "---\ntitle: A\n---\nIntro text\n<!-- excerpt -->\nBody\n",
        ),
        (
            "src/index.njk",
            "{% for i in collections.all %}{% if i.data.excerpt %}[{{ i.data.excerpt }}]{% endif %}{% endfor %}\n",
        ),
    ];
    for (rel, body) in files {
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

#[test]
fn excerpt_options_set_the_alias_and_strip_the_separator() {
    if !has_node() {
        return;
    }
    let t = site(
        "module.exports = function (c) { c.setFrontMatterParsingOptions({ excerpt: true, excerpt_separator: '<!-- excerpt -->', excerpt_alias: 'excerpt' }); };\n",
    );
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/a/index.html")).unwrap(),
        "<p>Intro text\nBody</p>\n"
    );
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "[Intro text\n]\n"
    );
}

#[test]
fn an_excerpt_function_is_still_refused() {
    if !has_node() {
        return;
    }
    let t = site(
        "module.exports = function (c) { c.setFrontMatterParsingOptions({ excerpt: (file) => { file.excerpt = 'x'; } }); };\n",
    );
    let o = build(t.path());
    assert!(
        text(&o).contains("setFrontMatterParsingOptions"),
        "{}",
        text(&o)
    );
}
