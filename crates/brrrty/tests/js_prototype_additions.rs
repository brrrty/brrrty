//! A function that adds to a built-in prototype while pages render (dart-sass
//! does on its first compile): allowed where no template can tell.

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

/// A site whose `scss` render function runs `patch` the first time it's
/// called, with a page that calls a filter on a data file's value.
fn site(patch: &str, files: &[(&str, &str)]) -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    let config = format!(
        r#"let done = false;
module.exports = function (eleventyConfig) {{
  eleventyConfig.addFilter("up", (s) => String(s).toUpperCase());
  eleventyConfig.addTemplateFormats("scss");
  eleventyConfig.addExtension("scss", {{
    outputFileExtension: "css",
    compile(content) {{
      return () => {{
        if (!done) {{
          done = true;
          {patch}
        }}
        return content.toUpperCase();
      }};
    }},
  }});
}};
"#
    );
    let rhai = "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n";
    let mut all = vec![
        ("brrrty.config.rhai", rhai),
        ("eleventy.config.js", config.as_str()),
        ("src/_data/word.js", "module.exports = { a: \"hi\" };\n"),
        ("src/style.scss", "a { b: c }\n"),
    ];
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

/// What dart-sass does: a member nothing enumerates, set again later, and
/// (compiled by dart2js) a `Function.prototype.call$0` it assigns.
const HIDDEN: &str = r#"Function.prototype.call$0 = function () { return this(); };
          Object.defineProperty(Object.prototype, "___dispatch_record", { value: 1, enumerable: false, writable: true, configurable: true });
          Object.prototype.___dispatch_record = 2;
          Object.defineProperty(Array.prototype, "lastItem", { value: function () { return this[this.length - 1]; }, enumerable: false, writable: true, configurable: true });"#;

const PAGE: &str = "---\n---\n{{ word.a | up }}";

#[test]
fn an_addition_no_template_names_is_allowed() {
    if !has_node() {
        return;
    }
    let t = site(HIDDEN, &[("src/index.njk", PAGE)]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    let out = t.path().join("_site");
    assert_eq!(fs::read_to_string(out.join("index.html")).unwrap(), "HI");
    assert_eq!(
        fs::read_to_string(out.join("style.css")).unwrap(),
        "A { B: C }\n"
    );
}

fn refused(patch: &str, files: &[(&str, &str)], expected: &[&str]) {
    let t = site(patch, files);
    let o = build(t.path());
    let all = text(&o).replace("\n  │ ", " ");
    assert!(!o.status.success(), "{all}");
    let joined = all.split_whitespace().collect::<Vec<_>>().join(" ");
    for part in expected {
        assert!(joined.contains(part), "no {part:?} in: {joined}");
    }
}

#[test]
fn an_addition_a_template_names_is_refused() {
    if !has_node() {
        return;
    }
    refused(
        HIDDEN,
        &[
            ("src/index.njk", PAGE),
            ("src/last.njk", "---\n---\n{{ [1, 2].lastItem() }}"),
        ],
        &["Array.prototype.lastItem", "last.njk"],
    );
}

#[test]
fn an_addition_a_virtual_template_names_is_refused() {
    if !has_node() {
        return;
    }
    let t = site(HIDDEN, &[("src/index.njk", PAGE)]);
    let config = t.path().join("eleventy.config.js");
    let text = fs::read_to_string(&config).unwrap().replace(
        "eleventyConfig.addTemplateFormats",
        "eleventyConfig.addTemplate(\"v.njk\", \"{{ [1].lastItem() }}\");\n  eleventyConfig.addTemplateFormats",
    );
    fs::write(config, text).unwrap();
    let o = build(t.path());
    let all = self::text(&o);
    assert!(!o.status.success(), "{all}");
    assert!(all.contains("virtual"), "{all}");
}

#[test]
fn an_enumerable_addition_is_refused() {
    if !has_node() {
        return;
    }
    refused(
        "Array.prototype.extra = 1;",
        &[("src/index.njk", PAGE)],
        &["built-in prototypes", "Array.prototype.extra"],
    );
}

#[test]
fn a_replaced_built_in_is_refused() {
    if !has_node() {
        return;
    }
    refused(
        "const map = Array.prototype.map; Object.defineProperty(Array.prototype, \"map\", { value: function (f) { return map.call(this, f); } });",
        &[("src/index.njk", PAGE)],
        &["built-in prototypes", "Array.prototype.map"],
    );
}
