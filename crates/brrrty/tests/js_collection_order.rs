//! The order check keeps the config's collections where the build made them: 11ty calls them
//! before any page renders, so a page's call never runs ahead of one.

use std::fs;
use std::process::Command;

fn has_node() -> bool {
    let ok = Command::new("node").arg("--version").output().is_ok();
    if !ok {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node");
        eprintln!("skipped: no node on PATH");
    }
    ok
}

/// What a traced build of `config` and a page holding `page` says, and the page it wrote.
fn build(config: &str, page: &str) -> (String, String) {
    let t = tempfile::tempdir().unwrap();
    let write = |rel: &str, body: &str| fs::write(t.path().join(rel), body).unwrap();
    write(
        "brrrty.config.rhai",
        "config.set_js_data(\"node\");\nconfig.set_js_config(\"node\");\n",
    );
    write("eleventy.config.js", config);
    write("t.njk", page);
    write("u.njk", page);
    for n in ["a", "b", "c"] {
        write(&format!("{n}.md"), "---\ntags: x\n---\ntext\n");
    }
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .arg("build")
        .env_remove("BRRRTY_NODE")
        .env("BRRRTY_JS_TRACE", "1")
        .output()
        .expect("run brrrty");
    let log = format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    assert!(o.status.success(), "{log}");
    let html = fs::read_to_string(t.path().join("_site/t/index.html")).unwrap();
    (log, html)
}

/// A collection that writes a file and then keeps what a shortcode gives, on a page that sorts a
/// list the config keeps: the check ran that page's calls, the shortcode among them, ahead of the
/// collection, and the whole build was made again.
#[test]
fn a_page_is_not_checked_ahead_of_the_collection_it_reads_from() {
    if !has_node() {
        return;
    }
    let (log, html) = build(
        r#"const fs = require("node:fs/promises");
module.exports = function (c) {
  let count;
  c.addFilter("getKeys", (o) => Object.keys(o));
  c.addFilter("noAll", (t) => t.filter((x) => x !== "all"));
  c.addFilter("alpha", (s) => s.sort((b, a) => b.localeCompare(a)));
  c.addShortcode("stat", () => JSON.stringify({ count }));
  c.addCollection("mine", async (api) => {
    const all = api.getAllSorted();
    await fs.writeFile(__dirname + "/count.BAK.json", "{}");
    count = all.length;
    return all;
  });
};
"#,
        "{% for k in collections | getKeys | noAll | alpha %}{{ k }} {% endfor %}{% stat %}\n",
    );
    assert_eq!(html, "mine x {\"count\":5}\n", "{log}");
    assert!(!log.contains("the build is made again"), "{log}");
}

/// Pages' calls are still tried in other orders beside a collection, and a build that is made
/// again says which function made it so.
#[test]
fn state_between_pages_beside_a_collection_is_still_caught_and_named() {
    if !has_node() {
        return;
    }
    let (log, html) = build(
        r#"module.exports = function (c) {
  let calls = 0;
  c.addShortcode("next", () => ++calls);
  c.addCollection("mine", async (api) => {
    await require("node:fs/promises").writeFile(__dirname + "/count.BAK.json", "{}");
    return api.getAllSorted();
  });
};
"#,
        "{% next %}\n",
    );
    assert_eq!(html, "1\n", "{log}");
    let found = log
        .lines()
        .find(|l| l.contains("the replay check found"))
        .unwrap_or_else(|| panic!("nothing found: {log}"));
    assert!(!found.contains("{fn}"), "{found}");
    assert!(log.contains("the build is made again"), "{log}");
}
