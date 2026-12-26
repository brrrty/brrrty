//! `addLiquidTag` in the JS config: a template that uses the tag renders with the site's own
//! LiquidJS, in Node. What it writes is compared with 11ty's in the `js-config-liquid-tags`
//! fixture; these are the edges: errors, refusals, and what Brrrty adds to that engine.

#![cfg(unix)]

use std::fs;
use std::path::Path;
use std::process::Command;

const HI: &str = r#"c.addLiquidTag("hi", () => ({ render: () => "HI" }));"#;

/// The npm packages of the `js-config-liquid-tags` fixture (11ty 3.1.8 and its LiquidJS),
/// installed there when they aren't yet; `None` when they can't be.
fn packages() -> Option<std::path::PathBuf> {
    static ONCE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let site = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/js-config-liquid-tags/site");
    let modules = site.join("node_modules");
    let ready = *ONCE.get_or_init(|| {
        let ci = std::env::var_os("CI").is_some();
        if Command::new("node").arg("--version").output().is_err() {
            assert!(!ci, "CI needs Node");
            eprintln!("skipped: no node on PATH");
            return false;
        }
        if modules.join("liquidjs/package.json").is_file() {
            return true;
        }

        let out = Command::new("npm")
            .args(["ci", "--ignore-scripts", "--no-audit", "--no-fund"])
            .current_dir(&site)
            .output();
        let ok = matches!(&out, Ok(o) if o.status.success());
        assert!(ok || !ci, "npm ci failed: {out:?}");
        ok
    });
    ready.then_some(modules)
}

struct Site(tempfile::TempDir);

impl Site {
    /// A site whose config function has `config` as its body, with `files` under `src`.
    fn new(config: &str, rhai: &str, files: &[(&str, &str)]) -> Site {
        let t = tempfile::tempdir().unwrap();
        let write = |rel: &str, body: &str| {
            let p = t.path().join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, body).unwrap();
        };
        write(
            "brrrty.config.rhai",
            &format!("config.set_js_config(\"node\");\n{rhai}\n"),
        );
        write(
            "eleventy.config.js",
            &format!("module.exports = function (c) {{\n{config}\n}};\n"),
        );
        for (rel, body) in files {
            write(&format!("src/{rel}"), body);
        }
        Site(t)
    }

    /// Builds with the npm `modules`; what it said, and whether it succeeded.
    fn build(&self, modules: Option<&Path>) -> (bool, String) {
        if let Some(m) = modules {
            std::os::unix::fs::symlink(m, self.0.path().join("node_modules")).unwrap();
        }
        let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
            .current_dir(self.0.path())
            .args(["build", "--input", "src"])
            .env_remove("BRRRTY_NODE")
            .env_remove("SOURCE_DATE_EPOCH")
            .env("COLUMNS", "1000")
            .output()
            .expect("run brrrty");
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        );
        // Messages wrap with a margin: read them as one line.
        let text = text
            .split_whitespace()
            .filter(|w| *w != "│")
            .collect::<Vec<_>>()
            .join(" ");
        (o.status.success(), text)
    }

    fn page(&self, name: &str) -> String {
        fs::read_to_string(self.0.path().join("_site").join(name)).unwrap_or_default()
    }
}

#[test]
fn a_tag_in_a_partial_or_only_named_at_render_is_found() {
    let Some(m) = packages() else { return };
    let s = Site::new(
        HI,
        "",
        &[
            (
                "a.liquid",
                "{% assign f = 'p' %}{% include f %}{% liquid\n hi\n%}",
            ),
            ("b.liquid", "{% layout 'q' %}{% block m %}in{% endblock %}"),
            // `one` and `two` include each other, and only `two` reaches the tag.
            ("c.liquid", "{% include 'one', stop: false %}"),
            ("_includes/p.liquid", "[{%- hi-%} ]"),
            ("_includes/q.liquid", "<{% block m %}{% endblock %}{%hi%}>"),
            (
                "_includes/one.liquid",
                "1{% unless stop %}{% include 'two' %}{% endunless %}",
            ),
            (
                "_includes/two.liquid",
                "2{% include 'one', stop: true %}{% include 'p' %}",
            ),
        ],
    );
    let (ok, text) = s.build(Some(&m));
    assert!(ok, "{text}");
    assert_eq!(s.page("a/index.html"), "[HI]HI");
    assert_eq!(s.page("b/index.html"), "<inHI>");
    assert_eq!(s.page("c/index.html"), "121[HI]");
}

