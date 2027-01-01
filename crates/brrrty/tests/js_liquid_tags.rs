//! `addLiquidTag` in the JS config: a template that uses the tag renders with the site's own
//! LiquidJS, in Node. What it writes is compared with 11ty's in the `js-config-liquid-tags`
//! fixture; these are the edges: errors, refusals, and what Brrrty adds to that engine.

#![cfg(unix)]

use std::fs;
use std::path::Path;
use std::process::Command;

#[path = "support/node_version.rs"]
mod node_version;

const HI: &str = r#"c.addLiquidTag("hi", () => ({ render: () => "HI" }));"#;

/// The npm packages of the `js-config-liquid-tags` fixture (11ty 3.1.8 and its LiquidJS).
fn packages() -> Option<std::path::PathBuf> {
    packages_of("js-config-liquid-tags")
}

/// The npm packages of a fixture, installed there when they aren't yet; `None` when they can't be.
fn packages_of(fixture: &str) -> Option<std::path::PathBuf> {
    static INSTALLING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = INSTALLING.lock().unwrap_or_else(|e| e.into_inner());
    let site = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(fixture)
        .join("site");
    let modules = site.join("node_modules");
    let ci = std::env::var_os("CI").is_some();
    if Command::new("node").arg("--version").output().is_err() {
        assert!(!ci, "CI needs Node");
        eprintln!("skipped: no node on PATH");
        return None;
    }
    if !modules.join("liquidjs/package.json").is_file() {
        let out = Command::new("npm")
            .args(["ci", "--ignore-scripts", "--no-audit", "--no-fund"])
            .current_dir(&site)
            .output();
        let ok = matches!(&out, Ok(o) if o.status.success());
        assert!(ok || !ci, "npm ci failed: {out:?}");
        if !ok {
            return None;
        }
    }
    Some(modules)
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
        self.build_with(modules, &[])
    }

    /// As `build`, saying why a build was made again.
    fn build_traced(&self, modules: Option<&Path>) -> (bool, String) {
        self.build_with(modules, &[("BRRRTY_JS_TRACE", "1")])
    }

    fn build_with(&self, modules: Option<&Path>, env: &[(&str, &str)]) -> (bool, String) {
        if let Some(m) = modules {
            std::os::unix::fs::symlink(m, self.0.path().join("node_modules")).unwrap();
        }
        let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
            .current_dir(self.0.path())
            .args(["build", "--input", "src"])
            .env_remove("BRRRTY_NODE")
            .env_remove("SOURCE_DATE_EPOCH")
            .env("COLUMNS", "1000")
            .envs(env.iter().copied())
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

/// `{% set path key value %}` writes to the object at `path` in the page's data.
const SET: &str = r#"c.addLiquidTag("set", () => ({
  parse(t) { [this.p, this.k, this.v] = t.args.split(" "); },
  render(ctx) { ctx.getSync(this.p.split("."))[this.k] = this.v; return ""; },
}));"#;

/// The start of the problem on a page whose tag writes to an object that isn't the page's alone.
const SHARED: &str = "writes to an object in the page's data that";

