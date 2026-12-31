//! `eleventyComputed` through `build()`. Every expectation was probed with
//! real 11ty 3.1.8; the fixture `tests/fixtures/computed` pins the output
//! that 11ty builds, and these tests pin what Brrrty refuses or reports.

use brrrty_core::{BuildOptions, BuildReport, Problem, Severity, build, codes};
use brrrty_markdown::MarkdownIt;
use std::fs;
use std::path::{Path, PathBuf};

fn write(root: &Path, rel: &str, body: &str) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, body).unwrap();
}

fn read(root: &Path, rel: &str) -> String {
    fs::read_to_string(root.join("_site").join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

fn exists(root: &Path, rel: &str) -> bool {
    root.join("_site").join(rel).exists()
}

fn run(root: &Path) -> BuildReport {
    build(
        &BuildOptions {
            node_major: None,
            write_to: None,
            configured_output: None,
            run_mode: Default::default(),
            root: root.to_path_buf(),
            input: PathBuf::from("src"),
            output: PathBuf::from("_site"),
            passthrough: Vec::new(),
            strict: false,
            config: Default::default(),
            js: Default::default(),
        },
        &MarkdownIt::new(),
    )
}

fn errors(r: &BuildReport) -> Vec<&Problem> {
    r.problems
        .iter()
        .filter(|p| matches!(p.severity, Severity::Error))
        .collect()
}

fn only_error(r: &BuildReport) -> &Problem {
    let errs = errors(r);
    assert_eq!(errs.len(), 1, "{:#?}", r.problems);
    errs[0]
}

/// A page with `body` as its computed data, next to a page that builds.
fn with_computed(front: &str) -> (tempfile::TempDir, BuildReport) {
    let t = tempfile::tempdir().unwrap();
    write(
        t.path(),
        "src/bad.liquid",
        &format!("---\neleventyComputed:\n{front}---\nbad"),
    );
    write(t.path(), "src/ok.liquid", "ok");
    let r = run(t.path());
    (t, r)
}

fn assert_refused(front: &str, code: &str, needle: &str) {
    let (t, r) = with_computed(front);
    let p = only_error(&r);
    assert_eq!(p.code, code, "{p:?}");
    assert_eq!(p.path.as_deref(), Some(Path::new("src/bad.liquid")));
    assert!(p.message.contains(needle), "{}", p.message);
    assert!(!exists(t.path(), "bad/index.html"));
    assert_eq!(read(t.path(), "ok/index.html"), "ok");
}

/// Probed: 11ty aborts the whole build with "Dependency Cycle Found: a -> b
/// -> c -> a". Brrrty reports the page and builds the rest. A key that reads
/// itself is not a cycle.
#[test]
fn a_cycle_between_computed_keys_refuses_the_page() {
    assert_refused(
        "  a: \"{{ b }}\"\n  b: \"{{ c }}\"\n  c: \"{{ a }}\"\n",
        codes::COMPUTED_CYCLE,
        "computed values depend on each other in a loop: a -> b -> c -> a",
    );
    // The path is the one `dependency-graph` finds, from the first key in
    // insertion order that leads into the loop (probed).
    assert_refused(
        "  z: \"{{ y }}\"\n  x: \"{{ w }}\"\n  y: \"{{ x }}\"\n  w: \"{{ y }}\"\n",
        codes::COMPUTED_CYCLE,
        "computed values depend on each other in a loop: z -> y -> x -> w -> y",
    );
    let t = tempfile::tempdir().unwrap();
    write(
        t.path(),
        "src/self.liquid",
        "---\ntitle: T\neleventyComputed:\n  title: \"over {{ title }}\"\n---\n{{ title }}",
    );
    let r = run(t.path());
    assert!(errors(&r).is_empty(), "{:?}", r.problems);
    assert_eq!(read(t.path(), "self/index.html"), "over T");
}

/// Probed: a Liquid error in a computed value aborts 11ty ("undefined
/// filter", "invalid value expression"). Brrrty names the key.
#[test]
fn a_liquid_error_in_a_computed_value_refuses_the_page() {
    assert_refused(
        "  a: \"{{ 1 | nosuchfilter }}\"\n",
        codes::LIQUID_UNKNOWN_FILTER,
        "eleventyComputed.a",
    );
    assert_refused(
        "  a: \"{{ b }}\"\n  b: \"{% if %}\"\n",
        codes::LIQUID_SYNTAX,
        "eleventyComputed.b",
    );
}

/// Probed: 11ty honors computed `layout` and `templateEngineOverride`; they
/// change how the page is built, so Brrrty refuses them until it can follow.
/// (A computed `permalink` is followed: see `tests/permalinks.rs`.)
#[test]
fn computed_keys_that_change_the_build_are_refused() {
    assert_refused(
        "  templateEngineOverride: md\n",
        codes::COMPUTED_UNSUPPORTED,
        "`templateEngineOverride`",
    );
    assert_refused(
        "  eleventy:\n    x: 1\n",
        codes::COMPUTED_UNSUPPORTED,
        "`eleventy`",
    );
    assert_refused("  pkg:\n    x: 1\n", codes::COMPUTED_UNSUPPORTED, "`pkg`");
}

/// Probed: `lodash.set` reads a dotted key as a path, so Brrrty refuses it.
#[test]
fn a_dotted_computed_key_is_refused() {
    assert_refused("  \"a.b\": x\n", codes::COMPUTED_UNSUPPORTED, "`a.b`");
    assert_refused("  \"a[0]\": x\n", codes::COMPUTED_UNSUPPORTED, "`a[0]`");
    assert_refused(
        "  a:\n    \"b.c\": x\n",
        codes::COMPUTED_UNSUPPORTED,
        "`a.b.c`",
    );
}

/// Probed: `content`, `collections` and `page.url` in computed data abort
/// 11ty ("Cannot override reserved Eleventy properties").
#[test]
fn reserved_names_in_computed_data_are_refused() {
    assert_refused("  content: x\n", codes::DATA_RESERVED, "`content`");
    assert_refused("  collections: x\n", codes::DATA_RESERVED, "`collections`");
    assert_refused("  page:\n    url: x\n", codes::DATA_RESERVED, "`page.url`");
}

/// Probed: a computed value that reads `collections` works in 11ty, which
/// computes it after collections exist. A value that places the page can't wait for
/// them, so it is refused.
#[test]
fn a_computed_value_reading_collections_is_refused() {
    assert_refused(
        "  permalink: \"/{{ collections.all | size }}/\"\n",
        codes::COMPUTED_UNSUPPORTED,
        "collections",
    );
}

/// Each refusal's help says what to do instead.
#[test]
fn refusals_say_what_to_do() {
    for (front, help) in [
        (
            "  permalink:\n    build: /x/\n",
            "Set the `permalink` map in front matter or a data file, or compute `permalink` as a string.",
        ),
        (
            "  \"a.b\": x\n",
            "Rename the key so it isn't empty and has no `.`, `[` or `]`.",
        ),
        (
            "  a: \"{{ b }}\"\n  b: \"{{ a }}\"\n",
            "Change one of these values so it doesn't read the next one.",
        ),
        (
            "  fresh:\n    \"0\": a\n",
            "Compute the whole `fresh` value instead, or set it in front matter.",
        ),
    ] {
        let (_t, r) = with_computed(front);
        let p = only_error(&r);
        assert_eq!(p.help.as_deref(), Some(help), "{front}");
        assert!(!p.message.contains("11ty"), "{}", p.message);
    }
}

/// Probed with the `lodash.set` rules: an index-like key under a missing
/// parent makes an array, and a key under an existing array sets a property
/// on it. Neither is a plain object, so Brrrty refuses both.
#[test]
fn computed_paths_that_lodash_turns_into_arrays_are_refused() {
    assert_refused(
        "  fresh:\n    \"0\": a\n    \"1\": b\n",
        codes::COMPUTED_UNSUPPORTED,
        "`fresh.0`",
    );
    let t = tempfile::tempdir().unwrap();
    write(
        t.path(),
        "src/bad.liquid",
        "---\narr: [1, 2]\neleventyComputed:\n  arr:\n    k: v\n---\nbad",
    );
    let r = run(t.path());
    let p = only_error(&r);
    assert_eq!(p.code, codes::COMPUTED_UNSUPPORTED);
    assert!(p.message.contains("`arr.k`"), "{}", p.message);
    // An index key under an object that exists is a plain property.
    write(
        t.path(),
        "src/good.liquid",
        "---\nord:\n  b: 1\neleventyComputed:\n  ord:\n    \"9\": nine\n---\n{{ ord | json }}",
    );
    let r = run(t.path());
    assert_eq!(errors(&r).len(), 1, "{:?}", r.problems);
    assert_eq!(read(t.path(), "good/index.html"), r#"{"9":"nine","b":1}"#);
}

/// Probed: computed values run on each generated page, after its
/// `pagination` and `page.url` are set.
#[test]
fn computed_data_runs_on_each_paginated_page() {
    let t = tempfile::tempdir().unwrap();
    write(
        t.path(),
        "src/p.liquid",
        "---\ns: [a, b]\npagination:\n  data: s\n  size: 1\n  alias: l\neleventyComputed:\n  y: \"{{ l }}{{ pagination.pageNumber }}{{ page.url }}\"\n---\n{{ y }}",
    );
    let r = run(t.path());
    assert!(errors(&r).is_empty(), "{:?}", r.problems);
    assert_eq!(read(t.path(), "p/index.html"), "a0/p/");
    assert_eq!(read(t.path(), "p/1/index.html"), "b1/p/1/");
}

/// A computed value that reads a key from a JavaScript data file Brrrty
/// can't run is refused, naming the file, like any other page that reads it.
#[test]
fn a_computed_value_reading_javascript_data_is_refused() {
    let t = tempfile::tempdir().unwrap();
    write(t.path(), "src/_data/site.js", "module.exports = {a: 1};");
    write(
        t.path(),
        "src/bad.liquid",
        "---\neleventyComputed:\n  x: \"{{ site.a }}\"\n---\nbad",
    );
    write(
        t.path(),
        "src/ok.liquid",
        "---\neleventyComputed:\n  x: \"fine\"\n---\n{{ x }}",
    );
    let r = run(t.path());
    let p = only_error(&r);
    assert_eq!(p.code, codes::DATA_JS_UNSUPPORTED);
    assert!(p.message.contains("`site`"), "{}", p.message);
    assert_eq!(read(t.path(), "ok/index.html"), "fine");
}

/// Computed data in a JavaScript data file holds functions: still refused,
/// for every page under it.
#[test]
fn computed_data_from_a_javascript_file_is_still_refused() {
    let t = tempfile::tempdir().unwrap();
    write(
        t.path(),
        "src/c/c.11tydata.cjs",
        "module.exports = {\n  eleventyComputed: { title: (d) => d.x },\n};\n",
    );
    write(t.path(), "src/c/a.liquid", "a");
    write(t.path(), "src/ok.liquid", "ok");
    let r = run(t.path());
    let p = only_error(&r);
    assert_eq!(p.code, codes::DATA_JS_UNSUPPORTED);
    assert!(p.message.contains("`eleventyComputed`"), "{}", p.message);
    assert!(!exists(t.path(), "c/a/index.html"));
}

/// Computed values of a Nunjucks page run as Nunjucks (probed).
#[test]
fn nunjucks_pages_compute_with_nunjucks() {
    let t = tempfile::tempdir().unwrap();
    write(
        t.path(),
        "src/n.njk",
        "---\ntitle: T\neleventyComputed:\n  x: \"{{ title | lower }}{# c #}\"\n---\n{{ x }}",
    );
    let r = run(t.path());
    assert!(r.problems.is_empty(), "{:#?}", r.problems);
    assert_eq!(read(t.path(), "n/index.html"), "t");
}

/// Probed: a computed value renders with the template's engine, so a
/// layout and a data file read it too; an empty `eleventyComputed` object
/// and a non-object one add nothing.
#[test]
fn computed_data_reaches_layouts_and_empty_or_odd_values_add_nothing() {
    let t = tempfile::tempdir().unwrap();
    write(
        t.path(),
        "src/_includes/lay.liquid",
        "<{{ content }}|{{ c }}>",
    );
    write(
        t.path(),
        "src/a.liquid",
        "---\nlayout: lay\ntitle: T\neleventyComputed:\n  c: \"c-{{ title }}\"\n---\nbody",
    );
    write(
        t.path(),
        "src/e.liquid",
        "---\neleventyComputed: {}\n---\nempty",
    );
    write(
        t.path(),
        "src/s.liquid",
        "---\neleventyComputed: text\n---\nstring",
    );
    let r = run(t.path());
    assert!(errors(&r).is_empty(), "{:?}", r.problems);
    assert_eq!(read(t.path(), "a/index.html"), "<body|c-T>");
    assert_eq!(read(t.path(), "e/index.html"), "empty");
    assert_eq!(read(t.path(), "s/index.html"), "string");
}

/// Probed: 11ty renders a page with the layout its computed data gives
/// (the layout's own front matter still joins the data by the layout named
/// before computing). The value may read another computed value, and the
/// layout may have a layout of its own.
#[test]
fn a_computed_layout_picks_the_layout() {
    let t = tempfile::tempdir().unwrap();
    write(t.path(), "src/_includes/a.njk", "A[{{ content | safe }}]");
    write(t.path(), "src/_includes/b.njk", "B[{{ content | safe }}]");
    write(
        t.path(),
        "src/_includes/c.njk",
        "---\nlayout: a.njk\n---\nC[{{ content | safe }}]",
    );
    write(
        t.path(),
        "src/index.md",
        "---\nlayout: a.njk\ndeleted: true\neleventyComputed:\n  layout: \"{{ 'b.njk' if deleted else 'a.njk' }}\"\n---\nhi",
    );
    write(t.path(), "src/ok.md", "---\nlayout: a.njk\n---\nok");
    write(
        t.path(),
        "src/dep.md",
        "---\nlayout: a.njk\nkind: c\neleventyComputed:\n  name: \"{{ kind }}.njk\"\n  layout: \"{{ name }}\"\n---\ndep",
    );
    let r = run(t.path());
    assert!(errors(&r).is_empty(), "{:?}", r.problems);
    assert_eq!(read(t.path(), "index.html"), "B[<p>hi</p>\n]");
    assert_eq!(read(t.path(), "ok/index.html"), "A[<p>ok</p>\n]");
    assert_eq!(read(t.path(), "dep/index.html"), "A[C[<p>dep</p>\n]]");
}

/// A computed layout that names no layout is the page's problem, and the
/// rest of the site builds.
#[test]
fn a_computed_layout_naming_no_layout_refuses_the_page() {
    let t = tempfile::tempdir().unwrap();
    write(t.path(), "src/_includes/a.njk", "A[{{ content | safe }}]");
    write(
        t.path(),
        "src/bad.md",
        "---\nlayout: a.njk\neleventyComputed:\n  layout: nope.njk\n---\nbad",
    );
    write(t.path(), "src/ok.md", "---\nlayout: a.njk\n---\nok");
    let r = run(t.path());
    let p = only_error(&r);
    assert!(p.message.contains("nope.njk"), "{}", p.message);
    assert_eq!(read(t.path(), "ok/index.html"), "A[<p>ok</p>\n]");
}

/// A computed key under `page` (the official i18n plugin sets
/// `eleventyComputed.page.lang` through `addGlobalData`) is set on the
/// page's data next to `page.url`, which is still there.
#[test]
fn a_computed_key_under_page_sets_it_on_the_page() {
    let t = tempfile::tempdir().unwrap();
    write(
        t.path(),
        "src/p.liquid",
        "---\nlang: es\neleventyComputed:\n  page:\n    lang: \"{{ lang }}\"\n---\n{{ page.lang }}|{{ page.url }}",
    );
    let r = run(t.path());
    assert!(errors(&r).is_empty(), "{:?}", r.problems);
    assert_eq!(read(t.path(), "p/index.html"), "es|/p/");
}

fn render_data_site(eleventy: Option<&str>) -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    if let Some(v) = eleventy {
        write(
            t.path(),
            "node_modules/@11ty/eleventy/package.json",
            &format!("{{\"name\":\"@11ty/eleventy\",\"version\":\"{v}\"}}"),
        );
    }
    write(
        t.path(),
        "src/index.njk",
        "---\nname: Acc\nrenderData:\n  title: \"{{ name }} page\"\n  sorted: name\n  rev: false\n---\n<title>{{ renderData.title }}</title>|{{ renderData.sorted }}|{{ renderData.rev }}",
    );
    t
}

/// 11ty 0.11 and 0.12 render the strings under `renderData` on every page.
#[test]
fn render_data_is_rendered_for_eleventy_0_11() {
    let t = render_data_site(Some("0.11.1"));
    let r = run(t.path());
    assert!(errors(&r).is_empty(), "{:#?}", r.problems);
    assert_eq!(
        read(t.path(), "index.html"),
        "<title>Acc page</title>|name|false"
    );
}

/// 11ty 0.5 to 0.10 render it only on pagination pages: others stay raw.
#[test]
fn render_data_stays_raw_on_a_plain_page_for_eleventy_0_10() {
    let t = render_data_site(Some("0.10.0"));
    let r = run(t.path());
    assert!(errors(&r).is_empty(), "{:#?}", r.problems);
    assert_eq!(
        read(t.path(), "index.html"),
        "<title>{{ name }} page</title>|name|false"
    );
}

/// ...and renders it on a paginated page.
#[test]
fn render_data_is_rendered_on_a_paginated_page_for_eleventy_0_10() {
    let t = render_data_site(Some("0.10.0"));
    write(
        t.path(),
        "src/tag.njk",
        "---\npagination:\n  data: tags\n  size: 1\n  alias: tag\npermalink: \"{{ tag }}/index.html\"\ntags: []\nrenderData:\n  title: \"{{ tag }} page\"\n---\n<title>{{ renderData.title }}</title>",
    );
    write(t.path(), "src/_data/tags.json", "[\"a\",\"b\"]");
    let r = run(t.path());
    assert!(errors(&r).is_empty(), "{:#?}", r.problems);
    assert_eq!(read(t.path(), "a/index.html"), "<title>a page</title>");
    assert_eq!(read(t.path(), "b/index.html"), "<title>b page</title>");
}

/// 11ty 1.0.x still renders `renderData` on every page (in `Template.js`
/// `getData`, "Deprecated, use eleventyComputed instead").
#[test]
fn render_data_is_rendered_for_eleventy_1_0() {
    let t = render_data_site(Some("1.0.2"));
    let r = run(t.path());
    assert!(errors(&r).is_empty(), "{:#?}", r.problems);
    assert_eq!(
        read(t.path(), "index.html"),
        "<title>Acc page</title>|name|false"
    );
}

/// 11ty 2.0 removed it: `renderData` is plain data from then on.
#[test]
fn render_data_is_plain_data_for_eleventy_2_and_later() {
    let t = render_data_site(Some("2.0.1"));
    let r = run(t.path());
    assert!(errors(&r).is_empty(), "{:#?}", r.problems);
    assert_eq!(
        read(t.path(), "index.html"),
        "<title>{{ name }} page</title>|name|false"
    );
}

/// Before 3.0, 11ty 2.x's paginated pages hide a computed value from Nunjucks when the page's
/// data already has the key (from a layout, front matter or a data file) and the value differs.
/// Liquid still reads it. Probed on 1.0.2, 2.0.0, 2.0.1 and 3.0.0; brrrty#1202.
#[test]
fn computed_values_over_existing_data_follow_the_11ty_version() {
    for version in ["1.0.2", "2.0.1", "3.0.0"] {
        let hides = version.starts_with('2');
        let t = tempfile::tempdir().unwrap();
        let root = t.path();
        let w = |rel: &str, body: &str| write(root, rel, body);
        w(
            "node_modules/@11ty/eleventy/package.json",
            &format!(r#"{{"name":"@11ty/eleventy","version":"{version}"}}"#),
        );
        w("src/_data/list.json", r#"["p"]"#);
        w("src/_data/fromglobal.json", r#""global""#);
        w("src/posts/one.md", "---\ntags: [posts, a]\n---\nx\n");
        w(
            "src/_includes/l.njk",
            "---\ntitle: base\n---\n<{{ title }}|{{ content | safe }}>",
        );
        w(
            "src/_includes/l.liquid",
            "---\ntitle: base\n---\n<{{ title }}|{{ content }}>",
        );
        w(
            "src/tagged.njk",
            "---\npagination:\n  data: collections\n  size: 1\n  alias: tag\n  filter: [all, posts]\nlayout: l.njk\neleventyComputed:\n  title: Tagged {{ tag }}\npermalink: /tags/{{ tag | slug }}/\n---\n[{{ title }}]",
        );
        let paged = "pagination:\n  data: list\n  size: 1\n  alias: it\n";
        for ext in ["njk", "liquid", "md"] {
            let layout = if ext == "liquid" { "liquid" } else { "njk" };
            w(
                &format!("src/e-{ext}.{ext}"),
                &format!(
                    "---\n{paged}layout: l.{layout}\neleventyComputed:\n  title: T {{{{ it }}}}\n  again: A {{{{ title }}}}\npermalink: /{ext}/\n---\n[{{{{ title }}}}][{{{{ again }}}}]"
                ),
            );
        }
        w(
            "src/from.njk",
            &format!(
                "---\n{paged}own: old\neleventyComputed:\n  own: O\n  fromglobal: G\n  fresh: N\npermalink: /from/\n---\n[{{{{ own }}}}][{{{{ fromglobal }}}}][{{{{ fresh }}}}]"
            ),
        );
        w(
            "src/equal.njk",
            &format!(
                "---\n{paged}same: keep\nn: 2\nchg: old\neleventyComputed:\n  same: keep\n  n: 2\n  chg: new\npermalink: /equal/{{{{ chg }}}}/\n---\n[{{{{ same }}}}][{{{{ n }}}}][{{% for i in [1] %}}{{{{ chg }}}}{{% endfor %}}]"
            ),
        );
        w(
            "src/late.njk",
            &format!(
                "---\n{paged}count: old\neleventyComputed:\n  count: \"{{{{ collections.posts | length }}}}\"\npermalink: /late/\n---\n[{{{{ count }}}}]"
            ),
        );
        w(
            "src/single.njk",
            "---\ntitle: own\neleventyComputed:\n  title: Single\npermalink: /single/\n---\n[{{ title }}]",
        );
        w(
            "src/z.njk",
            "{% for p in collections.all %}{% if p.url == \"/njk/\" %}{{ p.data.title }}{% endif %}{% endfor %}",
        );
        let r = run(root);
        assert!(errors(&r).is_empty(), "{version}: {:#?}", r.problems);
        let by = |shown: &str, hidden: &str| (if hides { hidden } else { shown }).to_string();
        let check = |rel: &str, want: String| {
            assert_eq!(read(root, rel).trim_end(), want, "{version} {rel}");
        };
        check("tags/a/index.html", by("<Tagged a|[Tagged a]>", "<|[]>"));
        check("njk/index.html", by("<T p|[T p][A T p]>", "<|[][A ]>"));
        check("liquid/index.html", "<T p|[T p][A T p]>".into());
        check(
            "md/index.html",
            by("<T p|<p>[T p][A T p]</p>\n>", "<|<p>[T p][A T p]</p>\n>"),
        );
        check("from/index.html", by("[O][G][N]", "[][][N]"));
        // The permalink reads the data before computed values are set.
        check("equal/old/index.html", by("[keep][2][new]", "[keep][2][]"));
        check("late/index.html", by("[1]", "[]"));
        check("single/index.html", "[Single]".into());
        check("z/index.html", "T p".into());
    }
}

/// 11ty 2.x writes a nested computed key into the object the template's data has, which every
/// page of a pagination shares, so each page shows the last one's value. Brrrty refuses the
/// template where that would change the output. Probed on 2.0.1 and 3.0.0; brrrty#1305.
#[test]
fn nested_computed_keys_11ty_2_shares_between_pages_are_refused() {
    let front = |data: &str, computed: &str| {
        format!(
            "---\npagination:\n  data: list\n  size: 1\n  alias: it\n{data}eleventyComputed:\n{computed}permalink: /{{{{ it }}}}/\n---\n[{{{{ obj.a }}}}{{{{ obj[0] }}}}]\n"
        )
    };
    let site = |version: &str, list: &str, page: &str| {
        let t = tempfile::tempdir().unwrap();
        write(
            t.path(),
            "node_modules/@11ty/eleventy/package.json",
            &format!(r#"{{"name":"@11ty/eleventy","version":"{version}"}}"#),
        );
        write(t.path(), "src/_data/list.json", list);
        write(t.path(), "src/page.njk", page);
        let r = run(t.path());
        (t, r)
    };
    let pq = r#"["p","q"]"#;
    let object = "obj:\n  a: base\n";
    let per_page = "  obj:\n    a: O {{ it }}\n";

    for (data, computed, key) in [
        (object, per_page, "`obj.a`"),
        (
            "obj: [x, y]\n",
            "  obj:\n    \"0\": A {{ it }}\n",
            "`obj.0`",
        ),
        ("obj:\n  b: keep\n", per_page, "`obj.a`"),
        // Made only once the collections are.
        (
            object,
            "  obj:\n    a: '{{ it }} {{ collections.all.length }}'\n",
            "`obj.a`",
        ),
    ] {
        let (t, r) = site("2.0.1", pq, &front(data, computed));
        let e = only_error(&r);
        assert_eq!(e.code, codes::COMPUTED_UNSUPPORTED);
        assert!(e.message.contains(key), "{}", e.message);
        assert!(!exists(t.path(), "p/index.html"));
    }

    for (version, list, data, computed, p) in [
        // 3.0 gives each page its own.
        ("3.0.0", pq, object, per_page, "[O p]\n"),
        // One page shares with no other.
        ("2.0.1", r#"["p"]"#, object, per_page, "[O p]\n"),
        // Every page writes the same.
        ("2.0.1", pq, object, "  obj:\n    a: same\n", "[same]\n"),
        // The data doesn't have `obj`: each page gets its own.
        ("2.0.1", pq, "", per_page, "[O p]\n"),
    ] {
        let (t, r) = site(version, list, &front(data, computed));
        assert!(errors(&r).is_empty(), "{:#?}", r.problems);
        assert_eq!(read(t.path(), "p/index.html"), p);
    }
}

/// A paginated page on 11ty `version`, with `computed` as its `eleventyComputed`.
fn paginated(version: &str, ext: &str, computed: &str) -> (tempfile::TempDir, BuildReport) {
    let t = tempfile::tempdir().unwrap();
    write(
        t.path(),
        "node_modules/@11ty/eleventy/package.json",
        &format!(r#"{{"name":"@11ty/eleventy","version":"{version}"}}"#),
    );
    write(
        t.path(),
        &format!("src/x.{ext}"),
        &format!(
            "---\nlist: [Red, Blue]\npagination:\n  data: list\n  size: 1\n  alias: tag\npermalink: \"x/{{{{ tag }}}}.txt\"\neleventyComputed:\n{computed}---\n{{{{ k[0] }}}} {{{{ eleventyComputed.k[0] }}}}\n"
        ),
    );
    let r = run(t.path());
    (t, r)
}

/// From 3.1.2, 11ty renders a computed array in place, and every page of a pagination has the same
/// one: all show the first page's text. Before that each page gets its own, and `eleventyComputed`
/// keeps the strings as written (probed on 2.0.1, 3.0.0, 3.1.1, 3.1.2, 3.1.8 and 4.0.0-alpha.10).
#[test]
fn a_computed_array_is_shared_between_pages_from_11ty_3_1_2() {
    const ARRAY: &str = "  k: [\"{{ tag }}\", z]\n";
    for ext in ["njk", "liquid"] {
        for (version, red, blue) in [
            ("2.0.1", "Red {{ tag }}\n", "Blue {{ tag }}\n"),
            ("3.0.0", "Red {{ tag }}\n", "Blue {{ tag }}\n"),
            ("3.1.1", "Red {{ tag }}\n", "Blue {{ tag }}\n"),
            ("3.1.2-beta.1", "Red Red\n", "Red Red\n"),
            ("3.1.8", "Red Red\n", "Red Red\n"),
            ("4.0.0-alpha.10", "Red Red\n", "Red Red\n"),
        ] {
            let (t, r) = paginated(version, ext, ARRAY);
            assert!(errors(&r).is_empty(), "{version}: {:#?}", r.problems);
            assert_eq!(read(t.path(), "x/Red.txt"), red, "{version} {ext}");
            assert_eq!(read(t.path(), "x/Blue.txt"), blue, "{version} {ext}");
        }
    }
}

/// Where the shared array still holds template syntax after the first page, or is made once the
/// collections are, 11ty shows a later page's text on the earlier ones. Brrrty refuses that.
#[test]
fn a_shared_computed_array_that_a_later_page_would_change_is_refused() {
    for computed in [
        "  k: [\"{% raw %}{{ tag }}{% endraw %}\", z]\n",
        "  k: [\"{{ tag }}\", \"{{ collections.all[0].url }}\"]\n",
    ] {
        for ext in ["njk", "liquid"] {
            let (t, r) = paginated("3.1.8", ext, computed);
            let e = only_error(&r);
            assert_eq!(e.code, codes::COMPUTED_UNSUPPORTED, "{e:?}");
            assert!(e.message.contains("`k`"), "{}", e.message);
            assert!(!exists(t.path(), "x/Red.txt"));
            // Each page has its own before 3.1.2.
            let (_t, r) = paginated("3.0.0", ext, computed);
            assert!(errors(&r).is_empty(), "{:#?}", r.problems);
        }
    }
    // Made after the collections, and the same on every page.
    let (t, r) = paginated("3.1.8", "njk", "  k: [\"{{ collections.all.length }}\"]\n");
    assert!(errors(&r).is_empty(), "{:#?}", r.problems);
    let red = read(t.path(), "x/Red.txt");
    // `eleventyComputed` shows the rendered string too.
    let (k, own) = red.trim_end().split_once(' ').unwrap();
    assert_eq!(k, own, "{red}");
    assert_eq!(read(t.path(), "x/Blue.txt"), red);
}
