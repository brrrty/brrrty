//! A filter that memoizes by its input depends on the order pages call it.
//! 11ty renders in input path order, so Brrrty reproduces that order for a
//! build the first run found order-dependent, and refuses only what still
//! differs when the calls are replayed.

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

fn site(config: &str, pages: &[(&str, &str)]) -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    let mut files = vec![
        ("eleventy.config.js", config),
        ("package.json", r#"{"type":"module"}"#),
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
    ];
    files.extend_from_slice(pages);
    for (rel, body) in files {
        let p = t.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }
    t
}

fn build(dir: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(dir)
        .args(["build"])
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

const MEMO: &str = r#"const cache = new Map();
export default function (eleventyConfig) {
  eleventyConfig.addFilter("memoTags", (tags = []) => {
    const key = [...tags].sort().join("|");
    if (cache.has(key)) return cache.get(key);
    const out = tags.filter((t) => t !== "x");
    cache.set(key, out);
    return out;
  });
  return { dir: { input: "src" } };
}
"#;

#[test]
fn a_memoizing_filter_gives_the_first_callers_result_in_input_order() {
    if !has_node() {
        return;
    }
    let t = site(
        MEMO,
        &[
            (
                "src/one.njk",
                "---\ntags: [b, a, x]\n---\n{{ tags | memoTags | join(\",\") }}",
            ),
            (
                "src/two.njk",
                "---\ntags: [a, x, b]\n---\n{{ tags | memoTags | join(\",\") }}",
            ),
        ],
    );
    for _ in 0..3 {
        let _ = fs::remove_dir_all(t.path().join("_site"));
        let o = build(t.path());
        assert!(o.status.success(), "{}", text(&o));
        let two = fs::read_to_string(t.path().join("_site/two/index.html")).unwrap();
        assert_eq!(two.trim(), "b,a", "{}", text(&o));
    }
}

#[test]
fn a_counter_called_in_a_page_and_its_layout_still_refuses() {
    if !has_node() {
        return;
    }
    let t = site(
        r#"let n = 0;
export default function (eleventyConfig) {
  eleventyConfig.addFilter("next", () => ++n);
  return { dir: { input: "src" } };
}
"#,
        &[
            (
                "src/_includes/l.njk",
                "L{{ 'x' | next }} {{ content | safe }}",
            ),
            ("src/a.njk", "---\nlayout: l.njk\n---\nA{{ 'x' | next }}"),
            ("src/b.njk", "---\nlayout: l.njk\n---\nB{{ 'x' | next }}"),
        ],
    );
    let o = build(t.path());
    assert_eq!(o.status.code(), Some(1), "{}", text(&o));
    assert!(text(&o).contains("js-data-impure"), "{}", text(&o));
}

/// What a filter gives is the site's, whatever it is called: a key the worker's own replies use
/// doesn't keep the calls from being compared.
#[test]
fn a_counter_whose_result_looks_like_the_workers_own_still_refuses() {
    if !has_node() {
        return;
    }
    let t = site(
        r#"let n = 0;
export default function (eleventyConfig) {
  eleventyConfig.addFilter("next", () => ({ readsKept: true, n: ++n }));
  return { dir: { input: "src" } };
}
"#,
        &[
            (
                "src/_includes/l.njk",
                "L{{ ('x' | next).n }} {{ content | safe }}",
            ),
            (
                "src/a.njk",
                "---\nlayout: l.njk\n---\nA{{ ('x' | next).n }}",
            ),
            (
                "src/b.njk",
                "---\nlayout: l.njk\n---\nB{{ ('x' | next).n }}",
            ),
        ],
    );
    let o = build(t.path());
    assert_eq!(o.status.code(), Some(1), "{}", text(&o));
    assert!(text(&o).contains("js-data-impure"), "{}", text(&o));
}

/// Pages of one paginated template come in the build's order, not the order
/// of their names: page 10 renders after page 2.
fn paginated(n: usize) -> String {
    let mut items = Vec::new();
    for i in 0..12 {
        items.push(match i {
            2 => "[b, a, x]".to_string(),
            i if i == n => "[a, x, b]".to_string(),
            _ => "[c]".to_string(),
        });
    }
    format!(
        "---\npagination:\n  data: items\n  size: 1\npermalink: \"p/{{{{ pagination.pageNumber }}}}/\"\nitems: [{}]\n---\n{{{{ pagination.items[0] | memoTags | join(\",\") }}}}",
        items.join(", ")
    )
}

#[test]
fn a_memoizing_filter_over_paginated_pages_follows_page_number_not_name() {
    if !has_node() {
        return;
    }
    for n in [8, 10] {
        let t = site(MEMO, &[("src/list.njk", &paginated(n))]);
        let o = build(t.path());
        assert!(o.status.success(), "N={n}: {}", text(&o));
        let last = fs::read_to_string(t.path().join(format!("_site/p/{}/index.html", n))).unwrap();
        assert_eq!(last.trim(), "b,a", "N={n}: {}", text(&o));
    }
}

/// The build runs again one page at a time when the first pass found the calls order-dependent.
/// The serial rerun renders with a fresh worker: the `eleventy.before` handler must have run in
/// it before any page, as 11ty awaits it first, so the state it sets is there (no `unset`).
#[test]
fn a_before_handler_does_not_stop_the_serial_rerun() {
    if !has_node() {
        return;
    }
    let config = MEMO.replace("export default", "let stamp = \"unset\";\nexport default");
    let config = config.replace(
        "  return {",
        "  eleventyConfig.on(\"eleventy.before\", () => { stamp = \"set\"; });\n  eleventyConfig.addFilter(\"stamp\", () => stamp);\n  return {",
    );
    let t = site(
        &config,
        &[
            (
                "src/one.njk",
                "---\ntags: [b, a, x]\n---\n{{ tags | memoTags | join(\",\") }} {{ 1 | stamp }}",
            ),
            (
                "src/two.njk",
                "---\ntags: [a, x, b]\n---\n{{ tags | memoTags | join(\",\") }} {{ 1 | stamp }}",
            ),
        ],
    );
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    assert!(!text(&o).contains("Node isn't running"), "{}", text(&o));
    let two = fs::read_to_string(t.path().join("_site/two/index.html")).unwrap();
    assert_eq!(two.trim(), "b,a set", "{}", text(&o));
    let one = fs::read_to_string(t.path().join("_site/one/index.html")).unwrap();
    assert_eq!(one.trim(), "b,a set", "{}", text(&o));
}

/// A build that is sent back twice (the data files' walk, then the serial order) starts its
/// third worker like the second: walking, not freezing again.
#[test]
fn a_build_sent_back_for_the_walk_and_then_for_the_order_still_loads_its_config() {
    if !has_node() {
        return;
    }
    let config = MEMO.replace(
        "const cache",
        "import \"sloppy-pkg\";\nimport vm from \"node:vm\";\nif (vm.runInNewContext(\"1\") !== 1) throw new Error(\"vm\");\nconst cache",
    );
    let t = site(
        &config,
        &[
            (
                "src/one.njk",
                "---\ntags: [b, a, x]\n---\n{{ tags | memoTags | join(\",\") }}",
            ),
            (
                "src/two.njk",
                "---\ntags: [a, x, b]\n---\n{{ tags | memoTags | join(\",\") }}",
            ),
            (
                "node_modules/sloppy-pkg/package.json",
                r#"{"name":"sloppy-pkg","version":"1.0.0","main":"index.js"}"#,
            ),
            ("node_modules/sloppy-pkg/index.js", "exports.y = 2;\n"),
        ],
    );
    let out = build(t.path());
    let all = text(&out);
    assert!(out.status.success(), "{all}");
    assert!(!all.contains("did not load again"), "{all}");
    assert!(t.path().join("_site/one/index.html").exists(), "{all}");
}

/// A filter registered with `{ brrrtyPure: true }` is not replayed by the order check (the
/// ruling on #118): the counter that is refused above builds when it is declared pure.
#[test]
fn a_filter_registered_pure_is_not_replayed_by_the_order_check() {
    if !has_node() {
        return;
    }
    let t = site(
        r#"let n = 0;
export default function (eleventyConfig) {
  eleventyConfig.addFilter("next", () => ++n, { brrrtyPure: true });
  return { dir: { input: "src" } };
}
"#,
        &[
            (
                "src/_includes/l.njk",
                "L{{ 'x' | next }} {{ content | safe }}",
            ),
            ("src/a.njk", "---\nlayout: l.njk\n---\nA{{ 'x' | next }}"),
            ("src/b.njk", "---\nlayout: l.njk\n---\nB{{ 'x' | next }}"),
        ],
    );
    let o = build(t.path());
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
}

/// The trace's count of calls the order check left out, over a build with `config`'s functions.
fn skipped_calls(config: &str, pages: &[(&str, &str)]) -> (Option<String>, String) {
    let t = site(config, pages);
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .args(["build"])
        .env_remove("BRRRTY_NODE")
        .env("BRRRTY_JS_TRACE", "1")
        .output()
        .expect("run brrrty");
    let all = text(&o);
    let note = all
        .lines()
        .find(|l| l.contains("calls neither read nor changed shared state"))
        .map(str::to_string);
    (note, all)
}

const THREE: &[(&str, &str)] = &[
    ("src/a.njk", "Ax"),
    ("src/b.njk", "Bx"),
    ("src/c.njk", "Cx"),
];

/// A transform whose own text proves it keeps no state gives the same result in any order, so
/// the order check doesn't run it again (#751).
#[test]
fn a_transform_that_touches_no_shared_state_is_not_replayed() {
    if !has_node() {
        return;
    }
    let (note, all) = skipped_calls(
        r#"export default function (eleventyConfig) {
  eleventyConfig.addTransform("y", (content, outputPath) => outputPath.endsWith(".html") ? content.replace(/x/g, "y") : content);
  return { dir: { input: "src" } };
}
"#,
        THREE,
    );
    let note = note.unwrap_or_else(|| panic!("{all}"));
    assert!(note.contains("3 of 3 calls"), "{note}\n{all}");
}

