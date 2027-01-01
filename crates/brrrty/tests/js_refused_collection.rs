//! A config collection whose result follows an order 11ty takes from file-read timing is refused.
//! That stops the pages that read it, not a build where nothing does.

use std::fs;
use std::process::{Command, Output};

#[path = "support/node_version.rs"]
mod node_version;

fn has_node() -> bool {
    let ok = Command::new("node").arg("--version").output().is_ok();
    if !ok {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node");
        eprintln!("skipped: no node on PATH");
    }
    ok
}

/// The refusal, as `build` and `doctor` print it.
const REFUSED: &str = "getAll() gives pages in the order 11ty added them";

/// A callback whose list follows the order the pages were added in.
const LISTS: &str = "(api) => api.getAll().filter((item) => item.url && item.url !== false)";

/// A callback whose list Brrrty can't give in any order: it isn't known to do nothing else.
const UNPROVEN: &str = "(api) => api.getAll().map((item) => item)";

/// A site whose add order isn't known (two JavaScript data files cover different templates), with
/// the collection `listed` made by `callback`, `config` run before it is added, and `files`.
fn site(callback: &str, config: &str, files: &[(&str, &str)]) -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    let text = format!(
        "import util from 'node:util';\nimport sloppy from './sloppy.cjs';\nexport default function (c) {{\n  {config}\n  c.addCollection('listed', {callback});\n  return {{ dir: {{ input: 'src' }} }};\n}}\n"
    );
    let base = [
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        ("eleventy.config.mjs", text.as_str()),
        // As a CommonJS dependency may: `this` is the global object only where the file isn't
        // strict code, so calling it sends a build that froze the data back.
        (
            "sloppy.cjs",
            "function self() { return typeof this.setTimeout; }\nmodule.exports = () => { try { return self(); } catch (e) { return 'strict'; } };\n",
        ),
        ("src/a/a.11tydata.js", "module.exports = { from: 'a' };\n"),
        ("src/b/b.11tydata.js", "module.exports = { from: 'b' };\n"),
        ("src/a/one.njk", "---\ndate: 2024-01-01\n---\none"),
        ("src/b/two.njk", "---\ndate: 2024-01-02\n---\ntwo"),
        ("src/index.njk", "---\ndate: 2024-01-03\n---\nindex"),
    ];
    for (rel, body) in base.iter().chain(files) {
        let p = t.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }
    t
}