#[test]
fn an_error_names_the_file_and_line_it_is_in() {
    let Some(m) = packages() else { return };
    let s = Site::new(
        r#"c.addLiquidTag("hi", () => ({ render() { throw new Error("no good"); } }));"#,
        "",
        &[
            ("a.liquid", "---\nx: 1\n---\none\ntwo {% hi %}"),
            ("b.liquid", "{% include 'p' %}"),
            ("c.liquid", "{% hi %}{{ x | nofilter }}"),
            ("_includes/p.liquid", "l1\n  {% hi %}"),
        ],
    );
    let (ok, text) = s.build(Some(&m));
    assert!(!ok, "{text}");
    assert!(text.contains("× no good"), "{text}");
    assert!(text.contains("[src/a.liquid:5:5]"), "{text}");
    assert!(
        text.contains("no good while rendering src/b.liquid"),
        "{text}"
    );
    assert!(text.contains("[src/_includes/p.liquid:2:3]"), "{text}");
    assert!(text.contains("undefined filter: nofilter"), "{text}");
}

#[test]
fn a_tag_that_changes_the_sites_data_is_refused() {
    let Some(m) = packages() else { return };
    let s = Site::new(
        r#"c.addLiquidTag("put", () => ({ render(ctx) { ctx.getSync(["o"]).z = 1; return ""; } }));"#,
        "",
        &[("a.liquid", "---\no: {a: 1}\n---\n{% put %}{{ o.z }}")],
    );
    let (ok, text) = s.build(Some(&m));
    assert!(!ok, "{text}");
    assert!(
        text.contains(
            "this template, or a tag, filter or shortcode it uses, changes the data it is given"
        ),
        "{text}"
    );
    assert!(!text.contains("brrrty-worker-source"), "{text}");
}

/// `{% put key value %}` writes to the top level of the data it renders with.
const PUT: &str = r#"c.addLiquidTag("put", () => ({
  parse(t) { [this.k, this.v] = t.args.split(" "); },
  render(ctx) { ctx.environments[this.k] = this.v; return ""; },
}));"#;

/// 11ty goes by these keys of a page's data after its content rendered: `layout` picks the layout,
/// `page` is what the transforms get. (What layouts read is in the `js-config-liquid-tag-writes`
/// fixtures.)
#[test]
fn a_tag_that_writes_a_key_11ty_goes_by_is_refused_by_name() {
    let Some(m) = packages() else { return };
    let s = Site::new(
        PUT,
        "",
        &[
            ("a.liquid", "{% put layout l.liquid %}a"),
            ("b.liquid", "{% put page x %}b"),
            (
                "c.liquid",
                "---\nlayout: l.liquid\n---\n{% put content x %}c",
            ),
            ("d.liquid", "{% put collections x %}d"),
            ("_includes/l.liquid", "<{{ content }}>"),
        ],
    );
    let (ok, text) = s.build(Some(&m));
    assert!(!ok, "{text}");
    for key in ["layout", "page", "content", "collections"] {
        assert!(
            text.contains(&format!("writes to `{key}` in the page's data")),
            "{key}: {text}"
        );
    }
}

/// What 11ty 3.1.8 writes for the page. It is out of the collections because Brrrty can't tell which
/// of them a JavaScript layout reads.
#[test]
fn a_javascript_layout_gets_what_a_tag_wrote() {
    let Some(m) = packages() else { return };
    let s = Site::new(
        PUT,
        "",
        &[
            (
                "a.liquid",
                "---\nlayout: j.11ty.js\ntitle: orig\neleventyExcludeFromCollections: true\n---\n{% put title W %}{% put zed Z %}{{ title }}",
            ),
            (
                "_includes/j.11ty.js",
                "module.exports = (d) => `<${d.content}|${d.title}|${d.zed}>`;",
            ),
        ],
    );
    let (ok, text) = s.build(Some(&m));
    assert!(ok, "{text}");
    assert_eq!(s.page("a/index.html"), "<W|W|Z>");
}

/// In 11ty the page's content, its layouts and the collections then have what the tag wrote.
#[test]
fn a_tag_that_writes_data_from_a_permalink_or_computed_data_is_refused() {
    let Some(m) = packages() else { return };
    let s = Site::new(
        PUT,
        "",
        &[
            (
                "a.liquid",
                "---\npermalink: \"a{% put title P %}/index.html\"\n---\n{{ title }}",
            ),
            (
                "b.liquid",
                "---\neleventyComputed:\n  other: \"{% put title C %}o\"\n---\n{{ title }}",
            ),
        ],
    );
    let (ok, text) = s.build(Some(&m));
    assert!(!ok, "{text}");
    assert_eq!(
        text.matches("writes to `title` in the data it renders with")
            .count(),
        2,
        "{text}"
    );
}

