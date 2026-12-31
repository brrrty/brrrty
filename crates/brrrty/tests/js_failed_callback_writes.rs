//! A collection callback that writes onto its items and then fails (brrrty#1235). 11ty's items are
//! live, so a page that reaches them another way shows what was written; Brrrty doesn't have it,
//! and must refuse the page rather than write it without. A page that reads none of those keys is
//! written.

use std::fs;
use std::process::Command;
use std::time::{Duration, Instant};

fn has_node() -> bool {
    let found = Command::new("node").arg("--version").output().is_ok();
    assert!(found || std::env::var_os("CI").is_none(), "CI needs Node");
    found
}

/// Builds two posts and `files`, with collection `a` doing `body` to each post `p` it is given.
/// Gives a page's text (or `None`), and what the build printed.
fn built(body: &str, files: &[(&str, &str)]) -> (impl Fn(&str) -> Option<String> + use<>, String) {
    let callback = format!(
        "const list = api.getFilteredByTag(\"post\");
    for (const p of list) {{ {body} }}
    return list;"
    );
    built_with(&callback, files)
}

/// The same, with `callback` as the whole body of collection `a`'s function.
fn built_with(
    callback: &str,
    files: &[(&str, &str)],
) -> (impl Fn(&str) -> Option<String> + use<>, String) {
    built_as(callback, files, &[])
}

/// The same, with `flags` for `brrrty build`.
fn built_as(
    callback: &str,
    files: &[(&str, &str)],
    flags: &[&str],
) -> (impl Fn(&str) -> Option<String> + use<>, String) {
    let config = format!(
        "module.exports = (c) => {{
  c.addCollection(\"a\", (api) => {{
    {callback}
  }});
  return {{ dir: {{ input: \"src\" }} }};
}};\n"
    );
    built_from(&config, files, flags)
}

