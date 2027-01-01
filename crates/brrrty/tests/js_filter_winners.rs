//! Which filter of a name a template gets when the config and the plugins Brrrty runs itself (HTML
//! `<base>`, RSS, I18n) both add it: the last one added, in Nunjucks the last asynchronous one if
//! there is any, and on a JavaScript template's `this` a shortcode too. The expected text is what
//! 11ty 3.1.8 writes, from the runs of `probes/1465-*` and `probes/1080-*` in brrrty/corpus.

use std::fs;
use std::process::Command;

fn has_node() -> bool {
    let ok = Command::new("node").arg("--version").output().is_ok();
    if !ok {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node");
        eprintln!("skipped: no node on PATH");
    }
    ok
}

/// The plugins as Brrrty tells them apart. It runs its own in their place, so they throw.
const HTML_BASE: &str = r#"function eleventyHtmlBasePlugin(c) { throw new Error("ran"); c.addFilter("addPathPrefixToFullUrl", (u) => u); }
eleventyHtmlBasePlugin.eleventyPackage = "@11ty/eleventy/html-base-plugin";
eleventyHtmlBasePlugin.eleventyPluginOptions = { unique: true };
module.exports = eleventyHtmlBasePlugin;
"#;
const I18N: &str = r#"function eleventyI18nPlugin(c) { /* __locale_page_resolved */ }
eleventyI18nPlugin.eleventyPackage = "@11ty/eleventy/i18n-plugin";
eleventyI18nPlugin.eleventyPluginOptions = { unique: true };
module.exports = eleventyI18nPlugin;
"#;
const RSS: &str = r#"const rss = () => { throw new Error("ran"); };
rss.eleventyPackage = "@11ty/eleventy-plugin-rss";
rss.eleventyPluginOptions = { unique: true };
export const feedPlugin = () => { throw new Error("ran"); };
feedPlugin.eleventyPluginOptions = { unique: false };
export default rss;
"#;

/// 11ty's `RenderPlugin`, as far as Brrrty reads it before running its own.
const RENDER_PLUGIN: &str = r#"function eleventyRenderPlugin(c, options = {}) {
  async function _renderStringShortcodeFn() {}
  let opts = { tagName: "renderTemplate", tagNameFile: "renderFile" };
  c.addNunjucksTag(opts.tagName, () => ({}));
}
eleventyRenderPlugin.eleventyPackage = "@11ty/eleventy/render-plugin";
module.exports.RenderPlugin = eleventyRenderPlugin;
"#;