/// The collections hold each page's data itself: every layout renders after every content, so it
/// sees what a tag wrote, and so does the content of a page rendered after the tag's.
#[test]
fn a_page_that_may_read_what_a_tag_wrote_through_collections_is_refused() {
    let Some(m) = packages() else { return };
    let list = "{% for p in collections.t %}{{ p.data.title }}{% endfor %}";
    let other = "{% for p in collections.u %}{{ p.data.title }}{% endfor %}";
    let s = Site::new(
        PUT,
        "",
        &[
            ("before.liquid", list),
            (
                "m.liquid",
                "---\ntags: t\ntitle: orig\n---\n{% put title W %}{{ title }}",
            ),
            ("u.liquid", "---\ntags: u\ntitle: U\n---\nu"),
            ("v.liquid", other),
            ("w.liquid", "---\nlayout: u.liquid\n---\nw"),
            ("y.liquid", "---\nlayout: t.liquid\n---\ny"),
            ("z.liquid", list),
            ("_includes/t.liquid", list),
            ("_includes/u.liquid", other),
        ],
    );
    let (ok, text) = s.build(Some(&m));
    assert!(!ok, "{text}");
    for refused in ["y", "z"] {
        assert_eq!(s.page(&format!("{refused}/index.html")), "", "{text}");
        assert!(text.contains(&format!("src/{refused}.liquid")), "{text}");
    }
    assert!(
        text.contains("reads the collection `t`, which holds src/m.liquid"),
        "{text}"
    );
    assert_eq!(s.page("before/index.html"), "orig");
    assert_eq!(s.page("m/index.html"), "W");
    assert_eq!(s.page("v/index.html"), "U");
    assert_eq!(s.page("w/index.html"), "U");
}

/// `{% add key %}` appends a `+` to a top-level value, so a page that renders twice shows it.
const ADD: &str = r#"c.addLiquidTag("add", () => ({
  parse(t) { this.k = t.args.trim(); },
  render(ctx) { ctx.environments[this.k] = (ctx.environments[this.k] ?? "") + "+"; return ""; },
}));"#;

const CONTENT_OF_T: &str = "{% for p in collections.t %}{{ p.templateContent }}{% endfor %}";
const TITLES_OF_T: &str = "{% for p in collections.t %}{{ p.data.title }}{% endfor %}";
const TITLES_OF_U: &str = "{% for p in collections.u %}{{ p.data.title }}{% endfor %}";

/// Whether the problem `what` is reported for the page `src/{name}.liquid`, which isn't written.
fn assert_refused(s: &Site, text: &str, name: &str, what: &str) {
    assert_eq!(s.page(&format!("{name}/index.html")), "", "{name}: {text}");
    assert!(
        text.contains(&format!("src/{name}.liquid: {what}")),
        "{name}: {text}"
    );
}

/// 11ty renders a page that reads content that isn't there yet again, after every other page, so it
/// then sees what a later page wrote. (11ty 3.1.8: `a` is `W|W`, `c` is `orig`, the rest `W`.)
#[test]
fn a_page_that_renders_again_after_a_write_is_refused() {
    let Some(m) = packages() else { return };
    let content_of_r = "{% for p in collections.r %}{{ p.templateContent }}{% endfor %}";
    let s = Site::new(
        PUT,
        "",
        &[
            ("a.liquid", &format!("{TITLES_OF_T}|{CONTENT_OF_T}")),
            ("c.liquid", TITLES_OF_T),
            (
                "m.liquid",
                "---\ntags: t\ntitle: orig\n---\n{% put title W %}{{ title }}",
            ),
            // What shows a refused page's content, in its own or in its layout, has it wrong too.
            ("r.liquid", &format!("---\ntags: r\n---\n{TITLES_OF_T}")),
            ("s.liquid", content_of_r),
            ("u.liquid", "---\nlayout: l.liquid\n---\nu"),
            ("_includes/l.liquid", content_of_r),
        ],
    );
    let (ok, text) = s.build(Some(&m));
    assert!(!ok, "{text}");
    for reader in ["a", "r"] {
        assert_refused(
            &s,
            &text,
            reader,
            "this page reads the collection `t`, which holds src/m.liquid",
        );
    }
    for shows in ["s", "u"] {
        assert_refused(
            &s,
            &text,
            shows,
            "this page reads `templateContent` of src/r.liquid",
        );
    }
    assert_eq!(s.page("c/index.html"), "orig");
    assert_eq!(s.page("m/index.html"), "W");
}

