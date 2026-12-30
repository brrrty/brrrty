//! Handlers of `eleventy.contentMap` (brrrty#1460). What they are given, and when, is in the fixture
//! `js-content-map`, built with real 11ty 3.1.8; these are the cases around it.

use std::fs;
use std::process::Command;

fn has_node() -> bool {
    let found = Command::new("node").arg("--version").output().is_ok();
    assert!(found || std::env::var_os("CI").is_none(), "CI needs Node");
    found
}

struct Site(tempfile::TempDir);

impl Site {
    /// A site with `config` in the config function, after `let map;`.
    fn new(config: &str, files: &[(&str, &str)]) -> Site {
        let site = Site(tempfile::tempdir().unwrap());
        site.write("package.json", "{\"type\":\"commonjs\"}");
        site.write("brrrty.config.rhai", "config.set_js_config(\"node\");\n");
        site.write(
            "eleventy.config.js",
            &format!(
                "module.exports = function (c) {{\n  let map;\n  {config}\n  return {{ dir: {{ input: \"src\" }} }};\n}};\n"
            ),
        );
        for (path, text) in files {
            site.write(path, text);
        }
        site
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.0.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    /// Whether the command succeeded, and what it printed.
    fn run(&self, command: &str) -> (bool, String) {
        let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
            .arg(command)
            .current_dir(self.0.path())
            .output()
            .unwrap();
        let out = [o.stdout, o.stderr].map(|b| String::from_utf8_lossy(&b).into_owned());
        (o.status.success(), out.concat())
    }

    fn page(&self, name: &str) -> Option<String> {
        fs::read_to_string(self.0.path().join("_site").join(name).join("index.html")).ok()
    }
}

const KEEPS: &str = "c.on(\"eleventy.contentMap\", (m) => { map = m; });";

/// Two data files that cover different templates: 11ty's order of these pages isn't known.
const ANY_ORDER: [(&str, &str); 4] = [
    ("src/a/a.11tydata.js", "module.exports = { k: 1 };\n"),
    ("src/b/b.11tydata.js", "module.exports = { k: 2 };\n"),
    ("src/a/one.njk", "{{ page.url | show }}"),
    ("src/b/two.njk", "{{ page.url | show }}"),
];

#[test]
fn before_11ty_3_a_url_gives_the_input_path_itself() {
    if !has_node() {
        return;
    }
    let config = format!("{KEEPS}\n  c.addFilter(\"show\", () => JSON.stringify(map));");
    let site = Site::new(
        &config,
        &[
            (
                "node_modules/@11ty/eleventy/package.json",
                r#"{"name":"@11ty/eleventy","version":"2.0.1"}"#,
            ),
            ("node_modules/@11ty/eleventy/index.js", ""),
            (
                "src/a.njk",
                "---\ndate: 2024-01-01\npermalink: /a/\n---\n{{ \"\" | show | safe }}",
            ),
            (
                "src/b.njk",
                "---\ndate: 2024-01-01\npermalink: false\n---\nx",
            ),
        ],
    );
    let (ok, out) = site.run("build");
    assert!(ok, "{out}");
    // What 11ty 2.0.1 writes for these files.
    assert_eq!(
        site.page("a").as_deref(),
        Some(
            r#"{"inputPathToUrl":{"./src/a.njk":["/a/"],"./src/b.njk":[false]},"urlToInputPath":{"/a/":"./src/a.njk","false":"./src/b.njk"}}"#
        )
    );
}

/// A page's computed function finds no map yet, in whatever order the pages' functions run.
#[test]
fn a_computed_function_runs_before_the_event_in_the_order_check_too() {
    if !has_node() {
        return;
    }
    let config = format!(
        "{KEEPS}\n  c.addFilter(\"now\", () => (map ? \"map\" : \"none\"));\n  c.addGlobalData(\"eleventyComputed.early\", () => (data) => (map ? \"map\" : \"none\") + data.page.url);"
    );
    let page = "{{ early }} {{ \"\" | now }}";
    let site = Site::new(&config, &[("src/a.njk", page), ("src/b.njk", page)]);
    let (ok, out) = site.run("build");
    assert!(ok, "{out}");
    assert_eq!(site.page("a").as_deref(), Some("none/a/ map"));
    assert_eq!(site.page("b").as_deref(), Some("none/b/ map"));
}

#[test]
fn what_no_order_of_the_pages_changes_is_written() {
    if !has_node() {
        return;
    }
    let config = format!(
        "{KEEPS}\n  c.addFilter(\"show\", (url) => map.urlToInputPath[url].inputPath + Object.keys(map.urlToInputPath).sort());"
    );
    let site = Site::new(&config, &ANY_ORDER);
    let (ok, out) = site.run("build");
    assert!(ok, "{out}");
    assert_eq!(
        site.page("a/one").as_deref(),
        Some("./src/a/one.njk/a/one/,/b/two/")
    );
}

/// 11ty lists the pages in another order from build to build.
#[test]
fn what_follows_an_order_that_is_not_known_is_refused() {
    if !has_node() {
        return;
    }
    for show in [
        "() => Object.keys(map.urlToInputPath).join()",
        "() => Object.keys(map.inputPathToUrl).join()",
    ] {
        let config = format!("{KEEPS}\n  c.addFilter(\"show\", {show});");
        let site = Site::new(&config, &ANY_ORDER);
        let (ok, out) = site.run("build");
        assert!(!ok, "{show}: {out}");
        assert!(out.contains("in another order"), "{show}: {out}");
        assert_eq!(site.page("a/one"), None, "{show}");
    }
}

#[test]
fn a_handler_that_throws_stops_the_build() {
    if !has_node() {
        return;
    }
    let site = Site::new(
        "c.on(\"eleventy.contentMap\", async () => { throw new TypeError(\"boom\"); });",
        &[("src/a.njk", "x")],
    );
    let (ok, out) = site.run("build");
    assert!(!ok, "{out}");
    assert!(
        out.contains("eleventy.contentMap handler threw TypeError: boom (eleventy.config.js:3:"),
        "{out}"
    );
    assert_eq!(site.page("a"), None);
}

/// 11ty would run it; Brrrty has already told what the config needs.
#[test]
fn a_handler_added_once_the_config_has_loaded_is_refused() {
    if !has_node() {
        return;
    }
    for event in [
        "c.on(\"eleventy.before\", () => { ADD });",
        "c.addFilter(\"add\", () => { ADD });",
    ] {
        let config = event.replace("ADD", KEEPS);
        let site = Site::new(
            &config,
            &[(
                "src/a.njk",
                "---\npermalink: \"/{{ 'a' | add }}a/\"\n---\nx",
            )],
        );
        if !event.contains("add\"") {
            site.write("src/a.njk", "x");
        }
        let (ok, out) = site.run("build");
        assert!(!ok, "{event}: {out}");
        assert!(
            out.contains("`eleventy.contentMap` handler added after the config has loaded"),
            "{event}: {out}"
        );
    }
}

/// Doctor renders the pages, so their filters need the maps.
#[test]
fn doctor_runs_the_handler() {
    if !has_node() {
        return;
    }
    let config =
        format!("{KEEPS}\n  c.addFilter(\"show\", (url) => map.urlToInputPath[url].inputPath);");
    let site = Site::new(&config, &[("src/a.njk", "{{ page.url | show }}")]);
    let (ok, out) = site.run("doctor");
    assert!(ok, "{out}");
    assert!(!out.contains("contentMap"), "{out}");
}

/// The build has failed, and the pages it still writes may lack the URL.
#[test]
fn the_urls_of_a_page_that_failed_are_said_to_be_missing() {
    if !has_node() {
        return;
    }
    let config =
        format!("{KEEPS}\n  c.addFilter(\"show\", () => Object.keys(map.urlToInputPath).join());");
    let files = [
        ("src/a.njk", "{{ \"\" | show }}"),
        ("src/b.njk", "---\npermalink: \"{{ 1 | missing }}\"\n---\n"),
    ];
    let site = Site::new(&config, &files);
    let (ok, out) = site.run("build");
    assert!(!ok, "{out}");
    let words = out.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        words.contains("handler is given the URLs without those of the pages that failed"),
        "{out}"
    );
}

