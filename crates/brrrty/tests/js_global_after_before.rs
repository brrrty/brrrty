//! 11ty calls a function given to `addGlobalData` with the data cascade, after `eleventy.before`,
//! so it reads what that handler made.

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

const MAKE: &str = "c.on('eleventy.before', async () => { fs.mkdirSync('.cache', { recursive: true }); fs.writeFileSync('.cache/made.json', '[\"a\",\"b\"]'); fs.appendFileSync('.cache/runs', 'r'); });";
const READ: &str =
    "c.addGlobalData('made', () => JSON.parse(fs.readFileSync('.cache/made.json', 'utf8')));";

fn has_node() -> bool {
    let ok = Command::new("node")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    if !ok {
        eprintln!("skipped: no node on PATH");
    }
    ok
}

fn site(body: &str) -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    let config = format!(
        "const fs = require('node:fs');\nmodule.exports = (c) => {{\n{body}\n  return {{ dir: {{ input: 'src' }} }};\n}};\n"
    );
    for (rel, text) in [
        ("eleventy.config.js", config.as_str()),
        ("package.json", "{\"type\":\"commonjs\"}"),
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        ("src/index.njk", "{{ made | join(\",\") }}"),
    ] {
        let p = t.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
    t
}

fn brrrty(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(dir)
        .args(args)
        .env_remove("BRRRTY_NODE")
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

fn page(dir: &Path) -> String {
    fs::read_to_string(dir.join("_site/index.html")).unwrap_or_default()
}

#[test]
fn global_data_function_reads_what_the_before_handler_made() {
    if !has_node() {
        return;
    }
    let t = site(&format!("  {MAKE}\n  {READ}"));
    let o = brrrty(t.path(), &["build"]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(page(t.path()), "a,b", "{}", text(&o));
    let runs = fs::read_to_string(t.path().join(".cache/runs")).unwrap();
    assert_eq!(runs, "r", "the handler runs once");
}

#[test]
fn global_data_function_does_not_read_the_last_builds_file() {
    if !has_node() {
        return;
    }
    let t = site(&format!("  {MAKE}\n  {READ}"));
    fs::create_dir_all(t.path().join(".cache")).unwrap();
    fs::write(t.path().join(".cache/made.json"), "[\"old\"]").unwrap();
    let o = brrrty(t.path(), &["build"]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(page(t.path()), "a,b", "{}", text(&o));
}

#[test]
fn a_throwing_before_handler_is_reported_as_the_handler() {
    if !has_node() {
        return;
    }
    let t = site(&format!(
        "  c.on('eleventy.before', () => {{ throw new Error('boom'); }});\n  {READ}"
    ));
    let o = brrrty(t.path(), &["build"]);
    assert!(!o.status.success());
    let out = text(&o);
    assert!(out.contains("eleventy.before handler threw"), "{out}");
    assert!(out.contains("boom"), "{out}");
}

#[test]
fn doctor_runs_no_handler_and_does_not_stop_at_the_missing_file() {
    if !has_node() {
        return;
    }
    let t = site(&format!("  {MAKE}\n  {READ}"));
    let out = text(&brrrty(t.path(), &["doctor"]));
    assert!(!out.contains("ENOENT"), "{out}");
    assert!(!t.path().join(".cache/runs").exists(), "{out}");
}
