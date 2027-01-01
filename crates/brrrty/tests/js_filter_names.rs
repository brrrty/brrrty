//! The filter and shortcode names JavaScript gets (`this` in `.11ty.js` templates and
//! `pagination.before`, `getFilter` in the config) are the installed 11ty's. The expected
//! names are what real 11ty wrote (brrrty/corpus `probes/1017-this`, `probes/1017-bundle`
//! and `probes/paginate-before-this-keys`).

use std::path::Path;
use std::process::Command;

fn has_node() -> bool {
    let ok = Command::new("node").arg("--version").output().is_ok();
    if !ok {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node");
        eprintln!("skipped: no node on PATH");
    }
    ok
}

const CONFIG: &str = r#"module.exports = function (c) {
  const early = ["inputPathToUrl", "renderTransforms", "serverlessUrl", "slugify", "getCollectionItemIndex"]
    .map((n) => n + ":" + typeof c.getFilter(n)).join(" ");
  c.addFilter("keepLang", (l) => l);
  c.addShortcode("greet", (n) => `hi ${n}`);
  c.addFilter("early", () => early);
};
"#;

const TEMPLATE: &str = r#"module.exports = class {
  data() { return { permalink: "a.txt" }; }
  render() {
    const names = Object.keys(this).filter((k) => k !== "page" && k !== "eleventy");
    const types = ["getBundle", "inputPathToUrl", "renderTransforms", "serverlessUrl", "slug", "slugify", "getCollectionItemIndex"]
      .map((k) => k + ":" + typeof this[k]).join(" ");
    return names.join(" ") + "\n" + types + "\n" + this.early();
  }
};
"#;

const BEFORE: &str = r#"---js
{
  l: [1],
  pagination: {
    data: "l",
    size: 1,
    alias: "item",
    before: function (d) { globalThis.seen = Object.keys(this).join(" "); return d; },
  },
  permalink: "before.txt",
  eleventyComputed: { names: () => globalThis.seen },
}
---
{{ names }}"#;

fn build(version: &str, files: &[(&str, &str)]) -> (tempfile::TempDir, bool, String) {
    let t = tempfile::tempdir().unwrap();
    let package = format!(r#"{{"name":"@11ty/eleventy","version":"{version}"}}"#);
    let base = [
        ("node_modules/@11ty/eleventy/package.json", package.as_str()),
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
    ];
    for (rel, body) in base.iter().chain(files) {
        let p = t.path().join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, body).unwrap();
    }
    let out = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .arg("build")
        .current_dir(t.path())
        .output()
        .unwrap();
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    (t, out.status.success(), said)
}

fn read(root: &Path, file: &str, said: &str) -> String {
    std::fs::read_to_string(root.join("_site").join(file))
        .unwrap_or_else(|e| panic!("{file}: {e}\n{said}"))
}

const ITEMS: &str = "getCollectionItem getPreviousCollectionItem getNextCollectionItem";

/// `version`, its own names in 11ty's order, what `typeof this[name]` says of each name the
/// template asks for, and what `getFilter` finds while the config loads.
fn cases() -> Vec<(&'static str, String, [bool; 7], [bool; 5])> {
    let old = format!("slug url log {ITEMS}");
    let one = format!("slug slugify url log serverlessUrl {ITEMS}");
    let two = format!("slug slugify url log serverlessUrl getCollectionItemIndex {ITEMS}");
    let three = format!(
        "getBundle getBundleFileUrl inputPathToUrl slug slugify url log getCollectionItemIndex {ITEMS} renderTransforms"
    );
    let (y, n) = (true, false);
    vec![
        ("0.12.1", old, [n, n, n, n, y, n, n], [n, n, n, n, n]),
        ("1.0.2", one.clone(), [n, n, n, y, y, y, n], [n, n, y, y, n]),
        (
            "2.0.0-canary.17",
            one,
            [n, n, n, y, y, y, n],
            [n, n, y, y, n],
        ),
        ("2.0.1", two, [n, n, n, y, y, y, y], [n, n, y, y, y]),
        ("3.1.8", three, [y, y, y, n, y, y, y], [y, y, n, y, y]),
    ]
}

fn types(names: &[&str], there: &[bool]) -> String {
    let all: Vec<String> = names
        .iter()
        .zip(there)
        .map(|(n, y)| format!("{n}:{}", if *y { "function" } else { "undefined" }))
        .collect();
    all.join(" ")
}

