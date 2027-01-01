//! Computed data that is large and the same on every page (a graph of the site, a file tree): it
//! crosses to Node and back once, not once per page, and a function that reads it on another
//! page's data finds there what 11ty has.

use std::fs;
use std::process::{Command, Output};

const PAGES: usize = 24;

fn has_node() -> bool {
    let ok = Command::new("node").arg("--version").output().is_ok();
    if !ok {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node");
        eprintln!("skipped: no node on PATH");
    }
    ok
}

/// Notes whose computed `graph` lists every note, with `config`'s filters and `layout` around them.
fn site(filters: &str, layout: &str) -> tempfile::TempDir {
    site_with(filters, layout, "")
}

/// The same, with `js` as the notes' own JavaScript data.
fn site_with(filters: &str, layout: &str, js: &str) -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    let write = |rel: &str, body: &str| {
        let p = t.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    };
    write(
        "brrrty.config.rhai",
        "config.set_js_data(\"node\");\nconfig.set_js_config(\"node\");\n",
    );
    write(
        "eleventy.config.js",
        &format!(
            "const util = require(\"node:util\");\nmodule.exports = function (c) {{\n{filters}\n}};\n"
        ),
    );
    write(
        "_data/eleventyComputed.js",
        r#"module.exports = {
  graph: async (data) => {
    const nodes = {};
    for (const n of data.collections.note || []) {
      await n.template.read();
      nodes[n.url] = { title: n.data.title, url: n.url, links: ["/a/", "/b/"], text: "word ".repeat(400), at: new Date(0), none: undefined };
    }
    return { home: "/", nodes, links: [{ a: 1 }] };
  },
};
"#,
    );
    write("_includes/note.njk", layout);
    write(
        "notes/notes.json",
        r#"{"tags": "note", "layout": "note.njk"}"#,
    );
    if !js.is_empty() {
        write("notes/notes.11tydata.js", js);
    }
    for i in 0..PAGES {
        write(
            &format!("notes/n{i:02}.md"),
            &format!("---\ntitle: Note {i}\npermalink: /n{i:02}/\n---\nText {i}\n"),
        );
    }
    t
}

