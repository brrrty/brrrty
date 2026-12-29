//! An `eleventy.after` handler that reads what the pages' renders noted would see it in Brrrty's
//! order, not 11ty's, so the build is refused (brrrty#1269).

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

/// Eight pages of a custom extension, whose render is `render`, with `setup` in the config.
fn build(setup: &str, render: &str, extra: &[(&str, &str)]) -> (tempfile::TempDir, Output) {
    let t = tempfile::tempdir().unwrap();
    let config = format!(
        "const fs = require(\"fs\");\nmodule.exports = (c) => {{\n  c.addTemplateFormats(\"tt\");\n  c.addExtension(\"tt\", {{ compile: () => (d) => {{ {render} return \"x\"; }} }});\n  {setup}\n  return {{ dir: {{ input: \"src\" }} }};\n}};\n"
    );
    let mut files = vec![
        ("package.json", r#"{"type":"commonjs"}"#),
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        ("eleventy.config.js", config.as_str()),
    ];
    let pages: Vec<String> = ('a'..='h').map(|p| format!("src/{p}.tt")).collect();
    files.extend(pages.iter().map(|p| (p.as_str(), "text")));
    files.extend_from_slice(extra);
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
    (t, o)
}

fn text(o: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

fn refused(o: &Output, name: &str) {
    let out = text(o);
    assert!(!o.status.success(), "{out}");
    assert!(
        out.contains("eleventy.after handler (eleventy.config.js:")
            && out.contains(&format!(
                "reads `{name}`, which changed while the pages rendered"
            )),
        "{out}"
    );
}

const WRITES_LOG: &str =
    r#"c.on("eleventy.after", () => fs.writeFileSync("_site/log.txt", log.join("|")));"#;

#[test]
fn a_log_of_the_pages_urls_is_refused() {
    if !has_node() {
        return;
    }
    let setup = format!("const log = [];\n  {WRITES_LOG}");
    let (t, o) = build(&setup, "log.push(d.page.url);", &[]);
    refused(&o, "log");
    assert!(!t.path().join("_site/log.txt").exists());
}

#[test]
fn a_log_of_pages_that_read_content_is_refused() {
    if !has_node() {
        return;
    }
    let setup = format!("const log = [];\n  {WRITES_LOG}");
    let render =
        "log.push(d.page.url); for (const p of d.collections.posts || []) p.templateContent;";
    let post = "---\ntags: posts\n---\nhi\n";
    let (_t, o) = build(&setup, render, &[("src/p.md", post), ("src/q.md", post)]);
    refused(&o, "log");
}

#[test]
fn state_reached_by_another_way_is_refused() {
    if !has_node() {
        return;
    }
    // A counter, a list behind a helper, one on the global object and one in a module.
    for (setup, render, name) in [
        (
            r#"c.on("eleventy.after", () => fs.writeFileSync("n", String(count)));"#,
            "count++;",
            "count",
        ),
        (
            r#"const log = []; const dump = () => log.join(); c.on("eleventy.after", () => fs.writeFileSync("n", dump()));"#,
            "log.push(d.page.url);",
            "dump",
        ),
        (
            r#"global.log = []; c.on("eleventy.after", () => fs.writeFileSync("n", global.log.join()));"#,
            "global.log.push(d.page.url);",
            "log",
        ),
        (
            r#"const store = require("./store.js"); c.on("eleventy.after", () => fs.writeFileSync("n", store.all()));"#,
            "require(\"./store.js\").add(d.page.url);",
            "store",
        ),
    ] {
        let setup = format!("let count = 0;\n  {setup}");
        let store = "const seen = new Set();\nexports.add = (u) => seen.add(u);\nexports.all = () => [...seen].join();\n";
        let (_t, o) = build(&setup, render, &[("store.js", store)]);
        refused(&o, name);
    }
}

#[test]
fn a_handler_that_reads_no_state_of_the_renders_runs() {
    if !has_node() {
        return;
    }
    // `log` changes, but only `console` is given it.
    let setup = r#"const log = []; const name = "done"; const kept = [name];
  c.on("eleventy.after", ({ results }) => {
    console.log(log.length);
    fs.writeFileSync("n", kept.join() + results.length);
  });"#;
    let (t, o) = build(setup, "log.push(d.page.url);", &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(fs::read_to_string(t.path().join("n")).unwrap(), "done8");
}

#[test]
fn what_a_collection_notes_is_as_11ty_would() {
    if !has_node() {
        return;
    }
    let setup = r#"const tags = [];
  c.addCollection("every", (api) => { tags.push("made"); return api.getAll(); });
  c.on("eleventy.after", () => fs.writeFileSync("n", tags.join()));"#;
    let (t, o) = build(setup, "", &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(fs::read_to_string(t.path().join("n")).unwrap(), "made");
}