/// The message names the config's own line, not one of Brrrty's.
#[test]
fn a_handler_that_reads_what_brrrty_does_not_model_names_its_line() {
    if !has_node() {
        return;
    }
    let config = "let ext;\n  c.on(\"eleventy.extensionmap\", (m) => { ext = m; });\n  c.on(\"eleventy.contentMap\", () => { ext.getKey(\"md\"); });";
    let site = Site::new(config, &[("src/a.njk", "x")]);
    let (ok, out) = site.run("build");
    assert!(!ok, "{out}");
    assert!(out.contains("`getKey` is not supported"), "{out}");
    assert!(out.contains("(eleventy.config.js:5:"), "{out}");
}

/// Builds a page with `show` on a site with `config`, whose last line is the handler's.
fn with_handler(
    config: &str,
    files: &[(&str, &str)],
    show: &str,
) -> (bool, String, Option<String>) {
    let page = format!("---\ndate: 2024-01-01\n---\n{show}");
    let mut all = vec![("src/a.njk", page.as_str())];
    all.extend_from_slice(files);
    let site = Site::new(config, &all);
    let (ok, out) = site.run("build");
    // Without the marks of a message's wrapped lines.
    let words = out
        .split_whitespace()
        .filter(|w| *w != "│")
        .collect::<Vec<_>>()
        .join(" ");
    (ok, words, site.page("a"))
}