fn brrrty(t: &tempfile::TempDir, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .args(args)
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

/// Build and doctor both say the site has an error that names the refused collection.
fn assert_error(t: &tempfile::TempDir, what: &str) {
    let build = brrrty(t, &["build"]);
    let out = text(&build);
    assert!(!build.status.success(), "{what}: {out}");
    assert!(out.contains("`listed` failed"), "{what}: {out}");
    assert!(!out.contains(" 0 errors"), "{what}: {out}");
    let doctor = brrrty(t, &["doctor"]);
    assert!(!doctor.status.success(), "{what}: {}", text(&doctor));
}

#[test]
fn a_refused_collection_no_page_reads_is_a_warning() {
    if !has_node() {
        return;
    }
    for config in ["", "c.on('beforeBuild', () => { sloppy(); });"] {
        // JavaScript may be handed them all, as long as it doesn't look for this one.
        let config = format!("{config} c.addFilter('count', (list) => list.length);");
        let count = [
            ("src/count.njk", "{{ collections.all | count }}"),
            (
                "src/js.11ty.cjs",
                "module.exports = (data) => String(Object.hasOwn(data.collections, 'all'));",
            ),
            (
                "src/computed.njk",
                "---js\n{ eleventyComputed: { n: (data) => data.page.fileSlug } }\n---\n{{ n }}",
            ),
        ];
        let t = site(LISTS, &config, &count);
        let build = brrrty(&t, &["build"]);
        let out = text(&build);
        assert!(build.status.success(), "{config}: {out}");
        assert!(out.contains(REFUSED), "{config}: {out}");
        assert!(out.contains("0 errors, 1 warning"), "{config}: {out}");
        for (page, body) in [
            ("a/one", "one"),
            ("b/two", "two"),
            ("", "index"),
            ("count", "6"),
            ("js", "true"),
            ("computed", "computed"),
        ] {
            let file = t.path().join("_site").join(page).join("index.html");
            assert_eq!(fs::read_to_string(file).unwrap(), body, "{config}: {out}");
        }

        let doctor = brrrty(&t, &["doctor", "--json"]);
        let out = text(&doctor);
        assert!(doctor.status.success(), "{config}: {out}");
        let json: serde_json::Value = serde_json::from_slice(&doctor.stdout).expect("json");
        assert_eq!(json["builds"], true, "{config}: {out}");
        assert_eq!(json["blockers"], 0, "{config}: {out}");
        let notes = json["notes"].as_array().unwrap();
        assert!(
            notes
                .iter()
                .any(|n| n["severity"] == "warning"
                    && n["message"].as_str().unwrap().contains(REFUSED)),
            "{config}: {out}"
        );
    }
}

#[test]
fn a_page_that_reads_a_refused_collection_is_an_error() {
    if !has_node() {
        return;
    }
    let config = "c.addFilter('count', (all) => all.listed ? all.listed.length : 'none');\n  c.addFilter('own', function () { return this.ctx.collections.listed ? 'some' : 'none'; });\n  c.addShortcode('mine', function () { return this.ctx.collections.listed ? 'some' : 'none'; });\n  c.addFilter('has', (all) => all.hasOwnProperty('listed'));";
    for (what, files) in [
        (
            "a loop",
            vec![(
                "src/r.njk",
                "{% for p in collections.listed %}{{ p.url }}{% endfor %}",
            )],
        ),
        (
            "a test",
            vec![("src/r.njk", "{% if collections.listed %}some{% endif %}")],
        ),
        (
            "Liquid",
            vec![("src/r.liquid", "{{ collections.listed.size }}")],
        ),
        (
            "a filter given every collection",
            vec![("src/r.njk", "{{ collections | count }}")],
        ),
        ("a filter's context", vec![("src/r.njk", "{{ 'x' | own }}")]),
        ("a shortcode's context", vec![("src/r.njk", "{% mine %}")]),
        (
            "a JavaScript template",
            vec![(
                "src/r.11ty.cjs",
                "module.exports = (data) => String(data.collections.listed);",
            )],
        ),
        (
            "whether it is there",
            vec![(
                "src/r.11ty.cjs",
                "module.exports = (data) => String(Object.hasOwn(data.collections, 'listed'));",
            )],
        ),
        (
            "whether it is there, in a filter",
            vec![("src/r.njk", "{{ collections | has }}")],
        ),
        (
            "its descriptor",
            vec![(
                "src/r.11ty.cjs",
                "module.exports = (data) => typeof Object.getOwnPropertyDescriptor(data.collections, 'listed');",
            )],
        ),
        (
            "a layout",
            vec![
                (
                    "src/_includes/l.njk",
                    "{{ collections.listed | length }}{{ content | safe }}",
                ),
                ("src/r.njk", "---\nlayout: l.njk\n---\nr"),
            ],
        ),
        (
            "computed data",
            vec![
                (
                    "src/r.11tydata.js",
                    "module.exports = { eleventyComputed: { n: (data) => String(data.collections.listed) } };",
                ),
                ("src/r.njk", "{{ n }}"),
            ],
        ),
        (
            "pagination",
            vec![(
                "src/r.njk",
                "---\npagination:\n  data: collections.listed\n  size: 1\npermalink: \"r/{{ pagination.pageNumber }}/\"\n---\nr",
            )],
        ),
    ] {
        let t = site(UNPROVEN, config, &files);
        assert_error(&t, what);
        assert!(!t.path().join("_site/r/index.html").exists(), "{what}");
    }
}

/// Three sets of data files, so more than two orders, with `eleventyNavigation`-like data.
fn menu(callback: &str, config: &str, files: &[(&str, &str)]) -> tempfile::TempDir {
    let base = [
        ("src/c/c.11tydata.js", "module.exports = { from: 'c' };\n"),
        (
            "src/a/one.njk",
            "---\ndate: 2024-01-01\nnav: { in: main, at: 2 }\n---\none",
        ),
        (
            "src/b/two.njk",
            "---\ndate: 2024-01-02\nnav: { in: main, at: 3 }\n---\ntwo",
        ),
        (
            "src/c/three.njk",
            "---\ndate: 2024-01-03\nnav: { in: main, at: 1 }\n---\nthree",
        ),
        (
            "src/c/four.njk",
            "---\ndate: 2024-01-04\nnav: { in: main, at: 1 }\n---\nfour",
        ),
    ];
    let config = format!(
        "const site = {{ menu: 'main' }};\n  c.addFilter('byAt', (list) => [...list].sort((x, y) => x.data.nav.at - y.data.nav.at));\n  c.addFilter('byUrl', (list) => [...list].sort((x, y) => (x.url < y.url ? -1 : 1)));\n  {config}"
    );
    site(callback, &config, &[&base, files].concat())
}

/// The pages of the menu `main`, as sites write it: the name comes from the config.
const MENU: &str = "(api) => api.getAll().filter((item) => { return item.data.nav && item.data.nav.in === site.menu; })";

fn written(t: &tempfile::TempDir, rel: &str) -> Option<String> {
    fs::read_to_string(t.path().join("_site").join(rel)).ok()
}

#[test]
fn a_page_that_does_not_show_the_order_of_a_refused_collection_is_written() {
    if !has_node() {
        return;
    }
    let sorted = "{% for p in collections.listed | byAt %}{{ p.url }} {% endfor %}";
    // `three` and `four` are tied, in one set of data files: file order, as 11ty 3.1.8 gives them.
    let by_at = "/c/four/ /c/three/ /a/one/ /b/two/ ";
    let paths = "(api) => api.getAll().filter((item) => { const url = item.url || ''; const out = item.data.draft === true || url.startsWith('/x'); return url.endsWith('/') && !out && item.data.nav; })";
    let cases = [
        (
            "a filter that sorts",
            MENU,
            vec![("src/r.njk", sorted)],
            by_at,
        ),
        (
            "another way to pick the pages",
            paths,
            vec![("src/r.njk", sorted)],
            by_at,
        ),
        (
            "a layout",
            MENU,
            vec![
                (
                    "src/_includes/l.njk",
                    "{% for p in collections.listed | byAt %}{{ p.url }} {% endfor %}{{ content | safe }}",
                ),
                ("src/r.njk", "---\nlayout: l.njk\n---\n"),
            ],
            by_at,
        ),
        (
            "Liquid",
            MENU,
            vec![("src/r.liquid", "{{ collections.listed.size }}")],
            "4",
        ),
        (
            // The pages of `c` are of one language, so 11ty 3.1.8 never parts them.
            "where one set ends and the next begins",
            MENU,
            vec![(
                "src/r.njk",
                "{% for p in collections.listed %}{% if not loop.last and p.data.from != collections.listed[loop.index].data.from %}|{% endif %}{% endfor %}",
            )],
            "||",
        ),
        (
            "a JavaScript template",
            MENU,
            vec![(
                "src/r.11ty.cjs",
                "module.exports = (data) => data.collections.listed.map((p) => p.url).sort().join();",
            )],
            "/a/one/,/b/two/,/c/four/,/c/three/",
        ),
        (
            "two refused collections",
            MENU,
            vec![(
                "src/r.njk",
                "{% for p in collections.listed | byAt %}{{ p.url }} {% endfor %}{{ collections.every | byUrl | length }}",
            )],
            "/c/four/ /c/three/ /a/one/ /b/two/ 5",
        ),
    ];
    std::thread::scope(|s| {
        for part in cases.chunks(2) {
            s.spawn(move || {
                for (what, callback, files, want) in part {
                    let every = "c.addCollection('every', (api) => api.getAll().filter((p) => p.data.page && p.fileSlug !== 'r'));";
                    let t = menu(callback, every, files);
                    let build = brrrty(&t, &["build"]);
                    let out = text(&build);
                    assert_eq!(
                        written(&t, "r/index.html").as_deref().map(str::trim),
                        Some(want.trim()),
                        "{what}: {out}"
                    );
                    assert!(build.status.success(), "{what}: {out}");
                    let doctor = brrrty(&t, &["doctor"]);
                    assert!(doctor.status.success(), "{what}: {}", text(&doctor));
                }
            });
        }
    });
}

#[test]
fn only_the_page_that_shows_the_order_of_a_refused_collection_is_refused() {
    if !has_node() {
        return;
    }
    let sorted = (
        "src/sorted.njk",
        "{% for p in collections.listed | byAt %}{{ p.url }} {% endfor %}",
    );
    let cases = [
        // In the order it is given.
        "{% for p in collections.listed %}{{ p.url }} {% endfor %}",
        // Which page is first, and which is last.
        "{{ collections.listed[0].url }}",
        "{{ (collections.listed | last).url }}",
        // The set that comes first in two opposite orders of three isn't the same, but which of
        // two values is seen first can be.
        "{% set seen = '' %}{% for p in collections.listed %}{% if not seen %}{% set seen = 'x' if p.data.from != 'b' else 'y' %}{% endif %}{% endfor %}{{ seen }}",
        // A sort that leaves ties between sets.
        "{% for p in collections.listed | tied %}{{ p.url }} {% endfor %}",
    ];
    std::thread::scope(|s| {
        for part in cases.chunks(2) {
            s.spawn(move || {
                for body in part {
                    let tied = "c.addFilter('tied', (list) => [...list].sort((x, y) => (x.data.nav.at > 1) - (y.data.nav.at > 1)));";
                    let t = menu(MENU, tied, &[sorted, ("src/r.njk", body)]);
                    let build = brrrty(&t, &["build"]);
                    let out = text(&build);
                    assert_eq!(written(&t, "r/index.html"), None, "{body}: {out}");
                    assert!(!build.status.success(), "{body}: {out}");
                    assert!(
                        out.contains("this page reads `collections.listed`") && out.contains(REFUSED),
                        "{body}: {out}"
                    );
                    assert_eq!(
                        written(&t, "sorted/index.html").as_deref(),
                        Some("/c/four/ /c/three/ /a/one/ /b/two/ "),
                        "{body}: {out}"
                    );
                }
            });
        }
    });
}

/// What a page can tell of a refused collection without its order is what 11ty gives.
#[test]
fn a_page_that_asks_only_what_no_order_changes_is_written() {
    if !has_node() {
        return;
    }
    let config = "c.addFilter('count', (all) => all.listed ? all.listed.length : 'none');\n  c.addFilter('own', function () { return this.ctx.collections.listed ? 'some' : 'none'; });\n  c.addShortcode('mine', function () { return this.ctx.collections.listed ? 'some' : 'none'; });\n  c.addFilter('has', (all) => all.hasOwnProperty('listed'));\n  c.addCollection('second', (api) => api.getAll().filter((p) => p.data.from));";
    let js = |look: &str| {
        (
            "src/r.11ty.cjs",
            format!(
                "module.exports = (data) => {{ const all = data.collections; return String({look}); }};"
            ),
        )
    };
    let njk = |body: &str| ("src/r.njk", body.to_string());
    let shows = "c.addFilter('push', (list) => list.push(1));";
    let cases = [
        (
            njk("{% if collections.listed %}some{% endif %}"),
            Some("some"),
        ),
        (njk("{{ collections | count }}"), Some("4")),
        (njk("{{ 'x' | own }}"), Some("some")),
        (njk("{% mine %}"), Some("some")),
        (njk("{{ collections | has }}"), Some("true")),
        (js("Object.hasOwn(all, 'listed')"), Some("true")),
        (js("'listed' in all"), Some("true")),
        (
            js("typeof Object.getOwnPropertyDescriptor(all, 'listed')"),
            Some("object"),
        ),
        (js("Object.keys(all).sort()"), Some("all,listed,second")),
        // The second is asked for only once the first is there.
        (js("all.listed.length + all.second.length"), Some("6")),
        // These show an order: of the names, and of the pages.
        (js("Object.keys({ ...all })"), None),
        (js("all.listed.length + all.second[0].url"), None),
        // In 11ty the change stays for the pages after it.
        (njk("{{ collections.listed | push }}"), None),
    ];
    std::thread::scope(|s| {
        for part in cases.chunks(4) {
            s.spawn(move || {
                for ((rel, body), want) in part {
                    let t = site(
                        LISTS,
                        &format!("{config}\n  {shows}"),
                        &[(*rel, body.as_str())],
                    );
                    let build = brrrty(&t, &["build"]);
                    let out = text(&build);
                    assert_eq!(
                        written(&t, "r/index.html").as_deref(),
                        *want,
                        "{body}: {out}"
                    );
                    assert_eq!(build.status.success(), want.is_some(), "{body}: {out}");
                }
            });
        }
    });
}

/// The renders that are only compared reuse what a call gave. That changes nothing a page shows.
#[test]
fn functions_of_a_page_tried_in_every_order_give_what_11ty_gives() {
    if !has_node() {
        return;
    }
    let filters = "c.addFilter('copy', (list) => [...list]);\n  c.addFilter('inPlace', (list) => list.sort((x, y) => x.data.nav.at - y.data.nav.at));\n  c.addFilter('others', function (list) { return list.filter((p) => p.url !== this.page.url).length; });\n  c.addFilter('texts', (list) => list.map((p) => p.templateContent.trim()).sort().join());\n  c.addFilter('upTo', (list, at) => list.filter((p) => p.data.nav.at <= at).length);\n  c.addFilter('named', function (list) { return this.ctx.title + list.length; });";
    let page = |title: &str, at: u8| {
        format!(
            "---\nlayout: l.njk\ntitle: {title}\nat: {at}\nnav: {{ in: main, at: {at} }}\n---\n{title}"
        )
    };
    let (one, two, r) = (page("one", 2), page("two", 3), page("r", 1));
    let layout = "{% for p in collections.listed | copy | inPlace %}{{ p.data.nav.at }}{% endfor %} {{ collections.listed | others }} {{ collections.listed | upTo(at) }} {{ collections.listed | named }}";
    let files = [
        ("src/_includes/l.njk", layout),
        ("src/a/one.njk", one.as_str()),
        ("src/b/two.njk", two.as_str()),
        ("src/r.njk", r.as_str()),
        ("src/texts.njk", "{{ collections.listed | texts }}"),
    ];
    let t = menu(MENU, filters, &files);
    let build = brrrty(&t, &["build"]);
    let out = text(&build);
    assert!(build.status.success(), "{out}");
    for (page, want) in [
        ("a/one", "11123 4 4 one5"),
        ("b/two", "11123 4 5 two5"),
        ("r", "11123 4 3 r5"),
    ] {
        assert_eq!(
            written(&t, &format!("{page}/index.html")).as_deref(),
            Some(want),
            "{page}: {out}"
        );
    }
    assert_eq!(
        written(&t, "texts/index.html").as_deref(),
        Some("four,one,r,three,two"),
        "{out}"
    );

    // One that counts its calls gives each page something else, in 11ty too.
    let counts = "let n = 0; c.addFilter('count', (list) => list.length + ++n);";
    let body = "{{ collections.listed | count }}";
    let t = menu(MENU, counts, &[("src/r.njk", body), ("src/s.njk", body)]);
    let build = brrrty(&t, &["build"]);
    assert!(!build.status.success(), "{}", text(&build));
}

/// nanoid takes its ids from a pool of random bytes it keeps between calls. That made every id
/// follow the order of the calls, and a site that uses one had its pages rendered one at a time, where
/// none is tried in several orders.
#[test]
fn a_site_that_uses_nanoid_has_its_pages_tried() {
    if !has_node() {
        return;
    }
    if node_version::older_than(22, 3, "the config calls `process.getBuiltinModule`") {
        return;
    }
    let (v3, v3_abc, v5, v5_abc) = (
        include_str!("data/nanoid-3.3.11/index.cjs"),
        include_str!("data/nanoid-3.3.11/url-alphabet/index.cjs"),
        include_str!("data/nanoid-5.1.6/index.js"),
        include_str!("data/nanoid-5.1.6/url-alphabet/index.js"),
    );
    let (late, late_abc) = (
        include_str!("data/nanoid-3.3.20/index.cjs"),
        include_str!("data/nanoid-3.3.20/url-alphabet/index.cjs"),
    );
    let load = "const { nanoid, random } = createRequire(import.meta.url)('nanoid');\n  c.addNunjucksGlobal('id', () => nanoid());\n  c.addNunjucksGlobal('two', () => { const a = random(4); const was = a.join(); const b = random(4); return a.join() === was && a.join() !== b.join() ? 'apart' : 'shared'; });";
    let config =
        format!("const {{ createRequire }} = process.getBuiltinModule('module');\n  {load}");
    std::thread::scope(|s| {
        for (version, package, main, body, abc_file, abc) in [
            (
                "3.3.11",
                r#"{"name":"nanoid","main":"index.cjs"}"#,
                "node_modules/nanoid/index.cjs",
                v3,
                "node_modules/nanoid/url-alphabet/index.cjs",
                v3_abc,
            ),
            // The pool is filled in a `try`.
            (
                "3.3.20",
                r#"{"name":"nanoid","main":"index.cjs"}"#,
                "node_modules/nanoid/index.cjs",
                late,
                "node_modules/nanoid/url-alphabet/index.cjs",
                late_abc,
            ),
            (
                "5.1.6",
                r#"{"name":"nanoid","type":"module","main":"index.js"}"#,
                "node_modules/nanoid/index.js",
                v5,
                "node_modules/nanoid/url-alphabet/index.js",
                v5_abc,
            ),
        ] {
            let config = &config;
            s.spawn(move || {
                let t = menu(
                    MENU,
                    config,
                    &[
                        ("node_modules/nanoid/package.json", package),
                        (main, body),
                        (abc_file, abc),
                        (
                            "src/r.njk",
                            "{% for p in collections.listed | byAt %}{{ p.url }} {% endfor %}",
                        ),
                        ("src/id.njk", "{{ id() }} {{ id() }} {{ two() }}"),
                        ("src/id2.njk", "{{ id() }}"),
                    ],
                );
                let build = brrrty(&t, &["build"]);
                let out = text(&build);
                assert!(build.status.success(), "{version}: {out}");
                assert_eq!(
                    written(&t, "r/index.html").as_deref().map(str::trim),
                    Some("/c/four/ /c/three/ /a/one/ /b/two/"),
                    "{version}: {out}"
                );
                let ids = written(&t, "id/index.html").unwrap();
                let ids: Vec<&str> = ids.split(' ').collect();
                assert!(
                    ids[0].len() == 21 && ids[1].len() == 21 && ids[0] != ids[1],
                    "{version}: {ids:?}"
                );
                assert_eq!(ids[2], "apart", "{version}");
            });
        }
    });
}

/// A random id differs in every render of a page, whatever the order is.
#[test]
fn a_random_id_beside_a_menu_is_not_taken_for_the_order() {
    if !has_node() {
        return;
    }
    if node_version::older_than(22, 3, "the config calls `process.getBuiltinModule`") {
        return;
    }
    let ids = "c.addNunjucksGlobal('id', () => Math.random().toString(36).slice(2));\n  c.addFilter('uuid', (x) => x + process.getBuiltinModule('crypto').randomUUID());\n  c.addFilter('pick', (list) => list[Math.floor(Math.random() * 0.99)].url);";
    let menu_of = "{% for p in collections.listed | byAt %}{{ p.url }} {% endfor %}";
    let nunjucks = format!("{menu_of}{{{{ id() }}}} {{{{ id() }}}} {{{{ 'u' | uuid }}}}");
    let t = menu(MENU, ids, &[("src/r.njk", nunjucks.as_str())]);
    let build = brrrty(&t, &["build"]);
    let out = text(&build);
    assert!(build.status.success(), "{out}");
    let page = written(&t, "r/index.html").unwrap();
    let parts: Vec<&str> = page.split(' ').collect();
    assert_eq!(
        parts[..4],
        ["/c/four/", "/c/three/", "/a/one/", "/b/two/"],
        "{page}"
    );
    assert!(parts[4] != parts[5] && parts[6].len() == 37, "{page}");

    let js = "module.exports = (data) => data.collections.listed.map((p) => p.url).sort().join() + ' ' + Math.random();";
    let t = menu(MENU, ids, &[("src/js.11ty.cjs", js)]);
    let build = brrrty(&t, &["build"]);
    assert!(build.status.success(), "{}", text(&build));
    assert!(
        written(&t, "js/index.html")
            .unwrap()
            .starts_with("/a/one/,/b/two/,/c/four/,/c/three/ 0.")
    );

    // The id is random, and the page beside it still shows the order.
    let t = menu(
        MENU,
        ids,
        &[("src/r.njk", "{{ collections.listed | pick }} {{ id() }}")],
    );
    let build = brrrty(&t, &["build"]);
    assert!(!build.status.success(), "{}", text(&build));
    assert_eq!(written(&t, "r/index.html"), None);
}

/// A function that isn't proven to keep nothing is called again in every try. A page that calls many
/// would take minutes on a large site, so it stays refused.
#[test]
fn a_page_that_takes_too_many_calls_to_try_stays_refused() {
    if !has_node() {
        return;
    }
    // `note` is given the list and may keep it, so the calls after it are made in every order.
    let config = "let notes = 0; c.addFilter('note', (list) => { notes++; return ''; }); c.addFilter('say', function (n) { return this.ctx.title + n; });";
    let page = |calls: usize| {
        format!(
            "---\ntitle: t\n---\n{{{{ collections.listed | note }}}}{{% for p in collections.listed | byAt %}}{{{{ p.url }}}}{{% endfor %}}{{% for i in range(0, {calls}) %}}{{{{ i | say }}}}{{% endfor %}}"
        )
    };
    let (few, many) = (page(100), page(6000));
    let t = menu(
        MENU,
        config,
        &[
            ("src/few.njk", few.as_str()),
            ("src/many.njk", many.as_str()),
        ],
    );
    let build = brrrty(&t, &["build"]);
    let out = text(&build);
    assert!(!build.status.success(), "{out}");
    assert!(written(&t, "few/index.html").is_some(), "{out}");
    assert_eq!(written(&t, "many/index.html"), None, "{out}");
    assert!(
        out.contains("src/many.njk: this page reads `collections.listed`"),
        "{out}"
    );
}

/// What one function keeps of the list, another may show, with the same arguments whatever the
/// order is: that answer can't be taken from the render before.
#[test]
fn a_page_that_shows_the_order_through_what_a_function_keeps_is_refused() {
    if !has_node() {
        return;
    }
    let body = "{{ collections.listed | keep }}{{ 1 | kept }}";
    let cases = [
        (
            "a variable",
            "let last; c.addFilter('keep', (list) => { last = list[0].url; return ''; }); c.addFilter('kept', (x) => last);",
        ),
        (
            "a list, by what is read of it later",
            "const all = []; c.addFilter('keep', (list) => { all[0] = list; return ''; }); c.addFilter('kept', function (x) { return all[0].map((p) => p.url).join() + this.page.url; });",
        ),
        (
            "an object with methods",
            "const m = new Map(); c.addFilter('keep', (list) => { m.set('at', list.at(-1).url); return ''; }); c.addFilter('kept', (x) => m.get('at'));",
        ),
        (
            "a property of a function",
            "const keep = (list) => { keep.last = list[0].url; return ''; }; c.addFilter('keep', keep); c.addFilter('kept', (x) => keep.last);",
        ),
    ];
    std::thread::scope(|s| {
        for (what, filters) in cases {
            s.spawn(move || {
                let t = menu(MENU, filters, &[("src/r.njk", body), ("src/s.njk", body)]);
                let build = brrrty(&t, &["build"]);
                let out = text(&build);
                assert!(!build.status.success(), "{what}: {out}");
                assert_eq!(written(&t, "r/index.html"), None, "{what}: {out}");
            });
        }
    });
}

/// A menu in a layout is made once in each order, not once for each page as well: that took
/// minutes on a site with 400 pages.
#[test]
fn pages_tried_in_every_order_make_few_calls() {
    if !has_node() {
        return;
    }
    let pages: Vec<(String, String)> = (0..40)
        .map(|n| {
            (
                format!("src/a/p{n}.njk"),
                format!(
                    "---\nlayout: l.njk\ndate: 2024-02-01\nnav: {{ in: main, at: {n} }}\n---\n"
                ),
            )
        })
        .collect();
    let mut files: Vec<(&str, &str)> = pages.iter().map(|(a, b)| (&**a, &**b)).collect();
    files.push((
        "src/_includes/l.njk",
        "{{ collections.listed | same | tree }}",
    ));
    let filters = "c.addFilter('same', function (list) { return list.filter((p) => p.fileSlug !== this.page.lang); });\n  c.addFilter('tree', (list) => list.map((p) => p.url).sort().join());";
    let t = menu(MENU, filters, &files);
    let (out, calls) = traced(&t);
    // Two for each page, and one for each order: threads that ask the same at once wait for the one
    // that asked first. With no reuse it is two for each page in each order, 800.
    assert!((80..=120).contains(&calls), "{calls} calls: {out}");
}

/// What one page's filter returns doesn't say whether the calls of other filters can be reused. A
/// class instance in it did, for the filters first tried after it: `doctor` then said another number
/// of pages would build from run to run.
#[test]
fn an_instance_a_filter_returns_does_not_stop_other_filters_being_reused() {
    if !has_node() {
        return;
    }
    let pages: Vec<(String, String)> = (0..40)
        .map(|n| {
            (
                format!("src/a/p{n}.njk"),
                format!(
                    "---\nlayout: l.njk\ndate: 2024-02-01\nnav: {{ in: main, at: {n} }}\n---\n"
                ),
            )
        })
        .collect();
    let mut files: Vec<(&str, &str)> = pages.iter().map(|(a, b)| (&**a, &**b)).collect();
    // The instance is returned before `same` is first asked about.
    files.push((
        "src/_includes/l.njk",
        "{% set made = 1 | boxed %}{{ collections.listed | same | tree }}",
    ));
    let filters = "class Box { constructor(n) { this.n = n; } }\n  c.addFilter('boxed', (n) => [new Box(n)]);\n  c.addFilter('same', function (list) { return list.filter((p) => p.fileSlug !== this.page.lang); });\n  c.addFilter('tree', (list) => list.map((p) => p.url).sort().join());";
    let t = menu(MENU, filters, &files);
    let (out, calls) = traced(&t);
    assert!(written(&t, "a/p3/index.html").is_some(), "{out}");
    // All the calls together: 80 of `boxed`, which may keep something, and about 100 of the two
    // that are reused. Without that it is over 1,400.
    assert!((150..=220).contains(&calls), "{calls} calls: {out}");
}

/// Build with the trace on: what it printed, and the most calls it counted for one function.
fn traced(t: &tempfile::TempDir) -> (String, usize) {
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .arg("build")
        .env_remove("BRRRTY_NODE")
        .env("BRRRTY_JS_TRACE", "1")
        .env("RAYON_NUM_THREADS", "8")
        .output()
        .expect("run brrrty");
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    let calls = out
        .lines()
        .filter_map(|l| l.split(" times for ").nth(1)?.strip_suffix(" calls"))
        .filter_map(|n| n.parse::<usize>().ok())
        .max()
        .unwrap_or_else(|| panic!("no count of the calls: {out}"));
    (out, calls)
}

/// A layout calls many small functions that aren't known to keep nothing. As long as they are
/// called with what they were called with in the render that is kept, no order has reached them.
#[test]
fn small_functions_beside_a_menu_are_not_called_again_in_every_order() {
    if !has_node() {
        return;
    }
    let pages: Vec<(String, String)> = (0..20)
        .map(|n| {
            (
                format!("src/a/p{n}.njk"),
                format!("---\nlayout: l.njk\ntitle: t{n}\n---\n"),
            )
        })
        .collect();
    let mut files: Vec<(&str, &str)> = pages.iter().map(|(a, b)| (&**a, &**b)).collect();
    files.push((
        "src/_includes/l.njk",
        "{% for p in collections.listed | tree %}{{ p.url | loc }}{% endfor %}{% for i in range(0, 50) %}{{ i | say }}{% endfor %}",
    ));
    let filters = "let n = 0;\n  c.addFilter('tree', (list) => list.map((p) => ({ url: p.url })).sort((a, b) => (a.url < b.url ? -1 : 1)));\n  c.addFilter('loc', function (u) { n++; return (this.page.lang || '') + u; });\n  c.addFilter('say', function (i) { n++; return this.ctx.title + i; });";
    let t = menu(MENU, filters, &files);
    let (out, calls) = traced(&t);
    assert_eq!(
        written(&t, "a/p3/index.html").map(|p| p.contains("t349")),
        Some(true),
        "{out}"
    );
    // 54 for each page in the render that finds out what it reads, and in the one that is kept.
    // Made again in each order, it is over 5,000.
    assert!((1000..=2400).contains(&calls), "{calls} calls: {out}");
}

/// The functions of `eleventyComputed` are no code a page's own data runs: a filter that reads the
/// value one gave is known to keep nothing. Unless the page data holds that object elsewhere too.
#[test]
fn a_filter_that_reads_a_computed_value_is_not_called_again_in_every_order() {
    if !has_node() {
        return;
    }
    let calls = |config: &str, data: &str| {
        let pages: Vec<(String, String)> = (0..20)
            .map(|n| {
                (
                    format!("src/a/p{n}.njk"),
                    format!("---\nlayout: l.njk\ntitle: t{n}\n---\n"),
                )
            })
            .collect();
        let mut files: Vec<(&str, &str)> = pages.iter().map(|(a, b)| (&**a, &**b)).collect();
        files.push(("src/src.11tydata.js", data));
        files.push((
            "src/_includes/l.njk",
            "{% set all = collections.listed | byTongue %}{{ all.x }}{% for i in range(0, 50) %}{{ i | say }}{% endfor %}",
        ));
        let filters = "let n = 0;\n  c.addFilter('byTongue', (all) => { const out = {}; for (const p of all ?? []) if (p.data.tongue) out[p.data.tongue] = 'some'; return out; });\n  c.addFilter('say', function (i) { n++; return this.ctx.title + i; });";
        traced(&menu(MENU, &format!("{config}{filters}"), &files)).1
    };
    let (alone, global, elsewhere) = std::thread::scope(|s| {
        let alone = s.spawn(|| {
            calls(
                "",
                "module.exports = { eleventyComputed: { tongue: (data) => 'x' } };\n",
            )
        });
        // As 11ty's i18n plugin does for `page.lang`.
        let global = s.spawn(|| {
            calls(
                "c.addGlobalData('eleventyComputed.page.tongue', () => (data) => 'x');\n  ",
                "module.exports = { tongue: 'x' };\n",
            )
        });
        let elsewhere = s.spawn(|| {
            calls(
                "",
                "const own = Object.freeze({ tongue: (data) => 'x' });\nmodule.exports = { eleventyComputed: own, other: own };\n",
            )
        });
        (
            alone.join().unwrap(),
            global.join().unwrap(),
            elsewhere.join().unwrap(),
        )
    });
    assert!((1000..=2400).contains(&alone), "{alone} calls");
    assert!(
        (1000..=2400).contains(&global),
        "global data: {global} calls"
    );
    assert!(elsewhere > 4000, "{elsewhere} calls");
}

/// The published `eleventyNavigation` is known to keep nothing also where the build can't run the
/// site's files as strict code, and walks the data instead.
#[test]
fn a_menu_is_made_once_for_all_pages_where_the_data_is_walked() {
    if !has_node() {
        return;
    }
    if node_version::older_than(22, 15, "an older Node was never measured at this") {
        return;
    }
    let mut files: Vec<(String, String)> = (0..20)
        .map(|n| {
            (
                format!("src/a/p{n}.njk"),
                format!("---\nlayout: l.njk\ntitle: t{n}\n---\n"),
            )
        })
        .collect();
    for (set, order) in [("a", 2), ("b", 1), ("c", 3)] {
        files.push((
            format!("src/{set}/menu.njk"),
            format!("---\neleventyNavigation: {{ key: {set}, order: {order} }}\n---\n"),
        ));
    }
    let package = "node_modules/@11ty/eleventy-navigation";
    let own = include_str!("data/eleventy-navigation-1.0.5/eleventy-navigation.js");
    for (rel, body) in [
        (format!("{package}/eleventy-navigation.js"), own),
        (
            format!("{package}/package.json"),
            "{ \"name\": \"@11ty/eleventy-navigation\", \"version\": \"1.0.5\" }",
        ),
        (
            "node_modules/dependency-graph/index.js".to_string(),
            "exports.DepGraph = class {};\n",
        ),
        (
            "src/_includes/l.njk".to_string(),
            "{% for e in collections.listed | eleventyNavigation %}{{ e.key }}{% endfor %}{% for i in range(0, 50) %}{{ i | say }}{% endfor %}",
        ),
    ] {
        files.push((rel, body.to_string()));
    }
    let files: Vec<(&str, &str)> = files.iter().map(|(a, b)| (&**a, &**b)).collect();
    let config = "sloppy();\n  const nav = process.getBuiltinModule('node:module').createRequire(import.meta.url)('@11ty/eleventy-navigation/eleventy-navigation.js');\n  c.addFilter('eleventyNavigation', nav.findNavigationEntries);\n  let n = 0;\n  c.addFilter('say', function (i) { n++; return this.ctx.title + i; });";
    let t = menu(
        "(api) => api.getAll().filter((item) => item.data.eleventyNavigation)",
        config,
        &files,
    );
    let (out, calls) = traced(&t);
    assert!(out.contains("are walked after every call"), "{out}");
    let page = written(&t, "a/p3/index.html").unwrap_or_default();
    assert!(page.starts_with("bact30t31"), "{page}");
    assert!((1000..=2400).contains(&calls), "{calls} calls: {out}");
}

/// Which page is tried first changes from build to build, and what it called is there for the next
/// one. A page that needs the first half of that (`same`) and not the second mustn't be refused for
/// it, as pages at random were.
#[test]
fn a_page_is_written_whatever_another_page_called_before_it() {
    if !has_node() {
        return;
    }
    let config = "let n = 0; c.addFilter('same', (list) => list.filter((p) => p.url)); c.addFilter('tree', (list) => list.map((p) => p.url).sort().join()); c.addFilter('say', (i) => { n++; return i; });";
    let many = "{% for i in range(0, 6000) %}{{ i | say }}{% endfor %}";
    let whole = format!("{{{{ collections.listed | same | tree }}}}{many}");
    let t = menu(
        MENU,
        config,
        &[
            ("src/s.njk", "{{ collections.listed | same | length }}"),
            ("src/r.njk", whole.as_str()),
        ],
    );
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .arg("build")
        .env_remove("BRRRTY_NODE")
        .env("RAYON_NUM_THREADS", "1")
        .output()
        .expect("run brrrty");
    assert!(o.status.success(), "{}", text(&o));
    let page = written(&t, "r/index.html").unwrap_or_default();
    assert!(
        page.starts_with("/a/one/,/b/two/,/c/four/,/c/three/012"),
        "{}",
        page.chars().take(80).collect::<String>()
    );
}

/// The functions before the one that is given the order are called with the same arguments in every
/// order, and those after it too: what they give may still have changed.
#[test]
fn a_page_whose_functions_are_reached_by_the_order_midway_is_refused() {
    if !has_node() {
        return;
    }
    let cases = [
        (
            "kept after others were called the same",
            "let last = ''; c.addFilter('show', (x) => last);",
            "c.addFilter('keep', (list) => { last = list[0].url; return ''; });",
            "{{ 1 | show }}{{ collections.listed | keep }}{{ 1 | show }}",
        ),
        (
            "through the template's variables",
            "let last = ''; c.addFilter('show', (x) => last);",
            "c.addFilter('keep', function (x) { last = this.ctx.first; return ''; });",
            "{% set first = collections.listed[0].url %}{{ 1 | keep }}{{ 1 | show }}",
        ),
        (
            "through the variables, by a name that isn't in the text",
            "let last = ''; c.addFilter('show', (x) => last);",
            "c.addFilter('keep', function (x) { last = this.ctx[['fi', 'rst'].join('')]; return ''; });",
            "{% set first = collections.listed[0].url %}{{ 1 | keep }}{{ 1 | show }}",
        ),
        (
            "by a call that is only made in some orders",
            "let n = 0; c.addFilter('show', (x) => 'n' + n);",
            "c.addFilter('keep', (x) => { n = x; return ''; });",
            "{{ 0 | keep }}{% if collections.listed[0].url == '/a/one/' %}{{ 5 | keep }}{% endif %}{{ 1 | show }}",
        ),
    ];
    std::thread::scope(|s| {
        for (what, first, second, body) in cases {
            s.spawn(move || {
                let t = menu(MENU, &format!("{first} {second}"), &[("src/r.njk", body)]);
                let build = brrrty(&t, &["build"]);
                let out = text(&build);
                assert!(!build.status.success(), "{what}: {out}");
                assert_eq!(written(&t, "r/index.html"), None, "{what}: {out}");
            });
        }
    });
}

/// Each set of data files can come first, so there is a list for each: too many to try pages in.
#[test]
fn a_collection_with_too_many_orders_stays_refused() {
    if !has_node() {
        return;
    }
    let sets: Vec<(String, String)> = (0..300)
        .flat_map(|n| {
            [
                (
                    format!("src/s{n}/s{n}.11tydata.js"),
                    format!("module.exports = {{ from: {n} }};\n"),
                ),
                (format!("src/s{n}/p.njk"), "p".to_string()),
            ]
        })
        .collect();
    let mut files: Vec<(&str, &str)> = sets.iter().map(|(a, b)| (&**a, &**b)).collect();
    files.push(("src/r.njk", "{{ collections.listed | length }}"));
    let t = site(LISTS, "", &files);
    assert_error(&t, "300 sets");
    assert_eq!(written(&t, "r/index.html"), None);
}

/// `marked` uses a name from around it, so it is proven only once that pays (#1496), which goes by
/// how long calls take. A page tried in several orders counts each call of an unproven function
/// against its limit, so it has them proven at once, whatever they took (#1543).
#[test]
fn a_page_tried_in_several_orders_has_its_functions_proven_at_once() {
    if !has_node() {
        return;
    }
    let config = "const mark = '!'; c.addFilter('marked', (s) => s + mark); c.addFilter('size', (list) => list.length + mark);";
    // Enough pages that one may take 1000 calls in all of its tries.
    let names: Vec<String> = (0..246).map(|n| format!("src/p{n}.njk")).collect();
    let mut files: Vec<(&str, &str)> = names.iter().map(|n| (&**n, "p")).collect();
    // The call that is handed the list differs from one try to the next, so each try makes all the
    // calls after it that aren't known to keep nothing.
    files.push((
        "src/r.njk",
        "{{ collections.listed | size }}{% for i in range(0, 800) %}{{ i | marked }}{% endfor %}",
    ));
    let t = site(LISTS, config, &files);
    let build = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .arg("build")
        .env_remove("BRRRTY_NODE")
        // No proof would pay by itself.
        .env("BRRRTY_JS_PROOF_MS", "100000")
        .output()
        .expect("run brrrty");
    let out = text(&build);
    assert!(build.status.success(), "{out}");
    let marked: String = (0..800).map(|i| format!("{i}!")).collect();
    assert_eq!(written(&t, "r/index.html"), Some(format!("250!{marked}")));
}

#[test]
fn a_function_that_looks_for_a_refused_collection_is_an_error() {
    if !has_node() {
        return;
    }
    let config = "c.addFilter('shown', (all) => util.inspect(all, { depth: 0 }));";
    let js = |look: &str| {
        let body = format!(
            "const util = require('node:util');\nmodule.exports = (data) => {{ const all = data.collections; return String({look}); }};"
        );
        ("src/r.11ty.cjs", body)
    };
    let paginates = |look: &str| {
        let body = format!(
            "---js\n{{ pagination: {{ data: 'collections.all', size: 9, before: (list, data) => [String({look})] }} }}\n---\n{{{{ pagination.items }}}}"
        );
        ("src/r.njk", body)
    };
    let mut cases = vec![
        js("Object.hasOwn(all, 'listed')"),
        js("typeof Object.getOwnPropertyDescriptor(all, 'listed')"),
        js("all.propertyIsEnumerable('listed')"),
        js("'listed' in all"),
        js("Object.keys({ ...all })"),
        // The refusal is caught, and still counts.
        js("(() => { try { return Object.hasOwn(all, 'listed'); } catch { return 'no'; } })()"),
        // `util.inspect` looks behind a proxy, past its traps.
        js("util.inspect(all)"),
        js("util.inspect(all, { customInspect: false, depth: 0 })"),
        js("util.inspect(all, { showProxy: true, depth: 0 })"),
        js("util.inspect(data)"),
        ("src/r.njk", "{{ collections | shown }}".to_string()),
        (
            "src/r.njk",
            // Naming `all` makes it wait for the collections, as in 11ty.
            "---js\n{ eleventyComputed: { n: (data) => data.collections.all.length && Object.hasOwn(data.collections, 'listed') } }\n---\n{{ n }}".to_string(),
        ),
    ];
    // While the collections are made, a function gets an object with only the one its template paginates.
    cases.push(paginates("data.collections.listed"));
    cases.push(paginates("Object.hasOwn(data.collections, 'listed')"));
    cases.push(paginates("require('node:util').inspect(data.collections)"));
    std::thread::scope(|s| {
        for part in cases.chunks(4) {
            s.spawn(move || {
                for (rel, body) in part {
                    let t = site(UNPROVEN, config, &[(*rel, body.as_str())]);
                    assert_error(&t, body);
                    assert!(!t.path().join("_site/r/index.html").exists(), "{body}");
                }
            });
        }
    });
}

#[test]
fn a_refused_collection_named_as_every_object_answers_is_an_error() {
    if !has_node() {
        return;
    }
    let config = format!("c.addCollection('valueOf', {LISTS});");
    let t = site("() => []", &config, &[]);
    let build = brrrty(&t, &["build"]);
    let out = text(&build);
    assert!(!build.status.success(), "{out}");
    assert!(out.contains("`valueOf` failed"), "{out}");
}

#[test]
fn a_refused_collection_that_does_more_than_return_is_an_error() {
    if !has_node() {
        return;
    }
    // Nothing reads `listed`, but a page may still show what its callback did.
    for (what, config, callback) in [
        (
            "keeps the pages for a filter",
            "let kept = []; c.addFilter('kept', () => kept.map((p) => p.url).join());",
            "(api) => { kept = api.getAll(); return kept; }",
        ),
        (
            "writes onto the pages",
            "",
            "(api) => { const all = api.getAll(); all.forEach((p, i) => { p.data.place = i; }); return all; }",
        ),
        (
            "sorts a list another collection has",
            "let shared; c.addCollection('first', (api) => (shared = api.getFilteredByGlob('src/*/*.njk')));",
            "(api) => { const all = api.getAll(); shared.sort((x, y) => all.indexOf(y) - all.indexOf(x)); return all; }",
        ),
        (
            "throws, as it would in 11ty",
            "",
            "(api) => api.getAll().map((p) => p.data.missing.name)",
        ),
    ] {
        assert_error(&site(callback, config, &[]), what);
    }
}

#[test]
fn a_refused_collection_that_reaches_code_in_the_page_data_is_an_error() {
    if !has_node() {
        return;
    }
    // Global data `g` keeps what it is given, and the index page shows it.
    let g = |members: &str| {
        format!(
            "const kept = [];\nconst map = new Map();\nmodule.exports = {{ {members}, read: () => kept.join() + [...map.values()].join() }};\n"
        )
    };
    let each = |body: &str| {
        format!(
            "(api) => {{ const all = api.getAll(); all.forEach((p) => {{ {body}; }}); return all; }}"
        )
    };
    let keeping = |test: &str| format!("(api) => api.getAll().filter((p) => {test})");
    let (keep, map) = ("keep: (x) => kept.push(x)", "map");
    let text = "text: { toString: () => String(kept.push('text')) }";
    let cases = [
        (keep, each("p.data.g.keep(p.url)")),
        (map, each("p.data.g.map.set('last', p.url)")),
        (keep, keeping("p.data.g.keep(p.url)")),
        (map, keeping("p.data.g.map.set('last', p.url)")),
        // A method's name doesn't say whose it is.
        (
            "filter: (x) => kept.push(x)",
            keeping("p.data.g.filter(p.url)"),
        ),
        // Code that runs with no call in the text.
        (
            "get seen() { return map.set('last', 1); }",
            keeping("p.data.g.seen"),
        ),
        (text, keeping("p.data.g.text != 'x'")),
        (text, keeping("`${p.data.g.text}`")),
    ];
    // Each is a build and a doctor of its own site, so they run side by side.
    std::thread::scope(|s| {
        for part in cases.chunks(2) {
            s.spawn(move || {
                for (members, callback) in part {
                    let files = [
                        ("src/_data/g.cjs", g(members)),
                        ("src/index.njk", "{{ g.read() }}".to_string()),
                    ];
                    let files = files.each_ref().map(|(rel, body)| (*rel, body.as_str()));
                    assert_error(&site(callback, "", &files), callback);
                }
            });
        }
    });
}

#[test]
fn a_function_that_reads_another_collection_while_they_are_made_is_an_error() {
    if !has_node() {
        return;
    }
    // Nothing is refused in the config here: 11ty's order alone decides what is in `post` by then.
    let paginates = |look: &str| {
        format!(
            "---js\n{{ pagination: {{ data: 'collections.all', size: 9, before: (list, data) => [String({look})] }} }}\n---\n{{{{ pagination.items }}}}"
        )
    };
    for (look, written) in [
        ("data.collections.post", None),
        ("Object.hasOwn(data.collections, 'post')", None),
        ("data.collections.all.length", Some("3")),
    ] {
        let body = paginates(look);
        let files = [
            (
                "src/a/one.njk",
                "---\ntags: post\ndate: 2024-01-01\n---\none",
            ),
            ("src/r.njk", body.as_str()),
        ];
        let t = site("() => []", "", &files);
        let out = brrrty(&t, &["build"]);
        let page = fs::read_to_string(t.path().join("_site/r/index.html")).ok();
        assert_eq!(page.as_deref(), written, "{look}: {}", text(&out));
        assert_eq!(
            out.status.success(),
            written.is_some(),
            "{look}: {}",
            text(&out)
        );
    }
}

/// The pages in `pages` (path, series), each folder with its own data file. Each shows the pages
/// before and after its own when they are of the same series.
fn neighbours(pages: &[(&str, &str)]) -> (tempfile::TempDir, String) {
    let config = "c.addFilter('near', function (list) {\n    const i = list.findIndex((p) => p.url === this.page.url);\n    const series = list[i].data.series;\n    return [list[i - 1], list[i + 1]].filter((p) => p && p.data.series === series).map((p) => p.url).join();\n  });";
    let mut files = Vec::new();
    for (path, series) in pages {
        let dir = path.split('/').next().unwrap();
        files.push((
            format!("src/{dir}/{dir}.11tydata.js"),
            "module.exports = { post: true };\n".to_string(),
        ));
        files.push((
            format!("src/{path}"),
            format!("---\ndate: 2024-01-01\nseries: {series}\n---\n[{{{{ collections.listed | near }}}}]"),
        ));
    }
    let files: Vec<(&str, &str)> = files.iter().map(|(p, b)| (&**p, &**b)).collect();
    let t = site(
        "(api) => api.getAll().filter((p) => p.data.post)",
        config,
        &files,
    );
    let out = text(&brrrty(&t, &["build"]));
    (t, out)
}

/// What the page wrote between its brackets.
fn shown(t: &tempfile::TempDir, page: &str) -> Option<String> {
    let html = written(t, &format!("{page}/index.html"))?;
    let (_, rest) = html.split_once('[').expect("its brackets");
    Some(rest.split_once(']').expect("its brackets").0.to_string())
}

/// 11ty 3.1.8 gives `a/p` and `e/p` each other's address when the other data files are slow, and
/// nothing when all are equally fast.
#[test]
fn a_page_that_shows_its_neighbour_is_refused_however_many_sets_there_are() {
    if !has_node() {
        return;
    }
    let (t, out) = neighbours(&[
        ("a/p.njk", "s"),
        ("b/p.njk", "own-b"),
        ("c/p.njk", "own-c"),
        ("d/p.njk", "own-d"),
        ("e/p.njk", "s"),
        ("f/p.njk", "own-f"),
    ]);
    for (page, want) in [
        ("a/p", None),
        ("b/p", Some("")),
        ("e/p", None),
        ("f/p", Some("")),
    ] {
        assert_eq!(shown(&t, page).as_deref(), want, "{page}: {out}");
    }
}

/// 11ty adds the pages of the sets that load early one language at a time: Liquid, HTML, Markdown.
/// With the data file of `c` slow, 11ty 3.1.8 has `b/2` right before `a/3`; with `a` or `b` slow it
/// hasn't, and with all of them fast it had in 1 of 5 builds. The pages of one set and one language are always together.
#[test]
fn a_page_of_another_set_can_come_between_two_languages_of_one_set() {
    if !has_node() {
        return;
    }
    let (t, out) = neighbours(&[
        ("a/1.liquid", "own-a1"),
        ("a/2.html", "own-a2"),
        ("a/3.md", "s"),
        ("b/1.liquid", "own-b1"),
        ("b/2.html", "s"),
        ("b/3.md", "own-b3"),
        ("c/1.liquid", "together"),
        ("c/2.liquid", "together"),
        ("c/3.html", "own-c3"),
        ("c/4.md", "own-c4"),
    ]);
    for (page, want) in [
        ("a/1", Some("")),
        ("a/3", None),
        ("b/2", None),
        ("b/3", Some("")),
        ("c/1", Some("/c/2/")),
        ("c/2", Some("/c/1/")),
    ] {
        assert_eq!(shown(&t, page).as_deref(), want, "{page}: {out}");
    }
}

/// Whatever reads the collection, the error names it, and not how Brrrty tried the page.
#[test]
fn a_refused_page_names_the_collection_in_every_language() {
    if !has_node() {
        return;
    }
    let shows = "{{ collections.listed | first }}";
    let layout = "---\nlayout: l.liquid\n---\n";
    for files in [
        vec![("src/r.njk", shows)],
        vec![("src/r.liquid", shows)],
        vec![("src/r.html", shows)],
        vec![("src/r.md", shows)],
        vec![("src/_includes/l.liquid", shows), ("src/r.md", layout)],
    ] {
        let t = menu(MENU, "c.addFilter('first', (list) => list[0].url);", &files);
        let out = text(&brrrty(&t, &["build"]));
        assert_eq!(written(&t, "r/index.html"), None, "{files:?}: {out}");
        assert!(
            out.contains("this page reads `collections.listed`") && !out.contains("made again"),
            "{files:?}: {out}"
        );
    }
}

/// A site whose collection `listed` has the pages in `pages` (path, front matter), each folder with
/// its data file (`data`). `all` shows the whole list, `only-b` what `b` has of it, `sorted` a sorted copy.
fn from_folders(pages: &[(&str, &str)], data: &str, more: &[(&str, &str)]) -> tempfile::TempDir {
    let mut files: Vec<(String, String)> = Vec::new();
    for (path, front) in pages {
        let dir = path.split('/').next().unwrap();
        files.push((
            format!("src/{dir}/{dir}.11tydata.js"),
            data.replace("DIR", dir),
        ));
        files.push((
            format!("src/{path}"),
            format!("---\ndate: 2024-01-01\n{front}---\nx"),
        ));
    }
    let own = "{% if p.data.from == 'b' %}{{ p.url }} {% endif %}";
    for (name, list, item) in [
        ("all", "collections.listed", "{{ p.url }} "),
        ("only-b", "collections.listed", own),
        (
            "sorted",
            "collections.listed | sort(false, false, 'url')",
            own,
        ),
    ] {
        files.push((
            format!("src/{name}.njk"),
            format!("---\ndate: 2024-01-01\n---\n{{% for p in {list} %}}{item}{{% endfor %}}"),
        ));
    }
    let files: Vec<(&str, &str)> = files
        .iter()
        .map(|(p, b)| (&**p, &**b))
        .chain(more.iter().copied())
        .collect();
    site(
        "(api) => api.getAll().filter((p) => p.data.shown)",
        "",
        &files,
    )
}

const FROM: &str = "module.exports = { from: 'DIR', shown: true };\n";

/// `only-b` shows an order that changes, and `sorted` doesn't.
fn assert_only_b_is_refused(t: &tempfile::TempDir, what: &str) {
    let out = text(&brrrty(t, &["build"]));
    assert_eq!(written(t, "only-b/index.html"), None, "{what}: {out}");
    assert!(
        out.contains("this page reads `collections.listed`"),
        "{what}: {out}"
    );
    assert!(
        out.contains("This page shows the order of that collection"),
        "{what}: {out}"
    );
    assert!(written(t, "sorted/index.html").is_some(), "{what}: {out}");
}

/// A set of data files that loads late finds the engines and layouts loaded, so its pages come in
/// file order. 11ty 3.1.8 has `b/3 b/2 b/1` with both files fast, and `b/1 b/2 b/3` with that of `b`
/// slow; the same for `b/2 b/1` and `b/1 b/2` with layouts.
#[test]
fn a_page_that_shows_the_order_within_one_set_is_refused() {
    if !has_node() {
        return;
    }
    let languages = [
        ("a/1.liquid", ""),
        ("a/2.html", ""),
        ("a/3.md", ""),
        ("b/1.md", ""),
        ("b/2.html", ""),
        ("b/3.liquid", ""),
    ];
    assert_only_b_is_refused(&from_folders(&languages, FROM, &[]), "languages");
    let chain = [
        (
            "src/_includes/long1.njk",
            "---\nlayout: long2.njk\n---\n{{ content | safe }}",
        ),
        (
            "src/_includes/long2.njk",
            "---\nlayout: long3.njk\n---\n{{ content | safe }}",
        ),
        (
            "src/_includes/long3.njk",
            "---\nlayout: short.njk\n---\n{{ content | safe }}",
        ),
        ("src/_includes/short.njk", "{{ content | safe }}"),
    ];
    let (long, short) = ("layout: long1.njk\n", "layout: short.njk\n");
    let layouts = [
        ("a/1.njk", long),
        ("a/2.njk", short),
        ("b/1.njk", long),
        ("b/2.njk", short),
    ];
    assert_only_b_is_refused(&from_folders(&layouts, FROM, &chain), "layouts");
}

/// The same when the collection itself keeps one set (#1089), and only then: pages of one language
/// and no layout keep their order.
#[test]
fn a_collection_of_one_set_is_written_only_when_its_order_is_known() {
    if !has_node() {
        return;
    }
    for (other, known) in [("md", true), ("liquid", false)] {
        let last = format!("src/b/3.{other}");
        let mut files = vec![
            ("src/a/1.liquid", "---\ndate: 2024-01-01\n---\nx"),
            ("src/a/2.md", "---\ndate: 2024-01-01\n---\nx"),
            ("src/b/1.md", "---\ndate: 2024-01-01\n---\nx"),
            ("src/b/2.md", "---\ndate: 2024-01-01\n---\nx"),
            (last.as_str(), "---\ndate: 2024-01-01\n---\nx"),
            (
                "src/r.njk",
                "{% for p in collections.listed %}{{ p.url }} {% endfor %}",
            ),
        ];
        files.push((
            "src/b/two.njk",
            "---\npermalink: false\neleventyExcludeFromCollections: true\n---\n",
        ));
        let t = site(
            "(api) => api.getAll().filter((p) => p.data.from === 'b')",
            "",
            &files,
        );
        let out = text(&brrrty(&t, &["build"]));
        let want = known.then_some("/b/1/ /b/2/ /b/3/ ");
        assert_eq!(
            written(&t, "r/index.html").as_deref(),
            want,
            "{other}: {out}"
        );
    }
}

/// 11ty calls a function a data file exports once for each page. One that waits for something lets
/// each page move on its own: 11ty 3.1.8 gave the pages of `b` in all six orders. One that only
/// gives a promise does not.
#[test]
fn a_data_function_that_waits_lets_each_page_move() {
    if !has_node() {
        return;
    }
    let pages = [
        ("a/1.njk", ""),
        ("a/2.njk", ""),
        ("b/1.njk", ""),
        ("b/2.njk", ""),
        ("b/3.njk", ""),
    ];
    let waits = "module.exports = async () => { await new Promise((r) => setTimeout(r, 2)); return { from: 'DIR', shown: true }; };\n";
    assert_only_b_is_refused(&from_folders(&pages, waits, &[]), "waits");
    let at_once = "module.exports = async () => ({ from: 'DIR', shown: true });\n";
    let t = from_folders(&pages, at_once, &[]);
    let out = text(&brrrty(&t, &["build"]));
    assert_eq!(
        written(&t, "only-b/index.html").as_deref(),
        Some("/b/1/ /b/2/ /b/3/ /b/two/ "),
        "{out}"
    );
}

/// 11ty adds all pages of a tag right after the first of them, so whichever set is first, `b/1` is
/// beside `a/1`, and never beside `a/2`.
#[test]
fn a_tag_brings_pages_of_two_sets_together() {
    if !has_node() {
        return;
    }
    let (t, out) = neighbours(&[
        ("a/1.njk", "s\ntags: t"),
        ("a/2.njk", "own-a"),
        ("b/1.njk", "s\ntags: t"),
        ("b/2.njk", "own-b"),
    ]);
    for (page, want) in [
        ("a/1", Some("/b/1/")),
        ("a/2", Some("")),
        ("b/1", Some("/a/1/")),
        ("b/2", Some("")),
    ] {
        assert_eq!(shown(&t, page).as_deref(), want, "{page}: {out}");
    }
}

/// A tag joins pages of more sets than every order is tried of. With the data files loading in the
/// order `b d e f a h c g`, 11ty 3.1.8 has `h/1` right after `a/1`, and with all equally fast it
/// hasn't: https://github.com/brrrty/corpus/actions/runs/51808949166
#[test]
fn a_tag_on_pages_of_many_sets_keeps_the_collection_refused() {
    if !has_node() {
        return;
    }
    let (t, out) = neighbours(&[
        ("a/1.njk", "s\ntags: t"),
        ("b/1.njk", "own-b\ntags: t"),
        ("c/1.njk", "own-c"),
        ("d/1.njk", "own-d\ntags: t"),
        ("e/1.njk", "own-e\ntags: t"),
        ("f/1.njk", "own-f\ntags: t"),
        ("g/1.njk", "own-g"),
        ("h/1.njk", "s"),
    ]);
    for page in ["a/1", "h/1"] {
        assert_eq!(shown(&t, page), None, "{page}: {out}");
    }
    assert!(out.contains(REFUSED), "{out}");
}

/// A tag of one set's pages moves nothing past the pages of another, so the pages are still tried.
#[test]
fn a_tag_of_one_set_among_many_leaves_the_pages_tried() {
    if !has_node() {
        return;
    }
    let (t, out) = neighbours(&[
        ("a/1.njk", "own-a\ntags: t"),
        ("a/2.njk", "own-a2"),
        ("a/3.njk", "own-a3\ntags: t"),
        ("b/1.njk", "own-b\ntags: u"),
        ("c/1.njk", "own-c"),
        ("d/1.njk", "own-d"),
        ("e/1.njk", "own-e"),
    ]);
    for page in ["a/1", "a/2", "a/3", "b/1", "c/1"] {
        assert_eq!(shown(&t, page).as_deref(), Some(""), "{page}: {out}");
    }
}

/// The same tags on a collection whose result is one in every order: it is given.
#[test]
fn a_sorted_result_is_given_where_a_tag_joins_many_sets() {
    if !has_node() {
        return;
    }
    let folders = ["a", "b", "c", "d", "e", "f"];
    let mut files = vec![(
        "src/names.njk".to_string(),
        "---\ndate: 2024-01-01\n---\n[{{ collections.listed | join(' ') }}]".to_string(),
    )];
    for dir in folders {
        files.push((
            format!("src/{dir}/{dir}.11tydata.js"),
            "module.exports = { post: true };\n".to_string(),
        ));
        files.push((
            format!("src/{dir}/1.njk"),
            format!("---\ndate: 2024-01-01\ntags: [t, own-{dir}]\n---\n{dir}"),
        ));
    }
    files.push((
        "src/g/1.njk".to_string(),
        "---\ndate: 2024-01-01\n---\nno tag".to_string(),
    ));
    files.push((
        "src/g/g.11tydata.js".to_string(),
        "module.exports = { post: true };\n".to_string(),
    ));
    let files: Vec<(&str, &str)> = files.iter().map(|(p, b)| (&**p, &**b)).collect();
    let gathered = "(api) => { const all = new Set(); api.getAll().forEach((p) => (p.data.tags || []).forEach((t) => all.add(t))); return [...all]";
    let built = |end: &str| {
        let t = site(&format!("{gathered}{end}; }}"), "", &files);
        let out = text(&brrrty(&t, &["build"]));
        (shown(&t, "names"), out)
    };
    let (sorted, out) = built(".sort()");
    let want = "own-a own-b own-c own-d own-e own-f t";
    assert_eq!(sorted.as_deref(), Some(want), "{out}");
    let (unsorted, out) = built("");
    assert_eq!(unsorted, None, "{out}");
}

/// A tag that joins many sets moves none of the pages in this list, so what a page can tell of it is
/// covered, and the pages that read it are tried.
#[test]
fn a_list_of_pages_no_tag_moves_is_tried_beside_a_tag_on_many_sets() {
    if !has_node() {
        return;
    }
    let mut files = vec![(
        "src/names.njk".to_string(),
        "---\ndate: 2024-01-01\n---\n[{{ collections.listed | length }}]".to_string(),
    )];
    for dir in ["a", "b", "c", "d", "e", "f"] {
        files.push((
            format!("src/{dir}/{dir}.11tydata.js"),
            "module.exports = {};\n".to_string(),
        ));
        for (page, front) in [("1", "tags: t"), ("2", "menu: true")] {
            files.push((
                format!("src/{dir}/{page}.njk"),
                format!("---\ndate: 2024-01-01\n{front}\n---\n{dir}"),
            ));
        }
    }
    let files: Vec<(&str, &str)> = files.iter().map(|(p, b)| (&**p, &**b)).collect();
    let built = |callback: &str| {
        let t = site(callback, "", &files);
        let out = text(&brrrty(&t, &["build"]));
        (shown(&t, "names"), out)
    };
    let (menu, out) = built("(api) => api.getAll().filter((p) => p.data.menu)");
    assert_eq!(menu.as_deref(), Some("6"), "{out}");
    // The tag moves some of these past others, which their number doesn't show.
    let (all, out) = built(LISTS);
    assert_eq!(all.as_deref(), Some("16"), "{out}");
}

/// A menu of a page in each of the folders `a` to `f`, some of which share a tag, sorted by `order`.
/// `page` is the body of the page that reads it.
fn sorted_menu(orders: [u32; 6], page: &str) -> (tempfile::TempDir, String) {
    sorted_menu_of(
        "(api) => api.getAll().filter((p) => p.data.menu && p.data.order)",
        orders,
        page,
    )
}

/// The same with the menu made by `callback`.
fn sorted_menu_of(callback: &str, orders: [u32; 6], page: &str) -> (tempfile::TempDir, String) {
    let mut files = vec![(
        "src/names.njk".to_string(),
        format!("---\ndate: 2024-01-01\n---\n[{page}]"),
    )];
    for (dir, order) in ["a", "b", "c", "d", "e", "f"].iter().zip(orders) {
        let tags = if ["a", "b", "d", "e"].contains(dir) {
            "tags: t\n"
        } else {
            ""
        };
        files.push((
            format!("src/{dir}/{dir}.11tydata.js"),
            "module.exports = { menu: true };\n".to_string(),
        ));
        files.push((
            format!("src/{dir}/1.njk"),
            format!("---\ndate: 2024-01-01\norder: {order}\n{tags}---\n{dir}"),
        ));
    }
    let files: Vec<(&str, &str)> = files.iter().map(|(p, b)| (&**p, &**b)).collect();
    let config = "c.addFilter('byOrder', (list) => [...list].sort((a, b) => a.data.order - b.data.order).map((p) => p.url).join(' '));";
    let t = site(callback, config, &files);
    let out = text(&brrrty(&t, &["build"]));
    (t, out)
}

/// A tag joins pages of more sets than every order is tried of, but the menu is sorted and no two of
/// its pages tie: 11ty 3.1.8 writes this line whatever loads first.
#[test]
fn a_menu_sorted_by_order_is_written_where_a_tag_joins_many_sets() {
    if !has_node() {
        return;
    }
    let by_order = "{{ collections.listed | byOrder }}";
    let (t, out) = sorted_menu([1, 2, 3, 4, 5, 6], by_order);
    let want = "/a/1/ /b/1/ /c/1/ /d/1/ /e/1/ /f/1/";
    assert_eq!(shown(&t, "names").as_deref(), Some(want), "{out}");
    // A loop that looks for one page, as a layout does for the parent of its own.
    let parent = "{% for p in collections.listed %}{% if p.data.order == 4 %}{{ p.url }}{% endif %}{% endfor %}";
    let (t, out) = sorted_menu([1, 2, 3, 4, 5, 6], parent);
    assert_eq!(shown(&t, "names").as_deref(), Some("/d/1/"), "{out}");
}

/// Two pages of different sets tie, so which comes first is up to 11ty.
#[test]
fn a_menu_with_a_tie_is_refused_where_a_tag_joins_many_sets() {
    if !has_node() {
        return;
    }
    for orders in [[1, 2, 3, 4, 5, 5], [1, 1, 3, 4, 5, 6], [1, 2, 3, 3, 5, 6]] {
        let (t, out) = sorted_menu(orders, "{{ collections.listed | byOrder }}");
        assert_eq!(shown(&t, "names"), None, "{orders:?}: {out}");
        assert!(out.contains(REFUSED), "{orders:?}: {out}");
    }
}

/// A `slice` keeps other pages in another order, which a sort in the page doesn't hide.
#[test]
fn a_menu_cut_short_stays_refused_where_a_tag_joins_many_sets() {
    if !has_node() {
        return;
    }
    let by_order = "{{ collections.listed | byOrder }}";
    let cut = "(api) => api.getAll().filter((p) => p.data.menu && p.data.order).slice(1, 4)";
    let (t, out) = sorted_menu_of(cut, [1, 2, 3, 4, 5, 6], by_order);
    assert_eq!(shown(&t, "names"), None, "{out}");
    assert!(out.contains(REFUSED), "{out}");
}

/// Two menus of different lengths have different numbers of orders to try, and are read together.
#[test]
fn two_menus_are_tried_together_where_a_tag_joins_many_sets() {
    if !has_node() {
        return;
    }
    let menus = |second: &str, page: &str| {
        let two = format!(
            "(api) => api.getAll().filter((p) => p.data.menu && p.data.order));\n  c.addCollection('second', (api) => api.getAll().filter((p) => {second})"
        );
        let (t, out) = sorted_menu_of(&two, [1, 2, 3, 4, 5, 6], page);
        (shown(&t, "names"), out)
    };
    let both = "{{ collections.listed | byOrder }} {{ collections.second | byOrder }}";
    let all = "/a/1/ /b/1/ /c/1/ /d/1/ /e/1/ /f/1/";
    // Of the pages without a tag, which the graph moves too, and of three with one.
    for (second, want) in [
        ("p.data.order === 3 || p.data.order === 6", "/c/1/ /f/1/"),
        (
            "p.data.order === 1 || p.data.order === 3 || p.data.order === 4",
            "/a/1/ /c/1/ /d/1/",
        ),
    ] {
        let (sorted, out) = menus(second, both);
        assert_eq!(sorted, Some(format!("{all} {want}")), "{out}");
        // One of them shown as it is.
        let shows = "{{ collections.listed | byOrder }}{% for p in collections.second %}{{ p.url }}{% endfor %}";
        let (shows, out) = menus(second, shows);
        assert_eq!(shows, None, "{out}");
    }
}

/// A menu for each of two languages, and a link to the page in the same place in the other one. Which
/// that is follows the order the data files load in: 11ty 3.1.8 wrote `/f/1/ -> /c/2/` and
/// `/f/1/ -> /f/2/` (https://github.com/brrrty/corpus/actions/runs/52443561934).
#[test]
fn two_menus_paired_by_position_are_refused_where_a_tag_joins_many_sets() {
    if !has_node() {
        return;
    }
    let mut files: Vec<(String, String)> = Vec::new();
    for (n, dir) in ["a", "b", "c", "d", "e", "f"].iter().enumerate() {
        files.push((
            format!("src/{dir}/{dir}.11tydata.js"),
            "module.exports = { menu: true };\n".to_string(),
        ));
        let pages = [("1", "en", "t", "abde"), ("2", "fr", "u", "abcde")];
        for (page, lang, tag, tagged) in pages {
            let tags = match tagged.contains(dir) {
                true => format!("tags: {tag}\n"),
                false => String::new(),
            };
            files.push((
                format!("src/{dir}/{page}.njk"),
                format!(
                    "---\ndate: 2024-01-01\norder: {}\nlang: {lang}\n{tags}---\nx",
                    n + 1
                ),
            ));
        }
    }
    let two = "(api) => api.getAll().filter((p) => p.data.lang === 'en'));\n  c.addCollection('fr', (api) => api.getAll().filter((p) => p.data.lang === 'fr')";
    let beside = |order: usize, from_end: bool| {
        let other = match from_end {
            true => "(collections.fr | length) - loop.revindex",
            false => "loop.index0",
        };
        format!(
            "---\ndate: 2024-01-01\n---\n[{{% for p in collections.listed %}}{{% if p.data.order == {order} %}}{{{{ p.url }}}} -> {{{{ collections.fr[{other}].url }}}}{{% endif %}}{{% endfor %}}]"
        )
    };
    for order in 1..=6 {
        for from_end in [false, true] {
            let page = beside(order, from_end);
            let mut files: Vec<(&str, &str)> = files.iter().map(|(p, b)| (&**p, &**b)).collect();
            files.push(("src/names.njk", &page));
            let t = site(two, "", &files);
            let out = text(&brrrty(&t, &["build"]));
            assert_eq!(shown(&t, "names"), None, "{order}, {from_end}: {out}");
            assert!(out.contains(REFUSED), "{order}, {from_end}: {out}");
        }
    }
}

/// A section's menu of 181 pages beside a main menu of 6, on a site of 400 pages. The orders to try
/// both in are few enough for that, and still show a page that depends on them.
#[test]
fn a_very_long_menu_is_tried_beside_a_short_one() {
    if !has_node() {
        return;
    }
    let mut files: Vec<(String, String)> = Vec::new();
    for dir in 0..6 {
        files.push((
            format!("src/s{dir}/s{dir}.11tydata.js"),
            "module.exports = { menu: true };\n".to_string(),
        ));
    }
    for n in 0..400 {
        let nav = match n {
            0..181 => format!("order: {n}\n"),
            181..187 => format!("main: {n}\n"),
            _ => String::new(),
        };
        let tag = if n % 3 == 0 { "tags: t\n" } else { "" };
        files.push((
            format!("src/s{}/{n}.njk", n % 6),
            format!("---\ndate: 2024-01-01\n{nav}{tag}---\nx"),
        ));
    }
    for (page, body) in [
        (
            "sorted",
            "{{ collections.listed | by('order') | first }} {{ collections.main | by('main') | join(' ') }}",
        ),
        (
            "neighbour",
            "{{ collections.main | by('main') | first }}{% for p in collections.listed %}{% if p.data.order == 90 %}{{ collections.listed[loop.index].url }}{% endif %}{% endfor %}",
        ),
        (
            "beside",
            "{% for p in collections.main %}{% if p.data.main == 183 %}{{ collections.listed[loop.index0].url }}{% endif %}{% endfor %}",
        ),
        (
            "before",
            "{% set seen = 'after' %}{% for p in collections.main %}{% if p.data.main == 184 and collections.listed[loop.index].data.order == 90 %}{% set seen = 'right after' %}{% endif %}{% endfor %}{{ seen }}",
        ),
    ] {
        files.push((
            format!("src/{page}.njk"),
            format!("---\ndate: 2024-01-01\n---\n[{body}]"),
        ));
    }
    let files: Vec<(&str, &str)> = files.iter().map(|(p, b)| (&**p, &**b)).collect();
    let two = "(api) => api.getAll().filter((p) => p.data.order !== undefined));\n  c.addCollection('main', (api) => api.getAll().filter((p) => p.data.main)";
    let by = "c.addFilter('by', (list, key) => [...list].sort((a, b) => a.data[key] - b.data[key]).map((p) => p.url));";
    let t = site(two, by, &files);
    let out = text(&brrrty(&t, &["build"]));
    let want = "/s0/0/ /s1/181/ /s2/182/ /s3/183/ /s4/184/ /s5/185/ /s0/186/";
    assert_eq!(shown(&t, "sorted").as_deref(), Some(want), "{out}");
    for page in ["neighbour", "beside", "before"] {
        assert_eq!(shown(&t, page), None, "{page}: {out}");
    }
}

/// On a large site a page may make few calls in all of its tries. Those that all pages share are made
/// once, so they count for less.
#[test]
fn a_long_menu_all_pages_share_is_tried_on_a_large_site() {
    if !has_node() {
        return;
    }
    let mut files: Vec<(String, String)> = Vec::new();
    for dir in 0..6 {
        files.push((
            format!("src/s{dir}/s{dir}.11tydata.js"),
            "module.exports = { layout: 'l.njk' };\n".to_string(),
        ));
    }
    for n in 0..500 {
        let nav = match n % 10 {
            0 => format!("order: {}\n", n + 1),
            _ => String::new(),
        };
        let tag = if n % 3 == 0 { "tags: t\n" } else { "" };
        files.push((
            format!("src/s{}/{n}.njk", n / 10 % 6),
            format!("---\ndate: 2024-01-01\n{nav}{tag}---\nx"),
        ));
    }
    files.push((
        "src/_includes/l.njk".to_string(),
        "[{{ collections.listed | same | tree | urls | last }}]".to_string(),
    ));
    let config = "c.addFilter('same', (list) => list.filter((p) => p.data.order !== 0));\n  c.addFilter('tree', (list) => [...list].sort((a, b) => a.data.order - b.data.order).map((p) => ({ url: p.url })));\n  c.addFilter('urls', (tree) => tree.map((x) => x.url));\n  c.addFilter('last', (urls) => urls[urls.length - 1]);";
    let files: Vec<(&str, &str)> = files.iter().map(|(p, b)| (&**p, &**b)).collect();
    let t = site(
        "(api) => api.getAll().filter((p) => p.data.order)",
        config,
        &files,
    );
    let out = text(&brrrty(&t, &["build"]));
    for page in ["s0/0", "s1/499", "s1/17"] {
        let shown = shown(&t, page);
        assert_eq!(shown.as_deref(), Some("/s1/490/"), "{page}: {out}");
    }
}

/// Beside a `.11ty.js` template an unsorted `getAll()` list comes out differently from one 11ty
/// build to the next, so there is no order to copy. Brrrty says so and why, and writes the other
/// pages.
#[test]
fn an_unsorted_get_all_list_beside_a_javascript_template_is_warned_about() {
    if !has_node() {
        return;
    }
    let t = tempfile::tempdir().unwrap();
    for (rel, body) in [
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        (
            "eleventy.config.js",
            "module.exports = function (c) {\n  c.addCollection('shown', (api) => api.getAll().filter((i) => i.data.title));\n  return { dir: { input: 'src' } };\n};\n",
        ),
        ("src/one.md", "---\ntitle: One\n---\n1\n"),
        ("src/two.md", "---\ntitle: Two\n---\n2\n"),
        (
            "src/x.11ty.js",
            "module.exports = { data: { permalink: '/x.txt' }, render: () => 'x' };\n",
        ),
        (
            "src/list.njk",
            "---\npermalink: /list.json\n---\n[{% for p in collections.shown %}\"{{ p.data.title }}\",{% endfor %}]\n",
        ),
    ] {
        let p = t.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }
    let out = text(&brrrty(&t, &["build"]));
    assert!(out.contains(REFUSED), "{out}");
    // The terminal wraps the message, so look at it in `doctor`, which doesn't.
    let doctor = text(&brrrty(&t, &["doctor"]));
    for said in [
        "it adds a JavaScript template (.11ty.js) to its template map when the file has loaded",
        "changes from build to build in 11ty. Sort it",
        "3 of 4 pages will build",
    ] {
        assert!(doctor.contains(said), "{said}: {doctor}");
    }
    assert!(!t.path().join("_site/list.json").exists(), "{out}");
}

/// A site with the config's `collections`, posts whose dates are the other way round than their names,
/// and a `.11ty.js` template with `data`.
fn beside_javascript(collections: &str, data: &str, files: &[(&str, &str)]) -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    let config = format!(
        "module.exports = function (c) {{\n  {collections}\n  return {{ dir: {{ input: 'src' }} }};\n}};\n"
    );
    let js = format!("module.exports = {{ data: {{ {data} }}, render: () => 'x' }};\n");
    let base = [
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        ("eleventy.config.js", config.as_str()),
        ("src/x.11ty.js", js.as_str()),
        (
            "src/a.md",
            "---\ntitle: A\ndate: 2024-01-03\ntopic: t\n---\n",
        ),
        (
            "src/b.md",
            "---\ntitle: B\ndate: 2024-01-02\ntopic: u\n---\n",
        ),
        (
            "src/c.md",
            "---\ntitle: C\ndate: 2024-01-01\ntopic: t\n---\n",
        ),
    ];
    for (rel, body) in base.iter().chain(files) {
        let p = t.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }
    t
}

