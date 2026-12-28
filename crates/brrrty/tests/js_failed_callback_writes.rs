//! A collection callback that writes onto its items and then fails (brrrty#1235). 11ty's items are
//! live, so a page that reaches them another way shows what was written; Brrrty doesn't have it,
//! and must refuse the page rather than write it without. A page that reads none of those keys is
//! written.

use std::fs;
use std::process::Command;

fn has_node() -> bool {
    let found = Command::new("node").arg("--version").output().is_ok();
    assert!(found || std::env::var_os("CI").is_none(), "CI needs Node");
    found
}

/// Builds two posts and `files`, with collection `a` doing `body` to each post `p` it is given.
/// Gives a page's text (or `None`), and what the build printed.
fn built(body: &str, files: &[(&str, &str)]) -> (impl Fn(&str) -> Option<String> + use<>, String) {
    let callback = format!(
        "const list = api.getFilteredByTag(\"post\");
    for (const p of list) {{ {body} }}
    return list;"
    );
    built_with(&callback, files)
}

/// The same, with `callback` as the whole body of collection `a`'s function.
fn built_with(
    callback: &str,
    files: &[(&str, &str)],
) -> (impl Fn(&str) -> Option<String> + use<>, String) {
    let t = tempfile::tempdir().unwrap();
    let write = |path: &str, text: &str| {
        let path = t.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    };
    write("package.json", "{\"type\":\"commonjs\"}");
    write("brrrty.config.rhai", "config.set_js_config(\"node\");\n");
    write(
        "eleventy.config.js",
        &format!(
            "module.exports = (c) => {{
  c.addCollection(\"a\", (api) => {{
    {callback}
  }});
  return {{ dir: {{ input: \"src\" }} }};
}};\n"
        ),
    );
    for name in ["one", "two"] {
        write(
            &format!("src/p/{name}.md"),
            &format!("---\ntags: post\nmeta:\n  n: 0\nwords:\n  - a\n  - b\n---\n{name}\n"),
        );
    }
    for (path, text) in files {
        write(&format!("src/{path}"), text);
    }
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .arg("build")
        .current_dir(t.path())
        .output()
        .unwrap();
    assert!(!o.status.success(), "the callback fails");
    let out = format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    let read = move |page: &str| {
        fs::read_to_string(t.path().join("_site").join(page).join("index.html")).ok()
    };
    (read, out)
}

/// `y` reads only what no callback wrote.
const URLS: (&str, &str) = (
    "y.njk",
    "{% for p in collections.post %}({{ p.url }}){% endfor %}",
);

/// `body` fails, and a page printing `read` of each post is refused with the callback named.
#[track_caller]
fn refused(body: &str, read: &str) {
    let z = format!("{{% for p in collections.post %}}[{{{{ {read} }}}}]{{% endfor %}}");
    let (page, out) = built(body, &[("z.njk", &z), URLS]);
    assert_eq!(page("z"), None, "{body}: {out}");
    assert!(out.contains("z.njk"), "{body}: {out}");
    assert!(out.contains("collection `a`"), "{body}: {out}");
    assert_eq!(
        page("y").as_deref(),
        Some("(/p/one/)(/p/two/)"),
        "{body}: {out}"
    );
}

#[test]
fn a_page_that_reads_what_a_failed_callback_set_is_refused() {
    if !has_node() {
        return;
    }
    refused("p.k = 1; p.fn = () => 1;", "p.k");
    refused("p.data.k = 1; p.fn = () => 1;", "p.data.k");
    // Inside a value the item already has.
    refused("p.data.meta.n = 1; p.fn = () => 1;", "p.data.meta.n");
    refused("p.data.words.reverse(); p.fn = () => 1;", "p.data.words");
    // The callback throws after it wrote.
    refused("p.k = 1; if (p.url) throw new Error(\"no\");", "p.k");
}

#[test]
fn the_page_of_an_item_a_failed_callback_wrote_to_is_refused_where_it_reads_the_key() {
    if !has_node() {
        return;
    }
    let (page, out) = built(
        "p.data.k = 1; p.fn = () => 1;",
        &[("own.njk", "---\ntags: post\n---\n[{{ k }}]"), URLS],
    );
    assert_eq!(page("own"), None, "{out}");
    assert!(page("y").is_some(), "{out}");
}