/// The second render starts from what the first one left. (11ty 3.1.8: `a` is `<o++|o++M>`, `n` is
/// `<2|1M>`, `net` is `WMo`.)
#[test]
fn a_page_that_writes_and_renders_twice_is_refused_by_name() {
    let Some(m) = packages() else { return };
    let s = Site::new(
        &format!("{PUT}{ADD}"),
        "",
        &[
            (
                "a.liquid",
                &format!(
                    "---\ntitle: o\nlayout: l.liquid\n---\n{{% add title %}}{{{{ title }}}}{CONTENT_OF_T}"
                ),
            ),
            (
                "n.liquid",
                &format!("{{% add zed %}}{{% increment n %}}{CONTENT_OF_T}"),
            ),
            // It puts the value back, but the first try stops before that.
            (
                "net.liquid",
                &format!(
                    "---\ntags: u\ntitle: o\n---\n{{{{ title }}}}{{% put title W %}}{CONTENT_OF_T}{{% put title o %}}{{{{ title }}}}"
                ),
            ),
            ("o.liquid", TITLES_OF_U),
            ("t.liquid", "---\ntags: t\nlayout: l.liquid\n---\nM"),
            ("_includes/l.liquid", "<{{ title }}|{{ content }}>"),
        ],
    );
    let (ok, text) = s.build(Some(&m));
    assert!(!ok, "{text}");
    for twice in ["a", "n", "net"] {
        assert_refused(
            &s,
            &text,
            twice,
            "a tag here writes to the page's data, and 11ty renders this page twice",
        );
    }
    assert_refused(
        &s,
        &text,
        "o",
        "this page reads the collection `u`, which holds src/net.liquid",
    );
    assert_eq!(s.page("t/index.html"), "<|M>");
}

/// Every page of a template renders again when one of them stops it, the ones before it included.
/// (11ty 3.1.8: `o++`, `o++M` and `o+`.)
#[test]
fn a_paginated_page_before_the_one_that_stops_is_refused_too() {
    let Some(m) = packages() else { return };
    let s = Site::new(
        ADD,
        "",
        &[
            (
                "a.liquid",
                &format!(
                    "---\npagination: {{data: n, size: 1, alias: x}}\nn: [1, 2, 3]\ntitle: o\ntags: b\npermalink: \"a/{{{{ x }}}}/\"\n---\n{{% add title %}}{{{{ title }}}}{{% if x == 2 %}}{CONTENT_OF_T}{{% endif %}}"
                ),
            ),
            (
                "z.liquid",
                "---\npagination: {data: n, size: 1}\nn: [1]\ntags: t\npermalink: z/\n---\nM",
            ),
        ],
    );
    let (ok, text) = s.build(Some(&m));
    assert!(!ok, "{text}");
    assert_eq!(text.matches("renders this page twice").count(), 2, "{text}");
    assert_eq!(s.page("a/1/index.html"), "");
    assert_eq!(s.page("a/2/index.html"), "");
    assert_eq!(s.page("a/3/index.html"), "o+");
    assert_eq!(s.page("z/index.html"), "M");
}

/// A page with no file is only a problem for the pages that show its content.
#[test]
fn a_page_without_a_file_that_shows_a_write_is_reported_when_a_page_shows_it() {
    let Some(m) = packages() else { return };
    let titles = format!("---\ntags: r\npermalink: false\n---\n{TITLES_OF_T}");
    let mut files = vec![
        (
            "m.liquid",
            "---\ntags: t\ntitle: orig\n---\n{% put title W %}{{ title }}",
        ),
        ("r.liquid", titles.as_str()),
    ];
    let (ok, text) = Site::new(PUT, "", &files).build(Some(&m));
    assert!(ok, "{text}");
    files.push((
        "s.liquid",
        "{% for p in collections.r %}{{ p.templateContent }}{% endfor %}",
    ));
    let s = Site::new(PUT, "", &files);
    let (ok, text) = s.build(Some(&m));
    assert!(!ok, "{text}");
    assert_refused(
        &s,
        &text,
        "s",
        "this page reads `templateContent` of src/r.liquid",
    );
    assert!(
        text.contains("src/r.liquid: this page reads the collection `t`"),
        "{text}"
    );
}