/// 11ty's pages hold these values themselves, so they show what a handler does to them. Brrrty has
/// each as it was.
#[test]
fn a_handler_that_changes_what_the_config_gave_is_refused_by_name() {
    if !has_node() {
        return;
    }
    let cases: [(&str, &str, &str, &str); 11] = [
        (
            "const other = new Map(); c.addGlobalData(\"other\", () => other);",
            "for (const u in m.urlToInputPath) other.set(u, 1);",
            "{{ other.size }}",
            "global data `other`",
        ),
        (
            "const list = [\"x\"]; c.addGlobalData(\"list\", list);",
            "list.push(\"y\");",
            "{{ list | join }}",
            "global data `list`",
        ),
        (
            "const by = { lang: { list: [] } }; c.addGlobalData(\"by\", by);",
            "by.lang.list.push(\"y\");",
            "{{ by.lang.list | join }}",
            "global data `by`",
        ),
        (
            "const rows = [{ n: { v: 1 } }]; c.addGlobalData(\"rows\", rows);",
            "rows[0].n.v = 2;",
            "{{ rows[0].n.v }}",
            "global data `rows`",
        ),
        (
            "const at = new Date(0); c.addGlobalData(\"at\", at);",
            "at.setTime(5);",
            "{{ at.getTime() }}",
            "global data `at`",
        ),
        (
            "let kept; c.addCollection(\"mine\", (api) => (kept = api.getAll().map((p) => ({ url: p.url, from: \"none\" }))));",
            "for (const k of kept) k.from = \"y\";",
            "{% for k in collections.mine %}{{ k.from }}{% endfor %}",
            "collection `mine`",
        ),
        (
            "const kept = { all: { n: 1 } }; c.addCollection(\"mine\", () => kept);",
            "kept.all.n = 2;",
            "{{ collections.mine.all.n }}",
            "collection `mine`",
        ),
        (
            "const kept = { a: { b: { n: 1 } } }; c.addGlobalData(\"eleventyComputed.deep\", () => () => kept);",
            "kept.a.b.n = 2;",
            "{{ deep.a.b.n }}",
            "computed data `deep`",
        ),
        (
            "const kept = [\"x\"]; c.addPreprocessor(\"p\", \"njk\", (data) => { data.pre = kept; });",
            "kept.push(\"y\");",
            "{{ pre | join }}",
            "",
        ),
        // An added key, a removed one, and one a handler changes after a wait.
        (
            "const rows = [{ a: 1 }]; c.addGlobalData(\"rows\", rows);",
            "await null; delete rows[0].a; rows[0].b = 1;",
            "{{ rows[0].b }}",
            "global data `rows`",
        ),
        // Two names for one list.
        (
            "const list = [\"x\"]; c.addGlobalData(\"one\", { list }); c.addCollection(\"mine\", () => list);",
            "list.length = 0;",
            "{{ one.list | length }}{{ collections.mine | length }}",
            "global data `one`",
        ),
    ];
    for (setup, change, show, name) in cases {
        let config =
            format!("{setup}\n  c.on(\"eleventy.contentMap\", async (m) => {{ {change} }});");
        let (ok, out, page) = with_handler(&config, &[], show);
        assert!(!ok, "{config}: {page:?} {out}");
        assert_eq!(page, None, "{config}: {out}");
        assert!(
            out.contains("the `eleventy.contentMap` handler (eleventy.config.js:4:"),
            "{config}: {out}"
        );
        assert!(out.contains(name), "{config}: {out}");
    }
}

