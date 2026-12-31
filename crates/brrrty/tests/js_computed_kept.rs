//! A computed function that returns a list or object it keeps and changes later (brrrty#1388).
//! 11ty holds the object itself, so its pages show what is in it when they render. Real 11ty 3.1.8
//! writes `a1,a2,b1,b2` on all four pages
//! (https://github.com/brrrty/corpus/actions/runs/52446125762, and with timers
//! https://github.com/brrrty/corpus/actions/runs/52445422555). Brrrty may refuse the build, but
//! never writes anything else.

use std::fs;
use std::process::Command;

const POSTS: [&str; 4] = ["a/a1", "a/a2", "b/b1", "b/b2"];
const DATA: &str = "module.exports = { tags: \"post\" };";
/// A data file in each folder, so the order 11ty adds the pages in changes from build to build.
const TWO: &[&str] = &["src/a/a.11tydata.js", "src/b/b.11tydata.js"];
/// One data file for all the pages, so the order is known.
const ONE: &[&str] = &["src/src.11tydata.js"];

/// Builds the posts with `keys` in the config and `post` in each, and gives what each shows in the
/// order of [`POSTS`], or what the build printed when it failed. `None` without Node.
fn build_config(
    data_files: &[&str],
    keys: &str,
    post: &str,
) -> Option<Result<[String; 4], String>> {
    build_site(data_files, keys, post, "liquid", &[])
}

/// [`build_config`] with `markdown` as the engine of the posts and `more` files.
fn build_site(
    data_files: &[&str],
    keys: &str,
    post: &str,
    markdown: &str,
    more: &[(&str, &str)],
) -> Option<Result<[String; 4], String>> {
    if Command::new("node").arg("--version").output().is_err() {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node");
        eprintln!("skipped: no node on PATH");
        return None;
    }
    let t = tempfile::tempdir().unwrap();
    let config = format!(
        "module.exports = (c) => {{
  let last;
  {keys}
  return {{ dir: {{ input: \"src\" }}, markdownTemplateEngine: \"{markdown}\" }};
}};
"
    );
    let mut files = vec![
        (
            "brrrty.config.rhai".to_string(),
            "config.set_js_config(\"node\");\n".to_string(),
        ),
        ("eleventy.config.js".to_string(), config),
        (
            "package.json".to_string(),
            "{\"type\":\"commonjs\"}".to_string(),
        ),
    ];
    files.extend(data_files.iter().map(|f| (f.to_string(), DATA.to_string())));
    files.extend(POSTS.iter().zip(1..).map(|(p, day)| {
        (
            format!("src/{p}.md"),
            format!("---\ndate: 2020-01-0{day}\n---\n{post}\n"),
        )
    }));
    files.extend(more.iter().map(|(p, t)| (p.to_string(), t.to_string())));
    for (rel, body) in files {
        let p = t.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }
    let out = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .arg("build")
        .env_remove("BRRRTY_NODE")
        .output()
        .expect("run brrrty");
    if !out.status.success() {
        return Some(Err(String::from_utf8_lossy(&out.stderr)
            .split_whitespace()
            .filter(|w| *w != "│")
            .collect::<Vec<_>>()
            .join(" ")));
    }
    Some(Ok(POSTS.map(|p| {
        let page = fs::read_to_string(t.path().join(format!("_site/{p}/index.html"))).unwrap();
        page.trim()
            .trim_start_matches("<p>")
            .trim_end_matches("</p>")
            .to_string()
    })))
}

const ALL: &str = "a1,a2,b1,b2";

/// A function that adds each page to one list and returns that list, after `before`.
fn keeps(before: &str, returns: &str) -> String {
    format!(
        "const list = [];
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  c.addGlobalData(\"eleventyComputed.a\", () => async (data) => {{
    if (!data.collections.all.length) return \"\";
    {before}
    list.push(data.page.fileSlug);
    return {returns};
  }});"
    )
}

const TIMERS: &str = "await sleep({ a1: 5, a2: 40, b1: 80, b2: 120 }[data.page.fileSlug]);";
const POST: &str = "{{ a | join: \",\" }}";

/// The build writes `eleventy` on every page, or is refused for what was changed.
#[track_caller]
fn as_11ty_or_refused(data_files: &[&str], keys: &str, post: &str, eleventy: &str) {
    pages_as_11ty_or_refused(data_files, keys, post, [eleventy; 4]);
}

/// The same, where 11ty's pages differ.
#[track_caller]
fn pages_as_11ty_or_refused(data_files: &[&str], keys: &str, post: &str, eleventy: [&str; 4]) {
    match build_config(data_files, keys, post) {
        Some(Ok(pages)) => assert_eq!(pages, eleventy),
        // Or the order check refuses it first, where the order isn't known.
        Some(Err(err)) => assert!(
            err.contains("changes it later") || err.contains("run in another order"),
            "{err}"
        ),
        None => {}
    }
}

#[test]
fn a_returned_list_that_grows_with_one_data_file() {
    as_11ty_or_refused(ONE, &keeps("", "list"), POST, ALL);
}

#[test]
fn a_returned_list_that_grows_with_two_data_files() {
    as_11ty_or_refused(TWO, &keeps("", "list"), POST, ALL);
}

#[test]
fn a_returned_list_that_grows_after_timers_with_one_data_file() {
    as_11ty_or_refused(ONE, &keeps(TIMERS, "list"), POST, ALL);
}

#[test]
fn a_returned_list_that_grows_after_timers_with_two_data_files() {
    as_11ty_or_refused(TWO, &keeps(TIMERS, "list"), POST, ALL);
}

#[test]
fn a_list_inside_a_returned_object_that_grows() {
    as_11ty_or_refused(
        ONE,
        &keeps("", "{ list }"),
        "{{ a.list | join: \",\" }}",
        ALL,
    );
}

