//! `@photogabble/eleventy-plugin-interlinker` puts the pages that link to a page on that page's data,
//! from a computed function. Where the order 11ty adds the pages in isn't known, the order check
//! starts such functions in each order there may be, in a Node each. What the published plugin gives
//! follows none of them, so two are enough (#1268).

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

/// Stand-ins for what the plugin depends on.
const PACKAGES: &[(&str, &str)] = &[
    (
        "jsdom",
        r#"class Anchor {
  constructor(href) { this.href = href; }
  closest() { return null; }
}
exports.JSDOM = class {
  constructor(html) {
    process.stderr.write(`\nwindow ${process.pid} ${JSON.stringify(html.trim())}\n`);
    const found = [...html.matchAll(/<a href="([^"]*)"/gi)].map((m) => new Anchor(m[1]));
    this.window = { document: { getElementsByTagName: () => found } };
  }
};
"#,
    ),
    (
        "chalk",
        "module.exports = { blue: String, yellow: String };\n",
    ),
    ("entities", "exports.encodeHTML = (s) => String(s);\n"),
    (
        "@11ty/eleventy",
        "exports.EleventyRenderPlugin = { String: async () => async () => \"\" };\n",
    ),
];

const PLUGIN: &str = "node_modules/@photogabble/eleventy-plugin-interlinker";

fn write(root: &Path, rel: &str, body: &str) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, body).unwrap();
}

