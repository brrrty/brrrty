//! `addExtension` in the JS config: a custom template format runs its
//! `compile` in Node and writes what the render function returns.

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

fn site(files: &[(&str, &str)]) -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    let rhai = "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n";
    let mut all = vec![("brrrty.config.rhai", rhai)];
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

const SASSLIKE: &str = r#"const path = require("node:path");
module.exports = function (eleventyConfig) {
  eleventyConfig.addTemplateFormats("scss");
  eleventyConfig.addExtension("scss", {
    outputFileExtension: "css",
    compile(content, inputPath) {
      if (path.basename(inputPath).startsWith("_")) return;
      return (data) => `/* ${path.basename(inputPath)} ${data.tone ?? "plain"} */\n${content.toUpperCase()}`;
    },
  });
};
"#;

#[test]
fn compile_makes_a_render_function_and_the_output_extension_is_used() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("eleventy.config.js", SASSLIKE),
        ("src/style.scss", "a { b: c }\n"),
        ("src/theme/dark.scss", "---\ntone: dark\n---\nd { e: f }\n"),
    ]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    let out = t.path().join("_site");
    assert_eq!(
        fs::read_to_string(out.join("style.css")).unwrap(),
        "/* style.scss plain */\nA { B: C }\n"
    );
    assert_eq!(
        fs::read_to_string(out.join("theme/dark.css")).unwrap(),
        "/* dark.scss dark */\nD { E: F }\n"
    );
}

#[test]
fn compile_returning_undefined_skips_the_file() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("eleventy.config.js", SASSLIKE),
        ("src/style.scss", "a { b: c }\n"),
        ("src/_partial.scss", "p { q: r }\n"),
        ("src/index.njk", "home"),
    ]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    let out = t.path().join("_site");
    assert!(out.join("style.css").exists(), "{}", text(&o));
    assert!(!out.join("_partial.css").exists());
    assert!(!out.join("_partial/index.html").exists());
    assert_eq!(fs::read_to_string(out.join("index.html")).unwrap(), "home");
}

#[test]
fn an_async_compile_and_a_layout_build_and_the_default_output_is_html() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (eleventyConfig) {
  eleventyConfig.addTemplateFormats("txt2");
  eleventyConfig.addExtension("txt2", {
    async compile(content) {
      return async (data) => `<p>${content.trim()} / ${data.title}</p>`;
    },
  });
};
"#;
    let t = site(&[
        ("eleventy.config.js", config),
        ("src/_includes/base.njk", "[{{ content | safe }}]"),
        (
            "src/note.txt2",
            "---\ntitle: T\nlayout: base.njk\n---\nhello\n",
        ),
    ]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/note/index.html")).unwrap(),
        "[<p>hello / T</p>]"
    );
}

#[test]
fn an_option_brrrty_does_not_model_is_refused_not_ignored() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (eleventyConfig) {
  eleventyConfig.addTemplateFormats("txt2");
  eleventyConfig.addExtension("txt2", { compile: () => () => "x", useLayouts: false });
};
"#;
    let t = site(&[("eleventy.config.js", config), ("src/a.txt2", "a")]);
    let o = build(t.path());
    assert!(text(&o).contains("useLayouts"), "{}", text(&o));
}
