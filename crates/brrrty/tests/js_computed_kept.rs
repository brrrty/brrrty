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
    build_with(data_files, keys, post, &[])
}

/// The same with `more` files.
fn build_with(
    data_files: &[&str],
    keys: &str,
    post: &str,
    more: &[(&str, &str)],
) -> Option<Result<[String; 4], String>> {
    build_site(data_files, keys, post, "liquid", more)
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

/// The posts rendered with Nunjucks, not Liquid.
const NJK: (&str, &str) = (
    "src/src.11tydata.js",
    "module.exports = { tags: \"post\", templateEngineOverride: \"njk,md\" };",
);
const PARTIAL: (&str, &str) = ("src/_includes/x.html", "{{ p | f }}");

/// Listing the items' own properties shows nothing of a key the page doesn't name (brrrty#1557):
/// real 11ty 3.1.8 writes `/a1/;/a2/;` in probe `r1539-unshown-coll`,
/// https://github.com/brrrty/corpus/actions/runs/52799845475.
#[test]
fn a_page_that_lists_a_collections_items_without_the_key_is_built() {
    let urls = "/a/a1/;/a/a2/;/b/b1/;/b/b2/;";
    let liquid = [
        "{% for p in collections.post %}{{ p.url }};{% endfor %}",
        "{% for p in collections[\"post\"] %}{{ p.url | downcase }};{% else %}none{% endfor %}",
        "{% for p in collections.post %}{% if p.data.title %}t{% endif %}{{ p[\"url\"] }};{% endfor %}",
    ];
    let njk = [
        "{% for p in collections.post %}{{ p.url }};{% endfor %}",
        "{% for p in collections.post %}{{ p.data.title }}{{ p.url | lower }};{% endfor %}",
    ];
    let posts = liquid.map(|p| (p, &[][..])).into_iter();
    for (post, extra) in posts.chain(njk.map(|p| (p, &[NJK][..]))) {
        let Some(built) = build_with(ONE, &keeps("", "list"), post, extra) else {
            return;
        };
        assert_eq!(built.expect(post), [urls; 4], "{post}");
    }
}

/// The key itself, or anything that may hand it on.
#[test]
fn a_loop_over_a_collection_that_may_show_the_key_is_refused() {
    let keys = "c.addFilter(\"f\", (v) => \"\");\n  c.addShortcode(\"s\", () => \"\");\n  "
        .to_string()
        + &keeps("", "list");
    let liquid = [
        "{% for p in collections.post %}{{ p.data.a | join: \",\" }}{% endfor %}",
        "{% for p in collections.post %}{{ p.data[\"a\"] | join: \",\" }}{% endfor %}",
        "{% for p in collections.post %}{{ p | f }}{% endfor %}",
        "{% for p in collections.post %}{{ p.data | f }}{% endfor %}",
        "{% for p in collections.post %}{% assign q = p %}{{ q.data.title }}{% endfor %}",
        "{% for p in collections.post %}{{ p.url }}{% s %}{% endfor %}",
        "{% for p in collections.post %}{% include \"x.html\" %}{% endfor %}",
        "{{ collections.post | f }}{% for p in collections.post %}{{ p.url }}{% endfor %}",
    ];
    let njk = [
        "{% for p in collections.post %}{{ p.data.a | join }}{% endfor %}",
        "{% for p in collections.post %}{{ p | f }}{% endfor %}",
        "{% for p in collections.post %}{% set q = p.data %}{{ q.title }}{% endfor %}",
        "{% macro m(v) %}{% endmacro %}{% for p in collections.post %}{{ m(p) }}{% endfor %}",
        "{% for p in collections.post %}{% include \"x.html\" %}{% endfor %}",
        "{% for p in collections.post %}{{ p.templateContent }}{% endfor %}",
        "{{ collections.post | f }}{% for p in collections.post %}{{ p.url }}{% endfor %}",
        "{% for p in collections.post | reverse %}{{ p.url }}{% endfor %}",
    ];
    let posts = liquid.map(|p| (p, &[PARTIAL][..])).into_iter();
    for (post, extra) in posts.chain(njk.map(|p| (p, &[NJK, PARTIAL][..]))) {
        match build_with(ONE, &keys, post, extra) {
            Some(Err(err)) => assert!(err.contains("changes it later"), "{post}: {err}"),
            Some(Ok(pages)) => panic!("{post}: built {pages:?}"),
            None => return,
        }
    }
}

/// The list kept by a function that reads no collection, so the config's own collections see it.
const EARLY: &str = "const list = [];
  c.addGlobalData(\"eleventyComputed.a\", () => (data) => { list.push(data.page.fileSlug); return list; });";

/// A macro's argument hides the key of its name. Real 11ty 3.1.8 writes `x`, and the URLs of the
/// loop (probes `rev1643-*`, https://github.com/brrrty/corpus/actions/runs/52947363566).
#[test]
fn a_macros_argument_named_like_the_key_is_built() {
    let urls = "/a/a1//a/a2//b/b1//b/b2/";
    for (post, eleventy) in [
        (
            "{% macro card(a) %}{{ a }}{% endmacro %}{{ card(\"x\") }}",
            "x",
        ),
        (
            "{% macro card(a) %}{{ a }}{% endmacro %}{% for p in collections.post %}{{ card(p.url) }}{% endfor %}",
            urls,
        ),
    ] {
        let Some(built) = build_with(ONE, &keeps("", "list"), post, &[NJK]) else {
            return;
        };
        assert_eq!(built.expect(post), [eleventy; 4], "{post}");
    }
}

/// A macro sees nothing of the macro it is in, whose arguments hide nothing from it. Real 11ty 3.1.8
/// shows the whole list (probes `rev4x1643-ownnested` and `rev4x1643-nestedcoll`,
/// https://github.com/brrrty/corpus/actions/runs/52970979933).
#[test]
fn a_macro_inside_one_with_an_argument_named_like_the_key_is_refused() {
    for post in [
        "{% macro outer(a) %}{% macro inner() %}[{{ a }}]{% endmacro %}{{ inner() }}{% endmacro %}{{ outer(\"x\") }}",
        "{% macro outer(collections) %}{% macro inner() %}{% for p in collections.post %}[{{ p.data.a }}]{% endfor %}{% endmacro %}{{ inner() }}{% endmacro %}{{ outer(\"x\") }}",
        // The same in the default of an argument, and one macro further in.
        "{% macro outer(a) %}{% macro inner(v=a) %}[{{ v }}]{% endmacro %}{{ inner() }}{% endmacro %}{{ outer(\"x\") }}",
        "{% macro outer(a) %}{% macro mid(a) %}{% macro inner() %}[{{ a }}]{% endmacro %}{{ inner() }}{% endmacro %}{{ mid(\"x\") }}{% endmacro %}{{ outer(\"x\") }}",
    ] {
        match build_with(ONE, &keeps("", "list"), post, &[NJK]) {
            Some(Err(err)) => assert!(err.contains("changes it later"), "{post}: {err}"),
            Some(Ok(pages)) => panic!("{post}: built {pages:?}"),
            None => return,
        }
    }
}

/// But the inner macro's own argument does hide the key from it.
#[test]
fn a_macro_inside_one_with_its_own_argument_named_like_the_key_is_built() {
    let post = "{% macro outer(v) %}{% macro inner(a) %}[{{ a }}]{% endmacro %}{{ inner(v) }}{% endmacro %}{{ outer(\"x\") }}";
    let Some(built) = build_with(ONE, &keeps("", "list"), post, &[NJK]) else {
        return;
    };
    assert_eq!(built.expect(post), ["[x]"; 4]);
}

/// A collection the config makes can hold anything: here what an item gives as its `url` or under
/// another key shows the list (real 11ty 3.1.8 shows the whole list, probes `rev1643-*`,
/// https://github.com/brrrty/corpus/actions/runs/52947363566).
#[test]
fn a_loop_over_items_the_config_made_is_refused() {
    let filter = "c.addFilter(\"f\", (v) => String(v.data.a));";
    let url = "c.addCollection(\"w\", (api) => api.getAll().map((i) => ({
    get url() { return \"[\" + i.data.a + \"]\"; }
  })));";
    let first = "c.addCollection(\"w\", (api) => api.getAll().map((i) => ({
    url: i.url, data: { first: i }
  })));";
    let mixed = "c.addCollection(\"w\", (api) => [...api.getAll(), {
    get url() { return \"[\" + api.getAll()[0].data.a + \"]\"; }
  }]);";
    for (made, show) in [
        (url, "{{ p.url }}"),
        (mixed, "{{ p.url }}"),
        (first, "{{ p.data.first | f }}"),
    ] {
        let keys = format!("{filter}\n  {made}\n  {}", EARLY);
        let post = format!("{{% for p in collections.w %}}{show}{{% endfor %}}");
        for extra in [&[][..], &[NJK]] {
            match build_with(ONE, &keys, &post, extra) {
                Some(Err(err)) => assert!(err.contains("changes it later"), "{post}: {err}"),
                Some(Ok(pages)) => panic!("{post}: built {pages:?}"),
                None => return,
            }
        }
    }
}

