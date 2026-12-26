//! Filters that sort a list the pages share in place (brrrty#1122). What Brrrty follows is in the
//! fixture `js-sort-in-place`, built with real 11ty 3.1.8; these are the cases around it, where a
//! page must be refused rather than written in the wrong order.

use std::fs;
use std::process::Command;

fn has_node() -> bool {
    let found = Command::new("node").arg("--version").output().is_ok();
    assert!(found || std::env::var_os("CI").is_none(), "CI needs Node");
    found
}

/// Builds three posts and `files` with `config` in the config function. Gives a page's text (or
/// `None`), and what the build printed.
fn built(
    config: &str,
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
            "module.exports = function (c) {{
  const by = (list) => list.sort((a, b) => b.data.rank - a.data.rank);
  c.addFilter(\"byRank\", by);
  c.addFilter(\"titles\", (l) => l.map((p) => p.data.title).join());
  {config}
  return {{ dir: {{ input: \"src\" }} }};
}};\n"
        ),
    );
    for (title, rank) in [("one", 2), ("two", 3), ("three", 1)] {
        write(
            &format!("src/p/{title}.md"),
            &format!("---\ntitle: {title}\nrank: {rank}\ndate: 2024-01-01\ntags: post\n---\nx\n"),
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

const SORTS: &str = "{{ collections.post | byRank | titles }}";
const READS: &str = "{{ collections.post | titles }}";

#[test]
fn a_list_sorted_after_a_wait_is_refused() {
    if !has_node() {
        return;
    }
    let (page, out) = built(
        "c.addFilter(\"later\", async (l) => { await 1; return by(l).length; });
  c.addFilter(\"now\", async (l) => by(l).length);",
        &[
            ("a.njk", "{{ collections.post | later }}"),
            ("b.njk", "{{ collections.post | now }}"),
            ("c.njk", READS),
        ],
    );
    for p in ["a", "b", "c"] {
        assert_eq!(page(p), None, "{p}: {out}");
    }
    assert!(out.contains("changes the data it is given"), "{out}");
}

#[test]
fn a_sort_with_another_change_or_a_result_that_holds_the_list_is_refused() {
    if !has_node() {
        return;
    }
    let (page, out) = built(
        "c.addFilter(\"wrap\", (l) => ({ l: by(l) }));
  c.addFilter(\"mark\", (l) => { by(l)[0].seen = 1; return \"m\"; });",
        &[
            (
                "a.njk",
                "{% set w = collections.post | wrap %}{{ w.l | titles }}",
            ),
            ("b.njk", "{{ collections.post | mark }}"),
            ("c.njk", READS),
        ],
    );
    for p in ["a", "b", "c"] {
        assert_eq!(page(p), None, "{p}: {out}");
    }
}

#[test]
fn a_list_the_sites_code_made_is_refused() {
    if !has_node() {
        return;
    }
    let (page, out) = built(
        "c.addFilter(\"up\", (l) => l.sort().join());",
        &[
            ("_data/d.js", "module.exports = { list: [2, 1] };\n"),
            ("_data/e.json", "{\"list\":[2,1]}"),
            // No part of the build.
            ("../scripts/edit.js", "data.e.list.push(1);\n"),
            ("a.njk", "{{ d.list | up }}"),
            ("b.njk", "{{ e.list | up }}"),
            ("c.njk", "{{ e.list }}"),
        ],
    );
    assert_eq!(page("a"), None, "{out}");
    assert_eq!(page("b").as_deref(), Some("1,2"), "{out}");
    assert_eq!(page("c").as_deref(), Some("1,2"), "{out}");
}

/// The pages' own data has the list as the sort left it, but the collection items' data doesn't:
/// real 11ty 3.1.8 writes `1,2,3` for `b` (corpus probe `1122-g1`).
#[test]
fn a_data_files_list_that_is_read_through_an_items_data_is_refused() {
    if !has_node() {
        return;
    }
    let up = "c.addFilter(\"up\", (l) => l.sort().join());";
    let first = "c.addFilter(\"first\", (l) => l[0].data?.[\"nums\"].list.join());";
    for (config, reads) in [
        ("", "{{ collections.post[0].data.nums.list }}"),
        ("", "{{ collections.post[0]['data'].nums.list }}"),
        (first, "{{ collections.post | first }}"),
    ] {
        let (page, out) = built(
            &format!("{up}\n  {config}"),
            &[
                ("_data/nums.json", "{\"list\":[3,1,2]}"),
                ("a.njk", "{{ nums.list | up }}"),
                ("b.njk", reads),
            ],
        );
        assert_eq!(page("a"), None, "{reads}: {out}");
        assert!(out.contains("changes the data it is given"), "{out}");
    }
}

/// Every layout that sorts the list shows the same; one that only reads it, when 11ty may render
/// it before or after them, isn't known. The content of every page comes before any layout.
#[test]
fn a_layout_that_reads_a_list_other_layouts_sort_is_refused() {
    if !has_node() {
        return;
    }
    let sorts = format!("<b>{SORTS}</b>{{{{ content | safe }}}}");
    let reads = format!("<i>{READS}</i>{{{{ content | safe }}}}");
    let a = format!("---\nlayout: s.njk\n---\n{READS}");
    let (page, out) = built(
        "",
        &[
            ("_includes/s.njk", &sorts),
            ("_includes/r.njk", &reads),
            ("a.njk", &a),
            ("b.njk", "---\nlayout: s.njk\n---\nb"),
            ("c.njk", "---\nlayout: r.njk\n---\nc"),
        ],
    );
    assert_eq!(
        page("a").as_deref(),
        Some("<b>two,one,three</b>one,three,two"),
        "{out}"
    );
    assert_eq!(page("b").as_deref(), Some("<b>two,one,three</b>b"), "{out}");
    assert_eq!(page("c"), None, "{out}");
    assert!(
        out.contains("a layout of this page reads the collection `post`"),
        "{out}"
    );
}

/// Its place among the other pages is file-read timing.
#[test]
fn a_sort_is_refused_where_a_javascript_template_may_read_the_list() {
    if !has_node() {
        return;
    }
    let js = "module.exports = class { render(d) { return String(d.collections.all.length); } };";
    let (page, out) = built("", &[("a.njk", SORTS), ("b.njk", READS), ("z.11ty.js", js)]);
    assert_eq!(page("a"), None, "{out}");
    assert_eq!(page("b"), None, "{out}");
}

/// The content of every page is rendered before any layout, so a refused sort reaches the layouts
/// of the pages before it too.
#[test]
fn a_layout_of_a_page_before_a_refused_sort_is_refused() {
    if !has_node() {
        return;
    }
    let reads = format!("{READS}{{{{ content | safe }}}}");
    let twice = format!("{SORTS} {READS}");
    let (page, out) = built(
        "",
        &[
            ("_includes/r.njk", &reads),
            ("a.njk", "---\nlayout: r.njk\n---\na"),
            ("b.njk", READS),
            ("c.liquid", "c"),
            ("d.njk", &twice),
        ],
    );
    assert_eq!(page("d"), None, "{out}");
    assert_eq!(page("a"), None, "{out}");
    assert_eq!(page("b").as_deref(), Some("one,three,two"), "{out}");
}
