//! `collections.all | eleventyNavigation` in a layout goes over the whole site on every page.
//! Brrrty's worker remembers what the published plugin gives for the same collection, and only
//! then: a plugin file that isn't a published one, or data a call could change, is called every
//! time. And what the site's code prints of a collection is what 11ty prints.

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

#[path = "support/node_version.rs"]
mod node_version;

/// `eleventy-navigation.js` of @11ty/eleventy-navigation 1.0.5 (MIT, see NOTICE).
const NAVIGATION: &str = include_str!("data/eleventy-navigation-1.0.5/eleventy-navigation.js");

/// The same of 0.3.5: the function that 0.1.4 to 0.3.5 have, whose entries have no `data`.
const NAVIGATION_0_3: &str = include_str!("data/eleventy-navigation-0.3.5/eleventy-navigation.js");

const CONFIG: &str = r#"const nav = require("@11ty/eleventy-navigation/eleventy-navigation");
module.exports = function (c) {
  c.addFilter("eleventyNavigation", nav.findNavigationEntries);
  return { dir: { input: "src" } };
};
"#;

fn has_node() -> bool {
    let ok = Command::new("node").arg("--version").output().is_ok();
    if !ok {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node");
        eprintln!("skipped: no node on PATH");
    }
    ok
}

/// A site of `pages` pages whose layout makes the same two menus on each, one of them twice.
fn site(config: &str, plugin: &str, pages: usize) -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    let mut files: Vec<(String, String)> = [
        ("package.json", r#"{"type":"commonjs"}"#),
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        ("eleventy.config.js", config),
        (
            "node_modules/@11ty/eleventy-navigation/package.json",
            r#"{"name":"@11ty/eleventy-navigation","version":"1.0.5"}"#,
        ),
        (
            "node_modules/@11ty/eleventy-navigation/eleventy-navigation.js",
            plugin,
        ),
        (
            "node_modules/dependency-graph/index.js",
            "exports.DepGraph = class {};",
        ),
        (
            "src/_includes/l.njk",
            "{% for e in collections.all | eleventyNavigation %}[{{ e.title }} {{ e.url }}{% for c in e.children %}({{ c.title }}){% endfor %}]{% endfor %}\n{% for e in collections.all | eleventyNavigation %}{{ e.key }}{{ e.data.page.url }};{% endfor %}\n{% for e in collections.all | eleventyNavigation(\"Top\") %}{{ e.parentKey }}>{{ e.key }};{% endfor %}\n{{ content | safe }}",
        ),
        (
            "src/top.md",
            "---\nlayout: l.njk\neleventyNavigation:\n  key: Top\n  order: 2\n---\ntop\n",
        ),
        (
            "src/sub.md",
            "---\nlayout: l.njk\neleventyNavigation:\n  key: Sub\n  title: Below\n  parent: Top\n---\nsub\n",
        ),
        (
            "src/first.md",
            "---\nlayout: l.njk\neleventyNavigation:\n  key: First\n  order: 1\n---\nfirst\n",
        ),
    ]
    .map(|(a, b)| (a.to_string(), b.to_string()))
    .to_vec();
    for i in 0..pages {
        files.push((
            format!("src/p{i}.md"),
            format!("---\nlayout: l.njk\n---\npage {i}\n"),
        ));
    }
    for (rel, body) in files {
        let p = t.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }
    t
}

fn command(dir: &Path, walk: bool) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_brrrty"));
    c.current_dir(dir)
        .arg("build")
        .env("BRRRTY_JS_TRACE", "1")
        .env("BRRRTY_JS_EXPORTS", "freeze")
        .env_remove("BRRRTY_NODE");
    if walk {
        c.env("BRRRTY_JS_EXPORTS", "walk");
    }
    c
}

fn build(dir: &Path, walk: bool) -> Output {
    command(dir, walk).output().expect("run brrrty")
}