/// But one that holds 11ty's own items is as a tag's (probe `w1557-picked`,
/// https://github.com/brrrty/corpus/actions/runs/52949663230).
#[test]
fn a_loop_over_11tys_items_that_the_config_picked_is_built() {
    let picked = "c.addCollection(\"w\", (api) => api.getFilteredByTag(\"post\").reverse());";
    let keys = format!("{picked}\n  {}", keeps("", "list"));
    let post = "{% for p in collections.w %}{{ p.url }};{% endfor %}";
    for extra in [&[][..], &[NJK]] {
        let Some(built) = build_with(ONE, &keys, post, extra) else {
            return;
        };
        assert_eq!(built.expect(post), ["/b/b2/;/b/b1/;/a/a2/;/a/a1/;"; 4]);
    }
}

/// Nor does a key that the config wrote onto 11ty's items count as plain: here it is the list.
/// Real 11ty 3.1.8 shows the whole list (probes `w1557-wrote-*`,
/// https://github.com/brrrty/corpus/actions/runs/52949663230).
#[test]
fn a_loop_that_shows_what_the_config_wrote_onto_the_items_is_refused() {
    let set = "c.addCollection(\"w\", (api) => {
    const l = api.getFilteredByTag(\"post\");
    for (const i of l) i.data.first = i.data.a;
    return l;
  });";
    let keys = format!("{set}\n  {EARLY}");
    for (of, show) in [("w", "first"), ("post", "first"), ("post", "title")] {
        let post =
            format!("{{% for p in collections.{of} %}}{{{{ p.data.{show} }}}}{{% endfor %}}");
        for extra in [&[][..], &[NJK]] {
            let Some(built) = build_with(ONE, &keys, &post, extra) else {
                return;
            };
            match (built, show) {
                (Ok(pages), "title") => assert_eq!(pages, [""; 4], "{post}"),
                (Err(err), "first") => assert!(err.contains("changes it later"), "{post}: {err}"),
                (built, _) => panic!("{post}: {built:?}"),
            }
        }
    }
}