/// When 11ty renders a JavaScript template among the others depends on how fast it loads, so the page
/// that reads its content may render twice, and the template may come after the write.
#[test]
fn a_write_next_to_a_javascript_template_has_no_known_order() {
    let Some(m) = packages() else { return };
    let s = Site::new(
        &format!("{PUT}{ADD}"),
        "",
        &[
            (
                "a.liquid",
                &format!(
                    "---\neleventyExcludeFromCollections: true\n---\n{{% add n %}}{CONTENT_OF_T}"
                ),
            ),
            (
                "b.liquid",
                &format!(
                    "---\neleventyExcludeFromCollections: true\n---\n{CONTENT_OF_T}{{% add n %}}{{{{ n }}}}"
                ),
            ),
            (
                "j.11ty.js",
                "exports.data = { tags: 't' }; exports.render = () => 'J';",
            ),
        ],
    );
    let (ok, text) = s.build(Some(&m));
    assert!(!ok, "{text}");
    assert_refused(
        &s,
        &text,
        "a",
        "a tag here writes to the page's data, and 11ty may render this page twice",
    );
    assert_eq!(s.page("b/index.html"), "J+");
    assert_eq!(s.page("j/index.html"), "J");
}

/// 11ty shows `W` as the entry's title.
#[test]
fn a_feed_over_a_page_a_tag_wrote_to_is_refused() {
    let Some(m) = packages() else { return };
    let s = Site::new(
        PUT,
        r#"config.add_plugin("rss", #{ type: "atom", output_path: "/feed.xml", collection: #{ name: "t", limit: 0 }, metadata: #{ title: "T", subtitle: "S", language: "en", base: "https://example.com/", author: #{ name: "A" } } });"#,
        &[(
            "m.liquid",
            "---\ntags: t\ntitle: orig\ndate: 2020-01-01\n---\n{% put title W %}{{ title }}",
        )],
    );
    let (ok, text) = s.build(Some(&m));
    assert!(!ok, "{text}");
    assert_eq!(s.page("feed.xml"), "", "{text}");
    assert!(
        text.contains("this page reads the collection `t`, which holds src/m.liquid"),
        "{text}"
    );
    assert_eq!(s.page("m/index.html"), "W");
}

/// The first try stops at the content it reads, before the write: only the second one writes.
/// (11ty 3.1.8: `a` is `MNW`, `b` is `o`, `c` is `WMN`, `d` is `MN++`.)
#[test]
fn a_page_that_reads_content_and_then_writes_has_it_written_once() {
    let Some(m) = packages() else { return };
    let s = Site::new(
        &format!("{PUT}{ADD}"),
        "",
        &[
            (
                "a.liquid",
                &format!(
                    "---\ntags: u\ntitle: o\n---\n{CONTENT_OF_T}{{% put title W %}}{{{{ title }}}}"
                ),
            ),
            ("b.liquid", TITLES_OF_U),
            ("c.liquid", &format!("{TITLES_OF_U}{CONTENT_OF_T}")),
            (
                "d.liquid",
                "{% for p in collections.t %}{{ p.templateContent }}{% add n %}{% endfor %}{{ n }}",
            ),
            ("m.liquid", "---\ntags: t\n---\nM"),
            ("n.liquid", "---\ntags: t\n---\nN"),
        ],
    );
    let (ok, text) = s.build(Some(&m));
    assert!(!ok, "{text}");
    assert_eq!(s.page("a/index.html"), "MNW", "{text}");
    assert_eq!(s.page("b/index.html"), "o", "{text}");
    assert_eq!(s.page("d/index.html"), "MN++", "{text}");
    assert_refused(
        &s,
        &text,
        "c",
        "this page reads the collection `u`, which holds src/a.liquid",
    );
}

