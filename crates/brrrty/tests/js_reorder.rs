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
    built_with(config, files, &[])
}

/// [`built`] with more in the environment.
fn built_with(
    config: &str,
    files: &[(&str, &str)],
    env: &[(&str, &str)],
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
        .env("BRRRTY_JS_RANDOM_SEED", "1")
        .envs(env.iter().copied())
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

/// A `tt` page is a JavaScript function of its data, compiled by the site's own extension.
const TT: &str = "c.addTemplateFormats(\"tt\");
  const titles = (l) => l.map((p) => p.data.title).join();";

fn engine(state: &str, pages: &[(&str, &str)]) -> String {
    let does: String = pages
        .iter()
        .map(|(n, f)| format!("    {n}: {f},\n"))
        .collect();
    format!(
        "{TT}\n  {state}\n  const does = {{\n{does}  }};
  c.addExtension(\"tt\", {{ compile: (s) => does[s.trim()] }});"
    )
}

const REVERSES: (&str, &str) = ("rev", "(d) => titles(d.collections.post.reverse())");
const SHOWS: (&str, &str) = ("shows", "(d) => titles(d.collections.post)");

/// An engine that keeps what a render was given would show the pages after a reverse the new
/// order, which only 11ty's one list has. A `WeakMap` or a comparison never reads the list again.
#[test]
fn a_reverse_of_a_list_a_custom_engine_kept_is_refused() {
    if !has_node() {
        return;
    }
    // What 11ty shows: the list as the reverse left it, or the text made before it.
    for (what, keeps, uses, eleventy) in [
        (
            "a list",
            "(d) => { kept ??= d.collections.post; return \"k\"; }",
            "() => titles(kept)",
            "two,three,one",
        ),
        (
            "collections",
            "(d) => { kept ??= d.collections; return \"k\"; }",
            "() => titles(kept.post)",
            "two,three,one",
        ),
        (
            "the data",
            "(d) => { kept ??= d; return \"k\"; }",
            "() => titles(kept.collections.post)",
            "two,three,one",
        ),
        (
            "a list in an object",
            "(d) => { kept ??= { l: [d.collections.post] }; return \"k\"; }",
            "() => titles(kept.l[0])",
            "two,three,one",
        ),
        (
            "text by its list",
            "(d) => { const l = d.collections.post; if (!memo.has(l)) memo.set(l, titles(l)); kept = l; return memo.get(l); }",
            "(d) => { const l = d.collections.post; if (!memo.has(l)) memo.set(l, titles(l)); kept = l; return memo.get(l); }",
            "one,three,two",
        ),
        (
            "the last list",
            "(d) => { const l = d.collections.post; if (kept !== l) { kept = l; text = titles(l); } return text; }",
            "(d) => { const l = d.collections.post; if (kept !== l) { kept = l; text = titles(l); } return text; }",
            "one,three,two",
        ),
    ] {
        let config = engine(
            "let kept, text; const memo = new WeakMap();",
            &[("keeps", keeps), ("uses", uses), REVERSES],
        );
        let (page, out) = built(
            &config,
            &[("a.tt", "keeps"), ("b.tt", "rev"), ("c.tt", "uses")],
        );
        assert_eq!(page("b"), None, "{what}: {out}");
        expect(page("c"), eleventy, &out);
    }
}

/// A page that only reads the list isn't written in the order before a change Brrrty refuses.
#[test]
fn a_page_after_a_refused_change_by_a_custom_engine_is_refused() {
    if !has_node() {
        return;
    }
    let config = engine(
        "",
        &[
            (
                "adds",
                "(d) => String(d.collections.post.push(d.collections.post[0]))",
            ),
            SHOWS,
            ("plain", "() => \"p\""),
        ],
    );
    let (page, out) = built(
        &config,
        &[
            ("a.tt", "adds"),
            ("b.tt", "shows"),
            ("c.njk", READS),
            ("d.tt", "plain"),
        ],
    );
    assert_eq!(page("b"), None, "{out}");
    // 11ty renders it before the extension's pages.
    assert_eq!(page("c").as_deref(), Some("one,three,two"), "{out}");
    assert_eq!(page("a"), None, "{out}");
    assert_eq!(page("d").as_deref(), Some("p"), "{out}");
}

/// The list is used after its render: in a timer, or by a promise nothing waited for.
#[test]
fn a_list_a_custom_engine_uses_after_its_render_is_refused() {
    if !has_node() {
        return;
    }
    let config = engine(
        "",
        &[
            (
                "late",
                "(d) => { const l = d.collections.post; setTimeout(() => l.reverse(), 30); return \"l\"; }",
            ),
            (
                "waits",
                "async (d) => { await new Promise((r) => setTimeout(r, 200)); return titles(d.collections.post); }",
            ),
        ],
    );
    let (page, out) = built(&config, &[("a.tt", "late"), ("b.tt", "waits")]);
    assert!(
        page("a").is_none() || page("b").is_none(),
        "neither is refused: {out}"
    );
}

/// Without a reorder, what an engine keeps is the same list in 11ty and here.
#[test]
fn a_custom_engine_that_keeps_collections_and_reorders_nothing_builds() {
    if !has_node() {
        return;
    }
    let config = engine(
        "let kept;",
        &[(
            "keeps",
            "(d) => { kept ??= d.collections; return titles(kept.post); }",
        )],
    );
    let (page, out) = built(&config, &[("a.tt", "keeps"), ("b.tt", "keeps")]);
    for p in ["a", "b"] {
        assert_eq!(page(p).as_deref(), Some("one,three,two"), "{p}: {out}");
    }
}

/// 11ty renders the layouts of all pages side by side, and each reverse undoes the one before.
#[test]
fn a_layout_that_reverses_a_list_another_layout_reads_is_refused() {
    if !has_node() {
        return;
    }
    let config = engine(
        "",
        &[
            (
                "turn",
                "(d) => titles(d.collections.post.reverse()) + d.content",
            ),
            ("plain", "(d) => `<i>${d.content}</i>`"),
        ],
    );
    for (other, refused) in [("turn", true), ("plain", false)] {
        let b = format!("---\nlayout: {other}.tt\n---\nb");
        let (page, out) = built(
            &config,
            &[
                ("_includes/turn.tt", "turn"),
                ("_includes/plain.tt", "plain"),
                ("a.njk", "---\nlayout: turn.tt\n---\na"),
                ("b.njk", &b),
            ],
        );
        assert_eq!(page("a").is_none(), refused, "{other}: {out}");
        assert_eq!(page("b").is_none(), refused, "{other}: {out}");
        if !refused {
            assert_eq!(page("a").as_deref(), Some("two,three,onea"), "{out}");
            assert_eq!(page("b").as_deref(), Some("<i>b</i>"), "{out}");
        }
    }
}

/// Any other change to the data is still refused, and so is a reverse next to one.
#[test]
fn a_custom_engine_that_changes_the_data_another_way_is_refused() {
    if !has_node() {
        return;
    }
    for change in [
        "d.collections.post.push(1)",
        "d.collections.post[0] = d.collections.post[1]",
        "Array.prototype.reverse.call(d.collections.post)",
        "d.collections.post.reverse()[0].data.title = \"x\"",
    ] {
        let does = format!("(d) => {{ {change}; return \"w\"; }}");
        let config = engine("", &[("writes", &does), SHOWS]);
        let (page, out) = built(&config, &[("a.tt", "writes"), ("b.tt", "shows")]);
        assert_eq!(page("a"), None, "{change}: {out}");
        assert!(out.contains("changes the data it is given"), "{out}");
    }
}

/// Following a reorder renders pages again. One that draws a random number gives the first again.
#[test]
fn a_page_rendered_again_draws_the_same_random_numbers() {
    if !has_node() {
        return;
    }
    let config = engine(
        "",
        &[
            (
                "draws",
                "(d) => `${Math.random()} ${titles(d.collections.post)}`",
            ),
            REVERSES,
            SHOWS,
        ],
    );
    let text = |b: &str| {
        let (page, out) = built(&config, &[("a.tt", "draws"), ("b.tt", b)]);
        page("a").unwrap_or_else(|| panic!("{out}"))
    };
    assert_eq!(text("rev"), text("shows"));
}

/// A feed that reverses a collection of the config's and waits for the transforms of each entry.
#[test]
fn a_reverse_by_a_render_that_waits_for_transforms_is_followed() {
    if !has_node() {
        return;
    }
    let entries = "async (d) => {
      const f = c.getFilters().renderTransforms;
      let out = \"\";
      for (const p of d.collections.list.reverse()) {
        out += p.data.title + (await f.call({ page: d.page }, p.content, p.data.page, \"https://example.com/\")).trim();
      }
      return out;
    }";
    let base = "function eleventyHtmlBasePlugin(c) {
    c.addFilter(\"addPathPrefixToFullUrl\", (u) => u);
    c.htmlTransformer.addUrlTransform([\"html\"], (u) => u, { priority: -2 });
  }
  eleventyHtmlBasePlugin.eleventyPackage = \"@11ty/eleventy/html-base-plugin\";
  c.addPlugin(eleventyHtmlBasePlugin);
  c.addTransform(\"up\", async (s) => { await new Promise((r) => setTimeout(r, 2)); return s.toUpperCase(); });
  c.addCollection(\"list\", (api) => { return [...api.getFilteredByGlob(\"src/p/*.md\")]; });";
    let config = engine(
        base,
        &[
            ("rev", "(d) => titles(d.collections.list.reverse())"),
            ("shows", "(d) => titles(d.collections.list)"),
            ("entries", entries),
        ],
    );
    let (page, out) = built(
        &config,
        &[
            ("a.tt", "rev"),
            (
                "b.tt",
                "---\neleventyExcludeFromCollections: true\n---\nentries",
            ),
            ("c.tt", "shows"),
        ],
    );
    assert_eq!(page("a").as_deref(), Some("TWO,THREE,ONE"), "{out}");
    let entries = "ONE<P>X</P>THREE<P>X</P>TWO<P>X</P>";
    assert_eq!(page("b").as_deref(), Some(entries), "{out}");
    assert_eq!(page("c").as_deref(), Some("ONE,THREE,TWO"), "{out}");
}

/// A page rendered again in a list's new order has new content, which the pages that show it get
/// (corpus probe `1167-content`).
#[test]
fn the_content_of_a_page_rendered_again_is_never_the_old_one() {
    if !has_node() {
        return;
    }
    let config = engine(
        "c.addFilter(\"content\", (l) => l.map((p) => p.content.trim()).join());",
        &[
            REVERSES,
            SHOWS,
            (
                "x",
                "(d) => d.collections.x.map((p) => p.content.trim()).join()",
            ),
        ],
    );
    let alone = |body: &str| format!("---\neleventyExcludeFromCollections: true\n---\n{body}");
    let (page, out) = built(
        &config,
        &[
            ("a.tt", "rev"),
            ("b.tt", "---\ntags: x\n---\nshows"),
            ("c.tt", &alone("x")),
        ],
    );
    assert_eq!(page("b").as_deref(), Some("two,three,one"), "{out}");
    assert_eq!(page("c").as_deref(), Some("two,three,one"), "{out}");
    // The same after a filter's sort.
    let (page, out) = built(
        &config,
        &[
            ("a.njk", SORTS),
            ("b.njk", &format!("---\ntags: x\n---\n{READS}")),
            ("c.njk", &alone("{{ collections.x | content }}")),
        ],
    );
    assert_eq!(page("b").as_deref(), Some(SORTED), "{out}");
    assert_eq!(page("c").as_deref(), Some(SORTED), "{out}");
}

/// What an engine keeps of a render's data is what counts, not all the render was given: its
/// `page`, or another object with no list in it, shows no order.
#[test]
fn an_engine_that_keeps_an_object_with_no_list_in_it_builds() {
    if !has_node() {
        return;
    }
    let config = engine(
        "let kept = [];",
        &[
            (
                "rev",
                "(d) => { kept = [d.page, d.eleventy, d.site]; return titles(d.collections.post.reverse()); }",
            ),
            SHOWS,
        ],
    );
    // A paginated page's data gives a new wrapper of each object on every read.
    let paged = "---\npagination:\n  data: of\n  size: 1\nof: [1]\nsite:\n  name: x\n---\nrev";
    let (page, out) = built(
        &config,
        &[
            ("a.tt", paged),
            ("b.tt", "---\nsite:\n  name: y\n---\nrev"),
            ("c.tt", "shows"),
        ],
    );
    assert_eq!(page("a").as_deref(), Some("two,three,one"), "{out}");
    assert_eq!(page("b").as_deref(), Some("one,three,two"), "{out}");
    assert_eq!(page("c").as_deref(), Some("one,three,two"), "{out}");
}

/// A page that remembers what it made of a list remembers it from before the reverse in Brrrty's
/// first render, and from after it in 11ty: never written with the old order.
#[test]
fn a_custom_engine_that_remembers_what_it_made_of_a_reordered_list_is_refused() {
    if !has_node() {
        return;
    }
    let after = "two,three,one";
    for (what, memo) in [
        ("text", "(d) => (kept ??= titles(d.collections.post))"),
        (
            "text by url",
            "(d) => (byUrl[d.page.url] ??= titles(d.collections.post))",
        ),
        (
            "titles",
            "(d) => (kept ??= d.collections.post.map((p) => p.data.title)).join()",
        ),
        ("a copy", "(d) => titles(kept ??= [...d.collections.post])"),
        (
            "a function",
            "(d) => { kept ??= ((t) => () => t)(titles(d.collections.post)); return kept(); }",
        ),
    ] {
        let config = engine("let kept; const byUrl = {};", &[REVERSES, ("memo", memo)]);
        let (page, out) = built(&config, &[("a.tt", "rev"), ("b.tt", "memo")]);
        expect(page("b"), after, &format!("{what}: {out}"));
        assert!(page("b").is_none() || page("a").is_some(), "{what}: {out}");
    }
}

/// The same where a filter in a Nunjucks page sorts the list.
#[test]
fn a_custom_engine_that_remembers_a_list_a_filter_sorted_is_refused() {
    if !has_node() {
        return;
    }
    let config = engine(
        "let kept;",
        &[("memo", "(d) => (kept ??= titles(d.collections.post))")],
    );
    let (page, out) = built(&config, &[("a.njk", SORTS), ("b.tt", "memo")]);
    expect(page("b"), SORTED, &out);
}

/// A filter that gives a function which remembers the list, called by a page rendered again.
#[test]
fn a_function_a_filter_made_from_a_reordered_list_is_never_the_old_one() {
    if !has_node() {
        return;
    }
    let config = engine(
        "let kept;
  c.addFilter(\"maker\", (l) => { if (!kept) { const t = l.map((p) => p.data.title).join(); kept = () => t; } return kept; });",
        &[REVERSES],
    );
    let (page, out) = built(
        &config,
        &[
            ("a.tt", "rev"),
            ("b.njk", "{% set f = collections.post | maker %}{{ f() }}"),
        ],
    );
    // 11ty renders the Nunjucks page first.
    expect(page("b"), "one,three,two", &out);
    let (page, out) = built(
        &config,
        &[
            ("a.njk", SORTS),
            ("b.njk", "{% set f = collections.post | maker %}{{ f() }}"),
        ],
    );
    expect(page("b"), SORTED, &out);
}

/// Pages that remember their url by the list, by `collections`, or by the last list seen: 11ty gives
/// every render the same ones, so each page gives the url of the first.
const REMEMBER: [(&str, &str); 5] = [
    (
        "a weak map",
        "(d) => { const l = d.collections.post; if (!weak.has(l)) weak.set(l, d.page.url); return weak.get(l); }",
    ),
    (
        "a weak map by collections",
        "(d) => { const l = d.collections; if (!weak.has(l)) weak.set(l, d.page.url); return weak.get(l); }",
    ),
    (
        "a weak set",
        "(d) => { const l = d.collections.post; if (!seen.has(l)) { seen.add(l); text = d.page.url; } return text; }",
    ),
    (
        "a weak reference",
        "(d) => { const l = d.collections.post; if (kept?.deref() !== l) { kept = new WeakRef(l); text = d.page.url; } return text; }",
    ),
    (
        "the last list",
        "(d) => { const l = d.collections.post; if (kept !== l) { kept = l; text = d.page.url; } return text; }",
    ),
];
const REMEMBERS: &str = "let kept, text; const weak = new WeakMap(), seen = new WeakSet();";

/// Where no page reorders a list, a list is one object for every render, also where the data can't be
/// frozen (a config that names an event before the build).
#[test]
fn a_custom_engine_that_remembers_by_a_list_builds_where_nothing_is_reordered() {
    if !has_node() {
        return;
    }
    for (what, memo) in REMEMBER {
        for before in ["", "c.on(\"eleventy.before\", () => {});"] {
            let config = engine(&format!("{REMEMBERS} {before}"), &[("memo", memo)]);
            let (page, out) = built(&config, &[("a.tt", "memo"), ("b.tt", "memo")]);
            for p in ["a", "b"] {
                assert_eq!(page(p).as_deref(), Some("/a/"), "{what}, {p}: {out}");
            }
        }
    }
}

/// The same where a page does reorder one: that page is refused, so the build fails.
#[test]
fn a_custom_engine_that_remembers_by_a_list_is_refused_where_one_is_reordered() {
    if !has_node() {
        return;
    }
    for (what, memo) in REMEMBER {
        let config = engine(REMEMBERS, &[REVERSES, ("memo", memo)]);
        let (page, out) = built(
            &config,
            &[("a.tt", "memo"), ("b.tt", "rev"), ("c.tt", "memo")],
        );
        assert_eq!(page("b"), None, "{what}: {out}");
        assert!(
            out.contains("changes the data it is given"),
            "{what}: {out}"
        );
    }
}

/// `n` pages that read a list after one that reverses it, all in one site.
fn many(n: usize, reads: &str, state: &str) -> (Option<String>, String) {
    let config = engine(state, &[REVERSES, ("reads", reads)]);
    let names: Vec<String> = (0..n).map(|i| format!("n{i:03}.tt")).collect();
    let mut files = vec![("a.tt", "rev")];
    files.extend(names.iter().map(|f| (f.as_str(), "reads")));
    let (page, out) = built_with(&config, &files, &[("BRRRTY_JS_TRACE", "1")]);
    (page("a"), out)
}

/// A list that a few renders keep and then let go of, and only compare, is found.
#[test]
fn a_list_a_custom_engine_keeps_for_a_few_renders_is_refused() {
    if !has_node() {
        return;
    }
    let reads = "(d) => {
      const l = d.collections.post;
      n++;
      if (n % 12 === 2) { kept = l; text = titles(l); }
      const out = kept === l ? text : titles(l);
      if (n % 12 === 6) kept = null;
      return out;
    }";
    let (a, out) = many(60, reads, "let kept, text, n = 0;");
    assert_eq!(a, None, "{out}");
}

/// Each look for kept lists is a whole garbage collection: there must not be one for every render.
#[test]
fn garbage_collections_do_not_grow_with_every_render() {
    if !has_node() {
        return;
    }
    // One line for each run of the build that has them.
    let count = |out: &str| -> (usize, usize) {
        out.lines()
            .filter_map(|l| {
                let (looks, rest) = l
                    .strip_prefix("note: ")?
                    .split_once(" garbage collections to look for lists that ")?;
                let renders = rest.strip_suffix(" renders left")?;
                Some((looks.parse().ok()?, renders.parse().ok()?))
            })
            .next_back()
            .unwrap_or_else(|| panic!("no count: {out}"))
    };
    const LENGTH: &str = "(d) => String(d.collections.post.length)";
    let looks = |n: usize| {
        let (a, out) = many(n, LENGTH, "");
        assert_eq!(a.as_deref(), Some("two,three,one"), "{out}");
        count(&out)
    };
    let (few, renders) = looks(40);
    assert!(few > 0 && renders > 40, "{few} for {renders}");
    let (many, renders) = looks(400);
    assert!(renders > 400, "{renders}");
    assert!(
        many < 60,
        "{many} garbage collections for {renders} renders"
    );
    // One, at the end, where no page reorders a list.
    let config = engine("c.on(\"eleventy.before\", () => {});", &[("reads", LENGTH)]);
    let names: Vec<String> = (0..40).map(|i| format!("n{i}.tt")).collect();
    let files: Vec<(&str, &str)> = names.iter().map(|f| (f.as_str(), "reads")).collect();
    let (_, out) = built_with(&config, &files, &[("BRRRTY_JS_TRACE", "1")]);
    assert_eq!(count(&out), (1, 40), "{out}");
}

/// What the layouts of pages `a`, `b`... give, each a custom engine's function named in `layouts`.
fn laid_out(
    state: &str,
    does: &[(&str, &str)],
    layouts: &[&str],
) -> (impl Fn(&str) -> Option<String> + use<>, String) {
    let includes: Vec<(String, &str)> = does
        .iter()
        .map(|(n, _)| (format!("_includes/{n}.tt"), *n))
        .collect();
    let pages: Vec<(String, String)> = layouts
        .iter()
        .zip('a'..)
        .map(|(l, p)| (format!("{p}.njk"), format!("---\nlayout: {l}\n---\n{p}")))
        .collect();
    let mut files: Vec<(&str, &str)> = includes.iter().map(|(p, t)| (p.as_str(), *t)).collect();
    files.extend(pages.iter().map(|(p, t)| (p.as_str(), t.as_str())));
    files.extend([
        ("_includes/base.njk", "<b>{{ content | safe }}</b>"),
        (
            "_includes/reads.njk",
            "{{ collections.post | titles }}/{{ content | safe }}",
        ),
        ("_includes/inner.tt", "---\nlayout: base.njk\n---\nsorts"),
        ("_includes/under.tt", "---\nlayout: reads.njk\n---\nsorts"),
        ("_includes/chain.tt", "---\nlayout: shows.tt\n---\nsorts"),
        (
            "_includes/around.tt",
            "---\nlayout: changed.tt\n---\nchanged",
        ),
    ]);
    built(&engine(state, does), &files)
}

const SORTS_TT: (&str, &str) = ("sorts", "(d) => titles(d.collections.post.sort(rank))");
const RANK: &str = "const rank = (a, b) => b.data.rank - a.data.rank;";

/// 11ty renders a page's layout once. Real 11ty 3.1.8 gives each of these.
#[test]
fn a_custom_engines_layout_that_reorders_a_list_runs_once() {
    if !has_node() {
        return;
    }
    let turns = "titles(d.collections.post.reverse())";
    for (what, turn, text) in [
        (
            "a counter",
            format!("(d) => {turns} + (++n)"),
            "two,three,one1",
        ),
        (
            "only the first",
            format!("(d) => (n++ ? \"later\" : {turns})"),
            "two,three,one",
        ),
        (
            "a log of urls",
            format!("(d) => {{ log.push(d.page.url); {turns}; return log.join(\"|\"); }}"),
            "/a/",
        ),
    ] {
        let (page, out) = laid_out(
            "let n = 0; const log = [];",
            &[("turn", &turn)],
            &["turn.tt"],
        );
        assert_eq!(page("a").as_deref(), Some(text), "{what}: {out}");
    }
}

/// What the layout of one page notes, the layout of another shows.
#[test]
fn what_a_layout_that_reorders_a_list_adds_to_a_log_is_added_once() {
    if !has_node() {
        return;
    }
    let turn = "(d) => { log.push(titles(d.collections.post)); d.collections.post.reverse(); return \"t\"; }";
    let (page, out) = laid_out(
        "const log = [];",
        &[("turn", turn), ("log", "(d) => log.join(\"|\")")],
        &["turn.tt", "log.tt"],
    );
    assert_eq!(page("a").as_deref(), Some("t"), "{out}");
    assert_eq!(page("b").as_deref(), Some("one,three,two"), "{out}");
}

/// 11ty runs the layouts of all pages side by side, so a list may be sorted by one while another waits:
/// no order check runs them so. Real 11ty 3.1.8 gives `b` two orders where it waits in between.
#[test]
fn layouts_of_several_pages_that_sort_one_list_are_refused() {
    if !has_node() {
        return;
    }
    let waits = "async (d) => { const l = d.collections.post, was = titles(l); await new Promise((r) => setTimeout(r, 5)); const same = was === titles(l); l.sort(rank); return titles(l) + same; }";
    for (what, sorts, layouts) in [
        ("they wait", waits, ["sorts.tt", "sorts.tt"]),
        ("they only sort", SORTS_TT.1, ["sorts.tt", "sorts.tt"]),
        (
            "one has a layout of its own",
            SORTS_TT.1,
            ["sorts.tt", "inner.tt"],
        ),
    ] {
        let (page, out) = laid_out(RANK, &[("sorts", sorts)], &layouts);
        assert_eq!((page("a"), page("b")), (None, None), "{what}: {out}");
        assert!(out.contains("side by side"), "{what}: {out}");
    }
}

/// The layouts of one page run one after the other, so one that waits has the list to itself.
#[test]
fn a_layout_of_one_page_that_waits_and_sorts_a_list_builds() {
    if !has_node() {
        return;
    }
    let waits = "async (d) => { const l = d.collections.post, was = titles(l); await new Promise((r) => setTimeout(r, 5)); const same = was === titles(l); l.sort(rank); return titles(l) + same; }";
    let (page, out) = laid_out(RANK, &[("sorts", waits)], &["sorts.tt"]);
    assert_eq!(page("a").as_deref(), Some("two,one,threetrue"), "{out}");
}

/// 11ty gives the second layout the list as the first one left it.
#[test]
fn layouts_that_sort_one_list_and_show_the_order_before_are_refused() {
    if !has_node() {
        return;
    }
    for (what, sorts) in [
        (
            "before the sort",
            "(d) => { const t = titles(d.collections.post); d.collections.post.sort(rank); return t; }",
        ),
        (
            "remembered by url",
            "(d) => { const t = (byUrl[d.page.url] ??= titles(d.collections.post)); d.collections.post.sort(rank); return t; }",
        ),
        (
            "a counter",
            "(d) => titles(d.collections.post.sort(rank)) + (++n)",
        ),
    ] {
        let (page, out) = laid_out(
            &format!("{RANK} const byUrl = {{}}; let n = 0;"),
            &[("sorts", sorts)],
            &["sorts.tt", "sorts.tt"],
        );
        assert!(
            page("a").is_none() || page("b").is_none(),
            "{what}: neither is refused: {out}"
        );
        if what == "a counter" {
            continue;
        }
        expect(page("a"), "one,three,two", &format!("{what}: {out}"));
        expect(page("b"), SORTED, &format!("{what}: {out}"));
    }
}

/// In 11ty the first layout gets the list as it was made and the others as that one left it, so code
/// that compares the orders it saw finds two. Real 11ty 3.1.8 gives each of these.
#[test]
fn layouts_that_sort_one_list_and_compare_its_orders_are_never_told_they_are_equal() {
    if !has_node() {
        return;
    }
    let changed = "(d) => { const l = d.collections.post, now = titles(l); const n = prev && prev !== now ? \"changed:\" : \"same:\"; prev = now; l.sort(rank); return n + titles(l); }";
    let adds = "(d) => { const l = d.collections.post; seen.add(titles(l)); l.sort(rank); return titles(l); }";
    let size = ("size", "() => String(seen.size)");
    let transform = "c.addTransform(\"t\", (s) => s + (seen.size > 1 ? \"!\" : \"\"));";
    let marked = format!("{SORTED}!");
    let changes = format!("changed:{SORTED}");
    let mut wrong = Vec::new();
    for (what, more, does, layouts, wants) in [
        (
            "the layout of a second page",
            "",
            vec![("changed", changed)],
            vec!["changed.tt", "changed.tt"],
            vec![("b", changes.as_str())],
        ),
        (
            "the outer layout of one page",
            "",
            vec![("changed", changed)],
            vec!["around.tt"],
            vec![("a", changes.as_str())],
        ),
        (
            "the layout of a third page",
            "",
            vec![("adds", adds), size],
            vec!["adds.tt", "adds.tt", "size.tt"],
            vec![("c", "2")],
        ),
        (
            "a transform",
            transform,
            vec![("adds", adds)],
            vec!["adds.tt", "adds.tt"],
            vec![("a", marked.as_str()), ("b", marked.as_str())],
        ),
    ] {
        let state = format!("{RANK} let prev; const seen = new Set(); {more}");
        let (page, out) = laid_out(&state, &does, &layouts);
        for (p, want) in wants {
            if let Some(text) = page(p).filter(|text| text != want) {
                wrong.push(format!("{what}: {p} is {text}, not {want}"));
            } else if page(p).is_none() {
                // By what follows the lists, or by the order check.
                let said = out.contains("in place") || out.contains("js-data-impure");
                assert!(said, "{what}: {out}");
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The outer layout of a page shows the list as the inner one left it.
#[test]
fn a_layout_around_one_that_sorts_a_list_never_shows_the_order_before() {
    if !has_node() {
        return;
    }
    for (layout, text) in [
        ("chain.tt", SORTED),
        ("under.tt", "two,one,three/two,one,three"),
    ] {
        let (page, out) = laid_out(RANK, &[SORTS_TT, SHOWS], &[layout]);
        expect(page("a"), text, &format!("{layout}: {out}"));
        assert!(
            page("a").is_some() || out.contains("sorts or reverses a list in place"),
            "{out}"
        );
    }
}

/// An item's `data` holds the same `collections`, in the new order too.
#[test]
fn a_layout_that_reverses_a_list_and_reads_it_through_an_item_is_never_in_the_old_order() {
    if !has_node() {
        return;
    }
    let turn = "(d) => { const l = d.collections.post; l.reverse(); return titles(l[0].data.collections.post); }";
    let (page, out) = laid_out("", &[("turn", turn)], &["turn.tt"]);
    expect(page("a"), "two,three,one", &out);
}

/// Only the order check can tell that the outer layout shows the same from the list as the inner one
/// left it.
#[test]
fn layouts_of_one_page_that_sort_one_list_are_refused_without_the_order_check() {
    if !has_node() {
        return;
    }
    let config = engine(RANK, &[SORTS_TT]);
    let files = |rhai: &'static str| {
        [
            ("../brrrty.config.rhai", rhai),
            ("_includes/sorts.tt", "sorts"),
            ("_includes/inner.tt", "---\nlayout: sorts.tt\n---\nsorts"),
            ("a.njk", "---\nlayout: inner.tt\n---\na"),
        ]
    };
    let on = "config.set_js_config(\"node\");\n";
    let off = "config.set_js_config(\"node\");\nconfig.set_order_check(false);\n";
    let (page, out) = built(&config, &files(on));
    assert_eq!(page("a").as_deref(), Some(SORTED), "{out}");
    let (page, out) = built(&config, &files(off));
    assert_eq!(page("a"), None, "{out}");
}

/// Whether a layout in which a filter sorts gives the same from the sorted list takes a second render.
/// The layouts of other pages never show what that one adds. Real 11ty 3.1.8 gives each of these.
#[test]
fn what_a_layout_with_a_filters_sort_adds_to_a_log_is_added_once() {
    if !has_node() {
        return;
    }
    let config = engine(
        "const log = [];
  c.addFilter(\"note\", (u) => { log.push(u); return \"n\"; });
  c.addFilter(\"log\", () => log.join(\"|\"));",
        &[("log", "(d) => log.join(\"|\")")],
    );
    let notes = format!("{{{{ page.url | note }}}}{SORTS}");
    for (what, last) in [("an engine", "log.tt"), ("a filter", "log.njk")] {
        let b = format!("---\nlayout: {last}\n---\nb");
        let (page, out) = built(
            &config,
            &[
                ("_includes/notes.njk", &notes),
                ("_includes/log.tt", "log"),
                ("_includes/log.njk", "{{ '' | log }}"),
                ("a.njk", "---\nlayout: notes.njk\n---\na"),
                ("b.njk", &b),
            ],
        );
        assert_eq!(
            page("a").as_deref(),
            Some("ntwo,one,three"),
            "{what}: {out}"
        );
        assert_eq!(page("b").as_deref(), Some("/a/"), "{what}: {out}");
    }
}

/// Node's garbage collector can leave a wrapper that nothing holds, now and then. That is no list the
/// engine kept, for which the build would run again and be refused.
#[test]
fn a_list_the_garbage_collector_left_is_not_one_a_custom_engine_keeps() {
    if !has_node() {
        return;
    }
    let leaves = ("BRRRTY_JS_TEST_GC_LEAVES", "1");
    let config = engine(RANK, &[SORTS_TT, REVERSES, SHOWS]);
    let page = "---\nlayout: sorts.tt\n---\nx";
    let (page, out) = built_with(
        &config,
        &[
            ("_includes/sorts.tt", "sorts"),
            ("a.tt", "rev"),
            ("b.tt", "shows"),
            ("c.njk", page),
        ],
        &[leaves],
    );
    for (p, text) in [
        ("a", "two,three,one"),
        ("b", "two,three,one"),
        ("c", SORTED),
    ] {
        assert_eq!(page(p).as_deref(), Some(text), "{p}: {out}");
    }
    // One it does keep is still found.
    let config = engine(
        "let kept;",
        &[
            (
                "keeps",
                "(d) => { kept ??= d.collections.post; return \"k\"; }",
            ),
            REVERSES,
        ],
    );
    let (page, out) = built_with(&config, &[("a.tt", "keeps"), ("b.tt", "rev")], &[leaves]);
    assert_eq!(page("b"), None, "{out}");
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

/// [`MEMO`], and calls outside a filter chain that sort the kept list: a shortcode, one that waits
/// first, and a filter on something else.
fn with_sorts() -> String {
    format!(
        "{MEMO}
  const sortMemo = (how) => {{
    if (how === \"rank\") by(memo.x); else memo.x.sort((a, b) => (a.data.title < b.data.title ? -1 : 1));
    return \"\";
  }};
  c.addShortcode(\"sortit\", sortMemo);
  c.addShortcode(\"sortlater\", async (how) => {{ await null; return sortMemo(how); }});
  c.addFilter(\"sortMemo\", (s, how) => sortMemo(how) + s);
  let calls = 0;
  c.addShortcode(\"note\", (s) => {{ calls++; return s; }});
  c.addAsyncShortcode(\"noteLater\", async (s) => {{ await null; calls++; return s; }});"
    )
}

/// A call outside the chain changes what the page has of the kept list as well. Real 11ty 3.1.8:
/// corpus probes `1204q-k-short`, `1204q-k-short2`, `1204q-d-filter-sort` and `1204q-d-short-loop`.
#[test]
fn a_pages_copy_of_a_kept_result_is_never_in_the_order_before_a_call_outside_the_chain() {
    if !has_node() {
        return;
    }
    let config = with_sorts();
    let set = "{% set x = collections.post | tagged(\"x\") | byRank %}";
    let shortcode = format!("{set}{{% sortit \"title\" %}}{{{{ x | titles }}}}");
    let later = format!("{set}{{% sortlater \"title\" %}}{{{{ x | titles }}}}");
    let filter = format!("{set}{{{{ \"\" | sortMemo(\"title\") }}}}{{{{ x | titles }}}}");
    let in_loop = "{% for p in collections.post | tagged(\"x\") | byRank %}{{ p.data.title }},{% sortit \"title\" %}{% endfor %}";
    for (page, others, want) in [
        (shortcode.as_str(), TITLE_CHAIN, BY_TITLE),
        (&shortcode, &shortcode, BY_TITLE),
        (&later, TITLE_CHAIN, BY_TITLE),
        (&filter, TITLE_CHAIN, BY_TITLE),
        (in_loop, TITLE_CHAIN, "two,three,two,"),
    ] {
        let (pages, out) = among(&config, page, others);
        for got in pages {
            expect(got, want, &out);
        }
    }
}

/// A call that leaves the kept list alone refuses nothing, whatever it keeps itself.
#[test]
fn a_page_with_a_kept_result_and_calls_that_leave_it_alone_is_built() {
    if !has_node() {
        return;
    }
    let config = with_sorts();
    for note in ["note", "noteLater"] {
        let page = format!(
            "{{% set x = collections.post | tagged(\"x\") | byRank %}}{{% {note} \"n\" %}}{{{{ x | titles }}}}"
        );
        let (pages, out) = among(&config, &page, TITLE_CHAIN);
        for got in pages {
            assert_eq!(got, Some(format!("n{BY_RANK}")), "{note}: {out}");
        }
    }
}

/// A page that reads the content of a later one is tried again in 11ty, after its first calls ran
/// (corpus probe `1204q-c-memosort2`): where it has a kept list too, it is refused.
#[test]
fn a_page_with_a_kept_result_that_reads_the_content_of_a_later_page_is_never_wrong() {
    if !has_node() {
        return;
    }
    let config = format!("{MEMO}{BY_ARGUMENT}");
    let page = "{{ collections.post | tagged(\"x\") | byRank | titles }};{{ collections.other[0].templateContent }}";
    let other = "---\ntags: other\n---\n{{ collections.post | tagged(\"x\") | titles }}";
    for _ in 0..3 {
        let (read, out) = built(
            &config,
            &[("b.njk", page), ("n.njk", "n"), ("o.njk", other)],
        );
        expect(read("b"), &format!("{BY_RANK};{BY_RANK}"), &out);
        expect(read("o"), BY_RANK, &out);
        // Only the pages this is about.
        assert_eq!(read("n").as_deref(), Some("n"), "{out}");
    }
}

/// With no kept list, a page that reads the content of a later one is checked as before (corpus
/// probe `1204q-d-first-noidle`): its first calls run before the other page's.
#[test]
fn what_a_page_does_before_it_reads_the_content_of_a_later_page_comes_first() {
    if !has_node() {
        return;
    }
    let (read, out) = built(
        "let first; c.addFilter(\"first1\", (s) => (first ??= s));",
        &[
            (
                "b.njk",
                "{{ \"b\" | first1 }};{{ collections.other[0].templateContent }}",
            ),
            ("o.njk", "---\ntags: other\n---\n{{ \"o\" | first1 }}"),
        ],
    );
    expect(read("b"), "b;b", &out);
    expect(read("o"), "b", &out);
}

/// 11ty stops such a page at the content that isn't there and renders it again after every other
/// page, so the calls before the read come twice (brrrty#1282). Real 11ty 3.1.8: corpus probes
/// `1204q-c-remember`, `1204q-c-count` and `1204q-c-seen`.
#[test]
fn a_page_that_reads_the_content_of_a_later_page_runs_its_calls_as_11ty_does() {
    if !has_node() {
        return;
    }
    for (config, seen, z, b, o) in [
        (
            "let last = \"none\"; c.addFilter(\"f\", (s) => { const l = last; last = s; return l; });",
            "",
            false,
            "o;b",
            "b",
        ),
        (
            "let n = 0; c.addFilter(\"f\", (s) => s + ++n);",
            "",
            true,
            "b4;o2",
            "o2",
        ),
        (
            "const seen = []; c.addFilter(\"f\", (s) => { seen.push(s); return \"\"; });
  c.addFilter(\"seen\", () => seen.join());",
            "{{ \"\" | seen }}",
            false,
            "b,o",
            "b,o",
        ),
    ] {
        let first = "{{ \"b\" | f }};{{ collections.other[0].templateContent }}";
        // The `seen` probe's first page shows only the other one's content.
        let first = if seen.is_empty() {
            first.to_string()
        } else {
            first.replace("};{{", "}{{")
        };
        let other = format!("---\ntags: other\n---\n{{{{ \"o\" | f }}}}{seen}");
        let mut pages = vec![("b.njk", first.as_str()), ("o.njk", other.as_str())];
        if z {
            pages.push(("z.njk", "{{ \"z\" | f }}"));
        }
        for _ in 0..5 {
            let (read, out) = built(config, &pages);
            // All as 11ty: not even the page that reads the content is refused.
            assert_eq!(read("b").as_deref(), Some(b), "{out}");
            assert_eq!(read("o").as_deref(), Some(o), "{out}");
        }
    }
}

/// Where Brrrty can't make 11ty's calls, it refuses: a call after the content that isn't there
/// (11ty stops before it), and a template with more pages (11ty stops and repeats them all).
#[test]
fn a_page_that_reads_later_content_is_never_wrong_where_11tys_calls_are_not_brrrtys() {
    if !has_node() {
        return;
    }
    let config =
        "let last = \"none\"; c.addFilter(\"f\", (s) => { const l = last; last = s; return l; });";
    let other = "---\ntags: other\n---\n{{ \"o\" | f }}";
    let after = "{{ \"b\" | f }};{{ collections.other[0].templateContent }};{{ \"c\" | f }}";
    let paged = "---\npagination:\n  data: list\n  size: 1\n  alias: item\nlist: [b, c]\npermalink: \"{{ item }}.html\"\n---\n{{ item | f }}{% if item == \"b\" %};{{ collections.other[0].templateContent }}{% endif %}";
    for _ in 0..3 {
        let (read, out) = built(config, &[("b.njk", after), ("o.njk", other)]);
        expect(read("b"), "o;b;b", &out);
        expect(read("o"), "b", &out);
        let (read, out) = built(config, &[("a.njk", paged), ("o.njk", other)]);
        expect(read("o"), "b", &out);
    }
}

const READERS: &str = "let n = 0;
  c.addFilter(\"count\", (s) => s + ++n);
  c.addFilter(\"countread\", (p) => { const m = ++n; return p.templateContent + m; });
  c.addFilter(\"tryread\", (p) => { try { return p.templateContent + ++n; } catch (e) { return \"caught\" + ++n; } });";

/// The worker may lack content that is there, when a function reads it. Then Brrrty tries the page
/// twice and 11ty once. Real 11ty 3.1.8: corpus probe `1444-fn-earlier`.
#[test]
fn a_function_that_reads_the_content_of_an_earlier_page_is_never_wrong() {
    if !has_node() {
        return;
    }
    let pages = [
        ("a.njk", "---\ntags: other\n---\n{{ \"a\" | count }}"),
        ("b.njk", "{{ collections.other[0] | countread }}"),
        ("z.njk", "{{ \"z\" | count }}"),
    ];
    for _ in 0..3 {
        let (read, out) = built(READERS, &pages);
        expect(read("a"), "a1", &out);
        expect(read("b"), "a12", &out);
        expect(read("z"), "z3", &out);
    }
}

/// A function may catch 11ty's error for content that isn't there. Then 11ty doesn't try the page
/// again, and Brrrty does. Real 11ty 3.1.8: corpus probe `1444-fn-try`.
#[test]
fn a_function_that_catches_the_missing_content_of_a_later_page_is_never_wrong() {
    if !has_node() {
        return;
    }
    let pages = [
        ("b.njk", "{{ collections.other[0] | tryread }}"),
        ("o.njk", "---\ntags: other\n---\n{{ \"o\" | count }}"),
        ("z.njk", "{{ \"z\" | count }}"),
    ];
    for _ in 0..3 {
        let (read, out) = built(READERS, &pages);
        expect(read("b"), "caught1", &out);
        expect(read("o"), "o2", &out);
        expect(read("z"), "z3", &out);
    }
}

/// Lists no filter keeps go through a chain beside another page's content, as in a feed.
#[test]
fn a_new_list_beside_the_content_of_another_page_is_built() {
    if !has_node() {
        return;
    }
    let config = "let n = 0;
  c.addFilter(\"copy\", (l) => { n++; return l.slice(); });
  c.addFilter(\"byTitle\", (l) => l.sort((a, b) => (a.data.title < b.data.title ? -1 : 1)));";
    let page = "{% for p in collections.post | copy | byTitle | byRank %}{{ p.data.title }},{% endfor %}{{ collections.other[0].templateContent }}";
    let (read, out) = built(
        config,
        &[
            ("b.njk", page),
            ("c.njk", page),
            ("o.njk", "---\ntags: other\n---\no"),
        ],
    );
    for p in ["b", "c"] {
        assert_eq!(read(p), Some(format!("{BY_RANK},o")), "{out}");
    }
}

/// The same where the page after it sorts the kept list with a shortcode, and has no list itself:
/// 11ty tries the first page again after that (corpus probe `1204r-content-zshort`).
#[test]
fn a_kept_result_beside_the_content_of_a_page_is_never_in_the_order_before_a_shortcode_sorts_it() {
    if !has_node() {
        return;
    }
    let config = format!(
        "{}{BY_ARGUMENT}\n  c.addShortcode(\"sortsafe\", () => {{ if (memo.x) by(memo.x); return \"\"; }});",
        with_sorts().replace("c.addFilter(\"sortMemo\"", "c.addFilter(\"sortMemo1\"")
    );
    let page =
        "{{ collections.post | tagged(\"x\") | withText(collections.other[0].templateContent) }}";
    let (read, out) = built(
        &config,
        &[
            ("b.njk", page),
            ("o.njk", "---\ntags: other\n---\no"),
            ("z.njk", "{% sortsafe %}z"),
        ],
    );
    expect(read("b"), &format!("{BY_RANK}/o"), &out);
}

/// 11ty 3.1.8 (brrrty/corpus `probes/sort-1223-css` and `probes/sort-1223-plain`): a template of a
/// format a plugin registers doesn't stop a filter's in-place sort from being followed
/// (brrrty#1223). The config is read by Node as it is, and ported by `brrrty init`.
#[test]
fn a_filters_sort_is_followed_beside_a_template_of_a_custom_format() {
    if !has_node() {
        return;
    }
    const PLUGIN: &str = r#"module.exports = (c) => {
  c.addTemplateFormats("css");
  c.addExtension("css", { outputFileExtension: "css", compile: async (t) => async () => t });
};
"#;
    const CONFIG: &str = r#"module.exports = function (c) {
  c.addPlugin(require("css-plugin"), {});
  c.addFilter("sortByDate", (v) => v.sort((a, b) => new Date(b.date) - new Date(a.date)));
  return { templateFormats: ["md", "njk"], markdownTemplateEngine: "njk", dir: { input: "src" } };
};
"#;
    const LISTS: &str = "{% for p in collections.posts %}{{ p.url }} {% endfor %}\n";
    const OLD: &str = "/posts/p1/ /posts/p2/ /posts/p3/";
    const NEW: &str = "/posts/p3/ /posts/p2/ /posts/p1/";
    for init in [false, true] {
        for css in [false, true] {
            let what = format!("init: {init}, css: {css}");
            let t = tempfile::tempdir().unwrap();
            let write = |path: &str, text: &str| {
                let path = t.path().join(path);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, text).unwrap();
            };
            let run = |args: &[&str]| {
                let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
                    .args(args)
                    .current_dir(t.path())
                    .output()
                    .unwrap();
                let out = format!(
                    "{}{}",
                    String::from_utf8_lossy(&o.stdout),
                    String::from_utf8_lossy(&o.stderr)
                );
                assert!(o.status.success(), "{what}: {out}");
            };
            write("package.json", "{\"type\":\"commonjs\"}");
            write("node_modules/css-plugin/index.js", PLUGIN);
            write(".eleventy.js", CONFIG);
            write(
                "src/index.njk",
                "{% set l = collections.posts | sortByDate %}{% for p in l %}{{ p.url }} {% endfor %}\n",
            );
            write("src/tagged.njk", LISTS);
            for n in 1..=3 {
                write(
                    &format!("src/posts/p{n}.md"),
                    &format!("---\ntags: posts\ndate: 2020-01-0{n}\n---\n{LISTS}"),
                );
            }
            if css {
                write("src/css/x.css", "a{}\n");
            }
            if init {
                run(&["init", "-y"]);
            } else {
                write("brrrty.config.rhai", "config.set_js_config(\"node\");\n");
            }
            run(&["build"]);
            let page = |path: &str| fs::read_to_string(t.path().join("_site").join(path)).ok();
            for path in ["index.html", "tagged/index.html"] {
                let text = page(path);
                assert_eq!(text, Some(format!("{NEW} \n")), "{what}: {path}");
            }
            for n in 1..=3 {
                let path = format!("posts/p{n}/index.html");
                assert_eq!(
                    page(&path),
                    Some(format!("<p>{OLD}</p>\n")),
                    "{what}: {path}"
                );
            }
            let sheet = css.then(|| "a{}\n".to_string());
            assert_eq!(page("css/x.css"), sheet, "{what}");
        }
    }
}

/// 11ty's `item.data.collections` is `collections` itself, so what a function does after reading it
/// there (which Brrrty refuses) may reorder any collection for the pages after it.
#[test]
fn a_page_after_a_refused_read_of_collections_through_an_item_is_refused() {
    if !has_node() {
        return;
    }
    const REV: &str = "l[0].data.collections.post.reverse().length";
    let engine = engine(
        "",
        &[
            (
                "rev",
                &format!("(d) => {{ const l = d.collections.post; return String({REV}); }}"),
            ),
            SHOWS,
        ],
    );
    let filter = format!("c.addFilter(\"rev\", (l) => {REV});");
    let template = format!(
        "module.exports = (d) => {{ const l = d.collections.post; return String({REV}); }};"
    );
    for (config, first, a, reader, reads) in [
        (engine.as_str(), "a.tt", "rev", "b.tt", "shows"),
        (
            filter.as_str(),
            "a.njk",
            "{{ collections.post | rev }}",
            "b.njk",
            READS,
        ),
        ("", "a.11ty.js", template.as_str(), "b.njk", READS),
    ] {
        let len = ("c.njk", "{{ collections.post.length }}");
        let (page, out) = built(config, &[(first, a), (reader, reads), len]);
        assert_eq!(page("a"), None, "{first}: {out}");
        assert_eq!(page("b"), None, "{first}: {out}");
        assert_eq!(page("c").as_deref(), Some("3"), "{first}: {out}");
        assert!(
            out.contains(&format!("src/{first} may have changed")),
            "{first}: {out}"
        );
    }
}

/// A collection the refused call itself added to or took from has another length in 11ty too: a page
/// that shows no more than that is refused, where one that shows the length of another is written.
#[test]
fn a_length_a_call_changed_before_its_refused_read_of_collections_is_refused() {
    if !has_node() {
        return;
    }
    for change in ["l.push(l[0])", "l.pop()", "l.splice(1, 1)"] {
        let config = format!(
            "c.addFilter(\"f\", (l) => {{ {change}; return l[0].data.collections.post.length; }});"
        );
        let (page, out) = built(
            &config,
            &[
                ("a.njk", "{{ collections.post | f }}"),
                ("b.njk", READS),
                ("c.njk", "{{ collections.post.length }}"),
                ("d.njk", "{{ collections.all.length }}"),
            ],
        );
        assert_eq!(page("a"), None, "{change}: {out}");
        assert_eq!(page("b"), None, "{change}: {out}");
        assert_eq!(page("c"), None, "{change}: {out}");
        assert!(page("d").is_some(), "{change}: {out}");
        assert!(out.contains("src/a.njk changed it"), "{change}: {out}");
        assert!(!out.contains("may have changed"), "{change}: {out}");
    }
}

/// A collection function that filters and sorts what it asks for gives a new list, which the
/// config can't hold, so a page that reverses it is followed as in 11ty (brrrty#1679: a WebC
/// page's `webc:for="p of $data.collections.posts.reverse()"`). Checked with 11ty 3.1.8.
#[test]
fn a_reorder_of_a_collection_that_is_filtered_and_sorted_is_followed() {
    if !has_node() {
        return;
    }
    let config = r#"c.addCollection("posts", (api) => {
    const posts = api
      .getFilteredByTag("post")
      .filter((p) => !p.data.draft)
      .sort((a, b) => a.data.rank - b.data.rank);
    return posts;
  });
  c.addTemplateFormats("rev");
  c.addExtension("rev", {
    outputFileExtension: "html",
    compile: (text) => (data) => {
      const posts = text.startsWith("reverse") ? data.collections.posts.reverse() : data.collections.posts;
      return posts.map((p) => p.data.title).join();
    },
  });"#;
    let (page, out) = built(config, &[("a.rev", "reverse"), ("z.rev", "read")]);
    assert_eq!(page("a").as_deref(), Some("two,one,three"), "{out}");
    assert_eq!(page("z").as_deref(), Some("two,one,three"), "{out}");
}

/// A function in such a chain that can reach the list by its name may keep it for later, so the
/// reorder is refused as before.
#[test]
fn a_chain_whose_function_names_the_list_may_keep_it() {
    if !has_node() {
        return;
    }
    let config = r#"let keep;
  c.addCollection("posts", (api) => {
    var posts = api.getFilteredByTag("post").filter(() => (keep = () => posts));
    return posts;
  });
  c.addTemplateFormats("rev");
  c.addExtension("rev", {
    outputFileExtension: "html",
    compile: () => (data) => data.collections.posts.reverse().length + "",
  });"#;
    let (page, out) = built(config, &[("a.rev", "x")]);
    assert_eq!(page("a"), None, "{out}");
    assert!(out.contains("changes the data it is given"), "{out}");
}

const KEEPS: &str = r#"c.addCollection("posts", (api) => api.getFilteredByTag("post"));
  let last;
  c.addTemplateFormats("rev");
  c.addExtension("rev", {
    outputFileExtension: "html",
    compile: (text) => (data) => {
      const held = last;
      last = data;
      const posts = text.startsWith("peek") ? held.collections.posts : data.collections.posts;
      if (text.startsWith("reverse")) posts.reverse();
      return posts.map((p) => p.data.title).join();
    },
  });"#;

/// eleventy-plugin-webc keeps each render's data in the helpers it sets, until the next render.
/// 11ty makes that object new for every page, so keeping it changes nothing while nothing is
/// read through it (brrrty#1679).
#[test]
fn a_render_that_only_keeps_its_data_may_reorder_a_list() {
    if !has_node() {
        return;
    }
    let (page, out) = built(KEEPS, &[("a.rev", "reverse"), ("z.rev", "read")]);
    assert_eq!(page("a").as_deref(), Some("two,three,one"), "{out}");
    assert_eq!(page("z").as_deref(), Some("two,three,one"), "{out}");
}

/// A list read through the data an earlier render kept is still caught.
#[test]
fn a_list_read_through_kept_data_is_not_followed() {
    if !has_node() {
        return;
    }
    let (page, out) = built(KEEPS, &[("a.rev", "reverse"), ("z.rev", "peek")]);
    assert_eq!(page("a"), None, "{out}");
    assert!(out.contains("changes the data it is given"), "{out}");
}

/// A stand-in for `@11ty/webc` 0.11's cache of script contexts: each template file keeps the
/// data its last expression ran with, until it renders again.
const WEBC_CACHE: &str = r#"class FasterVmContext {
  constructor() { this.cache = {}; }
  getContextInstance(key) { return (this.cache[key] ??= { data: {} }); }
  executeScriptWithData(script, data, key) {
    const instance = this.getContextInstance(key);
    instance.data = data;
    return script(instance);
  }
}
module.exports = { FasterVmContext };
"#;

/// An extension that evaluates over a copy of its data, as WebC does, through that cache.
const WEBC_LIKE: &str = r#"c.addCollection("posts", (api) => api.getFilteredByTag("post"));
  const { FasterVmContext } = require("./node_modules/@11ty/webc/src/fasterVmContext.cjs");
  const contexts = new FasterVmContext();
  let last;
  c.addTemplateFormats("rev");
  c.addExtension("rev", {
    outputFileExtension: "html",
    compile: (text, inputPath) => (data) => contexts.executeScriptWithData((instance) => {
      const { collections, links } = instance.data;
      const held = last;
      if (text.startsWith("keep")) last = collections;
      if (text.startsWith("peek")) return held.posts.map((p) => p.data.title).join();
      if (text.startsWith("reverse")) collections.posts.reverse();
      return collections.posts.map((p) => p.data.title).join() + " " + links.join();
    }, { collections: data.collections, links: data.links }, inputPath),
  });"#;

const CACHE_PATH: &str = "../node_modules/@11ty/webc/src/fasterVmContext.cjs";

/// WebC's cache holds a render's `collections` and data file lists, which it replaces before it
/// reads them again, so a page may still reverse a collection (brrrty#1679).
#[test]
fn a_reorder_is_followed_where_only_webcs_cache_holds_the_lists() {
    if !has_node() {
        return;
    }
    let (page, out) = built(
        WEBC_LIKE,
        &[
            (CACHE_PATH, WEBC_CACHE),
            ("_data/links.json", "[\"x\",\"y\"]"),
            ("a.rev", "reverse"),
            ("z.rev", "read"),
        ],
    );
    assert_eq!(page("a").as_deref(), Some("two,three,one x,y"), "{out}");
    assert_eq!(page("z").as_deref(), Some("two,three,one x,y"), "{out}");
}

/// A list passed to a component as a prop is in the attributes of that data too.
#[test]
fn a_reorder_is_followed_where_webcs_cache_holds_a_list_as_a_prop() {
    if !has_node() {
        return;
    }
    let config = WEBC_LIKE.replace(
        "links: data.links }",
        "links: data.links, webc: { attributes: { posts: data.collections.posts } } }",
    );
    let (page, out) = built(
        &config,
        &[
            (CACHE_PATH, WEBC_CACHE),
            ("_data/links.json", "[]"),
            ("a.rev", "reverse"),
            ("z.rev", "read"),
        ],
    );
    assert_eq!(page("a").as_deref(), Some("two,three,one "), "{out}");
    assert_eq!(page("z").as_deref(), Some("two,three,one "), "{out}");
}

/// So is an object of a data file that has a list in it.
#[test]
fn a_reorder_is_followed_where_webcs_cache_holds_an_object_with_a_list() {
    if !has_node() {
        return;
    }
    let config = WEBC_LIKE.replace(
        "links: data.links }",
        "links: data.resume.jobs, resume: data.resume }",
    );
    let (page, out) = built(
        &config,
        &[
            (CACHE_PATH, WEBC_CACHE),
            ("_data/resume.json", "{\"jobs\":[\"x\"]}"),
            ("a.rev", "reverse"),
            ("z.rev", "read"),
        ],
    );
    assert_eq!(page("a").as_deref(), Some("two,three,one x"), "{out}");
    assert_eq!(page("z").as_deref(), Some("two,three,one x"), "{out}");
}

/// What the site's own code keeps of that data is still found.
#[test]
fn a_list_the_site_keeps_from_webcs_data_is_not_followed() {
    if !has_node() {
        return;
    }
    let (page, out) = built(
        WEBC_LIKE,
        &[
            (CACHE_PATH, WEBC_CACHE),
            ("_data/links.json", "[]"),
            ("a.rev", "keep"),
            ("b.rev", "reverse"),
            ("z.rev", "peek"),
        ],
    );
    assert_eq!(page("b"), None, "{out}");
    assert!(out.contains("changes the data it is given"), "{out}");
}

/// What was read through the data a render kept is Brrrty's to let go of, an object with a list
/// in it included (brrrty#1679).
#[test]
fn an_object_read_through_kept_data_does_not_stop_a_reorder() {
    if !has_node() {
        return;
    }
    let config = KEEPS.replace(
        "last = data;",
        "last = data; if (data.resume.jobs.length !== 1) return 'no';",
    );
    let (page, out) = built(
        &config,
        &[
            ("_data/resume.json", "{\"jobs\":[\"x\"]}"),
            ("a.rev", "reverse"),
            ("z.rev", "read"),
        ],
    );
    assert_eq!(page("a").as_deref(), Some("two,three,one"), "{out}");
    assert_eq!(page("z").as_deref(), Some("two,three,one"), "{out}");
}

/// A stand-in for how `@11ty/webc` 0.11 runs `webc:setup`: once, in a context whose globals are
/// that render's data, which what the script declares keeps for good.
const WEBC_SETUP: &str = r#"const vm = require("vm");
class ModuleScript {
  static async evaluateScriptAndReturnAllGlobals(code, filePath, data) {
    return vm.runInContext(code, vm.createContext(data));
  }
}
module.exports = { ModuleScript };
"#;

const SETUP_LIKE: &str = r#"c.addCollection("posts", (api) => api.getFilteredByTag("post"));
  const { ModuleScript } = require("./node_modules/@11ty/webc/src/moduleScript.cjs");
  let setup;
  c.addTemplateFormats("rev");
  c.addExtension("rev", {
    outputFileExtension: "html",
    compile: (text) => async (data) => {
      setup ??= await ModuleScript.evaluateScriptAndReturnAllGlobals(
        "({ first: links[0], titles: () => collections.posts.map((p) => p.data.title).join() })",
        "x", { collections: data.collections, links: data.links });
      if (text.startsWith("call")) return setup.titles();
      if (text.startsWith("reverse")) data.collections.posts.reverse();
      return data.collections.posts.map((p) => p.data.title).join() + " " + setup.first;
    },
  });"#;

const SETUP_PATH: &str = "../node_modules/@11ty/webc/src/moduleScript.cjs";

fn built_with_setup(last: &str) -> (impl Fn(&str) -> Option<String> + use<>, String) {
    built(
        SETUP_LIKE,
        &[
            (SETUP_PATH, WEBC_SETUP),
            ("_data/links.json", "[\"x\"]"),
            ("a.rev", "reverse"),
            ("z.rev", last),
        ],
    )
}

/// The context of a `webc:setup` script that nothing reads again doesn't stop a reorder
/// (brrrty#1679).
#[test]
fn a_reorder_is_followed_where_a_setup_context_holds_the_lists() {
    if !has_node() {
        return;
    }
    let (page, out) = built_with_setup("read");
    assert_eq!(page("a").as_deref(), Some("two,three,one x"), "{out}");
    assert_eq!(page("z").as_deref(), Some("two,three,one x"), "{out}");
}

/// A function of that script which reads the context later is still caught.
#[test]
fn a_list_a_setup_function_reads_later_is_not_followed() {
    if !has_node() {
        return;
    }
    let (page, out) = built_with_setup("call");
    assert_eq!(page("a"), None, "{out}");
    assert!(out.contains("changes the data it is given"), "{out}");
}

/// The number a config printed as `visits: N`, the largest where the build ran more than once.
fn visits(out: &str) -> usize {
    out.lines()
        .filter_map(|l| l.split_once("visits: ")?.1.trim().parse().ok())
        .max()
        .unwrap_or_else(|| panic!("no count: {out}"))
}

/// `n` pages of `.rev` files after one that reverses the collection.
fn many_rev(config: &str, lib: (&str, &str), n: usize) -> (Option<String>, String) {
    let names: Vec<String> = (0..n).map(|i| format!("n{i:03}.rev")).collect();
    let mut files = vec![lib, ("_data/links.json", "[\"x\"]"), ("a.rev", "reverse")];
    files.extend(names.iter().map(|f| (f.as_str(), "read")));
    let (page, out) = built(config, &files);
    (page("a"), out)
}

/// What is done after a render goes by what that render touched, not by how many templates came
/// before: looking at every context each time made 1,000 pages take eight times as long
/// (brrrty#1679).
#[test]
fn webcs_contexts_are_not_all_looked_at_after_every_render() {
    if !has_node() {
        return;
    }
    // Each read of a context's data counts, the engine's own included.
    let cache = WEBC_CACHE.replace(
        "{ data: {} }",
        "{ get data() { globalThis.visits = (globalThis.visits ?? 0) + 1; return this.own; }, set data(v) { this.own = v; } }",
    );
    let config = format!(
        "{WEBC_LIKE}\n  c.on(\"eleventy.after\", () => console.log(`visits: ${{globalThis.visits}}`));"
    );
    let (a, out) = many_rev(&config, (CACHE_PATH, &cache), 60);
    assert_eq!(a.as_deref(), Some("two,three,one x"), "{out}");
    let n = visits(&out);
    assert!((60..400).contains(&n), "{n} reads for 61 pages: {out}");
}

/// The same for the data of `webc:setup` scripts that has no list of the render's in it.
#[test]
fn webcs_setup_data_is_not_all_looked_at_after_every_render() {
    if !has_node() {
        return;
    }
    let config = r#"c.addCollection("posts", (api) => api.getFilteredByTag("post"));
  const { ModuleScript } = require("./node_modules/@11ty/webc/src/moduleScript.cjs");
  let visits = 0;
  c.addTemplateFormats("rev");
  c.addExtension("rev", {
    outputFileExtension: "html",
    compile: (text) => async (data) => {
      const own = new Proxy({ n: 1 }, { ownKeys(t) { visits++; return Reflect.ownKeys(t); } });
      await ModuleScript.evaluateScriptAndReturnAllGlobals("1", "x", own);
      if (text.startsWith("reverse")) data.collections.posts.reverse();
      return data.collections.posts.map((p) => p.data.title).join();
    },
  });
  c.on("eleventy.after", () => console.log(`visits: ${visits}`));"#;
    let setup = "class ModuleScript {
  static async evaluateScriptAndReturnAllGlobals(code, filePath, data) { return {}; }
}
module.exports = { ModuleScript };
";
    let (a, out) = many_rev(config, (SETUP_PATH, setup), 60);
    assert_eq!(a.as_deref(), Some("two,three,one"), "{out}");
    let n = visits(&out);
    assert!(n < 400, "{n} looks for 61 pages: {out}");
}
