//! When 11ty gives a computed value or a permalink the collections. It holds back only a computed
//! value that names a `collections.x` (`isUsesStartsWith(entry, "collections.")`); any other read
//! runs while the template is expanded, on the collections made so far.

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

const CONFIG: &str = r#"module.exports = function (c) {
  c.addCollection("posts", (api) => api.getFilteredByGlob("./src/posts/*.md"));
  c.addCollection("cats", () => ["a", "b"]);
  c.addShortcode("graph", (list) => { let n = 0; for (const p of list) n += p.date.getUTCDate(); return `graph ${n}`; });
  c.addFilter("names", (o) => (o && typeof o === "object" ? Object.keys(o).join(",") : String(o)));
  return { dir: { input: "src" } };
};
"#;

/// Three posts tagged `Red`, one of them `Blue` too, and `files`.
fn site(files: &[(&str, &str)]) -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    let post = |n: usize, tags: &str| {
        format!("---\ntitle: P{n}\ndate: 2020-01-0{n}\ntags: [{tags}]\n---\nx\n")
    };
    let (p1, p2, p3) = (post(1, "Red"), post(2, "Red, Blue"), post(3, "Red"));
    let base = [
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        ("eleventy.config.js", CONFIG),
        ("package.json", "{\"type\":\"commonjs\"}"),
        ("src/posts/p1.md", p1.as_str()),
        ("src/posts/p2.md", p2.as_str()),
        ("src/posts/p3.md", p3.as_str()),
    ];
    for (rel, body) in base.iter().chain(files) {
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

/// Functions read the collections made so far too, unless 11ty saw them name one (bytes from 11ty
/// 3.1.8 and 3.0.0: https://github.com/brrrty/corpus/actions/runs/51914739964,
/// https://github.com/brrrty/corpus/actions/runs/51914746532).
#[test]
fn a_function_that_lists_the_collections_gets_those_made_so_far() {
    if !has_node() {
        return;
    }
    let mixed = "---js\n{\n  eleventyExcludeFromCollections: true,\n  pagination: { data: \"collections.cats\", size: 1, alias: \"cat\" },\n  permalink: \"mixed/{{ cat }}.txt\",\n  eleventyComputed: {\n    k: (d) => Object.keys(d.collections).join(\",\"),\n    s: \"{{ collections['Red'] | length }}{{ collections['posts'] | length }}\",\n    late: (d) => d.collections.posts.length,\n  },\n}\n---\nk={{ k }}\ns={{ s }}\nlate={{ late }}\n";
    for (version, names) in [("3.1.8", "Red,Blue,cats"), ("3.0.0", "all,Red,Blue,cats")] {
        let package = format!("{{\"name\":\"@11ty/eleventy\",\"version\":\"{version}\"}}");
        let t = site(&[
            ("src/mixed.njk", mixed),
            ("node_modules/@11ty/eleventy/package.json", &package),
        ]);
        let out = text(&build(t.path()));
        for cat in ["a", "b"] {
            let page = fs::read_to_string(t.path().join(format!("_site/mixed/{cat}.txt")))
                .unwrap_or_else(|e| panic!("{version} {cat}: {e}: {out}"));
            assert_eq!(
                page,
                format!("k={names}\ns=30\nlate=3\n"),
                "{version} {cat}"
            );
        }
    }
}

/// On a page that paginates no collection, 11ty runs these before most collections are made, and
/// which ones are there follows its template order. Brrrty refuses the page; it used to write
/// the final collections there, with exit 0.
#[test]
fn a_first_round_read_outside_a_collection_pagination_is_refused() {
    if !has_node() {
        return;
    }
    for (what, file, body) in [
        (
            "a bracket read in Nunjucks",
            "src/n.njk",
            "---\ntag: Red\neleventyComputed:\n  n: \"{{ collections[tag] | length }}\"\n---\n{{ n }}",
        ),
        (
            "the whole object in Nunjucks",
            "src/n.njk",
            "---\neleventyComputed:\n  n: \"{{ collections | names }}\"\n---\n{{ n }}",
        ),
        (
            "the whole object in Liquid",
            "src/n.liquid",
            "---\neleventyComputed:\n  n: \"{{ collections | names }}\"\n---\n{{ n }}",
        ),
        (
            "a function that lists them",
            "src/n.njk",
            "---js\n{ eleventyComputed: { n: (d) => Object.keys(d.collections).join() } }\n---\n{{ n }}",
        ),
    ] {
        let t = site(&[(file, body)]);
        let o = build(t.path());
        let out = text(&o);
        assert!(!o.status.success(), "{what}: {out}");
        assert!(out.contains(file), "{what}: {out}");
        assert!(out.contains("reads `collections`"), "{what}: {out}");
        assert!(
            !t.path().join("_site/n/index.html").exists(),
            "{what}: {out}"
        );
    }
}

/// A function that takes `collections` out of the data and doesn't look inside is no different for
/// what is in there.
#[test]
fn a_function_that_only_takes_the_collections_out_of_the_data_runs() {
    if !has_node() {
        return;
    }
    let t = site(&[(
        "src/n.njk",
        "---js\n{\n  title: \"T\",\n  eleventyComputed: {\n    n: ({ collections, title }) => title,\n    has: (d) => Boolean(d.collections) + typeof d.collections,\n  },\n}\n---\n{{ n }} {{ has }}",
    )]);
    let o = build(t.path());
    let page = fs::read_to_string(t.path().join("_site/n/index.html"));
    assert_eq!(
        page.unwrap_or_else(|e| panic!("{e}: {}", text(&o))),
        "T trueobject"
    );
    assert!(o.status.success(), "{}", text(&o));
}

/// A page whose own code fails on `collections` that another page's problem left out isn't blamed:
/// the error to fix is the other page's.
#[test]
fn a_shortcode_that_fails_on_missing_collections_points_at_the_first_problem() {
    if !has_node() {
        return;
    }
    let t = site(&[
        (
            "src/graph.liquid",
            "---\npermalink: graph.txt\neleventyExcludeFromCollections: true\n---\n{% graph collections.posts %}",
        ),
        (
            "src/bad.liquid",
            "---\npagination:\n  data: collections.cats\n  size: 1\npermalink: \"{% nope %}\"\n---\nx",
        ),
    ]);
    let o = build(t.path());
    let out = text(&o);
    assert!(!o.status.success(), "{out}");
    assert!(out.contains("src/bad.liquid"), "{out}");
    assert!(!out.contains("is not iterable"), "{out}");
    assert!(
        out.contains(
            "this page uses `collections`, but a template that paginates a collection failed"
        ),
        "{out}"
    );
}

/// Each tag's own page, with its count in a computed value.
const TAG_PAGE: &str = "---\npagination:\n  data: collections\n  size: 1\n  alias: tag\n  filter: [all, posts, cats]\npermalink: \"t/{{ tag }}.txt\"\neleventyExcludeFromCollections: true\neleventyComputed:\n  n: \"{{ tag }} {{ collections[tag] | size }}\"\n---\n{{ n }}";

/// With JavaScript data files, 11ty adds its templates in an order Brrrty can't know. Each tag's
/// page is the same in all of them.
#[test]
fn a_tag_page_counts_its_collection_when_the_template_order_is_not_known() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("src/tags.liquid", TAG_PAGE),
        ("src/a/a.11tydata.js", "module.exports = { from: 'a' };"),
        ("src/b/b.11tydata.js", "module.exports = { from: 'b' };"),
        (
            "src/a/one.md",
            "---\ndate: 2021-01-01\ntags: [Blue]\n---\nx",
        ),
        (
            "src/b/two.md",
            "---\ndate: 2021-01-02\ntags: [Green, Blue]\n---\nx",
        ),
    ]);
    let out = text(&build(t.path()));
    for (tag, count) in [("Red", 3), ("Blue", 3), ("Green", 1)] {
        let page = fs::read_to_string(t.path().join(format!("_site/t/{tag}.txt")))
            .unwrap_or_else(|e| panic!("{tag}: {e}: {out}"));
        assert_eq!(page, format!("{tag} {count}"));
    }
}

