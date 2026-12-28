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
    const list = api.getFilteredByTag(\"post\");
    for (const p of list) {{ {body} }}
    return list;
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
