//! A message names the function it is about by its place in a file, which Node's inspector is asked
//! for: it first goes over all the code that is loaded, tens of milliseconds each time. So not for
//! a page's draft, which is thrown away and rendered again (brrrty#1337).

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

const LOOKED_UP: &str = "note: the inspector was asked where a function is";

/// Two posts and `files`, built with `config` in the config's function: whether it built, what it
/// printed with the trace on, and the page `a`.
fn build(config: &str, files: &[(&str, &str)]) -> (bool, String, String) {
    let t = tempfile::tempdir().unwrap();
    let config = format!(
        "module.exports = (c) => {{\n{config}\n  return {{ dir: {{ input: \"src\" }} }};\n}};\n"
    );
    let base = [
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        ("eleventy.config.js", config.as_str()),
        ("package.json", "{\"type\":\"commonjs\"}"),
        (
            "src/p/one.md",
            "---\ntags: post\ndate: 2020-01-01\n---\nfirst\n",
        ),
        (
            "src/p/two.md",
            "---\ntags: post\ndate: 2020-01-02\n---\nsecond\n",
        ),
    ];
    for (rel, body) in base.iter().chain(files) {
        let p = t.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }
    let out = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .args(["build", "--no-order-check"])
        .env_remove("BRRRTY_NODE")
        .env("BRRRTY_JS_TRACE", "1")
        .output()
        .expect("run brrrty");
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
        fs::read_to_string(t.path().join("_site/a/index.html")).unwrap_or_default(),
    )
}

/// The message's words, however its lines are wrapped.
fn words(out: &str) -> String {
    out.split_whitespace()
        .filter(|w| *w != "│")
        .collect::<Vec<_>>()
        .join(" ")
}

const CONTENTS: &str = "collections.post.map((p) => p.templateContent.trim()).join(\"\")";

#[test]
fn a_draft_of_an_extensions_page_looks_no_function_up() {
    if !has_node() {
        return;
    }
    let config = format!(
        "  c.addTemplateFormats(\"up\");\n  c.addExtension(\"up\", {{ compile: (text) => async (data) => text.trim() + data.{CONTENTS} }});"
    );
    let (built, out, page) = build(&config, &[("src/a.up", "All: ")]);
    assert!(built, "{out}");
    assert_eq!(page, "All:<p>first</p><p>second</p>");
    assert!(out.contains("1 reads were refused"), "no draft: {out}");
    assert!(!out.contains(LOOKED_UP), "{out}");
}

#[test]
fn a_draft_that_calls_a_filter_looks_no_function_up() {
    if !has_node() {
        return;
    }
    let config = "  c.addFilter(\"contents\", (list) => list.map((p) => p.templateContent.trim()).join(\"\"));";
    let (built, out, page) = build(
        config,
        &[("src/a.njk", "{{ collections.post | contents | safe }}")],
    );
    assert!(built, "{out}");
    assert_eq!(page, "<p>first</p><p>second</p>");
    assert!(out.contains("reads were refused"), "no draft: {out}");
    assert!(!out.contains(LOOKED_UP), "{out}");
}

/// The same read where no page renders: the refusal stays, and says which function it is about.
#[test]
fn a_refused_read_of_content_that_stays_names_the_functions_place() {
    if !has_node() {
        return;
    }
    let config = format!(
        "  c.addGlobalData(\"eleventyComputed.all\", () => function all(data) {{ return data.{CONTENTS}; }});"
    );
    let (built, out, _) = build(&config, &[("src/a.njk", "{{ all }}")]);
    assert!(!built, "{out}");
    assert!(
        words(&out).contains("the function `all` (eleventy.config.js:2:"),
        "{out}"
    );
    assert!(!out.contains('\u{1}'), "{out}");
}

/// A draft that also changes what it is given: what 11ty shares is changed whether or not the page
/// renders again, so that message is shown, with the place.
#[test]
fn a_draft_that_writes_names_the_functions_place() {
    if !has_node() {
        return;
    }
    let config = format!(
        "  c.addTemplateFormats(\"up\");\n  c.addExtension(\"up\", {{ compile: (text) => async (data) => {{ data.collections.post[0].data.seen = 1; return data.{CONTENTS}; }} }});"
    );
    let (built, out, _) = build(
        &config,
        &[
            ("src/a.up", "x"),
            ("src/b.njk", "{{ collections.post[0].data.seen }}"),
        ],
    );
    assert!(!built, "{out}");
    assert!(
        words(&out)
            .contains("the `up` extension's compiled render function (eleventy.config.js:3:"),
        "{out}"
    );
    assert!(!out.contains('\u{1}'), "{out}");
}

/// Two folders' data files, so the order of the names in `collections` changes from build to build
/// in 11ty, and a filter that lists them.
const NAMES: [(&str, &str); 5] = [
    (
        "brrrty.config.rhai",
        "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
    ),
    ("src/x/x.11tydata.js", "module.exports = { tags: ['x'] };"),
    ("src/x/a.md", "x"),
    ("src/y/y.11tydata.js", "module.exports = { tags: ['y'] };"),
    ("src/y/b.md", "y"),
];

const LISTS: &str = "  c.addFilter(\"keys\", (o) => Object.keys(o));";

/// A function that lists the names is refused, and the page renders again in every order. Where
/// that shows nothing, no one sees the refusal, so no place is looked up (brrrty#1028).
#[test]
fn a_names_listing_that_every_order_agrees_on_looks_no_function_up() {
    if !has_node() {
        return;
    }
    let mut files = NAMES.to_vec();
    files.push((
        "src/a.njk",
        "{% set k = collections | keys %}{{ k | length }}",
    ));
    let (built, out, page) = build(LISTS, &files);
    assert!(built, "{out}");
    assert_eq!(page, "4");
    assert!(!out.contains(LOOKED_UP), "{out}");
}

/// Where the orders differ the page is refused, and the message still says where the function is.
#[test]
fn a_names_listing_that_shows_the_order_names_the_functions_place() {
    if !has_node() {
        return;
    }
    let mut files = NAMES.to_vec();
    files.push(("src/a.njk", "{{ collections | keys | join(' ') }}"));
    let (built, out, _) = build(LISTS, &files);
    assert!(!built, "{out}");
    assert!(
        words(&out).contains("the function (eleventy.config.js:2:")
            || words(&out).contains("(eleventy.config.js:2:"),
        "{out}"
    );
    assert!(!out.contains('\u{1}'), "{out}");
}