/// Two collections made from `getAll()`, each with the same result in any order of the pages.
const TOPICS_AND_SORTED: &str = "c.addCollection('topics', (api) => [...new Set(api.getAll().map((p) => p.data.topic).filter(Boolean))].sort());\n  c.addCollection('sorted', (api) => api.getAll().filter((p) => p.data.title).sort((a, b) => a.inputPath.localeCompare(b.inputPath)));";

/// A template with a page for each entry of the collection `of`, which shows `shown`.
fn paginator(of: &str, shown: &str, more: &str) -> String {
    format!(
        "---\npagination:\n  data: collections.{of}\n  size: 1\n  alias: x\npermalink: /{of}/{{{{ {shown} }}}}.txt\n{more}---\n{{{{ {shown} }}}}"
    )
}

/// Which of two collections 11ty makes first follows the order it adds their paginators in, so a
/// callback may be given the pages of the other's paginator or not. Where those are in no list, or
/// change nothing in the result, it is the same each time (#1673).
#[test]
fn a_result_is_written_when_the_pages_of_other_paginators_do_not_change_it() {
    if !has_node() {
        return;
    }
    let left_out = "eleventyExcludeFromCollections: true\n";
    for (topics, sorted) in [
        (left_out, left_out),
        (left_out, ""),
        ("", left_out),
        ("", ""),
    ] {
        let what = format!("{topics:?} {sorted:?}");
        let topics = paginator("topics", "x", topics);
        let sorted = paginator("sorted", "x.data.title", sorted);
        let files = [
            ("src/topics.njk", topics.as_str()),
            ("src/sorted.njk", &sorted),
        ];
        let t = beside_javascript(TOPICS_AND_SORTED, "permalink: '/x.txt'", &files);
        let build = brrrty(&t, &["build"]);
        let out = text(&build);
        assert!(build.status.success(), "{what}: {out}");
        for (file, body) in [
            ("topics/t.txt", "t"),
            ("topics/u.txt", "u"),
            ("sorted/A.txt", "A"),
            ("sorted/C.txt", "C"),
        ] {
            assert_eq!(
                written(&t, file).as_deref(),
                Some(body),
                "{what} {file}: {out}"
            );
        }
    }
}