#[test]
fn a_javascript_template_has_the_installed_elevens_names() {
    if !has_node() {
        return;
    }
    for (version, names, at_render, early) in cases() {
        let (t, ok, said) = build(
            version,
            &[(".eleventy.js", CONFIG), ("a.11ty.js", TEMPLATE)],
        );
        assert!(ok, "{version}\n{said}");
        let asked = [
            "getBundle",
            "inputPathToUrl",
            "renderTransforms",
            "serverlessUrl",
            "slug",
            "slugify",
            "getCollectionItemIndex",
        ];
        let asked_early = [
            "inputPathToUrl",
            "renderTransforms",
            "serverlessUrl",
            "slugify",
            "getCollectionItemIndex",
        ];
        let expected = format!(
            "{names} keepLang greet early\n{}\n{}",
            types(&asked, &at_render),
            types(&asked_early, &early)
        );
        assert_eq!(read(t.path(), "a.txt", &said), expected, "{version}");
    }
}

/// Before 2.0.0-canary.17 11ty gives `pagination.before` no such `this`.
#[test]
fn pagination_before_has_the_installed_elevens_names() {
    if !has_node() {
        return;
    }
    let later = cases()
        .into_iter()
        .filter(|(v, ..)| v.starts_with('2') || v.starts_with('3'));
    for (version, names, ..) in later {
        let (t, ok, said) = build(version, &[(".eleventy.js", CONFIG), ("b.njk", BEFORE)]);
        assert!(ok, "{version}\n{said}");
        assert_eq!(
            read(t.path(), "before.txt", &said),
            format!("{names} keepLang greet early"),
            "{version}"
        );
    }
}

/// 11ty 2.x has `serverlessUrl` and Brrrty doesn't: calling it says so.
#[test]
fn serverless_url_is_refused_by_name() {
    if !has_node() {
        return;
    }
    let page = r#"module.exports = class {
  render() { return this.serverlessUrl("/a/:id/", { id: 1 }); }
};
"#;
    let (_t, ok, said) = build("2.0.1", &[(".eleventy.js", CONFIG), ("a.11ty.js", page)]);
    assert!(!ok, "{said}");
    assert!(said.contains("calls `this.serverlessUrl`"), "{said}");
}

/// The bundle plugin brings `getBundle` and `getBundleFileUrl` to a 2.x site that adds it.
#[test]
fn the_bundle_plugin_adds_its_names_on_2x() {
    if !has_node() {
        return;
    }
    let config = r#"const b = require("@11ty/eleventy-plugin-bundle");
module.exports = (c) => { c.addPlugin(b); };
"#;
    let page = r#"module.exports = class {
  data() { return { permalink: "a.txt" }; }
  render() {
    return ["getBundle", "getBundleFileUrl", "inputPathToUrl"]
      .map((k) => k + ":" + typeof this[k]).join(" ");
  }
};
"#;
    let (t, ok, said) = build(
        "2.0.1",
        &[
            (
                "node_modules/@11ty/eleventy-plugin-bundle/package.json",
                r#"{"name":"@11ty/eleventy-plugin-bundle","version":"1.0.5","main":"index.js"}"#,
            ),
            (
                "node_modules/@11ty/eleventy-plugin-bundle/index.js",
                "module.exports = function () {};\n",
            ),
            (".eleventy.js", config),
            ("a.11ty.js", page),
        ],
    );
    assert!(ok, "{said}");
    assert_eq!(
        read(t.path(), "a.txt", &said),
        "getBundle:function getBundleFileUrl:function inputPathToUrl:undefined",
    );
}

const BUNDLE_PAGE: &str = r#"module.exports = class {
  data() { return { permalink: "a.txt" }; }
  render() {
    const names = Object.keys(this).filter((k) => k !== "page" && k !== "eleventy");
    const self = this;
    const said = [this.css("a{b:c}"), self.css("d{e:f}"), this.css("g{h:i}", "x")];
    return [names.join(" "), typeof this.css, JSON.stringify(said), this.getBundle("css"), this.getBundle("css", "x")].join("\n");
  }
};
"#;

const BUNDLE_WRITES: &str = "function\n[\"\",\"\",\"\"]\na{b:c}\nd{e:f}\ng{h:i}";

fn bundle_plugin_files<'a>(page: &'a str, config: &'a str) -> [(&'a str, &'a str); 4] {
    [
        (
            "node_modules/@11ty/eleventy-plugin-bundle/package.json",
            r#"{"name":"@11ty/eleventy-plugin-bundle","version":"1.0.5","main":"index.js"}"#,
        ),
        (
            "node_modules/@11ty/eleventy-plugin-bundle/index.js",
            "module.exports = function () {};\n",
        ),
        (".eleventy.js", config),
        ("a.11ty.js", page),
    ]
}

