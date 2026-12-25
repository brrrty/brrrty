//! `get_all()` gives pages in the order 11ty adds them to its template map,
//! and on 3.x that order depends on the Node major: engines load in a
//! different number of microtasks on Node 22 than on Node 24 (#1006).
//!
//! Before 3.0 engines load with `require()`, and the order is the same on both.
//!
//! The orders are real 11ty's on Node 22 and 24 (3.1.8's where no version is
//! named). The Node here is a stand-in that only says its version, so the test
//! needs none installed.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;

const CONFIG: &str = "\
config.add_layout_alias(\"base\", \"layouts/base.njk\");
config.add_layout_alias(\"default\", \"layouts/default.njk\");
config.add_layout_alias(\"post\", \"layouts/post.njk\");
config.add_collection(\"added\", |api| api.get_all());
";

const FILES: &[(&str, &str)] = &[
    ("brrrty.config.rhai", CONFIG),
    ("_includes/layouts/base.njk", "{{ content | safe }}"),
    (
        "_includes/layouts/default.njk",
        "---\nlayout: base\n---\n{{ content | safe }}",
    ),
    ("_includes/layouts/post.njk", "{{ content | safe }}"),
    ("notes/notes.json", r#"{ "layout": "post" }"#),
    ("notes/a.md", "---\ndate: 2022-02-08\n---\na"),
    ("pages/pages.json", r#"{ "layout": "default" }"#),
    ("pages/about.njk", "about"),
    ("pages/deep/history.md", "---\ndate: 2025-10-13\n---\nh"),
    (
        "list.njk",
        "---\neleventyExcludeFromCollections: true\n---\n{% for p in collections.added %}{{ p.inputPath }}\n{% endfor %}",
    ),
];

/// `probes/getall-order-node` in brrrty/corpus: `FILES` with every page dated.
const DATED: &[(&str, &str)] = &[("pages/about.njk", "---\ndate: 2023-01-01\n---\nabout")];

fn added_order(node_version: &str) -> Vec<String> {
    added_order_with(node_version, &[])
}

/// The order with `more` files written over `FILES`.
fn added_order_with(node_version: &str, more: &[(&str, &str)]) -> Vec<String> {
    let t = tempfile::tempdir().unwrap();
    let site = t.path().join("site");
    for (rel, body) in FILES.iter().chain(more) {
        let p = site.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }
    let node = t.path().join("node");
    let answer = format!(r#"["{node_version}","2025b","77.1","function","node"]"#);
    fs::write(&node, format!("#!/bin/sh\nprintf '%s' '{answer}'\n")).unwrap();
    fs::set_permissions(&node, fs::Permissions::from_mode(0o755)).unwrap();
    build(&site, &node);
    fs::read_to_string(site.join("_site/list/index.html"))
        .unwrap()
        .split_whitespace()
        .map(str::to_string)
        .collect()
}

fn build(site: &Path, node: &Path) {
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(site)
        .env("BRRRTY_NODE", node)
        .arg("build")
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
}

#[test]
fn node_22_adds_the_pages_in_its_own_order() {
    assert_eq!(
        added_order("v22.22.0"),
        [
            "./pages/deep/history.md",
            "./notes/a.md",
            "./pages/about.njk"
        ]
    );
}

#[test]
fn node_24_keeps_the_order_measured_on_it() {
    assert_eq!(
        added_order("v24.22.3"),
        [
            "./notes/a.md",
            "./pages/deep/history.md",
            "./pages/about.njk"
        ]
    );
}

/// The order of the dated site with this 11ty installed.
fn dated_order(eleventy: &str, node_version: &str) -> Vec<String> {
    let package = format!(r#"{{ "name": "@11ty/eleventy", "version": "{eleventy}" }}"#);
    let mut more = DATED.to_vec();
    more.push(("node_modules/@11ty/eleventy/package.json", &package));
    added_order_with(node_version, &more)
}

#[test]
fn before_11ty_3_the_order_is_the_same_on_every_node() {
    for eleventy in ["1.0.2", "2.0.1"] {
        for node in ["v22.22.0", "v24.22.3"] {
            assert_eq!(
                dated_order(eleventy, node),
                [
                    "./notes/a.md",
                    "./pages/about.njk",
                    "./pages/deep/history.md"
                ],
                "11ty {eleventy} on Node {node}"
            );
        }
    }
}

#[test]
fn on_11ty_3_the_order_of_the_same_site_follows_node() {
    for eleventy in ["3.0.0", "3.1.8"] {
        assert_eq!(
            dated_order(eleventy, "v22.22.0"),
            [
                "./pages/about.njk",
                "./pages/deep/history.md",
                "./notes/a.md"
            ],
            "11ty {eleventy}"
        );
        assert_eq!(
            dated_order(eleventy, "v24.22.3"),
            [
                "./notes/a.md",
                "./pages/about.njk",
                "./pages/deep/history.md"
            ],
            "11ty {eleventy}"
        );
    }
}
