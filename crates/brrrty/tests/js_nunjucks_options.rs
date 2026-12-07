//! `setNunjucksEnvironmentOptions` in the JS config: `trimBlocks`, `lstripBlocks` and
//! `autoescape` are honored; any other option is refused by name. Expected output follows
//! Nunjucks 3.2.4's `lexer.js`.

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

fn site(config: &str, page: &str) -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    let files = [
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        ("eleventy.config.js", config),
        ("src/_includes/part.njk", "[part]"),
        ("src/a.njk", page),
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

fn out_of(t: &tempfile::TempDir) -> String {
    fs::read_to_string(t.path().join("_site/a/index.html")).unwrap()
}

#[test]
fn trim_blocks_swallows_the_newline_after_a_block_tag() {
    if !has_node() {
        return;
    }
    let t = site(
        "module.exports = function (c) { c.setNunjucksEnvironmentOptions({ trimBlocks: true }); };\n",
        "{% if true %}\nhello\n{% endif %}\nend\n",
    );
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(out_of(&t), "hello\nend\n");
}

#[test]
fn without_the_option_the_newlines_stay() {
    if !has_node() {
        return;
    }
    let t = site(
        "module.exports = function (c) {};\n",
        "{% if true %}\nhello\n{% endif %}\nend\n",
    );
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(out_of(&t), "\nhello\n\nend\n");
}

// Only a block tag's end trims: a variable's does not, and a CRLF counts as one newline.
#[test]
fn trim_blocks_leaves_variables_alone_and_takes_a_crlf() {
    if !has_node() {
        return;
    }
    let t = site(
        "module.exports = function (c) { c.setNunjucksEnvironmentOptions({ trimBlocks: true }); };\n",
        "{{ 'a' }}\n{% if true %}\r\nb\n{% endif %}x\n",
    );
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(out_of(&t), "a\nb\nx\n");
}

#[test]
fn lstrip_blocks_strips_indentation_before_a_block_tag() {
    if !has_node() {
        return;
    }
    let t = site(
        "module.exports = function (c) { c.setNunjucksEnvironmentOptions({ lstripBlocks: true }); };\n",
        "a\n  {% if true %}\nb\n\t{% endif %}\nx {% if true %}y{% endif %}\n",
    );
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(out_of(&t), "a\n\nb\n\nx y\n");
}

#[test]
fn autoescape_false_turns_escaping_off() {
    if !has_node() {
        return;
    }
    let t = site(
        "module.exports = function (c) { c.setNunjucksEnvironmentOptions({ autoescape: false }); };\n",
        "{{ '<b>' }}\n",
    );
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(out_of(&t), "<b>\n");
}

#[test]
fn another_option_is_refused_by_name() {
    if !has_node() {
        return;
    }
    let t = site(
        "module.exports = function (c) { c.setNunjucksEnvironmentOptions({ trimBlocks: true, throwOnUndefined: true }); };\n",
        "hi\n",
    );
    let o = build(t.path());
    assert!(!o.status.success());
    let out = text(&o);
    assert!(
        out.contains("setNunjucksEnvironmentOptions (option `throwOnUndefined`)"),
        "{out}"
    );
    assert!(!out.contains("`trimBlocks`"), "{out}");
}
