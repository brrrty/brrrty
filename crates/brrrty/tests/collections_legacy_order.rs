//! 11ty before 3.0 runs the templates that paginate `collections` and
//! `collections.all` after all the others, whatever their tags.

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

fn site(version: &str) -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    let files = [
        (
            "src/posts/p1.md",
            "---\ntags: post\ndate: 2020-01-01\n---\none\n",
        ),
        (
            "src/posts/p2.md",
            "---\ntags: post\ndate: 2020-01-02\n---\ntwo\n",
        ),
        ("src/page/page.json", r#"{"tags":"page"}"#),
        (
            "src/page/list.njk",
            "---\npagination:\n  data: collections.all\n  size: 1\npermalink: list/{{ pagination.pageNumber }}/\n---\n{{ pagination.items[0].url }}\n",
        ),
        (
            "src/page/keys.njk",
            "---\npagination:\n  data: collections\n  size: 1\npermalink: keys/{{ pagination.pageNumber }}/\n---\n{{ pagination.items[0] }}\n",
        ),
    ];
    for (rel, body) in files {
        let p = t.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }
    let pkg = t.path().join("node_modules/@11ty/eleventy/package.json");
    fs::create_dir_all(pkg.parent().unwrap()).unwrap();
    fs::write(
        pkg,
        format!(r#"{{"name":"@11ty/eleventy","version":"{version}"}}"#),
    )
    .unwrap();
    t
}

fn build(dir: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(dir)
        .args(["build", "--input", "src"])
        .env_remove("BRRRTY_NODE")
        .output()
        .expect("run brrrty")
}

#[test]
fn eleventy_2_runs_the_all_paginator_last() {
    let t = site("2.0.1");
    let o = build(t.path());
    assert!(
        o.status.success(),
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    let read =
        |n: usize| fs::read_to_string(t.path().join(format!("_site/list/{n}/index.html"))).unwrap();
    // The two posts, then the `keys` page the earlier pass made.
    assert_eq!(read(0).trim(), "/posts/p1/");
    assert_eq!(read(1).trim(), "/posts/p2/");
    assert_eq!(read(2).trim(), "/keys/0/");
    assert!(!t.path().join("_site/list/3").exists());
}

#[test]
fn eleventy_3_keeps_the_graph_order() {
    let t = site("3.1.6");
    let o = build(t.path());
    assert!(!o.status.success());
}