/// Changing no state isn't enough: this transform only reads what a filter changes, so its
/// result follows the order of the calls, and the check must still run it.
#[test]
fn a_transform_that_only_reads_shared_state_is_still_replayed() {
    if !has_node() {
        return;
    }
    let (note, all) = skipped_calls(
        r#"const seen = [];
export default function (eleventyConfig) {
  eleventyConfig.addFilter("see", (v) => { seen.push(v); return ""; });
  eleventyConfig.addTransform("count", (content) => content + seen.length);
  return { dir: { input: "src" } };
}
"#,
        &[
            // In the layout: every content comes before the first transform, in 11ty too.
            (
                "src/_includes/l.njk",
                "{{ page.url | see }}{{ content | safe }}",
            ),
            ("src/a.njk", "---\nlayout: l.njk\n---\nA"),
            ("src/b.njk", "---\nlayout: l.njk\n---\nB"),
            ("src/c.njk", "---\nlayout: l.njk\n---\nC"),
        ],
    );
    assert_eq!(note, None, "{all}");
    assert!(all.contains("the replay check found"), "{all}");
}

/// A transform after one that returned a Buffer takes that Buffer from the worker, which is
/// state between the calls: it is replayed with the transform before it.
#[test]
fn a_transform_handed_a_buffer_is_still_replayed() {
    if !has_node() {
        return;
    }
    let (note, all) = skipped_calls(
        r#"export default function (eleventyConfig) {
  eleventyConfig.addTransform("buf", (content) => Buffer.from(content + "!"));
  eleventyConfig.addTransform("type", (content) => typeof content + content);
  return { dir: { input: "src" } };
}
"#,
        THREE,
    );
    assert_eq!(note, None, "{all}");
    assert!(!all.contains("js-data-impure"), "{all}");
}

