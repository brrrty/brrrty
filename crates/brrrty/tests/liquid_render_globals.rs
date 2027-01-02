//! From 4.0.0-alpha.5 11ty gives LiquidJS `globals` (`page`, `eleventy`, `collections`, and from
//! alpha.10 `buildawesome`), which a `{% render %}` partial reads: it has none of the caller's
//! variables or data. Before, the partial sees nothing. The expected pages follow
//! `src/Engines/Liquid.js` of those versions, and `[/]` and `[]` are what real 11ty
//! 4.0.0-alpha.10 and 3.1.8 write.

#![cfg(unix)]

use std::fs;
use std::path::Path;
use std::process::Command;

const FILES: &[(&str, &str)] = &[
    (
        "src/index.liquid",
        "---\nlayout: base.liquid\ntags: post\ntitle: T\n---\n\
         part:{% render \"part.liquid\" %}\n\
         args:{% render \"url.liquid\", page: title %}\n\
         with:{% render \"url.liquid\" with title as page %}\n\
         for:{% render \"url.liquid\" for collections.post as item %}\n\
         include:{% include \"url.liquid\" %}\n\
         assigned:{% assign page = \"A\" %}{% render \"url.liquid\" %}\n",
    ),
    (
        "src/other.liquid",
        "---\ntags: post\n---\n{% render \"url.liquid\" %}",
    ),
    (
        "src/_includes/base.liquid",
        "{{ content }}layout:{% render \"part.liquid\" %}\n",
    ),
    (
        "src/_includes/part.liquid",
        "[{{ page.url }}|{{ eleventy.version }}|{{ collections.post.size }}|{{ title }}]\
         {% include \"url.liquid\" %}{% render \"url.liquid\" %}{% here %}{{ 1 | at }}",
    ),
    (
        "src/_includes/url.liquid",
        "({{ page.url | default: page }})",
    ),
];

/// The config's shortcode and filter, which 11ty gives `this.page` from the same `globals`.
const CONFIG: &str = r#"module.exports = function (c) {
  c.addLiquidShortcode("here", function () { return "s=" + this.page?.url; });
  c.addLiquidFilter("at", function () { return "f=" + this.page?.url; });
  TAG
};
"#;

/// `index.html` where 11ty gives `globals`.
const GLOBALS: &str = "part:[/|VERSION|2|](/)(/)s=/f=/
args:(T)
with:(T)
for:(/)(/)
include:(/)
assigned:(/)
layout:[/|VERSION|2|](/)(/)s=/f=/
";

/// And where it doesn't, without what the shortcode and the filter say there.
const NONE: &str = "part:[|||]()()
args:(T)
with:(T)
for:()()
include:(/)
assigned:()
layout:[|||]()()
";

/// What the site writes with 11ty `version` installed, rendered by Brrrty's own Liquid or, with
/// `in_node`, by the site's LiquidJS, which a tag from `addLiquidTag` asks for. `None` when that
/// can't be installed.
fn build(version: &str, in_node: bool) -> Option<String> {
    let t = tempfile::tempdir().unwrap();
    let write = |rel: &str, body: &str| {
        let p = t.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    };
    for (rel, body) in FILES {
        let tag = if in_node && !rel.ends_with("url.liquid") {
            "{% node %}"
        } else {
            ""
        };
        // Without `globals`, LiquidJS looks for `collections` there and Brrrty refuses the page.
        let body = match version {
            "3.1.8" | "4.0.0-alpha.4" if in_node => body.replace("{{ collections.post.size }}", ""),
            _ => body.to_string(),
        };
        write(rel, &format!("{body}{tag}"));
    }
    write("brrrty.config.rhai", "config.set_js_config(\"node\");\n");
    let tag = if in_node {
        r#"c.addLiquidTag("node", () => ({ render: () => "" }));"#
    } else {
        ""
    };
    write("eleventy.config.js", &CONFIG.replace("TAG", tag));
    write(
        "node_modules/@11ty/eleventy/package.json",
        &format!(r#"{{"version":"{version}"}}"#),
    );
    if in_node {
        let liquidjs = packages()?.join("liquidjs");
        std::os::unix::fs::symlink(liquidjs, t.path().join("node_modules/liquidjs")).unwrap();
    }
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .args(["build", "--input", "src"])
        .env_remove("BRRRTY_NODE")
        .env_remove("SOURCE_DATE_EPOCH")
        .output()
        .expect("run brrrty");
    assert!(o.status.success(), "{o:?}");
    Some(fs::read_to_string(t.path().join("_site/index.html")).unwrap())
}

/// The npm packages of the `js-config-liquid-tags` fixture (11ty 3.1.8 and its LiquidJS).
fn packages() -> Option<std::path::PathBuf> {
    let site = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/js-config-liquid-tags/site");
    let modules = site.join("node_modules");
    let ci = std::env::var_os("CI").is_some();
    if !modules.join("liquidjs/package.json").is_file() {
        let out = Command::new("npm")
            .args(["ci", "--ignore-scripts", "--no-audit", "--no-fund"])
            .current_dir(&site)
            .output();
        let ok = matches!(&out, Ok(o) if o.status.success());
        assert!(ok || !ci, "npm ci failed: {out:?}");
        if !ok {
            return None;
        }
    }
    Some(modules)
}

fn check(in_node: bool) {
    for (version, coerced, expected) in [
        ("4.0.0-alpha.10", "4.0.0", GLOBALS),
        ("4.0.0-alpha.5", "4.0.0", GLOBALS),
        ("4.0.0-alpha.4", "4.0.0", NONE),
        ("3.1.8", "3.1.8", NONE),
    ] {
        let Some(html) = build(version, in_node) else {
            return;
        };
        let html = match expected {
            NONE => html
                .replace("s=/f=/", "")
                .replace("s=undefinedf=undefined", ""),
            _ => html,
        };
        assert_eq!(html, expected.replace("VERSION", coerced), "{version}");
    }
}

#[test]
fn a_render_partial_reads_11ty_4s_globals() {
    check(false);
}

#[test]
fn a_render_partial_reads_them_in_the_sites_liquidjs() {
    check(true);
}