fn build(t: &tempfile::TempDir, env: &[(&str, &str)]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .arg("build")
        .env_remove("BRRRTY_NODE")
        .env("BRRRTY_JS_EXPORTS", "freeze")
        .envs(env.iter().copied())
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

/// The number before `unit` in the trace's last line about the build's own calls.
fn megabytes(log: &str, before: &str) -> f64 {
    let line = log
        .lines()
        .find(|l| l.contains("the pages' calls ended"))
        .unwrap_or_else(|| panic!("no line about the calls: {log}"));
    let end = line.find(before).unwrap_or_else(|| panic!("{line}"));
    let start = line[..end].rfind(['(', ' ']).unwrap() + 1;
    line[start..end].parse().unwrap()
}

/// How many values were looked at for collection items.
fn looked_at(log: &str) -> usize {
    log.lines()
        .find_map(|l| {
            let l = l.strip_prefix("note: ")?;
            l.strip_suffix(" values were looked at for collection items")
        })
        .unwrap_or_else(|| panic!("no line about the items: {log}"))
        .parse()
        .unwrap()
}

#[test]
fn large_computed_data_crosses_once_not_once_per_page() {
    if !has_node() {
        return;
    }
    let t = site(
        r#"  c.addFilter("shout", (s) => s.toUpperCase() + globalThis.String(c.missing ?? ""));"#,
        "{{ content | shout | safe }}",
    );
    let o = build(&t, &[("BRRRTY_JS_TRACE", "1")]);
    let log = text(&o);
    assert!(o.status.success(), "{log}");
    // One graph is about 50 KB: a page's own is 1.2 MB for them all.
    let sent = megabytes(&log, " MB) sent,");
    let replies = megabytes(&log, " MB of replies");
    assert!(sent < 0.4, "{sent} MB of definitions\n{log}");
    assert!(replies < 0.4, "{replies} MB of replies\n{log}");
}

/// Every page has its own copy of such a value. That none holds a collection item is known from the
/// first: with many pages, looking through each page's own took seconds.
#[test]
fn the_pages_own_copies_of_a_large_value_are_not_each_searched_for_items() {
    if !has_node() {
        return;
    }
    let t = site("", "{{ graph.nodes['/n03/'].title }}");
    let o = build(&t, &[("BRRRTY_JS_TRACE", "1")]);
    let log = text(&o);
    assert!(o.status.success(), "{log}");
    let looked_at = looked_at(&log);
    // One graph has about 200 values. With every page's own it was 11,594.
    assert!(looked_at < 3_000, "{looked_at}\n{log}");
}

/// Nor are the copies that the data of the pages in a list has.
#[test]
fn other_pages_copies_of_a_large_value_are_not_searched_for_items() {
    if !has_node() {
        return;
    }
    let t = site("", "{{ notes[3].metadata.graph.nodes['/n03/'].title }}");
    fs::write(
        t.path().join("notes/notes.11tydata.js"),
        "module.exports = { eleventyComputed: { notes: (data) => (data.collections.note || []).map((item) => ({ url: item.url, metadata: item.data })) } };\n",
    )
    .unwrap();
    let o = build(&t, &[("BRRRTY_JS_TRACE", "1")]);
    let log = text(&o);
    assert!(o.status.success(), "{log}");
    let page = fs::read_to_string(t.path().join("_site/n07/index.html")).unwrap();
    assert_eq!(page, "Note 3");
    let looked_at = looked_at(&log);
    // The lists are looked through, about 6,000 values. With each page's graph it was 16,376.
    assert!(looked_at < 8_000, "{looked_at}\n{log}");
}

/// A computed list of every note, with its data, is where Node meets each page's data first.
#[test]
fn a_list_that_holds_the_pages_data_does_not_bring_their_large_values_along() {
    if !has_node() {
        return;
    }
    let t = site_with(
        r#"  c.addFilter("third", (list) => list[3].meta.graph.nodes["/n03/"].title + "/" + list.length);"#,
        "{% if page.url == '/n07/' %}{{ list | third }}{% endif %}",
        r#"module.exports = { eleventyComputed: {
  list: (data) => (data.collections.note || []).map((n) => ({ url: n.url, meta: n.data })),
} };
"#,
    );
    let o = build(&t, &[("BRRRTY_JS_TRACE", "1")]);
    let log = text(&o);
    assert!(o.status.success(), "{log}");
    assert_eq!(
        fs::read_to_string(t.path().join("_site/n07/index.html")).unwrap(),
        "Note 3/24"
    );
    let sent = megabytes(&log, " MB) sent,");
    assert!(sent < 0.4, "{sent} MB of definitions\n{log}");
}

/// Every way a function may look at another page's large value.
const LOOKS: &str = r#"  c.addFilter("looks", function (all) {
    const [a, b] = all;
    const g = a.data.graph;
    const out = {
      keys: Object.keys(a.data).includes("graph"),
      has: "graph" in a.data && Object.hasOwn(a.data, "graph"),
      nodes: Object.keys(g.nodes).length,
      title: g.nodes["/n03/"].title,
      date: g.nodes["/n03/"].at.getTime(),
      none: "none" in g.nodes["/n03/"] && g.nodes["/n03/"].none === undefined,
      same: a.data.graph === g && a.data.graph.nodes === g.nodes,
      other: a.data.graph === b.data.graph || g.links === b.data.graph.links || g.links[0] === b.data.graph.links[0],
      equal: JSON.stringify(g) === JSON.stringify(b.data.graph),
      spread: { ...b.data }.graph === b.data.graph,
      entries: Object.entries(b.data).find(([k]) => k === "graph")[1] === b.data.graph,
      described: Object.getOwnPropertyDescriptor(all[2].data, "graph").value?.home,
      set: new Set(all.map((n) => n.data.graph)).size,
      shown: util.inspect(all[4].data, { depth: 0 }).match(/graph: .*/)[0],
      formatted: util.format("%O", all[5].data).includes("Getter"),
    };
    return JSON.stringify(out);
  });"#;

