//! 11ty copies what the config and its plugins registered into its own config before it emits
//! any event, so what an event handler registers is never read, but for what 11ty reads from
//! `eleventyConfig` itself (brrrty#1148). Every expected page is what 11ty 3.1.8 wrote.

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

fn has_node() -> bool {
    let ok = Command::new("node").arg("--version").output().is_ok();
    assert!(ok || std::env::var_os("CI").is_none(), "CI needs node");
    ok
}

fn site(files: &[(&str, &str)]) -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    let rhai = ("brrrty.config.rhai", "config.set_js_config(\"node\");\n");
    for (rel, body) in files.iter().chain([&rhai]) {
        let p = t.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }
    t
}

fn build(dir: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(dir)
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

fn page(t: &tempfile::TempDir, rel: &str) -> String {
    fs::read_to_string(t.path().join("_site").join(rel)).unwrap()
}

#[test]
fn a_transform_added_in_an_eleventy_config_handler_does_not_run() {
    if !has_node() {
        return;
    }
    let t = site(&[
        (
            "eleventy.config.js",
            r#"module.exports = (c) => {
  c.on("eleventy.config", () => { c.addTransform("late", (h) => h.replace("<p>", "<p>late ")); });
};"#,
        ),
        ("index.njk", "<p></p>"),
    ]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(page(&t, "index.html"), "<p></p>");
    let out = text(&o);
    assert_eq!(out.matches("`addTransform`").count(), 1, "{out}");
}

#[test]
fn what_a_handler_registers_is_not_read_but_its_collections_are() {
    if !has_node() {
        return;
    }
    let body = "{{ 1 | uni }} {% sc %} {% pair %}x{% endpair %} [{{ gdata }}] \
                {{ collections.a.length }}{{ collections.b.length }}{{ collections.c.length }}";
    let t = site(&[
        (
            "eleventy.config.js",
            r#"module.exports = (c) => {
  const add = (w) => {
    c.addFilter("uni", () => w);
    c.addShortcode("sc", () => w);
    c.addPairedShortcode("pair", () => w);
    c.addJavaScriptFunction("jsf", () => w);
    c.addGlobalData("gdata", w);
    c.addLayoutAlias("al", w + ".njk");
    c.addTransform("t-" + w, (h) => `${h}[${w}]`);
  };
  add("early");
  c.on("eleventy.config", () => {
    add("late");
    // Both chain, ignored or not.
    c.addPassthroughCopy("copied.txt").addGlobalData("other", 1);
    c.pathPrefix = "/sub/";
    c.addCollection("a", () => [1, 2, 3]);
  });
  c.on("eleventy.extensionmap", () => {
    c.addTransform("map", (h) => h + "[map]");
    c.addCollection("b", () => [1, 2]);
  });
  c.on("eleventy.directories", () => {
    c.addTransform("dirs", (h) => h + "[dirs]");
    c.addCollection("c", () => [1]);
  });
  c.on("eleventy.before", () => {
    add("before");
    c.addTransform("before2", (h) => h + "[before]");
  });
};"#,
        ),
        ("n.njk", body),
        (
            "l.liquid",
            "{{ 1 | uni }} {% sc %} {% pair %}x{% endpair %} [{{ gdata }}] {{ collections.a.size }}",
        ),
        (
            "j.11ty.js",
            r#"module.exports = class { render(d) { return [this.uni(1), this.jsf(1), this.sc(), this.pair("x"), d.gdata].join(" "); } };"#,
        ),
        ("al.njk", "---\nlayout: al\n---\nbody"),
        ("_includes/early.njk", "early layout: {{ content }}"),
        ("_includes/late.njk", "late layout: {{ content }}"),
        ("u.njk", "{{ '/a/' | url }}"),
        ("copied.txt", "c"),
    ]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        page(&t, "n/index.html"),
        "early early early [early] 321[early]"
    );
    assert_eq!(
        page(&t, "l/index.html"),
        "early early early [early] 3[early]"
    );
    assert_eq!(
        page(&t, "j/index.html"),
        "early early early early early[early]"
    );
    assert_eq!(page(&t, "al/index.html"), "early layout: body[early]");
    assert_eq!(page(&t, "u/index.html"), "/a/[early]");
    assert!(!t.path().join("_site/copied.txt").exists());
}

