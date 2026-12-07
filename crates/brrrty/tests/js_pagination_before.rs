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
