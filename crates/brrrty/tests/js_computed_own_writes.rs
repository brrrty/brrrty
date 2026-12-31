//! A computed function that writes into an object of its own page's front matter: 11ty keeps the
//! write in the page's data, so every later reader of the page sees it. Expected bytes from 11ty
//! 3.1.8 (https://github.com/brrrty/corpus/actions/runs/52825359462,
//! https://github.com/brrrty/corpus/actions/runs/52897303365) and 2.0.1
//! (https://github.com/brrrty/corpus/actions/runs/52897421494).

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

/// Whether the build passed, what it said, and each written page's text.
fn build(files: &[(&str, &str)]) -> (bool, String, Vec<(String, String)>) {
    let t = tempfile::tempdir().unwrap();
    let base = [
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        ("package.json", "{\"type\":\"commonjs\"}"),
    ];
    let config = "module.exports = () => ({ dir: { input: \"src\" } });\n";
    let given = files.iter().any(|(rel, _)| *rel == "eleventy.config.js");
    let default = (!given).then_some(("eleventy.config.js", config));
    for (rel, body) in base.iter().chain(&default).chain(files) {
        let p = t.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .arg("build")
        .env_remove("BRRRTY_NODE")
        .output()
        .expect("run brrrty");
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    let mut pages = Vec::new();
    let mut dirs = vec![t.path().join("_site")];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(dir).into_iter().flatten() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                dirs.push(path);
                continue;
            }
            let rel = path.strip_prefix(t.path().join("_site")).unwrap();
            let text = fs::read_to_string(&path).unwrap().trim().to_string();
            pages.push((rel.to_string_lossy().replace('\\', "/"), text));
        }
    }
    pages.sort();
    (o.status.success(), said, pages)
}

fn built(files: &[(&str, &str)], expected: &[(&str, &str)]) {
    let (ok, said, pages) = build(files);
    assert!(ok, "{said}");
    let expected: Vec<(String, String)> = expected
        .iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect();
    assert_eq!(pages, expected, "{said}");
}

const REFS: &str = "---\nrefs:\n  - author:\n      url: old\n---\n";

fn computed(body: &str) -> String {
    format!("module.exports = {{ eleventyComputed: {{ got: (data) => {{ {body} }} }} }};\n")
}

const WRITE: &str = "data.refs[0].author.url = \"new\"; return 1;";

/// The issue's case: the function copies the outer object, then writes into one inside it.
#[test]
fn a_write_into_the_pages_own_nested_data_is_followed() {
    if !has_node() {
        return;
    }
    let data = r#"const first = (o, key) => { if (o && Array.isArray(o[key])) o[key] = o[key][0]; };
module.exports = {
  eleventyComputed: {
    reply: (data) => {
      const found = { ...data.refs?.[0] };
      first(found, "url");
      first(found.author, "url");
      return { name: found.author?.name, url: found.author?.url };
    },
  },
};
"#;
    let post = "---\ndate: 2024-01-01\ntags: post\nrefs:\n  - url: [/x/, /y/]\n    author:\n      name: Ann\n      url: [/ann/, /ann2/]\n---\n{{ reply.name }} {{ reply.url }} {{ refs[0].url | join(\",\") }} {{ refs[0].author.url }}\n";
    let list = "---\ndate: 2024-01-02\n---\n{% for p in collections.post %}{{ p.data.refs[0].author.url }}{% endfor %}\n";
    built(
        &[
            ("src/posts/posts.11tydata.js", data),
            ("src/posts/a.njk", post),
            ("src/list.njk", list),
        ],
        &[
            ("list/index.html", "/ann/"),
            ("posts/a/index.html", "Ann /ann/ /x/,/y/ /ann/"),
        ],
    );
}