#[test]
fn a_new_name_a_handler_adds_is_unknown_to_templates_but_not_to_get_filter() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = (c) => {
  c.on("eleventy.config", () => { c.addFilter("nf", () => "late"); });
  c.addFilter("got", (name) => c.getFilter(name)());
};"#;
    let t = site(&[
        ("eleventy.config.js", config),
        ("index.njk", "{{ 'nf' | got }}"),
    ]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(page(&t, "index.html"), "late");
    fs::write(t.path().join("bad.njk"), "{{ 1 | nf }}").unwrap();
    let o = build(t.path());
    assert!(!o.status.success(), "{}", text(&o));
}

#[test]
fn url_transforms_a_handler_adds_apply() {
    if !has_node() {
        return;
    }
    let t = site(&[
        (
            "eleventy.config.js",
            r#"module.exports = (c) => {
  c.on("eleventy.config", () => { c.addUrlTransform(() => "/changed/"); });
};"#,
        ),
        ("index.njk", "{{ page.url }}"),
    ]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(page(&t, "index.html"), "/changed/");
}

const INIT_EVENTS: [&str; 3] = [
    "eleventy.config",
    "eleventy.extensionmap",
    "eleventy.directories",
];

/// A site whose config runs `early`, then `late` in a handler of `event`.
fn late(
    event: &str,
    early: &str,
    late: &str,
    files: &[(&str, &str)],
) -> (tempfile::TempDir, Output) {
    let config = format!(
        "module.exports = (c) => {{\n{early}\nc.on(\"{event}\", () => {{\n{late}\n}});\n}};"
    );
    let mut all = vec![("eleventy.config.js", config.as_str())];
    all.extend_from_slice(files);
    let t = site(&all);
    let o = build(t.path());
    (t, o)
}

/// 11ty keeps `dataExtensions` as the same `Map`.
#[test]
fn a_data_extension_an_init_handler_adds_is_read() {
    if !has_node() {
        return;
    }
    for event in INIT_EVENTS {
        let (t, o) = late(
            event,
            "",
            r#"c.addDataExtension("txt2", (s) => ({ v: s.trim() }));"#,
            &[("_data/d.txt2", "value\n"), ("index.njk", "[{{ d.v }}]")],
        );
        assert!(o.status.success(), "{event}: {}", text(&o));
        assert_eq!(page(&t, "index.html"), "[value]", "{event}");
        assert!(!text(&o).contains("does nothing"), "{}", text(&o));
    }
}

/// 11ty keeps `extensionMap` as the same `Set`, and reads it once, between the first two events.
#[test]
fn an_extension_is_a_template_only_when_the_eleventy_config_handler_adds_it() {
    if !has_node() {
        return;
    }
    let add = r#"c.addExtension("foo", { compile: (s) => () => "foo " + s });"#;
    let formats = r#"c.setTemplateFormats(["njk", "foo"]);"#;
    let files = [("f.foo", "body"), ("index.njk", "i")];
    for event in INIT_EVENTS.iter().chain(&["eleventy.before"]) {
        let (t, o) = late(event, formats, add, &files);
        assert!(o.status.success(), "{event}: {}", text(&o));
        let init = *event != "eleventy.before";
        if *event == "eleventy.config" {
            assert_eq!(page(&t, "f/index.html"), "foo body");
            assert!(!text(&o).contains("does nothing"), "{}", text(&o));
        } else {
            assert_eq!(page(&t, "f.foo"), "body", "{event}");
            assert!(!t.path().join("_site/f/index.html").exists(), "{event}");
            assert_eq!(text(&o).contains("`addExtension`"), init, "{}", text(&o));
        }
    }
    // The format itself is not read any more.
    let both = format!("{add} c.addTemplateFormats(\"foo\");");
    let (t, o) = late("eleventy.config", "", &both, &files);
    assert!(o.status.success(), "{}", text(&o));
    assert!(!t.path().join("_site/f/index.html").exists());
    assert!(!t.path().join("_site/f.foo").exists());
}

