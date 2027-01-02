//! A function that catches 11ty's "used templateContent too early" error: 11ty renders the page
//! once and keeps what the `catch` gave. Brrrty writes what 11ty does, or refuses the page.
//!
//! 11ty 3.1.8 wrote these files (https://github.com/brrrty/corpus/actions/runs/53226416778):
//! `/hub/=null` in the feed that declares nothing, and the hub's content where it declares `all`.

use std::fs;
use std::process::Command;

const CONFIG: &str = r#"module.exports = function (c) {
  c.addFilter("safeContent", function (item) {
    try { return item.templateContent || null; } catch (e) { return null; }
  });
  c.addFilter("plainContent", (item) => item.templateContent);
  return { dir: { input: "src" }, markdownTemplateEngine: "njk" };
};
"#;

const ALL: &str =
    "/posts/p1/=\"<p>post 1</p>\\n\"\n/posts/p2/=\"<p>post 2</p>\\n\"\n/hub/=\"<p>hub</p>\\n\"\n";

fn has_node() -> bool {
    let ok = Command::new("node").arg("--version").output().is_ok();
    if !ok {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node");
        eprintln!("skipped: no node on PATH");
    }
    ok
}

/// Build the site whose feed has `front` in its front matter and reads with `filter`.
fn build(front: &str, filter: &str) -> (tempfile::TempDir, bool, String) {
    let feed = format!(
        "---\npermalink: /feed.json\neleventyExcludeFromCollections: true\n{front}---\n{{% for p in collections.all %}}{{{{ p.url }}}}={{{{ p | {filter} | dump | safe }}}}\n{{% endfor %}}"
    );
    build_site(CONFIG, &feed, &[])
}

/// Build the posts and the hub, with this config, feed and `more` files.
fn build_site(
    config: &str,
    feed: &str,
    more: &[(&str, &str)],
) -> (tempfile::TempDir, bool, String) {
    let t = tempfile::tempdir().unwrap();
    let files = [
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        ("eleventy.config.js", config),
        ("src/feed.njk", feed),
        (
            "src/posts/p1.md",
            "---\ntags: posts\ndate: 2024-01-01\n---\npost 1\n",
        ),
        (
            "src/posts/p2.md",
            "---\ntags: posts\ndate: 2024-01-02\n---\npost 2\n",
        ),
        (
            "src/hub.md",
            "---\neleventyImport:\n  collections: [posts]\ndate: 2024-02-01\n---\nhub\n",
        ),
    ];
    for (rel, body) in files.iter().chain(more) {
        let p = t.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .arg("build")
        .env_remove("BRRRTY_NODE")
        .output()
        .expect("run brrrty");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    (t, o.status.success(), text)
}

#[test]
fn caught_content_11ty_has_not_rendered_yet_is_refused() {
    if !has_node() {
        return;
    }
    // Several builds: which page has its content first varies in Brrrty.
    for _ in 0..5 {
        let (t, ok, log) = build("", "safeContent");
        assert!(!ok, "{log}");
        assert!(log.contains("safeContent"), "{log}");
        assert!(log.contains("hub.md"), "{log}");
        assert!(!t.path().join("_site/feed.json").exists(), "{log}");
    }
}

#[test]
fn caught_content_11ty_has_rendered_is_written() {
    if !has_node() {
        return;
    }
    let (t, ok, log) = build("eleventyImport:\n  collections: [all]\n", "safeContent");
    assert!(ok, "{log}");
    assert_eq!(
        fs::read_to_string(t.path().join("_site/feed.json")).unwrap(),
        ALL
    );
}

#[test]
fn content_read_without_a_catch_is_written() {
    if !has_node() {
        return;
    }
    // 11ty renders the feed again, after the hub.
    let (t, ok, log) = build("", "plainContent");
    assert!(ok, "{log}");
    assert_eq!(
        fs::read_to_string(t.path().join("_site/feed.json")).unwrap(),
        ALL
    );
}

/// A `nunjucks` that reads content as a template does (`READ`), or through the config's
/// `safeContent` filter (`SAFE`).
const NUNJUCKS: &str = r#"class Template {
  constructor(src, env, path) { this.src = src; this.env = env; }
  render(ctx) {
    const read = (f) => ctx.collections.all.map((p) => p.url + "=" + JSON.stringify(f(p)) + "\\n").join("");
    if (this.src === "{{READ}}") return read((p) => p.templateContent);
    if (this.src === "{{SAFE}}") return read((p) => this.env.getFilter("safeContent")(p));
    return this.src;
  }
}
class Environment {
  constructor() { this.filters = {}; this.globals = {}; }
  getFilter(n) { return this.filters[n]; }
  addFilter(n, f) { this.filters[n] = f; }
  addGlobal(n, v) { this.globals[n] = v; }
  renderString(src, data, opts) { return new Template(src, this, opts && opts.path).render(data); }
}
module.exports = { Environment, Template };"#;

/// Build the site whose config gives its own Nunjucks environment, and whose feed is `body`.
fn build_library(body: &str) -> (tempfile::TempDir, bool, String) {
    let config = CONFIG.replace(
        "module.exports = function (c) {",
        "const nj = require(\"nunjucks\");\nmodule.exports = function (c) {\n  c.setLibrary(\"njk\", new nj.Environment());",
    );
    let feed =
        format!("---\npermalink: /feed.json\neleventyExcludeFromCollections: true\n---\n{body}");
    build_site(
        &config,
        &feed,
        &[("node_modules/nunjucks/index.js", NUNJUCKS)],
    )
}

#[test]
fn content_an_njk_library_template_reads_is_written() {
    if !has_node() {
        return;
    }
    // Brrrty's own `catch` around the library's render isn't the site's: 11ty renders the feed again.
    for _ in 0..5 {
        let (t, ok, log) = build_library("{{READ}}");
        assert!(ok, "{log}");
        assert_eq!(
            fs::read_to_string(t.path().join("_site/feed.json")).unwrap(),
            ALL
        );
    }
}

#[test]
fn content_a_filter_of_an_njk_library_catches_is_refused() {
    if !has_node() {
        return;
    }
    for _ in 0..5 {
        let (t, ok, log) = build_library("{{SAFE}}");
        assert!(!ok, "{log}");
        assert!(log.contains("the filter `safeContent`"), "{log}");
        assert!(!t.path().join("_site/feed.json").exists(), "{log}");
    }
}
