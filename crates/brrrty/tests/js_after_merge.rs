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