/// Builds a site whose config function has `config` as its body, with version `rss` of the RSS
/// plugin, and checks each file of `want`. The config has `rss`, `feedPlugin`, `base` and `i18n`
/// (the plugins) and `feed(type, outputPath, title)` (the options of a feed of `posts`).
fn check_with_rss(rss: &str, config: &str, files: &[(&str, &str)], want: &[(&str, &str)]) {
    if !has_node() {
        return;
    }
    let t = tempfile::tempdir().unwrap();
    let write = |rel: &str, body: &str| {
        let p = t.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    };
    write(
        "brrrty.config.rhai",
        "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
    );
    write("package.json", r#"{"name":"x","type":"module"}"#);
    let eleventy = "node_modules/@11ty/eleventy";
    write(
        &format!("{eleventy}/package.json"),
        r#"{"name":"@11ty/eleventy","version":"3.1.8","main":"src/index.js"}"#,
    );
    write(&format!("{eleventy}/src/index.js"), RENDER_PLUGIN);
    write(
        &format!("{eleventy}/src/Plugins/HtmlBasePlugin.js"),
        HTML_BASE,
    );
    write(&format!("{eleventy}/src/Plugins/I18nPlugin.js"), I18N);
    let package = "node_modules/@11ty/eleventy-plugin-rss";
    write(
        &format!("{package}/package.json"),
        &format!(
            r#"{{"name":"@11ty/eleventy-plugin-rss","version":"{rss}","type":"module","main":"index.js"}}"#
        ),
    );
    write(&format!("{package}/index.js"), RSS);
    write(
        "eleventy.config.js",
        &format!(
            r#"import rss, {{ feedPlugin }} from "@11ty/eleventy-plugin-rss";
const feed = (type, outputPath, title = "T") => ({{ type, outputPath, collection: {{ name: "posts", limit: 0 }}, metadata: {{ title, subtitle: "S", language: "en", base: "https://example.com/", author: {{ name: "A" }} }} }});
export default async (c) => {{
  const base = c.resolvePlugin("@11ty/eleventy/html-base-plugin");
  const i18n = await c.resolvePlugin("@11ty/eleventy/i18n-plugin");
{config}
  return {{ dir: {{ input: "src" }} }};
}};
"#
        ),
    );
    for (rel, body) in files {
        write(&format!("src/{rel}"), body);
    }
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .arg("build")
        .env_remove("BRRRTY_NODE")
        .env("TZ", "UTC")
        .output()
        .expect("run brrrty");
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    for (rel, text) in want {
        let got = fs::read_to_string(t.path().join("_site").join(rel)).unwrap_or_default();
        assert_eq!(&got.trim_end(), text, "{rel}\n{said}");
    }
    assert!(o.status.success(), "{said}");
}

fn check(config: &str, files: &[(&str, &str)], want: &[(&str, &str)]) {
    check_with_rss("3.1.0", config, files, want);
}

/// `/a/` through `htmlBaseUrl` in Nunjucks, Liquid and JavaScript, for `config`.
fn check_base_url(config: &str, [njk, liquid, js]: [&str; 3]) {
    check(
        config,
        &[
            ("n.njk", "{{ \"/a/\" | htmlBaseUrl }}"),
            ("l.liquid", "{{ \"/a/\" | htmlBaseUrl }}"),
            (
                "j.11ty.js",
                "export default function () { return this.htmlBaseUrl(\"/a/\"); }",
            ),
        ],
        &[
            ("n/index.html", njk),
            ("l/index.html", liquid),
            ("j/index.html", js),
        ],
    );
}

/// The same for `locale_url`, on a page in `en`.
fn check_locale_url(config: &str, [njk, liquid, js]: [&str; 3]) {
    check(
        config,
        &[
            ("en/a.md", "a"),
            ("en/n.njk", "{{ \"/a/\" | locale_url }}"),
            ("en/l.liquid", "{{ \"/a/\" | locale_url }}"),
            (
                "en/j.11ty.js",
                "export default function () { return this.locale_url(\"/a/\"); }",
            ),
        ],
        &[
            ("en/n/index.html", njk),
            ("en/l/index.html", liquid),
            ("en/j/index.html", js),
        ],
    );
}

const POST: (&str, &str) = (
    "p.md",
    "---\ntags: posts\ntitle: Hi\ndate: 2024-01-02\n---\nbody",
);
const DATED: (&str, &str) = (
    "d.njk",
    "---\ndate: 2024-01-02\n---\n{{ page.date | dateToRfc822 }}",
);
const PLUGINS_DATE: &str = "Tue, 02 Jan 2024 00:00:00 +0000";
const MINE: &str = r#"c.addPlugin((c) => { c.addNunjucksFilter("dateToRfc822", () => "MINE"); });"#;

#[test]
fn an_async_filter_beats_a_later_sync_one_in_nunjucks_alone() {
    check(
        r#"c.addPlugin(rss);
  c.addPlugin((c) => { c.addFilter("transformWithHtmlBase", () => "SYNC"); c.addNunjucksFilter("htmlToAbsoluteUrls", () => "SYNC2"); });"#,
        &[
            (
                "n.njk",
                "{{ '<a href=\"/b/\">x</a>' | transformWithHtmlBase(\"https://x.org/\") | safe }} {{ '<a href=\"/b/\">x</a>' | htmlToAbsoluteUrls(\"https://x.org/\") | safe }}",
            ),
            (
                "l.liquid",
                "{{ \"<a>\" | transformWithHtmlBase: \"https://x.org/\" }}",
            ),
        ],
        &[
            (
                "n/index.html",
                "<a href=\"https://x.org/b/\">x</a> <a href=\"https://x.org/b/\">x</a>",
            ),
            ("l/index.html", "SYNC"),
        ],
    );
    check_base_url(
        r#"c.addAsyncFilter("htmlBaseUrl", async (s) => `af:${s}`); c.addPlugin(base);"#,
        ["af:/a/", "/a/", "/a/"],
    );
    check_base_url(
        r#"c.addAsyncFilter("htmlBaseUrl", async (s) => `as:${s}`); c.addFilter("htmlBaseUrl", (s) => `sy:${s}`);"#,
        ["as:/a/", "sy:/a/", "sy:/a/"],
    );
}

/// `renderContent` through `RenderPlugin`'s filter and the config's, whichever is added first. The
/// plugin's is asynchronous, so in Nunjucks it beats a later synchronous one.
#[test]
fn a_later_render_content_filter_wins_in_liquid() {
    let files: [(&str, &str); 2] = [
        ("l.liquid", "{{ \"*a*\" | renderContent: \"md\" }}"),
        ("n.njk", "{{ \"*a*\" | renderContent(\"md\") | safe }}"),
    ];
    let mine = r#"c.addFilter("renderContent", (s) => `SYNC:${s}`);"#;
    let plugin =
        r#"const { RenderPlugin } = await import("@11ty/eleventy"); c.addPlugin(RenderPlugin);"#;
    let native = "<p><em>a</em></p>";
    check(
        &format!("{plugin}\n  c.addPlugin((c) => {{ {mine} }});"),
        &files,
        &[("l/index.html", "SYNC:*a*"), ("n/index.html", native)],
    );
    check(
        &format!("{mine}\n  {plugin}"),
        &files,
        &[("l/index.html", native), ("n/index.html", native)],
    );
}

#[test]
fn a_filter_can_wrap_the_plugins_it_replaces() {
    check_base_url(
        r#"c.addPlugin(base);
  c.addPlugin((c) => { const o = c.getFilter("htmlBaseUrl"); c.addFilter("htmlBaseUrl", function (s, ...r) { return "w:" + o.call(this, s, ...r); }); });"#,
        ["w:/a/"; 3],
    );
    check_base_url(
        r#"c.addPlugin(base);
  c.addPlugin((c) => { const o = c.getFilter("htmlBaseUrl"); c.addJavaScriptFunction("htmlBaseUrl", function (s) { return "wj:" + o.call(this, s, "https://x.org/"); }); });"#,
        ["/a/", "/a/", "wj:https://x.org/a/"],
    );
}

/// 11ty skips a `unique` plugin its queue has, wherever it is there. `feedPlugin` adds the RSS
/// plugin while it runs, which isn't queued.
#[test]
fn a_unique_plugin_counts_where_the_queue_has_it() {
    let date = |config: &str, want: &str| {
        check(config, &[POST, DATED], &[("d/index.html", want)]);
    };
    let atom = r#"c.addPlugin(feedPlugin, feed("atom", "/a.xml"));"#;
    date(
        &format!("c.addPlugin(rss); {MINE} c.addPlugin(rss);"),
        "MINE",
    );
    date(&format!("c.addPlugin(rss); {MINE} {atom}"), "MINE");
    date(&format!("{atom} {MINE} c.addPlugin(rss);"), PLUGINS_DATE);
    date(
        &format!(r#"{atom} {MINE} c.addPlugin(feedPlugin, feed("rss", "/b.xml", "U"));"#),
        PLUGINS_DATE,
    );
    check_with_rss(
        "2.0.4",
        &format!("c.addPlugin(rss); {MINE} c.addPlugin(rss); {atom}"),
        &[POST, DATED],
        &[("d/index.html", "MINE")],
    );
    // A plugin of the site's own, too.
    check_base_url(
        r#"const u = (c, o) => { c.addFilter("htmlBaseUrl", (s) => `${o.n}:${s}`); };
  u.eleventyPluginOptions = { unique: true };
  c.addPlugin(u, { n: "one" });
  c.addPlugin((c) => { c.addFilter("htmlBaseUrl", (s) => `mid:${s}`); });
  c.addPlugin(u, { n: "two" });"#,
        ["mid:/a/"; 3],
    );
}

#[test]
fn a_later_shortcode_is_the_function_on_this() {
    check_base_url(
        r#"c.addPlugin(base); c.addPlugin((c) => { c.addShortcode("htmlBaseUrl", (s) => `short:${s}`); });"#,
        ["/a/", "/a/", "short:/a/"],
    );
    check_base_url(
        r#"c.addPlugin(base); c.addPlugin((c) => { c.addPairedShortcode("htmlBaseUrl", (s) => `pair:${s}`); });"#,
        ["/a/", "/a/", "pair:/a/"],
    );
}

/// brrrty#1466: the I18n plugin runs after the config function, so its filters come later.
#[test]
fn the_i18n_plugins_filter_replaces_one_from_the_configs_body() {
    check_locale_url(
        r#"c.addFilter("locale_url", (s) => `body:${s}`); c.addPlugin(i18n, { defaultLanguage: "en" });"#,
        ["/en/a/"; 3],
    );
    check_locale_url(
        r#"c.addAsyncFilter("locale_url", async (s) => `body:${s}`); c.addPlugin(i18n, { defaultLanguage: "en" });"#,
        ["body:/a/", "/en/a/", "/en/a/"],
    );
}

fn atom(href: &str, updated: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<feed xmlns="http://www.w3.org/2005/Atom" xml:lang="en">
  
  <title>T</title>
  <subtitle>S</subtitle>
  <link href="{}" rel="self" />
  <link href="https://example.com/" />
  <updated>{updated}</updated>
  <id>https://example.com/</id>
  <author>
    <name>A</name>
  </author>
  <entry>
    <title>Hi</title>
    <link href="{}" />
    <updated>{updated}</updated>
    <id>{}</id>
    <content type="html">&lt;p&gt;body&lt;/p&gt;
</content>
  </entry>
</feed>"#,
        href.replace('*', "/feed.xml"),
        href.replace('*', "/p/"),
        href.replace('*', "/p/"),
    )
}

/// The feed's template calls filters by name, so it gets the site's own.
#[test]
fn a_feed_uses_the_filters_the_site_replaced() {
    let feed = |config: &str, want: &str| {
        check(
            &format!(r#"c.addPlugin(feedPlugin, feed("atom", "/feed.xml")); {config}"#),
            &[POST],
            &[("feed.xml", want)],
        );
    };
    let date = "2024-01-02T00:00:00Z";
    feed(
        r#"c.addPlugin((c) => { c.addNunjucksFilter("dateToRfc3339", () => "MINE"); c.addFilter("htmlBaseUrl", (s) => `later:${s}`); });"#,
        &atom("later:*", "MINE"),
    );
    feed(
        r#"c.addPlugin((c) => { const o = c.getFilter("htmlBaseUrl"); c.addFilter("htmlBaseUrl", function (s, ...r) { return o.call(this, s, ...r) + "?w"; }); });"#,
        &atom("https://example.com*?w", date),
    );
    feed(
        r#"c.addAsyncFilter("dateToRfc3339", async () => "ASYNC");"#,
        &atom("https://example.com*", "ASYNC"),
    );
    // These lose to the plugin's and to 11ty's own `renderTransforms`, which is asynchronous.
    feed(
        r#"c.addFilter("dateToRfc3339", () => "BODY"); c.addFilter("renderTransforms", () => "BODY");"#,
        &atom("https://example.com*", date),
    );
}

#[test]
fn an_rss_or_json_feed_uses_the_filters_the_site_replaced() {
    check(
        &format!(r#"c.addPlugin(feedPlugin, feed("rss", "/feed.xml")); {MINE}"#),
        &[POST],
        &[(
            "feed.xml",
            r#"<?xml version="1.0" encoding="utf-8"?>
<rss version="2.0" xmlns:dc="http://purl.org/dc/elements/1.1/" xml:base="https://example.com/" xmlns:atom="http://www.w3.org/2005/Atom">
  <channel>
    
    <title>T</title>
    <link>https://example.com/</link>
    <atom:link href="https://example.com/feed.xml" rel="self" type="application/rss+xml" />
    <description>S</description>
    <language>en</language>
    <item>
      <title>Hi</title>
      <link>https://example.com/p/</link><description>&lt;p&gt;body&lt;/p&gt;
</description><pubDate>MINE</pubDate>
      <dc:creator>A</dc:creator>
      <guid>https://example.com/p/</guid>
    </item>
  </channel>
</rss>"#,
        )],
    );
    // One of Nunjucks's own.
    check(
        r#"c.addPlugin(feedPlugin, feed("json", "/feed.json")); c.addFilter("dump", (s) => `"D${s.length}"`);"#,
        &[POST],
        &[(
            "feed.json",
            r#"{
  "version": "https://jsonfeed.org/version/1.1",
  "title": "T",
  "language": "en",
  "home_page_url": "https://example.com/",
  "feed_url": "https://example.com/feed.json",
  "description": "S",
  "authors": [
    {
      "name": "A"
    }
  ],
  "items": [
    {
      "id": "https://example.com/p/",
      "url": "https://example.com/p/",
      "title": "Hi",
      "content_html": "D12",
      "date_published": "2024-01-02T00:00:00Z"
    }
    
  ]
}"#,
        )],
    );
}

/// The site's own Nunjucks environment (`setLibrary`), here a stand-in that calls one filter. A
/// JavaScript function of the name isn't one of its filters.
#[test]
fn an_njk_library_gets_the_filters_that_won() {
    let config = |more: &str| {
        format!(
            r#"c.setLibrary("njk", {{
    filters: {{}},
    getFilter(n) {{ if (!this.filters[n]) throw new Error("filter not found: " + n); return this.filters[n]; }},
    addFilter(n, f) {{ this.filters[n] = f; }},
    addGlobal() {{}},
    renderString(src, data) {{ return this.getFilter(src.replace(/[{{}}\s]/g, "")).call({{ ctx: data }}, "/a/"); }},
  }});
  c.addPlugin(base); c.addPlugin(i18n, {{ defaultLanguage: "en" }}); {more}"#
        )
    };
    let files = [
        ("en/a.md", "a"),
        ("en/b.njk", "{{ htmlBaseUrl }}"),
        ("en/l.njk", "{{ locale_url }}"),
    ];
    check(
        &config(
            r#"c.addFilter("htmlBaseUrl", (s) => `body:${s}`); c.addFilter("locale_url", (s) => `body:${s}`);
  c.addPlugin((c) => { c.addJavaScriptFunction("htmlBaseUrl", (s) => `js:${s}`); });"#,
        ),
        &files,
        &[("en/b/index.html", "/a/"), ("en/l/index.html", "/en/a/")],
    );
    check(
        &config(r#"c.addPlugin((c) => { c.addFilter("htmlBaseUrl", (s) => `later:${s}`); });"#),
        &files,
        &[("en/b/index.html", "later:/a/")],
    );
}