/// The same, with `config` as the whole of `eleventy.config.js`. Gives up on a build that hasn't
/// ended in 90 s.
fn built_from(
    config: &str,
    files: &[(&str, &str)],
    flags: &[&str],
) -> (impl Fn(&str) -> Option<String> + use<>, String) {
    let t = tempfile::tempdir().unwrap();
    let write = |path: &str, text: &str| {
        let path = t.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    };
    write("package.json", "{\"type\":\"commonjs\"}");
    write("brrrty.config.rhai", "config.set_js_config(\"node\");\n");
    write("eleventy.config.js", config);
    for name in ["one", "two"] {
        write(
            &format!("src/p/{name}.md"),
            &format!("---\ntags: post\nmeta:\n  n: 0\nwords:\n  - a\n  - b\n---\n{name}\n"),
        );
    }
    for (path, text) in files {
        write(&format!("src/{path}"), text);
    }
    let said = t.path().join("said.log");
    let log = fs::File::create(&said).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .arg("build")
        .args(flags)
        .current_dir(t.path())
        .stdout(log.try_clone().unwrap())
        .stderr(log)
        .spawn()
        .unwrap();
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if start.elapsed() > Duration::from_secs(90) {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!(
                "the build never ended:\n{}",
                fs::read_to_string(&said).unwrap()
            );
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let out = fs::read_to_string(&said).unwrap();
    assert!(!status.success(), "nothing failed: {out}");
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

/// Every way a callback can fail after it wrote keys Brrrty can follow: each of the pages that
/// reads one, on the item or on its `data`, is refused with the callback named.
#[test]
fn what_a_callback_wrote_is_withheld_however_it_fails() {
    if !has_node() {
        return;
    }
    for then in [
        // The result can't be passed on.
        "return l.map((p) => new Proxy(p, {}));",
        "const r = [...l]; r.z = () => 1; return r;",
        "return [new (class A { x = 1 })()];",
        "return [Symbol(\"s\")];",
        "return [new WeakMap()];",
        // It reads what Brrrty can't supply, and catches that or not.
        "try { l[0].templateContent; } catch {} return l;",
        "return l.map((p) => p.templateContent);",
        "l.map((p) => p.data.late); return l;",
        // It throws, now or later.
        "throw new Error(\"no\");",
        "return Promise.reject(new Error(\"no\"));",
        "return Promise.resolve().then(() => { l[0].data.meta.n = 2; return l; });",
    ] {
        let callback = format!(
            "const l = api.getFilteredByTag(\"post\");
    for (const p of l) {{ p.k = 1; p.data.dk = 1; }}
    {then}"
        );
        let (page, out) = built_with(
            &callback,
            &[
                (
                    "own.njk",
                    "{% for p in collections.post %}[{{ p.k }}]{% endfor %}",
                ),
                (
                    "data.njk",
                    "{% for p in collections.post %}[{{ p.data.dk }}]{% endfor %}",
                ),
                (
                    "p/late.njk",
                    "---\ntags: post\neleventyComputed:\n  late:\n    n: \"{{ collections.post.length }}\"\n---\nlate\n",
                ),
                URLS,
            ],
        );
        assert_eq!(page("own"), None, "{then}: {out}");
        assert_eq!(page("data"), None, "{then}: {out}");
        assert!(page("y").is_some(), "{then}: {out}");
        assert!(
            out.contains("own.njk") && out.contains("data.njk"),
            "{then}: {out}"
        );
        assert!(out.contains("collection `a` failed"), "{then}: {out}");
    }
}

#[test]
fn a_permalink_that_reads_such_a_key_is_refused_for_that_callback() {
    if !has_node() {
        return;
    }
    let (page, out) = built(
        "p.k = 1; p.fn = () => 1;",
        &[(
            "pag.njk",
            "---\npagination:\n  data: collections.post\n  size: 1\n  alias: q\npermalink: /pag/{{ q.k }}/{{ q.fileSlug }}/\n---\nx\n",
        )],
    );
    assert_eq!(page("pag/one"), None, "{out}");
    assert!(!out.contains("data file"), "{out}");
    assert!(
        out.contains("this page reads `k`, which a collection callback wrote before it failed")
            && out.contains("collection `a` failed"),
        "{out}"
    );
}

/// A `.11ty.js` template makes the order of `getAll()` unknown, so the callback is refused where it
/// writes onto those pages: all the keys it writes are withheld, not only the first.
#[test]
fn what_a_callback_writes_onto_pages_in_an_unknown_order_is_withheld() {
    if !has_node() {
        return;
    }
    let each =
        |read: &str| format!("{{% for p in collections.post %}}[{{{{ {read} }}}}]{{% endfor %}}");
    let (k, dk) = (each("p.k"), each("p.data.dk"));
    let second = "{% for p in collections.post %}{% if p.fileSlug == \"two\" %}[{{ p.k }}]{% endif %}{% endfor %}";
    for callback in [
        "for (const p of api.getAll()) { p.k = 1; p.data.dk = 1; } return [];",
        "const l = api.getAll(); for (const p of l) { p.k = 1; p.data.dk = 1; } for (const p of l) p.fn = () => 1; return [];",
        "for (const p of api.getFilteredByTag(\"post\")) { p.k = 1; p.data.dk = 1; } return api.getAll();",
    ] {
        let (page, out) = built_with(
            callback,
            &[
                (
                    "js.11ty.js",
                    "module.exports = class { data() { return { permalink: \"/js/\" }; } render() { return \"js\"; } };",
                ),
                ("own.njk", &k),
                ("data.njk", &dk),
                ("second.njk", second),
                URLS,
            ],
        );
        for name in ["own", "data", "second"] {
            assert_eq!(page(name), None, "{name}: {callback}: {out}");
        }
        assert!(page("y").is_some(), "{callback}: {out}");
        assert!(out.contains("collection `a` failed"), "{callback}: {out}");
    }
}

/// Posts whose `origin` a computed function gives.
const WITH_ORIGIN: [(&str, &str); 3] = [
    (
        "_data/eleventyComputed.js",
        "module.exports = { origin: (data) => data.page.inputPath.includes(\"/p/\")
  ? ({ data: { settings: { iso: { slug: \"iso-100\", readable: \"100\" } }, list: [{ a: 1 }], title: \"T\" } })
  : null };\n",
    ),
    (
        "p/p.json",
        "{\"layout\":\"post.njk\"}",
    ),
    (
        "_includes/post.njk",
        "{% set s = origin.data.settings %}<{{ s.iso.slug }}|{{ origin.data.title }}>",
    ),
];

/// Builds `WITH_ORIGIN` with collection `a` doing `body` to the first post, and `files`.
fn built_origin(
    body: &str,
    files: &[(&str, &str)],
) -> (impl Fn(&str) -> Option<String> + use<>, String) {
    let all: Vec<_> = WITH_ORIGIN.iter().chain(files).copied().collect();
    built_with(
        &format!(
            "const list = api.getFilteredByTag(\"post\"); const p = list[0];
    {body}
    p.fn = () => 1;
    return list;"
        ),
        &all,
    )
}

/// brrrty#1386: only the key written is unknown, not all of the value it is inside.
#[test]
fn a_page_that_reads_beside_what_a_failed_callback_set_inside_a_value_is_written() {
    if !has_node() {
        return;
    }
    let (page, out) = built_origin(
        "p.data.origin.data.settings.iso.number = 3;",
        &[(
            "z.njk",
            "{% for p in collections.post %}[{{ p.data.origin.data.settings.iso.readable }}]{% endfor %}",
        )],
    );
    // Its own page, and one that reads it through the items.
    assert_eq!(page("p/one").as_deref(), Some("<iso-100|T>"), "{out}");
    assert_eq!(page("p/two").as_deref(), Some("<iso-100|T>"), "{out}");
    assert_eq!(page("z").as_deref(), Some("[100][100]"), "{out}");
}

/// Every way to see the key itself, or that it is there, is refused.
#[test]
fn a_page_that_reads_what_a_failed_callback_set_inside_a_value_is_refused() {
    if !has_node() {
        return;
    }
    const SET: &str = "p.data.origin.data.settings.iso.number = 3;";
    for (name, read) in [
        ("key.njk", "{{ o.data.settings.iso.number }}"),
        // A variable of that name the page doesn't have is no excuse.
        ("both.njk", "{{ number }}{{ o.data.settings.iso.number }}"),
        (
            "test.njk",
            "{% if o.data.settings.iso.number %}y{% endif %}",
        ),
        ("dump.njk", "{{ o | dump }}"),
        ("json.liquid", "{{ o | json }}"),
        (
            "each.njk",
            "{% for k, v in o.data.settings.iso %}{{ k }}{% endfor %}",
        ),
        ("size.njk", "{{ o.data.settings.iso | length }}"),
        ("liquid.liquid", "{{ o.data.settings.iso.number }}"),
        (
            "print.liquid",
            "{% for x in o.data.settings.iso %}{{ x[0] }}{% endfor %}",
        ),
    ] {
        {
            let liquid = name.ends_with(".liquid");
            let set = if liquid { "assign" } else { "set" };
            let text = format!("{{% {set} o = collections.post[0].data.origin %}}{read}");
            let (page, out) = built_origin(SET, &[(name, &text), URLS]);
            let stem = name.split('.').next().unwrap();
            assert_eq!(page(stem), None, "{name}: {out}");
            assert!(out.contains("collection `a` failed"), "{name}: {out}");
            assert!(page("y").is_some(), "{name}: {out}");
        }
    }
    // The page's own data, in its layout.
    let own = "[{{ origin.data.settings.iso.number }}]";
    let (page, out) = built_origin(SET, &[("_includes/post.njk", own), URLS]);
    assert_eq!(page("p/one"), None, "{out}");
    assert!(page("p/two").is_some(), "{out}");
    assert!(page("y").is_some(), "{out}");
}

/// 11ty counts the key, so a Liquid page that shows or tests the count is refused (it wrote 2 for 3).
#[test]
fn a_liquid_size_of_what_a_failed_callback_added_to_is_refused() {
    if !has_node() {
        return;
    }
    const SET: &str = "p.data.origin.data.settings.iso.number = 3;";
    const ASSIGN: &str = "{% assign i = collections.post[0].data.origin.data.settings.iso %}";
    let printed = format!("{ASSIGN}[{{{{ i.size }}}}]");
    let tested = format!("{ASSIGN}{{% if i.size > 2 %}}y{{% else %}}n{{% endif %}}");
    // Nothing was added to the other post's, nor to what is beside it.
    let other = "[{{ collections.post[1].data.origin.data.settings.iso.size }}]";
    let beside = "[{{ collections.post[0].data.origin.data.settings.size }}]";
    let (page, out) = built_origin(
        SET,
        &[
            ("printed.liquid", &printed),
            ("tested.liquid", &tested),
            ("other.liquid", other),
            ("beside.liquid", beside),
        ],
    );
    assert_eq!((page("printed"), page("tested")), (None, None), "{out}");
    assert!(
        out.contains("printed.liquid") && out.contains("tested.liquid"),
        "{out}"
    );
    assert!(out.contains("collection `a` failed"), "{out}");
    assert_eq!(page("other").as_deref(), Some("[2]"), "{out}");
    assert_eq!(page("beside").as_deref(), Some("[1]"), "{out}");
    // The page's own data, in its layout.
    let (page, out) = built_origin(
        SET,
        &[
            ("p/p.json", "{\"layout\":\"own.liquid\"}"),
            (
                "_includes/own.liquid",
                "[{{ origin.data.settings.iso.size }}]",
            ),
        ],
    );
    assert_eq!(page("p/one"), None, "{out}");
    assert_eq!(page("p/two").as_deref(), Some("[2]"), "{out}");
}

/// The same for a key added to an item's `data`.
#[test]
fn a_liquid_size_of_an_items_data_a_failed_callback_added_to_is_refused() {
    if !has_node() {
        return;
    }
    let (page, out) = built(
        "p.data.k = 1; p.fn = () => 1;",
        &[("z.liquid", "[{{ collections.post[0].data.size }}]"), URLS],
    );
    assert_eq!(page("z"), None, "{out}");
    assert!(page("y").is_some(), "{out}");
}

/// An object that was `{}` before the callback added its key isn't empty in 11ty, so a Liquid page
/// that asks is refused (it took the branch for an empty one).
#[test]
fn a_liquid_page_that_asks_if_what_a_failed_callback_added_to_is_empty_is_refused() {
    if !has_node() {
        return;
    }
    const BAGS: (&str, &str) = (
        "p/p.json",
        "{\"layout\":\"own.liquid\",\"bag\":{},\"full\":{\"a\":1}}",
    );
    const OWN: (&str, &str) = (
        "_includes/own.liquid",
        "{% if bag == empty %}E{% else %}N{% endif %}",
    );
    let asks = [
        ("is.liquid", "{% if o == empty %}E{% else %}N{% endif %}"),
        ("not.liquid", "{% if o != empty %}N{% else %}E{% endif %}"),
        ("blank.liquid", "{% if o == blank %}E{% else %}N{% endif %}"),
        ("unless.liquid", "{% unless o == empty %}N{% endunless %}"),
        (
            "case.liquid",
            "{% case o %}{% when empty %}E{% else %}N{% endcase %}",
        ),
    ]
    .map(|(name, ask)| {
        (
            name,
            format!("{{% assign o = collections.post[0].data.bag %}}{ask}"),
        )
    });
    let mut files = vec![
        BAGS,
        OWN,
        // Nothing was added to the other post's. An object with a key already isn't empty anyway.
        (
            "other.liquid",
            "{% assign o = collections.post[1].data.bag %}{% if o == empty %}E{% else %}N{% endif %}",
        ),
        (
            "full.liquid",
            "{% assign o = collections.post[0].data.full %}{% if o == empty %}E{% else %}N{% endif %}",
        ),
    ];
    files.extend(asks.iter().map(|(name, text)| (*name, text.as_str())));
    let (page, out) = built_with(
        "const list = api.getFilteredByTag(\"post\"); const p = list[0];
    p.data.bag.k = 3; p.data.full.k = 3; p.fn = () => 1; return list;",
        &files,
    );
    let wrote: Vec<_> = ["is", "not", "blank", "unless", "case", "p/one"]
        .into_iter()
        .filter_map(|name| Some((name, page(name)?)))
        .collect();
    assert_eq!(wrote, [], "{out}");
    assert!(out.contains("collection `a` failed"), "{out}");
    assert_eq!(page("p/two").as_deref(), Some("E"), "{out}");
    assert_eq!(page("other").as_deref(), Some("E"), "{out}");
    assert_eq!(page("full").as_deref(), Some("N"), "{out}");
}

/// Liquid's `size`, `first` and `last` filters read an object's `length`, and `default` reads the
/// `0` and `1` of an argument, so a page that uses them where one was added is refused.
#[test]
fn a_liquid_filter_that_reads_the_key_a_failed_callback_added_is_refused() {
    if !has_node() {
        return;
    }
    const ASSIGN: &str = "{% assign o = collections.post[0].data.bag %}";
    let filtered = [
        ("size.liquid", "[{{ o | size }}]"),
        ("first.liquid", "[{{ o | first }}]"),
        ("last.liquid", "[{{ o | last }}]"),
        ("default.liquid", "[{{ false | default: 'd', o }}]"),
    ]
    .map(|(name, text)| (name, format!("{ASSIGN}{text}")));
    for set in [
        "p.data.bag.length = 3;",
        "p.data.bag[0] = \"allow_false\"; p.data.bag[1] = true;",
    ] {
        let mut files = vec![("p/p.json", "{\"bag\":{}}"), URLS];
        files.extend(filtered.iter().map(|(name, text)| (*name, text.as_str())));
        let (page, out) = built_with(
            &format!(
                "const list = api.getFilteredByTag(\"post\"); const p = list[0];
    {set} p.fn = () => 1; return list;"
            ),
            &files,
        );
        let names: &[&str] = if set.contains("length") {
            &["size", "first", "last"]
        } else {
            &["default"]
        };
        let wrote: Vec<_> = names
            .iter()
            .filter_map(|name| Some((*name, page(name)?)))
            .collect();
        assert_eq!(wrote, [], "{set}: {out}");
        assert!(page("y").is_some(), "{set}: {out}");
    }
}

/// What else the callback may do inside the value. The page that shows it is refused.
#[test]
fn other_changes_inside_a_value_are_withheld_too() {
    if !has_node() {
        return;
    }
    for (body, read) in [
        (
            "p.data.origin.data.settings.iso.slug = 'x';",
            "o.data.settings.iso.slug",
        ),
        ("delete p.data.origin.data.title;", "o.data.title"),
        (
            "p.data.origin.data.list.push({ a: 2 });",
            "o.data.list | length",
        ),
        ("p.data.origin.data.list[0].a = 2;", "o.data.list[0].a"),
        (
            "p.data.origin.data.sub = { a: 1 }; p.data.origin.data.sub.b = 2;",
            "o.data.sub.b",
        ),
        (
            "const i = p.data.origin.data.settings.iso; p.data.origin.data.now = i; i.slug = 'x';",
            "o.data.now.slug",
        ),
        (
            "const i = p.data.origin.data.settings.iso; p.data.origin.data.now = i; i.slug = 'x';",
            "o.data.settings.iso.slug",
        ),
        (
            "Object.assign(p.data.origin.data, { title: 'U' });",
            "o.data.title",
        ),
        (
            "Object.defineProperty(p.data.origin.data, 'title', { value: 'U' });",
            "o.data.title",
        ),
        (
            "p.data.origin.data.title = 'U'; p.data.origin = { data: { title: 'V' } };",
            "o.data.title",
        ),
        (
            "p.data.origin = { data: { title: 'V' } }; p.data.origin.data.title = 'W';",
            "o.data.title",
        ),
    ] {
        let text = format!("{{% set o = collections.post[0].data.origin %}}[{{{{ {read} }}}}]");
        let (page, out) = built_origin(body, &[("z.njk", &text), URLS]);
        assert_eq!(page("z"), None, "{body} {read}: {out}");
        assert!(out.contains("collection `a` failed"), "{body}: {out}");
        assert!(page("y").is_some(), "{body}: {out}");
    }
}

/// All pages have the one object of a global data file.
#[test]
fn a_change_inside_global_data_is_withheld_from_every_page() {
    if !has_node() {
        return;
    }
    let (page, out) = built_with(
        "const list = api.getFilteredByTag(\"post\");
    list[0].data.site.meta.n = 3; list[0].fn = () => 1;
    return list;",
        &[
            (
                "_data/site.js",
                "module.exports = { meta: { title: \"T\" } };",
            ),
            ("n.njk", "[{{ site.meta.n }}]"),
            ("title.njk", "[{{ site.meta.title }}]"),
            ("item.njk", "[{{ collections.post[1].data.site.meta.n }}]"),
        ],
    );
    assert_eq!(page("n"), None, "{out}");
    assert_eq!(page("item"), None, "{out}");
    assert_eq!(page("title").as_deref(), Some("[T]"), "{out}");
}

/// brrrty#1447: 11ty has the one object a computed function gave two pages, and both show what was
/// set inside it. Brrrty gives each page a copy.
#[test]
fn a_change_inside_a_value_computed_data_gave_two_pages_is_withheld_from_both() {
    if !has_node() {
        return;
    }
    const PAGE: &str = "module.exports = { origin: (data) => data.page.inputPath.includes(\"/p/\")
  ? GIVEN : null };\n";
    const MADE: &str = "{ data: { settings: { iso: { slug: \"iso-100\" } }, title: \"T\" } }";
    for (made, given) in [
        // Remembered: one object for both.
        (
            "const made = {};".to_string(),
            format!("(made.o ??= {MADE})"),
        ),
        // Large, so it isn't sent again for the second page.
        (
            format!(
                "const made = {MADE}; made.data.words = Array.from({{ length: 20000 }}, (_, i) => `w${{i}}`);"
            ),
            "made".to_string(),
        ),
        // Made once, outside.
        (format!("const made = {MADE};"), "made".to_string()),
        // Each page's own, around one they share.
        (
            format!("const made = {MADE};"),
            "({ data: made.data })".to_string(),
        ),
    ] {
        let computed = format!("{made}\n{}", PAGE.replace("GIVEN", &given));
        let layout = |read: &str| {
            format!("<{{{{ origin.data.settings.iso.slug }}}}|{{{{ origin.data.{read} }}}}>")
        };
        for (read, shown) in [
            ("settings.iso.number", None),
            ("title", Some("<iso-100|T>")),
        ] {
            let layout = layout(read);
            let (page, out) = built_with(
                "const list = api.getFilteredByTag(\"post\");
    const p = list.find((x) => x.fileSlug === \"one\");
    p.data.origin.data.settings.iso.number = 3; p.fn = () => 1;
    return list;",
                &[
                    ("_data/eleventyComputed.js", &computed),
                    ("p/p.json", "{\"layout\":\"post.njk\"}"),
                    ("_includes/post.njk", &layout),
                ],
            );
            for name in ["p/one", "p/two"] {
                assert_eq!(page(name).as_deref(), shown, "{given} {name} {read}: {out}");
            }
            if shown.is_none() {
                assert!(out.contains("collection `a` failed"), "{given}: {out}");
            }
        }
    }
}

/// A function that is given the value can't read the key. It may see its name, as in 11ty.
#[test]
fn functions_that_read_what_was_set_inside_a_value_are_refused() {
    if !has_node() {
        return;
    }
    let config = |read: &str| {
        format!(
            "c.addFilter(\"see\", function (o) {{ return String({read}); }});
  c.addCollection(\"a\", (api) => {{
    const l = api.getFilteredByTag(\"post\"); l[0].data.origin.data.settings.iso.number = 3; l[0].fn = () => 1; return l; }});"
        )
    };
    const PAGE: &str = "{{ collections.post[0].data.origin | see }}";
    for (read, seen) in [
        ("o.data.settings.iso.number", None),
        ("JSON.stringify(o)", None),
        (
            "Object.keys(o.data.settings.iso)",
            Some("slug,readable,number"),
        ),
        ("'number' in o.data.settings.iso", Some("true")),
        ("o.data.settings.iso.slug", Some("iso-100")),
        (
            "this.ctx.collections.post[0].data.origin.data.settings.iso.number",
            None,
        ),
    ] {
        let config = format!(
            "module.exports = (c) => {{ {} return {{ dir: {{ input: \"src\" }} }}; }};",
            config(read)
        );
        let files: Vec<_> = WITH_ORIGIN
            .iter()
            .copied()
            .chain([("z.njk", PAGE), ("../eleventy.config.js", &*config)])
            .collect();
        let (page, out) = built_with("", &files);
        assert_eq!(page("z").as_deref(), seen, "{read}: {out}");
        // The layout of the page itself calls it too.
        let own = "{{ origin | see }}";
        let files: Vec<_> = files
            .into_iter()
            .chain([("_includes/post.njk", own)])
            .collect();
        let (page, out) = built_with("", &files);
        assert_eq!(page("p/one").as_deref(), seen, "{read}: {out}");
    }
}

/// The page itself gives the filter an object that holds the same and lacks no key. What that call gave
/// is no answer for the pages that show the other, however long after it they ask (#1644).
#[test]
fn a_filters_answer_for_a_whole_value_is_not_given_for_one_that_lacks_a_key() {
    if !has_node() {
        return;
    }
    let config = "module.exports = (c) => {
  c.addFilter(\"see\", function (o) { return String(o.data.settings.iso.number); });
  c.addCollection(\"a\", (api) => {
    const l = api.getFilteredByTag(\"post\"); l[0].data.origin.data.settings.iso.number = 3; l[0].fn = () => 1; return l; });
  return { dir: { input: \"src\" } };
};";
    // The same object, but for what it lacks, a hundred times before the one that lacks it.
    let page = "{% set whole = { data: { settings: { iso: { slug: 'iso-100', readable: '100' } }, list: [{ a: 1 }], title: 'T' } } %}{% for i in range(100) %}{{ whole | see }}{% endfor %}{{ collections.post[0].data.origin | see }}";
    let files: Vec<_> = WITH_ORIGIN
        .iter()
        .copied()
        .chain([("z.njk", page), ("../eleventy.config.js", config)])
        .collect();
    let (page, out) = built_with("", &files);
    assert_eq!(page("z").as_deref(), None, "{out}");
    assert!(
        out.contains("reads `number` of another page's `data`"),
        "{out}"
    );
}

/// What a function can see without reading the key: its name, and its place among the others.
#[test]
fn a_key_that_was_there_already_is_withheld_with_its_value() {
    if !has_node() {
        return;
    }
    let names = "{% set o = collections.post[0].data.origin %}{{ o.data.settings.iso | names }}";
    for body in [
        "p.data.origin.data.settings.iso.slug = 'x';",
        "delete p.data.origin.data.settings.iso.slug;",
        "const i = p.data.origin.data.settings.iso; i.a = 1; delete i.a;",
        "Object.defineProperty(p.data.origin.data.settings.iso, 'a', { value: 1 });",
    ] {
        let config = format!(
            "module.exports = (c) => {{
  c.addFilter(\"names\", (o) => Object.keys(o).join());
  c.addCollection(\"a\", (api) => {{
    const l = api.getFilteredByTag(\"post\"); const p = l[0]; {body} p.fn = () => 1; return l; }});
  return {{ dir: {{ input: \"src\" }} }}; }};"
        );
        let files: Vec<_> = WITH_ORIGIN
            .iter()
            .copied()
            .chain([("z.njk", names), ("../eleventy.config.js", &*config)])
            .collect();
        let (page, out) = built_with("", &files);
        assert_eq!(page("z"), None, "{body}: {out}");
    }
}

/// 11ty's callback goes on where Brrrty's is stopped, and may write more inside the value.
#[test]
fn a_callback_that_is_stopped_may_have_written_more_inside_a_value() {
    if !has_node() {
        return;
    }
    let more = "[{{ collections.post[0].data.origin.data.more }}]";
    for stop in [
        "p.templateContent;",
        "try { p.templateContent; } catch { return list; }",
    ] {
        let body = format!(
            "p.data.origin.data.settings.iso.number = 3; {stop} p.data.origin.data.more = 1;"
        );
        let (page, out) = built_origin(&body, &[("z.njk", more), URLS]);
        assert_eq!(page("z"), None, "{stop}: {out}");
        assert!(page("y").is_some(), "{stop}: {out}");
    }
}

/// Each of two callbacks that fail is known for what it wrote inside one value.
#[test]
fn what_two_failed_callbacks_set_inside_a_value_is_withheld() {
    if !has_node() {
        return;
    }
    let config = "module.exports = (c) => {
  for (const n of [1, 2]) c.addCollection(`a${n}`, (api) => {
    const l = api.getFilteredByTag(\"post\");
    l[0].data.origin.data.settings.iso[`n${n}`] = 3; l[0].fn = () => 1; return l; });
  return { dir: { input: \"src\" } }; };";
    let read =
        |k: &str| format!("[{{{{ collections.post[0].data.origin.data.settings.iso.{k} }}}}]");
    let (n1, n2, slug) = (read("n1"), read("n2"), read("slug"));
    let files: Vec<_> = WITH_ORIGIN
        .iter()
        .copied()
        .chain([("n1.njk", &*n1), ("n2.njk", &n2), ("slug.njk", &slug)])
        .chain([("../eleventy.config.js", config)])
        .collect();
    let (page, out) = built_with("", &files);
    assert_eq!((page("n1"), page("n2")), (None, None), "{out}");
    assert_eq!(page("slug").as_deref(), Some("[iso-100]"), "{out}");
}

/// Two posts with the same date, and a JavaScript template, so that the order `getAll()` and
/// `getSortedByDate()` follow isn't known.
const TIED: [(&str, &str); 3] = [
    ("p/one.md", "---\ntags: post\ndate: 2020-01-01\n---\none\n"),
    ("p/two.md", "---\ntags: post\ndate: 2020-01-01\n---\ntwo\n"),
    (
        "js.11ty.js",
        "module.exports = class { data() { return { permalink: \"/js/\" }; } render() { return \"js\"; } };\n",
    ),
];

/// Brrrty stops the callback where it asks for a list it can't give, before what it writes. 11ty
/// runs it all (brrrty#1360).
#[test]
fn what_a_stopped_callback_would_have_written_is_withheld() {
    if !has_node() {
        return;
    }
    let z = (
        "z.njk",
        "{% for p in collections.post %}[{{ p.k }}]{% endfor %}",
    );
    for callback in [
        "for (const p of api.getSortedByDate()) p.k = 1; return [];",
        // The same, when it keeps the error to itself.
        "let l; try { l = api.getSortedByDate(); } catch { return []; } for (const p of l) p.k = 1; return [];",
        // After a wait.
        "return Promise.resolve().then(() => { for (const p of api.getSortedByDate()) p.k = 1; return []; });",
    ] {
        let (page, out) = built_with(callback, &[TIED[0], TIED[1], TIED[2], z, URLS]);
        assert_eq!(page("z"), None, "{callback}: {out}");
        assert!(out.contains("z.njk"), "{callback}: {out}");
        assert!(out.contains("collection `a`"), "{callback}: {out}");
        assert_eq!(
            page("y").as_deref(),
            Some("(/p/one/)(/p/two/)"),
            "{callback}: {out}"
        );
    }
}

/// The same where it is stopped by a page Brrrty couldn't build, which the list would hold.
#[test]
fn what_a_callback_stopped_at_an_unbuilt_page_would_have_written_is_withheld() {
    if !has_node() {
        return;
    }
    let config = "module.exports = (c) => {
  c.addCollection(\"bad\", () => { throw new Error(\"no\"); });
  c.addCollection(\"a\", (api) => { for (const p of api.getFilteredByTag(\"post\")) p.k = 1; return []; });
  return { dir: { input: \"src\" } };
};\n";
    let (page, out) = built(
        "",
        &[
            ("../eleventy.config.js", config),
            (
                "bad.njk",
                "---\ntags: post\npagination:\n  data: collections.bad\n  size: 1\n---\nx\n",
            ),
            ("p/one.md", "---\ntags: [post, other]\n---\none\n"),
            (
                "z.njk",
                "{% for p in collections.other %}[{{ p.k }}]{% endfor %}",
            ),
        ],
    );
    assert_eq!(page("z"), None, "{out}");
    assert!(out.contains("z.njk"), "{out}");
    assert!(out.contains("collection `a`"), "{out}");
}

/// Learning what a stopped callback would have written takes a call 11ty doesn't make. What that
/// call keeps must reach no other: here a list that lacks a page, or one in an order that isn't
/// known, which collection `b` would take from it.
#[test]
fn what_a_stopped_callback_keeps_reaches_no_other_call() {
    if !has_node() {
        return;
    }
    let config = |asks: &str, more: &str| {
        format!(
            "let m;
let calls = 0;
const posts = (api) => {{ calls++; return (m ??= {asks}); }};
module.exports = (c) => {{
  {more}
  c.addCollection(\"a\", (api) => posts(api));
  c.addCollection(\"b\", (api) => posts(api).map((p) => p.url));
  c.addShortcode(\"kept\", () => String(m === undefined));
  return {{ dir: {{ input: \"src\" }} }};
}};\n"
        )
    };
    let unbuilt = config(
        "api.getFilteredByTag(\"post\")",
        "c.addCollection(\"bad\", () => { throw new Error(\"no\"); });",
    );
    let tied = config("api.getSortedByDate()", "");
    let paged = (
        "paged.njk",
        "---\ntags: post\npagination:\n  data: collections.bad\n  size: 1\n---\nx\n",
    );
    let z = ("z.njk", "{% for u in collections.b %}[{{ u }}]{% endfor %}");
    let kept = ("kept.njk", "{% kept %}");
    for (config, files) in [
        (&unbuilt, vec![paged, z, kept]),
        (&tied, vec![TIED[0], TIED[1], TIED[2], z, kept]),
    ] {
        for flags in [&[][..], &["--no-order-check"]] {
            let mut files = files.clone();
            files.push(("../eleventy.config.js", config));
            let (page, out) = built_as("", &files, flags);
            assert_eq!(page("z"), None, "{flags:?} {config}: {out}");
            assert!(out.contains("z.njk"), "{flags:?} {config}: {out}");
            // A shortcode reads the same variable.
            assert_eq!(
                page("kept").as_deref(),
                Some("true"),
                "{flags:?} {config}: {out}"
            );
            for post in ["p/one", "p/two"] {
                assert!(page(post).is_some(), "{flags:?} {config}: {out}");
            }
        }
    }
}

/// Which page is first in a list whose order isn't known isn't known either: what the callback
/// writes onto it may be on any of them.
#[test]
fn what_a_stopped_callback_writes_onto_one_page_is_withheld_from_all() {
    if !has_node() {
        return;
    }
    let show = |name| {
        format!(
            "{{% for p in collections.post %}}{{% if p.fileSlug == \"{name}\" %}}[{{{{ p.k }}}}]{{% endif %}}{{% endfor %}}"
        )
    };
    let (one, two) = (show("one"), show("two"));
    let (page, out) = built_with(
        "api.getSortedByDate()[0].k = 1; return [];",
        &[
            TIED[0],
            TIED[1],
            TIED[2],
            ("n1.njk", &one),
            ("n2.njk", &two),
            URLS,
        ],
    );
    assert_eq!((page("n1"), page("n2")), (None, None), "{out}");
    assert_eq!(page("y").as_deref(), Some("(/p/one/)(/p/two/)"), "{out}");
}

/// Learning what stopped callbacks write takes two more loads of the config however many there are,
/// and none when their text shows that they write nothing.
#[test]
fn the_config_loads_again_only_for_a_stopped_callback_that_may_write() {
    if !has_node() {
        return;
    }
    let loads = |a: &str, b: &str| {
        let t = tempfile::tempdir().unwrap();
        let log = t.path().join("loads");
        let config = format!(
            "require(\"fs\").appendFileSync({log:?}, \"x\");
module.exports = (c) => {{
  c.addCollection(\"a\", (api) => {{ {a} }});
  c.addCollection(\"b\", (api) => {{ {b} }});
  return {{ dir: {{ input: \"src\" }} }};
}};\n"
        );
        let (page, out) = built_as(
            "",
            &[
                ("../eleventy.config.js", &config),
                TIED[0],
                TIED[1],
                TIED[2],
                (
                    "z.njk",
                    "{% for p in collections.post %}[{{ p.k }}{{ p.l }}]{% endfor %}",
                ),
            ],
            &["--no-order-check"],
        );
        (fs::read_to_string(&log).unwrap().len(), page("z"), out)
    };
    let (n, z, out) = loads(
        "for (const p of api.getSortedByDate()) p.k = 1; return [];",
        "for (const p of api.getSortedByDate()) p.l = 1; return [];",
    );
    assert_eq!((n, z), (3, None), "{out}");
    let lists = "return api.getSortedByDate().map((p) => p.url);";
    let (n, z, out) = loads(lists, lists);
    assert_eq!((n, z.as_deref()), (1, Some("[][]")), "{out}");
}

/// Each post's `data` replaced by another object (brrrty#1365): a page that reads a key that
/// differs through another way to the item is refused, and one that reads the others is written.
#[test]
fn what_differs_in_the_data_a_refused_callback_replaced_is_withheld() {
    if !has_node() {
        return;
    }
    // Added.
    refused("p.data = { ...p.data, dk: 1 };", "p.data.dk");
    // Changed.
    refused(
        "p.data = Object.assign({}, p.data, { words: [\"new\"] });",
        "p.data.words",
    );
    // Gone.
    refused(
        "const d = { ...p.data }; delete d.words; p.data = d;",
        "p.data.words",
    );
    refused("p.data = {};", "p.data.meta.n");
    // Written onto the new object, or onto the old one before it was copied.
    refused("p.data = { ...p.data }; p.data.dk = 1;", "p.data.dk");
    refused("p.data.dk = 1; p.data = { ...p.data };", "p.data.dk");
    refused(
        "const old = p.data; p.data = { ...old }; old.dk = 1;",
        "p.data.dk",
    );
    refused(
        "Object.defineProperty(p, \"data\", { value: { ...p.data, dk: 1 } });",
        "p.data.dk",
    );

    // A copy is no change.
    let (page, out) = built(
        "p.data = { ...p.data, dk: 1 };",
        &[(
            "same.njk",
            "{% for p in collections.post %}[{{ p.data.words | join(\",\") }}|{{ p.data.meta.n }}|{{ p.data.tags | join(\",\") }}]{% endfor %}",
        )],
    );
    assert_eq!(
        page("same").as_deref(),
        Some("[a,b|0|post][a,b|0|post]"),
        "{out}"
    );
}

/// A filter in a computed text does it: the build ends, and the page with that text is refused with
/// the filter named.
#[test]
fn a_filter_in_a_computed_text_that_replaces_the_data_of_items_is_refused() {
    if !has_node() {
        return;
    }
    let each = "for (const p of [].concat(l)) p.data = { ...p.data, dk: 1 };";
    for (page, posts, body) in [
        ("comp.njk", "collections.post", format!("{each} return 1;")),
        (
            "comp.liquid",
            "collections.post",
            format!("{each} return 1;"),
        ),
        (
            "comp.njk",
            "collections.post[0]",
            format!("{each} return 1;"),
        ),
        (
            "comp.njk",
            "collections.post",
            format!("{each} throw new Error(\"no\");"),
        ),
    ] {
        let config = format!(
            "module.exports = (c) => {{
  c.addFilter(\"put\", (l) => {{ {body} }});
  return {{ dir: {{ input: \"src\" }} }};
}};\n"
        );
        let comp =
            format!("---\neleventyComputed:\n  t: \"{{{{ {posts} | put }}}}\"\n---\n<{{{{ t }}}}>");
        let (read, out) = built_from(&config, &[(page, &comp), URLS], &[]);
        assert_eq!(read("comp"), None, "{page} {posts} {body}: {out}");
        assert!(out.contains(page), "{page} {posts} {body}: {out}");
        assert!(out.contains("`put`"), "{page} {posts} {body}: {out}");
        assert_eq!(
            read("y").as_deref(),
            Some("(/p/one/)(/p/two/)"),
            "{page} {posts} {body}: {out}"
        );
    }
}

/// Computed code replaces the items' `data` (brrrty#1517): another page that reads a key that
/// differs is refused, and one that doesn't is written.
#[test]
fn what_differs_in_the_data_that_computed_code_replaced_is_withheld() {
    if !has_node() {
        return;
    }
    let each = "for (const p of l) p.data = { ...p.data, dk: 1 };";
    let dk = (
        "dk.njk",
        "{% for p in collections.post %}[{{ p.data.dk }}]{% endfor %}",
    );
    let same = (
        "same.njk",
        "{% for p in collections.post %}[{{ p.data.meta.n }}]{% endfor %}",
    );
    let filter = format!(
        "module.exports = (c) => {{
  c.addFilter(\"put\", (l) => {{ {each} return \"x\"; }});
  return {{ dir: {{ input: \"src\" }} }};
}};\n"
    );
    let text = "---\neleventyComputed:\n  t: \"{{ collections.post | put }}\"\n---\n<{{ t }}>";
    let plain = "module.exports = () => ({ dir: { input: \"src\" } });\n";
    let function = format!(
        "module.exports = {{ eleventyComputed: {{ t: (d) => {{ const l = d.collections.post; {each} return \"x\"; }} }} }};\n"
    );
    for (config, files) in [
        (filter.as_str(), vec![("comp.njk", text)]),
        (
            plain,
            vec![("comp.njk", "<{{ t }}>"), ("comp.11tydata.js", &function)],
        ),
    ] {
        let files = [files, vec![dk, same, URLS]].concat();
        let (page, out) = built_from(config, &files, &[]);
        assert_eq!(page("comp"), None, "{out}");
        assert_eq!(page("dk"), None, "{out}");
        assert!(out.contains("this page reads `dk`"), "{out}");
        assert_eq!(page("same").as_deref(), Some("[0][0]"), "{out}");
        assert_eq!(page("y").as_deref(), Some("(/p/one/)(/p/two/)"), "{out}");
    }
}

/// Three sites whose code runs `each` for every post `p` of a list: a collection callback, a filter
/// in a computed text and a computed function. The config, and the files beside it.
fn from_each_place(each: &str) -> [(String, Vec<(&'static str, String)>); 3] {
    let run = |list: &str| format!("const l = {list}; for (const p of l) {{ {each} }}");
    let config = |adds: String| {
        format!(
            "module.exports = (c) => {{
  {adds}
  return {{ dir: {{ input: \"src\" }} }};
}};\n"
        )
    };
    let text = "---\neleventyComputed:\n  t: \"{{ collections.post | put }}\"\n---\n<{{ t }}>";
    [
        (
            config(format!(
                "c.addCollection(\"a\", (api) => {{ {} return l; }});",
                run("api.getFilteredByTag(\"post\")")
            )),
            vec![],
        ),
        (
            config(format!(
                "c.addFilter(\"put\", (all) => {{ {} return \"x\"; }});",
                run("all")
            )),
            vec![("comp.njk", text.to_string())],
        ),
        (
            config(String::new()),
            vec![
                ("comp.njk", "<{{ t }}>".to_string()),
                (
                    "comp.11tydata.js",
                    format!(
                        "module.exports = {{ eleventyComputed: {{ t: (d) => {{ {} return \"x\"; }} }} }};\n",
                        run("d.collections.post")
                    ),
                ),
            ],
        ),
    ]
}

/// `each` leaves the posts with data Brrrty can't tell: a page that reads any of it, by any engine,
/// and the posts' own pages, are refused, and a page that reads only URLs is written.
#[track_caller]
fn all_data_unknown(each: &str) {
    let readers = [
        (
            "dk.njk",
            "{% for p in collections.post %}[{{ p.data.dk }}]{% endfor %}",
        ),
        (
            "n.liquid",
            "{% for p in collections.post %}[{{ p.data.meta.n }}]{% endfor %}",
        ),
        (
            "js.11ty.js",
            "module.exports = (d) => d.collections.post.map((p) => `[${p.data.dk}]`).join(\"\");\n",
        ),
        (
            "content.njk",
            "{% for p in collections.post %}{{ p.templateContent }}{% endfor %}",
        ),
    ];
    for (config, files) in from_each_place(each) {
        let files = files.iter().map(|(path, text)| (*path, text.as_str()));
        let files: Vec<_> = files.chain(readers).chain([URLS]).collect();
        let (page, out) = built_from(&config, &files, &[]);
        for unwritten in ["dk", "n", "js", "content", "comp", "p/one", "p/two"] {
            assert_eq!(page(unwritten), None, "{unwritten}: {config}: {out}");
        }
        assert_eq!(
            page("y").as_deref(),
            Some("(/p/one/)(/p/two/)"),
            "{config}: {out}"
        );
    }
}

/// A trap of the site's own that throws doesn't stop the build from ending.
#[test]
fn data_replaced_by_a_proxy_whose_traps_throw_is_unknown() {
    if !has_node() {
        return;
    }
    all_data_unknown(
        "p.data = new Proxy({ ...p.data }, { ownKeys() { throw new Error(\"no list\"); } });",
    );
    all_data_unknown(
        "const no = () => { throw new Error(\"no\"); }; p.data = new Proxy({ ...p.data }, { getOwnPropertyDescriptor: no, getPrototypeOf: no, has: no });",
    );
}

/// What it gives isn't what its target has.
#[test]
fn data_replaced_by_a_proxy_is_unknown() {
    if !has_node() {
        return;
    }
    all_data_unknown(
        "p.data = new Proxy({ ...p.data }, { get: (t, k) => (k === \"dk\" ? 1 : t[k]) });",
    );
}

/// Keys that aren't the new object's own.
#[test]
fn data_replaced_by_an_object_with_a_prototype_or_a_getter_is_unknown() {
    if !has_node() {
        return;
    }
    all_data_unknown("p.data = Object.assign(Object.create({ dk: 1 }), p.data);");
    all_data_unknown(
        "const now = { ...p.data, dk: 1 }; Object.defineProperty(p, \"data\", { get: () => now });",
    );
}

/// The worker runs out of stack on its way through the items. The build ends with the call refused,
/// and as what it wrote is unknown, no page that reads the items is written.
#[test]
fn a_call_whose_writes_cant_be_worked_out_is_refused() {
    if !has_node() {
        return;
    }
    let each = "let deep = {}; for (let i = 0; i < 100000; i++) deep = { deep }; const box = {}; p.data.box = box; box.deep = deep; p.data.meta.n = 1; p.k = 1;";
    for (config, files) in from_each_place(each) {
        let files = files.iter().map(|(path, text)| (*path, text.as_str()));
        let k = "{% for p in collections.post %}[{{ p.k }}]{% endfor %}";
        let n = "{% for p in collections.post %}[{{ p.data.meta.n }}]{% endfor %}";
        let files: Vec<_> = files.chain([("k.njk", k), ("n.njk", n)]).collect();
        let (page, out) = built_from(&config, &files, &[]);
        for unwritten in ["k", "n", "comp"] {
            assert_eq!(page(unwritten), None, "{unwritten}: {config}: {out}");
        }
        assert!(
            out.contains("eleventy.config.js") || out.contains("comp.njk"),
            "{config}: {out}"
        );
    }
}

/// The same with the value written: it is noted, though Brrrty can't look through it.
#[test]
fn a_value_nested_too_deep_to_follow_is_withheld() {
    if !has_node() {
        return;
    }
    let each =
        "let deep = {}; for (let i = 0; i < 100000; i++) deep = { deep }; p.data.deep = deep;";
    for (config, files) in from_each_place(each) {
        let files = files.iter().map(|(path, text)| (*path, text.as_str()));
        let deep = "{% for p in collections.post %}[{% if p.data.deep %}1{% endif %}]{% endfor %}";
        let files: Vec<_> = files.chain([("deep.njk", deep), URLS]).collect();
        let (page, out) = built_from(&config, &files, &[]);
        assert_eq!(page("deep"), None, "{config}: {out}");
        assert_eq!(
            page("y").as_deref(),
            Some("(/p/one/)(/p/two/)"),
            "{config}: {out}"
        );
    }
}

/// Collection `a` does `body` to each post and fails; `b` then asks Brrrty for `call`, which 11ty
/// answers by the date and tags as they are by then (brrrty#1366). The page that shows `b` is
/// refused, naming `a`.
#[track_caller]
fn later_collection_refused(body: &str, call: &str) {
    let config = format!(
        "const list = api.getFilteredByTag(\"post\");
    for (const p of list) {{ {body} }}
    return list;
  }});
  c.addCollection(\"b\", (api) => {{
    return api.{call}.map((p) => p.fileSlug);"
    );
    let (page, out) = built_with(&config, &[("z.njk", "<{{ collections.b }}>"), URLS]);
    assert_eq!(page("z"), None, "{body} {call}: {out}");
    assert!(out.contains("z.njk"), "{body} {call}: {out}");
    assert!(out.contains("collection `a`"), "{body} {call}: {out}");
    assert_eq!(
        page("y").as_deref(),
        Some("(/p/one/)(/p/two/)"),
        "{body} {call}: {out}"
    );
}

#[test]
fn a_later_collection_is_refused_where_a_failed_callback_changed_a_date() {
    if !has_node() {
        return;
    }
    for body in [
        "p.date = new Date(p.fileSlug == \"one\" ? 4e12 : 1e12);",
        "p.date.setTime(p.fileSlug == \"one\" ? 4e12 : 1e12);",
    ] {
        for call in [
            "getFilteredByTag(\"post\")",
            "getFilteredByTags(\"post\")",
            "getAllSorted()",
            "getSortedByDate()",
            "getFilteredByGlob(\"**/p/*.md\")",
        ] {
            later_collection_refused(body, call);
        }
    }
}

#[test]
fn a_later_collection_is_refused_where_a_failed_callback_changed_tags() {
    if !has_node() {
        return;
    }
    for body in [
        "p.data.tags = [\"post\", \"neu\"];",
        "p.data.tags.push(\"neu\");",
        // In data that replaces the item's.
        "p.data = { ...p.data, tags: [\"post\", \"neu\"] };",
        "p.data = new Proxy({ ...p.data }, { get: (t, k) => (k === \"tags\" ? [\"post\", \"neu\"] : t[k]) });",
    ] {
        later_collection_refused(body, "getFilteredByTag(\"neu\")");
        later_collection_refused(body, "getFilteredByTags(\"post\", \"neu\")");
    }
}

/// A tag's collection that 11ty makes after the callback: `late`, one of whose pages imports `a`.
/// 11ty sorts it by the dates as they are by then.
#[test]
fn a_later_tag_collection_is_refused_where_a_failed_callback_changed_a_date() {
    if !has_node() {
        return;
    }
    let (page, out) = built(
        "p.date = new Date(1e3);",
        &[
            ("o.md", "---\ntags: [post, late]\n---\no"),
            (
                "q.md",
                "---\ntags: late\neleventyImport:\n  collections: [a]\n---\nq",
            ),
            (
                "z.njk",
                "<{% for p in collections.late %}{{ p.url }}{% endfor %}>",
            ),
            URLS,
        ],
    );
    assert_eq!(page("z"), None, "{out}");
    assert!(out.contains("collection `late` failed"), "{out}");
    assert!(page("y").is_some(), "{out}");
}

#[test]
fn a_later_collection_that_the_change_cant_move_is_written() {
    if !has_node() {
        return;
    }
    for (body, call) in [
        // One page has no order.
        (
            "p.date = new Date(4e12);",
            "getFilteredByGlob(\"**/p/one.md\")",
        ),
        // Tags don't order pages.
        ("p.data.tags = [\"neu\"];", "getAllSorted()"),
        // The added order doesn't follow the date.
        ("p.date = new Date(4e12);", "getAll()"),
    ] {
        let config = format!(
            "const list = api.getFilteredByTag(\"post\");
    for (const p of list) {{ {body} }}
    return list;
  }});
  c.addCollection(\"b\", (api) => {{
    return api.{call}.map((p) => p.fileSlug);"
        );
        let (page, out) = built_with(&config, &[("z.njk", "<{{ collections.b }}>")]);
        assert!(page("z").is_some(), "{body} {call}: {out}");
    }
}

/// `c` returns `held` of each post before `a` writes to `written` and fails: in 11ty they are one
/// object, so a page that reads it from `c` is refused. `d` holds nothing written, and is kept.
#[track_caller]
fn earlier_list_refused(held: &str, written: &str, files: &[(&str, &str)]) {
    let config = format!(
        "module.exports = (c) => {{
  c.addCollection(\"c\", (api) => api.getFilteredByTag(\"post\").map((p) => {held}));
  c.addCollection(\"d\", (api) => api.getFilteredByTag(\"post\").map((p) => p.data.words));
  c.addCollection(\"a\", (api) => {{
    const l = api.getFilteredByTag(\"post\");
    {written}
    l[0].fn = () => 1;
    return l;
  }});
  return {{ dir: {{ input: \"src\" }} }};
}};\n"
    );
    let mut all = vec![
        (
            "z.njk",
            "[{% for i in collections.c %}{{ i.n }}{% endfor %}]",
        ),
        (
            "y.njk",
            "{% for l in collections.d %}({{ l | join }}){% endfor %}",
        ),
    ];
    all.extend_from_slice(files);
    let (page, out) = built_from(&config, &all, &[]);
    assert_eq!(page("z"), None, "{held}: {out}");
    assert!(out.contains("z.njk"), "{held}: {out}");
    assert!(out.contains("collection `a`"), "{held}: {out}");
    assert_eq!(page("y").as_deref(), Some("(ab)(ab)"), "{held}: {out}");
}

const ORIGIN: (&str, &str) = (
    "_data/eleventyComputed.js",
    "module.exports = { origin: (data) => data.page.inputPath.includes(\"/p/\")
  ? ({ data: { settings: { iso: { slug: \"iso-100\" } } } }) : null };",
);

const SHARED: (&str, &str) = (
    "_data/eleventyComputed.js",
    "const settings = { iso: {} };
module.exports = { origin: () => ({ settings }) };",
);

#[test]
fn an_earlier_list_of_objects_a_failed_callback_then_changed_is_refused() {
    if !has_node() {
        return;
    }
    earlier_list_refused("p.data.meta", "l[0].data.meta.n = 3;", &[]);
    earlier_list_refused("({ m: p.data.meta })", "l[0].data.meta.n = 3;", &[]);
    earlier_list_refused(
        "p.data.origin.data.settings.iso",
        "l[0].data.origin.data.settings.iso.number = 3;",
        &[ORIGIN],
    );
    // One object in 11ty, which each page has a copy of here.
    earlier_list_refused(
        "p.data.origin.settings.iso",
        "l[1].data.origin.settings.iso.n = 3;",
        &[SHARED],
    );
}

/// `callbacks` of two posts with one date, so `getSortedByDate()` stops a callback. `src/z.njk`, which
/// shows `p.k`, is refused with `named`; a page that shows only the addresses is written, with and
/// without the order check (brrrty#1513).
#[track_caller]
fn unlearned_key_refused(callbacks: &str, files: &[(&str, &str)], named: &str) {
    let config = format!(
        "module.exports = (c) => {{
  {callbacks}
  return {{ dir: {{ input: \"src\" }} }};
}};\n"
    );
    let dated = |name| format!("---\ntags: post\ndate: 2020-01-01\n---\n{name}\n");
    let (one, two) = (dated("one"), dated("two"));
    let mut all = vec![
        ("p/one.md", one.as_str()),
        ("p/two.md", two.as_str()),
        // Leaves the order 11ty adds the pages in unknown.
        (
            "js.11ty.js",
            "module.exports = { data: { permalink: \"/js/\" }, render: () => \"js\" };",
        ),
        (
            "z.njk",
            "{% for p in collections.post %}[{{ p.k }}]{% endfor %}",
        ),
        URLS,
    ];
    all.extend_from_slice(files);
    for flags in [&[][..], &["--no-order-check"][..]] {
        let (page, out) = built_from(&config, &all, flags);
        assert_eq!(page("z"), None, "{callbacks} {flags:?}: {out}");
        assert!(out.contains("z.njk"), "{callbacks} {flags:?}: {out}");
        assert!(out.contains(named), "{callbacks} {flags:?}: {out}");
        assert_eq!(
            page("y").as_deref(),
            Some("(/p/one/)(/p/two/)"),
            "{callbacks} {flags:?}: {out}"
        );
    }
}

#[test]
fn a_key_written_only_where_an_earlier_stopped_callback_wrote_is_withheld() {
    if !has_node() {
        return;
    }
    for call in ["getSortedByDate()", "getFilteredByTag(\"post\")"] {
        unlearned_key_refused(
            &format!(
                "c.addCollection(\"a\", (api) => {{ for (const p of api.getSortedByDate()) p.j = 1; return []; }});
  c.addCollection(\"b\", (api) => {{ for (const p of api.{call}) if (p.j) p.k = 1; return []; }});"
            ),
            &[],
            "collection `b`",
        );
    }
}

/// A page Brrrty can't build, as `bad` puts a function on the pages: the list `a` asks for lacks it.
#[test]
fn a_key_a_callback_sets_after_a_page_brrrty_cant_build_is_withheld() {
    if !has_node() {
        return;
    }
    let bad = "c.addCollection(\"bad\", (api) => { for (const p of api.getFilteredByTag(\"post\")) p.fn = () => 1; return [1]; });";
    for a in [
        "const s = api.getFilteredByTag(\"series\"); if (!s.length) return []; for (const p of api.getFilteredByGlob(\"src/p/*.md\")) p.k = s.length; return [];",
        "const s = api.getFilteredByTag(\"series\")[0]; for (const p of api.getFilteredByGlob(\"src/p/*.md\")) p.k = s.url; return [];",
    ] {
        unlearned_key_refused(
            &format!("{bad}\n  c.addCollection(\"a\", (api) => {{ {a} }});"),
            &[(
                "bad.njk",
                "---\ntags: series\npagination:\n  data: collections.bad\n  size: 1\n---\nbad",
            )],
            "collection `a`",
        );
    }
}

/// brrrty#1615, after nhoizey/nicolas-hoizey.photo: a failed callback adds a key deep in an item's
/// data, and a filter and a collection keep lists of items by name and give them again later.
/// Nothing they do reads the key.
const KEEPS_ITEMS: &str = r#"module.exports = (c) => {
  c.addCollection("isos", (api) => {
    const iso = api.getFilteredByTag("post")[0].data.origin.data.settings.iso;
    iso.number = 2;
    return [iso, () => 1];
  });
  const lists = {};
  const listed = (api, name) => (lists[name] ??= api.getFilteredByGlob("src/p/*.md").sort((a, b) => a.date - b.date));
  c.addCollection("posts", (api) => listed(api, "p"));
  c.addCollection("again", (api) => listed(api, "p"));
  c.addCollection("years", (api) => {
    const years = {};
    for (const p of listed(api, "p")) (years[p.data.page.date.getUTCFullYear()] ??= []).push(p);
    return years;
  });
  c.addCollection("slugs", (api) => listed(api, "p").map((p) => p.data.origin.data.settings.iso.slug));
  c.addCollection("numbered", (api) => listed(api, "p").map((p) => p.data.origin.data.settings.iso.number));
  const trails = {};
  c.addFilter("trail", (list, url) => {
    const known = trails[url];
    if (known !== undefined) return known;
    trails[url] = list.filter((p) => p.page.url !== url).sort((a, b) => a.url.length - b.url.length);
    return trails[url];
  });
  c.addFilter("numbers", (list, url) => trails[url].map((p) => p.data.origin.data.settings.iso.number).join());
  return { dir: { input: "src" } };
};
"#;

#[test]
fn a_page_given_items_a_function_kept_after_a_failed_callback_is_written() {
    if !has_node() {
        return;
    }
    let trail = |read: &str| {
        format!(
            "{{% for p in collections.post | trail('/x/') %}}[{{{{ p.data.origin.data.settings.iso.{read} }}}}]{{% endfor %}}"
        )
    };
    let (slug, number) = (trail("slug"), trail("number"));
    let twice = format!("{slug}{slug}");
    let mut files = WITH_ORIGIN.to_vec();
    files.extend([
        ("t1.njk", &*twice),
        ("t2.njk", &*slug),
        ("t3.njk", &*slug),
        ("n1.njk", &*number),
        ("n2.njk", "{{ collections.post | trail('/x/') | length }}{{ collections.post | numbers('/x/') }}"),
        ("c1.njk", "{% for p in collections.posts %}[{{ p.data.origin.data.settings.iso.slug }}]{% endfor %}"),
        ("c2.njk", "{% for p in collections.again %}[{{ p.data.origin.data.settings.iso.slug }}]{% endfor %}"),
    ]);
    files.extend([
        (
            "c3.njk",
            "{% for y, l in collections.years %}{% for p in l %}[{{ p.data.origin.data.settings.iso.slug }}]{% endfor %}{% endfor %}",
        ),
        (
            "c4.njk",
            "{% for s in collections.slugs %}[{{ s }}]{% endfor %}",
        ),
        ("n3.njk", "{{ collections.numbered | length }}"),
    ]);
    let (page, out) = built_from(KEEPS_ITEMS, &files, &[]);
    let two = "[iso-100][iso-100]";
    assert_eq!(
        page("t1").as_deref(),
        Some(&*format!("{two}{two}")),
        "{out}"
    );
    for name in ["t2", "t3", "c1", "c2", "c3", "c4"] {
        assert_eq!(page(name).as_deref(), Some(two), "{name}: {out}");
    }
    // The key itself is still unknown, whoever reads it.
    for name in ["n1", "n2", "n3"] {
        assert_eq!(page(name), None, "{name}: {out}");
    }
}

/// Items kept after one failed callback lack what the next one writes: nothing says so on them.
#[test]
fn an_item_kept_between_two_failed_callbacks_is_not_read() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = (c) => {
  let kept = [];
  const fails = (name, set) => c.addCollection(name, (api) => {
    const p = api.getFilteredByTag("post")[0];
    set(p);
    p.fn = () => 1;
    return [];
  });
  fails("a", (p) => { p.data.first = 1; });
  c.addCollection("b", (api) => { kept = api.getFilteredByTag("post"); return [kept.length]; });
  fails("c", (p) => { p.data.second = 2; });
  fails("d", (p) => { p.data.meta.n = 3; });
  c.addFilter("kept", (x, key) => String(kept[0].data[key]));
  c.addFilter("keptN", () => String(kept[0].data.meta.n));
  c.addFilter("keptAgain", () => kept);
  return { dir: { input: "src" } };
};
"#;
    let (page, out) = built_from(
        config,
        &[
            ("k1.njk", "{{ 1 | kept('first') }}"),
            ("k2.njk", "{{ 1 | kept('second') }}"),
            ("k3.njk", "{{ 1 | keptN }}"),
            (
                "k4.njk",
                "{% for p in 1 | keptAgain %}{{ p.data.second }},{{ p.data.meta.n }}{% endfor %}",
            ),
            URLS,
        ],
        &[],
    );
    assert!(page("y").is_some(), "{out}");
    for (name, eleventy) in [("k1", "1"), ("k2", "2"), ("k3", "3"), ("k4", "2,3,0")] {
        let got = page(name);
        assert!(
            got.as_deref().is_none_or(|got| got == eleventy),
            "{name}: 11ty has {eleventy}, got {got:?}: {out}"
        );
    }
}

/// A callback that Brrrty stops, as the order it asks for isn't known, and `rest` after it, over two
/// posts whose `origin` a computed function gives.
fn built_after_a_stopped_callback(
    rest: &str,
    files: &[(&str, &str)],
) -> (impl Fn(&str) -> Option<String> + use<>, String) {
    let config = format!(
        r#"module.exports = (c) => {{
  let flag, first;
  c.addCollection("stopped", (api) => {{
    const l = api.getSortedByDate();
    l[0].data.seen = l.length;
    flag = true;
    first = l[0].url;
    return [l[0].url];
  }});
  {rest}
  return {{ dir: {{ input: "src" }} }};
}};
"#
    );
    let mut all = WITH_ORIGIN.to_vec();
    all.extend([
        ("p/one.md", "---\ntags: post\ndate: 2020-01-01\n---\none\n"),
        ("p/two.md", "---\ntags: post\ndate: 2020-01-01\n---\ntwo\n"),
        (
            "js.11ty.js",
            "module.exports = { data: { permalink: \"/js/\" }, render: () => \"js\" };",
        ),
        URLS,
    ]);
    all.extend_from_slice(files);
    built_from(&config, &all, &[])
}

/// brrrty#1615, after nhoizey/nicolas-hoizey.photo: a stopped callback is no reason to withhold all
/// of the value another one, which ran to its end, added a key in.
#[test]
fn a_page_that_reads_beside_what_a_callback_set_after_a_stopped_one_is_written() {
    if !has_node() {
        return;
    }
    let (page, out) = built_after_a_stopped_callback(
        r#"let stats;
  const statistics = (api) => {
    if (stats !== undefined) return stats;
    const iso = api.getFilteredByGlob("src/p/*.md")[0].data.origin.data.settings.iso;
    iso.number = 2;
    return (stats = [iso]);
  };
  c.addCollection("isos", (api) => statistics(api));"#,
        &[
            // Another object has text under the name of one on the way to the key.
            (
                "_data/eleventyComputed.js",
                "module.exports = { origin: (data) => data.page.inputPath.includes(\"/p/\")
  ? ({ data: { dates: { iso: \"2020\" }, settings: data.page.inputPath.includes(\"three\") ? {} : { iso: { slug: \"iso-100\" } }, title: \"T\" } })
  : null };\n",
            ),
            // An item without the object that another's key was set in.
            (
                "p/three.md",
                "---\ntags: other\ndate: 2020-01-02\n---\nthree\n",
            ),
            (
                "none.njk",
                "{% for p in collections.other %}[{% if p.data.origin.data.settings.iso %}iso{% else %}no{% endif %}]{% endfor %}",
            ),
            // `origin` is null here: nothing can be set inside it.
            ("null.njk", "[{{ origin }}]"),
            (
                "z.njk",
                "{% for p in collections.post %}[{{ p.data.origin.data.settings.iso.slug }}]{% endfor %}",
            ),
            (
                "n.njk",
                "{% for p in collections.post %}[{{ p.data.origin.data.settings.iso.number }}]{% endfor %}",
            ),
            (
                "s.njk",
                "{% for p in collections.post %}[{{ p.data.seen }}]{% endfor %}",
            ),
        ],
    );
    assert!(out.contains("collection `stopped` failed"), "{out}");
    assert!(out.contains("collection `isos` failed"), "{out}");
    for name in ["p/one", "p/two"] {
        assert_eq!(page(name).as_deref(), Some("<iso-100|T>"), "{name}: {out}");
    }
    assert_eq!(page("z").as_deref(), Some("[iso-100][iso-100]"), "{out}");
    assert_eq!(page("none").as_deref(), Some("[no]"), "{out}");
    assert_eq!(page("null").as_deref(), Some("[]"), "{out}");
    assert_eq!(page("n"), None, "{out}");
    assert_eq!(page("s"), None, "{out}");
}

/// Running to its end isn't enough: it may write more where the stopped one ran on, as 11ty's does.
#[test]
fn what_a_callback_sets_only_after_a_stopped_one_ran_on_is_withheld() {
    if !has_node() {
        return;
    }
    for (set, read) in [
        ("p.k = 1", "p.k"),
        ("p.data.k = 1", "p.data.k"),
        (
            "p.data.origin.data.settings.iso.more = 1",
            "p.data.origin.data.settings.iso.more",
        ),
        ("p['k' + ''] = 1", "p.k"),
    ] {
        let z = format!("{{% for p in collections.post %}}[{{{{ {read} }}}}]{{% endfor %}}");
        let (page, out) = built_after_a_stopped_callback(
            &format!(
                r#"c.addCollection("isos", (api) => {{
    for (const p of api.getFilteredByGlob("src/p/*.md")) {{
      p.data.origin.data.settings.iso.number = 2;
      if (flag) {set};
    }}
    return [];
  }});"#
            ),
            &[("z.njk", &z)],
        );
        assert_eq!(page("z"), None, "{set}: {out}");
        assert!(page("y").is_some(), "{set}: {out}");
    }
}

/// brrrty#1615: which page a callback writes to, and where in its data, may follow what a stopped one
/// before it found. The call that learns what it writes finds that in one order, 11ty in another.
#[test]
fn a_write_that_follows_what_a_stopped_callback_found_is_withheld_on_every_page() {
    if !has_node() {
        return;
    }
    // Whichever of the two is written to here, 11ty may write to the other.
    const ISO: &str = "data.origin.data.settings.iso";
    for (set, read) in [
        ("p.k = 1".to_string(), "k".to_string()),
        ("p.data.k = 1".to_string(), "data.k".to_string()),
        (format!("p.{ISO}.k = 1"), format!("{ISO}.k")),
        // Elsewhere in the value, on the other page.
        (
            "p.data.origin.data[p.url === '/p/one/' ? 'settings' : 'other'].k = 1".to_string(),
            "data.origin.data.other.k".to_string(),
        ),
        (
            "(p.url === '/p/one/' ? p.data.origin.data.settings : p.data.origin.data.list[0]).k = 1".to_string(),
            "data.origin.data.list[0].k".to_string(),
        ),
        // The object it is set in is made on the page that has none, or nothing there.
        (
            "(p.data.origin.data.settings.none ??= {}).k = 1".to_string(),
            "data.origin.data.settings.none.k".to_string(),
        ),
        (
            "(p.data.origin.data.settings.more ??= {}).k = 1".to_string(),
            "data.origin.data.settings.more.k".to_string(),
        ),
    ] {
        for one in ["/p/one/", "/p/two/"] {
            let z = format!(
                "{{% for p in collections.post %}}{{% if p.url == '{one}' %}}[{{{{ p.{read} }}}}]{{% endif %}}{{% endfor %}}"
            );
            let beside = format!("{{% for p in collections.post %}}[{{{{ p.{ISO}.slug }}}}]{{% endfor %}}");
            let (page, out) = built_after_a_stopped_callback(
                &format!(
                    r#"c.addCollection("isos", (api) => {{
    const p = api.getFilteredByGlob("src/p/*.md").find((p) => p.url === (first ?? "/p/one/"));
    {set};
    p.fn = () => 1;
    return [];
  }});"#
                ),
                &[
                    ("z.njk", &z),
                    ("b.njk", &beside),
                    (
                        "_data/eleventyComputed.js",
                        "module.exports = { origin: (data) => data.page.inputPath.includes(\"/p/\")
  ? ({ data: { settings: { iso: { slug: \"iso-100\" }, ...(data.page.inputPath.includes(\"one\") ? { more: {}, none: {} } : { none: null }) }, other: { b: 1 }, list: [{ a: 1 }], title: \"T\" } })
  : null };\n",
                    ),
                ],
            );
            assert_eq!(page("z"), None, "{set}, on {one}: {out}");
            // Where the function may make an object, all of the value is withheld.
            if set.contains("??=") {
                continue;
            }
            assert_eq!(page("b").as_deref(), Some("[iso-100][iso-100]"), "{set}: {out}");
        }
    }
}

/// Nothing can be set inside a value that isn't there, but the callback may make one first: then all of
/// the key is unknown, on a page that has none too.
#[test]
fn a_value_that_a_callback_may_make_after_a_stopped_one_is_withheld_where_there_is_none() {
    if !has_node() {
        return;
    }
    for make in [
        "(p.data.origin ??= {}).k = 1;",
        "p.data.origin ||= {}; p.data.origin.k = 1;",
        "if (!p.data.origin) p.data['origin'] = {}; p.data.origin.k = 1;",
    ] {
        let (page, out) = built_after_a_stopped_callback(
            &format!(
                r#"const mark = (p) => {{ {make} }};
  c.addCollection("isos", (api) => {{
    mark(api.getFilteredByGlob("src/p/*.md").find((p) => p.url === (first ?? "/p/one/")));
    return [() => 1];
  }});"#
            ),
            &[
                (
                    "_data/eleventyComputed.js",
                    "module.exports = { origin: (data) => data.page.inputPath.includes(\"one\") ? { a: 1 } : null };\n",
                ),
                ("_includes/post.njk", "x"),
                (
                    "z.njk",
                    "{% for p in collections.post %}{% if p.url == '/p/two/' %}[{{ p.data.origin.k }}]{% endif %}{% endfor %}",
                ),
            ],
        );
        assert_eq!(page("z"), None, "{make}: {out}");
        assert!(page("y").is_some(), "{make}: {out}");
    }
}
