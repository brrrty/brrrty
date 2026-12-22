//! `config.add_plugin(...)`: the plugins Brrrty has its own version of.
//!
//! `syntaxhighlight` is `@11ty/eleventy-plugin-syntaxhighlight`: fenced
//! code that names a language, and the `{% highlight %}` tag, highlighted
//! with Prism (tests/fixtures/highlight* compare whole sites with 11ty).
//! What Brrrty can't highlight the way 11ty does is refused, page by page.

use std::fs;
use std::path::{Path, PathBuf};

use brrrty_config::{CONFIG_FILE, Clock, load_with};
use brrrty_core::{BuildOptions, BuildReport, Problem, Severity, build, codes};

const NOON_MS: i64 = 1_699_963_200_000;

fn write(root: &Path, rel: &str, body: &str) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, body).unwrap();
}

fn site(script: &str, pages: &[(&str, &str)]) -> (tempfile::TempDir, BuildReport) {
    let t = tempfile::tempdir().unwrap();
    write(
        t.path(),
        CONFIG_FILE,
        &format!("{script}\n#{{ dir: #{{ input: \"src\" }} }}\n"),
    );
    for (name, body) in pages {
        write(t.path(), &format!("src/{name}"), body);
    }
    let cfg = load_with(t.path(), Clock::Fixed(NOON_MS)).unwrap().unwrap();
    let opts = BuildOptions {
        root: t.path().to_path_buf(),
        input: PathBuf::from("src"),
        output: PathBuf::from("_site"),
        config: cfg.build_options(),
        ..Default::default()
    };
    let report = build(&opts, &brrrty_markdown::MarkdownIt::new());
    (t, report)
}

fn load_err(script: &str) -> Problem {
    let t = tempfile::tempdir().unwrap();
    write(t.path(), CONFIG_FILE, script);
    match load_with(t.path(), Clock::Fixed(NOON_MS)) {
        Err(mut p) => {
            assert_eq!(p.len(), 1, "{p:#?}");
            p.remove(0)
        }
        Ok(_) => panic!("expected a problem"),
    }
}

fn out(t: &tempfile::TempDir, rel: &str) -> Option<String> {
    fs::read_to_string(t.path().join("_site").join(rel)).ok()
}

fn errors(r: &BuildReport) -> Vec<&Problem> {
    r.problems
        .iter()
        .filter(|p| p.severity == Severity::Error)
        .collect()
}

const MARKER: &str = r#"config.add_plugin("syntaxhighlight");"#;

/// The pages of a small blog: code in a language, code without one, no
/// code, and a page that reads the first page's content.
fn pages() -> Vec<(&'static str, &'static str)> {
    vec![
        (
            "posts/code.md",
            "---\ntags: posts\n---\n# Code\n\nText.\n\n```js\nlet a = 1;\n```\n",
        ),
        ("posts/plain.md", "---\ntags: posts\n---\n```\nplain\n```\n"),
        (
            "posts/indented.md",
            "---\ntags: posts\n---\nText\n\n    not code in 11ty\n",
        ),
        ("about.md", "# About\n"),
        (
            "list.liquid",
            "{% for p in collections.posts %}{% if p.url == '/posts/code/' %}{{ p.templateContent }}{% endif %}{% endfor %}",
        ),
    ]
}

/// `let a = 1;` as the plugin writes it in `js`.
const JS: &str = "<pre class=\"language-js\"><code class=\"language-js\"><span class=\"token keyword\">let</span> a <span class=\"token operator\">=</span> <span class=\"token number\">1</span><span class=\"token punctuation\">;</span></code></pre>\n";

#[test]
fn highlighted_code_builds_and_so_do_its_readers() {
    let (t, r) = site(MARKER, &pages());
    assert!(errors(&r).is_empty(), "{:#?}", r.problems);
    let code = format!("<h1>Code</h1>\n<p>Text.</p>\n{JS}");
    assert_eq!(out(&t, "posts/code/index.html").unwrap(), code);
    assert_eq!(out(&t, "list/index.html").unwrap(), code);
    // A fence with no language is plain in 11ty too; indented lines are
    // a paragraph (11ty turns markdown-it's `code` rule off).
    assert_eq!(
        out(&t, "posts/plain/index.html").unwrap(),
        "<pre><code>plain\n</code></pre>\n"
    );
    assert_eq!(
        out(&t, "posts/indented/index.html").unwrap(),
        "<p>Text</p>\n<p>not code in 11ty</p>\n"
    );
    assert_eq!(out(&t, "about/index.html").unwrap(), "<h1>About</h1>\n");
}

/// Markdown with a fenced code block in a language: whether 11ty gives it
/// its language's class once or twice depends on whether YAML was loaded
/// before Markdown, which depends on the order pages render in.
const NESTED: &str = "````md\n```js\nx\n```\n````\n";

#[test]
fn code_that_cant_be_highlighted_exactly_is_refused_with_its_reader() {
    let mut pages = pages();
    pages.push((
        "posts/nested.md",
        "---\ntags: posts\n---\nText\n\n````md\n```js\nx\n```\n````\n",
    ));
    pages.push((
        "lists.liquid",
        "{% for p in collections.posts %}{{ p.content }}{% endfor %}",
    ));
    let (t, r) = site(MARKER, &pages);
    let errs = errors(&r);
    let nested = errs
        .iter()
        .find(|p| p.path.as_deref() == Some(Path::new("src/posts/nested.md")))
        .expect("the page is refused");
    assert_eq!(nested.code, codes::SYNTAX_HIGHLIGHT_UNSUPPORTED);
    assert!(
        nested.message.starts_with(
            "the fenced code block in `md` can't be highlighted the way 11ty highlights it: it has Markdown with a fenced code block in a language"
        ),
        "{nested:?}"
    );
    // Line 6 of the file: three lines of front matter, then the body.
    assert_eq!((nested.line, nested.column), (Some(6), Some(1)));
    let lists = errs
        .iter()
        .find(|p| p.path.as_deref() == Some(Path::new("src/lists.liquid")))
        .expect("the reader is refused");
    assert_eq!(lists.code, codes::CONTENT_UNAVAILABLE);
    assert_eq!(errs.len(), 2, "{errs:#?}");
    assert_eq!(out(&t, "posts/nested/index.html"), None);
    assert!(out(&t, "posts/code/index.html").is_some());
}

/// Without the plugin Brrrty can't know the 11ty config highlights code,
/// so fenced code is written plain. PORTING.md says to add it.
#[test]
fn without_the_plugin_code_is_plain() {
    let (t, r) = site("", &pages());
    assert!(errors(&r).is_empty(), "{:#?}", r.problems);
    assert_eq!(
        out(&t, "posts/code/index.html").unwrap(),
        "<h1>Code</h1>\n<p>Text.</p>\n<pre><code class=\"language-js\">let a = 1;\n</code></pre>\n"
    );
}