/// With a Rhai config, a name Brrrty doesn't have may be a collection only the 11ty config adds.
#[test]
fn a_collection_the_rhai_config_does_not_have_is_refused_in_the_first_round_too() {
    let rhai = "config.add_collection(\"posts\", |api| api.get_filtered_by_tag(\"Red\"));\nconfig.add_collection(\"cats\", |api| [\"a\", \"b\"]);\n#{ dir: #{ input: \"src\" } }\n";
    let gone = TAG_PAGE.replace("collections[tag]", "collections['gone']");
    for (page, builds) in [(TAG_PAGE, true), (gone.as_str(), false)] {
        let t = site(&[("src/tags.liquid", page), ("brrrty.config.rhai", rhai)]);
        let out = text(&build(t.path()));
        let red = fs::read_to_string(t.path().join("_site/t/Red.txt"));
        if builds {
            assert_eq!(red.unwrap_or_else(|e| panic!("{e}: {out}")), "Red 3");
        } else {
            assert!(red.is_err(), "{out}");
            assert!(out.contains("`collections.gone`"), "{out}");
        }
    }
}

/// A page that paginates `data` in one go, dated after the posts.
fn late_page(data: &str, permalink: &str, front: &str, body: &str) -> String {
    let filter = if data == "collections" {
        "  filter: []\n"
    } else {
        ""
    };
    format!(
        "---\ndate: 2020-02-01\npagination:\n  data: {data}\n  size: 1000\n  alias: tag\n{filter}permalink: \"{permalink}\"\n{front}---\n{body}"
    )
}

const EXCLUDED: &str = "eleventyExcludeFromCollections: true\n";