/// State kept on the function itself or on a built-in is shared by every call, also when it is
/// reached through another name: the transform is replayed, and the pages are numbered as 11ty
/// numbers them (#983).
#[test]
fn a_transform_that_keeps_state_on_a_function_or_a_built_in_is_still_replayed() {
    if !has_node() {
        return;
    }
    for transform in [
        "(content) => { Math.floor.n = (Math.floor.n || 0) + 1; return content + Math.floor.n; }",
        "(content) => { const m = Math; m.n = (m.n || 0) + 1; return content + m.n; }",
        "(content) => { const s = String; s.n = (s.n || 0) + 1; return content + s.n; }",
        "(content) => { content.trim.n = (content.trim.n || 0) + 1; return content + content.trim.n; }",
        "function stamp(content) { stamp.seen = stamp.seen || []; stamp.seen.push(1); return content + stamp.seen.length; }",
        "function stamp(content) { const s = stamp; s.n = (s.n || 0) + 1; return content + s.n; }",
    ] {
        let config = format!(
            "export default function (eleventyConfig) {{\n  eleventyConfig.addTransform(\"n\", {transform});\n  return {{ dir: {{ input: \"src\" }} }};\n}}\n"
        );
        let t = site(&config, THREE);
        let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
            .current_dir(t.path())
            .args(["build"])
            .env_remove("BRRRTY_NODE")
            .env("BRRRTY_JS_TRACE", "1")
            .output()
            .expect("run brrrty");
        let all = text(&o);
        assert!(o.status.success(), "{transform}\n{all}");
        assert!(
            !all.contains("calls neither read nor changed shared state"),
            "{transform}\n{all}"
        );
        for (page, want) in [("a", "Ax1"), ("b", "Bx2"), ("c", "Cx3")] {
            let got =
                fs::read_to_string(t.path().join(format!("_site/{page}/index.html"))).unwrap();
            assert_eq!(got.trim(), want, "{transform}\n{all}");
        }
    }
}