/// brrrty#1680: a bundle's paired shortcode is on a `.11ty.js` template's `this`, where 11ty
/// registered it (corpus `probes/1680-order`).
#[test]
fn a_bundles_shortcode_is_on_a_javascript_templates_this() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = (c) => {
  c.addFilter("a", (x) => x);
  c.addShortcode("early", () => "mine");
  c.addBundle("css");
  c.addShortcode("b", () => "b");
  c.addBundle("early");
  c.addBundle("late");
  c.addShortcode("late", () => "mine");
  c.addBundle("css");
};
"#;
    let (t, ok, said) = build(
        "3.1.8",
        &[(".eleventy.js", config), ("a.11ty.js", BUNDLE_PAGE)],
    );
    assert!(ok, "{said}");
    let (.., names, _, _) = cases().pop().unwrap();
    assert_eq!(
        read(t.path(), "a.txt", &said),
        format!("{names} a early css b late\n{BUNDLE_WRITES}")
    );
}

/// On 2.x plugins run after the config function, and the plugin's `getBundle` follows its
/// bundles (corpus `probes/1680-order-v2`).
#[test]
fn the_bundle_plugins_shortcodes_are_on_this_on_2x() {
    if !has_node() {
        return;
    }
    let config = r#"const b = require("@11ty/eleventy-plugin-bundle");
module.exports = (c) => {
  c.addFilter("a", (x) => x);
  c.addPlugin(b);
  c.addShortcode("b", () => "b");
  c.addPlugin((c2) => { c2.addShortcode("after", () => ""); });
};
"#;
    let (t, ok, said) = build("2.0.1", &bundle_plugin_files(BUNDLE_PAGE, config));
    assert!(ok, "{said}");
    let names = cases().swap_remove(3).1;
    assert_eq!(
        read(t.path(), "a.txt", &said),
        format!("{names} a b css js html getBundle getBundleFileUrl after\n{BUNDLE_WRITES}")
    );
}

/// 11ty's `this.page` on a paginated template stays the first page's, so its other pages add to
/// the first page's bundle. Brrrty can't do that, and says so without blaming 11ty.
#[test]
fn a_later_page_adding_to_the_first_pages_bundle_is_refused() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = (c) => { c.addBundle("css"); };"#;
    let page = r#"module.exports = {
  data: { pagination: { data: "l", size: 1, alias: "n" }, l: [1, 2], permalink: (d) => `p${d.n}.txt` },
  render() { this.css("a{}"); return ""; },
};
"#;
    let (_t, ok, said) = build("3.1.8", &[(".eleventy.js", config), ("a.11ty.js", page)]);
    assert!(!ok, "{said}");
    assert!(said.contains("/p1.txt"), "{said}");
    refused_as_brrrtys_own(&said);
}

/// The refusal names `this.css` as the site wrote it, and doesn't claim that 11ty fails there.
fn refused_as_brrrtys_own(said: &str) {
    assert!(said.contains("calls `this.css`"), "{said}");
    for wrong in ["bundleThis", "in 11ty the error", "11ty stops"] {
        assert!(!said.contains(wrong), "{wrong}: {said}");
    }
}

/// 11ty takes a list of buckets; Brrrty doesn't yet, and says that it is Brrrty's limit.
#[test]
fn a_list_of_buckets_is_refused_without_blaming_11ty() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = (c) => { c.addBundle("css"); };"#;
    let page = r#"module.exports = {
  data: { permalink: "a.txt" },
  render() { this.css("a{}", ["p", "r"]); return ""; },
};
"#;
    let (_t, ok, said) = build("3.1.8", &[(".eleventy.js", config), ("a.11ty.js", page)]);
    assert!(!ok, "{said}");
    assert!(said.contains("list of buckets"), "{said}");
    refused_as_brrrtys_own(&said);
}

/// Every `addBundle` registers the shortcode again, so it replaces a config function added since
/// the first (corpus `probes/1753-override`).
#[test]
fn a_bundle_added_again_replaces_a_function_of_its_name() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = (c) => {
  c.addBundle("css");
  c.addShortcode("css", () => "mine");
  c.addShortcode("b", () => "b");
  c.addBundle("css");
};
"#;
    let (t, ok, said) = build(
        "3.1.8",
        &[(".eleventy.js", config), ("a.11ty.js", BUNDLE_PAGE)],
    );
    assert!(ok, "{said}");
    let (.., names, _, _) = cases().pop().unwrap();
    assert_eq!(
        read(t.path(), "a.txt", &said),
        format!("{names} css b\n{BUNDLE_WRITES}")
    );
}