#[test]
fn a_function_finds_another_pages_large_value_as_11ty_has_it() {
    if !has_node() {
        return;
    }
    for env in [&[][..], &[("BRRRTY_JS_EXPORTS", "walk")][..]] {
        let t = site(
            LOOKS,
            "{% if page.url == '/n07/' %}{{ collections.note | looks | safe }}{% endif %}",
        );
        let o = build(&t, env);
        assert!(o.status.success(), "{env:?}: {}", text(&o));
        assert_eq!(
            fs::read_to_string(t.path().join("_site/n07/index.html")).unwrap(),
            concat!(
                r#"{"keys":true,"has":true,"nodes":24,"title":"Note 3","date":0,"none":true,"same":true,"#,
                r#""other":false,"equal":true,"spread":true,"entries":true,"described":"/","set":24,"#,
                r#""shown":"graph: [Object]","formatted":false}"#
            ),
            "{env:?}"
        );
    }
}

#[test]
fn a_function_that_returns_another_pages_large_value_gives_it_to_the_template() {
    if !has_node() {
        return;
    }
    let t = site(
        r#"  c.addFilter("graphOf", (all, i) => all[i].data.graph);
  c.addFilter("nodeOf", (all, i) => all[i].data.graph.nodes["/n05/"]);"#,
        "{% set g = collections.note | graphOf(2) %}{{ g.nodes['/n04/'].title }}|{{ (collections.note | nodeOf(1)).title }}|{{ graph.nodes['/n06/'].title }}",
    );
    let o = build(&t, &[]);
    assert!(o.status.success(), "{}", text(&o));
    for i in 0..PAGES {
        assert_eq!(
            fs::read_to_string(t.path().join(format!("_site/n{i:02}/index.html"))).unwrap(),
            "Note 4|Note 5|Note 6"
        );
    }
}

#[test]
fn a_function_that_changes_another_pages_large_value_is_refused() {
    if !has_node() {
        return;
    }
    let t = site(
        r#"  c.addFilter("spoil", (all) => { all[3].data.graph.nodes["/n01/"].title = "x"; return "done"; });"#,
        "{{ collections.note | spoil }}",
    );
    let o = build(&t, &[]);
    let log = text(&o);
    assert!(!o.status.success(), "{log}");
    assert!(log.contains("changes the data it is given"), "{log}");
}

/// 11ty computes every page's data before it renders the first page, so the order check runs those
/// calls again while the pages render, not after them.
#[test]
fn the_order_check_runs_the_computed_datas_calls_while_the_pages_render() {
    if !has_node() {
        return;
    }
    let t = site(
        r#"  c.addFilter("shout", (s) => s.toUpperCase());"#,
        "{{ content | shout | safe }}",
    );
    let o = build(&t, &[("BRRRTY_JS_TRACE", "1")]);
    let log = text(&o);
    assert!(o.status.success(), "{log}");
    assert!(
        log.lines()
            .any(|l| l.starts_with("note: the order check runs ")
                && l.ends_with(" calls while the pages render")
                && !l.contains(" no calls ")),
        "{log}"
    );
}

/// What a filter sees of the computed functions' state is what all of them left, in every order.
#[test]
fn a_filter_may_read_what_every_computed_function_left() {
    if !has_node() {
        return;
    }
    let t = site_with(
        r#"  c.addFilter("seen", () => require("./state.js").size);"#,
        "{{ '' | seen }}",
        r#"const state = require("../state.js");
module.exports = { eleventyComputed: { noted: (data) => { state.add(data.title); return data.title; } } };
"#,
    );
    fs::write(t.path().join("state.js"), "module.exports = new Set();\n").unwrap();
    let o = build(&t, &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/n07/index.html")).unwrap(),
        "24"
    );
}