/// 11ty's merge gives each page its own plain objects, and nothing else. (What the pages that are
/// built show is in the `js-config-liquid-tag-object-writes` fixture.) 11ty 3.1.8 shows each of these
/// writes on another page too, or in another place of the same one.
#[test]
fn a_tag_that_writes_to_what_pages_share_is_refused() {
    let Some(m) = packages() else { return };
    let config = format!(
        r#"{SET}
        c.addLiquidTag("push", () => ({{ render(ctx) {{ ctx.getSync(["box", "list"]).push(9); return ""; }} }}));
        c.addLiquidTag("move", () => ({{
          render(ctx) {{ ctx.getSync(["box"]).o = ctx.getSync(["cfg"]); ctx.getSync(["cfg"]).z = "Z"; return ""; }},
        }}));"#
    );
    let s = Site::new(
        &config,
        "",
        &[
            ("_data/box.json", r#"{ "a": 1, "list": [1, 2] }"#),
            ("_data/cfg.json", r#"{ "a": 1 }"#),
            ("_data/objs.json", r#"[{ "a": 1 }]"#),
            (
                "_data/eleventyComputed.js",
                "const one = { a: 1 }; module.exports = { comp: () => one, alias: (d) => d.cfg };",
            ),
            ("list.liquid", "{% push %}{{ box.list }}"),
            ("inlist.liquid", "{% set objs.0 seen I %}{{ objs[0].seen }}"),
            ("comp.liquid", "{% set comp seen C %}{{ comp.seen }}"),
            ("alias.liquid", "{% set cfg seen A %}{{ alias.seen }}"),
            ("move.liquid", "{% move %}{{ box.o.z }}"),
            ("page.liquid", "{% set page url X %}"),
            (
                "paged.liquid",
                "---\npagination: { data: n, size: 1, alias: x }\nn: [1, 2]\nown: { a: 1 }\npermalink: \"paged/{{ x }}/\"\n---\n{{ own.seen }}{% set own seen P %}",
            ),
            ("fine.liquid", "{% set box seen F %}{{ box.seen }}"),
            // A list that something else gives too is joined to that one's.
            (
                "joined.liquid",
                "---\nobjs: [{ b: 1 }]\n---\n{% set objs.1 seen J %}{{ objs[1].seen }}",
            ),
            (
                "front.liquid",
                "---\nlist: [{ a: 1, in: [{ b: 1 }] }]\n---\n{% set list.0 seen L %}{% set list.0.in.0 b 2 %}{{ list[0].seen }}{{ list[0].in[0].b }}{{ list | size }}",
            ),
            (
                "twice.liquid",
                "---\nlist: [&o { a: 1 }, *o]\n---\n{% set list.0 seen T %}{{ list[1].seen }}",
            ),
            (
                "after.liquid",
                "{{ box.seen }}|{{ box.list }}|{{ objs[0].seen }}|{{ comp.seen }}|{{ cfg.seen }}",
            ),
        ],
    );
    let (ok, text) = s.build(Some(&m));
    assert!(!ok, "{text}");
    for name in ["list", "inlist"] {
        assert_eq!(s.page(&format!("{name}/index.html")), "", "{name}: {text}");
        assert!(
            text.contains(&format!("src/{name}.liquid")),
            "{name}: {text}"
        );
    }
    for name in ["comp", "alias", "move", "page", "joined", "twice"] {
        assert_eq!(s.page(&format!("{name}/index.html")), "", "{name}: {text}");
    }
    assert_eq!(s.page("paged/1/index.html"), "", "{text}");
    assert_eq!(s.page("paged/2/index.html"), "", "{text}");
    assert!(text.contains(SHARED), "{text}");
    assert_eq!(s.page("fine/index.html"), "F", "{text}");
    assert_eq!(s.page("front/index.html"), "L21", "{text}");
    assert_eq!(s.page("after/index.html"), "|12|||", "{text}");
}

/// The collections hold the page's own data. (11ty 3.1.8: `early` is `[]`, and the others show `M`.)
#[test]
fn a_write_to_an_object_that_is_read_through_the_collections_is_refused() {
    let Some(m) = packages() else { return };
    let read = "{% for p in collections.t %}[{{ p.data.box.seen }}]{% endfor %}";
    let writer = "---\ntags: t\n---\n{% set box seen M %}{{ box.seen }}";
    let boxes =
        "c.addCollection('boxes', (api) => api.getFilteredByTag('t').map((p) => p.data.box));";
    let kept = r#"let kept;
        c.addCollection("k", (api) => { kept = api.getFilteredByTag("t")[0].data.box; return []; });
        c.addFilter("kept", () => String(kept.seen));"#;
    let titles = r#"c.addFilter("seen", (l) => l.map((p) => p.data.box.seen).join());"#;
    let computed = "---js\n{ eleventyComputed: { got: (d) => d.collections.t?.[0]?.data.box } }\n---\n{{ got.seen }}";
    let in_layout = "---\nlayout: r.liquid\n---\n";
    for (more, name, reader) in [
        (
            "",
            "early.liquid",
            format!("---\ndate: 2001-01-01\n---\n{read}"),
        ),
        ("", "z.liquid", read.to_string()),
        (
            "",
            "z.njk",
            "{% for p in collections.t %}{{ p.data.box.seen }}{% endfor %}".to_string(),
        ),
        ("", "z.liquid", in_layout.to_string()),
        ("", "z.liquid", computed.to_string()),
        (
            "",
            "z.11ty.js",
            "module.exports = (d) => `${d.collections.t[0].data.box.seen}`;".to_string(),
        ),
        (titles, "z.liquid", "{{ collections.t | seen }}".to_string()),
        (
            boxes,
            "z.liquid",
            "{{ collections.boxes[0].seen }}".to_string(),
        ),
        (kept, "z.liquid", "{{ 1 | kept }}".to_string()),
    ] {
        let s = Site::new(
            &format!("{SET}{more}"),
            "",
            &[
                ("_data/box.json", r#"{ "a": 1 }"#),
                ("_includes/r.liquid", read),
                ("m.liquid", writer),
                (name, &reader),
            ],
        );
        let (ok, text) = s.build(Some(&m));
        assert!(!ok, "{name} {reader}: {text}");
        assert_eq!(s.page("m/index.html"), "", "{name} {reader}: {text}");
        // A list of the site's own may hold the object, which is then everybody's.
        assert!(
            text.contains("a tag here writes inside `box` in the page's data, which")
                || (more == boxes && text.contains("Brrrty can't tell the page of (`box`)")),
            "{name} {reader}: {text}"
        );
    }
}

/// The config's code can read what a page's tag wrote after every page is built: from a collection
/// item it kept, or from the object itself. (11ty 3.1.8 writes `M` to `after.txt`.)
#[test]
fn a_write_that_an_after_handler_reads_is_an_error() {
    let Some(m) = packages() else { return };
    let items = r#"let items;
        c.addCollection("x", (api) => { items = api.getAll(); return []; });
        const read = () => items.map((p) => String(p.data.box.seen)).join();"#;
    let object = r#"let k;
        c.addFilter("keep", (o) => { k ??= o; return ""; });
        const read = () => String(k.seen);"#;
    for (kept, body) in [
        (items, "{% set box seen M %}{{ box.seen }}"),
        (object, "{{ box | keep }}{% set box seen M %}{{ box.seen }}"),
    ] {
        let after =
            r#"c.on("eleventy.after", () => require("fs").writeFileSync("after.txt", read()));"#;
        let s = Site::new(
            &format!("{SET}{kept}{after}"),
            "",
            &[("_data/box.json", r#"{ "a": 1 }"#), ("m.liquid", body)],
        );
        let (ok, text) = s.build(Some(&m));
        assert!(!ok, "{kept}: {text}");
        assert!(text.contains("src/m.liquid"), "{kept}: {text}");
        assert!(text.contains("a tag here writes"), "{kept}: {text}");
    }
}

/// In 11ty an object the site's code kept from a page is that page's own, with what its tags wrote.
/// (11ty 3.1.8 shows `M` in the first of these.) Whatever reads it, however it was kept.
#[test]
fn a_write_to_an_object_the_sites_code_kept_and_reads_later_is_refused() {
    let Some(m) = packages() else { return };
    let filters = r#"let k;
        c.addFilter("keep", (o) => { k ??= o; return ""; });
        c.addFilter("kget", () => String(k && k.seen));
        c.addFilter("keys", () => Object.keys(k ?? {}).join());
        c.addFilter("has", () => String("seen" in (k ?? {})));
        c.addFilter("whole", () => k ?? "");
        c.addFilter("json", () => JSON.stringify(k ?? 0));
        c.addFilter("inspected", () => require("util").inspect(k));
        c.addFilter("cloned", () => String(structuredClone(k ?? {}).seen));
        c.addFilter("deep", () => String(k?.in?.seen));
        c.addFilter("first", () => String(k?.[0]?.seen));"#;
    let set = "{% set box seen M %}";
    let keeps = format!("{{{{ box | keep }}}}{set}");
    let list = "---\nown: [{ a: 1 }]\n---\n{{ own | keep }}{% set own.0 seen M %}";
    let laid = |body: &str| format!("---\nlayout: w.liquid\n---\n{body}");
    let js = "module.exports = { data: { layout: 'w.liquid' }, render(d) { return this.keep(d.box); } };";
    for (writer, body, reader, read) in [
        ("a.liquid", keeps.clone(), "b.liquid", "{{ 1 | kget }}"),
        // It has an object of its own there, which isn't the one that was kept.
        (
            "a.liquid",
            keeps.clone(),
            "b.liquid",
            "{{ box.a }}{{ box | kget }}",
        ),
        ("a.liquid", keeps.clone(), "b.liquid", "{{ 1 | keys }}"),
        ("a.liquid", keeps.clone(), "b.liquid", "{{ 1 | has }}"),
        (
            "a.liquid",
            keeps.clone(),
            "b.liquid",
            "{% assign w = 1 | whole %}{{ w.seen }}",
        ),
        ("a.liquid", keeps.clone(), "b.liquid", "{{ 1 | json }}"),
        ("a.liquid", keeps.clone(), "b.liquid", "{{ 1 | inspected }}"),
        ("a.liquid", keeps.clone(), "b.liquid", "{{ 1 | cloned }}"),
        ("a.liquid", keeps.clone(), "b.njk", "{{ box | kget }}"),
        (
            "a.liquid",
            keeps.clone(),
            "b.11ty.js",
            "module.exports = function (d) { return this.kget(d.box); };",
        ),
        (
            "a.liquid",
            "{{ box | keep }}{% set box.in seen M %}".to_string(),
            "b.liquid",
            "{{ 1 | deep }}",
        ),
        ("a.liquid", list.to_string(), "b.liquid", "{{ 1 | first }}"),
        (
            "a.liquid",
            laid("{{ box | keep }}"),
            "b.liquid",
            "{{ 1 | kget }}",
        ),
        (
            "a.njk",
            laid("{{ box | keep }}"),
            "b.liquid",
            "{{ box | kget }}",
        ),
        ("a.11ty.js", js.to_string(), "b.liquid", "{{ box | kget }}"),
        // By the page's own layout, after its content was rendered.
        (
            "a.liquid",
            format!("---\nlayout: k.liquid\n---\n{keeps}"),
            "b.liquid",
            "",
        ),
    ] {
        let s = Site::new(
            &format!("{SET}{filters}"),
            "",
            &[
                ("_data/box.json", r#"{ "a": 1, "in": { "a": 1 } }"#),
                ("_includes/w.liquid", "{% set box seen M %}{{ content }}"),
                ("_includes/k.liquid", "{{ 1 | kget }}{{ content }}"),
                (writer, &body),
                (reader, read),
            ],
        );
        let (ok, text) = s.build(Some(&m));
        let case = format!("{writer} {body} / {reader} {read}: {text}");
        assert!(!ok, "{case}");
        assert_eq!(s.page("a/index.html"), "", "{case}");
        assert!(text.contains(&format!("src/{writer}")), "{case}");
    }
}

/// Code that keeps what it is given and reads it for that page alone, or never, is no matter.
#[test]
fn a_write_to_an_object_that_was_kept_and_isnt_read_elsewhere_is_built() {
    let Some(m) = packages() else { return };
    let filters = r#"const all = [], by = new Map();
        c.addFilter("keep", (o) => { all.push(o); return ""; });
        c.addFilter("memo", (o) => { if (!by.has(o)) by.set(o, o.a); return by.get(o); });
        c.addFilter("same", (o) => String(all.includes(o)));"#;
    let page = "{{ box | keep }}{{ box | memo }}{{ box | same }}{% set box seen M %}{{ box.seen }}{{ box | same }}";
    let s = Site::new(
        &format!("{SET}{filters}"),
        "",
        &[
            ("_data/box.json", r#"{ "a": 1 }"#),
            ("a.liquid", page),
            ("b.liquid", page),
            ("c.njk", "{{ box | memo }}"),
            ("d.liquid", "{{ box | same }}"),
        ],
    );
    let (ok, text) = s.build(Some(&m));
    assert!(ok, "{text}");
    assert_eq!(s.page("a/index.html"), "1trueMtrue", "{text}");
    assert_eq!(s.page("b/index.html"), "1trueMtrue", "{text}");
    assert_eq!(s.page("c/index.html"), "1", "{text}");
    // Each page has its own object.
    assert_eq!(s.page("d/index.html"), "false", "{text}");
}

/// An object is one object by every way the site's code comes to it: as an argument, in its list, by
/// its key in `this.ctx`. What 11ty's pages share is one for all of them, and what it copies for each
/// is that page's own. (11ty 3.1.8 writes the same.)
#[test]
fn an_object_is_the_same_by_every_way_to_it() {
    let Some(m) = packages() else { return };
    let config = r#"const lists = new Set(), weak = new WeakSet(), boxes = new Set();
        const seen = (s) => (o) => { const had = s.has(o); s.add(o); return String(had); };
        c.addFilter("idx", (l, o) => l.indexOf(o) + "/" + l.includes(o));
        c.addFilter("is", (a, b) => String(a === b));
        c.addFilter("ctx", function (o, k) { return String(this.ctx[k] === o); });
        c.addFilter("seen", seen(lists));
        c.addFilter("weak", seen(weak));
        c.addFilter("each", (l) => l.map((o) => lists.has(o)).join());
        c.addFilter("boxed", seen(boxes));"#;
    let loop_of = |l: &str| format!("{{% for o in {l} %}}{{{{ {l} | idx: o }}}};{{% endfor %}}");
    let njk_loop = |l: &str| format!("{{% for o in {l} %}}{{{{ {l} | idx(o) }}}};{{% endfor %}}");
    let own = "---\nown: [{ a: 1 }, { a: 2 }]\n---\n";
    let both = "0/true;1/true;";
    let pages = [
        ("a", "liquid", loop_of("objs"), both),
        ("b", "njk", njk_loop("objs"), both),
        ("c", "liquid", format!("{own}{}", loop_of("own")), both),
        ("d", "njk", format!("{own}{}", njk_loop("own")), both),
        (
            "e",
            "liquid",
            "---\nlayout: l.liquid\n---\n".to_string(),
            both,
        ),
        ("f", "njk", "---\nlayout: l.njk\n---\n".to_string(), both),
        ("g", "liquid", loop_of("made"), both),
        // In an object in a list, and in a list in an object.
        ("h", "liquid", loop_of("deep.0.in.list"), both),
        (
            "i",
            "liquid",
            "{{ deep[0].in | is: deep[0].in }}{{ deep[0].in | seen }}".to_string(),
            "truefalse",
        ),
        ("j", "liquid", "{{ deep[0].in | seen }}".to_string(), "true"),
        (
            "k",
            "njk",
            "{{ box | ctx('box') }}{{ box.in | is(box.in) }}{{ objs | ctx('objs') }}{{ pkg | ctx('pkg') }}".to_string(),
            "truetruetruetrue",
        ),
        ("m", "liquid", "{{ objs[1] | seen }}{{ objs[1] | weak }}".to_string(), "falsefalse"),
        ("n", "liquid", "{{ objs[1] | seen }}{{ objs[1] | weak }}{{ objs | each }}".to_string(), "truetruefalse,true"),
        ("o", "njk", "{{ objs[1] | seen }}{{ objs[1] | weak }}".to_string(), "truetrue"),
        ("p", "liquid", "{{ box | boxed }}{{ box | boxed }}".to_string(), "falsetrue"),
        ("q", "njk", "{{ box | boxed }}{{ box | boxed }}".to_string(), "falsetrue"),
    ];
    let mut files = vec![
        (
            "_data/objs.json".to_string(),
            r#"[{ "a": 1 }, { "a": 2 }]"#.to_string(),
        ),
        (
            "_data/deep.json".to_string(),
            r#"[{ "in": { "list": [{ "a": 1 }, { "a": 2 }] } }]"#.to_string(),
        ),
        (
            "_data/box.json".to_string(),
            r#"{ "a": 1, "in": { "a": 1 } }"#.to_string(),
        ),
        (
            "_data/made.js".to_string(),
            "module.exports = () => [{ a: 1 }, { a: 2 }];".to_string(),
        ),
        ("_includes/l.liquid".to_string(), loop_of("objs")),
        ("_includes/l.njk".to_string(), njk_loop("objs")),
    ];
    for (name, ext, body, _) in &pages {
        files.push((format!("{name}.{ext}"), body.clone()));
    }
    let refs: Vec<_> = files
        .iter()
        .map(|(n, b)| (n.as_str(), b.as_str()))
        .collect();
    let s = Site::new(&format!("{HI}{config}"), "", &refs);
    let (ok, text) = s.build(Some(&m));
    assert!(ok, "{text}");
    let got: Vec<_> = pages
        .iter()
        .map(|(name, ..)| (*name, s.page(&format!("{name}/index.html"))))
        .collect();
    let want: Vec<_> = pages
        .iter()
        .map(|(n, _, _, w)| (*n, w.to_string()))
        .collect();
    assert_eq!(got, want);
}

/// 11ty's merge passes a frozen object as it is, so it is one object on every page.
#[test]
fn a_frozen_object_is_the_same_on_every_page() {
    let Some(m) = packages() else { return };
    let s = Site::new(
        &format!(
            r#"{HI} const all = new Set();
            c.addFilter("seen", (o) => {{ const had = all.has(o); all.add(o); return String(had); }});"#
        ),
        "",
        &[
            (
                "_data/ice.js",
                "module.exports = { in: Object.freeze({ a: 1 }) };",
            ),
            ("a.liquid", "{{ ice.in | seen }}"),
            ("b.liquid", "{{ ice.in | seen }}"),
        ],
    );
    let (ok, text) = s.build(Some(&m));
    assert!(ok, "{text}");
    assert_eq!(s.page("a/index.html"), "false");
    assert_eq!(s.page("b/index.html"), "true");
}

/// A computed function is given the page's data itself, so an object it keeps has what a tag of that
/// page writes later. (11ty 3.1.8: `MM` where the page reads it, `M` elsewhere.) Such a page is right
/// or refused.
#[test]
fn a_write_to_an_object_a_computed_function_kept_isnt_lost() {
    let Some(m) = packages() else { return };
    let set = "{% set box seen M %}{{ box.seen }}";
    let front = |body: &str| format!("---\nbox: {{ a: 1 }}\n---\n{body}");
    let read = "{{ 1 | kg }}";
    let after = r#"c.on("eleventy.after", () => require("fs").writeFileSync("after.txt", get()));"#;
    let kept = [
        ("d.box", "globalThis.K?.seen"),
        ("d", "globalThis.K?.box.seen"),
        ("{ box: d.box }", "globalThis.K?.box.seen"),
        ("() => d.box", "globalThis.K?.().seen"),
    ];
    let check = |keep: &str, get: &str, global: bool, same_page: bool, other: bool| {
        let handler = if same_page || other { "" } else { after };
        let mut a = format!("{set}{}", if same_page { read } else { "" });
        if !global {
            a = front(&a);
        }
        let computed = format!(
            "module.exports = {{ eleventyComputed: {{ cc: (d) => {{ globalThis.K ??= {keep}; return 1; }} }} }};"
        );
        let config =
            format!(r#"{SET} const get = () => String({get}); c.addFilter("kg", get); {handler}"#);
        let mut files = vec![("a.liquid", a.as_str()), ("a.11tydata.js", &computed)];
        if global {
            files.push(("_data/box.json", r#"{ "a": 1 }"#));
        }
        if other {
            files.push(("b.liquid", read));
        }
        let s = Site::new(&config, "", &files);
        let (ok, text) = s.build(Some(&m));
        let case = format!("{keep} / {get} / global {global} / {same_page} {other}: {text}");
        if ok {
            // Only where the page itself reads it does Brrrty know the order.
            assert!(same_page, "{case}");
            assert_eq!(s.page("a/index.html"), "MM", "{case}");
        } else {
            assert!(text.contains("src/a.liquid"), "{case}");
            assert!(text.contains("a tag here writes"), "{case}");
        }
    };
    let check = &check;
    // A few at a time: each is a build of its own.
    std::thread::scope(|t| {
        for (keep, get) in kept {
            t.spawn(move || {
                for global in [true, false] {
                    for (same_page, other) in [(true, false), (false, true), (false, false)] {
                        check(keep, get, global, same_page, other);
                    }
                }
            });
        }
    });
}

/// 11ty freezes `eleventy` and `pkg` before it gives a data function its argument: that isn't the
/// site's own frozen data.
#[test]
fn a_write_on_a_site_with_a_function_in_a_data_file_is_built() {
    let Some(m) = packages() else { return };
    let s = Site::new(
        SET,
        "",
        &[
            ("_data/box.json", r#"{ "a": 1 }"#),
            ("_data/made.js", "module.exports = () => ({ a: 1 });"),
            (
                "a.liquid",
                "{% set box seen M %}{% set made seen N %}{{ box.seen }}{{ made.seen }}",
            ),
            ("b.liquid", "{{ box.seen }}{{ made.seen }}."),
        ],
    );
    let (ok, text) = s.build(Some(&m));
    assert!(ok, "{text}");
    assert_eq!(s.page("a/index.html"), "MN");
    assert_eq!(s.page("b/index.html"), ".");
}

/// 11ty's merge passes a frozen object as it is, and a write to it fails.
#[test]
fn a_write_to_an_object_of_a_site_that_freezes_data_is_refused() {
    let Some(m) = packages() else { return };
    for (data, refused) in [("Object.freeze({ a: 1 })", true), ("({ a: 1 })", false)] {
        let s = Site::new(
            SET,
            "",
            &[
                (
                    "_data/box.js",
                    &format!("module.exports = {{ in: {data} }};"),
                ),
                ("m.liquid", "{% set box.in seen M %}{{ box.in.seen }}"),
            ],
        );
        let (ok, text) = s.build(Some(&m));
        assert_eq!(ok, !refused, "{data}: {text}");
        assert_eq!(
            s.page("m/index.html"),
            if refused { "" } else { "M" },
            "{text}"
        );
    }
}

/// In 11ty the lists of an item's `template.frontMatter.data` are those of the page's data.
#[test]
fn a_write_in_a_list_that_is_read_through_an_items_front_matter_is_refused() {
    let Some(m) = packages() else { return };
    let writer = "---\ntags: t\nlist: [{ a: 1 }]\n---\n{% set list.0 seen M %}{{ list[0].seen }}";
    let front =
        r#"c.addFilter("front", (l) => String(l[0].template.frontMatter.data.list[0].seen));"#;
    for (reader, refused) in [
        ("{{ collections.t | front }}", true),
        ("{{ collections.t | size }}", false),
    ] {
        let s = Site::new(
            &format!("{SET}{front}"),
            "",
            &[("m.liquid", writer), ("z.liquid", reader)],
        );
        let (ok, text) = s.build(Some(&m));
        assert_eq!(ok, !refused, "{text}");
        assert_eq!(
            s.page("m/index.html"),
            if refused { "" } else { "M" },
            "{text}"
        );
        assert!(
            !refused || text.contains("a tag here writes inside `list`"),
            "{text}"
        );
    }
}

/// Pages render side by side, and each has only its own writes, however long its tags wait.
#[test]
fn pages_that_write_to_the_same_data_at_once_dont_see_each_other() {
    let Some(m) = packages() else { return };
    let wait = r#"c.addLiquidTag("wait", () => ({
        async render() { await new Promise((r) => setTimeout(r, 5)); return ""; },
    }));"#;
    let pages: Vec<(String, String)> = (0..30)
        .map(|n| {
            (
                format!("p{n}.liquid"),
                format!("{{{{ box.seen }}}}{{% wait %}}{{% set box seen v{n} %}}{{% wait %}}{{{{ box.seen }}}}"),
            )
        })
        .collect();
    let mut files = vec![("_data/box.json", r#"{ "a": 1 }"#)];
    files.extend(pages.iter().map(|(n, b)| (n.as_str(), b.as_str())));
    let s = Site::new(&format!("{SET}{wait}"), "", &files);
    let (ok, text) = s.build(Some(&m));
    assert!(ok, "{text}");
    for n in 0..30 {
        assert_eq!(s.page(&format!("p{n}/index.html")), format!("v{n}"));
    }
}

/// A page's write is there when the page is rendered again, after content it waited for. (11ty 3.1.8
/// writes `|M|yes`, then `yes|M|yes`.) A filter Brrrty runs itself is given the page's data as it was.
#[test]
fn a_write_to_an_object_brrrty_cant_follow_is_refused() {
    let Some(m) = packages() else { return };
    let s = Site::new(
        SET,
        "config.add_filter(\"rhai_seen\", |o| o.seen);",
        &[
            ("_data/box.json", r#"{ "a": 1 }"#),
            (
                "twice.liquid",
                &format!(
                    "---\neleventyExcludeFromCollections: true\n---\n{{{{ box.seen }}}}{{% set box seen yes %}}{CONTENT_OF_T}"
                ),
            ),
            ("z.liquid", "---\ntags: t\n---\nM"),
            ("host.liquid", "{% set box seen H %}{{ box | rhai_seen }}"),
            (
                "link.liquid",
                "---\npermalink: \"link{% set box seen P %}/index.html\"\n---\n{{ box.seen }}",
            ),
        ],
    );
    let (ok, text) = s.build(Some(&m));
    assert!(!ok, "{text}");
    for name in ["twice", "host", "link"] {
        assert_eq!(s.page(&format!("{name}/index.html")), "", "{name}: {text}");
        assert!(
            text.contains(&format!("src/{name}.liquid")),
            "{name}: {text}"
        );
    }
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
            (
                "b.liquid",
                "---\neleventyExcludeFromCollections: true\n---\n{% put page x %}b",
            ),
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

/// What 11ty 3.1.8 writes for the page.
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

/// `{% add key %}` appends a `+` to a top-level value, so a page that renders twice shows it.
const ADD: &str = r#"c.addLiquidTag("add", () => ({
  parse(t) { this.k = t.args.trim(); },
  render(ctx) { ctx.environments[this.k] = (ctx.environments[this.k] ?? "") + "+"; return ""; },
}));"#;

const CONTENT_OF_T: &str = "{% for p in collections.t %}{{ p.templateContent }}{% endfor %}";
const TITLES_OF_T: &str = "{% for p in collections.t %}{{ p.data.title }}{% endfor %}";

/// Whether the problem `what` is reported for the page `src/{name}.liquid`, which isn't written.
fn assert_refused(s: &Site, text: &str, name: &str, what: &str) {
    assert_eq!(s.page(&format!("{name}/index.html")), "", "{name}: {text}");
    assert!(
        text.contains(&format!("src/{name}.liquid: {what}")),
        "{name}: {text}"
    );
}

/// The start of the problem on a page in the collections that writes `key`.
fn seen_by_others(key: &str) -> String {
    format!(
        "a tag here writes to `{key}` in the page's data, which other pages can read through `collections`"
    )
}

/// The collections hold each page's data itself, and there are many ways to it: by a collection's
/// name, through a computed value, or in a list the config kept. So it is the page that writes that is
/// refused, whoever reads it. (11ty 3.1.8 shows `W` on each of the other pages here, except `orig` on
/// `early` and `W|W` on `again`.)
#[test]
fn a_page_in_the_collections_with_a_tag_that_writes_is_refused_by_name() {
    let Some(m) = packages() else { return };
    let titles = format!("---\nlayout: t.liquid\n---\n{TITLES_OF_T}");
    let again = format!("{TITLES_OF_T}|{CONTENT_OF_T}");
    let writer = (
        "m.liquid",
        "---\ntags: t\ntitle: orig\ndate: 2020-01-01\n---\n{% put title W %}{{ title }}",
    );
    let computed = "module.exports = { eleventyComputed: { posts: (d) => d.collections.t } };";
    let readers: &[(&str, &str)] = &[
        ("early.liquid", TITLES_OF_T),
        ("again.liquid", &again),
        ("z.liquid", &titles),
        ("computed.liquid", "{{ posts[0].data.title }}"),
        ("computed.11tydata.js", computed),
        ("computednjk.njk", "{{ posts[0].data.title }}"),
        ("computednjk.11tydata.js", computed),
        ("dir/dir.11tydata.js", computed),
        ("dir/p.liquid", "---\nlayout: posts.liquid\n---\n"),
        ("prev.liquid", "{{ prev.data.title }}"),
        (
            "prev.11tydata.js",
            "module.exports = { eleventyComputed: { prev: (d) => d.collections.t[0] } };",
        ),
        ("kept.liquid", "{{ 1 | kept }}"),
        ("tag.liquid", "{% titles %}"),
        ("_includes/t.liquid", TITLES_OF_T),
        ("_includes/posts.liquid", "{{ posts[0].data.title }}"),
    ];
    let config = format!(
        r#"{PUT}
        let list;
        c.addCollection("kept", (api) => (list = api.getFilteredByTag("t")));
        c.addFilter("kept", () => list.map((p) => p.data.title).join());
        c.addLiquidTag("titles", () => ({{
          render: (ctx) => String(ctx.environments.collections.t.map((p) => p.data.title)),
        }}));"#
    );
    let feed = r#"config.add_plugin("rss", #{ type: "atom", output_path: "/feed.xml", collection: #{ name: "t", limit: 0 }, metadata: #{ title: "T", subtitle: "S", language: "en", base: "https://example.com/", author: #{ name: "A" } } });"#;
    for (rhai, readers) in [("", readers), (feed, &[][..]), ("", &[][..])] {
        let files: Vec<_> = std::iter::once(writer)
            .chain(readers.iter().copied())
            .collect();
        let s = Site::new(&config, rhai, &files);
        let (ok, text) = s.build(Some(&m));
        assert!(!ok, "{text}");
        assert_refused(&s, &text, "m", &seen_by_others("title"));
        assert!(text.contains("eleventyExcludeFromCollections"), "{text}");
    }
}

/// Whatever changes the top level, on every page that does and no other. `net` puts the value back,
/// but 11ty's first try at it stops before that, and shows what it had to other pages.
#[test]
fn every_kind_of_write_on_a_page_in_the_collections_is_refused() {
    let Some(m) = packages() else { return };
    let paged = "---\npagination: {data: n, size: 1, alias: x}\nn: [1, 2]\npermalink: \"paged/{{ x }}/\"\n---\n{% if x == 1 %}{% add title %}{% endif %}{% hi %}";
    let net = format!(
        "---\ntitle: o\n---\n{{% put title W %}}{CONTENT_OF_T}{{% put title o %}}{{{{ title }}}}"
    );
    let s = Site::new(
        &format!(
            r#"{HI}{PUT}{ADD} c.addLiquidTag("remove", () => ({{ render(ctx) {{ delete ctx.environments.title; return ""; }} }}));"#
        ),
        "",
        &[
            ("count.liquid", "{% hi %}{% increment n %}"),
            ("net.liquid", &net),
            ("paged.liquid", paged),
            ("removed.liquid", "---\ntitle: o\n---\n{% remove %}"),
            ("t.liquid", "---\ntags: t\n---\n{% hi %}"),
            (
                "scope.liquid",
                "{% hi %}{% assign title = 'x' %}{{ title }}",
            ),
        ],
    );
    let (ok, text) = s.build(Some(&m));
    assert!(!ok, "{text}");
    assert_refused(&s, &text, "count", &seen_by_others("n"));
    assert_refused(&s, &text, "net", &seen_by_others("title"));
    assert_refused(&s, &text, "removed", &seen_by_others("title"));
    assert!(
        text.contains(&format!("src/paged.liquid: {}", seen_by_others("title"))),
        "{text}"
    );
    assert_eq!(s.page("paged/1/index.html"), "");
    assert_eq!(s.page("paged/2/index.html"), "HI");
    assert_eq!(s.page("t/index.html"), "HI");
    assert_eq!(s.page("scope/index.html"), "HIx");
}

/// 11ty renders a page again, after the others, when it shows content that isn't there yet, and all of
/// its template's pages with it. The second render starts from what the first one wrote. (11ty 3.1.8:
/// `a` is `<o++|o++M>`, `n` is `<2|1M>`.) Layouts render once.
#[test]
fn a_page_out_of_the_collections_that_writes_and_shows_content_is_refused() {
    let Some(m) = packages() else { return };
    let page = |more: &str, body: &str| {
        format!("---\neleventyExcludeFromCollections: true\n{more}\n---\n{body}")
    };
    let a = page(
        "title: o\nlayout: l.liquid",
        &format!("{{% add title %}}{{{{ title }}}}{CONTENT_OF_T}"),
    );
    let n = page(
        "layout: l.liquid",
        &format!("{{% hi %}}{{% increment n %}}{CONTENT_OF_T}"),
    );
    let net = page(
        "title: o",
        &format!("{{{{ title }}}}{{% put title W %}}{CONTENT_OF_T}{{% put title o %}}"),
    );
    let paged = page(
        "pagination: {data: n, size: 1, alias: x}\nn: [1, 2]\npermalink: \"paged/{{ x }}/\"",
        &format!(
            "{{% if x == 1 %}}{{% add title %}}{{% else %}}{{% hi %}}{CONTENT_OF_T}{{% endif %}}"
        ),
    );
    // Where 11ty renders a JavaScript template among the others isn't known.
    let js = page(
        "",
        "{% add n %}{% for p in collections.j %}{{ p.templateContent }}{% endfor %}",
    );
    let layout = page("title: o\nlayout: c.liquid", "{% put title W %}{{ title }}");
    let s = Site::new(
        &format!("{HI}{PUT}{ADD}"),
        "",
        &[
            ("a.liquid", &a),
            ("n.liquid", &n),
            ("net.liquid", &net),
            ("paged.liquid", &paged),
            ("js.liquid", &js),
            ("layout.liquid", &layout),
            (
                "titles.liquid",
                "{% for p in collections.all %}{{ p.data.title }}{% endfor %}.",
            ),
            ("z.liquid", "---\ntags: t\n---\nM"),
            (
                "j.11ty.js",
                "exports.data = { tags: 'j' }; exports.render = () => 'J';",
            ),
            ("_includes/l.liquid", "<{{ title }}|{{ content }}>"),
            (
                "_includes/c.liquid",
                &format!("<{{{{ title }}}}|{CONTENT_OF_T}|{{{{ content }}}}>"),
            ),
        ],
    );
    let (ok, text) = s.build(Some(&m));
    assert!(!ok, "{text}");
    for name in ["a", "n", "net", "js"] {
        assert_refused(
            &s,
            &text,
            name,
            "a tag here writes to the page's data, and the page shows the content of other pages",
        );
    }
    assert!(
        text.contains("src/paged.liquid: a tag here writes to the page's data, and another page of its template shows the content of other pages"),
        "{text}"
    );
    assert_eq!(s.page("paged/1/index.html"), "");
    assert_eq!(s.page("paged/2/index.html"), "HIM");
    assert_eq!(s.page("layout/index.html"), "<W|M|W>");
    assert_eq!(s.page("titles/index.html"), ".");
}

/// Before 11ty 3.0 a page's layouts write to the page's own data too, which the layouts of the pages
/// rendered after it can read. (11ty 2.0.1 renders `z` before `a`, so `z` is `orig` here.)
#[test]
fn before_11ty_3_a_layout_that_writes_is_refused_for_a_page_in_the_collections() {
    let Some(m) = packages_of("js-config-liquid-tag-writes-2x") else {
        return;
    };
    let list = format!("---\nlayout: t.liquid\n---\n{TITLES_OF_T}");
    let s = Site::new(
        PUT,
        "",
        &[
            (
                "a.liquid",
                "---\ntags: t\ntitle: orig\nlayout: l.liquid\n---\na",
            ),
            (
                "b.liquid",
                "---\neleventyExcludeFromCollections: true\ntitle: orig\nlayout: l.liquid\n---\nb",
            ),
            ("z.liquid", &list),
            ("_includes/l.liquid", "{% put title L %}<{{ title }}>"),
            ("_includes/t.liquid", TITLES_OF_T),
        ],
    );
    let (ok, text) = s.build(Some(&m));
    assert!(!ok, "{text}");
    assert_eq!(s.page("a/index.html"), "", "{text}");
    assert!(text.contains(&seen_by_others("title")), "{text}");
    assert_eq!(s.page("b/index.html"), "<L>");
}

/// LiquidJS's globals belong to the engine: 11ty shows what a tag puts there in the page's layout and
/// on every later page, whatever renders them. (11ty 3.1.8 writes `A` for `b`.)
#[test]
fn a_tag_that_writes_to_liquidjss_globals_is_refused() {
    let Some(m) = packages() else { return };
    let render = |body: &str| {
        format!(
            r#"c.addLiquidTag("setg", (liquid) => ({{ render(ctx) {{ {body}; return ""; }} }}));"#
        )
    };
    for tag in [
        render("ctx.globals.v = 'A'"),
        render("Object.defineProperty(ctx.globals, 'v', { value: 'A', enumerable: true })"),
        render("liquid.options.globals.v = 'A'"),
        render("liquid.options.globals = { v: 'A' }"),
        r#"c.addLiquidTag("setg", (liquid) => { liquid.options.globals.v = "A"; return { render: () => "" }; });"#
            .to_string(),
    ] {
        let s = Site::new(
            &tag,
            "",
            &[("a.liquid", "{% setg %}a"), ("b.liquid", "{{ v }}")],
        );
        let (ok, text) = s.build(Some(&m));
        assert!(!ok, "{tag}: {text}");
        assert_eq!(s.page("a/index.html"), "", "{tag}: {text}");
        assert!(
            text.contains("writes `v` to LiquidJS's `globals`")
                || text.contains("replaces LiquidJS's `globals`"),
            "{tag}: {text}"
        );
    }
}

/// 11ty renders a page with `permalink: false` too, so what its tag writes is there for the other
/// pages. (11ty 3.1.8 and 2.0.1 write `[W]` and `[A]` for `z`.)
#[test]
fn a_page_without_output_whose_tag_writes_is_refused() {
    let Some(m) = packages() else { return };
    let setg =
        r#"c.addLiquidTag("setg", () => ({ render(ctx) { ctx.globals.v = "A"; return ""; } }));"#;
    for (body, reader, why) in [
        (
            "{% put title W %}",
            "{% for p in collections.t %}[{{ p.data.title }}]{% endfor %}",
            seen_by_others("title"),
        ),
        (
            "{% setg %}",
            "[{{ v }}]",
            "writes `v` to LiquidJS's `globals`".to_string(),
        ),
    ] {
        let page = format!("---\ntags: t\ntitle: o\npermalink: false\n---\n{body}");
        let s = Site::new(
            &format!("{PUT}{setg}"),
            "",
            &[("m.liquid", &page), ("z.liquid", reader)],
        );
        let (ok, text) = s.build(Some(&m));
        assert!(!ok, "{body}: {text}");
        assert!(text.contains(&why), "{body}: {text}");
        assert!(text.contains("src/m.liquid"), "{body}: {text}");
    }
}

/// 11ty renders every Liquid template with one engine, so a filter or tag a custom tag replaces
/// there, or an option it sets, is in the templates without the tag too: 11ty 3.1.8 and 2.0.1 show
/// the change in `b`. A new name is no change to those.
#[test]
fn a_tag_that_changes_the_liquidjs_engine_is_refused() {
    let Some(m) = packages() else { return };
    let upcase = "{{ 'x' | upcase }}";
    for (make, render, b, why) in [
        (
            "l.registerFilter('upcase', () => 'MINE')",
            "",
            upcase,
            "replaces the filter `upcase` of the site's LiquidJS",
        ),
        (
            "",
            "l.registerFilter('upcase', () => 'MINE')",
            upcase,
            "replaces the filter `upcase` of the site's LiquidJS",
        ),
        (
            "l.registerTag('assign', { render: () => 'MINE' })",
            "",
            "{% assign x = 1 %}",
            "replaces the tag `assign` of the site's LiquidJS",
        ),
        (
            "l.options.jsTruthy = true",
            "",
            "{% if '' %}T{% else %}F{% endif %}",
            "sets the option `jsTruthy` of the site's LiquidJS",
        ),
        (
            "l.filters.upcase = () => 'MINE'",
            "",
            upcase,
            "replaces the filter `upcase` of the site's LiquidJS",
        ),
    ] {
        let config = format!(
            r#"c.addLiquidTag("hi", (l) => {{ {make}; return {{ render() {{ {render}; return "HI"; }} }}; }});"#
        );
        let s = Site::new(&config, "", &[("a.liquid", "{% hi %}"), ("b.liquid", b)]);
        let (ok, text) = s.build(Some(&m));
        assert!(!ok, "{config}: {text}");
        assert_eq!(s.page("a/index.html"), "", "{config}: {text}");
        assert!(text.contains(why), "{config}: {text}");
    }
    let s = Site::new(
        r#"c.addLiquidTag("hi", (l) => {
            l.registerFilter("mine", () => "MINE");
            l.registerTag("bye", { render: () => "BYE" });
            return { render: () => "HI" };
        });"#,
        "",
        &[("a.liquid", "{% hi %}{% bye %}{{ 1 | mine }}")],
    );
    let (ok, text) = s.build(Some(&m));
    assert!(ok, "{text}");
    assert_eq!(s.page("a/index.html"), "HIBYEMINE");
}

/// The render plugin's tags run in Brrrty's own Liquid only.
#[test]
fn the_render_plugins_tag_next_to_a_custom_one_is_refused_by_name() {
    if node_version::older_than(22, 12, "the config `require`s 11ty, an ES module") {
        return;
    }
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

#[test]
fn a_shortcode_that_reads_this_ctx_through_a_helper_is_refused_not_given_nothing() {
    let Some(m) = packages() else { return };
    let s = Site::new(
        r#"const read = (t) => t["c" + "tx"];
        c.addShortcode("h", function () { return typeof read(this); });"#,
        "",
        &[("a.liquid", "{% h %}")],
    );
    let (ok, said) = s.build(Some(&m));
    assert!(!ok, "{said}");
    assert!(said.contains("this.ctx"), "{said}");
}

#[test]
fn the_sites_own_liquid_takes_what_javascript_takes_as_true_from_eleventy_4() {
    let Some(m) = packages() else { return };
    // Both the template, which renders in Node for its tag, and the engine the tag gets.
    let config = r#"c.addLiquidTag("hi", (l) => ({ render: () => l.parseAndRender("{% if '' %}T{% else %}F{% endif %}") }));"#;
    for (version, page) in [("3.1.8", "TT0"), ("4.0.0-alpha.10", "FFD")] {
        let b = r#"{% hi %}{% if "" %}T{% else %}F{% endif %}{{ 0 | default: "D" }}"#;
        let s = Site::new(config, "", &[("b.liquid", b)]);
        let modules = s.0.path().join("node_modules");
        fs::create_dir_all(modules.join("@11ty/eleventy")).unwrap();
        std::os::unix::fs::symlink(m.join("liquidjs"), modules.join("liquidjs")).unwrap();
        fs::write(
            modules.join("@11ty/eleventy/package.json"),
            format!(r#"{{"version":"{version}"}}"#),
        )
        .unwrap();
        let (ok, text) = s.build(None);
        assert!(ok, "{version}: {text}");
        assert_eq!(s.page("b/index.html"), page, "{version}");
    }
}

/// The site's own LiquidJS has the filters Brrrty's Liquid has: of a name that a plugin and the
/// config both add, the one added last.
#[test]
fn the_sites_liquidjs_gets_the_filters_that_won() {
    let Some(m) = packages() else { return };
    let config = r#"
        const base = c.resolvePlugin("@11ty/eleventy/html-base-plugin");
        const tag = () => ({ parse() {}, render: async () => "tag" });
        c.addLiquidTag("t", tag);
        c.addFilter("htmlBaseUrl", (s) => `body:${s}`);
        c.addFilter("addPathPrefixToFullUrl", (s) => `body:${s}`);
        c.addPlugin(base);
        c.addPlugin((c) => { c.addFilter("htmlBaseUrl", (s) => `later:${s}`); });
"#;
    let page =
        "{% t %} {{ \"/a/\" | htmlBaseUrl }} {{ \"https://x.org/\" | addPathPrefixToFullUrl }}";
    let s = Site::new(config, "", &[("l.liquid", page)]);
    let (ok, text) = s.build(Some(&m));
    assert!(ok, "{text}");
    assert_eq!(s.page("l/index.html"), "tag later:/a/ https://x.org/");
}

/// `renderContent` of the config, added after `RenderPlugin`, in the site's own LiquidJS too.
#[test]
fn the_sites_liquidjs_calls_the_configs_later_render_content() {
    let Some(m) = packages() else { return };
    let config = r#"
        const tag = () => ({ parse() {}, render: async () => "tag" });
        c.addLiquidTag("t", tag);
        c.addPlugin(require("@11ty/eleventy").RenderPlugin);
        c.addPlugin((c) => { c.addFilter("renderContent", (s) => `SYNC:${s}`); });
"#;
    let page = "{% t %} {{ \"*a*\" | renderContent: \"md\" }}";
    let s = Site::new(config, "", &[("l.liquid", page)]);
    let (ok, text) = s.build(Some(&m));
    assert!(ok, "{text}");
    assert_eq!(s.page("l/index.html"), "tag SYNC:*a*");
}

/// How many times a build of `s` told the worker a render was over, and what it said.
fn renders_ended(s: &Site, modules: &Path) -> (bool, String) {
    std::os::unix::fs::symlink(modules, s.0.path().join("node_modules")).unwrap();
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(s.0.path())
        .args(["build", "--input", "src"])
        .env_remove("BRRRTY_NODE")
        .env_remove("SOURCE_DATE_EPOCH")
        .env("BRRRTY_JS_TRACE", "1")
        .output()
        .expect("run brrrty");
    let text = String::from_utf8_lossy(&o.stderr).into_owned();
    assert!(o.status.success(), "{text}");
    (text.contains("renderOver: "), text)
}

/// What a template rendered in Node gives back is Brrrty's own: no later call of the page can
/// change anything in it, so there is nothing to compare when the render is over (#1161).
#[test]
fn a_template_rendered_in_node_costs_one_request() {
    let Some(m) = packages() else { return };
    let s = Site::new(
        HI,
        "",
        &[
            ("a.liquid", "<{% hi %}>"),
            ("b.liquid", "<{% hi %}{% assign x = 1 %}>"),
        ],
    );
    let (ended, text) = renders_ended(&s, &m);
    assert!(!ended, "{text}");
    assert_eq!(s.page("a/index.html"), "<HI>");
}

/// Keeping track of what a render reads costs time on every read (brrrty#1398), so a build does it
/// only where a tag writes: from the start where its source shows that, and else once it has, by
/// being run again.
#[test]
fn reads_are_tracked_only_where_a_tag_writes() {
    let Some(m) = packages() else { return };
    const AGAIN: &str = "the build is made again: a tag writes to an object in the page's data";
    const TRACKED: &str = "what renders read is tracked";
    let build = |config: &str, body: &str| {
        let data = ("_data/box.json", r#"{ "a": "A" }"#);
        let s = Site::new(config, "", &[data, ("a.liquid", body)]);
        let (ok, text) = s.build_traced(Some(&m));
        assert!(ok, "{text}");
        (s.page("a/index.html"), text)
    };

    let (page, text) = build(HI, "{% hi %}{{ box.a }}");
    assert_eq!(page, "HIA");
    assert!(!text.contains(AGAIN) && !text.contains(TRACKED), "{text}");

    let (page, text) = build(SET, "{% set box a B %}{{ box.a }}");
    assert_eq!(page, "B");
    assert!(!text.contains(AGAIN) && text.contains(TRACKED), "{text}");

    // The write is in a function the tag calls, which its source doesn't show.
    let hidden = r#"const put = (o) => { o.a = "B"; };
        c.addLiquidTag("put", () => ({ render(ctx) { put(ctx.getSync(["box"])); return ""; } }));"#;
    let (page, text) = build(hidden, "{% put %}{{ box.a }}");
    assert_eq!(page, "B");
    assert!(text.contains(AGAIN) && text.contains(TRACKED), "{text}");
}

/// Brrrty looks through what the site clones for the page's data. sharp clones its options, an
/// image's bytes among them, for each file it makes, and listing the keys of those made a text of
/// each byte's index: a second for each megabyte (#1433). Compared with that listing itself.
#[test]
fn cloning_an_images_bytes_doesnt_look_at_each_of_them() {
    let Some(m) = packages() else { return };
    let timed = r#"c.addFilter("timed", (v) => {
        const bytes = Buffer.alloc(1 << 20);
        const took = (f) => { const from = process.hrtime.bigint(); f(); return process.hrtime.bigint() - from; };
        const listed = took(() => Reflect.ownKeys(bytes));
        const cloned = took(() => structuredClone({ input: { buffer: bytes } }));
        return cloned * 4n < listed ? "quick" : "slow";
    });"#;
    let s = Site::new(
        &format!("{HI}{timed}"),
        "",
        &[("a.liquid", "{% hi %}{{ 1 | timed }}")],
    );
    let (ok, text) = s.build(Some(&m));
    assert!(ok, "{text}");
    assert_eq!(s.page("a/index.html"), "HIquick", "{text}");
}

/// Looking through what is cloned runs none of the site's code: a class of its own made from bytes
/// is constructed, and asked for its length, only by the site.
#[test]
fn cloning_the_sites_own_kind_of_bytes_runs_none_of_its_code() {
    let Some(m) = packages() else { return };
    let ran = r#"let ran = 0;
    class Bytes extends Uint8Array {
        constructor(...args) { super(...args); ran++; }
        get length() { ran++; return super.length; }
    }
    c.addFilter("ran", (v) => {
        const bytes = new Bytes(4096);
        const plain = Object.defineProperty(new Uint8Array(4096), "length", { get() { ran++; return 4096; } });
        const before = ran;
        structuredClone({ input: { buffer: bytes } });
        structuredClone({ input: { buffer: plain } });
        return `${before},${ran - before}`;
    });"#;
    let s = Site::new(
        &format!("{HI}{ran}"),
        "",
        &[("a.liquid", "{% hi %}{{ 1 | ran }}")],
    );
    let (ok, text) = s.build(Some(&m));
    assert!(ok, "{text}");
    assert_eq!(s.page("a/index.html"), "HI1,0", "{text}");
}

/// What the site's code put on such bytes is still looked at.
#[test]
fn an_item_put_on_an_images_bytes_and_printed_is_read_whole() {
    let Some(m) = packages() else { return };
    for bytes in ["Buffer.alloc(5000)", "new Uint8Array(5000)", "{}"] {
        let printed = format!(
            r#"c.addFilter("printed", (l) => {{
                const text = require("util").inspect(Object.assign({bytes}, {{ item: l[0] }}), {{ depth: 9 }});
                return String(text.includes("seen"));
            }});"#
        );
        let s = Site::new(
            &format!("{SET}{printed}"),
            "",
            &[
                ("_data/box.json", r#"{ "a": 1 }"#),
                ("a.liquid", "---\ntags: t\n---\n{% set box seen M %}"),
                ("z.liquid", "{{ collections.t | printed }}"),
            ],
        );
        let (ok, text) = s.build(Some(&m));
        assert!(!ok, "{bytes}: {}: {text}", s.page("z/index.html"));
    }
}

#[test]
fn a_tag_in_a_relative_partial_is_found() {
    let Some(modules) = packages() else {
        return;
    };
    let site = Site::new(
        HI,
        "",
        &[
            ("s/page.liquid", "{% include './rel' %}"),
            ("s/rel.liquid", "{% hi %}"),
            ("_includes/rel.liquid", "the other one"),
        ],
    );
    let (ok, out) = site.build(Some(&modules));
    assert!(ok, "{out}");
    let page = fs::read_to_string(site.0.path().join("_site/s/page/index.html")).unwrap();
    assert_eq!(page, "HI");
}
