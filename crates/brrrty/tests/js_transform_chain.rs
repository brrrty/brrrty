//! A page's transforms from the 11ty config go to Node together, so its HTML crosses once and
//! not once per transform (#751). What each one sees, and what the build says when one fails,
//! is as if they went one at a time.

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

fn has_node() -> bool {
    let found = Command::new("node").arg("--version").output().is_ok();
    assert!(
        found || std::env::var_os("CI").is_none(),
        "CI must run these tests with Node"
    );
    found
}

fn site(config: &str, pages: &[(&str, &str)]) -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    let all = [
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        ("eleventy.config.js", config),
    ];
    for (path, content) in all.iter().chain(pages) {
        let p = t.path().join(path);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, content).unwrap();
    }
    t
}

fn run(dir: &Path, args: &[&str]) -> (Output, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(dir)
        .args(args)
        .env_remove("BRRRTY_NODE")
        .env("BRRRTY_JS_TRACE", "1")
        .output()
        .expect("run brrrty");
    let all = format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    (o, all)
}

fn page(dir: &Path, name: &str) -> String {
    fs::read_to_string(dir.join(format!("_site/{name}/index.html"))).unwrap()
}

/// The trace's count of requests of one kind.
fn requests(all: &str, kind: &str) -> Option<u64> {
    let start = format!("note:   {kind}: ");
    all.lines()
        .filter_map(|l| l.strip_prefix(&start))
        .filter_map(|l| l.split(' ').next()?.parse().ok())
        .next_back()
}

const THREE: &[(&str, &str)] = &[
    ("src/a.njk", "Ax"),
    ("src/b.njk", "Bx"),
    ("src/c.njk", "Cx"),
];

/// Four transforms that a proof can't cover (they use a module's value), one of them async.
const FOUR: &str = r#"const mark = { v: "" };
module.exports = function (c) {
  c.addTransform("one", function (content) { return content + "1" + mark.v; });
  c.addTransform("two", async function (content) { await null; return content + "2" + mark.v; });
  c.addTransform("three", function (content, outputPath) { return content + "3" + (outputPath === this.outputPath) + mark.v; });
  c.addTransform("four", function (content) { return content + "4" + this.page.url + mark.v; });
  return { dir: { input: "src" } };
};
"#;

#[test]
fn a_pages_transforms_go_to_node_in_one_request() {
    if !has_node() {
        return;
    }
    let t = site(FOUR, THREE);
    let (o, all) = run(t.path(), &["build"]);
    assert!(o.status.success(), "{all}");
    assert_eq!(page(t.path(), "a"), "Ax123true4/a/");
    assert_eq!(page(t.path(), "c"), "Cx123true4/c/");
    assert_eq!(requests(&all, "chain"), Some(3), "{all}");
    assert_eq!(requests(&all, "call"), None, "{all}");
}

/// `page.rawInput` of a JavaScript template refuses to be read, and `this.page` holds it: only
/// a transform that reads it is refused, not one after another transform.
#[test]
fn a_javascript_templates_page_goes_through_all_its_transforms() {
    if !has_node() {
        return;
    }
    let t = site(
        FOUR,
        &[("src/t.11ty.js", "module.exports = () => \"T\";\n")],
    );
    let (o, all) = run(t.path(), &["build"]);
    assert!(o.status.success(), "{all}");
    assert_eq!(page(t.path(), "t"), "T123true4/t/");
    assert_eq!(requests(&all, "chain"), Some(1), "{all}");
}

/// Each transform gets a `this` of its own, as in 11ty: what one sets there the next doesn't see.
#[test]
fn each_transform_gets_its_own_this() {
    if !has_node() {
        return;
    }
    let config = r#"const mark = { v: "" };
module.exports = function (c) {
  c.addTransform("one", function (content) { return content + ("note" in this) + mark.v; });
  c.addTransform("two", function (content) { return content + Object.keys(this).join() + mark.v; });
  return { dir: { input: "src" } };
};
"#;
    let t = site(config, &[("src/a.njk", "A")]);
    let (o, all) = run(t.path(), &["build"]);
    assert!(o.status.success(), "{all}");
    assert_eq!(
        page(t.path(), "a"),
        "AfalseinputPath,outputPath,url,page,baseHref"
    );
}