/// Three folders with a JavaScript data file each, whose pages link to one another. `options` are the
/// plugin's, `config` runs in the config function, and `c1` is the text of a page.
fn site(options: &str, config: &str, c1: &str) -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    let root = t.path();
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/interlinker-1.1.0");
    for dir in ["", "src"] {
        for e in fs::read_dir(data.join(dir)).unwrap() {
            let e = e.unwrap();
            if e.file_type().unwrap().is_file() {
                let rel = Path::new(PLUGIN).join(dir).join(e.file_name());
                let text = fs::read_to_string(e.path()).unwrap();
                write(root, rel.to_str().unwrap(), &text);
            }
        }
    }
    write(
        root,
        &format!("{PLUGIN}/package.json"),
        r#"{"name":"@photogabble/eleventy-plugin-interlinker","version":"1.1.0","type":"module","exports":{"import":"./index.js"}}"#,
    );
    for (name, body) in PACKAGES {
        write(root, &format!("node_modules/{name}/index.js"), body);
        write(
            root,
            &format!("node_modules/{name}/package.json"),
            &format!(r#"{{"name":"{name}","main":"./index.js"}}"#),
        );
    }
    write(root, "package.json", r#"{"type":"module"}"#);
    write(
        root,
        "brrrty.config.rhai",
        "config.set_js_config(\"node\");\n",
    );
    write(
        root,
        "eleventy.config.js",
        &format!(
            r#"import linker from "@photogabble/eleventy-plugin-interlinker";
export default function (c) {{
  c.addPlugin(linker, {{ {options} }});
  {config}
  return {{ dir: {{ input: "src" }} }};
}}
"#
        ),
    );
    for f in ["a", "b", "c"] {
        write(
            root,
            &format!("src/{f}/{f}.11tydata.js"),
            "export default { tags: \"post\" };",
        );
    }
    let page = |name: &str, day: usize, text: &str| {
        write(
            root,
            &format!("src/{name}.njk"),
            &format!("---\ntitle: {name}\ndate: 2020-01-0{day}\n---\n{text}\n"),
        );
    };
    page("a/a1", 1, "x");
    page("a/a2", 2, "[[a/a1]]");
    page(
        "b/b1",
        3,
        "<a href=\"/a/a1/\">x</a> <a href=\"/a/a2/\">x</a>",
    );
    page("b/b2", 4, "<a href=\"/a/a2/\">x</a>");
    page("c/c1", 5, c1);
    write(
        root,
        "src/list.njk",
        "---\ntitle: list\neleventyExcludeFromCollections: true\n---\n{% for p in collections.post %}{% for b in p.data.backlinks %}{{ b.title }} {% endfor %};{% endfor %}",
    );
    t
}

/// What the build said, and whether it found that two orders are enough.
fn build(dir: &Path) -> (String, bool) {
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(dir)
        .arg("build")
        .env("BRRRTY_JS_TRACE", "1")
        .env_remove("BRRRTY_NODE")
        .output()
        .expect("run brrrty");
    let all = String::from_utf8_lossy(&o.stderr).into_owned();
    assert!(
        all.contains("note: the order check starts the computed functions in "),
        "{all}"
    );
    let two = all.contains("note: two of the orders are enough");
    (all, two)
}

/// Why the check tries every order.
fn why(all: &str) -> &str {
    all.lines()
        .find_map(|l| l.strip_prefix("note: every order is tried: "))
        .unwrap_or_default()
}

const C1: &str = "x";
const LINK: &str = "a link that another page may mean otherwise";
const FUNCTION: &str = "a function that may follow the others";

#[test]
fn the_published_plugin_is_started_in_two_orders() {
    if !has_node() {
        return;
    }
    // One that doesn't read `collections` runs before the others start.
    let before =
        "let n = 0; c.addGlobalData(\"eleventyComputed.k\", () => (data) => { n++; return 1; });";
    for config in ["", before] {
        let t = site("", config, C1);
        let (all, two) = build(t.path());
        assert!(two, "{config}\n{all}");
    }
}

/// Where a call may take something from another page's, every order is tried.
#[test]
fn every_order_is_tried_where_a_call_may_follow_another() {
    if !has_node() {
        return;
    }
    let cases = [
        // The plugin remembers a link by its text, and this one is another page in each folder.
        ("a relative link", "", "", "[[../a/a1]]", LINK),
        (
            "a function of the site's makes the links",
            "resolvingFns: new Map([[\"x\", async () => \"x\"]])",
            "",
            C1,
            FUNCTION,
        ),
        (
            "a built-in replaced",
            "",
            "const own = Array.prototype.find; Array.prototype.find = function (...a) { return own.apply(this, a); };",
            C1,
            "a built-in function was replaced",
        ),
    ];
    std::thread::scope(|s| {
        for (what, options, config, c1, because) in cases {
            s.spawn(move || {
                let t = site(options, config, c1);
                let (all, two) = build(t.path());
                assert!(!two, "{what}\n{all}");
                assert_eq!(why(&all), because, "{what}\n{all}");
            });
        }
    });
    // A folder that has a function of its own under the plugin's key.
    let t = site("", "", C1);
    let own = "let n = 0; export default { tags: \"post\", eleventyComputed: { outboundLinks: (data) => { if (data.collections.all.length) n++; return []; } } };";
    write(t.path(), "src/c/c.11tydata.js", own);
    let (all, two) = build(t.path());
    assert!(!two, "a function of a folder's\n{all}");
    assert_eq!(why(&all), FUNCTION, "{all}");
    let t = site("", "", C1);
    let file = t.path().join(PLUGIN).join("src/interlinker.js");
    let text = fs::read_to_string(&file).unwrap();
    fs::write(&file, format!("{text}\n// edited\n")).unwrap();
    let (all, two) = build(t.path());
    assert!(!two, "an edited plugin\n{all}");
    assert_eq!(why(&all), "the plugin isn't a published one", "{all}");
}

/// The texts the build made a window for, sorted, by the process that made them.
fn windows(all: &str) -> Vec<Vec<String>> {
    let mut by_process = std::collections::BTreeMap::<&str, Vec<String>>::new();
    for l in all.lines() {
        if let Some((pid, text)) = l.strip_prefix("window ").and_then(|l| l.split_once(' ')) {
            by_process.entry(pid).or_default().push(text.to_string());
        }
    }
    let mut out: Vec<_> = by_process.into_values().collect();
    out.iter_mut().for_each(|w| w.sort());
    out
}

/// The plugin has jsdom parse each page to look for its links. Where a text has no tag that could be
/// one, there is nothing to find, and making the window is most of what the plugin costs.
#[test]
fn no_window_is_made_for_a_text_without_links() {
    if !has_node() {
        return;
    }
    let plain = "<P>one <img src=\"/x.png\"> <!-- a --> 1 < 2 &lt;a href=\"/a/a1/\"></P>";
    let upper = "<p><A href=\"/b/b2/\">x</A></p>";
    // jsdom says so when it can't read a style, so it must see one.
    let style = "<style>p {</style>";
    for (c1, seen) in [(plain, false), (upper, true), (style, true)] {
        let t = site("", "", c1);
        let (all, _) = build(t.path());
        let made = windows(&all);
        // The build's own Node and the check's.
        assert!(made.len() >= 3, "{made:?}\n{all}");
        for texts in &made {
            assert_eq!(texts.len(), if seen { 3 } else { 2 }, "{c1}: {texts:?}");
            assert!(
                texts
                    .iter()
                    .all(|x| x.contains("<a") || x.contains("<A") || x.contains("<style")),
                "{texts:?}"
            );
        }
        assert_eq!(list(t.path()), every_window(c1), "{c1}\n{all}");
    }
}

/// The page that shows who links to each page.
fn list(root: &Path) -> String {
    fs::read_to_string(root.join("_site/list/index.html")).unwrap()
}

/// What the list shows with an edited plugin, which may do anything with its windows: it makes them all.
fn every_window(c1: &str) -> String {
    let t = site("", "", c1);
    let file = t.path().join(PLUGIN).join("src/html-link-parser.js");
    let text = fs::read_to_string(&file).unwrap();
    fs::write(&file, format!("{text}\n// edited\n")).unwrap();
    let (all, _) = build(t.path());
    let made = windows(&all);
    assert!(made.len() >= 3, "{made:?}\n{all}");
    for texts in made {
        assert_eq!(texts.len(), 5, "{texts:?}\n{all}");
    }
    let list = list(t.path());
    assert!(list.contains("b/b1 b/b2 ;"), "{list}");
    list
}

/// Another package may be installed under jsdom's name, and do anything with a text.
#[test]
fn a_stand_in_for_jsdom_makes_every_window() {
    if !has_node() {
        return;
    }
    let t = site("", "", C1);
    write(
        t.path(),
        "node_modules/jsdom/package.json",
        r#"{"name":"other-dom","main":"./index.js"}"#,
    );
    let (all, _) = build(t.path());
    let made = windows(&all);
    assert!(made.len() >= 3, "{made:?}\n{all}");
    for texts in made {
        assert_eq!(texts.len(), 5, "{texts:?}\n{all}");
    }
}
