//! `pagination.before`: a function in `---js` front matter that builds the list 11ty paginates.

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
    for (rel, body) in files {
        let p = t.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }
    t
}

fn build(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(dir)
        .args(["build", "--input", "src"])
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

const PAGE: &str = "---\nredirect_from: [/old-a, /older-a]\n---\na\n";
const REDIRECTS: &str = r#"---js
{
  pagination: {
    data: "collections.all", size: 1, alias: "redirect",
    before: function (data) {
      const out = [];
      for (const p of data) for (const f of (p.data.redirect_from || [])) out.push({ to: p.url, from: f });
      return out;
    },
    addAllPagesToCollections: false,
  },
  permalink: "{{ redirect.from }}/index.html",
  eleventyExcludeFromCollections: true,
}
---
to={{ redirect.to }}
"#;

#[test]
fn before_builds_the_list_that_is_paginated() {
    if !has_node() {
        return;
    }
    let t = site(&[("src/a.md", PAGE), ("src/r.html", REDIRECTS)]);
    let o = build(t.path(), &["--js-data=node"]);
    assert!(o.status.success(), "{}", text(&o));
    for dir in ["old-a", "older-a"] {
        let got = fs::read_to_string(t.path().join(format!("_site/{dir}/index.html"))).unwrap();
        assert_eq!(got.trim(), "to=/a/");
    }
    assert!(!t.path().join("_site/index.html").exists());
}

const THIS_CONFIG: &str = r#"module.exports = function (c) {
  c.addFilter("keepLang", function (list, lang) {
    return list.filter((e) => e.lang === (lang || this.page.lang));
  });
  c.addFilter("seeThis", function () {
    return `page=${typeof this.page} eleventy=${typeof this.eleventy} ctx=${typeof this.ctx} sibling=${typeof this.keepLang}`;
  });
  c.addShortcode("greet", (n) => `hi ${n}`);
  c.addPairedShortcode("wrap", (body, t) => `<${t}>${body}</${t}>`);
  c.addNunjucksFilter("njkOnly", (v) => v);
  c.addLiquidFilter("liquidOnly", (v) => v);
  c.addAsyncFilter("later", async (v) => v);
  c.addGlobalData("rows", [{ n: "a", lang: "en" }, { n: "b", lang: "fr" }, { n: "c", lang: "en" }]);
  return { dir: { input: "src" } };
};
"#;

fn paginated(before: &str) -> String {
    format!(
        "---js\n{{\n  pagination: {{ data: \"rows\", size: 10, alias: \"out\", before: function (list) {{\n{before}\n  }} }},\n  permalink: \"call.txt\",\n}}\n---\n{{% for f in out %}}{{{{ f | safe }}}}\n{{% endfor %}}"
    )
}

fn with_config(page: &str) -> (tempfile::TempDir, Output) {
    let t = site(&[
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        ("eleventy.config.js", THIS_CONFIG),
        ("src/call.njk", page),
    ]);
    let o = build(t.path(), &[]);
    (t, o)
}

/// Probed on 11ty 3.1.8 and 2.0.1: `this` holds the filters and shortcodes every
/// language has, with no `page`, `eleventy` or `ctx`.
#[test]
fn this_in_before_is_11tys_javascript_functions() {
    if !has_node() {
        return;
    }
    let (t, o) = with_config(&paginated(
        r#"let failed = "no";
      try { this.keepLang(list); } catch (e) { failed = e.constructor.name; }
      return [
        this.keepLang(list, "en").map((e) => e.n).join(""),
        failed,
        this.seeThis(),
        this.greet("x"),
        this.wrap("body", "b"),
        this.url("/a/"),
        this.slugify("A b"),
        ["page", "eleventy", "ctx", "keepLang", "greet", "wrap", "njkOnly", "liquidOnly", "later", "url", "slug", "slugify", "log", "get", "getAll", "getPreviousCollectionItem"].map((k) => k + ":" + typeof this[k]).join(" "),
        typeof this.later("v").then,
      ];"#,
    ));
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/call.txt")).unwrap(),
        "ac\nTypeError\npage=undefined eleventy=undefined ctx=undefined sibling=function\nhi x\n<b>body</b>\n/a/\na-b\npage:undefined eleventy:undefined ctx:undefined keepLang:function greet:function wrap:function njkOnly:undefined liquidOnly:undefined later:function url:function slug:function slugify:function log:function get:undefined getAll:undefined getPreviousCollectionItem:function\nfunction\n"
    );
}

/// 11ty's `this` is one object for the whole build (probed: a later template's
/// `before` sees what an earlier one wrote), so a write is refused.
#[test]
fn a_write_to_this_in_before_is_refused() {
    if !has_node() {
        return;
    }
    for write in [
        "this.mark = 1;",
        "delete this.greet;",
        "Object.defineProperty(this, 'mark', { value: 1 });",
        "try { this.mark = 1; } catch {}",
        "Object.setPrototypeOf(this, { mark: 1 });",
        "this.__proto__ = { mark: 1 };",
        "Object.freeze(this);",
        "this.keepLang.mark = 1;",
        "delete this.keepLang.name;",
        "Object.setPrototypeOf(this.keepLang, null);",
        "Object.values(this)[0].mark = 1;",
        "Object.getOwnPropertyDescriptor(this, 'keepLang').value.mark = 1;",
        "this.greet.prototype.mark = 1;",
        "this.url.mark = 1;",
    ] {
        let (t, o) = with_config(&paginated(&format!("{write}\n      return list;")));
        assert!(!o.status.success(), "{write}: {}", text(&o));
        assert!(text(&o).contains("writes"), "{write}: {}", text(&o));
        assert!(!t.path().join("_site/call.txt").exists(), "{write}");
    }
}

/// Before 2.0.0-canary.17 11ty calls `before` as a method, so `this` is the page's
/// `pagination` object (probed on 0.12.1 and 1.0.2): not modelled, so refused.
#[test]
fn this_in_before_is_refused_before_11ty_2() {
    if !has_node() {
        return;
    }
    for (version, functions) in [
        ("1.0.2", false),
        ("2.0.0-canary.15", false),
        ("2.0.0-canary.17", true),
        ("2.0.1", true),
    ] {
        for used in ["typeof this.size", "typeof this.keepLang"] {
            let package = format!(r#"{{"name":"@11ty/eleventy","version":"{version}"}}"#);
            let t = site(&[
                ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
                ("eleventy.config.js", THIS_CONFIG),
                ("node_modules/@11ty/eleventy/package.json", &package),
                ("src/call.njk", &paginated(&format!("return [{used}];"))),
            ]);
            let o = build(t.path(), &[]);
            let said = text(&o);
            assert_eq!(o.status.success(), functions, "{version} {used}: {said}");
            if !functions {
                assert!(said.contains("the page's `pagination` object"), "{said}");
                assert!(!t.path().join("_site/call.txt").exists(), "{version}");
            }
        }
    }
}
