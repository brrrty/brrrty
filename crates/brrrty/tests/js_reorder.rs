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

const SORTED: &str = "two,one,three";

/// The page is as 11ty writes it, or refused.
fn expect(page: Option<String>, eleventy: &str, out: &str) {
    if let Some(text) = page {
        assert_eq!(text, eleventy, "{out}");
    }
}

/// Following a sort renders pages again. What the earlier render put in a bundle goes with it: real
/// 11ty 3.1.8 has each page's code once (corpus probe `1164-bundle3`).
#[test]
fn a_page_rendered_again_adds_to_its_bundles_once() {
    if !has_node() {
        return;
    }
    let css =
        format!("{{% css %}}/* {READS} */{{% endcss %}}b<style>{{% getBundle 'css' %}}</style>");
    let layout = format!(
        "{{% css %}}/* layout {READS} */{{% endcss %}}{{{{ content | safe }}}}<style>{{% getBundle 'css' %}}</style>"
    );
    let inner = format!("---\nlayout: l.njk\n---\n{{% css %}}/* {READS} */{{% endcss %}}c");
    let (page, out) = built(
        "c.addBundle(\"css\");",
        &[
            ("_includes/l.njk", &layout),
            ("a.njk", SORTS),
            ("b.njk", &css),
            ("c.njk", &inner),
        ],
    );
    assert_eq!(page("a").as_deref(), Some(SORTED), "{out}");
    assert_eq!(
        page("b").as_deref(),
        Some("b<style>/* two,one,three */</style>"),
        "{out}"
    );
    assert_eq!(
        page("c").as_deref(),
        Some("c<style>/* two,one,three */\n/* layout two,one,three */</style>"),
        "{out}"
    );
}

/// A page that shows the list in a bundle before it sorts it is one that shows both orders (corpus
/// probe `1164-bundle`).
#[test]
fn a_page_that_bundles_the_list_before_its_sort_is_refused() {
    if !has_node() {
        return;
    }
    let a = format!(
        "{{% css %}}/* {READS} */{{% endcss %}}{SORTS}<style>{{% getBundle 'css' %}}</style>"
    );
    let (page, out) = built("c.addBundle(\"css\");", &[("a.njk", &a), ("b.njk", READS)]);
    expect(
        page("a"),
        "two,one,three<style>/* one,three,two */</style>",
        &out,
    );
    expect(page("b"), SORTED, &out);
}

