//! A config collection whose result follows an order 11ty takes from file-read timing is refused.
//! That stops the pages that read it, not a build where nothing does.

use std::fs;
use std::process::{Command, Output};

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
        // JavaScript may be handed one collection, as long as it isn't handed them all.
        let config = format!("{config} c.addFilter('count', (list) => list.length);");
        let count = [("src/count.njk", "{{ collections.all | count }}")];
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
            ("count", "4"),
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
        let t = site(LISTS, config, &files);
        assert_error(&t, what);
        assert!(!t.path().join("_site/r/index.html").exists(), "{what}");
    }
}

#[test]
fn a_refused_collection_is_an_error_where_javascript_gets_them_all() {
    if !has_node() {
        return;
    }
    // Not every way to look at an object can be trapped (`util.inspect` looks behind a proxy), so
    // a function handed `collections` may show that `listed` is missing with no read of it.
    let config = "c.addFilter('shown', (all) => util.inspect(all, { depth: 0 }));";
    let paginates = |rest: &str| {
        format!(
            "---js\n{{ pagination: {{ data: 'collections.all', size: 9{rest} }}\n---\n{{{{ n }}}}{{{{ pagination.items }}}}"
        )
    };
    let cases = [
        ("src/r.njk", "{{ collections | shown }}".to_string()),
        (
            "src/r.11ty.cjs",
            "const { inspect } = require('node:util');\nmodule.exports = (data) => inspect(data.collections, { customInspect: false, depth: 0 });".to_string(),
        ),
        (
            "src/r.njk",
            paginates(", before: (list, data) => [String(data.collections.listed)] }"),
        ),
        (
            "src/r.njk",
            paginates(", before: (list, data) => [Object.hasOwn(data.collections, 'listed')] }"),
        ),
        (
            "src/r.njk",
            paginates(" }, eleventyComputed: { n: (data) => Object.hasOwn(data.collections, 'listed') }"),
        ),
    ];
    std::thread::scope(|s| {
        for (rel, body) in &cases {
            s.spawn(move || assert_error(&site(LISTS, config, &[(*rel, body.as_str())]), body));
        }
    });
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