#[test]
fn a_line_is_given_only_when_liquid_changed_nothing() {
    let (_t, r) = site(
        MARKER,
        &[("a.md", &format!("---\nx: 1\n---\n{{{{ x }}}}\n\n{NESTED}"))],
    );
    let errs = errors(&r);
    assert_eq!(errs.len(), 1, "{errs:#?}");
    assert_eq!(errs[0].code, codes::SYNTAX_HIGHLIGHT_UNSUPPORTED);
    assert_eq!(errs[0].line, None);
}

#[test]
fn languages_brrrty_lacks_are_refused() {
    let (_t, r) = site(MARKER, &[("a.md", "```haskell\nmain = pure ()\n```\n")]);
    let errs = errors(&r);
    assert_eq!(errs.len(), 1, "{errs:#?}");
    assert_eq!(errs[0].code, codes::SYNTAX_HIGHLIGHT_UNSUPPORTED);
    assert!(
        errs[0]
            .message
            .ends_with("Brrrty doesn't have Prism's `haskell` grammar yet"),
        "{:?}",
        errs[0]
    );
}

#[test]
fn the_highlight_tag_highlights() {
    let (t, r) = site(
        MARKER,
        &[
            (
                "a.liquid",
                "{% highlight js %}\nlet a = 1;\n{% endhighlight %}",
            ),
            (
                "b.liquid",
                &format!("x\n {{% highlight md %}}{NESTED}{{% endhighlight %}}"),
            ),
        ],
    );
    assert_eq!(out(&t, "a/index.html").unwrap(), JS.trim_end());
    let errs = errors(&r);
    assert_eq!(errs.len(), 1, "{errs:#?}");
    assert_eq!(errs[0].code, codes::SYNTAX_HIGHLIGHT_UNSUPPORTED);
    assert!(
        errs[0]
            .message
            .starts_with("this `{% highlight %}` can't be highlighted the way 11ty highlights it"),
        "{:?}",
        errs[0]
    );
    assert_eq!((errs[0].line, errs[0].column), (Some(2), Some(2)));
    // Without the plugin 11ty doesn't know the tag.
    let (_t, r) = site("", &[("a.liquid", "{% highlight js %}x{% endhighlight %}")]);
    assert_eq!(errors(&r)[0].code, codes::LIQUID_SYNTAX);
    // Nor when the plugin leaves Liquid out.
    let (_t, r) = site(
        r#"config.add_plugin("syntaxhighlight", #{ template_formats: "md" });"#,
        &[("a.liquid", "{% highlight js %}x{% endhighlight %}")],
    );
    assert_eq!(errors(&r)[0].code, codes::LIQUID_SYNTAX);
}

#[test]
fn where_the_plugin_throws_the_page_fails() {
    let (_t, r) = site(
        r#"config.add_plugin("syntaxhighlight", #{ error_on_invalid_language: true });"#,
        &[("a.md", "```nope\nx\n```\n"), ("b.md", "```js\nx\n```\n")],
    );
    let errs = errors(&r);
    assert_eq!(errs.len(), 1, "{errs:#?}");
    assert_eq!(errs[0].code, codes::SYNTAX_HIGHLIGHT_FAILED);
    assert!(
        errs[0].message.ends_with(
            "\"nope\" is not a valid Prism.js language for eleventy-plugin-syntaxhighlight"
        ),
        "{:?}",
        errs[0]
    );
    let (_t, r) = site(
        r#"let a = object(); a.x = (); config.add_plugin("syntaxhighlight", #{ code_attributes: a });"#,
        &[("a.md", "```js\nx\n```\n")],
    );
    assert_eq!(errors(&r)[0].code, codes::SYNTAX_HIGHLIGHT_FAILED);
    assert!(
        errors(&r)[0].message.ends_with(
            "Attribute \"x\" must have, or evaluate to, a value of type string or number, not \"undefined\"."
        ),
        "{:?}",
        errors(&r)[0]
    );
    // `{% highlight %}` fails the same way.
    let (_t, r) = site(
        r#"config.add_plugin("syntaxhighlight", #{ error_on_invalid_language: true });"#,
        &[("a.liquid", "x\n{% highlight nope %}x{% endhighlight %}")],
    );
    let errs = errors(&r);
    assert_eq!(errs.len(), 1, "{errs:#?}");
    assert_eq!(errs[0].code, codes::SYNTAX_HIGHLIGHT_FAILED);
    assert_eq!(
        errs[0].message,
        "the syntax highlighting plugin fails on this `{% highlight %}`: \"nope\" is not a valid Prism.js language for eleventy-plugin-syntaxhighlight"
    );
    assert_eq!(errs[0].line, Some(2));
}

