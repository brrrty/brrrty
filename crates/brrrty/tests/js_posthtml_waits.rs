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

const IMAGES_CONFIG: &str = r#"const fs = require("fs");
module.exports = function (c) {
  // Keeps Node to itself, as making an image of each page's title does.
  c.addShortcode("busy", () => {
    const end = Date.now() + 10;
    while (Date.now() < end);
    return "";
  });
  c.htmlTransformer.addPosthtmlPlugin("html", () => async (tree) => {
    fs.appendFileSync("passes.log", `${/page (\d+)/.exec(tree[0])[1]}\n`);
    return tree;
  });
  return { dir: { input: "src" } };
};
"#;

/// An image is encoded while Node is busy with other pages, when its page comes first: else the
/// build may end with nothing to do but wait for it (#1073).
#[test]
fn pages_with_images_come_before_the_others() {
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
    write(root, "eleventy.config.js", IMAGES_CONFIG);
    write(
        root,
        "src/_includes/base.njk",
        "{% busy %}{% busy %}{% busy %}{{ content | safe }}",
    );
    let body = |i: usize| match i {
        43 | 46 | 47 => format!("<p>page {i}</p><img src=\"a.png\" alt=\"\">"),
        _ => format!("<p>page {i}</p>"),
    };
    for i in 0..48 {
        write(
            root,
            &format!("src/p{i:02}.njk"),
            &format!("---\nlayout: base.njk\n---\n{}", body(i)),
        );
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
    for i in 0..48 {
        let page = fs::read_to_string(root.join(format!("_site/p{i:02}/index.html"))).unwrap();
        assert_eq!(page, body(i));
    }
    let log = fs::read_to_string(root.join("passes.log")).unwrap();
    let passes: Vec<usize> = log.lines().filter_map(|l| l.parse().ok()).collect();
    assert_eq!(passes.len(), 48);
    // Each of a page's calls waits behind those of the others, so starting first isn't enough.
    let mut first = passes[..3].to_vec();
    first.sort_unstable();
    assert_eq!(first, [43, 46, 47], "the order of the passes: {passes:?}");
}