/// 11ty reads the `Set` again for the engine of a format it already has, so there a late one
/// does replace it, which Brrrty doesn't do at any time.
#[test]
fn a_built_in_format_replaced_late_is_refused() {
    if !has_node() {
        return;
    }
    for event in ["eleventy.extensionmap", "eleventy.before"] {
        let (_t, o) = late(
            event,
            "",
            r#"c.addExtension("njk", { compile: (s) => () => "over " + s });"#,
            &[("index.njk", "i")],
        );
        assert!(!o.status.success(), "{event}: {}", text(&o));
        assert!(text(&o).contains("addExtension"), "{event}: {}", text(&o));
    }
}

/// 11ty keeps the list of an engine's amendments when the config made one.
#[test]
fn a_late_amendment_runs_only_after_an_earlier_one() {
    if !has_node() {
        return;
    }
    let library = r#"const lib = { disable() {}, set() {}, tag: "", render(s) { return this.tag + s; } };
c.setLibrary("md", lib);"#;
    let amended = format!("{library}\nc.amendLibrary(\"md\", (l) => {{ l.tag += \"early \"; }});");
    let add = r#"c.amendLibrary("MD", (l) => { l.tag += "late "; });"#;
    let files = [("index.md", "x")];
    for event in INIT_EVENTS.iter().chain(&["eleventy.before"]) {
        let (t, o) = late(event, &amended, add, &files);
        assert!(o.status.success(), "{event}: {}", text(&o));
        assert_eq!(page(&t, "index.html"), "early late x", "{event}");
        assert!(!text(&o).contains("does nothing"), "{}", text(&o));
    }
    let (t, o) = late("eleventy.config", library, &format!("{add}\n{add}"), &files);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(page(&t, "index.html"), "x");
    assert!(text(&o).contains("`amendLibrary`"), "{}", text(&o));
    // With no library of its own, the site needs no `markdown-it` for an amendment 11ty ignores.
    let (t, o) = late("eleventy.config", "", add, &files);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(page(&t, "index.html").trim(), "<p>x</p>");
}

