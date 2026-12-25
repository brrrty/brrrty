//! `setFrontMatterParsingOptions` in the JS config: an option Brrrty can't run is refused by
//! name.

use std::fs;
use std::process::Command;

#[test]
fn a_refused_option_is_named() {
    if Command::new("node").arg("--version").output().is_err() {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node");
        eprintln!("skipped: no node on PATH");
        return;
    }
    for (options, name) in [
        ("{ language: 'json' }", "language"),
        ("{ excerpt: () => {} }", "excerpt` as a function"),
        ("{ excerpt: true, excerpt_alias: ['a'] }", "excerpt_alias"),
        ("{ engines: { toml: () => ({}) } }", "engines.toml"),
    ] {
        let t = tempfile::tempdir().unwrap();
        for (rel, body) in [
            (
                "brrrty.config.rhai",
                "config.set_js_config(\"node\");\n".to_string(),
            ),
            (
                "eleventy.config.js",
                format!(
                    "module.exports = function (c) {{\n  c.setFrontMatterParsingOptions({options});\n}};\n"
                ),
            ),
            ("index.md", "hi\n".to_string()),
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
        assert_eq!(o.status.code(), Some(1), "{options}: {stderr}");
        assert!(
            stderr.contains(&format!("(option `{name}")),
            "{options}: {stderr}"
        );
    }
}