/// A callback made later may write onto the pages the first one was given, and 11ty may also make it
/// before that one. A result the write doesn't reach is taken; one that shows it is refused.
#[test]
fn a_result_beside_other_paginators_is_tried_with_what_a_later_callback_writes() {
    if !has_node() {
        return;
    }
    for (key, taken) in [("other", true), ("topic", false)] {
        let config = format!(
            "{TOPICS_AND_SORTED}\n  c.addCollection('written', (api) => {{ const list = api.getFilteredByGlob('src/a.md'); list.forEach((p) => {{ p.data.{key} = 'w'; }}); return list; }});"
        );
        let topics = paginator("topics", "x", "");
        let sorted = paginator("sorted", "x.data.title", "");
        let written_by = paginator("written", "x.data.title", "");
        let files = [
            ("src/topics.njk", topics.as_str()),
            ("src/sorted.njk", &sorted),
            ("src/written.njk", &written_by),
        ];
        let t = beside_javascript(&config, "permalink: '/x.txt'", &files);
        let out = text(&brrrty(&t, &["build"]));
        assert_eq!(!out.contains(REFUSED), taken, "{key}: {out}");
        let page = written(&t, "topics/t.txt");
        assert_eq!(page.as_deref(), taken.then_some("t"), "{key}: {out}");
    }
}

