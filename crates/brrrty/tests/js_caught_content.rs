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
  c.addFilter("metaContent", function (item) {
    const html = item.templateContent;
    let meta;
    try { meta = JSON.parse(item.data.meta); } catch (e) { meta = { none: true }; }
    return html + JSON.stringify(meta);
  });
  c.addFilter("commentContent", function (item) {
    // nothing to catch here
    return item.templateContent;
  });
  const read = (item) => { try { return item.templateContent; } catch (e) { return "none"; } };
  c.addFilter("helperContent", (item) => read(item));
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
    // 11ty stops here ("Tried to use templateContent too early"): its error for a Nunjucks filter
    // hides the one that has it render the feed again. Brrrty has the content.
    let (t, ok, log) = build("", "plainContent");
    assert!(ok, "{log}");
    assert_eq!(
        fs::read_to_string(t.path().join("_site/feed.json")).unwrap(),
        ALL
    );
}

/// Build the site whose feed is the file `name`, and give what it wrote, or the log if it is refused.
fn build_feed(name: &str, body: &str) -> Result<String, String> {
    let front = "---\npermalink: /feed.txt\neleventyExcludeFromCollections: true\n---\n";
    let text = if name.ends_with(".js") {
        body.to_string()
    } else {
        format!("{front}{body}")
    };
    let config = CONFIG.replace(
        "  return { dir",
        "  c.addShortcode(\"caughtItems\", (items) => items.map((p) => p.url + \"=\" + read(p)).join(\"\"));\n  return { dir",
    );
    let (t, ok, log) = build_site(
        &config,
        "---\npermalink: false\neleventyExcludeFromCollections: true\n---\n",
        &[(name, &text)],
    );
    if !ok {
        assert!(!t.path().join("_site/feed.txt").exists(), "{log}");
        return Err(log);
    }
    Ok(fs::read_to_string(t.path().join("_site/feed.txt")).unwrap())
}

fn written(name: &str, body: &str, expected: &str) {
    if !has_node() {
        return;
    }
    // Several builds: which page has its content first varies in Brrrty.
    for _ in 0..3 {
        match build_feed(name, body) {
            Ok(text) => assert_eq!(text, expected),
            Err(log) => panic!("refused: {log}"),
        }
    }
}

fn refused(name: &str, body: &str, who: &str) -> String {
    if !has_node() {
        return String::new();
    }
    let mut last = String::new();
    for _ in 0..3 {
        match build_feed(name, body) {
            Ok(text) => panic!("written: {text}"),
            Err(log) => {
                assert!(log.contains(who) && log.contains("hub.md"), "{log}");
                last = log;
            }
        }
    }
    last
}

// What 11ty 3.1.8 wrote for these: https://github.com/brrrty/corpus/actions/runs/53288141152 and
// https://github.com/brrrty/corpus/actions/runs/53288333303.

#[test]
fn content_a_nunjucks_page_also_shows_itself_is_written() {
    written(
        "src/both.njk",
        "{% for p in collections.all %}{{ p.url }}={{ p | safeContent | dump | safe }} {{ p.templateContent | safe }}{% endfor %}",
        "/posts/p1/=\"<p>post 1</p>\\n\" <p>post 1</p>\n/posts/p2/=\"<p>post 2</p>\\n\" <p>post 2</p>\n/hub/=\"<p>hub</p>\\n\" <p>hub</p>\n",
    );
}

#[test]
fn content_a_liquid_page_also_shows_itself_is_written() {
    written(
        "src/both.liquid",
        "{% for p in collections.all %}{{ p.url }}={{ p | safeContent }} {{ p.templateContent }}{% endfor %}",
        "/posts/p1/=<p>post 1</p>\n <p>post 1</p>\n/posts/p2/=<p>post 2</p>\n <p>post 2</p>\n/hub/=<p>hub</p>\n <p>hub</p>\n",
    );
}

#[test]
fn a_catch_around_something_else_is_written() {
    written(
        "src/meta.liquid",
        "{% for p in collections.all %}{{ p.url }}={{ p | metaContent }}{% endfor %}",
        "/posts/p1/=<p>post 1</p>\n{\"none\":true}/posts/p2/=<p>post 2</p>\n{\"none\":true}/hub/=<p>hub</p>\n{\"none\":true}",
    );
}

#[test]
fn the_word_catch_in_a_comment_is_written() {
    written(
        "src/comment.liquid",
        "{% for p in collections.all %}{{ p.url }}={{ p | commentContent }}{% endfor %}",
        "/posts/p1/=<p>post 1</p>\n/posts/p2/=<p>post 2</p>\n/hub/=<p>hub</p>\n",
    );
}