/// Nor does another computed key that holds the list, whoever wrote it: what counts is what the
/// items have there. Real 11ty 3.1.8 shows the whole list (probes `rev2x1643-*` and `rev3x1643-*`,
/// https://github.com/brrrty/corpus/actions/runs/52958034419 and
/// https://github.com/brrrty/corpus/actions/runs/52958683287).
#[test]
fn a_loop_that_shows_another_key_that_holds_the_list_is_refused() {
    for (gives, show) in [
        ("({ l: d.a })", "p.data.b.l"),
        ("[d.a, 1]", "p.data.b[0]"),
        // On one page only.
        (
            "d.page.fileSlug === \"b2\" ? { l: d.a } : \"x\"",
            "p.data.b.l",
        ),
    ] {
        let keys =
            format!("{EARLY}\n  c.addGlobalData(\"eleventyComputed.b\", () => (d) => {gives});");
        let post = format!("{{% for p in collections.post %}}[{{{{ {show} }}}}]{{% endfor %}}");
        for extra in [&[][..], &[NJK]] {
            match build_with(ONE, &keys, &post, extra) {
                Some(Err(err)) => assert!(err.contains("changes it later"), "{gives}: {err}"),
                Some(Ok(pages)) => panic!("{gives}: built {pages:?}"),
                None => return,
            }
        }
    }
}