/// What the later callback writes may be links to other pages, and the pages of a paginator are left
/// out of some of the tries. The link to such a page is still the one that was written: no try has
/// changed it.
#[test]
fn a_result_is_tried_without_pages_that_a_later_callback_linked_to() {
    if !has_node() {
        return;
    }
    let config = format!(
        "{TOPICS_AND_SORTED}\n  c.addCollection('written', (api) => {{ const list = api.getFilteredByGlob('src/a.md'); list.forEach((p) => {{ p.data.others = {{ pages: api.getFilteredByGlob('src/*.njk'), days: api.getFilteredByGlob('src/*.md').map((o) => o.data.day) }}; }}); return list; }});"
    );
    let topics = paginator("topics", "x", "");
    let sorted = paginator("sorted", "x.data.title", "");
    let files = [
        ("src/topics.njk", topics.as_str()),
        ("src/sorted.njk", &sorted),
        (
            "src/d.md",
            "---\ntitle: D\ndate: 2024-01-04\nday: 2024-02-01\n---\n",
        ),
    ];
    // With one that writes onto the first page there is, and is refused for it, and one whose result
    // Brrrty can't take, the values sent before may be old from then on. The tries of the others don't
    // read those: Brrrty does, to see whether what was written has changed.
    let first = "c.addCollection('first', (api) => { const pages = api.getAll(); return pages.reduce((all, p) => { all[p.url] = p; return all; }); });\n  c.addCollection('odd', (api) => Object.assign(api.getFilteredByGlob('src/a.md'), { more: [] }));";
    for (more, passes) in [("", true), (first, false)] {
        let t = beside_javascript(
            &format!("{more}\n  {config}"),
            "permalink: '/x.txt'",
            &files,
        );
        let build = brrrty(&t, &["build"]);
        let out = text(&build);
        assert_eq!(build.status.success(), passes, "{out}");
        for (file, body) in [("topics/t.txt", "t"), ("sorted/A.txt", "A")] {
            assert_eq!(written(&t, file).as_deref(), Some(body), "{file}: {out}");
        }
    }
}