/// Corpus probe `1164-saved`, and the same where the list is kept another way.
#[test]
fn a_sort_of_a_list_a_function_kept_is_refused() {
    if !has_node() {
        return;
    }
    for save in [
        "(l) => { kept = l; return \"s\"; }",
        "(l) => { const o = { l }; kept = o.l; return \"s\"; }",
        "(l) => { l.map((p, i, all) => { kept = all; }); return \"s\"; }",
        "function () { kept = arguments[0]; return \"s\"; }",
        "function () { kept = this.ctx.collections.post; return \"s\"; }",
        "((l) => { kept = l; return \"s\"; }).bind(null)",
        "new Proxy((l) => { kept = l; return \"s\"; }, {})",
    ] {
        let (page, out) = built(
            &format!(
                "let kept; c.addFilter(\"save\", {save});
  c.addFilter(\"saved\", () => kept.map((p) => p.data.title).join());"
            ),
            &[
                ("a.njk", "{{ collections.post | save }}"),
                ("b.njk", SORTS),
                ("c.njk", "{{ '' | saved }}"),
            ],
        );
        assert_eq!(page("b"), None, "{save}: {out}");
        expect(page("c"), SORTED, &out);
    }
}

/// `this.ctx.collections` is the page's own `collections`: a read of it counts, and gives the
/// page's order (corpus probe `1164-ctx`).
#[test]
fn a_list_read_through_this_ctx_is_never_in_the_old_order() {
    if !has_node() {
        return;
    }
    let (page, out) = built(
        "c.addFilter(\"ctx\", function () { return this.ctx.collections.post.map((p) => p.data.title).join(); });
  c.addShortcode(\"sc\", function () { return this.ctx.collections.post.map((p) => p.data.title).join(); });",
        &[
            ("0.njk", "{{ '' | ctx }}"),
            ("a.njk", SORTS),
            ("b.njk", "{{ '' | ctx }} {% sc %}"),
        ],
    );
    expect(page("0"), "one,three,two", &out);
    expect(page("a"), SORTED, &out);
    expect(page("b"), "two,one,three two,one,three", &out);
}

/// However the item's data is reached (corpus probes `1164-setdata` and `1164-destruct`).
#[test]
fn a_data_files_list_is_never_in_the_old_order_through_an_item() {
    if !has_node() {
        return;
    }
    let config = "c.addFilter(\"up\", (l) => l.sort().join());
  c.addFilter(\"first\", (l) => { const { nums } = l[0].data; return nums.list.join(); });
  c.addFilter(\"key\", (l, k) => l[0].data[k].list.join());";
    for (file, reads) in [
        (
            "b.njk",
            "{% set d = collections.post[0].data %}{{ d.nums.list }}",
        ),
        (
            "b.njk",
            "{% for p in collections.post %}{% if loop.first %}{% set k = 'nums' %}{{ p.data[k].list }}{% endif %}{% endfor %}",
        ),
        (
            "b.liquid",
            "{% assign d = collections.post[0].data %}{{ d.nums.list | join: ',' }}",
        ),
        ("b.njk", "{{ collections.post | first }}"),
        ("b.njk", "{{ collections.post | key('nums') }}"),
        ("b.njk", "---\nlayout: l.njk\n---\n"),
    ] {
        let (page, out) = built(
            config,
            &[
                ("_data/nums.json", "{\"list\":[3,1,2]}"),
                (
                    "_includes/l.njk",
                    "{% set d = collections.post[0].data %}{{ d.nums.list }}",
                ),
                ("a.njk", "{{ nums.list | up }}"),
                (file, reads),
                ("c.njk", "{{ nums.list }}"),
            ],
        );
        expect(page("a"), "1,2,3", &out);
        assert_eq!(page("b"), None, "{file} {reads}: {out}");
        assert!(out.contains("Brrrty can't follow"), "{out}");
    }
}

const SAME: &str = "c.addGlobalData(\"eleventyComputed\", { same: (d) => d.collections.post });";

/// A page can have a collection's list from its computed data, whatever the page itself reads:
/// real 11ty 3.1.8 gives it the order the sort left (corpus probes `1164r2-computedcoll`,
/// `1164r3-compcontent`, `1164r3-compobj` and `1164r3-compsort`).
#[test]
fn a_computed_value_that_is_the_list_is_never_in_the_old_order() {
    if !has_node() {
        return;
    }
    let object =
        "c.addGlobalData(\"eleventyComputed\", { o: (d) => ({ l: d.collections.post }) });";
    let loops = "{% for p in same %}{{ p.data.title }},{% endfor %}";
    for (config, file, sorts, reads, eleventy) in [
        (SAME, "b.njk", SORTS, "{{ same | titles }}", SORTED),
        (SAME, "b.njk", SORTS, loops, "two,one,three,"),
        (SAME, "b.liquid", SORTS, loops, "two,one,three,"),
        (object, "b.njk", SORTS, "{{ o.l | titles }}", SORTED),
        (object, "b.liquid", SORTS, "{{ o.l | titles }}", SORTED),
        (SAME, "b.njk", "{{ same | byRank | titles }}", READS, SORTED),
        (
            SAME,
            "b.njk",
            "{{ same | byRank | titles }}",
            "{{ same | titles }}",
            SORTED,
        ),
    ] {
        // 11ty renders the Liquid pages before the Nunjucks ones.
        let a = file.replace('b', "a");
        let (page, out) = built(config, &[(a.as_str(), sorts), (file, reads)]);
        expect(page("a"), SORTED, &out);
        expect(page("b"), eleventy, &out);
    }
}

/// Corpus probe `1164r3-complayout`: the layout shows the computed value, another layout sorts.
#[test]
fn a_layout_that_shows_a_computed_list_is_never_in_the_old_order() {
    if !has_node() {
        return;
    }
    let (page, out) = built(
        SAME,
        &[
            (
                "_includes/s.njk",
                &format!("{SORTS}{{{{ content | safe }}}}"),
            ),
            ("_includes/r.njk", "{{ same | titles }}{{ content | safe }}"),
            ("a.njk", "---\nlayout: s.njk\n---\na"),
            ("b.njk", "---\nlayout: r.njk\n---\nb"),
        ],
    );
    expect(page("a"), "two,one,threea", &out);
    expect(page("b"), "two,one,threeb", &out);
}

/// Corpus probe `1164r3-pagvalues`: the page's data holds the lists, and the page never reads
/// `collections`.
#[test]
fn a_pagination_of_the_collections_is_never_in_the_old_order() {
    if !has_node() {
        return;
    }
    let front = "pagination:\n  data: collections\n  size: 1\n  resolve: values\n  alias: l\npermalink: '/b/{{ pagination.pageNumber }}/'";
    for reads in ["{{ l | titles }}", "{{ pagination.items[0] | titles }}"] {
        let b = format!("---\n{front}\n---\n{reads}");
        let (page, out) = built("", &[("a.njk", SORTS), ("b.njk", &b)]);
        expect(page("a"), SORTED, &out);
        for n in ["b/0", "b/1"] {
            if let Some(text) = page(n) {
                assert_ne!(text, "one,three,two", "{n} {reads}: {out}");
            }
        }
    }
}

/// The same where the sort is refused: a page that shows the list is refused too.
#[test]
fn a_page_with_a_computed_list_is_refused_after_a_refused_sort() {
    if !has_node() {
        return;
    }
    let twice = format!("{SORTS} {READS}{{{{ collections.post | byRank | titles }}}}");
    let first = format!("{READS} {twice}");
    let (page, out) = built(
        SAME,
        &[
            ("_includes/r.njk", "{{ same | titles }}{{ content | safe }}"),
            ("a.njk", &first),
            ("b.njk", "{{ same | titles }}"),
            ("c.njk", "---\nlayout: r.njk\n---\nc"),
            ("0.njk", "{{ same | titles }}"),
        ],
    );
    for p in ["a", "b", "c"] {
        assert_eq!(page(p), None, "{p}: {out}");
    }
    assert_eq!(page("0").as_deref(), Some("one,three,two"), "{out}");
    assert!(
        out.contains("the data of this page holds the collection `post`"),
        "{out}"
    );
}

/// A JavaScript template has the list from its computed data too; its place isn't known.
#[test]
fn a_sort_is_refused_where_a_javascript_template_has_the_list_computed() {
    if !has_node() {
        return;
    }
    let js =
        "module.exports = class { render(d) { return d.same.map((p) => p.data.title).join(); } };";
    let (page, out) = built(SAME, &[("a.njk", SORTS), ("z.11ty.js", js)]);
    assert_eq!(page("a"), None, "{out}");
    assert_eq!(page("z"), None, "{out}");
}

/// A post's computed value is in the collection item's data as well.
#[test]
fn a_computed_list_read_through_an_item_is_never_in_the_old_order() {
    if !has_node() {
        return;
    }
    for reads in [
        "{{ collections.post[0].data.same | titles }}",
        "{% set d = collections.post[0].data %}{{ d.same | titles }}",
    ] {
        let (page, out) = built(SAME, &[("a.njk", SORTS), ("b.njk", reads)]);
        expect(page("a"), SORTED, &out);
        expect(page("b"), SORTED, &out);
    }
}

/// A filter that keeps its result between pages, and filters that sort in place (brrrty#1204).
const MEMO: &str = "const memo = {}; let saved;
  c.addFilter(\"tagged\", (l, kind) => (memo[kind] ??= l.filter((p) => p.data.rank > 0)));
  c.addFilter(\"byTitle\", (l) => l.sort((a, b) => (a.data.title < b.data.title ? -1 : 1)));
  c.addFilter(\"flip\", (l) => l.reverse());
  c.addFilter(\"save\", (l) => { saved = l; return \"s\"; });
  c.addFilter(\"saved\", () => saved.map((p) => p.data.title).join());";

const BY_RANK: &str = "two,one,three";
const BY_TITLE: &str = "one,three,two";

/// Real 11ty 3.1.8 on this shape: corpus probe `memo-sorted-by-next-filter`.
#[test]
fn a_filters_kept_result_is_sorted_by_the_next_filter_on_each_page() {
    if !has_node() {
        return;
    }
    let shown = |sort: &str| {
        format!(
            "{{% for p in collections.post | tagged(\"x\") | {sort} %}}{{{{ p.data.title }}}},{{% endfor %}}"
        )
    };
    let (rank, title) = (shown("byRank"), shown("byTitle"));
    let (page, out) = built(
        MEMO,
        &[("a.njk", &rank), ("b.njk", &title), ("c.njk", &rank)],
    );
    assert_eq!(page("a"), Some(format!("{BY_RANK},")), "{out}");
    assert_eq!(page("b"), Some(format!("{BY_TITLE},")), "{out}");
    assert_eq!(page("c"), Some(format!("{BY_RANK},")), "{out}");
}

/// Another page's sort never comes between two filters of one expression.
#[test]
fn a_filter_after_the_sort_of_a_kept_result_gets_that_order() {
    if !has_node() {
        return;
    }
    let rank = "{{ collections.post | tagged(\"x\") | byRank | titles }}";
    let title = "{{ collections.post | tagged(\"x\") | byTitle | titles }}";
    let (page, out) = built(
        MEMO,
        &[
            ("a.njk", rank),
            ("b.njk", title),
            ("c.njk", rank),
            ("d.njk", title),
        ],
    );
    for (p, want) in [
        ("a", BY_RANK),
        ("b", BY_TITLE),
        ("c", BY_RANK),
        ("d", BY_TITLE),
    ] {
        assert_eq!(page(p).as_deref(), Some(want), "{p}: {out}");
    }
}

/// Reversing the kept list on each page: what a page shows follows the pages before it. The order
/// check sees it, so the pages are built one after another, as 11ty does (corpus probe
/// `1204-flip`), and refused where 11ty's order isn't known: a page and its layout.
#[test]
fn a_chain_whose_result_follows_the_page_order_is_built_in_that_order_or_refused() {
    if !has_node() {
        return;
    }
    let flip = "{{ collections.post | tagged(\"x\") | flip | titles }}";
    let (page, out) = built(MEMO, &[("a.njk", flip), ("b.njk", flip), ("c.njk", flip)]);
    for (p, want) in [
        ("a", "two,three,one"),
        ("b", "one,three,two"),
        ("c", "two,three,one"),
    ] {
        assert_eq!(page(p).as_deref(), Some(want), "{p}: {out}");
    }

    let content = format!("---\nlayout: l.njk\n---\n{flip}");
    let layout = format!("{flip};{{{{ content }}}}");
    let (page, out) = built(
        MEMO,
        &[
            ("_includes/l.njk", &layout),
            ("a.njk", &content),
            ("b.njk", &content),
        ],
    );
    assert_eq!(page("a"), None, "{out}");
    assert_eq!(page("b"), None, "{out}");
    assert!(out.contains("js-data-impure"), "{out}");
}

/// One page shows the kept list as it is, a later one sorts it.
#[test]
fn a_kept_result_shown_before_another_page_sorts_it_is_never_in_the_new_order() {
    if !has_node() {
        return;
    }
    let (page, out) = built(
        MEMO,
        &[
            ("a.njk", "{{ collections.post | tagged(\"x\") | titles }}"),
            (
                "b.njk",
                "{{ collections.post | tagged(\"x\") | byRank | titles }}",
            ),
        ],
    );
    expect(page("a"), "one,three,two", &out);
    expect(page("b"), BY_RANK, &out);
}

/// A variable that holds the kept list shows its new order in 11ty: never the old one here.
#[test]
fn a_variable_with_a_kept_result_is_never_in_the_old_order() {
    if !has_node() {
        return;
    }
    let (page, out) = built(
        MEMO,
        &[
            (
                "a.njk",
                "{% set x = collections.post | tagged(\"x\") | byRank %}{{ collections.post | tagged(\"x\") | byTitle | titles }};{{ x | titles }}",
            ),
            ("b.njk", "{{ collections.post | titles | length }}"),
        ],
    );
    expect(page("a"), &format!("{BY_TITLE};{BY_TITLE}"), &out);
    assert!(page("b").is_some(), "{out}");
}

/// The config keeps the list a page's variable holds, and another page sorts it.
#[test]
fn a_kept_result_another_filter_saved_is_never_in_the_old_order() {
    if !has_node() {
        return;
    }
    for give in ["{{ x | save }}", "{% set o = { l: x } %}{{ o | saveIn }}"] {
        let first = format!("{{% set x = collections.post | tagged(\"x\") | byRank %}}{give}");
        let (page, out) = built(
            &format!("{MEMO}\n  c.addFilter(\"saveIn\", (o) => {{ saved = o.l; return \"s\"; }});"),
            &[
                ("a.njk", &first),
                (
                    "b.njk",
                    "{{ collections.post | tagged(\"x\") | byTitle | titles }}",
                ),
                ("c.njk", "{{ '' | saved }}"),
            ],
        );
        expect(page("c"), BY_TITLE, &out);
    }
}

/// [`MEMO`], and filters for the arguments of a filter that is given the kept list.
const BY_ARGUMENT: &str = "
  c.addFilter(\"withText\", (l, s) => l.map((p) => p.data.title).join() + \"/\" + s);
  c.addFilter(\"sortMemo\", (s, how) => {
    if (how === \"rank\") by(memo.x); else memo.x.sort((a, b) => (a.data.title < b.data.title ? -1 : 1));
    return how;
  });";

/// The next filter's own arguments run between the two, in 11ty too: what they do to the kept list
/// is what the filter gets. Real 11ty 3.1.8: corpus probes `1204x-argside` and `1204x-argside2`.
#[test]
fn a_kept_result_the_next_filters_arguments_sort_is_in_that_order() {
    if !has_node() {
        return;
    }
    let config = format!("{MEMO}{BY_ARGUMENT}");
    let by = |how: &str| {
        format!("{{{{ collections.post | tagged(\"x\") | withText(\"\" | sortMemo(\"{how}\")) }}}}")
    };
    let (rank, title) = (by("rank"), by("title"));
    let (page, out) = built(&config, &[("a.njk", &rank)]);
    let by_rank = format!("{BY_RANK}/rank");
    assert_eq!(page("a").as_ref(), Some(&by_rank), "{out}");

    let (page, out) = built(
        &config,
        &[("a.njk", &rank), ("b.njk", &title), ("c.njk", &rank)],
    );
    assert_eq!(page("a").as_ref(), Some(&by_rank), "{out}");
    assert_eq!(page("b"), Some(format!("{BY_TITLE}/title")), "{out}");
    assert_eq!(page("c").as_ref(), Some(&by_rank), "{out}");
}

/// The same where other pages sort the list as the next filter does, which may run in between.
#[test]
fn a_kept_result_sorted_by_arguments_and_by_other_pages_is_in_its_own_pages_order() {
    if !has_node() {
        return;
    }
    let rank = "{{ collections.post | tagged(\"x\") | withText(\"\" | sortMemo(\"rank\")) }}";
    let title = "{{ collections.post | tagged(\"x\") | byTitle | titles }}";
    let names: Vec<String> = (0..12).map(|i| format!("q{i:02}")).collect();
    let paths: Vec<String> = names.iter().map(|n| format!("{n}.njk")).collect();
    let files: Vec<(&str, &str)> = paths
        .iter()
        .enumerate()
        .map(|(i, p)| (p.as_str(), if i % 2 == 0 { rank } else { title }))
        .collect();
    let (page, out) = built(&format!("{MEMO}{BY_ARGUMENT}"), &files);
    for (i, n) in names.iter().enumerate() {
        let want = if i % 2 == 0 {
            format!("{BY_RANK}/rank")
        } else {
            BY_TITLE.to_string()
        };
        assert_eq!(page(n), Some(want), "{n}: {out}");
    }
}

/// The argument is itself an expression that sorts the same kept list.
#[test]
fn a_kept_result_sorted_by_an_expression_in_the_next_filters_arguments_is_in_that_order() {
    if !has_node() {
        return;
    }
    let nested = |sort: &str| {
        format!(
            "{{{{ collections.post | tagged(\"x\") | withText(collections.post | tagged(\"x\") | {sort} | titles) }}}}"
        )
    };
    let (rank, title) = (nested("byRank"), nested("byTitle"));
    let (page, out) = built(
        &format!("{MEMO}{BY_ARGUMENT}"),
        &[("a.njk", &rank), ("b.njk", &title), ("c.njk", &rank)],
    );
    for (p, want) in [("a", BY_RANK), ("b", BY_TITLE), ("c", BY_RANK)] {
        assert_eq!(page(p), Some(format!("{want}/{want}")), "{p}: {out}");
    }
}

/// Twelve pages: `page` in turn with `others`, which sort the same kept list another way, so that
/// in any build some of those run between two calls of a page.
fn among(config: &str, page: &str, others: &str) -> (Vec<Option<String>>, String) {
    let paths: Vec<String> = (0..12).map(|i| format!("q{i:02}.njk")).collect();
    let files: Vec<(&str, &str)> = paths
        .iter()
        .enumerate()
        .map(|(i, p)| (p.as_str(), if i % 2 == 0 { page } else { others }))
        .collect();
    let (read, out) = built(config, &files);
    let pages = (0..12)
        .step_by(2)
        .map(|i| read(&format!("q{i:02}")))
        .collect();
    (pages, out)
}

const TITLE_CHAIN: &str = "{{ collections.post | tagged(\"x\") | byTitle | titles }}";

/// What a page has of the kept list is in the order the page leaves it in, or the page is refused,
/// whatever other pages do in between. Real 11ty 3.1.8: corpus probes `1204zz-var-many`,
/// `1204zz-var-many2`, `1204zz-var-loop`, `1204zz-var-arg` and `1204zz-arg-loop`.
#[test]
fn a_pages_copy_of_a_kept_result_is_never_in_the_old_order_among_pages_that_sort_it() {
    if !has_node() {
        return;
    }
    let config = format!("{MEMO}{BY_ARGUMENT}");
    let set = "{% set x = collections.post | tagged(\"x\") | byRank %}";
    let show = format!("{set}{TITLE_CHAIN};{{{{ x | titles }}}}");
    let in_loop =
        format!("{set}{TITLE_CHAIN};{{% for p in x %}}{{{{ p.data.title }}}},{{% endfor %}}");
    let by_argument = format!(
        "{set}{{{{ collections.post | tagged(\"x\") | withText(\"\" | sortMemo(\"title\")) }}}};{{{{ x | titles }}}}"
    );
    let inside = format!(
        "{{% for p in collections.post | tagged(\"x\") | byRank %}}{{{{ p.data.title }}}}:{TITLE_CHAIN},{{% endfor %}}"
    );
    let twice = format!("{BY_TITLE};{BY_TITLE}");
    for (page, others, want) in [
        (&show, TITLE_CHAIN, twice.clone()),
        (&show, show.as_str(), twice.clone()),
        (&in_loop, TITLE_CHAIN, format!("{twice},")),
        (
            &by_argument,
            TITLE_CHAIN,
            format!("{BY_TITLE}/title;{BY_TITLE}"),
        ),
        (
            &inside,
            TITLE_CHAIN,
            format!("two:{BY_TITLE},three:{BY_TITLE},two:{BY_TITLE},"),
        ),
    ] {
        let (pages, out) = among(&config, page, others);
        for got in pages {
            expect(got, &want, &out);
        }
    }
}

/// A filter given the kept list twice sorts the one and shows the other: the same list in 11ty
/// (corpus probe `1204z-arglist-sort`).
#[test]
fn a_kept_result_given_twice_to_one_filter_is_never_in_the_old_order() {
    if !has_node() {
        return;
    }
    let config = format!(
        "{MEMO}
  c.addFilter(\"sortBoth\", (l, m) => {{
    l.sort((a, b) => (a.data.title < b.data.title ? -1 : 1));
    return m.map((p) => p.data.title).join();
  }});"
    );
    let page = "{{ collections.post | tagged(\"x\") | sortBoth(collections.post | tagged(\"x\") | byRank) }}";
    let (pages, out) = among(&config, page, &TITLE_CHAIN.repeat(4));
    for got in pages {
        expect(got, BY_TITLE, &out);
    }
}

/// A page that reads the content of one that sorts the list renders after it in 11ty, and finds
/// that order (corpus probe `1204z-content2`). The calls of `idle` give the other page the time to
/// render while this one has the list.
#[test]
fn a_kept_result_beside_the_content_of_a_page_that_sorts_it_is_in_that_order() {
    if !has_node() {
        return;
    }
    let idle = "(\"\" | idle) ~ ".repeat(40);
    let page = format!(
        "{{{{ collections.post | tagged(\"x\") | withText({idle}collections.other[0].templateContent) }}}}"
    );
    let other = "---\ntags: other\n---\n{{ collections.post | tagged(\"x\") | byRank | titles }}";
    let (read, out) = built(
        &format!("{MEMO}{BY_ARGUMENT}\n  c.addFilter(\"idle\", (s) => s);"),
        &[("b.njk", &page), ("o.njk", other)],
    );
    expect(read("b"), &format!("{BY_RANK}/{BY_RANK}"), &out);
    expect(read("o"), BY_RANK, &out);
}

/// The same where one more page sorts the list: 11ty tries the page again after every other one,
/// not only after the one it reads (corpus probe `1204zz-content3`).
#[test]
fn a_kept_result_beside_the_content_of_a_later_page_is_in_the_order_all_pages_leave_it_in() {
    if !has_node() {
        return;
    }
    let page =
        "{{ collections.post | tagged(\"x\") | withText(collections.other[0].templateContent) }}";
    // The page asks for the content before it is there, and tries again before the last page sorts.
    let idle = |n: usize| "{{ \"\" | idle }}".repeat(n);
    let other = format!(
        "---\ntags: other\n---\n{}{{{{ collections.post | tagged(\"x\") | byRank | titles }}}}",
        idle(20)
    );
    let late = format!("{}{TITLE_CHAIN}", idle(100));
    for _ in 0..5 {
        let (read, out) = built(
            &format!("{MEMO}{BY_ARGUMENT}\n  c.addFilter(\"idle\", (s) => s);"),
            &[("b.njk", page), ("o.njk", &other), ("z.njk", &late)],
        );
        expect(read("b"), &format!("{BY_TITLE}/{BY_RANK}"), &out);
    }
}