/// A large value that itself holds something like a page's data, with large values of its own.
/// Reading it brings those into view after the values of every page: what a template then names
/// in another page's value is still found.
#[test]
fn a_large_value_that_holds_page_data_is_read_as_11ty_has_it() {
    if !has_node() {
        return;
    }
    let t = site(
        r#"  c.addFilter("r", (all) => all.map((n) => n.data.list[2].big.o.n + n.data.list[1].big.t.slice(-1)).join());
  c.addFilter("k", (o) => o.k);"#,
        "{{ collections.note | r }}|{{ collections.note[0].data.after.o | k }}{{ collections.note[11].data.after.o | k }}{{ collections.note[23].data.after.o | k }}",
    );
    fs::write(
        t.path().join("_data/eleventyComputed.js"),
        r#"module.exports = {
  list: () => [0, 1, 2].map((i) => ({ page: { inputPath: "x" + i }, pad: "p".repeat(2000), big: { t: "y".repeat(5000) + i, o: { n: i } } })),
  after: (data) => ({ pad: "z".repeat(5000), o: { k: data.title } }),
};
"#,
    )
    .unwrap();
    let o = build(&t, &[("BRRRTY_JS_TRACE", "1")]);
    let log = text(&o);
    assert!(o.status.success(), "{log}");
    assert!(
        log.contains("note: 0 requests named a value the worker had lost"),
        "{log}"
    );
    let want = format!("{}|Note 0Note 11Note 23", vec!["21"; PAGES].join(","));
    for i in 0..PAGES {
        assert_eq!(
            fs::read_to_string(t.path().join(format!("_site/n{i:02}/index.html"))).unwrap(),
            want
        );
    }
}

/// A list of the notes with their data holds, for the page it is made on, that page's own large
/// values: they have crossed already.
#[test]
fn a_list_that_holds_the_pages_own_large_values_does_not_send_them_back() {
    if !has_node() {
        return;
    }
    let t = site_with(
        r#"  c.addFilter("own", (list, i) => { const g = list[i].meta.graph; return g.nodes["/n03/"].title + (g === list[(i + 1) % 24].meta.graph); });"#,
        "{{ list | own(title | replace('Note ', '') | int) }}/{{ list[3].meta.graph.nodes['/n05/'].title }}",
        r#"module.exports = { eleventyComputed: {
  list: (data) => data.graph && (data.collections.note || []).map((n) => ({ url: n.url, meta: n.data })),
} };
"#,
    );
    let o = build(&t, &[("BRRRTY_JS_TRACE", "1")]);
    let log = text(&o);
    assert!(o.status.success(), "{log}");
    for i in 0..PAGES {
        assert_eq!(
            fs::read_to_string(t.path().join(format!("_site/n{i:02}/index.html"))).unwrap(),
            "Note 3false/Note 5"
        );
    }
    let replies = megabytes(&log, " MB of replies");
    assert!(replies < 0.5, "{replies} MB of replies\n{log}");
}