/// The calls of a menu filter, over a site whose menu is read in the layout of every page and in an
/// order 11ty doesn't fix, and what one page was given.
fn menu_calls(filter: &str, page: &str) -> (usize, String) {
    let config = format!(
        r#"export default function (c) {{
  c.addCollection('menu', (api) => api.getAll().filter((p) => p.data.order));
  c.addFilter('menu', {filter});
  return {{ dir: {{ input: 'src' }} }};
}}
"#
    );
    let layout = format!("{{{{ collections.menu | {page} | join(' ') }}}}");
    let mut files = vec![
        (
            "brrrty.config.rhai".to_string(),
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n".to_string(),
        ),
        ("src/_includes/l.njk".to_string(), layout),
    ];
    // A function in the data of one folder.
    for (dir, more) in [("a", ", go: () => 1"), ("b", "")] {
        files.push((
            format!("src/{dir}/{dir}.11tydata.cjs"),
            format!("module.exports = {{ from: '{dir}'{more} }};\n"),
        ));
    }
    for n in 1..=40 {
        let dir = if n % 2 == 1 { "a" } else { "b" };
        files.push((
            format!("src/{dir}/{n}.njk"),
            format!("---\nlayout: l.njk\ndate: 2024-01-01\norder: {n}\n---\nx"),
        ));
    }
    let files: Vec<(&str, &str)> = files.iter().map(|(p, b)| (&**p, &**b)).collect();
    let t = site(&config, &files);
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .args(["build"])
        .env_remove("BRRRTY_NODE")
        .env("BRRRTY_JS_TRACE", "1")
        .output()
        .expect("run brrrty");
    let all = text(&o);
    assert!(o.status.success(), "{filter} {page}\n{all}");
    let calls = all
        .lines()
        .filter_map(|l| l.split_once("function #")?.1.split_once(": "))
        .filter_map(|(_, rest)| rest.split_once(" calls")?.0.parse().ok())
        .max()
        .unwrap_or_else(|| panic!("no count of calls\n{all}"));
    let written = fs::read_to_string(t.path().join("_site/a/1/index.html")).unwrap();
    (calls, written)
}

/// A key a filter is given is known at each call: where it names nothing that could run code, the
/// call is shared as one with the key written out is (#1406).
#[test]
fn a_filter_given_the_key_it_sorts_by_is_called_as_often_as_one_that_names_it() {
    if !has_node() {
        return;
    }
    let sorted = |by: &str| {
        format!(
            "(list, key) => {{ {by}return [...list].sort((a, b) => (a.data[key] - b.data[key]) || (a.data.order - b.data.order)).map((p) => p.url); }}"
        )
    };
    let (named, want) = menu_calls(
        "(list) => [...list].sort((a, b) => a.data.order - b.data.order).map((p) => p.url)",
        "menu",
    );
    let (given, written) = menu_calls(&sorted(""), "menu('order')");
    assert_eq!(written, want);
    assert!(given <= named, "{given} calls, {named} with the key named");
    // A function in the data, what every object has, and a key that isn't the one it was given.
    for (filter, page) in [
        (sorted(""), "menu('go')"),
        (sorted(""), "menu('constructor')"),
        (sorted("key = key.trim(); "), "menu('order')"),
        (sorted("{ const key = 'order'; } "), "menu('order')"),
    ] {
        let (calls, written) = menu_calls(&filter, page);
        assert_eq!(written, want, "{filter} {page}");
        assert!(calls > named, "{filter} {page}: {calls} calls");
    }
}

/// A method borrowed from a built-in writes to what it is run on, here a function all calls share:
/// the transform isn't pure, so it is replayed in page order.
#[test]
fn a_transform_that_borrows_a_method_runs_in_page_order() {
    if !has_node() {
        return;
    }
    for borrow in [
        "[].push.call(content.trim, 1)",
        "[1].map([].push, content.trim)",
    ] {
        let config = format!(
            r#"export default function (eleventyConfig) {{
  eleventyConfig.addTransform("n", (content) => {{ const seen = content.trim[0]; try {{ {borrow}; }} catch (e) {{ }} return content + (seen || 0); }});
  return {{ dir: {{ input: "src" }} }};
}}
"#
        );
        let t = site(
            &config,
            &[("src/a.njk", "a"), ("src/b.njk", "b"), ("src/c.njk", "c")],
        );
        for _ in 0..10 {
            let _ = fs::remove_dir_all(t.path().join("_site"));
            let o = build(t.path());
            assert!(o.status.success(), "{borrow}: {}", text(&o));
            let pages = ["a", "b", "c"].map(|p| {
                fs::read_to_string(t.path().join("_site").join(p).join("index.html")).unwrap()
            });
            // (`map` hands `push` the item first, so the first item is the same number there.)
            assert_eq!(pages, ["a0", "b1", "c1"], "{borrow}: {}", text(&o));
        }
    }
}