/// Every way a callback can fail after it wrote keys Brrrty can follow: each of the pages that
/// reads one, on the item or on its `data`, is refused with the callback named.
#[test]
fn what_a_callback_wrote_is_withheld_however_it_fails() {
    if !has_node() {
        return;
    }
    for then in [
        // The result can't be passed on.
        "return l.map((p) => new Proxy(p, {}));",
        "const r = [...l]; r.z = () => 1; return r;",
        "return [new (class A { x = 1 })()];",
        "return [Symbol(\"s\")];",
        "return [new WeakMap()];",
        "return [() => 1];",
        // It reads what Brrrty can't supply, and catches that or not.
        "try { l[0].templateContent; } catch {} return l;",
        "return l.map((p) => p.templateContent);",
        "l.map((p) => p.data.late); return l;",
        // It throws, now or later.
        "throw new Error(\"no\");",
        "return Promise.reject(new Error(\"no\"));",
        "return Promise.resolve().then(() => { l[0].data.meta.n = 2; return l; });",
    ] {
        let callback = format!(
            "const l = api.getFilteredByTag(\"post\");
    for (const p of l) {{ p.k = 1; p.data.dk = 1; }}
    {then}"
        );
        let (page, out) = built_with(
            &callback,
            &[
                (
                    "own.njk",
                    "{% for p in collections.post %}[{{ p.k }}]{% endfor %}",
                ),
                (
                    "data.njk",
                    "{% for p in collections.post %}[{{ p.data.dk }}]{% endfor %}",
                ),
                (
                    "p/late.njk",
                    "---\ntags: post\neleventyComputed:\n  late: \"{{ collections.post.length }}\"\n---\nlate\n",
                ),
                URLS,
            ],
        );
        assert_eq!(page("own"), None, "{then}: {out}");
        assert_eq!(page("data"), None, "{then}: {out}");
        assert!(page("y").is_some(), "{then}: {out}");
        assert!(
            out.contains("own.njk") && out.contains("data.njk"),
            "{then}: {out}"
        );
        assert!(out.contains("collection `a` failed"), "{then}: {out}");
    }
}

#[test]
fn a_permalink_that_reads_such_a_key_is_refused_for_that_callback() {
    if !has_node() {
        return;
    }
    let (page, out) = built(
        "p.k = 1; p.fn = () => 1;",
        &[(
            "pag.njk",
            "---\npagination:\n  data: collections.post\n  size: 1\n  alias: q\npermalink: /pag/{{ q.k }}/{{ q.fileSlug }}/\n---\nx\n",
        )],
    );
    assert_eq!(page("pag/one"), None, "{out}");
    assert!(!out.contains("data file"), "{out}");
    assert!(
        out.contains("this page reads `k`, which a collection callback wrote before it failed")
            && out.contains("collection `a` failed"),
        "{out}"
    );
}

/// A `.11ty.js` template makes the order of `getAll()` unknown, so the callback is refused where it
/// writes onto those pages: all the keys it writes are withheld, not only the first.
#[test]
fn what_a_callback_writes_onto_pages_in_an_unknown_order_is_withheld() {
    if !has_node() {
        return;
    }
    let each =
        |read: &str| format!("{{% for p in collections.post %}}[{{{{ {read} }}}}]{{% endfor %}}");
    let (k, dk) = (each("p.k"), each("p.data.dk"));
    let second = "{% for p in collections.post %}{% if p.fileSlug == \"two\" %}[{{ p.k }}]{% endif %}{% endfor %}";
    for callback in [
        "for (const p of api.getAll()) { p.k = 1; p.data.dk = 1; } return [];",
        "const l = api.getAll(); for (const p of l) { p.k = 1; p.data.dk = 1; } for (const p of l) p.fn = () => 1; return [];",
        "for (const p of api.getFilteredByTag(\"post\")) { p.k = 1; p.data.dk = 1; } return api.getAll();",
    ] {
        let (page, out) = built_with(
            callback,
            &[
                (
                    "js.11ty.js",
                    "module.exports = class { data() { return { permalink: \"/js/\" }; } render() { return \"js\"; } };",
                ),
                ("own.njk", &k),
                ("data.njk", &dk),
                ("second.njk", second),
                URLS,
            ],
        );
        for name in ["own", "data", "second"] {
            assert_eq!(page(name), None, "{name}: {callback}: {out}");
        }
        assert!(page("y").is_some(), "{callback}: {out}");
        assert!(out.contains("collection `a` failed"), "{callback}: {out}");
    }
}
