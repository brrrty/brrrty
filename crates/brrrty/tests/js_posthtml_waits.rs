//! A posthtml plugin that waits (eleventy-img's transform does, for its images) leaves Node free for
//! other pages. 11ty has every page's pass on its way at once, so Brrrty must have more of them on
//! their way than it has render threads, or the images are encoded a few at a time (#1268).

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
