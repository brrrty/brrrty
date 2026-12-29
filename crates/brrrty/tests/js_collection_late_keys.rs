//! A config collection callback that reads or copies the `data` of items whose computed values
//! read the collections: 11ty runs the callbacks first, so the value is `""` there.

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

/// Two posts, a collection of the `item` made from each, the `computed` entries and `index`.
fn site(item: &str, computed: &str, index: &str) -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    let config = format!(
        "export default function (config) {{\n  config.addCollection(\"copies\", (api) =>\n    api.getFilteredByGlob(\"posts/*.md\").map((item) => ({item})),\n  );\n}}\n"
    );
    let computed = format!(
        "const n = (data) => (data.collections?.copies ?? []).length;\nexport default {{ {computed} }};\n"
    );
    for (rel, body) in [
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        ("package.json", "{\"private\":true,\"type\":\"module\"}"),
        ("eleventy.config.js", config.as_str()),
        ("_data/eleventyComputed.js", computed.as_str()),
        ("posts/one.md", "---\ntitle: One\n---\nTotal: {{ total }}\n"),
        ("posts/two.md", "---\ntitle: Two\n---\nTotal: {{ total }}\n"),
        ("index.njk", index),
    ] {
        let p = t.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }
    t
}

fn build(root: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(root)
        .arg("build")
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

fn written(t: &tempfile::TempDir, rel: &str) -> String {
    fs::read_to_string(t.path().join("_site").join(rel)).unwrap_or_default()
}

/// Bytes from 11ty 3.1.8: https://github.com/brrrty/corpus/actions/runs/51597960865
#[test]
fn a_copy_of_an_items_data_holds_an_empty_value_for_a_late_key() {
    if !has_node() {
        return;
    }
    let t = site(
        "{ url: item.url, data: { ...item.data } }",
        "total: n",
        "{% for c in collections.copies %}{{ c.url }} {{ c.data.title }} [{{ c.data.total }}]\n{% endfor %}total={{ total }}\n",
    );
    let o = build(t.path());
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    assert_eq!(
        written(&t, "index.html"),
        "/posts/one/ One []\n/posts/two/ Two []\ntotal=2\n"
    );
    assert_eq!(written(&t, "posts/one/index.html"), "<p>Total: 2</p>\n");
}

/// What the callback reads, itself or through another key: `""` in 11ty 2.0.1, 3.0.0 and 3.1.8
/// (https://github.com/brrrty/corpus/actions/runs/52421676244).
#[test]
fn a_collection_callback_reads_a_late_key_as_an_empty_string() {
    if !has_node() {
        return;
    }
    let t = site(
        "{ url: item.url, seen: JSON.stringify([item.data.total, item.data.twice, item.data.text, \"total\" in item.data]) }",
        "total: n, twice: (data) => data.total * 2, text: \"t={{ total }}\"",
        "{% for c in collections.copies %}{{ c.seen | safe }}{% endfor %} {{ total }}",
    );
    let o = build(t.path());
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    assert_eq!(
        written(&t, "index.html"),
        "[\"\",\"\",\"\",true][\"\",\"\",\"\",true] 2"
    );
}

/// 11ty shares a computed object with the page, so it shows the later value there; a list is `""`
/// in one version and the list of unrendered parts in another; and a key that had a value keeps it.
#[test]
fn a_late_key_that_holds_no_single_empty_value_is_still_refused() {
    if !has_node() {
        return;
    }
    for computed in [
        "total: { a: n }",
        "total: [\"{{ collections.copies.length }}\"]",
        "total: n, title: n",
    ] {
        let t = site(
            "{ url: item.url, data: { ...item.data } }",
            computed,
            "{% for c in collections.copies %}{{ c.url }}{% endfor %}",
        );
        let o = build(t.path());
        assert_eq!(o.status.code(), Some(1), "{computed}: {}", text(&o));
        assert!(
            text(&o).contains("of another page's `data`, which Brrrty can't supply"),
            "{computed}: {}",
            text(&o)
        );
    }
}

/// The copy holds `collections` too, which Brrrty doesn't hand over: reading it on the copy is
/// refused, never printed as nothing.
#[test]
fn collections_on_a_copy_of_an_items_data_is_refused_when_read() {
    if !has_node() {
        return;
    }
    for read in [
        "{{ c.data.collections.copies.length }}",
        "{% if c.data.collections %}yes{% else %}no{% endif %}",
        "{{ c.data.collections }}",
    ] {
        let t = site(
            "{ url: item.url, data: { ...item.data } }",
            "total: n",
            &format!("{{% for c in collections.copies %}}{read}{{% endfor %}}"),
        );
        let o = build(t.path());
        assert_eq!(o.status.code(), Some(1), "{read}: {}", text(&o));
        assert_eq!(written(&t, "index.html"), "", "{read}: {}", text(&o));
        assert!(text(&o).contains("collections"), "{read}: {}", text(&o));
    }
}