/// Large values that are the last page's but for one small thing are each page's own.
#[test]
fn a_large_value_that_is_almost_the_last_pages_is_not_taken_for_it() {
    if !has_node() {
        return;
    }
    let t = site(
        "",
        "{{ almost.v | dump | safe }}|{{ almost.keys }}|{{ almost.list.length }}|{{ kept.n }}|{{ kept.deep.n }}|{{ twin.a === twin.b }}|{{ holds.kept.n }}",
    );
    fs::write(
        t.path().join("_data/eleventyComputed.js"),
        r#"const pad = "word ".repeat(2000);
const kept = { pad, n: -1, deep: { n: -1 } };
const at = (data) => Number(data.title.slice(5));
const VALUES = [0, -0, "0", null, undefined, false, "", [], {}, [0], [undefined], new Date(0), new Date(1), NaN, { a: 1, b: 2 }, { b: 2, a: 1 }, { a: 1 }, [[]], [{}], 0, 0, { c: undefined }, {}, 1];
module.exports = {
  almost: (data) => {
    const v = VALUES[at(data)];
    const o = { pad, v, list: at(data) % 2 ? [1, 2] : [1, 2, 3] };
    if (at(data) % 3 === 0) o.more = undefined;
    o.keys = (Object.is(v, -0) ? "-0 " : "") + Object.keys(o).join(" ");
    return o;
  },
  // A copy of one object that is changed on every page: what it gave before is not what it gives
  // now. (The object itself is refused: 11ty shows its last value, brrrty#1388.)
  kept: (data) => { kept.n = kept.deep.n = at(data); return structuredClone(kept); },
  twin: (data) => { const a = [1, 2]; return { pad, a, b: at(data) % 2 ? a : [1, 2] }; },
  holds: (data) => ({ kept: data.kept }),
};
"#,
    )
    .unwrap();
    // What the site gives where no value is large enough to be told apart from the last.
    let small = site(
        "",
        &fs::read_to_string(t.path().join("_includes/note.njk")).unwrap(),
    );
    let js = fs::read_to_string(t.path().join("_data/eleventyComputed.js")).unwrap();
    fs::write(
        small.path().join("_data/eleventyComputed.js"),
        js.replace("repeat(2000)", "repeat(2)"),
    )
    .unwrap();
    for s in [&t, &small] {
        let o = build(s, &[]);
        assert!(o.status.success(), "{}", text(&o));
    }
    let mut pages = std::collections::BTreeSet::new();
    for i in 0..PAGES {
        let page = |s: &tempfile::TempDir| {
            fs::read_to_string(s.path().join(format!("_site/n{i:02}/index.html"))).unwrap()
        };
        assert_eq!(page(&t), page(&small), "page {i}");
        pages.insert(page(&t));
    }
    assert_eq!(pages.len(), PAGES, "{pages:?}");
}

