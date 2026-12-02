//! `setFrontMatterParsingOptions({ engines: { yaml } })` in the JS config: a page's YAML front
//! matter is parsed by the config's function, in Node.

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

const CONFIG: &str = r#"module.exports = function (c) {
  c.setFrontMatterParsingOptions({ engines: { yaml: { parse: (s) => JSON.parse(s.replace(/\\\|/g, "|")) } } });
};
"#;

#[test]
fn a_custom_yaml_parse_reads_page_and_layout_front_matter() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("eleventy.config.js", CONFIG),
        (
            "src/_includes/l.njk",
            "---\n{\"tag\":\"L\\|x\"}\n---\n[{{ tag }}]{{ content | safe }}",
        ),
        (
            "src/a.njk",
            "---\n{\"title\":\"a\\|b\",\"layout\":\"l.njk\"}\n---\n<p>{{ title }}</p>\n",
        ),
    ]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/a/index.html")).unwrap(),
        "[L|x]<p>a|b</p>\n"
    );
}

#[test]
fn a_throwing_yaml_parse_names_the_page() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("eleventy.config.js", CONFIG),
        ("src/a.njk", "---\ntitle: not json\n---\nx\n"),
    ]);
    let o = build(t.path());
    assert!(!o.status.success());
    assert!(text(&o).contains("a.njk"), "{}", text(&o));
}

#[test]
fn the_yaml_parse_gets_the_raw_block_and_the_options_with_file_path() {
    if !has_node() {
        return;
    }
    // gray-matter passes `file.matter` untouched (the opener's newline first, comment lines
    // and spaces kept) and the options 11ty sets `filePath` on.
    let config = r#"module.exports = function (c) {
  c.setFrontMatterParsingOptions({ engines: { yaml: (s, o) => ({ raw: JSON.stringify(s), fp: o.filePath }) } });
};
"#;
    let t = site(&[
        ("eleventy.config.js", config),
        (
            "src/a.njk",
            "---\n# note\n  a: 1  \n---\n{{ raw | safe }}|{{ fp }}",
        ),
        ("src/b.njk", "---yaml\n---\n{{ raw }}|{{ fp }}|done"),
        // A plain opener's trailing spaces are part of the text; a language opener's are not.
        ("src/c.njk", "---   \na: 1\n---\n{{ raw | safe }}"),
        ("src/d.njk", "---yaml  \na: 1\n---\n{{ raw | safe }}"),
    ]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/a/index.html")).unwrap(),
        "\"\\n# note\\n  a: 1  \"|./src/a.njk"
    );
    // A blank block is `{}` without a call.
    assert_eq!(
        fs::read_to_string(t.path().join("_site/b/index.html")).unwrap(),
        "||done"
    );
    assert_eq!(
        fs::read_to_string(t.path().join("_site/c/index.html")).unwrap(),
        "\"   \\na: 1\""
    );
    assert_eq!(
        fs::read_to_string(t.path().join("_site/d/index.html")).unwrap(),
        "\"\\na: 1\""
    );
}

#[test]
fn a_custom_extension_page_reads_its_front_matter_with_the_yaml_engine() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (c) {
  c.setFrontMatterParsingOptions({ engines: { yaml: (s, o) => ({ raw: JSON.stringify(s), extra: "E" }) } });
  c.addTemplateFormats("foo");
  c.addExtension("foo", { compile: (content) => async (data) => `${content.trim()}|${data.extra}|${data.raw}` });
};
"#;
    let t = site(&[
        ("eleventy.config.js", config),
        ("src/c.foo", "---\na: 1\n---\nbody"),
    ]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/c/index.html")).unwrap(),
        "body|E|\"\\na: 1\""
    );
}

#[test]
fn the_yaml_parse_is_called_as_a_method_with_gray_matters_options() {
    if !has_node() {
        return;
    }
    // gray-matter calls `engine.parse(str, opts)`: `this` is the engine object and `opts` is
    // its `defaults(options)`, so `delimiters` is there beside `filePath`.
    let config = r#"module.exports = function (c) {
  c.setFrontMatterParsingOptions({ engines: { yaml: { tag: "T", parse(s, o) { return { who: this && this.tag, delim: o.delimiters && o.delimiters[0] }; } } } });
};
"#;
    let t = site(&[
        ("eleventy.config.js", config),
        ("src/a.njk", "---\na: 1\n---\n{{ who }}|{{ delim }}"),
    ]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/a/index.html")).unwrap(),
        "T|---"
    );
}

#[test]
fn the_yaml_engine_sees_11tys_and_gray_matters_default_engines() {
    if !has_node() {
        return;
    }
    let t = site(&[
        (
            "eleventy.config.js",
            "module.exports = function (c) {\n  c.setFrontMatterParsingOptions({ engines: { yaml(s, o) { return { e: Object.keys(o.engines).sort().join(\",\") }; } } });\n};\n",
        ),
        ("src/a.njk", "---\na: 1\n---\n{{ e }}"),
    ]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/a/index.html")).unwrap(),
        "javascript,jsLegacy,json,node,yaml"
    );
}

fn engines_page(config_engines: &str, template: &str) -> String {
    let t = site(&[
        (
            "eleventy.config.js",
            &format!(
                "module.exports = function (c) {{\n  c.setFrontMatterParsingOptions({{ engines: {{ {config_engines} }} }});\n}};\n"
            ),
        ),
        ("src/a.njk", &format!("---\na: 1\n---\n{template}")),
    ]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    fs::read_to_string(t.path().join("_site/a/index.html")).unwrap()
}

#[test]
fn the_default_engines_keep_11tys_and_gray_matters_key_order() {
    if !has_node() {
        return;
    }
    let y = "yaml(s, o) { return { e: Object.keys(o.engines).join(\",\") }; }";
    assert_eq!(
        engines_page(y, "{{ e }}"),
        "yaml,json,javascript,jsLegacy,node"
    );
    let y =
        "yaml(s, o) { return { e: Object.keys(o.engines).join(\",\") }; }, toml() { return {}; }";
    assert_eq!(
        engines_page(y, "{{ e }}"),
        "yaml,json,javascript,jsLegacy,node,toml"
    );
}

#[test]
fn the_json_engine_stringifies_like_gray_matter() {
    if !has_node() {
        return;
    }
    let y = "yaml(s, o) { return { j: o.engines.json.stringify({ a: 1 }) }; }";
    assert_eq!(engines_page(y, "{{ j | safe }}"), "{\n  \"a\": 1\n}");
}
