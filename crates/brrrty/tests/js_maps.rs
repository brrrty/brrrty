//! A `Map` in global data is in the data of every page, so a filter given a collection is handed
//! it, though most never look at it.

use std::fs;
use std::process::{Command, Output};

/// `eleventy-navigation.js` of @11ty/eleventy-navigation 1.0.5 (MIT, see NOTICE).
const NAVIGATION: &str = include_str!("data/eleventy-navigation-1.0.5/eleventy-navigation.js");

fn has_node() -> bool {
    let ok = Command::new("node").arg("--version").output().is_ok();
    if !ok {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node");
        eprintln!("skipped: no node on PATH");
    }
    ok
}

/// Two posts with a Map in their data, a JavaScript config with `filters`, and `pages`.
fn site(filters: &str, pages: &[(&str, &str)]) -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    let config = format!(
        "const nav = require(\"@11ty/eleventy-navigation/eleventy-navigation\");\n\
         module.exports = (c) => {{\n\
         c.addFilter(\"eleventyNavigation\", nav.findNavigationEntries);\n\
         c.addPlugin(require(\"@11ty/eleventy-plugin-rss\"));\n\
         {filters}\n\
         return {{ dir: {{ input: \"src\", output: \"_site\" }} }};\n}};\n"
    );
    let mut files = vec![
        ("package.json", r#"{"type":"commonjs"}"#),
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        ("eleventy.config.js", &config),
        (
            "node_modules/@11ty/eleventy-navigation/package.json",
            r#"{"name":"@11ty/eleventy-navigation","version":"1.0.5"}"#,
        ),
        (
            "node_modules/@11ty/eleventy-navigation/eleventy-navigation.js",
            NAVIGATION,
        ),
        (
            "node_modules/@11ty/eleventy-plugin-rss/package.json",
            r#"{"name":"@11ty/eleventy-plugin-rss","version":"3.1.0","main":"index.js"}"#,
        ),
        (
            "node_modules/@11ty/eleventy-plugin-rss/index.js",
            "module.exports = () => {};",
        ),
        (
            "node_modules/dependency-graph/index.js",
            "exports.DepGraph = class {};",
        ),
        (
            "src/_data/meta.js",
            "module.exports = { links: new Map([[\"a\", \"1\"]]), list: [new Map()] };",
        ),
        (
            "src/p1.md",
            "---\ntags: post\ndate: 2020-01-01\neleventyNavigation:\n  key: One\n---\n",
        ),
        (
            "src/p2.md",
            "---\ntags: post\ndate: 2020-01-02\neleventyNavigation:\n  key: Two\n---\n",
        ),
    ];
    files.extend_from_slice(pages);
    for (rel, body) in files {
        let p = t.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }
    t
}