/// Build `files` as 11ty `version` with `urls` and a collection of every page, and read `page`.
fn late_build(version: &str, files: &[(&str, &str)], page: &str) -> String {
    let package = format!("{{\"name\":\"@11ty/eleventy\",\"version\":\"{version}\"}}");
    let config = CONFIG.replace(
        "  return {",
        "  c.addCollection(\"every\", (api) => api.getAllSorted());\n  c.addFilter(\"urls\", (l) => (Array.isArray(l) ? l.map((p) => p.url).join(\",\") : String(l)));\n  return {",
    );
    let mut all = vec![
        ("eleventy.config.js", config.as_str()),
        ("node_modules/@11ty/eleventy/package.json", &package),
    ];
    all.extend_from_slice(files);
    let t = site(&all);
    let out = text(&build(t.path()));
    fs::read_to_string(t.path().join("_site").join(page))
        .unwrap_or_else(|e| panic!("{version} {page}: {e}: {out}"))
}

const POSTS: &str = "/posts/p1/,/posts/p2/,/posts/p3/";

/// 11ty 3.0.0 and before run the templates that paginate `collections`, then those that paginate
/// `collections.all`, each as a graph: the ones in `all`, then `all`, then the excluded ones
/// (bytes from 11ty 2.0.1: https://github.com/brrrty/corpus/actions/runs/51923855705, and with
/// tags on 3.0.0: https://github.com/brrrty/corpus/actions/runs/51925525692).
#[test]
fn an_excluded_late_template_reads_all_with_the_late_pages_in_it() {
    if !has_node() {
        return;
    }
    let computed = "eleventyComputed:\n  a: \"{{ collections['all'] | urls }}\"\n";
    // 3.0.0 has an excluded template without tags in `all`, so only a tagged one comes after it.
    for (version, tags) in [("2.0.1", ""), ("3.0.0", "tags: [Zed]\n")] {
        for ext in ["njk", "liquid"] {
            let (a, m) = (format!("src/a.{ext}"), format!("src/m.{ext}"));
            let size = if ext == "njk" { "length" } else { "size" };
            let perm = format!("a-{{{{ collections.all | {size} }}}}.txt");
            let front = format!("{EXCLUDED}{tags}");
            let with_all = format!("{POSTS},/m.txt");
            for (data, permalink, front, body, page, expected) in [
                (
                    "collections",
                    "a.txt",
                    format!("{front}{computed}"),
                    "{{ a }}",
                    "a.txt",
                    with_all.as_str(),
                ),
                ("collections", &perm, front.clone(), "a", "a-4.txt", "a"),
                (
                    "collections.all",
                    "a.txt",
                    front.clone(),
                    "{{ tag | urls }}",
                    "a.txt",
                    &with_all,
                ),
            ] {
                let files = [
                    (a.as_str(), late_page(data, permalink, &front, body)),
                    (m.as_str(), late_page(data, "m.txt", "", "m")),
                ];
                let files = files.each_ref().map(|(f, b)| (*f, b.as_str()));
                assert_eq!(
                    late_build(version, &files, page),
                    expected,
                    "{version} {ext} {data} {permalink}"
                );
            }
        }
    }
}

/// `eleventyImport.collections` is in those graphs too: the collection is made again, with the late
/// pages in it, before the template that imports it (from 11ty 2.0.1 and 3.0.0:
/// https://github.com/brrrty/corpus/actions/runs/51925525855,
/// https://github.com/brrrty/corpus/actions/runs/51925525692).
#[test]
fn a_late_template_gets_the_collections_it_imports_made_again() {
    if !has_node() {
        return;
    }
    for version in ["2.0.1", "3.0.0"] {
        for data in ["collections", "collections.all"] {
            let front = format!(
                "{EXCLUDED}tags: [Zed]\neleventyImport:\n  collections: [every, Red]\neleventyComputed:\n  a: \"{{{{ collections['every'] | urls }}}} {{{{ collections['Red'] | urls }}}}\"\n"
            );
            let a = late_page(data, "a.txt", &front, "{{ a }}");
            let m = late_page(data, "m.txt", "tags: [Red]\n", "m");
            assert_eq!(
                late_build(version, &[("src/a.njk", &a), ("src/m.njk", &m)], "a.txt"),
                format!("{POSTS},/m.txt {POSTS},/m.txt"),
                "{version} {data}"
            );
        }
    }
}

/// Only `collections` and `collections.all` are held back: `collections['all']` is paginated with
/// the tags, before the config's collections (same runs).
#[test]
fn a_bracketed_all_is_not_paginated_late() {
    if !has_node() {
        return;
    }
    let front = format!(
        "{EXCLUDED}tags: [Zed]\neleventyComputed:\n  a: \"{{{{ collections['every'] | urls }}}}\"\n"
    );
    let a = late_page(
        "collections['all']",
        "a.txt",
        &front,
        "{{ tag | urls }} {{ a }}",
    );
    let c = late_page("collections.cats", "c.txt", "", "c");
    for version in ["2.0.1", "3.0.0"] {
        assert_eq!(
            late_build(version, &[("src/a.njk", &a), ("src/c.njk", &c)], "a.txt"),
            format!("{POSTS} undefined"),
            "{version}"
        );
    }
}