/// A callback writes links and a date onto pages, and then another is refused for what it writes: all
/// pages are sent to the worker again, and the links still hold the ones sent before. They are links to
/// the same pages, so no later callback has changed them, be it called or tried (#1673).
#[test]
fn links_written_before_a_refused_callback_are_not_a_change_of_a_later_one() {
    if !has_node() {
        return;
    }
    let config = format!(
        "{TOPICS_AND_SORTED}\n  c.addCollection('linked', (api) => {{ const list = api.getFilteredByGlob('src/a.md'); list.forEach((p) => {{ p.data.others = api.getFilteredByGlob('src/c.md'); p.data.used = new Date(p.date.getTime()); }}); return list; }});\n  c.addCollection('first', (api) => {{ const pages = api.getAll(); return pages.reduce((all, p) => {{ all[p.url] = p; return all; }}); }});\n  c.addCollection('later', (api) => api.getFilteredByGlob('src/*.md').map((p) => p.data.title));"
    );
    let topics = paginator("topics", "x", "");
    let sorted = paginator("sorted", "x.data.title", "");
    let linked = paginator("linked", "x.data.others[0].data.title", "");
    let files = [
        ("src/topics.njk", topics.as_str()),
        ("src/sorted.njk", &sorted),
        ("src/linked.njk", &linked),
        (
            "src/later.njk",
            "---\neleventyExcludeFromCollections: true\npermalink: /later.txt\n---\n{{ collections.later | join }}",
        ),
    ];
    let t = beside_javascript(&config, "permalink: '/x.txt'", &files);
    let build = brrrty(&t, &["build"]);
    let out = text(&build);
    assert!(out.contains("collection `first` failed"), "{out}");
    assert!(!out.contains("changes the data it is given"), "{out}");
    for (file, body) in [
        ("later.txt", "CBA"),
        ("linked/C.txt", "C"),
        ("sorted/A.txt", "A"),
        ("topics/t.txt", "t"),
    ] {
        assert_eq!(written(&t, file).as_deref(), Some(body), "{file}: {out}");
    }
}