fn text(o: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

/// The build, one whose calls Brrrty doesn't answer from memory: the filter did run.
fn never_remembered(dir: &Path, what: &str) -> Output {
    let o = build(dir, false);
    let out = text(&o);
    assert_eq!(remembered(&out), 0, "{what}\n{out}");
    assert!(out.contains("function #0: "), "{what}: not called\n{out}");
    o
}

/// How many calls the build's own worker answered from memory.
fn remembered(out: &str) -> u64 {
    out.lines()
        .filter_map(|l| l.strip_prefix("note: eleventyNavigation gave what it gave before for "))
        .filter_map(|rest| rest.split(' ').next()?.parse().ok())
        .next()
        .unwrap_or(0)
}

#[test]
fn the_same_menu_on_every_page_is_made_once() {
    if !has_node() {
        return;
    }
    let t = site(CONFIG, NAVIGATION, 40);
    let o = build(t.path(), false);
    assert!(o.status.success(), "{}", text(&o));
    let page = fs::read_to_string(t.path().join("_site/p7/index.html")).unwrap();
    assert_eq!(
        page.trim(),
        "[First /first/][Top /top/(Below)]\nFirst/first/;Top/top/;\nTop>Sub;\n<p>page 7</p>"
    );
    // 43 pages x 3 calls, of 2 different ones.
    let n = remembered(&text(&o));
    assert!(n >= 100, "{n} calls remembered\n{}", text(&o));
}

/// The config of a site whose data is walked after calls, and whose pages' data no tag writes to: a
/// site with a preprocessor.
fn walked_config() -> String {
    CONFIG.replacen(
        "  return {",
        "  c.addPreprocessor(\"none\", \"njk\", () => {});\n  return {",
        1,
    )
}

/// Where the data can't be frozen (Node before 22.15, say), a menu is remembered as long as what it is
/// made of is as it was.
#[test]
fn a_menu_is_made_once_where_the_data_is_walked_too() {
    if !has_node() {
        return;
    }
    if node_version::older_than(
        22,
        15,
        "the plugin here is a copy, which is remembered only with module load hooks",
    ) {
        return;
    }
    let pages = |plugin, walk| {
        let t = site(&walked_config(), plugin, 40);
        let o = build(t.path(), walk);
        let out = text(&o);
        assert!(o.status.success(), "{out}");
        assert_eq!(out.contains("values are walked"), walk, "{out}");
        let n = remembered(&out);
        let html = ["p7", "top", "first"]
            .map(|p| fs::read_to_string(t.path().join(format!("_site/{p}/index.html"))).unwrap());
        (n, html, out)
    };
    for (version, plugin) in [("1.0.5", NAVIGATION), ("0.3.5", NAVIGATION_0_3)] {
        let (_, frozen, _) = pages(plugin, false);
        let (n, walked, out) = pages(plugin, true);
        assert_eq!(walked, frozen, "{version}");
        // 43 pages x 3 calls, of 2 different ones.
        assert!(n >= 100, "{version}: {n} calls remembered\n{out}");
    }
}

/// A Node before 22.15 has no hooks that see a module load. The published plugin is known there too,
/// however the config gets it.
#[test]
fn a_menu_is_made_once_without_load_hooks() {
    if !has_node() {
        return;
    }
    let imported = r#"import nav from "@11ty/eleventy-navigation/eleventy-navigation.js";
export default function (c) {
  c.addFilter("eleventyNavigation", nav.findNavigationEntries);
  c.addPreprocessor("none", "njk", () => {});
  return { dir: { input: "src" } };
}
"#;
    for (config, kind) in [
        (walked_config(), "commonjs"),
        (imported.to_string(), "module"),
    ] {
        let t = site(&config, NAVIGATION, 40);
        fs::write(
            t.path().join("package.json"),
            format!("{{\"type\":\"{kind}\"}}"),
        )
        .unwrap();
        let older = t.path().join("older.cjs");
        fs::write(&older, "delete require('node:module').registerHooks;").unwrap();
        let o = command(t.path(), false)
            .env("NODE_OPTIONS", format!("--require {}", older.display()))
            .output()
            .expect("run brrrty");
        let out = text(&o);
        assert!(o.status.success(), "{out}");
        assert!(out.contains("no module load hooks"), "{out}");
        let n = remembered(&out);
        assert!(n >= 100, "{kind}: {n} calls remembered\n{out}");
    }
}

/// The menu follows the data where it is walked: here a page's own is another one in each collection.
#[test]
fn a_walked_menu_is_the_one_of_its_own_collection() {
    if !has_node() {
        return;
    }
    let config = walked_config().replacen(
        "  return {",
        "  c.addCollection(\"some\", (api) => api.getAll().filter((p) => p.fileSlug !== \"first\"));\n  return {",
        1,
    );
    let t = site(&config, NAVIGATION, 6);
    fs::write(
        t.path().join("src/_includes/l.njk"),
        "{% for e in collections.all | eleventyNavigation %}{{ e.key }};{% endfor %}{% for e in collections.some | eleventyNavigation %}{{ e.key }};{% endfor %}{% for e in collections.some | eleventyNavigation('Top') %}{{ e.key }};{% endfor %}",
    )
    .unwrap();
    let o = build(t.path(), true);
    assert!(o.status.success(), "{}", text(&o));
    for p in ["p0", "p5", "top"] {
        let page = fs::read_to_string(t.path().join(format!("_site/{p}/index.html"))).unwrap();
        assert_eq!(page, "First;Top;Top;Sub;", "{p}");
    }
}

/// Navigation data that holds more than texts and numbers isn't looked through again: the call is made.
#[test]
fn a_walked_menu_of_data_that_can_change_is_made_every_time() {
    if !has_node() {
        return;
    }
    let t = site(&walked_config(), NAVIGATION, 4);
    fs::write(
        t.path().join("src/first.11tydata.js"),
        "module.exports = { eleventyNavigation: { extra: new Map([['a', 1]]) } };",
    )
    .unwrap();
    let out = text(&build(t.path(), true));
    assert_eq!(remembered(&out), 0, "{out}");
    assert!(out.contains("function #0: "), "not called\n{out}");
}

/// A plugin file that isn't a published one may keep state, as this one does.
#[test]
fn an_edited_plugin_is_called_every_time() {
    if !has_node() {
        return;
    }
    let edited = NAVIGATION
        .replacen("let pages = {};", "let pages = {}; count++;", 1)
        .replacen("function findNav", "let count = 0;\nfunction findNav", 1)
        .replacen(
            "entry.title = entry.key;",
            "entry.title = entry.key + count;",
            1,
        );
    let t = site(CONFIG, &edited, 6);
    let o = never_remembered(t.path(), "edited");
    assert!(o.status.success(), "{}", text(&o));
    // Its titles count the calls, so no two pages have the same menu.
    let menu = |page: &str| {
        let html = fs::read_to_string(t.path().join(format!("_site/{page}/index.html"))).unwrap();
        html.lines().next().unwrap().to_string()
    };
    assert_ne!(menu("p0"), menu("p5"));
}

/// A plugin the config wraps or whose built-ins it replaced is called every time.
#[test]
fn a_replaced_built_in_is_called_every_time() {
    if !has_node() {
        return;
    }
    for patch in [
        "const own = Object.assign; Object.assign = (...a) => own(...a);",
        "const own = Object.values; Object.values = (o) => own(o);",
        "const own = Array.prototype.flat; Object.defineProperty(Array.prototype, 'flat', { value: function () { return own.call(this); }, configurable: true, writable: true });",
        "const own = String.prototype.split; Object.defineProperty(String.prototype, 'split', { value: function (...a) { return own.apply(this, a); }, configurable: true, writable: true });",
        "Object.defineProperty(Object.prototype, 'pinned', { get() { return undefined; }, configurable: true });",
        "const it = Object.getPrototypeOf([][Symbol.iterator]()); const own = it.next; it.next = function () { return own.call(this); };",
    ] {
        let t = site(&format!("{patch}\n{CONFIG}"), NAVIGATION, 4);
        never_remembered(t.path(), patch);
    }
}

/// A function the config puts in the published plugin's export isn't the plugin's, whatever its
/// name, its source or the file it is found under: every call is made.
#[test]
fn a_function_put_in_the_plugins_export_is_called_every_time() {
    if !has_node() {
        return;
    }
    // The last one has the published function's own source, with another `Object`.
    let from = NAVIGATION.find("function findNavigationEntries").unwrap();
    let to = NAVIGATION.find("function findDependencies").unwrap();
    let source = &NAVIGATION[from..to];
    for put in [
        "function findNavigationEntries() { return [{ title: \"call\" + ++n }]; }",
        "function findNavigationEntries(nodes, key) { return own(nodes, key).map((e) => ({ ...e, title: \"call\" + ++n })); }",
        &format!(
            "((Object) => {{ {source}\nreturn findNavigationEntries; }})({{ assign: (...a) => ({{ ...Object.assign(...a), title: \"call\" + ++n }}), values: Object.values }})"
        ),
    ] {
        let config = CONFIG.replacen(
            "module.exports",
            &format!(
                "const own = nav.findNavigationEntries;\nlet n = 0;\nnav.findNavigationEntries = {put};\nmodule.exports"
            ),
            1,
        );
        let t = site(&config, NAVIGATION, 4);
        fs::write(
            t.path().join("src/_includes/l.njk"),
            "{% for e in collections.all | eleventyNavigation %}[{{ e.title }}]{% endfor %}",
        )
        .unwrap();
        let o = never_remembered(t.path(), put);
        assert!(o.status.success(), "{put}: {}", text(&o));
        let menus: std::collections::BTreeSet<String> = ["p0", "p1", "p2", "p3", "top"]
            .iter()
            .map(|p| fs::read_to_string(t.path().join(format!("_site/{p}/index.html"))).unwrap())
            .collect();
        assert_eq!(menus.len(), 5, "{put}: {menus:?}");
    }
}

/// An ES module config imports the plugin another way than `require` does.
#[test]
fn an_imported_plugin_is_remembered_too() {
    if !has_node() {
        return;
    }
    let config = r#"import nav from "@11ty/eleventy-navigation/eleventy-navigation.js";
export default function (c) {
  c.addFilter("eleventyNavigation", nav.findNavigationEntries);
  return { dir: { input: "src" } };
}
"#;
    let t = site(config, NAVIGATION, 40);
    fs::write(t.path().join("package.json"), r#"{"type":"module"}"#).unwrap();
    let o = build(t.path(), false);
    assert!(o.status.success(), "{}", text(&o));
    let n = remembered(&text(&o));
    assert!(n >= 100, "{n} calls remembered\n{}", text(&o));
}

/// Navigation data that holds more than texts and numbers could change between calls.
#[test]
fn navigation_data_that_can_change_is_read_every_time() {
    if !has_node() {
        return;
    }
    let t = site(CONFIG, NAVIGATION, 4);
    fs::write(
        t.path().join("src/first.11tydata.js"),
        "module.exports = { eleventyNavigation: { extra: new Map([['a', 1]]) } };",
    )
    .unwrap();
    never_remembered(t.path(), "a Map");
}

/// What a filter prints of a collection: the values, as with every read trapped, and not the
/// getters of the worker's own stand-ins.
#[test]
fn what_a_filter_prints_of_a_collection_is_its_values() {
    if !has_node() {
        return;
    }
    if node_version::older_than(
        22,
        15,
        "it compares with frozen data, which takes module load hooks",
    ) {
        return;
    }
    let config = r#"const { Console } = require("node:console");
const own = new Console(process.stderr);
const say = [
  (l) => console.log("A", l[0]), (l) => console.info("%O", l[0].data), (l) => console.error([l[0]]), (l) => console.warn({ a: l[0].data }),
  (l) => console.debug(l), (l) => console.dir(l[0], { depth: 1 }), (l) => console.table([l[0].page]), (l) => console.group(l[0].data),
  () => console.groupEnd(), (l) => console.assert(false, l[0]), (l) => own.log(l[0]), (l) => console.dirxml(l[0]),
  (l) => { for (const c of [console, own]) { c.time("t"); c.timeLog("t", l[0]); } },
];
module.exports = function (c) {
  c.addFilter("print", (l) => { for (const f of say) { process.stderr.write("<<\n"); f(l); process.stderr.write(">>\n"); } return l.length; });
  return { dir: { input: "src" } };
};
"#;
    let t = site(config, NAVIGATION, 0);
    for f in ["top.md", "sub.md", "first.md", "_includes/l.njk"] {
        fs::remove_file(t.path().join("src").join(f)).unwrap();
    }
    fs::write(t.path().join("src/a.md"), "---\ntitle: T\n---\na\n").unwrap();
    fs::write(
        t.path().join("src/z.njk"),
        "---\neleventyExcludeFromCollections: true\n---\n{{ collections.all | print }}",
    )
    .unwrap();
    // Without the trace, whose notes would come between what the filter prints.
    let printed = |walk| {
        let mut c = command(t.path(), walk);
        let o = c
            .env_remove("BRRRTY_JS_TRACE")
            .output()
            .expect("run brrrty");
        assert!(o.status.success(), "{}", text(&o));
        String::from_utf8_lossy(&o.stderr)
            .split("<<\n")
            .skip(1)
            .map(|p| p.split(">>\n").next().unwrap().to_string())
            .collect::<Vec<String>>()
    };
    let traced = text(&build(t.path(), false));
    assert!(traced.contains("values are frozen"), "{traced}");
    let frozen = printed(false);
    let walked = printed(true);
    assert!(walked.len() >= 13, "{walked:?}");
    // `timeLog` prints the time that passed before the values.
    let values = |s: &str| -> Vec<String> {
        s.lines()
            .map(
                |l| match l.strip_prefix("t: ").and_then(|l| l.split_once(' ')) {
                    Some((_, rest)) => rest.to_string(),
                    None => l.to_string(),
                },
            )
            .collect()
    };
    for (i, (f, w)) in frozen.iter().zip(&walked).take(13).enumerate() {
        assert_eq!(values(f), values(w), "print {i}");
    }
}

/// The text of `plugin` with a comment more: the same function, but not one known to be published.
fn unknown(plugin: &str) -> String {
    format!("// Edited.\n{plugin}")
}

/// The plugin goes over the whole list once more for each page in it. That is `n` times `n` reads of
/// the site's data, which Brrrty watches: only the first time over does it have to.
#[test]
fn a_long_menu_reads_each_page_once() {
    if !has_node() {
        return;
    }
    for (version, plugin) in [("1.0.5", NAVIGATION), ("0.3.5", NAVIGATION_0_3)] {
        let t = site(CONFIG, plugin, 0);
        // Dated: without a date the menu follows the times the files were made.
        for i in 0..400 {
            let parent = match i {
                0 => String::new(),
                _ => format!("  parent: k{}\n", (i - 1) / 20),
            };
            let front = format!(
                "---\ndate: 2024-01-01\npermalink: false\neleventyNavigation:\n  key: k{i}\n{parent}---\n"
            );
            fs::write(t.path().join(format!("src/n{i}.md")), front).unwrap();
        }
        let o = build(t.path(), false);
        let out = text(&o);
        assert!(o.status.success(), "{out}");
        let page = fs::read_to_string(t.path().join("_site/top/index.html")).unwrap();
        // (0.3.5 gives the URL of a page without one as `false`.)
        assert!(page.contains("(k1)(k10)(k11)"), "{page}");
        let read = out
            .lines()
            .filter_map(|l| l.strip_prefix("note: the site's functions read "))
            .filter_map(|l| l.split(' ').next()?.parse::<usize>().ok())
            .max()
            .unwrap_or_else(|| panic!("no count: {out}"));
        // 400 times 400 is 160,000, and the layout makes two different menus.
        assert!(read < 20_000, "{version}: {read} reads");
    }
}

/// However the site's data is, the menu is the one the plugin makes of the data itself.
#[test]
fn a_menu_of_odd_data_is_the_plugin_s_own() {
    if !has_node() {
        return;
    }
    let page = |nav: &str| format!("---\nlayout: l.njk\n{nav}---\nx\n");
    let odd = [
        (
            "a.md",
            page(
                "eleventyNavigation:\n  key: A\n  order: 3\n  children: mine\n  extra: { deep: [1, 2] }\n",
            ),
        ),
        (
            "b.md",
            page(
                "eleventyNavigation:\n  key: B\n  parent: A\n  url: https://example.com/\n  pinned: true\n",
            ),
        ),
        (
            "c.md",
            page("eleventyNavigation:\n  key: C\n  parent: A\n  order: 1\n  data: own\n"),
        ),
        (
            "d.md",
            page("eleventyNavigation:\n  title: No key\n  children: [one, two]\n"),
        ),
        ("e.md", page("eleventyNavigation: text\n")),
        ("f.md", page("eleventyNavigation: [1, 2]\n")),
        ("g.md", page("eleventyNavigation: false\n")),
        (
            "h.md",
            page(
                "eleventyNavigation:\n  key: H\n  parent: C\n  pluginType: mine\n  parentKey: mine\n",
            ),
        ),
        (
            "i.md",
            page("permalink: false\neleventyNavigation:\n  key: I\n  parent: Missing\n"),
        ),
        (
            "j.md",
            page("eleventyNavigation:\n  key: A\n  parent: H\n  order: '2'\n"),
        ),
        (
            "k.md",
            page("eleventyNavigation:\n  key: B,H\n  order: 1\n"),
        ),
    ];
    let layout = "{% macro show(list) %}{% for e in list %}<{% for k, v in e %}{% if k == 'children' and e.key %}{{ show(v) }}{% elif k == 'data' %}data={{ v.page.url or v }}{{ v.eleventyNavigation | dump }}{% else %}{{ k }}={{ v | dump }}{% endif %} {% endfor %}>{% endfor %}{% endmacro %}{{ show(collections.odd | eleventyNavigation) }}\n{{ show(collections.odd | eleventyNavigation('A,Missing')) }}\n{{ show(collections.missing | eleventyNavigation) }}";
    let config = CONFIG.replacen(
        "return {",
        "c.addCollection('odd', (api) => api.getFilteredByGlob('src/?.md').filter((p) => p.fileSlug !== 'j'));\n  return {",
        1,
    );
    let menus = |plugin: &str| {
        let t = site(&config, plugin, 0);
        for (name, body) in &odd {
            fs::write(t.path().join("src").join(name), body).unwrap();
        }
        fs::write(t.path().join("src/_includes/l.njk"), layout).unwrap();
        let o = build(t.path(), false);
        assert!(o.status.success(), "{}", text(&o));
        fs::read_to_string(t.path().join("_site/a/index.html")).unwrap()
    };
    for plugin in [NAVIGATION, NAVIGATION_0_3] {
        let known = menus(plugin);
        assert!(known.contains("extra="), "{known}");
        assert_eq!(known, menus(&unknown(plugin)));
    }
}