fn build(t: &tempfile::TempDir) -> Output {
    Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .arg("build")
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

const HEAD: &str = "c.addFilter(\"head\", (l, n) => l.slice(0, n));";

/// Real 11ty 3.1.8 writes `/p2/,/p1/,` for `reverse` and `/p1/,` for `head`.
#[test]
fn filters_that_never_look_at_the_map_give_11tys_output() {
    if !has_node() {
        return;
    }
    let each =
        |f: &str| format!("{{% for p in collections.post | {f} %}}{{{{ p.url }}}},{{% endfor %}}");
    let cases = [
        ("reverse", each("reverse"), "/p2/,/p1/,"),
        ("head", each("head(1)"), "/p1/,"),
        ("slice", each("slice(1) | first"), "/p1/,/p2/,"),
        ("first", "{{ (collections.post | first).url }}".into(), "/p1/"),
        ("last", "{{ (collections.post | last).url }}".into(), "/p2/"),
        (
            "nav",
            "{% for e in collections.all | eleventyNavigation %}{{ e.key }}{{ e.url }};{% endfor %}"
                .into(),
            "One/p1/;Two/p2/;",
        ),
        (
            "newest",
            "{{ (collections.post | getNewestCollectionItemDate).getTime() }}".into(),
            "1577923200000",
        ),
        (
            "next",
            "{% set p = collections.post | getCollectionItemIndex({ inputPath: \"./src/p2.md\", url: \"/p2/\" }) %}{{ p }} {{ (collections.post | getNextCollectionItem({ inputPath: \"./src/p1.md\", url: \"/p1/\" })).url }} {{ (collections.post | getPreviousCollectionItem({ inputPath: \"./src/p2.md\", url: \"/p2/\" })).url }} {{ (collections.post | getCollectionItem({ inputPath: \"./src/p2.md\", url: \"/p2/\" })).url }}".into(),
            "1 /p2/ /p1/ /p2/",
        ),
        // The function hands the Map back without using it.
        (
            "given-back",
            "{{ (collections.post | give).m.get(\"a\") }}".into(),
            "1",
        ),
        (
            "after",
            "{% for p in collections.post | reverse | head(1) %}{{ p.data.meta.links.get(\"a\") }}{% endfor %}"
                .into(),
            "1",
        ),
    ];
    let pages: Vec<(String, String)> = cases
        .iter()
        .map(|(n, t, _)| (format!("src/{n}.njk"), t.clone()))
        .collect();
    let pages: Vec<(&str, &str)> = pages.iter().map(|(a, b)| (&**a, &**b)).collect();
    let give = "c.addFilter(\"give\", (l) => ({ m: l[0].data.meta.links }));";
    let t = site(&format!("{HEAD}\n{give}"), &pages);
    let o = build(&t);
    assert!(o.status.success(), "{}", text(&o));
    for (name, _, want) in &cases {
        let got = fs::read_to_string(t.path().join(format!("_site/{name}/index.html"))).unwrap();
        assert_eq!(&got, want, "{name}");
    }
}

/// A config filter that reads or changes the Map is handed one Brrrty made again: a change would
/// be lost, and it isn't the object the site's other code has.
#[test]
fn a_config_filter_that_uses_the_map_is_refused() {
    if !has_node() {
        return;
    }
    let uses = [
        "m.get(\"a\")",
        "m.has(\"a\")",
        "m.size",
        "[...m].length",
        "[...m.keys()].length",
        "[...m.values()].length",
        "[...m.entries()].length",
        "(() => { let n = 0; m.forEach(() => n++); return n; })()",
        "new Map(m).size",
        "(m.set(\"b\", 2), \"x\")",
        "(m.delete(\"a\"), \"x\")",
        "(m.clear(), \"x\")",
        "(() => { try { return m.get(\"a\"); } catch { return \"caught\"; } })()",
    ];
    let mut filters = String::new();
    let mut pages = Vec::new();
    for (i, body) in uses.iter().enumerate() {
        filters.push_str(&format!(
            "c.addFilter(\"f{i}\", (l) => {{ const m = l[0].data.meta.links; return {body}; }});\n"
        ));
        pages.push((
            format!("src/u{i}.njk"),
            format!("{{{{ collections.post | f{i} }}}}"),
        ));
    }
    filters.push_str(
        "c.addAsyncFilter(\"late\", async (l) => { await new Promise((r) => setTimeout(r, 5)); return l[0].data.meta.links.get(\"a\"); });\n",
    );
    pages.push((
        "src/late.njk".into(),
        "{{ collections.post | late }}".into(),
    ));
    // What a filter of Nunjucks' own made of the collection is no different.
    pages.push((
        "src/reversed.njk".into(),
        "{{ collections.post | reverse | f0 }}".into(),
    ));
    let pages: Vec<(&str, &str)> = pages.iter().map(|(a, b)| (&**a, &**b)).collect();
    let t = site(&filters, &pages);
    let o = build(&t);
    let out = text(&o);
    assert!(!o.status.success(), "{out}");
    let written: Vec<&str> = pages
        .iter()
        .map(|(n, _)| n.trim_start_matches("src/").trim_end_matches(".njk"))
        .filter(|n| t.path().join(format!("_site/{n}/index.html")).exists())
        .collect();
    assert!(
        written.is_empty(),
        "built without refusing: {written:?}\n{out}"
    );
    assert!(out.contains("Map"), "{out}");
}

/// A Map that is the filter's input or argument, or an item of its data list, is still refused.
#[test]
fn a_filter_given_the_map_itself_is_still_refused() {
    if !has_node() {
        return;
    }
    let filters = "c.addFilter(\"is\", (l, m) => String(l[0].data.meta.links === m));\nc.addFilter(\"count\", (l) => l.length);";
    for tpl in [
        "{{ collections.post | is(meta.links) }}",
        "{{ meta.links | reverse }}",
        "{{ meta.list | count }}",
    ] {
        let t = site(filters, &[("src/index.njk", tpl)]);
        let o = build(&t);
        assert!(!o.status.success(), "{tpl}: {}", text(&o));
    }
}

/// Prints what a page would show of a change to the Map.
const SHOWS: &str = "{{ meta.links.size }}{{ meta.links.x }}";

/// Builds `template` with `config`, which changes the Map in a way the page can show: 11ty writes
/// the change, so the build must stop, and say it is about what the function was given.
fn a_lost_change_is_refused(config: &str, template: &str) -> String {
    let t = site(config, &[("src/index.njk", template)]);
    let o = build(&t);
    let out = text(&o);
    let page = fs::read_to_string(t.path().join("_site/index.html")).unwrap_or_default();
    assert!(!o.status.success(), "{config}\nwrote {page:?}\n{out}");
    for bad in ["js-worker-failed", "bug in Brrrty", "    at "] {
        assert!(!out.contains(bad), "{config}: `{bad}` in\n{out}");
    }
    out
}

/// What was handed the Map keeps it, or a list that leads to it, and changes it in a later call.
/// Real 11ty 3.1.8 prints a size of 2 after a `set`.
#[test]
fn a_change_after_the_filters_call_is_refused() {
    if !has_node() {
        return;
    }
    let keep = "let k; c.addFilter(\"keep\", (l) => { k = l; return \"k\"; });";
    let keep_map =
        "let k; c.addFilter(\"keep\", (l) => { k = l[0].data.meta.links; return \"k\"; });";
    let kept = "{{ collections.post | keep }}";
    for (config, template) in [
        (
            "c.addFilter(\"f\", (l) => ({ go: () => { l[0].data.meta.links.set(\"b\", 2); return \"ok\"; } }));".to_string(),
            format!("{{% set o = collections.post | f %}}{{{{ o.go() }}}}{SHOWS}"),
        ),
        (
            format!("{keep}\nc.addFilter(\"g\", (s) => {{ k[0].data.meta.links.set(\"b\", 2); return s; }});"),
            format!("{kept}{{{{ \"g\" | g }}}}{SHOWS}"),
        ),
        (
            format!("{keep}\nc.addShortcode(\"s\", () => {{ k[0].data.meta.links.set(\"b\", 2); return \"g\"; }});"),
            format!("{kept}{{% s %}}{SHOWS}"),
        ),
        (
            format!("{keep_map}\nc.addShortcode(\"s\", () => {{ k.delete(\"a\"); return \"g\"; }});"),
            format!("{kept}{{% s %}}{SHOWS}"),
        ),
        (
            format!("{keep_map}\nc.addShortcode(\"s\", () => {{ Map.prototype.set.call(k, \"b\", 2); return \"g\"; }});"),
            format!("{kept}{{% s %}}{SHOWS}"),
        ),
        (
            format!("{keep_map}\nc.addShortcode(\"s\", () => {{ k.x = 5; return \"g\"; }});"),
            format!("{kept}{{% s %}}{SHOWS}"),
        ),
    ] {
        a_lost_change_is_refused(&config, &template);
    }
}

/// A change that doesn't go through the Map's own methods. Real 11ty 3.1.8 prints `ok15` for the
/// first two, and `ok2` where the prototype's `set` adds a key.
#[test]
fn a_change_without_the_maps_methods_is_refused() {
    if !has_node() {
        return;
    }
    for change in [
        "m.x = 5",
        "Object.defineProperty(m, \"x\", { value: 5 })",
        "Map.prototype.set.call(m, \"b\", 2)",
        "Map.prototype.set.call(m, \"a\", 2)",
        "Map.prototype.clear.call(m)",
        "m.get = () => 5",
        "Object.setPrototypeOf(m, null)",
    ] {
        let out = a_lost_change_is_refused(
            &format!(
                "c.addFilter(\"f\", (l) => {{ const m = l[0].data.meta.links; {change}; return \"ok\"; }});"
            ),
            &format!("{{{{ collections.post | f }}}}{SHOWS}"),
        );
        assert!(
            out.contains("changes the data it is given"),
            "{change}: {out}"
        );
    }
}

/// Nobody waits for the callback, so an error thrown in it would end Node.
#[test]
fn a_use_in_a_timer_is_refused_and_names_the_function() {
    if !has_node() {
        return;
    }
    for used in ["m.set(\"b\", 2)", "m.get(\"a\")"] {
        for later in [
            format!("setTimeout(() => {used}, 0)"),
            format!("Promise.resolve().then(() => {used})"),
        ] {
            let out = a_lost_change_is_refused(
                &format!(
                    "c.addFilter(\"f\", function tick(l) {{ const m = l[0].data.meta.links; {later}; return \"ok\"; }});"
                ),
                &format!("{{{{ collections.post | f }}}}{SHOWS}"),
            );
            assert!(out.contains("`tick`"), "{later}: {out}");
        }
        // The call is still waiting.
        let out = a_lost_change_is_refused(
            &format!(
                "c.addAsyncFilter(\"f\", async function tick(l) {{ const m = l[0].data.meta.links; await new Promise((r) => setTimeout(() => {{ {used}; r(); }}, 0)); return \"ok\"; }});"
            ),
            &format!("{{{{ collections.post | f }}}}{SHOWS}"),
        );
        assert!(out.contains("`tick`"), "{used}: {out}");
    }
}

/// A function that comes to the Map by another way than its arguments.
#[test]
fn a_change_through_ctx_or_computed_data_is_refused() {
    if !has_node() {
        return;
    }
    a_lost_change_is_refused(
        "c.addFilter(\"f\", function (s) { this.ctx.meta.links.set(\"b\", 2); return s; });",
        &format!("{{{{ \"ok\" | f }}}}{SHOWS}"),
    );
    a_lost_change_is_refused(
        "c.addGlobalData(\"eleventyComputed\", { n: (d) => { d.meta.links.set(\"b\", 2); return \"ok\"; } });",
        &format!("{{{{ n }}}}{SHOWS}"),
    );
}

/// A JavaScript template that changes the Map and prints it itself is right without following it.
#[test]
fn a_javascript_template_may_change_the_map_it_prints() {
    if !has_node() {
        return;
    }
    let page = "module.exports = class { data() { return { permalink: \"/own/\" }; } render(d) { d.meta.links.set(\"b\", 2); return String(d.meta.links.size); } };";
    let t = site("", &[("src/own.11ty.js", page)]);
    let o = build(&t);
    assert!(o.status.success(), "{}", text(&o));
    let got = fs::read_to_string(t.path().join("_site/own/index.html"))
        .or_else(|_| fs::read_to_string(t.path().join("_site/own")))
        .unwrap();
    assert_eq!(got, "2");

    // With a filter that was handed the Map, whichever comes first, one of the two is refused.
    let t = site(
        HEAD,
        &[
            ("src/own.11ty.js", page),
            (
                "src/head.njk",
                "{% for p in collections.post | head(1) %}{{ p.url }},{% endfor %}",
            ),
        ],
    );
    let o = build(&t);
    assert!(!o.status.success(), "{}", text(&o));
    assert!(
        text(&o).contains("own.11ty.js") || text(&o).contains("head.njk"),
        "{}",
        text(&o)
    );
}