/// A function that remembers its first answer gives that for every order Brrrty tries, so they all
/// agree. So its callback isn't tried, and only that collection is refused, not the whole build.
#[test]
fn a_result_a_function_remembers_beside_other_paginators_is_refused_alone() {
    if !has_node() {
        return;
    }
    // Kept by the sorted titles, which are the same in any order; what it gives is in the first one's.
    let config = format!(
        "const memo = new Map();\n  const kept = (list) => {{ const key = [...list].sort().join(); if (!memo.has(key)) memo.set(key, list); return memo.get(key); }};\n  {TOPICS_AND_SORTED}\n  c.addCollection('first', (api) => [kept(api.getAll().map((p) => p.data.title).filter(Boolean))[0]]);"
    );
    let excluded = "eleventyExcludeFromCollections: true\n";
    let first = paginator("first", "x", excluded);
    // Tried in every order, and where the other paginator is listed with and without its page.
    for listed in [excluded, ""] {
        let sorted = paginator("sorted", "x.data.title", listed);
        let files = [
            ("src/first.njk", first.as_str()),
            ("src/sorted.njk", &sorted),
        ];
        let t = beside_javascript(&config, "permalink: '/x.txt'", &files);
        let build = brrrty(&t, &["build"]);
        let out = text(&build);
        assert!(!build.status.success(), "{out}");
        assert!(out.contains("collection `first` failed"), "{out}");
        assert_eq!(written(&t, "first/A.txt"), None, "{out}");
        assert_eq!(written(&t, "x.txt").as_deref(), Some("x"), "{out}");
        assert_eq!(written(&t, "sorted/A.txt").as_deref(), Some("A"), "{out}");
    }
}