/// Functions and strings that run after the write read what it left, and another page with the
/// same front matter keeps its own.
#[test]
fn later_computed_values_read_the_write() {
    if !has_node() {
        return;
    }
    let data = "module.exports = { eleventyComputed: { got: (data) => { data.refs[0].author.url = \"new\"; return 1; }, two: (data) => data.refs[0].author.url, three: \"{{ refs[0].author.url }}-{{ two }}\" } };\n";
    let a = format!("{REFS}{{{{ got }}}} {{{{ two }}}} {{{{ three }}}}\n");
    let b = format!("{REFS}{{{{ refs[0].author.url }}}}\n");
    built(
        &[
            ("src/a.11tydata.js", data),
            ("src/a.njk", &a),
            ("src/b.njk", &b),
        ],
        &[("a/index.html", "1 new new-new"), ("b/index.html", "old")],
    );
}

/// A collection callback sees it, in the item's `data` and its `template.frontMatter` (11ty 2.0.1;
/// 3.1.8 doesn't let a callback read `frontMatter` there).
#[test]
fn a_collection_callback_reads_the_write() {
    if !has_node() {
        return;
    }
    let config = "module.exports = (c) => { c.addCollection(\"seen\", (api) => api.getFilteredByTag(\"post\").map((p) => p.data.refs[0].author.url + \" \" + p.template.frontMatter.data.refs[0].author.url)); return { dir: { input: \"src\" } }; };\n";
    let a = format!(
        "---\ntags: post\n{}{{{{ got }}}}\n",
        REFS.trim_start_matches("---\n")
    );
    built(
        &[
            ("eleventy.config.js", config),
            ("src/a.11tydata.js", &computed(WRITE)),
            ("src/a.njk", &a),
            ("src/l.njk", "{{ collections.seen | join(\",\") }}\n"),
        ],
        &[("a/index.html", "1"), ("l/index.html", "new new")],
    );
}

fn refused(files: &[(&str, &str)]) {
    let (ok, said, pages) = build(files);
    assert!(!ok, "{pages:?}");
    assert!(
        said.contains("changes the data it is given"),
        "{said}\n{pages:?}"
    );
    assert!(
        pages.iter().all(|(path, _)| path != "a/index.html"),
        "{pages:?}"
    );
}

/// An object other pages have too, or one 11ty's pages would share, isn't followed.
#[test]
fn a_write_into_data_that_is_not_the_pages_alone_is_refused() {
    if !has_node() {
        return;
    }
    let a = format!("{REFS}{{{{ got }}}}\n");
    let write = computed(WRITE);
    let dir = "{\"refs\":[{\"author\":{\"url\":\"dir\"}}]}";
    // A directory data file's object, alone and merged with the front matter's.
    refused(&[
        ("src/a.11tydata.js", &write),
        ("src/src.11tydata.json", dir),
        ("src/a.njk", "{{ got }}\n"),
    ]);
    refused(&[
        ("src/a.11tydata.js", &write),
        ("src/src.11tydata.json", dir),
        ("src/a.njk", &a),
    ]);
    // Global data.
    refused(&[
        (
            "src/a.11tydata.js",
            &computed("data.g.o.url = \"new\"; return 1;"),
        ),
        ("src/_data/g.json", "{\"o\":{\"url\":\"old\"}}"),
        ("src/a.njk", "{{ got }}\n"),
    ]);
    // A layout's front matter.
    refused(&[
        ("src/a.11tydata.js", &write),
        ("src/_includes/l.njk", &format!("{REFS}{{{{ content }}}}")),
        ("src/a.njk", "---\nlayout: l.njk\n---\n{{ got }}\n"),
    ]);
    // Every page of a pagination has the template's front matter.
    let paged = "---\nrefs:\n  - author:\n      url: old\npagination:\n  data: n\n  size: 1\nn: [1, 2]\n---\n{{ got }}\n";
    refused(&[("src/a.11tydata.js", &write), ("src/a.njk", paged)]);
    // One object in two places: 11ty changes both.
    let alias = "---\nrefs:\n  - author: &x\n      url: old\nother:\n  - *x\n---\n{{ got }}\n";
    refused(&[("src/a.11tydata.js", &write), ("src/a.njk", alias)]);
}