/// The page is refused naming the transform that threw, and the ones after it don't run.
#[test]
fn a_transform_that_throws_in_the_middle_is_the_one_named() {
    if !has_node() {
        return;
    }
    let config = r#"const fs = require("fs");
module.exports = function (c) {
  c.addTransform("first", function (content) { fs.appendFileSync("ran.txt", "first\n"); return content; });
  c.addTransform("second", function (content) { fs.appendFileSync("ran.txt", "second\n"); throw new TypeError("nope"); });
  c.addTransform("third", function (content) { fs.appendFileSync("ran.txt", "third\n"); return content; });
  return { dir: { input: "src" } };
};
"#;
    let t = site(config, &[("src/a.njk", "A")]);
    let (_, all) = run(t.path(), &["build", "--no-order-check"]);
    assert!(
        all.contains("the transform `second` (from eleventy.config.js) failed")
            && all.contains("TypeError: nope")
            && all.contains("eleventy.config.js:4:"),
        "{all}"
    );
    assert!(!t.path().join("_site/a/index.html").exists());
    let ran = fs::read_to_string(t.path().join("ran.txt")).unwrap();
    assert_eq!(ran, "first\nsecond\n");
}

/// So is one that gives something other than text, and one that changes the data it is given.
#[test]
fn a_transform_in_the_middle_that_cant_be_followed_is_the_one_named() {
    if !has_node() {
        return;
    }
    for (second, says) in [
        ("return 42;", "it gave 42, not text"),
        (
            "this.page.url = '/x/'; return content;",
            "changes the data it is given",
        ),
        ("return () => 1;", "the transform `second`"),
        (
            "return content + '\\ud800';",
            "a string with a lone surrogate",
        ),
    ] {
        let config = format!(
            r#"const mark = {{ v: "" }};
module.exports = function (c) {{
  c.addTransform("first", function (content) {{ return content + mark.v; }});
  c.addTransform("second", function named(content) {{ {second} }});
  c.addTransform("third", function (content) {{ return content + mark.v; }});
  return {{ dir: {{ input: "src" }} }};
}};
"#
        );
        let t = site(&config, &[("src/a.njk", "A")]);
        let (_, all) = run(t.path(), &["build", "--no-order-check"]);
        assert!(
            all.contains("the transform `second` (from eleventy.config.js) failed")
                && all.contains(says),
            "{second}\n{all}"
        );
        assert!(!t.path().join("_site/a/index.html").exists(), "{second}");
    }
}

/// State one transform keeps, or passes to the next, still comes in 11ty's order of pages.
#[test]
fn transforms_that_share_state_still_number_the_pages_in_order() {
    if !has_node() {
        return;
    }
    let config = r#"let n = 0;
let current = "";
module.exports = function (c) {
  c.addTransform("count", async function (content) { n += 1; current = this.page.url; await null; return content + n; });
  c.addTransform("show", function (content) { return content + current; });
  return { dir: { input: "src" } };
};
"#;
    let t = site(config, THREE);
    let (o, all) = run(t.path(), &["build"]);
    assert!(o.status.success(), "{all}");
    for (name, want) in [("a", "Ax1/a/"), ("b", "Bx2/b/"), ("c", "Cx3/c/")] {
        assert_eq!(page(t.path(), name), want, "{all}");
    }
}

/// A transform that provably keeps no state is left out of the order check (#983), also when
/// the ones around it aren't.
#[test]
fn a_stateless_transform_between_others_is_still_left_out_of_the_order_check() {
    if !has_node() {
        return;
    }
    let config = r#"const mark = { v: "" };
module.exports = function (c) {
  c.addTransform("a", function (content) { return content + "a" + mark.v; });
  c.addTransform("b", function (content) { return content + "b" + mark.v; });
  c.addTransform("pure", (content) => content.replace(/x/g, "y"));
  c.addTransform("c", function (content) { return content + "c" + mark.v; });
  c.addTransform("d", function (content) { return content + "d" + mark.v; });
  return { dir: { input: "src" } };
};
"#;
    let t = site(config, THREE);
    let (o, all) = run(t.path(), &["build"]);
    assert!(o.status.success(), "{all}");
    assert_eq!(page(t.path(), "b"), "Byabcd");
    assert_eq!(requests(&all, "chain"), Some(6), "{all}");
    assert_eq!(requests(&all, "call"), Some(3), "{all}");
    assert!(
        all.contains("3 of 9 calls neither read nor changed shared state"),
        "{all}"
    );
}

/// `doctor` says how long each transform took, so there they go one at a time.
#[test]
fn doctor_still_counts_each_transform() {
    if !has_node() {
        return;
    }
    let t = site(FOUR, THREE);
    let (_, all) = run(t.path(), &["doctor"]);
    for name in ["one", "two", "three", "four"] {
        assert!(
            all.contains(&format!("transform {name}: 3 calls")),
            "{name}\n{all}"
        );
    }
}