/// The first spelling of each topic, from a function that remembers its answer by the sorted topics.
/// Every order Brrrty knows of gives the same topics, so all of them would agree, and be wrong. The
/// function may keep what it is given, so the callback isn't tried, in the build or in the replay
/// check, and only its collection is refused (#1673).
#[test]
fn a_callback_that_calls_a_function_which_remembers_is_not_tried() {
    if !has_node() {
        return;
    }
    let config = "const memo = new Map();\n  const kept = (list) => { const key = [...list].sort().join(); if (!memo.has(key)) memo.set(key, list); return memo.get(key); };\n  c.addCollection('spelled', (api) => { const by = new Map(); for (const s of kept(api.getAll().flatMap((p) => p.data.spelled || []))) if (!by.has(s.toLowerCase())) by.set(s.toLowerCase(), s); return [...by.values()].sort(); });\n  c.addCollection('sorted', (api) => api.getAll().filter((p) => p.data.title).sort((a, b) => a.inputPath.localeCompare(b.inputPath)));";
    let spelled = paginator("spelled", "x", "eleventyExcludeFromCollections: true\n");
    let sorted = paginator("sorted", "x.data.title", "");
    // Made after the pages of the other paginator, and before there are any.
    for name in ["src/spelled.njk", "src/1.njk"] {
        let files = [
            (name, spelled.as_str()),
            ("src/sorted.njk", &sorted),
            ("src/d.md", "---\nspelled: [Law, Land]\n---\n"),
            ("src/e.md", "---\nspelled: [law]\n---\n"),
        ];
        let t = beside_javascript(config, "permalink: '/x.txt'", &files);
        let build = Command::new(env!("CARGO_BIN_EXE_brrrty"))
            .current_dir(t.path())
            .arg("build")
            .env_remove("BRRRTY_NODE")
            .env("BRRRTY_JS_TRACE", "1")
            .output()
            .expect("run brrrty");
        let out = text(&build);
        assert!(out.contains("collection `spelled` failed"), "{out}");
        assert!(!out.contains("collection spelled tried in"), "{out}");
        assert_eq!(written(&t, "x.txt").as_deref(), Some("x"), "{out}");
        assert_eq!(written(&t, "sorted/A.txt").as_deref(), Some("A"), "{out}");
        assert_eq!(written(&t, "spelled/Law.txt"), None, "{out}");
    }
}

/// Topics by how many pages have them. The try that gives pages more than once gives all of them
/// equally often: with only some, the counts change, and a result that is certain looks as if it
/// followed the order (#1673).
#[test]
fn a_result_that_counts_pages_beside_other_paginators_is_written() {
    if !has_node() {
        return;
    }
    let config = "c.addCollection('counted', (api) => { const n = new Map(); api.getAll().forEach((p) => p.data.topic && n.set(p.data.topic, (n.get(p.data.topic) ?? 0) + 1)); return [...n].sort(([a, i], [b, j]) => j - i || a.localeCompare(b)).map(([t], i) => `${i}${t}`); });\n  c.addCollection('sorted', (api) => api.getAll().filter((p) => p.data.title).sort((a, b) => a.inputPath.localeCompare(b.inputPath)));";
    let excluded = "eleventyExcludeFromCollections: true\n";
    let counted = paginator("counted", "x", excluded);
    let sorted = paginator("sorted", "x.data.title", "");
    // `t` and `u` have two pages each, `w` and `v` one, wherever in the list these are.
    let files = [
        ("src/counted.njk", counted.as_str()),
        ("src/sorted.njk", &sorted),
        ("src/d.md", "---\ntopic: u\n---\n"),
        ("src/e.md", "---\ntopic: v\n---\n"),
        ("src/f.md", "---\ntopic: w\n---\n"),
    ];
    let t = beside_javascript(config, "permalink: '/x.txt'", &files);
    let build = brrrty(&t, &["build"]);
    let out = text(&build);
    assert!(build.status.success(), "{out}");
    for page in ["0t", "1u", "2v", "3w"] {
        let file = format!("counted/{page}.txt");
        assert_eq!(written(&t, &file).as_deref(), Some(page), "{out}");
    }
}

/// 11ty makes one call, and Brrrty's tries may give the callback pages that call doesn't have. What a
/// callback keeps of those must reach no page: one that may keep anything isn't tried so, and is
/// refused as it was (#1673). The filter `known` tells what the config kept.
#[test]
fn what_a_callback_keeps_of_pages_11ty_does_not_give_it_reaches_no_page() {
    if !has_node() {
        return;
    }
    let topics = "c.addCollection('topics', (api) => { KEEP return [...new Set(api.getAll().map((p) => p.data.topic).filter(Boolean))].sort(); });";
    let sorted = "c.addCollection('sorted', (api) => { KEEP return api.getAll().filter((p) => p.data.title).sort((a, b) => a.inputPath.localeCompare(b.inputPath)); });";
    // Where it is kept, the callback that does, how, what the page shows of it, and what that would be
    // with the pages of the tries.
    let cases = [
        // From the second try, made when the other paginator has its pages.
        (
            "const byPath = new Map();",
            "sorted",
            "api.getAll().forEach((p) => byPath.set(p.inputPath, p.url));",
            "byPath.has('./src/topics.njk') ? 'yes' : 'no'",
            "yes",
        ),
        (
            "const seen = new Set();",
            "sorted",
            "api.getAll().forEach((p) => seen.add(p.inputPath));",
            "[...seen].sort().join()",
            "./src/a.md,./src/b.md,./src/c.md,./src/topics.njk,./src/x.11ty.js",
        ),
        // From a try with fewer pages.
        (
            "let least = Infinity;",
            "topics",
            "least = Math.min(least, api.getAll().length);",
            "String(least)",
            "4",
        ),
        // Where all code finds it.
        (
            "globalThis.least1673 = Infinity;",
            "topics",
            "globalThis.least1673 = Math.min(globalThis.least1673, api.getAll().length);",
            "String(globalThis.least1673)",
            "4",
        ),
        // By way of a function of the config's.
        (
            "let least = Infinity; const note = (n) => { least = Math.min(least, n); };",
            "topics",
            "note(api.getAll().length);",
            "String(least)",
            "4",
        ),
    ];
    let topics_page = paginator("topics", "x", "");
    let sorted_page = paginator("sorted", "x.data.title", "");
    let files = [
        ("src/topics.njk", topics_page.as_str()),
        ("src/sorted.njk", &sorted_page),
        (
            "src/show.njk",
            "---\neleventyExcludeFromCollections: true\npermalink: /show.txt\n---\n{{ 'x' | known }}",
        ),
    ];
    for (declared, of, keep, shown, leak) in cases {
        let kept_by = |name: &str, callback: &str| {
            callback.replace("KEEP", if of == name { keep } else { "" })
        };
        let config = format!(
            "{declared}\n  c.addFilter('known', () => {shown});\n  {}\n  {}",
            kept_by("topics", topics),
            kept_by("sorted", sorted)
        );
        let t = beside_javascript(&config, "permalink: '/x.txt'", &files);
        let build = brrrty(&t, &["build"]);
        let out = text(&build);
        assert!(!build.status.success(), "{keep}: {out}");
        let page = if of == "topics" {
            "topics/t.txt"
        } else {
            "sorted/A.txt"
        };
        assert_eq!(written(&t, page), None, "{keep}: {out}");
        let show = written(&t, "show.txt");
        assert_ne!(show.as_deref(), Some(leak), "{keep}: {out}");
    }
}

/// Pages that call a function whose answers follow the order of the calls fail the whole build. Those
/// that only a tried result lets Brrrty build are refused instead, and the rest is written: once the check
/// has the pages rendered one at a time, no result is taken that needs the other paginator's pages.
#[test]
fn pages_a_tried_result_lets_fail_the_replay_check_are_refused_alone() {
    if !has_node() {
        return;
    }
    let config = format!(
        "let last = '';\n  c.addFilter('kept', (list) => {{ const before = last; last = list.join(''); return before; }});\n  {TOPICS_AND_SORTED}"
    );
    let excluded = "eleventyExcludeFromCollections: true\n";
    let topics = paginator("topics", "x", "");
    let sorted = paginator("sorted", "x.data.title", "");
    let page = |name: &str, list: &str| {
        format!(
            "---\n{excluded}permalink: /{name}.txt\nlayout: kept.njk\n---\n{{{{ collections.sorted.length }}}}{{{{ {list} | kept }}}}"
        )
    };
    let (one, two) = (page("one", "['a', 'b']"), page("two", "['b', 'a']"));
    let files = [
        ("src/topics.njk", topics.as_str()),
        ("src/sorted.njk", &sorted),
        (
            "src/_includes/kept.njk",
            "{{ content }}{{ ['c', page.url] | kept }}",
        ),
        ("src/one.njk", &one),
        ("src/two.njk", &two),
    ];
    let t = beside_javascript(&config, "permalink: '/x.txt'", &files);
    let build = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .arg("build")
        .env_remove("BRRRTY_NODE")
        .env("BRRRTY_JS_TRACE", "1")
        .output()
        .expect("run brrrty");
    let out = text(&build);
    assert!(!build.status.success(), "{out}");
    // Once, one page at a time, and that build doesn't take the result: there is no third one.
    assert_eq!(out.matches("the build is made again").count(), 1, "{out}");
    assert!(out.contains("collection `sorted` failed"), "{out}");
    assert_eq!(written(&t, "x.txt").as_deref(), Some("x"), "{out}");
    assert_eq!(written(&t, "one.txt"), None, "{out}");
    assert_eq!(written(&t, "two.txt"), None, "{out}");
}

/// Where the paginator's page would be in the result, that changes with the order: whether Brrrty
/// has the page by then (`topics` is made after `sorted.njk`) or not yet (`sorted` before
/// `topics.njk`).
#[test]
fn a_result_that_holds_the_page_of_another_paginator_is_refused() {
    if !has_node() {
        return;
    }
    for (topics, sorted, refused, kept) in [
        ("", "topic: v\n", "topics/t.txt", "sorted/A.txt"),
        ("title: T\n", "", "sorted/A.txt", "topics/t.txt"),
    ] {
        let topics = paginator("topics", "x", topics);
        let sorted = paginator("sorted", "x.data.title", sorted);
        let files = [
            ("src/topics.njk", topics.as_str()),
            ("src/sorted.njk", &sorted),
        ];
        let t = beside_javascript(TOPICS_AND_SORTED, "permalink: '/x.txt'", &files);
        let build = brrrty(&t, &["build"]);
        let out = text(&build);
        assert!(!build.status.success(), "{out}");
        assert!(out.contains(REFUSED), "{out}");
        assert_eq!(written(&t, refused), None, "{out}");
        // The other is refused too where the refused one's paginator is in the lists: its pages
        // can't be made.
        if let Some(page) = written(&t, kept) {
            assert_eq!(page.len(), 1, "{out}");
        }
    }
}

/// A callback that keeps what `getAll()` gave it and counts its calls. Brrrty tries it in more than
/// one order to tell whether its list follows the order, and 11ty calls it once: what the other
/// calls leave must not reach a later collection (#966).
#[test]
fn what_the_tries_of_a_callback_leave_reaches_no_page() {
    if !has_node() {
        return;
    }
    let config = "let memo, n = 0;\n  c.addCollection('a', (col) => { n++; memo = col.getAll().map((p) => p.data.title || '-'); return memo.slice().sort(); });\n  c.addCollection('b', () => memo.slice());\n  c.addCollection('d', () => ['n' + n]);\n  c.addFilter('t', (l) => l.join(''));";
    let page = |title: &str, day: u8| {
        format!("---\ntitle: {title}\ndate: 2024-01-0{day}\npermalink: false\n---\n")
    };
    let (a, b, c) = (page("A", 1), page("B", 2), page("C", 3));
    let t = site(
        "() => []",
        config,
        &[
            ("src/p/A.md", &a),
            ("src/p/B.md", &b),
            ("src/p/C.md", &c),
            (
                "src/out.njk",
                "---\npermalink: /out.txt\n---\nb={{ collections.b | t }} d={{ collections.d | t }}",
            ),
        ],
    );
    let build = brrrty(&t, &["build"]);
    let out = text(&build);
    let written = fs::read_to_string(t.path().join("_site/out.txt")).unwrap_or_default();
    assert!(!build.status.success(), "{out}{written}");
    assert!(out.contains("the callback of collection `"), "{out}");
    assert!(written.is_empty(), "{written}: {out}");
}

/// The count alone, which a filter reads.
#[test]
fn a_count_of_the_calls_of_a_callback_is_elevens() {
    if !has_node() {
        return;
    }
    let config = "let n = 0;\n  c.addCollection('counted', (api) => { n++; return api.getAll().sort((a, b) => (a.inputPath < b.inputPath ? -1 : 1)); });\n  c.addFilter('n', () => n);";
    let t = site(
        "() => []",
        config,
        &[("src/out.njk", "---\npermalink: /out.txt\n---\n{{ 1 | n }}")],
    );
    let build = brrrty(&t, &["build"]);
    let written = fs::read_to_string(t.path().join("_site/out.txt")).unwrap_or_default();
    assert!(!build.status.success(), "{}{written}", text(&build));
}

/// One that keeps no state and sorts totally gives the same in every order, though it reads the
/// clock, which the replay check hands the calls in the order the build made them.
#[test]
fn a_total_sort_that_reads_the_clock_still_builds() {
    if !has_node() {
        return;
    }
    let t = site(
        "(api) => { const now = Date.now(); return api.getAll().filter(() => now > 0).map((p) => p.inputPath).sort(); }",
        "c.addFilter('t', (l) => l.join(' '));",
        &[(
            "src/out.njk",
            "---\npermalink: /out.txt\n---\n{{ collections.listed | t }}",
        )],
    );
    let build = brrrty(&t, &["build"]);
    assert!(build.status.success(), "{}", text(&build));
    let written = fs::read_to_string(t.path().join("_site/out.txt")).unwrap();
    assert_eq!(
        written,
        "./src/a/one.njk ./src/b/two.njk ./src/index.njk ./src/out.njk"
    );
}
