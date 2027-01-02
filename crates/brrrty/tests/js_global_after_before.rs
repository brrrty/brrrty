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

/// What the config gave is settled before the handlers run: what they change of it is too late,
/// with a global data function beside it or not.
#[test]
fn a_handler_changes_nothing_the_config_gave() {
    if !has_node() {
        return;
    }
    let before = |does: &str| format!("  c.on('eleventy.before', () => {{ {does} }});\n");
    for function in ["", "  c.addGlobalData('made', () => 'm');\n"] {
        let t = site(&format!(
            "{}{function}",
            before("c.ignores.add('src/skip.njk');")
        ));
        fs::write(t.path().join("src/skip.njk"), "skip").unwrap();
        fs::write(t.path().join("src/index.njk"), "{{ made }}").unwrap();
        let o = brrrty(t.path(), &["build"]);
        assert!(o.status.success(), "{}", text(&o));
        assert!(
            t.path().join("_site/skip/index.html").exists(),
            "{function}"
        );

        let t = site(&format!(
            "  c.ignores.add('src/skip.njk');\n{}{function}",
            before("c.ignores.delete('src/skip.njk');")
        ));
        fs::write(t.path().join("src/skip.njk"), "skip").unwrap();
        fs::write(t.path().join("src/index.njk"), "{{ made }}").unwrap();
        let o = brrrty(t.path(), &["build"]);
        assert!(o.status.success(), "{}", text(&o));
        assert!(
            !t.path().join("_site/skip/index.html").exists(),
            "{function}"
        );

        let t = site(&format!(
            "  const o = {{ v: 1, in: {{ v: 1 }} }};\n  c.addGlobalData('o', o);\n{}{function}",
            before("o.v = 2; o.in.v = 2;")
        ));
        fs::write(t.path().join("src/index.njk"), "{{ o.v }}{{ o.in.v }}").unwrap();
        let o = brrrty(t.path(), &["build"]);
        assert!(o.status.success(), "{}", text(&o));
        assert_eq!(page(t.path()), "11", "{function}");
    }
}

/// The functions' values come after the others were settled: lists keep their contents and order.
#[test]
fn values_of_functions_and_of_the_config_keep_apart() {
    if !has_node() {
        return;
    }
    let t = site(
        "  const list = [[1], [2]];\n  c.addGlobalData('first', list);\n  c.on('eleventy.before', () => { list[1].push(3); });\n  c.addGlobalData('made', () => { const one = ['x']; return { a: one, b: one, c: [one, list[1]] }; });\n  c.addGlobalData('last', [['z']]);\n  c.addFilter('up', (s) => String(s).toUpperCase());",
    );
    fs::write(
        t.path().join("src/index.njk"),
        "{{ made.a | join }}{{ made.b | join }}{{ made.c | join('/') }} {{ last | join | up }} {{ first[0] | join }}",
    )
    .unwrap();
    let o = brrrty(t.path(), &["build"]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(page(t.path()), "xxx/2,3 Z 1", "{}", text(&o));
}

/// A call that Brrrty would lose in the function is named, as one in a handler is.
#[test]
fn a_collection_added_in_a_global_data_function_is_refused() {
    if !has_node() {
        return;
    }
    let t = site(
        "  c.on('eleventy.before', () => {});\n  c.addGlobalData('made', () => { c.addCollection('late', () => []); return 'm'; });",
    );
    fs::write(t.path().join("src/index.njk"), "{{ made }}").unwrap();
    let o = brrrty(t.path(), &["build"]);
    let out = text(&o);
    assert!(!o.status.success(), "{out}");
    assert!(
        out.contains("`addCollection` called in the global data function `made`"),
        "{out}"
    );
}

/// 11ty starts a build with a plugin's wrapper of `write`, then the handlers, then the data.
#[test]
fn a_write_wrapper_starts_before_the_handlers_and_the_global_data() {
    if !has_node() {
        return;
    }
    const WRAP: &str = "  const { Eleventy } = require('@11ty/eleventy');\n  const original = Eleventy.prototype.write;\n  Eleventy.prototype.write = async function () { fs.appendFileSync('order', 'write '); const r = await original.apply(this, arguments); fs.appendFileSync('order', 'written '); return r; };\n";
    const EVENTS: &str = "  c.on('beforeBuild', () => fs.appendFileSync('order', 'beforeBuild '));\n  c.on('eleventy.before', () => fs.appendFileSync('order', 'before '));\n";
    const DATA: &str =
        "  c.addGlobalData('made', () => { fs.appendFileSync('order', 'data '); return 'm'; });\n";
    for (events, expected) in [
        (EVENTS, "write beforeBuild before data written "),
        ("", "write data written "),
    ] {
        let t = site(&format!("{WRAP}{events}{DATA}"));
        let package = t.path().join("node_modules/@11ty/eleventy");
        fs::create_dir_all(package.join("src")).unwrap();
        fs::write(
            package.join("package.json"),
            r#"{"name":"@11ty/eleventy","version":"2.0.1","main":"src/Eleventy.js"}"#,
        )
        .unwrap();
        fs::write(
            package.join("src/Eleventy.js"),
            "class Eleventy { async write() { return this.executeBuild(); } }\nmodule.exports = Eleventy;\nmodule.exports.Eleventy = Eleventy;\n",
        )
        .unwrap();
        fs::write(t.path().join("src/index.njk"), "{{ made }}").unwrap();
        let o = brrrty(t.path(), &["build"]);
        assert!(o.status.success(), "{}", text(&o));
        let order = fs::read_to_string(t.path().join("order")).unwrap();
        assert_eq!(order, expected, "{}", text(&o));
    }
}