/// But one that is text, or nothing, on every item shows nothing of the list.
#[test]
fn a_loop_that_shows_another_computed_key_that_is_text_is_built() {
    let keys = format!(
        "{EARLY}
  c.addGlobalData(\"eleventyComputed.b\", () => (d) => d.page.fileSlug === \"b2\" ? undefined : \"x\" + d.page.fileSlug);"
    );
    let post = "{% for p in collections.post %}[{{ p.data.b }}]{% endfor %}";
    for extra in [&[][..], &[NJK]] {
        let Some(built) = build_with(ONE, &keys, post, extra) else {
            return;
        };
        assert_eq!(built.expect(post), ["[xa1][xa2][xb1][]"; 4]);
    }
}

/// Liquid's `*_exp` filters read the loop's variables from a string (real 11ty 3.1.8 sees the whole
/// list, https://github.com/brrrty/corpus/actions/runs/52958683287).
#[test]
fn an_expression_filter_in_a_loop_over_a_collection_is_refused() {
    for filter in [
        "where_exp",
        "reject_exp",
        "group_by_exp",
        "has_exp",
        "find_exp",
        "find_index_exp",
    ] {
        let post = format!(
            "{{% for p in collections.post %}}{{{{ p.url | split: \",\" | {filter}: \"x\", \"p.data.a.size > 2\" | json }}}}{{% endfor %}}"
        );
        match build_with(ONE, EARLY, &post, &[]) {
            Some(Err(err)) => assert!(err.contains("changes it later"), "{filter}: {err}"),
            Some(Ok(pages)) => panic!("{filter}: built {pages:?}"),
            None => return,
        }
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

/// A function that finds the items by itself is refused for what it reads of them, whatever the
/// page's own loop shows. Real 11ty 3.1.8 shows the whole list (probes `rev1643-fctx`,
/// `rev1643-sctx` and `rev1643-lctx`,
/// https://github.com/brrrty/corpus/actions/runs/52947363566).
#[test]
fn a_function_that_finds_the_items_by_itself_beside_a_loop_is_refused() {
    let first = "collections.post[0].data.a + \"]\"; });";
    let ctx = "function (v) { return \"[\" + this.ctx.";
    let environments = "function (v) { return \"[\" + this.context.environments.";
    for (function, post, extra) in [
        (
            format!("c.addFilter(\"g\", {ctx}{first}"),
            "{% for p in collections.post %}{{ p.url | g }}{% endfor %}",
            &[NJK][..],
        ),
        (
            format!("c.addShortcode(\"s\", {ctx}{first}"),
            "{% for p in collections.post %}{{ p.url }}{% s \"x\" %}{% endfor %}",
            &[NJK],
        ),
        (
            format!("c.addFilter(\"g\", {environments}{first}"),
            "{{ \"x\" | g }}{% for p in collections.post %}{{ p.url }}{% endfor %}",
            &[],
        ),
    ] {
        match build_with(ONE, &format!("{EARLY}\n  {function}"), post, extra) {
            Some(Err(err)) => assert!(err.contains("changes it later"), "{post}: {err}"),
            Some(Ok(pages)) => panic!("{post}: built {pages:?}"),
            None => return,
        }
    }
}