/// What decides is when the method is called, not when the config took it.
#[test]
fn a_method_the_config_took_before_is_late_when_called_late() {
    if !has_node() {
        return;
    }
    let (t, o) = late(
        "eleventy.config",
        r#"const add = c.addTransform.bind(c);
const { addFilter } = c;
addFilter("uni", () => "early");"#,
        r#"add("late", (h) => h + "[late]"); addFilter("uni", () => "late");"#,
        &[("index.njk", "{{ 1 | uni }}")],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(page(&t, "index.html"), "early");
    let out = text(&o);
    assert!(out.contains("`addTransform`, `addFilter`"), "{out}");
}

/// 11ty 3 queues a late plugin and never runs it, but an `immediate` one; 11ty 2 runs both.
#[test]
fn a_late_plugin_runs_when_11ty_runs_it() {
    if !has_node() {
        return;
    }
    let add = r#"c.addPlugin((p) => { p.addCollection("q", () => [1, 2]); });"#;
    let now = r#"c.addPlugin((p) => { p.addCollection("a", () => [1, 2]); p.addTransform("t", (h) => h + "[t]"); }, { immediate: true });"#;
    let body = "{{ collections.a.length }}[{{ collections.q.length }}]";
    let (t, o) = late(
        "eleventy.config",
        "",
        &format!("{now}{add}"),
        &[("index.njk", body)],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(page(&t, "index.html"), "2[]");
    assert!(
        text(&o).contains("`addTransform`, `addPlugin`"),
        "{}",
        text(&o)
    );
    let (t, o) = late("eleventy.config", "", now, &[("index.njk", body)]);
    assert_eq!(page(&t, "index.html"), "2[]");
    assert!(!text(&o).contains("`addPlugin`"), "{}", text(&o));
    let installed = (
        "node_modules/@11ty/eleventy/package.json",
        r#"{"version":"2.0.1"}"#,
    );
    let (t, o) = late(
        "eleventy.config",
        "",
        &format!("{now}{add}"),
        &[
            ("index.njk", body),
            installed,
            ("node_modules/@11ty/eleventy/index.js", ""),
        ],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(page(&t, "index.html"), "2[2]");
    assert!(!text(&o).contains("`addPlugin`"), "{}", text(&o));
}

/// 11ty skips a bundle it has. A new one it half adds: its shortcode is unknown, and a page's
/// `bundle` export fills it.
#[test]
fn a_late_bundle_is_ignored_when_the_config_has_it_and_refused_when_new() {
    if !has_node() {
        return;
    }
    let (t, o) = late(
        "eleventy.config",
        r#"c.addBundle("css");"#,
        r#"c.addBundle("css", { transforms: [() => "late"] });"#,
        &[(
            "index.njk",
            "{% css %}a{}{% endcss %}<style>{% getBundle \"css\" %}</style>",
        )],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(page(&t, "index.html"), "<style>a{}</style>");
    for event in ["eleventy.config", "eleventy.before"] {
        let (_t, o) = late(event, "", r#"c.addBundle("new");"#, &[("index.njk", "x")]);
        assert!(!o.status.success(), "{event}: {}", text(&o));
        assert!(text(&o).contains("addBundle"), "{event}: {}", text(&o));
    }
}

/// A method Brrrty doesn't know is refused by name, late as well.
#[test]
fn a_late_call_brrrty_does_not_know_is_refused() {
    if !has_node() {
        return;
    }
    for event in ["eleventy.config", "eleventy.before"] {
        let (_t, o) = late(event, "", "c.addSomethingNew(1);", &[("index.njk", "x")]);
        assert!(!o.status.success(), "{event}: {}", text(&o));
        assert!(
            text(&o).contains("addSomethingNew"),
            "{event}: {}",
            text(&o)
        );
    }
}

/// What only sets up 11ty's watcher, its server or its checks builds the same pages whenever it is
/// called.
#[test]
fn a_harmless_method_called_late_does_not_stop_the_build() {
    if !has_node() {
        return;
    }
    let names: Vec<&str> = brrrty_node::harmless_methods()
        .iter()
        .copied()
        .filter(|m| ["add", "set", "amend"].iter().any(|p| m.starts_with(p)))
        .collect();
    assert!(names.contains(&"setWatchThrottleWaitTime"), "{names:?}");
    let refused_in = |event: &str| {
        let mut refused = Vec::new();
        for name in &names {
            let (t, o) = late(
                event,
                "",
                &format!("c.{name}({{}});"),
                &[("index.njk", "w")],
            );
            if !o.status.success() || page(&t, "index.html") != "w" {
                refused.push(format!("{name} in {event}"));
            }
        }
        refused
    };
    let refused = std::thread::scope(|s| {
        let init = s.spawn(|| refused_in("eleventy.config"));
        let mut all = refused_in("eleventy.before");
        all.extend(init.join().unwrap());
        all
    });
    assert!(refused.is_empty(), "{refused:?}");
}

/// `eleventyConfig` gives back what a handler set on it; 11ty's own config, which pages, events
/// and custom formats get, was made before.
#[test]
fn a_property_a_handler_sets_is_read_back_but_not_built_with() {
    if !has_node() {
        return;
    }
    let early = r#"let built, seen;
c.setTemplateFormats(["njk", "foo"]);
c.addExtension("foo", { compile() { const { pathPrefix, dir } = this.config; return () => `${pathPrefix} ${dir.output}`; } });
c.on("eleventy.config", (t) => { built = t; });
c.on("eleventy.before", ({ dir }) => { seen = dir.output; });
c.addFilter("said", () => [c.pathPrefix, built.getPathPrefix(), c.dir.output, seen].join(" "));"#;
    let set = r#"c.pathPrefix = "/sub/"; c.dir = { input: "x", output: "y" };"#;
    for event in ["eleventy.config", "eleventy.before"] {
        let (t, o) = late(
            event,
            early,
            set,
            &[
                ("index.njk", "{{ 1 | said }} {{ '/a/' | url }}"),
                ("f.foo", "x"),
            ],
        );
        assert!(o.status.success(), "{event}: {}", text(&o));
        assert_eq!(page(&t, "index.html"), "/sub/ / y _site /a/", "{event}");
        assert_eq!(page(&t, "f/index.html"), "/ _site", "{event}");
    }
}

/// 11ty reads these from `eleventyConfig` after `eleventy.before` too. Brrrty has been sent what
/// the config gave by then, so a call it would lose is refused by name (brrrty#1494).
fn refused_before_the_build(method: &str, call: &str, files: &[(&str, &str)]) {
    for event in ["eleventy.before", "beforeBuild"] {
        let (_t, o) = late(event, "", call, files);
        let out = text(&o);
        assert!(!o.status.success(), "{event}: {out}");
        assert!(out.contains(&format!("`{method}`")), "{event}: {out}");
        assert!(out.contains("in the config function"), "{event}: {out}");
    }
}

#[test]
fn a_collection_a_before_handler_adds_is_refused() {
    if !has_node() {
        return;
    }
    refused_before_the_build(
        "addCollection",
        r#"c.addCollection("bc", () => [1, 2]);"#,
        &[("index.njk", "{{ collections.bc.length }}")],
    );
}

#[test]
fn a_data_extension_a_before_handler_adds_is_refused() {
    if !has_node() {
        return;
    }
    refused_before_the_build(
        "addDataExtension",
        r#"c.addDataExtension("txt2", (s) => ({ v: s.trim() }));"#,
        &[("_data/d.txt2", "value\n"), ("index.njk", "[{{ d.v }}]")],
    );
}

#[test]
fn a_url_transform_a_before_handler_adds_is_refused() {
    if !has_node() {
        return;
    }
    refused_before_the_build(
        "addUrlTransform",
        r#"c.addUrlTransform(() => "/changed/");"#,
        &[("index.njk", "{{ page.url }}")],
    );
}

#[test]
fn a_date_parser_a_before_handler_adds_is_refused() {
    if !has_node() {
        return;
    }
    refused_before_the_build(
        "addDateParsing",
        r#"c.addDateParsing(() => new Date(0));"#,
        &[(
            "index.njk",
            "---\ndate: 2020-01-01\n---\n{{ page.date.getTime() }}",
        )],
    );
}

#[test]
fn a_handler_that_catches_the_refusal_still_stops_the_build() {
    if !has_node() {
        return;
    }
    let (_t, o) = late(
        "eleventy.before",
        "",
        r#"try { c.addCollection("bc", () => [1]); } catch {}"#,
        &[("index.njk", "x")],
    );
    assert!(!o.status.success(), "{}", text(&o));
    assert!(text(&o).contains("`addCollection`"), "{}", text(&o));
}

/// Where the config registered one itself, Brrrty runs the list or map the handler adds to.
#[test]
fn a_before_handler_adds_to_what_the_config_registered() {
    if !has_node() {
        return;
    }
    for (early, add, files, expected) in [
        (
            r#"c.addUrlTransform(() => undefined);"#,
            r#"c.addUrlTransform(() => "/changed/");"#,
            vec![("index.njk", "{{ page.url }}")],
            "/changed/",
        ),
        (
            r#"c.addDateParsing(() => undefined);"#,
            r#"c.addDateParsing(() => new Date(0));"#,
            vec![(
                "index.njk",
                "---\ndate: 2020-01-01\n---\n{{ page.date.getTime() }}",
            )],
            "0",
        ),
        (
            r#"c.addDataExtension("txt2", () => ({ v: "early" }));"#,
            r#"c.addDataExtension("txt2", (s) => ({ v: s.trim() }));"#,
            vec![("_data/d.txt2", "value\n"), ("index.njk", "{{ d.v }}")],
            "value",
        ),
    ] {
        let (t, o) = late("eleventy.before", early, add, &files);
        assert!(o.status.success(), "{add}: {}", text(&o));
        assert_eq!(page(&t, "index.html"), expected, "{add}");
    }
}

/// The build is over by the after events: 11ty reads nothing they add, and neither does Brrrty.
#[test]
fn an_after_handler_that_adds_a_collection_does_not_stop_the_build() {
    if !has_node() {
        return;
    }
    let (t, o) = late(
        "eleventy.after",
        "",
        r#"c.addCollection("bc", () => [1]);"#,
        &[("index.njk", "x")],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(page(&t, "index.html"), "x");
}