/// The render plugin's tags run in Brrrty's own Liquid only.
#[test]
fn the_render_plugins_tag_next_to_a_custom_one_is_refused_by_name() {
    let Some(m) = packages() else { return };
    let s = Site::new(
        &format!(r#"{HI} c.addPlugin(require("@11ty/eleventy").RenderPlugin);"#),
        "",
        &[
            (
                "a.liquid",
                "{% hi %}{% renderTemplate 'md' %}*a*{% endrenderTemplate %}",
            ),
            (
                "b.liquid",
                "{% renderTemplate 'md' %}*b*{% endrenderTemplate %}",
            ),
        ],
    );
    let (ok, text) = s.build(Some(&m));
    assert!(!ok, "{text}");
    assert!(
        text.contains(
            "uses `{% renderTemplate %}` in a template that also uses a tag from `addLiquidTag`"
        ),
        "{text}"
    );
    assert!(!text.contains("src/b.liquid"), "{text}");
}

/// Each page with the custom tag is the same as the one Brrrty's own Liquid renders without it.
#[test]
fn bundles_highlighting_and_collections_are_the_same_with_and_without_a_tag() {
    let Some(m) = packages() else { return };
    let body = "{% css %}a{color:red}{% endcss %}<style>{% getBundle 'css' %}</style>\
        {% highlight js %}\nlet a = \"{{ x }}\";\n{% endhighlight %}\
        {% for p in collections.t %}{{ p.url }},{% endfor %}{{ collections.none }}{{ collections.t | size }}";
    let tagged = format!("---\ntags: t\n---\n{{% hi %}}{body}");
    let plain = format!("---\ntags: t\n---\nHI{body}");
    let s = Site::new(
        &format!(r#"{HI} c.addBundle("css");"#),
        "config.add_plugin(\"syntaxhighlight\");",
        &[("a.liquid", tagged.as_str()), ("b.liquid", plain.as_str())],
    );
    let (ok, text) = s.build(Some(&m));
    assert!(ok, "{text}");
    let page = s.page("a/index.html");
    assert!(
        page.starts_with("HI<style>a{color:red}</style><pre class=\"language-js\">"),
        "{page}"
    );
    assert!(page.ends_with("/a/,/b/,2"), "{page}");
    assert_eq!(page, s.page("b/index.html"));
}

/// The same when the read is made in Node: by the site's LiquidJS, or by a tag's own code. (11ty 3.1.8
/// writes `W` for `a`, `y` and `z`.)
#[test]
fn a_read_of_what_a_tag_wrote_made_in_node_is_refused_too() {
    let Some(m) = packages() else { return };
    let s = Site::new(
        &format!(
            r#"{PUT} {HI} c.addLiquidTag("titles", () => ({{
              render: (ctx) => String(ctx.environments.collections.t.map((p) => p.data.title)),
            }}));"#
        ),
        "",
        &[
            ("a.liquid", "---\nlayout: t.liquid\n---\na"),
            (
                "m.liquid",
                "---\ntags: t\ntitle: orig\n---\n{% put title W %}{{ title }}",
            ),
            ("u.liquid", "---\ntags: u\ntitle: U\n---\nu"),
            (
                "v.liquid",
                "{% hi %}{% for p in collections.u %}{{ p.data.title }}{% endfor %}",
            ),
            (
                "y.liquid",
                "{% hi %}{% for p in collections.t %}{{ p.data.title }}{% endfor %}",
            ),
            ("z.liquid", "{% titles %}"),
            (
                "_includes/t.liquid",
                "{% hi %}{% for p in collections.t %}{{ p.data.title }}{% endfor %}",
            ),
        ],
    );
    let (ok, text) = s.build(Some(&m));
    assert!(!ok, "{text}");
    for refused in ["a", "y", "z"] {
        assert_eq!(s.page(&format!("{refused}/index.html")), "", "{text}");
        assert!(
            text.contains(&format!(
                "src/{refused}.liquid: this page reads the collection `t`"
            )),
            "{text}"
        );
    }
    assert_eq!(s.page("m/index.html"), "W");
    assert_eq!(s.page("v/index.html"), "HIU");
}

/// Data Brrrty can't give is refused when the template reads it, not left empty.
#[test]
fn a_read_of_collections_that_cant_be_built_is_refused() {
    let Some(m) = packages() else { return };
    let s = Site::new(
        HI,
        "",
        &[
            ("a.liquid", "{% hi %}{{ collections.all | size }}"),
            ("b.liquid", "---\nlayout: missing\n---\nb"),
            ("c.liquid", "{% hi %}"),
        ],
    );
    let (ok, text) = s.build(Some(&m));
    assert!(!ok, "{text}");
    assert!(
        text.contains("src/a.liquid: this page uses `collections`, but"),
        "{text}"
    );
    assert_eq!(s.page("a/index.html"), "");
    assert_eq!(s.page("c/index.html"), "HI");
}

#[test]
fn without_liquidjs_installed_the_tag_is_refused() {
    if packages().is_none() {
        return;
    }
    let s = Site::new(HI, "", &[("a.liquid", "{% hi %}")]);
    let (ok, text) = s.build(None);
    assert!(!ok, "{text}");
    assert!(
        text.contains("addLiquidTag (without the site's `liquidjs` installed"),
        "{text}"
    );
}