#[test]
fn a_javascript_template_with_a_catch_around_something_else_is_written() {
    written(
        "src/else.11ty.js",
        r#"module.exports = class {
  data() { return { permalink: "/feed.txt", eleventyExcludeFromCollections: true }; }
  render(d) {
    let n;
    try { n = JSON.parse(d.title).n; } catch (e) { n = "no"; }
    return n + d.collections.all.map((p) => p.url + p.templateContent).join("");
  }
};"#,
        "no/posts/p1/<p>post 1</p>\n/posts/p2/<p>post 2</p>\n/hub/<p>hub</p>\n",
    );
}

#[test]
fn content_another_liquid_filter_reads_without_a_catch_is_written() {
    // The second filter's error has 11ty render the page again.
    written(
        "src/two.liquid",
        "{% for p in collections.all %}{{ p | helperContent }}{{ p | commentContent }}{% endfor %}",
        "<p>post 1</p>\n<p>post 1</p>\n<p>post 2</p>\n<p>post 2</p>\n<p>hub</p>\n<p>hub</p>\n",
    );
}

#[test]
fn a_catch_in_a_helper_is_refused() {
    // 11ty writes `/hub/=none`.
    let log = refused(
        "src/helper.njk",
        "{% for p in collections.all %}{{ p.url }}={{ p | helperContent | safe }}{% endfor %}",
        "the filter `helperContent`",
    );
    // Without the `catch`, 11ty would stop at a Nunjucks filter's error.
    assert!(!log.contains("remove the `catch`"), "{log}");
    let log = refused(
        "src/short.njk",
        "{% caughtItems collections.all %}",
        "the shortcode `caughtItems`",
    );
    assert!(!log.contains("remove the `catch`"), "{log}");
}

#[test]
fn a_catch_in_liquid_or_a_javascript_template_is_refused() {
    let log = refused(
        "src/caught.liquid",
        "{% for p in collections.all %}{{ p.url }}={{ p | helperContent }}{% endfor %}",
        "the filter `helperContent`",
    );
    if has_node() {
        assert!(log.contains("remove the `catch`"), "{log}");
    }
    let log = refused(
        "src/caught.11ty.js",
        r#"const read = (p) => { try { return p.templateContent; } catch (e) { return "none"; } };
module.exports = class {
  data() { return { permalink: "/feed.txt", eleventyExcludeFromCollections: true }; }
  render(d) { return d.collections.all.map((p) => p.url + read(p)).join(""); }
};"#,
        "caught.11ty.js",
    );
    if has_node() {
        assert!(log.contains("remove the `catch`"), "{log}");
    }
}

/// A feed of more pages than Brrrty asks a function about.
#[test]
fn a_long_feed_is_refused_only_where_the_error_is_caught() {
    if !has_node() {
        return;
    }
    let posts: Vec<(String, String)> = (10..40)
        .map(|n| {
            (
                format!("src/posts/q{n}.md"),
                format!(
                    "---\ntags: posts\ndate: 2023-01-{:02}\n---\npost {n}\n",
                    n - 9
                ),
            )
        })
        .collect();
    for (filter, ok) in [("commentContent", true), ("helperContent", false)] {
        let feed = format!(
            "---\npermalink: /feed.txt\neleventyExcludeFromCollections: true\n---\n{{% for p in collections.all %}}{{{{ p | {filter} }}}}{{% endfor %}}"
        );
        let mut more: Vec<(&str, &str)> = vec![("src/long.liquid", &feed)];
        more.extend(posts.iter().map(|(p, b)| (p.as_str(), b.as_str())));
        let (t, built, log) = build_site(
            CONFIG,
            "---\npermalink: false\neleventyExcludeFromCollections: true\n---\n",
            &more,
        );
        assert_eq!(built, ok, "{log}");
        if ok {
            let text = fs::read_to_string(t.path().join("_site/feed.txt")).unwrap();
            assert_eq!(text.matches("<p>").count(), 33, "{text}");
        } else {
            assert!(log.contains("helperContent"), "{log}");
        }
    }
}

/// A `nunjucks` that reads content as a template does (`READ`), or through the config's
/// `safeContent` filter (`SAFE`).
const NUNJUCKS: &str = r#"class Template {
  constructor(src, env, path) { this.src = src; this.env = env; }
  render(ctx) {
    const read = (f) => ctx.collections.all.map((p) => p.url + "=" + JSON.stringify(f(p)) + "\n").join("");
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