#[test]
fn options_brrrty_cant_reproduce_are_refused() {
    let cases = [
        (
            r#"#{ preAttributes: #{ tabindex: 0 } }"#,
            "Brrrty doesn't support the option `preAttributes` (`preAttributes` is `pre_attributes` here)",
        ),
        (
            r#"#{ pre_attributes: #{ a: 1, b: 2 } }"#,
            "which sorts its keys",
        ),
        (r#"#{ pre_attributes: #{ a: || "x" } }"#, "has a function"),
        (r#"#{ code_attributes: "x" }"#, "must be an object"),
        (r#"#{ init: || 1 }"#, "`init` gets Prism itself"),
        (r#"#{ trim: 1 }"#, "`trim` must be true or false"),
        (
            r#"#{ languages: ["haskell"] }"#,
            "`languages` has `haskell`: Brrrty doesn't have Prism's `haskell` grammar yet",
        ),
        (
            r#"#{ languages: "js" }"#,
            "`languages` must be a list of strings",
        ),
    ];
    for (options, want) in cases {
        let p = load_err(&format!(
            "config.add_plugin(\"syntaxhighlight\", {options});\n#{{}}"
        ));
        assert_eq!(p.code, codes::CONFIG_INVALID, "{options}");
        assert!(p.message.contains(want), "{options}: {}", p.message);
    }
    let p = load_err(
        "config.add_plugin(\"syntaxhighlight\");\nconfig.add_plugin(\"syntaxhighlight\");\n#{}",
    );
    assert!(p.message.contains("called twice"), "{}", p.message);
}

#[test]
fn an_unknown_plugin_is_refused_where_it_is_added() {
    let p = load_err("let x = 1;\nconfig.add_plugin(\"pwa\");\n");
    assert_eq!(p.code, codes::CONFIG_INVALID);
    assert!(
        p.message.starts_with(
            "add_plugin(\"pwa\", ...): Brrrty doesn't have this plugin. It has `rss`, `syntaxhighlight`"
        ),
        "{p:?}"
    );
    assert_eq!(p.line, Some(2));
}

// ---- rss: `@11ty/eleventy-plugin-rss`'s `feedPlugin` ----
// Byte-for-byte output is pinned by `tests/fixtures/rss`, built with real
// 11ty; these pin the options and what is refused.

const FEED: &str = r#"config.add_plugin("rss", #{
    type: "atom",
    output_path: "/feed.xml",
    collection: #{ name: "posts", limit: 2 },
    metadata: #{ title: "T", base: "https://example.com/" },
});"#;

fn feed_err(options: &str) -> Problem {
    load_err(&format!("config.add_plugin(\"rss\", {options});\n"))
}

#[test]
fn feed_options_are_checked_like_11ty() {
    let cases = [
        (
            "#{}",
            "Missing `collection.name` option in feedPlugin from @11ty/eleventy-plugin-rss.",
        ),
        (
            "#{ collection: #{ name: 5 } }",
            "Only string is supported in `collection.name` option in feedPlugin from @11ty/eleventy-plugin-rss. Received: number",
        ),
        (
            "#{ collection: #{ name: \"p\", sort: \"up\" } }",
            "Invalid `collection.sort` option in feedPlugin from @11ty/eleventy-plugin-rss. Expected \"auto\", \"ascending\", or \"descending\", received: up",
        ),
        (
            "#{ type: \"xml\", collection: #{ name: \"p\" } }",
            "Missing or invalid feed type. Received: xml",
        ),
    ];
    for (options, want) in cases {
        let p = feed_err(options);
        assert_eq!(p.code, codes::CONFIG_INVALID, "{options}");
        assert_eq!(p.message, want, "{options}");
        assert_eq!(p.line, Some(1));
    }
}

#[test]
fn feed_options_brrrty_cant_follow_are_refused() {
    for (options, part) in [
        (
            "#{ collection: #{ name: \"p\" }, html_base_plugin_options: #{} }",
            "doesn't support the option `html_base_plugin_options`",
        ),
        (
            "#{ collection: #{ name: \"p\", limit: 2.5 } }",
            "`collection.limit` is 2.5",
        ),
        (
            "#{ type: \"rss\", collection: #{ name: \"my-posts\" } }",
            "the collection name `my-posts`",
        ),
        (
            "#{ collection: #{ name: \"it's\" } }",
            "the collection name `it's`",
        ),
        (
            "#{ collection: #{ name: \"p\" }, stylesheet: \"{{ x }}\" }",
            "`stylesheet` has Nunjucks tags",
        ),
        (
            "#{ collection: #{ name: \"p\" }, input_path: \"feed.liquid\" }",
            "`input_path` is `feed.liquid`",
        ),
        (
            "#{ collection: #{ name: \"p\" }, input_path: \"../feed.njk\" }",
            "`input_path` is `../feed.njk`",
        ),
    ] {
        let p = feed_err(options);
        assert_eq!(p.code, codes::CONFIG_INVALID, "{options}");
        assert!(p.message.contains(part), "{options}: {}", p.message);
    }
    // Two feeds with one virtual path: 11ty's conflict.
    let p = load_err(&format!("{FEED}\n{FEED}\n"));
    assert!(p.message.starts_with("Virtual template conflict"), "{p:?}");
    assert_eq!(p.line, Some(7));
}

fn posts(more: &[(&'static str, &'static str)]) -> Vec<(&'static str, &'static str)> {
    let mut v = vec![
        (
            "posts/2024-01-01-a.md",
            "---\ntags: posts\ntitle: A\n---\n[x](x/)\n",
        ),
        (
            "posts/2024-01-02-b.md",
            "---\ntags: posts\ntitle: B\n---\nB\n",
        ),
    ];
    v.extend_from_slice(more);
    v
}

#[test]
fn a_feed_builds_with_full_urls() {
    let (t, r) = site(FEED, &posts(&[]));
    assert!(errors(&r).is_empty(), "{:#?}", r.problems);
    let feed = out(&t, "feed.xml").unwrap();
    assert!(
        feed.contains("<link href=\"https://example.com/feed.xml\" rel=\"self\" />"),
        "{feed}"
    );
    assert!(
        feed.contains("&lt;a href=&quot;https://example.com/posts/2024-01-01-a/x/&quot;&gt;"),
        "{feed}"
    );
    assert!(
        feed.find("<title>B</title>") < feed.find("<title>A</title>"),
        "{feed}"
    );
}

#[test]
fn a_feed_of_a_refused_post_is_refused() {
    let script = format!("{MARKER}\n{FEED}");
    let (t, r) = site(
        &script,
        &posts(&[(
            "posts/2024-01-03-c.md",
            "---\ntags: posts\n---\n````md\n```js\nx\n```\n````\n",
        )]),
    );
    let errs = errors(&r);
    let feed = errs
        .iter()
        .find(|p| p.path.as_deref() == Some(Path::new("src/eleventy-plugin-feed-t-atom.njk")))
        .expect("the feed is refused");
    assert_eq!(feed.code, codes::CONTENT_UNAVAILABLE);
    assert_eq!(out(&t, "feed.xml"), None);
    assert!(out(&t, "posts/2024-01-01-a/index.html").is_some());
}

#[test]
fn a_feed_of_a_missing_collection_is_refused() {
    let (t, r) = site(
        r#"config.add_plugin("rss", #{ collection: #{ name: "nope" } });"#,
        &posts(&[]),
    );
    let errs = errors(&r);
    // 11ty stops the build here (`undefined.filter`); a name no tag or
    // config collection has may be one the 11ty config adds, so Brrrty
    // can't build the collections at all.
    assert_eq!(errs.len(), 1, "{errs:#?}");
    assert_eq!(errs[0].code, codes::DATA_UNSUPPORTED);
    assert!(errs[0].message.contains("imports `nope`"), "{:?}", errs[0]);
    assert_eq!(out(&t, "feed.xml"), None);
}

#[test]
fn a_feed_without_a_full_base_is_refused() {
    let (_t, r) = site(
        r#"config.add_plugin("rss", #{ collection: #{ name: "posts" }, metadata: #{ base: "/" } });"#,
        &posts(&[]),
    );
    let errs = errors(&r);
    assert_eq!(errs.len(), 1, "{errs:#?}");
    assert_eq!(errs[0].code, codes::FEED_FAILED);
    assert!(errs[0].message.contains("`metadata.base`"), "{:?}", errs[0]);
}

#[test]
fn a_feed_on_a_files_path_is_refused() {
    let (t, r) = site(FEED, &posts(&[("eleventy-plugin-feed-t-atom.njk", "x")]));
    assert!(
        errors(&r).iter().any(|p| p.code == codes::FEED_UNSUPPORTED),
        "{:#?}",
        r.problems
    );
    assert_eq!(out(&t, "feed.xml"), None);
}

/// `dateToRfc3339` and the like are Nunjucks filters: Liquid doesn't have
/// them in 11ty either. The universal ones work.
#[test]
fn only_the_universal_filters_reach_liquid() {
    let (t, r) = site(
        FEED,
        &posts(&[
            ("a.liquid", "{{ page.date | dateToRfc3339 }}"),
            (
                "b.liquid",
                "{{ '/x/' | htmlBaseUrl: 'https://example.com/s/' }} {{ collections.posts | eleventyFeedHead: -1 | size }}",
            ),
        ]),
    );
    let errs = errors(&r);
    assert_eq!(errs.len(), 1, "{errs:#?}");
    assert_eq!(errs[0].code, codes::LIQUID_UNKNOWN_FILTER);
    assert_eq!(out(&t, "b/index.html").unwrap(), "https://example.com/x/ 1");
}

/// A language that reaches the highlighter only as pages render (here a
/// fence built by a Rhai data file, which no file names) still refuses the
/// pages whose grammar it changes, and nothing is written with the
/// unchanged grammar.
#[test]
fn a_language_from_data_that_changes_a_grammar_refuses_pages() {
    let (t, r) = site(
        MARKER,
        &[
            (
                "_data/snippet.json",
                r#""\u0060\u0060\u0060regex\n^a+$\n\u0060\u0060\u0060""#,
            ),
            ("a.md", "---\ntitle: a\n---\n{{ snippet }}\n"),
            ("b.md", "```js\nconst r = /a+[b-c]/g;\n```\n"),
            ("c.md", "```bash\necho a\n```\n"),
        ],
    );
    let errs = errors(&r);
    assert!(out(&t, "b/index.html").is_none(), "{errs:#?}");
    assert!(out(&t, "a/index.html").is_none());
    assert!(out(&t, "c/index.html").is_some());
    let b = errs
        .iter()
        .find(|p| p.path.as_deref() == Some(Path::new("src/b.md")))
        .expect("b is refused");
    assert_eq!(b.code, codes::SYNTAX_HIGHLIGHT_UNSUPPORTED);
    assert!(
        b.message.contains(
            "src/a.md highlights code in the language `regex`. Loading it changes Prism's `javascript` grammar"
        ),
        "{}",
        b.message
    );
}

/// LiquidJS hands `{% highlight %}` its arguments as written, so
/// `{{ lang }}` there is the language `{{` (and `lang }}` marks lines),
/// as 11ty 3.1.8 writes it; `regex` is never loaded. The scan doesn't know
/// which engine reads a file, and in Nunjucks the shortcode's arguments
/// are expressions, so it counts `{{ lang }}` as any language: the js page
/// and bash pages are refused, never written wrong.
#[test]
fn a_highlight_tag_with_a_variable_language_counts_as_any_language() {
    let (t, r) = site(
        MARKER,
        &[
            (
                "a.liquid",
                "{% assign lang = 'regex' %}{% highlight {{ lang }} %}^a+${% endhighlight %}",
            ),
            ("b.md", "```js\nlet a = 1;\n```\n"),
            ("c.md", "```bash\necho a\n```\n"),
        ],
    );
    assert_eq!(
        out(&t, "a/index.html").as_deref(),
        Some(
            r#"<pre class="language-{{"><code class="language-{{"><span class="highlight-line">^a+$</span></code></pre>"#
        )
    );
    assert!(out(&t, "b/index.html").is_none(), "{:#?}", errors(&r));
    // Any language includes `naniscript`, whose hook acts on every grammar.
    assert!(out(&t, "c/index.html").is_none());
    let errs = errors(&r);
    assert_eq!(errs.len(), 2, "{errs:#?}");
    assert!(
        errs[0]
            .message
            .contains("src/a.liquid:1 names the language `{{`"),
        "{}",
        errs[0].message
    );
}

/// `addPlugin(pluginRss)`, the plugin's default export, adds its filters
/// and no feed: `#{ feed: false }`.
#[test]
fn the_rss_filters_come_without_a_feed() {
    let (t, r) = site(
        r#"config.add_plugin("rss", #{ feed: false });"#,
        &posts(&[
            (
                "feed.njk",
                "---\npermalink: feed.xml\n---\n{{ collections.posts | getNewestCollectionItemDate | dateToRfc3339 }} {{ '/a/' | absoluteUrl('https://example.com/') }} {{ '/b/' | htmlBaseUrl('https://example.com/') }}",
            ),
            (
                "a.liquid",
                "{{ '/x/' | htmlBaseUrl: 'https://example.com/s/' }}",
            ),
        ]),
    );
    assert!(errors(&r).is_empty(), "{:#?}", r.problems);
    assert_eq!(
        out(&t, "feed.xml").unwrap(),
        "2024-01-02T00:00:00Z https://example.com/a/ https://example.com/b/"
    );
    assert_eq!(out(&t, "a/index.html").unwrap(), "https://example.com/x/");
    // No feed of its own: the two posts and the two pages.
    assert_eq!(r.written, 4);
}

#[test]
fn the_rss_filters_take_no_feed_options() {
    for (options, part) in [
        ("#{ feed: true }", "`feed` can only be `false`"),
        (
            "#{ feed: false, collection: #{ name: \"p\" } }",
            "takes no other options",
        ),
    ] {
        let p = feed_err(options);
        assert_eq!(p.code, codes::CONFIG_INVALID, "{options}");
        assert!(p.message.contains(part), "{options}: {}", p.message);
    }
}

/// Brrrty's `rss` plugin is version 3's: a site that installs another
/// version is refused, and a version that changed since `brrrty init`
/// recorded it warns.
#[test]
fn the_rss_plugin_version_is_checked_when_the_config_loads() {
    let t = tempfile::tempdir().unwrap();
    let pkg = |v: &str| {
        write(
            t.path(),
            "package.json",
            &format!(
                "{{\"devDependencies\":{{\"@11ty/eleventy\":\"3.1.8\",\"@11ty/eleventy-plugin-rss\":\"{v}\"}}}}"
            ),
        )
    };
    for script in [
        "config.add_plugin(\"rss\", #{ feed: false });\n",
        &format!("{FEED}\n"),
    ] {
        write(
            t.path(),
            CONFIG_FILE,
            &format!("// RSS plugin: ^3.1.0\n{script}"),
        );
        pkg("^3.1.0");
        let c = load_with(t.path(), Clock::Fixed(NOON_MS)).unwrap().unwrap();
        assert!(c.problems.is_empty(), "{:?}", c.problems);
        pkg("~3.0.0");
        let c = load_with(t.path(), Clock::Fixed(NOON_MS)).unwrap().unwrap();
        assert_eq!(c.problems.len(), 1, "{:?}", c.problems);
        assert_eq!(c.problems[0].code, codes::CONFIG_STALE);
        pkg("^2.0.4");
        let p = load_with(t.path(), Clock::Fixed(NOON_MS)).unwrap_err();
        assert_eq!(p[0].code, codes::CONFIG_UNSUPPORTED, "{p:?}");
        assert!(p[0].message.contains("version ^2.0.4"), "{}", p[0].message);
    }
}

/// A feed's template can't be in the includes or layouts folder, wherever
/// those are.
#[test]
fn a_feed_in_the_includes_folder_is_refused() {
    let p = load_err(
        "config.add_plugin(\"rss\", #{ input_path: \"parts/feed.njk\", collection: #{ name: \"p\" } });\n#{ dir: #{ includes: \"parts\" } }\n",
    );
    assert_eq!(p.code, codes::CONFIG_INVALID);
    assert!(p.message.contains("`parts/feed.njk`"), "{}", p.message);
    // `_includes` is an ordinary folder then.
    let t = tempfile::tempdir().unwrap();
    write(
        t.path(),
        CONFIG_FILE,
        "config.add_plugin(\"rss\", #{ input_path: \"_includes/feed.njk\", collection: #{ name: \"p\" } });\n#{ dir: #{ includes: \"parts\" } }\n",
    );
    assert!(load_with(t.path(), Clock::Fixed(NOON_MS)).is_ok());
}

/// `addPlugin(EleventyHtmlBasePlugin)` with no options: 11ty's `pathPrefix`
/// is `/` in Brrrty, so the plugin rewrites no URL in a page (its transform
/// is off for the default base); what it adds is two filters.
#[test]
fn the_html_base_plugin_adds_its_filters() {
    let (t, r) = site(
        r#"config.add_plugin("htmlbase");"#,
        &[
            (
                "a.liquid",
                "{{ '/x/' | htmlBaseUrl: 'https://example.com/s/' }} {{ '/y/' | htmlBaseUrl }}",
            ),
            (
                "b.njk",
                "{{ '/x/' | htmlBaseUrl('https://example.com/s/') }} {{ 'https://example.com' | addPathPrefixToFullUrl }}",
            ),
            ("c.md", "[l](/c/) <a href=\"d/\">d</a>\n"),
        ],
    );
    assert!(errors(&r).is_empty(), "{:#?}", r.problems);
    assert_eq!(
        out(&t, "a/index.html").unwrap(),
        "https://example.com/x/ /y/"
    );
    assert_eq!(
        out(&t, "b/index.html").unwrap(),
        "https://example.com/x/ https://example.com/"
    );
    assert_eq!(
        out(&t, "c/index.html").unwrap(),
        "<p><a href=\"/c/\">l</a> <a href=\"d/\">d</a></p>\n"
    );
}

/// Without the plugin the filters don't exist.
#[test]
fn the_html_base_filters_need_the_plugin() {
    let (_t, r) = site("", &[("a.liquid", "{{ '/x/' | htmlBaseUrl }}")]);
    assert!(!errors(&r).is_empty());
}

#[test]
fn the_html_base_plugin_refuses_options_it_does_not_have() {
    let p = load_err(r#"config.add_plugin("htmlbase", #{ baseHref: "https://example.com/" });"#);
    assert_eq!(p.code, codes::CONFIG_INVALID);
    assert!(p.message.contains("htmlbase"), "{}", p.message);
    assert!(p.message.contains("baseHref"), "{}", p.message);
}

/// `addPlugin(IdAttributePlugin)` (11ty 3.1.8, `src/Plugins/IdAttributePlugin.js`):
/// every `h1`-`h6` without an `id` gets one from its text with the
/// `slugify` filter, and the page is printed by posthtml.
#[test]
fn the_id_attribute_plugin_gives_headings_ids() {
    let (t, r) = site(
        r#"config.add_plugin("idattribute");"#,
        &[
            (
                "a.md",
                "## Hi\n\ntext\n\n## Hi\n\n### Fish &amp; Chips\n\n#### `code` and *em*\n",
            ),
            (
                "b.html",
                "<h2 id=\"mine\">Kept</h2><h3 id=\"\">Empty id</h3><h4><span eleventy:id-ignore>skip </span>Rest</h4><h5></h5><p>no</p>",
            ),
        ],
    );
    assert!(errors(&r).is_empty(), "{:#?}", r.problems);
    assert_eq!(
        out(&t, "a/index.html").unwrap(),
        "<h2 id=\"hi\">Hi</h2>\n<p>text</p>\n<h2 id=\"hi-2\">Hi</h2>\n<h3 id=\"fish-and-chips\">Fish &amp; Chips</h3>\n<h4 id=\"code-and-em\"><code>code</code> and <em>em</em></h4>\n"
    );
    assert_eq!(
        out(&t, "b/index.html").unwrap(),
        "<h2 id=\"mine\">Kept</h2><h3 id=\"empty-id\">Empty id</h3><h4 id=\"rest\"><span>skip </span>Rest</h4><h5></h5><p>no</p>"
    );
}

/// Only pages written to `.html` go through 11ty's HTML transformer.
#[test]
fn the_id_attribute_plugin_leaves_other_outputs_alone() {
    let (t, r) = site(
        r#"config.add_plugin("idattribute");"#,
        &[("c.html", "---\npermalink: c.xml\n---\n<h2>Hi</h2>")],
    );
    assert!(errors(&r).is_empty(), "{:#?}", r.problems);
    assert_eq!(out(&t, "c.xml").unwrap(), "<h2>Hi</h2>");
}

/// An `id` that clashes with an assigned one is 11ty's error.
#[test]
fn the_id_attribute_plugin_refuses_a_clashing_id() {
    let (t, r) = site(
        r#"config.add_plugin("idattribute");"#,
        &[("d.html", "<p id=\"hi\">x</p><p id=\"hi\">y</p>")],
    );
    let e = errors(&r);
    assert_eq!(e.len(), 1, "{:#?}", r.problems);
    assert!(
        e[0].message.contains("more than one HTML `id` attribute"),
        "{}",
        e[0].message
    );
    assert!(out(&t, "d/index.html").is_none());
}

#[test]
fn without_the_plugin_headings_are_left_alone() {
    let (t, r) = site("", &[("a.md", "## Hi\n")]);
    assert!(errors(&r).is_empty(), "{:#?}", r.problems);
    assert_eq!(out(&t, "a/index.html").unwrap(), "<h2>Hi</h2>\n");
}

#[test]
fn the_id_attribute_plugin_refuses_options_it_does_not_have() {
    let p = load_err(r#"config.add_plugin("idattribute", #{ selector: "h2" });"#);
    assert_eq!(p.code, codes::CONFIG_INVALID);
    assert!(p.message.contains("idattribute"), "{}", p.message);
    assert!(p.message.contains("selector"), "{}", p.message);
}

/// An explicit `id` that matches a heading's assigned one wins; the heading is renumbered.
#[test]
fn the_id_attribute_plugin_renumbers_a_heading_an_id_clashes_with() {
    let (t, r) = site(
        r#"config.add_plugin("idattribute");"#,
        &[("e.html", "<h2>Hi</h2><p id=\"hi\">x</p>")],
    );
    assert!(errors(&r).is_empty(), "{:#?}", r.problems);
    assert_eq!(
        out(&t, "e/index.html").unwrap(),
        "<h2 id=\"hi-2\">Hi</h2><p id=\"hi\">x</p>"
    );
}

/// `addPlugin(InputPathToUrlTransformPlugin)` (11ty 3.1.8, `src/Plugins/InputPathToUrl.js`):
/// a link to a template's source file becomes that page's URL, keeping its `?query` and
/// `#hash`; absolute URLs, fragments and paths that match no template are left alone.
#[test]
fn the_input_path_to_url_plugin_turns_links_to_source_files_into_urls() {
    let (t, r) = site(
        r#"config.add_plugin("inputpathtourl");"#,
        &[
            (
                "a.md",
                "[b](b.md) [c](c.md#top) [d](d.md?x=1) [e](https://e.com/) [f](#f) [g](missing.md) [h](./b.md) [i](/b/)\n",
            ),
            ("b.md", "# B\n"),
            ("c.md", "# C\n"),
            ("d.md", "# D\n"),
            ("e.html", "<img src=\"b.md\"><a href=\"mailto:x@y.z\">m</a>"),
        ],
    );
    assert!(errors(&r).is_empty(), "{:#?}", r.problems);
    assert_eq!(
        out(&t, "a/index.html").unwrap(),
        "<p><a href=\"/b/\">b</a> <a href=\"/c/#top\">c</a> <a href=\"/d/?x=1\">d</a> <a href=\"https://e.com/\">e</a> <a href=\"#f\">f</a> <a href=\"missing.md\">g</a> <a href=\"/b/\">h</a> <a href=\"/b/\">i</a></p>\n"
    );
    assert_eq!(
        out(&t, "e/index.html").unwrap(),
        "<img src=\"/b/\"><a href=\"mailto:x@y.z\">m</a>"
    );
}

/// A link relative to the page's own folder is found too, and the plugin takes no options.
#[test]
fn the_input_path_to_url_plugin_resolves_links_relative_to_the_page() {
    let (t, r) = site(
        r#"config.add_plugin("inputpathtourl");"#,
        &[
            ("posts/one.md", "[two](two.md) [up](../top.md)\n"),
            ("posts/two.md", "# Two\n"),
            ("top.md", "# Top\n"),
        ],
    );
    assert!(errors(&r).is_empty(), "{:#?}", r.problems);
    assert_eq!(
        out(&t, "posts/one/index.html").unwrap(),
        "<p><a href=\"/posts/two/\">two</a> <a href=\"/top/\">up</a></p>\n"
    );
}

#[test]
fn the_input_path_to_url_plugin_refuses_options_it_does_not_have() {
    let p = load_err(r#"config.add_plugin("inputpathtourl", #{ extensions: "html,md" });"#);
    assert_eq!(p.code, codes::CONFIG_INVALID);
    assert!(p.message.contains("inputpathtourl"), "{}", p.message);
    assert!(p.message.contains("extensions"), "{}", p.message);
}

/// 11ty's content map has an entry (possibly empty) for every template, including one that
/// paginates over nothing; a link to it is the normalized input path, not the link as written.
#[test]
fn the_input_path_to_url_plugin_knows_templates_with_no_pages() {
    let (t, r) = site(
        r#"config.add_plugin("inputpathtourl");"#,
        &[
            (
                "empty.md",
                "---\npagination:\n  data: things\n  size: 1\nthings: []\n---\nx\n",
            ),
            ("a.md", "[e](empty.md)\n"),
        ],
    );
    assert!(errors(&r).is_empty(), "{:#?}", r.problems);
    assert_eq!(
        out(&t, "a/index.html").unwrap(),
        "<p><a href=\"./src/empty.md\">e</a></p>\n"
    );
}

/// A `%` that isn't followed by two hex digits is 11ty's `URIError`; the refusal names the
/// plugin and the link as written.
#[test]
fn the_input_path_to_url_plugin_names_a_malformed_escape() {
    let (_t, r) = site(
        r#"config.add_plugin("inputpathtourl");"#,
        &[("z.html", "<a href=\"100%\">x</a>")],
    );
    let e = errors(&r);
    assert_eq!(e.len(), 1, "{:#?}", r.problems);
    assert!(
        e[0].message.contains("InputPathToUrlTransformPlugin"),
        "{}",
        e[0].message
    );
    assert!(e[0].message.contains("`100%`"), "{}", e[0].message);
    assert!(!e[0].message.contains("src/100%"), "{}", e[0].message);
}

/// Each refusal names its own cause: a bad escape, bytes that aren't UTF-8, a name JS objects have.
#[test]
fn the_input_path_to_url_plugin_gives_each_refusal_its_own_cause() {
    let msg = |href: &str| {
        let (_t, r) = site(
            r#"config.add_plugin("inputpathtourl");"#,
            &[("z.html", &format!("<a href=\"{href}\">x</a>"))],
        );
        let e = errors(&r);
        assert_eq!(e.len(), 1, "{href}: {:#?}", r.problems);
        e[0].message.clone()
    };
    let m = msg("100%");
    assert!(m.contains("not followed by two hex digits"), "{m}");
    assert!(!m.contains("UTF-8"), "{m}");

    let m = msg("%FF");
    assert!(m.contains("UTF-8"), "{m}");
    assert!(!m.contains("hex digits"), "{m}");

    let m = msg("constructor");
    assert!(m.contains("a name JavaScript objects have"), "{m}");
    assert!(!m.contains('%'), "{m}");
    assert_eq!(m.matches("constructor").count(), 1, "{m}");
}

// 11ty's RenderPlugin: `renderTemplate`, `renderFile` and `renderContent` render a string or a
// file as a template inside another, with only the data they are given (plus `page` and `eleventy`).

const RENDER: &str = r#"config.add_plugin("render");"#;

#[test]
fn render_template_renders_its_body_in_another_language() {
    let (t, r) = site(
        RENDER,
        &[
            (
                "a.njk",
                "---\ntitle: t\n---\n{% renderTemplate \"md\" %}\n*hi*\n{% endrenderTemplate %}",
            ),
            (
                "b.liquid",
                "---\ntitle: t\nd:\n  n: 5\n---\n[{% renderTemplate \"njk\", d %}{{ n }}|{{ title }}|{{ page.url }}{% endrenderTemplate %}]",
            ),
            (
                "c.njk",
                "---\nd:\n  n: 7\n---\n{% renderTemplate \"liquid\", d %}<{{ n }}> {% raw %}{{ x }}{% endraw %}{% endrenderTemplate %}",
            ),
        ],
    );
    assert!(errors(&r).is_empty(), "{:#?}", r.problems);
    assert_eq!(
        out(&t, "a/index.html").unwrap().trim(),
        "<p><em>hi</em></p>"
    );
    // The page's own data is not shared; `page` is.
    assert_eq!(out(&t, "b/index.html").unwrap(), "[5||/b/]");
    assert_eq!(out(&t, "c/index.html").unwrap(), "<7> {{ x }}");
}

#[test]
fn render_file_and_render_content_render_like_11ty() {
    let (t, r) = site(
        RENDER,
        &[
            ("_includes/part.njk", "part {{ who }}"),
            ("_includes/note.md", "*note*"),
            (
                "a.njk",
                "---\nd:\n  who: me\n---\n{% renderFile \"src/_includes/part.njk\", d %}|{% renderFile \"src/_includes/note.md\" %}",
            ),
            (
                "b.njk",
                "---\nbody: \"**bold**\"\n---\n{{ body | renderContent(\"md\") | safe }}",
            ),
            (
                "c.liquid",
                "---\nbody: \"**bold**\"\n---\n{{ body | renderContent: \"md\" }}",
            ),
        ],
    );
    assert!(errors(&r).is_empty(), "{:#?}", r.problems);
    assert_eq!(
        out(&t, "a/index.html").unwrap().trim(),
        "part me|<p><em>note</em></p>"
    );
    assert_eq!(
        out(&t, "b/index.html").unwrap().trim(),
        "<p><strong>bold</strong></p>"
    );
    assert_eq!(
        out(&t, "c/index.html").unwrap().trim(),
        "<p><strong>bold</strong></p>"
    );
}

#[test]
fn render_file_names_a_missing_file() {
    let (_t, r) = site(RENDER, &[("a.njk", "{% renderFile \"src/nope.njk\" %}")]);
    let e = errors(&r);
    assert_eq!(e.len(), 1, "{:#?}", r.problems);
    assert!(
        e[0].message.contains("Could not find render plugin file for the `renderFile` shortcode, looking for: src/nope.njk"),
        "{}",
        e[0].message
    );
}

#[test]
fn render_options_brrrty_does_not_have_are_refused() {
    let p = load_err(r#"config.add_plugin("render", #{ tagName: "tpl" });"#);
    assert!(p.message.contains("render"), "{}", p.message);
    assert!(p.message.contains("tagName"), "{}", p.message);
}

/// A plain `{% highlight yaml %}` in a page that a data file could give
/// another template language is refused (Nunjucks would read `yaml` as a
/// variable), but the message says so instead of calling `{{ yaml }}` the
/// language the page names.
#[test]
fn a_plain_highlight_tag_refused_as_a_variable_says_why() {
    let (t, r) = site(
        MARKER,
        &[
            (
                "articles/a.md",
                "x\n{% highlight yaml %}\na: 1\n{% endhighlight %}\n",
            ),
            ("articles/articles.11tydata.js", "module.exports = {};"),
            ("b.md", "```css\na{}\n```\n"),
        ],
    );
    assert!(out(&t, "b/index.html").is_none());
    let errs = errors(&r);
    let msg = &errs[0].message;
    assert!(
        msg.contains("src/articles/a.md:2 has `{% highlight yaml %}`")
            && msg.contains("Nunjucks reads `yaml` as a variable")
            && !msg.contains("names the language `{{ yaml }}`"),
        "{msg}"
    );
}

/// A layout's `{% include name %}`, where every page that sets `name`
/// gives a literal file, can include only those files: it must not make
/// every page possibly Nunjucks, which turns a plain `{% highlight yaml %}`
/// into a variable language (brrrty#522).
#[test]
fn a_variable_include_naming_literal_files_does_not_refuse_plain_highlight_tags() {
    let (t, r) = site(
        MARKER,
        &[
            (
                "_includes/category.njk",
                "{% include cardname %}{{ content | safe }}",
            ),
            ("_includes/card.njk", "<p>card</p>"),
            (
                "a.md",
                "---\nlayout: category.njk\ncardname: card.njk\n---\nhi\n",
            ),
            ("b.md", "{% highlight yaml %}\na: 1\n{% endhighlight %}\n"),
        ],
    );
    assert!(errors(&r).is_empty(), "{:#?}", errors(&r));
    assert!(out(&t, "b/index.html").is_some());
}

/// A variable include whose name the scan can't resolve to literal files
/// still counts every file as read by either language.
#[test]
fn a_variable_include_with_an_unresolvable_name_still_refuses() {
    for (layout, a) in [
        // No page sets it.
        ("{% include cardname %}", "---\nlayout: category.njk\n---\n"),
        // A page sets it with a template.
        (
            "{% include cardname %}",
            "---\nlayout: category.njk\ncardname: \"{{ x }}.njk\"\n---\n",
        ),
        // The layout computes it.
        (
            "{% set cardname = x %}{% include cardname %}",
            "---\nlayout: category.njk\ncardname: card.njk\n---\n",
        ),
        // A dotted name.
        (
            "{% include page.card %}",
            "---\nlayout: category.njk\ncard: card.njk\n---\n",
        ),
        // A non-string value.
        (
            "{% include cardname %}",
            "---\nlayout: category.njk\ncardname: [card.njk]\n---\n",
        ),
    ] {
        let (t, r) = site(
            MARKER,
            &[
                ("_includes/category.njk", layout),
                ("_includes/card.njk", "<p>card</p>"),
                ("a.md", a),
                ("b.md", "{% highlight yaml %}\na: 1\n{% endhighlight %}\n"),
            ],
        );
        assert!(
            out(&t, "b/index.html").is_none() && !errors(&r).is_empty(),
            "{layout:?} {a:?}"
        );
    }
}

/// Liquid reads a `{% highlight %}` body as text, so an include tag inside
/// one (a page about Jekyll) names no file and must not make every page
/// possibly Nunjucks (brrrty#522).
#[test]
fn an_include_tag_inside_a_liquid_highlight_body_is_not_an_include() {
    let (t, r) = site(
        MARKER,
        &[
            (
                "a.md",
                "{% highlight html %}\n<style>{% include filename.css %}</style>\n{% endhighlight %}\n",
            ),
            ("b.md", "{% highlight yaml %}\na: 1\n{% endhighlight %}\n"),
        ],
    );
    assert!(errors(&r).is_empty(), "{:#?}", errors(&r));
    assert!(out(&t, "b/index.html").is_some());
}

/// Nunjucks parses the body of a `{% highlight %}` as a template, so an
/// include tag inside one still counts.
#[test]
fn an_include_tag_inside_a_nunjucks_highlight_body_is_still_an_include() {
    let (t, r) = site(
        MARKER,
        &[
            (
                "a.njk",
                "{% highlight \"html\" %}\n<style>{% include filename.css %}</style>\n{% endhighlight %}\n",
            ),
            ("b.md", "{% highlight yaml %}\na: 1\n{% endhighlight %}\n"),
        ],
    );
    assert!(out(&t, "b/index.html").is_none(), "{:#?}", errors(&r));
}

/// Markdown's front matter is highlighted as YAML only once a page 11ty
/// rendered earlier loaded YAML; a `{% highlight %}` tag settles that the
/// same way a fence does.
#[test]
fn a_highlight_tag_with_front_matter_follows_render_order() {
    let tag = "---\ntitle: a\n---\n{% highlight markdown %}\n---\ntitle: x\n---\n# hi\n{% endhighlight %}\n";
    let fence = "---\ntitle: a\n---\n```markdown\n---\ntitle: x\n---\n# hi\n```\n";
    let yaml = "{% highlight yaml %}\na: 1\n{% endhighlight %}\n";
    // An earlier page loaded YAML: both build, and alike.
    let (t, r) = site(MARKER, &[("0.md", yaml), ("a.md", tag)]);
    assert!(errors(&r).is_empty(), "{:#?}", r.problems);
    let tagged = out(&t, "a/index.html").unwrap();
    let (t, r) = site(MARKER, &[("0.md", yaml), ("a.md", fence)]);
    assert!(errors(&r).is_empty(), "{:#?}", r.problems);
    assert_eq!(tagged, out(&t, "a/index.html").unwrap());
    // No page loads YAML first: built the way Prism highlights it with only
    // the Markdown grammar, whose front matter is not tokenized as YAML.
    let (t, r) = site(MARKER, &[("a.md", tag)]);
    assert!(errors(&r).is_empty(), "{:#?}", r.problems);
    let html = out(&t, "a/index.html").unwrap();
    assert!(html.contains(NOT_YAML), "{html}");
    assert!(!html.contains("token key atrule"), "{html}");
    let (t, r) = site(MARKER, &[("a.md", fence)]);
    assert!(errors(&r).is_empty(), "{:#?}", r.problems);
    assert_eq!(html, out(&t, "a/index.html").unwrap());
}

/// What Prism writes for `title: x` in Markdown front matter when YAML was
/// not loaded before Markdown.
const NOT_YAML: &str = "token front-matter yaml language-yaml\">title: x</span>";

/// The first page 11ty renders has no YAML loaded; a page after one that
/// loads it has (brrrty#925).
#[test]
fn markdown_front_matter_is_yaml_only_after_a_page_loaded_yaml() {
    let fence = "---\ntitle: a\n---\n```markdown\n---\ntitle: x\n---\n# hi\n```\n";
    let yaml = "{% highlight yaml %}\na: 1\n{% endhighlight %}\n";
    let (t, r) = site(MARKER, &[("a.md", fence), ("b.md", yaml), ("c.md", fence)]);
    assert!(errors(&r).is_empty(), "{:#?}", r.problems);
    let a = out(&t, "a/index.html").unwrap();
    let c = out(&t, "c/index.html").unwrap();
    assert!(a.contains(NOT_YAML), "{a}");
    assert!(
        !c.contains(NOT_YAML) && c.contains("token key atrule"),
        "{c}"
    );
}

/// A page that loads YAML itself, earlier in 11ty's order (Liquid tags in
/// order, then Markdown fences), highlights its own Markdown front matter as
/// YAML (brrrty#532).
#[test]
fn markdown_front_matter_after_yaml_on_the_same_page_builds() {
    let yaml = "{% highlight yaml %}\na: 1\n{% endhighlight %}\n\n";
    let md = "---\ntitle: x\n---\n# hi\n";
    let head = "---\ntitle: a\n---\n";
    let tag = format!("{head}{yaml}{{% highlight markdown %}}\n{md}{{% endhighlight %}}\n");
    let fence = format!("{head}{yaml}```markdown\n{md}```\n");
    // A fence precedes the YAML tag in the file, but Liquid renders first.
    let fence_first = format!("{head}```markdown\n{md}```\n\n{yaml}");
    for (name, page) in [
        ("tag", &tag),
        ("fence", &fence),
        ("fence first", &fence_first),
    ] {
        let (t, r) = site(MARKER, &[("a.md", page)]);
        assert!(errors(&r).is_empty(), "{name}: {:#?}", r.problems);
        let html = out(&t, "a/index.html").unwrap();
        assert!(
            html.contains("token front-matter yaml language-yaml"),
            "{name}: {html}"
        );
    }
    // The Markdown tag before the YAML tag: Liquid renders it first, so it
    // is not YAML.
    let rev = format!("{head}{{% highlight markdown %}}\n{md}{{% endhighlight %}}\n\n{yaml}");
    let (t, r) = site(MARKER, &[("a.md", &rev)]);
    assert!(errors(&r).is_empty(), "{:#?}", r.problems);
    assert!(out(&t, "a/index.html").unwrap().contains(NOT_YAML));
}

/// Ways a template or page can set an include's variable that the scan must
/// treat as unresolved, so the refusal still names the file the language
/// comes from (brrrty#529).
#[test]
fn a_variable_include_set_by_an_alias_or_macro_parameter_is_unresolved() {
    let layout = "{% include cardname %}{{ content }}";
    let snippet = "{% highlight regex %}\na+\n{% endhighlight %}\n";
    let z = "{% highlight js %}\nlet a = /x/;\n{% endhighlight %}\n";
    for (name, setter) in [
        (
            "alias",
            (
                "p.md",
                "---\nlayout: category.liquid\ncards: [snippet.txt]\npagination: {data: cards, size: 1, alias: cardname}\npermalink: \"p{{ pagination.pageNumber }}/\"\n---\n",
            ),
        ),
        (
            "macro",
            (
                "_includes/m.njk",
                "{% macro card(cardname) %}x{% endmacro %}",
            ),
        ),
        (
            "tablerow",
            (
                "_includes/m.liquid",
                "{% tablerow cardname in rows %}x{% endtablerow %}",
            ),
        ),
        (
            "import",
            ("_includes/m.njk", "{% from \"x.njk\" import cardname %}"),
        ),
    ] {
        let (_t, r) = site(
            MARKER,
            &[
                ("_includes/category.liquid", layout),
                ("_includes/card.liquid", "<p>card</p>"),
                ("snippet.txt", snippet),
                ("z.md", z),
                (
                    "a.md",
                    "---\nlayout: category.liquid\ncardname: card.liquid\n---\n",
                ),
                setter,
            ],
        );
        let msgs: Vec<&str> = errors(&r).iter().map(|e| e.message.as_str()).collect();
        assert!(
            msgs.iter().any(|m| m.contains("src/snippet.txt:1")),
            "{name}: {msgs:#?}"
        );
    }
}