/// Real 11ty 3.1.8 writes `12` (probe `r1395b-computed-kept`,
/// https://github.com/brrrty/corpus/actions/runs/52494628934).
#[test]
fn a_returned_list_that_a_shortcode_changes() {
    let keys = "const w = [\"a\"];
  c.addGlobalData(\"eleventyComputed\", { l: () => w });
  c.addShortcode(\"add\", () => { w.push(\"b\"); return \"\"; });";
    match build_config(ONE, keys, "{{ l.size }}{% add %}{{ l.size }}") {
        // The first page to render shows the list as it grows.
        Some(Ok(pages)) => assert_eq!(pages[0], "12"),
        Some(Err(err)) => assert!(err.contains("changes it later"), "{err}"),
        None => {}
    }
}

#[test]
fn a_list_shown_through_a_collection_is_refused() {
    let post = "{% for p in collections.post %}{{ p.data.a | join: \",\" }};{% endfor %}";
    as_11ty_or_refused(ONE, &keeps("", "list"), post, &format!("{ALL};").repeat(4));
}

/// What the object holds in the end is what the first call gave, but not what the second did: 11ty
/// shows the last on every page (as in probe `r1539-toggle`,
/// https://github.com/brrrty/corpus/actions/runs/52799845475). Within a page, the order of the
/// calls is the same in every build.
#[test]
fn a_returned_object_that_changes_and_changes_back() {
    let keys = "const o = {};
  const set = (v) => () => { o.v = v; return o; };
  c.addGlobalData(\"eleventyComputed\", { a: set(0), b: set(1), d: set(0) });";
    as_11ty_or_refused(ONE, keys, "{{ b.v }}", "0");
    // What `d` gave is what the pages of both show.
    if let Some(built) = build_config(ONE, keys, "{{ d.v }}") {
        assert_eq!(built.unwrap(), ["0"; 4]);
    }
}

/// The second page's call changes what the first returned and lets go of it (as in probe
/// `r1539-released`, same run). The calls after that make enough garbage that nothing which isn't
/// held is left.
#[test]
fn a_returned_object_that_changes_before_it_is_let_go_of() {
    let keys = "let first = null, calls = 0;
  c.addGlobalData(\"eleventyComputed.a\", () => (data) => {
    if (!data.collections.all.length) return \"\";
    const o = { next: \"none\" };
    if (++calls === 1) first = o;
    if (calls === 2) { first.next = data.page.fileSlug; first = null; }
    const junk = [];
    for (let i = 0; i < 1000000; i++) junk.push({ i });
    return o;
  });";
    pages_as_11ty_or_refused(ONE, keys, "{{ a.next }}", ["a2", "none", "none", "none"]);
}

/// How many pages there are shows nothing of their data.
#[test]
fn a_page_that_shows_only_a_collections_length_is_built() {
    let post = "{{ collections.post.length }}{{ collections.all.size }}";
    let Some(built) = build_config(ONE, &keeps("", "list"), post) else {
        return;
    };
    assert_eq!(built.unwrap(), ["44"; 4]);
}

#[test]
fn a_list_no_page_shows_is_built() {
    let keys = keeps("", "list");
    let Some(built) = build_config(ONE, &keys, "{{ page.fileSlug }}") else {
        return;
    };
    assert_eq!(built.unwrap(), ["a1", "a2", "b1", "b2"]);
}

#[test]
fn a_copy_of_the_list_is_built() {
    for data_files in [ONE, TWO] {
        let Some(built) = build_config(data_files, &keeps(TIMERS, "[...list]"), POST) else {
            return;
        };
        assert_eq!(built.unwrap(), ["a1", "a1,a2", "a1,a2,b1", ALL]);
    }
}

/// Refused: real 11ty 3.1.8 shows the whole list (probes `r1539b-*`,
/// https://github.com/brrrty/corpus/actions/runs/52811712431).
fn refused_for_reading_items(keys: &str, post: &str, more: &[(&str, &str)]) {
    let keys = keeps("", "list") + "\n  " + keys;
    match build_site(ONE, &keys, post, "njk", more) {
        Some(Ok(pages)) => panic!("built: {pages:?}"),
        Some(Err(err)) => assert!(err.contains("changes it later"), "{err}"),
        None => {}
    }
}

const FIRST: &str = "c.addShortcode(\"first\", function () {
    return String(this.ctx.collections.post[0].data.a);
  });";

#[test]
fn a_shortcode_that_reads_a_collection_items_data_is_refused() {
    refused_for_reading_items(FIRST, "{% first %}", &[]);
}

#[test]
fn a_shortcode_that_reads_items_is_refused_on_a_page_that_shows_the_length() {
    refused_for_reading_items(FIRST, "{{ collections.post.length }}{% first %}", &[]);
}

/// A page over `collections.post` that hands `list` to a filter that reads each item's `a`.
fn refused_over_a_pagination(list: &str) {
    let filter =
        "c.addFilter(\"as\", (l) => l.map((i) => [].concat(i.data.a).join()).join(\"/\"));";
    let index = format!(
        "---
pagination:
  data: collections.post
  size: 2
  alias: posts
permalink: \"/idx-{{{{ pagination.pageNumber }}}}/\"
tags: other
eleventyExcludeFromCollections: true
---
{{{{ {list} | as }}}}
"
    );
    refused_for_reading_items(filter, "x", &[("src/idx.njk", &index)]);
}

#[test]
fn a_filter_over_a_pagination_alias_of_a_collection_is_refused() {
    refused_over_a_pagination("posts");
}

#[test]
fn a_filter_over_the_items_of_a_pagination_is_refused() {
    refused_over_a_pagination("pagination.items");
}