/// Printing something, as the worker itself does an error a function throws, reads the large values
/// it holds and no others.
#[test]
fn printing_a_value_reads_only_the_large_values_in_it() {
    if !has_node() {
        return;
    }
    let print = |config: &str| {
        let t = site(
            config,
            "{% if page.url == '/n07/' %}{{ collections.note | say | safe }}{% endif %}",
        );
        let o = build(&t, &[("BRRRTY_JS_TRACE", "1")]);
        let log = text(&o);
        assert!(o.status.success(), "{log}");
        let page = fs::read_to_string(t.path().join("_site/n07/index.html")).unwrap();
        (page, log)
    };
    let (page, log) = print(
        r#"  c.addFilter("say", (all) => { all[0].data.title; return util.format("%s %o", new TypeError("none").message, { a: [1] }).length > 5 && util.inspect(new RangeError("far")).split("\n")[0]; });"#,
    );
    assert_eq!(page, "RangeError: far");
    assert!(
        log.contains("note: 0 large values of other pages were read"),
        "{log}"
    );
    // Wherever the value is, it is shown and never as a getter.
    let (page, _) = print(
        r#"  c.addFilter("say", (all) => {
    const d = (i) => all[i].data;
    class Box { constructor(v) { this.v = v; } }
    const inside = {
      list: [[d(1)]],
      error: Object.assign(new Error("e"), { info: d(2) }),
      map: new Map([["k", d(3)]]),
      set: new Set([d(4)]),
      box: new Box(d(5)),
      promise: Promise.resolve(d(6)),
      entries: new Map([["k", d(8)]]).entries(),
      custom: { [util.inspect.custom]: (n, o, inspect) => inspect(d(9), { depth: 0 }) },
      getter: { get it() { return d(10); } },
    };
    const bad = [];
    for (const [k, v] of Object.entries(inside)) {
      const text = util.inspect(v, { depth: 6, getters: true, maxStringLength: 20, breakLength: Infinity });
      if (!/graph: (\{|\[Object)/.test(text) || /graph: \[Getter/.test(text)) bad.push(k + ": " + text.match(/graph: .{0,30}/)?.[0]);
    }
    return "bad: " + bad.join("; ");
  });"#,
    );
    assert_eq!(page, "bad: ");
}

/// The page's data that 11ty hands the Markdown library has the large values too, on every page:
/// one that nothing looks at there isn't read.
#[test]
fn rendering_markdown_reads_only_the_large_values_the_library_looks_at() {
    if !has_node() {
        return;
    }
    let render = |body: &str| {
        let t = site(
            &format!(
                "  let kept;\n  c.setLibrary(\"md\", {{ render(source, env) {{ {body} }} }});"
            ),
            "{{ content | safe }}",
        );
        let o = build(&t, &[("BRRRTY_JS_TRACE", "1")]);
        let log = text(&o);
        assert!(o.status.success(), "{log}");
        let page = fs::read_to_string(t.path().join("_site/n07/index.html")).unwrap();
        (page, log)
    };
    let (page, log) = render("return `<p>${env.title}</p>`;");
    assert_eq!(page, "<p>Note 7</p>");
    let none = "note: 0 large values of other pages were read";
    assert!(log.contains(none), "{log}");
    // However it is looked at, it is there as in 11ty.
    for look in [
        "env.graph.nodes['/n03/'].title",
        "Object.getOwnPropertyDescriptor(env, 'graph').value.nodes['/n03/'].title",
        "'graph' in env && Object.hasOwn(env, 'graph') && env.graph === env.graph && env.graph.nodes['/n03/'].title",
        "(({ graph }) => graph.nodes['/n03/'].title)(env)",
        "util.inspect(env, { depth: 4 }).match(/'\\/n03\\/': \\{\\s*title: '(.*?)'/)[1]",
        "/Getter/.test(util.inspect(env)) ? 'a getter' : 'Note 3'",
        // The last page's, once its render is over.
        "(([last]) => { kept = env; return last ? last.graph.nodes['/n03/'].title : 'Note 3'; })([kept])",
        "(([last]) => { kept = env; return last && /Getter/.test(util.inspect(last)) ? 'a getter' : 'Note 3'; })([kept])",
    ] {
        let (page, log) = render(&format!("return `<p>${{{look}}}</p>`;"));
        assert_eq!(page, "<p>Note 3</p>", "{look}\n{log}");
    }
}

/// A Nunjucks filter that may look at `this.ctx`, by its source, is sent the template's variables.
/// The large ones among them are read only where it does.
#[test]
fn a_filter_that_is_sent_the_variables_reads_only_the_large_values_it_looks_at() {
    if !has_node() {
        return;
    }
    let filter = |body: &str| {
        let t = site(
            &format!("  let kept;\n  c.addFilter(\"tag\", function (s) {{ {body} }});"),
            "{{ title | tag | safe }}",
        );
        let o = build(&t, &[("BRRRTY_JS_TRACE", "1")]);
        let log = text(&o);
        assert!(o.status.success(), "{log}");
        let page = fs::read_to_string(t.path().join("_site/n07/index.html")).unwrap();
        (page, log)
    };
    // The word in a string is enough to be sent them.
    let (page, log) = filter("return `<a onclick=\"find(this)\">${s}</a>`;");
    assert_eq!(page, "<a onclick=\"find(this)\">Note 7</a>");
    let none = "note: 0 large values of other pages were read";
    assert!(log.contains(none), "{log}");
    for look in [
        "this.ctx.graph.nodes['/n03/'].title",
        "this.getVariables().graph.nodes['/n03/'].title",
        "Object.getOwnPropertyDescriptor(this.ctx, 'graph').value.nodes['/n03/'].title",
        "'graph' in this.ctx && this.ctx.graph === this.ctx.graph && this.ctx.graph.nodes['/n03/'].title",
        "({ ...this.ctx }).graph.nodes['/n03/'].title",
        "Object.entries(this.ctx).find(([k]) => k === 'graph')[1].nodes['/n03/'].title",
        "/Getter/.test(util.inspect(this.ctx)) ? 'a getter' : 'Note 3'",
        // The last page's, once its render is over.
        "(([last]) => { kept = this.ctx; return last ? last.graph.nodes['/n03/'].title : 'Note 3'; })([kept])",
    ] {
        let (page, log) = filter(&format!("return {look};"));
        assert_eq!(page, "Note 3", "{look}\n{log}");
    }
}

/// Each page's own large value is read where a filter is given it. The worker notes the id of every
/// list and object in it: an entry in a weak collection for each cost most of the reading.
#[test]
fn reading_a_large_value_puts_nothing_in_a_weak_collection() {
    if !has_node() {
        return;
    }
    let t = site(
        r#"  let entries = 0;
  for (const [proto, name] of [[WeakSet.prototype, "add"], [WeakMap.prototype, "set"]]) {
    const native = proto[name];
    proto[name] = function (...args) {
      if (!util.types.isProxy(args[0]) && Object.hasOwn(args[0], "text") && Object.hasOwn(args[0], "links")) entries++;
      return Reflect.apply(native, this, args);
    };
  }
  c.addFilter("entries", (graph) => `${Reflect.ownKeys(graph.nodes).length} nodes, ${entries} entries`);"#,
        "{{ graph | entries }}",
    );
    let o = build(&t, &[]);
    assert!(o.status.success(), "{}", text(&o));
    for i in 0..PAGES {
        let page = fs::read_to_string(t.path().join(format!("_site/n{i:02}/index.html"))).unwrap();
        assert_eq!(page, format!("{PAGES} nodes, 0 entries"), "page {i}");
    }
}

/// The number in the trace's line that ends with `what`.
fn counted(log: &str, what: &str) -> usize {
    log.lines()
        .find_map(|l| l.strip_prefix("note: ")?.strip_suffix(what))
        .unwrap_or_else(|| panic!("no line that ends with {what:?}: {log}"))
        .trim()
        .parse()
        .unwrap()
}

/// Each page has its own copy of such a value. Brrrty makes the next page's while Node works on
/// that page, and not once the reply is there and Node has nothing to do.
#[test]
fn the_next_pages_copy_of_a_large_value_is_made_while_node_works() {
    if !has_node() {
        return;
    }
    let t = site("", "{{ graph.nodes['/n03/'].title }}");
    let o = build(&t, &[("BRRRTY_JS_TRACE", "1")]);
    let log = text(&o);
    assert!(o.status.success(), "{log}");
    let ahead = counted(
        &log,
        " copies of large replies were made while Node worked on the next page",
    );
    // All but the first page's, which is read, and the second's, which says that there are more.
    assert!(ahead >= PAGES - 3, "{ahead}\n{log}");
    for i in 0..PAGES {
        let page = t.path().join(format!("_site/n{i:02}/index.html"));
        assert_eq!(fs::read_to_string(page).unwrap(), "Note 3");
    }
}

/// A function that goes over the notes on every page reads each one's `data` several times. Whose
/// data it is (the page being built has its own) is found out for the first read only.
#[test]
fn whose_data_a_note_has_is_found_out_once_while_a_function_reads_it() {
    if !has_node() {
        return;
    }
    let t = site_with(
        // With an event that runs before the build, every read is trapped.
        r#"  c.on("eleventy.before", () => {});"#,
        "{{ sum }}",
        r#"module.exports = {
  eleventyComputed: {
    sum: async (data) => {
      let own = 0, same = 0, titles = 0;
      for (const n of data.collections.note || []) {
        const before = n.data;
        if (n.data.title && n.data.tags && n.data.permalink) titles++;
        if (n.data === data) own++;
        await n.template.read();
        if (n.data === before && n.data.page.url === n.url) same++;
      }
      return `${own} ${same} ${titles}`;
    },
  },
};
"#,
    );
    let o = build(&t, &[("BRRRTY_JS_TRACE", "1")]);
    let log = text(&o);
    assert!(o.status.success(), "{log}");
    for i in 0..PAGES {
        let page = t.path().join(format!("_site/n{i:02}/index.html"));
        assert_eq!(
            fs::read_to_string(page).unwrap(),
            format!("1 {PAGES} {PAGES}")
        );
    }
    let again = counted(
        &log,
        " of them were the `data` of the item whose `data` was read last",
    );
    // Of the seven reads of each note, all but those of the page's own and the first two.
    assert!(again >= PAGES * (PAGES - 1) * 4, "{again}\n{log}");
}
