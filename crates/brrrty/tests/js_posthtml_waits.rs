//! A posthtml plugin that waits (eleventy-img's transform does, for its images) leaves Node free for
//! other pages. 11ty has every page's pass on its way at once, so Brrrty must have more of them on
//! their way than it has render threads, or the images are encoded a few at a time (#1268). The same
//! goes for a config transform that waits, which may make images itself (#1433).

use std::fs;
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

fn write(root: &Path, rel: &str, body: &str) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, body).unwrap();
}

/// The part of posthtml a plugin that changes nothing needs.
const POSTHTML: &str = r#"module.exports = () => {
  const plugins = [];
  const it = {
    use(p) { plugins.push(p); return it; },
    async process(html) {
      for (const p of plugins) await p([html]);
      return { html };
    },
  };
  return it;
};
"#;

const CONFIG: &str = r#"const fs = require("fs");
let now = 0;
module.exports = function (c) {
  c.htmlTransformer.addPosthtmlPlugin("html", () => async (tree) => {
    fs.appendFileSync("passes.log", `${++now}\n`);
    await new Promise((r) => setTimeout(r, 200));
    now--;
    return tree;
  });
  return { dir: { input: "src" } };
};
"#;

#[test]
fn more_pages_wait_for_their_posthtml_pass_than_there_are_render_threads() {
    if !has_node() {
        return;
    }
    let t = tempfile::tempdir().unwrap();
    let root = t.path();
    write(root, "package.json", r#"{"type":"commonjs"}"#);
    write(
        root,
        "node_modules/posthtml/package.json",
        r#"{"main":"lib/index.js"}"#,
    );
    write(root, "node_modules/posthtml/lib/index.js", POSTHTML);
    write(
        root,
        "brrrty.config.rhai",
        "config.set_js_config(\"node\");\n",
    );
    write(root, "eleventy.config.js", CONFIG);
    for i in 0..24 {
        write(root, &format!("src/p{i}.njk"), &format!("<p>page {i}</p>"));
    }
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(root)
        .args(["build", "--no-order-check"])
        .env("RAYON_NUM_THREADS", "2")
        .env_remove("BRRRTY_NODE")
        .output()
        .expect("run brrrty");
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(o.status.success(), "{err}");
    for i in 0..24 {
        let page = fs::read_to_string(root.join(format!("_site/p{i}/index.html"))).unwrap();
        assert_eq!(page, format!("<p>page {i}</p>"));
    }
    let log = fs::read_to_string(root.join("passes.log")).unwrap();
    let most = log.lines().filter_map(|l| l.parse::<usize>().ok()).max();
    assert!(
        most >= Some(6),
        "at most {most:?} passes were on their way at once"
    );
}

const TRANSFORM_CONFIG: &str = r#"const fs = require("fs");
let now = 0;
module.exports = function (c) {
  c.addTransform("waits", async function (content) {
    fs.appendFileSync("passes.log", `${++now}\n`);
    await new Promise((r) => setTimeout(r, 50));
    now--;
    return content.replace("page", "transformed page");
  });
  return { dir: { input: "src" } };
};
"#;

/// Builds `pages` pages with a transform that waits, on 2 render threads.
fn transforms_wait_together(pages: usize, checked: bool) {
    if !has_node() {
        return;
    }
    let t = tempfile::tempdir().unwrap();
    let root = t.path();
    write(root, "package.json", r#"{"type":"commonjs"}"#);
    write(
        root,
        "brrrty.config.rhai",
        "config.set_js_config(\"node\");\n",
    );
    write(root, "eleventy.config.js", TRANSFORM_CONFIG);
    for i in 0..pages {
        write(root, &format!("src/p{i}.njk"), &format!("<p>page {i}</p>"));
    }
    let mut build = Command::new(env!("CARGO_BIN_EXE_brrrty"));
    build.current_dir(root).arg("build");
    if !checked {
        build.arg("--no-order-check");
    }
    let o = build
        .env("RAYON_NUM_THREADS", "2")
        .env_remove("BRRRTY_NODE")
        .output()
        .expect("run brrrty");
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(o.status.success(), "{err}");
    for i in 0..pages {
        let page = fs::read_to_string(root.join(format!("_site/p{i}/index.html"))).unwrap();
        assert_eq!(page, format!("<p>transformed page {i}</p>"));
    }
    let log = fs::read_to_string(root.join("passes.log")).unwrap();
    let most = log.lines().filter_map(|l| l.parse::<usize>().ok()).max();
    assert!(
        most >= Some(6),
        "{pages} pages (order check: {checked}): at most {most:?} were on their way at once"
    );
}

/// With few pages, each one's transforms run right after its layouts.
#[test]
fn more_pages_wait_for_their_transforms_than_there_are_render_threads() {
    transforms_wait_together(24, false);
}

/// With more, they run after the last layout.
#[test]
fn many_pages_wait_for_their_transforms_together() {
    transforms_wait_together(120, false);
}

/// And in the order the replays don't take, where those run them at the same time.
#[test]
fn planned_transforms_wait_together() {
    transforms_wait_together(120, true);
}

/// Only the transforms are more: a shortcode of the layouts that makes something once and keeps it
/// makes it again for each page that asks before the first is done, so more pages at a time there
/// cost more than they save (#1584).
#[test]
fn no_more_pages_are_in_their_layouts_than_there_are_render_threads() {
    if !has_node() {
        return;
    }
    let t = tempfile::tempdir().unwrap();
    let root = t.path();
    write(root, "package.json", r#"{"type":"commonjs"}"#);
    write(
        root,
        "brrrty.config.rhai",
        "config.set_js_config(\"node\");\n",
    );
    let shortcode = r#"  let icons = 0;
  c.addAsyncShortcode("icons", async () => {
    fs.appendFileSync("icons.log", `${++icons}\n`);
    await new Promise((r) => setTimeout(r, 10));
    icons--;
    return "icons";
  });
  c.addTransform("#;
    let config = TRANSFORM_CONFIG.replacen("  c.addTransform(", shortcode, 1);
    write(root, "eleventy.config.js", &config);
    write(
        root,
        "src/_includes/l.njk",
        "{% icons %} {{ content | safe }}",
    );
    for i in 0..24 {
        let page = format!("---\nlayout: l.njk\n---\n<p>page {i}</p>");
        write(root, &format!("src/p{i}.njk"), &page);
    }
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(root)
        .args(["build", "--no-order-check"])
        .env("RAYON_NUM_THREADS", "2")
        .env_remove("BRRRTY_NODE")
        .output()
        .expect("run brrrty");
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(o.status.success(), "{err}");
    let most = |log: &str| {
        let log = fs::read_to_string(root.join(log)).unwrap();
        log.lines().filter_map(|l| l.parse::<usize>().ok()).max()
    };
    assert_eq!(most("icons.log"), Some(2), "pages in their layouts at once");
    let passes = most("passes.log");
    assert!(passes >= Some(4), "{passes:?} transforms at once");
    for i in 0..24 {
        let page = fs::read_to_string(root.join(format!("_site/p{i}/index.html"))).unwrap();
        assert_eq!(page, format!("icons <p>transformed page {i}</p>"));
    }
}