/// 11ty's pages have copies of the plain objects in global data, down to the first list, and what
/// no page was given is the config's own.
#[test]
fn a_handler_may_change_what_no_page_shows() {
    if !has_node() {
        return;
    }
    for (setup, change, show, shown) in [
        (
            "const obj = { n: 1, deep: { n: 1 } }; c.addGlobalData(\"obj\", obj);",
            "obj.n = 2; obj.deep.n = 2; obj.deep.more = [];",
            "{{ obj.n }}{{ obj.deep.n }}{{ obj.deep.more }}",
            "11",
        ),
        (
            "const mine = { list: [] }; c.addGlobalData(\"list\", [1]); c.addFilter(\"own\", () => mine.list.join());",
            "mine.list.push(...Object.keys(m.urlToInputPath));",
            "{{ list | join }}{{ 1 | own }}",
            "1/a/",
        ),
        // A permalink wrote it as text.
        (
            "const kept = { n: 1 }; c.addFilter(\"kept\", () => kept);\n  c.addGlobalData(\"permalink\", \"/a/{% if (1 | kept).n == 1 %}{% endif %}\");",
            "kept.n = 2;",
            "{{ (1 | kept).n }}",
            "2",
        ),
    ] {
        let config = format!("{setup}\n  c.on(\"eleventy.contentMap\", (m) => {{ {change} }});");
        let (ok, out, page) = with_handler(&config, &[], show);
        assert!(ok, "{config}: {out}");
        assert_eq!(page.as_deref(), Some(shown), "{config}");
    }
}

/// These are refused where the change is made. The message has the config's line, not Brrrty's.
#[test]
fn a_handler_that_changes_a_data_file_or_an_item_is_named() {
    if !has_node() {
        return;
    }
    let files = [
        ("kept.js", "module.exports = { list: [\"x\"] };\n"),
        (
            "src/_data/kept.js",
            "module.exports = require(\"../../kept.js\");\n",
        ),
    ];
    for (setup, change, show) in [
        (
            "const kept = require(\"./kept.js\");",
            "kept.list.push(\"y\");",
            "{{ kept.list | join }}",
        ),
        (
            "let kept; c.addCollection(\"mine\", (api) => (kept = api.getAll()));",
            "for (const k of kept) k.data.from = \"y\";",
            "{% for k in collections.mine %}{{ k.data.from }}{% endfor %}",
        ),
    ] {
        let config = format!("{setup}\n  c.on(\"eleventy.contentMap\", (m) => {{ {change} }});");
        let (ok, out, page) = with_handler(&config, &files, show);
        assert!(!ok, "{config}: {page:?} {out}");
        assert!(!out.contains("brrrty-worker-source"), "{config}: {out}");
        assert!(
            out.contains("the `eleventy.contentMap` handler (eleventy.config.js:4:"),
            "{config}: {out}"
        );
    }
    // Which of several did it isn't known.
    let config = "const list = []; c.addGlobalData(\"list\", list);\n  c.on(\"eleventy.contentMap\", () => {});\n  c.on(\"eleventy.contentMap\", () => { list.push(1); });";
    let (ok, out, _) = with_handler(config, &[], "{{ list | length }}");
    assert!(!ok, "{out}");
    assert!(
        out.contains("one of the `eleventy.contentMap` handlers (eleventy.config.js:4:")
            && out.contains(", eleventy.config.js:5:"),
        "{out}"
    );
}
