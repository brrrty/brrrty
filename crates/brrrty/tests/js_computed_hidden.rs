//! 11ty 2.x hides from Nunjucks what a computed function sets over a paginated page's data, but
//! only a new value: lodash doesn't set the list or object that is already there.
//! brrrty#1202; probed on 2.0.0, 2.0.1 and 3.0.0.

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

const SAME_JS: &str = r#"const two = ["t"];
module.exports = {
  dir: ["d"], two1: two, two2: two, when: new Date(0), copy: ["c"], inner: { list: ["i"] }, il: ["old"],
  eleventyComputed: {
    arr: (d) => d.arr,
    obj: (d) => d.obj,
    gobj: (d) => d.gobj,
    dir: (d) => d.dir || ["none"],
    fromlayout: async (d) => d.fromlayout,
    cond: (d) => (d.it === "p" ? d.cond : ["y"]),
    copy: (d) => [...d.copy],
    when: (d) => d.when,
    fmdate: (d) => d.fmdate,
    two1: (d) => d.two2,
    il: (d) => d.inner.list,
    changed: (d) => { const c = d.changed; return c.slice(0, 1); },
    list: (d) => d.list,
    nan: () => NaN,
    str: (d) => d.str + "",
  },
};
"#;

const SAME: &str = r#"---
pagination:
  data: list
  size: 1
  alias: it
layout: l.njk
arr: [a, b]
obj:
  k: v
cond: [x]
changed: [h]
fmdate: 2020-01-02
nan: .nan
str: s
permalink: /same/{{ it }}/
---
arr={{ arr }} obj={{ obj.k }} gobj={{ gobj.k }} dir={{ dir }} cond={{ cond }} copy={{ copy }} when={{ when.getTime() if when else "" }} fmdate={{ fmdate.getTime() if fmdate else "" }} two1={{ two1 }} il={{ il }} changed={{ changed }} list={{ list }} nan={{ nan }} str={{ str }}
"#;

/// These read the collections, so they run once those are made.
const LATE_JS: &str = r#"module.exports = { eleventyComputed: {
  arr: (d) => (d.collections.posts.length > 900 ? [] : d.arr),
  obj: (d) => (d.collections.posts.length > 900 ? {} : d.obj),
  copy: (d) => (d.collections.posts.length > 900 ? [] : [...d.copy]),
  after: "{{ arr }}/{{ copy }}/{{ collections.posts.length }}",
} };
"#;

const LATE: &str = r#"---
pagination:
  data: list
  size: 1
  alias: it
arr: [a, b]
copy: [c]
obj:
  k: v
permalink: /late/{{ it }}/
---
arr={{ arr }} obj={{ obj.k }} copy={{ copy }} after={{ after }}
"#;

fn site(version: &str) -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    let package = format!(r#"{{"name":"@11ty/eleventy","version":"{version}"}}"#);
    for (rel, body) in [
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        ("node_modules/@11ty/eleventy/package.json", &package),
        (
            ".eleventy.js",
            "module.exports = function (c) {\n  return { dir: { input: \"src\" } };\n};\n",
        ),
        ("package.json", "{\"type\":\"commonjs\"}"),
        ("src/_data/list.json", "[\"p\", \"q\"]"),
        ("src/_data/gobj.json", "{ \"k\": \"v\" }"),
        ("src/one.md", "---\ntags: [posts]\n---\nx\n"),
        (
            "src/_includes/l.njk",
            "---\nfromlayout: [l]\n---\n<{{ fromlayout }}|{{ arr }}|{{ content | safe }}>",
        ),
        ("src/same.11tydata.js", SAME_JS),
        ("src/same.njk", SAME),
        ("src/late.11tydata.js", LATE_JS),
        ("src/late.njk", LATE),
    ] {
        let p = t.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }
    t
}

fn build(root: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(root)
        .arg("build")
        .env_remove("BRRRTY_NODE")
        .output()
        .expect("run brrrty")
}

fn page(version: &str, url: &str) -> String {
    let t = site(version);
    let o = build(t.path());
    assert!(
        o.status.success(),
        "{version}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    fs::read_to_string(t.path().join("_site").join(url).join("index.html"))
        .unwrap()
        .trim()
        .to_string()
}

/// What `same.njk` writes for the page of `it`: `cond`, `copy`, `il` and `changed` are new lists.
fn same(cond: &str, copy: &str, il: &str, changed: &str) -> String {
    format!(
        "<l|a,b|arr=a,b obj=v gobj=v dir=d cond={cond} copy={copy} when=0 fmdate=1577923200000 two1=t il={il} changed={changed} list=p,q nan=NaN str=s\n>"
    )
}

#[test]
fn before_11ty_3_only_a_new_list_or_object_is_hidden() {
    if !has_node() {
        return;
    }
    for version in ["2.0.0", "2.0.1"] {
        assert_eq!(page(version, "same/p"), same("x", "", "", ""), "{version}");
        assert_eq!(page(version, "same/q"), same("", "", "", ""), "{version}");
    }
    assert_eq!(page("3.0.0", "same/p"), same("x", "c", "i", "h"));
    assert_eq!(page("3.0.0", "same/q"), same("y", "c", "i", "h"));
}

#[test]
fn a_function_that_reads_the_collections_hides_only_a_new_list_or_object() {
    if !has_node() {
        return;
    }
    for url in ["late/p", "late/q"] {
        assert_eq!(
            page("2.0.1", url),
            "arr=a,b obj=v copy= after=a,b//1",
            "{url}"
        );
        assert_eq!(
            page("3.0.0", url),
            "arr=a,b obj=v copy=c after=a,b/c/1",
            "{url}"
        );
    }
}
