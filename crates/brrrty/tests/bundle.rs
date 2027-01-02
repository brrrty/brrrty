//! 11ty's bundle plugin, `eleventyConfig.addBundle`: `{% css %}` collects code, `getBundle` prints it.

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

fn has_node() -> bool {
    let ok = Command::new("node").arg("--version").output().is_ok();
    if !ok {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node");
        eprintln!("skipped: no node on PATH");
    }
    ok
}

fn site(files: &[(&str, &str)]) -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    for (rel, body) in files {
        let p = t.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }
    t
}

fn run(dir: &Path, cmd: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(dir)
        .arg(cmd)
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

fn config(add: &str) -> String {
    format!("module.exports = function (eleventyConfig) {{\n  {add}\n}};\n")
}

#[test]
fn a_page_prints_the_css_it_collected() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        (
            "eleventy.config.js",
            &config("eleventyConfig.addBundle(\"css\");"),
        ),
        ("package.json", "{}"),
        (
            "index.njk",
            "{% css %}a{color:red}{% endcss %}\n<style>{% getBundle \"css\" %}</style>",
        ),
        (
            "other.njk",
            "<style>{% getBundle \"css\" %}</style>{% css %}b{}{% endcss %}{% css %}b{}{% endcss %}{% css %}c{}{% endcss %}",
        ),
    ]);
    let o = run(t.path(), "build");
    assert!(o.status.success(), "{}", text(&o));
    let out = t.path().join("_site");
    assert_eq!(
        fs::read_to_string(out.join("index.html")).unwrap(),
        "\n<style>a{color:red}</style>"
    );
    // Code collected after `getBundle` is in, each entry once, and one page's code stays its own.
    assert_eq!(
        fs::read_to_string(out.join("other/index.html")).unwrap(),
        "<style>b{}\nc{}</style>"
    );
}

#[test]
fn bundle_options_are_refused_by_name() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        (
            "eleventy.config.js",
            &config("eleventyConfig.addBundle(\"css\", { shortcodeName: \"styles\" });"),
        ),
        ("package.json", "{}"),
        ("index.njk", "x"),
    ]);
    let o = run(t.path(), "build");
    assert!(!o.status.success(), "{}", text(&o));
    assert!(text(&o).contains("addBundle"), "{}", text(&o));
}

/// The WebC plugin passes `hoistDuplicateBundlesFor` on to `addBundle`; the bundle plugin ignores
/// options it doesn't know, so 11ty builds and Brrrty must not refuse the config over it.
#[test]
fn an_option_the_bundle_plugin_ignores_is_ignored() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        (
            "eleventy.config.js",
            &config(
                "eleventyConfig.addBundle(\"css\", { hoistDuplicateBundlesFor: [\"css\", \"js\"], hoist: true });",
            ),
        ),
        ("package.json", "{}"),
        (
            "index.njk",
            "{% css %}a{}{% endcss %}<style>{% getBundle \"css\" %}</style>",
        ),
    ]);
    let o = run(t.path(), "build");
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "<style>a{}</style>"
    );
}

fn bundle_site(files: &[(&str, &str)]) -> tempfile::TempDir {
    let mut all = vec![
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        ("package.json", "{}"),
    ];
    all.extend_from_slice(files);
    site(&all)
}

const BOTH: &str = "eleventyConfig.addBundle(\"css\"); eleventyConfig.addBundle(\"js\");";

#[test]
fn entries_are_trimmed_empty_ones_dropped_and_deduplicated_after_the_trim() {
    if !has_node() {
        return;
    }
    let cfg = config(BOTH);
    let t = bundle_site(&[
        ("eleventy.config.js", &cfg),
        (
            "index.njk",
            "{% css %}\n  a { color: red }\n{% endcss %}{% css %}   {% endcss %}{% css %} a { color: red } {% endcss %}<style>{% getBundle \"css\" %}</style>",
        ),
    ]);
    let o = run(t.path(), "build");
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "<style>a { color: red }</style>"
    );
}

#[test]
fn empty_bundle_tags_are_pruned_unless_kept() {
    if !has_node() {
        return;
    }
    let cfg = config(BOTH);
    let t = bundle_site(&[
        ("eleventy.config.js", &cfg),
        (
            "index.njk",
            "<style>{% getBundle \"css\" %}</style><script>{% getBundle \"js\" %}</script><style eleventy:keep>{% getBundle \"css\" %}</style><script src=\"a.js\"></script><script src=\"\"></script><link rel=\"stylesheet\" href=\"\"><p>x</p>",
        ),
    ]);
    let o = run(t.path(), "build");
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "<style></style><script src=\"a.js\"></script><p>x</p>"
    );
}

#[test]
fn comma_buckets_add_to_each_and_get_returns_each() {
    if !has_node() {
        return;
    }
    let cfg = config(BOTH);
    let t = bundle_site(&[
        ("eleventy.config.js", &cfg),
        (
            "index.njk",
            "{% css \"a,b\" %}x{}{% endcss %}{% css \"b\" %}y{}{% endcss %}[{% getBundle \"css\", \"a\" %}][{% getBundle \"css\", \"b\" %}][{% getBundle \"css\", \"a,b\" %}]",
        ),
    ]);
    let o = run(t.path(), "build");
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "[x{}][x{}\ny{}][x{}\ny{}]"
    );
}

#[test]
fn liquid_pages_collect_and_print_bundles() {
    if !has_node() {
        return;
    }
    let cfg = config(BOTH);
    let t = bundle_site(&[
        ("eleventy.config.js", &cfg),
        (
            "index.liquid",
            "{% css %}a{}{% endcss %}<style>{% getBundle \"css\" %}</style>",
        ),
        (
            "other.liquid",
            "<style>{% getBundle \"css\" %}</style>{% css %}b{}{% endcss %}{% css %}b{}{% endcss %}{% css %}c{}{% endcss %}",
        ),
    ]);
    let o = run(t.path(), "build");
    assert!(o.status.success(), "{}", text(&o));
    let out = t.path().join("_site");
    assert_eq!(
        fs::read_to_string(out.join("index.html")).unwrap(),
        "<style>a{}</style>"
    );
    assert_eq!(
        fs::read_to_string(out.join("other/index.html")).unwrap(),
        "<style>b{}\nc{}</style>"
    );
}

#[test]
fn pruning_reserializes_html_pages_like_posthtml() {
    if !has_node() {
        return;
    }
    let cfg = config(BOTH);
    let t = bundle_site(&[
        ("eleventy.config.js", &cfg),
        (
            "index.njk",
            "<p>a<br/>b</p><input disabled><img src=x />{% css %}a{}{% endcss %}<style>{% getBundle \"css\" %}</style>",
        ),
    ]);
    let o = run(t.path(), "build");
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "<p>a<br>b</p><input disabled=\"\"><img src=\"x\"><style>a{}</style>"
    );
}

#[test]
fn pages_that_are_not_html_are_not_pruned() {
    if !has_node() {
        return;
    }
    let cfg = config(BOTH);
    let t = bundle_site(&[
        ("eleventy.config.js", &cfg),
        (
            "feed.njk",
            "---\npermalink: feed.xml\n---\n<script></script><br/>{% css %}a{}{% endcss %}",
        ),
    ]);
    let o = run(t.path(), "build");
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/feed.xml")).unwrap(),
        "<script></script><br/>"
    );
}

#[test]
fn blank_or_missing_href_and_blank_src_are_pruned() {
    if !has_node() {
        return;
    }
    let cfg = config(BOTH);
    let t = bundle_site(&[
        ("eleventy.config.js", &cfg),
        (
            "index.njk",
            "{% css %}a{}{% endcss %}<link rel=\"stylesheet\"><link rel=\"stylesheet\" href=\" \"><link rel=\"STYLESHEET\" eleventy:keep><link rel=\"stylesheet\" href=\"a.css\"><script src=\" \"></script><script src=\"b.js\"></script><style> </style>",
        ),
    ]);
    let o = run(t.path(), "build");
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "<link rel=\"STYLESHEET\" eleventy:keep=\"\"><link rel=\"stylesheet\" href=\"a.css\"><script src=\"b.js\"></script><style> </style>"
    );
}

/// 11ty resolves bundle placeholders, then runs one posthtml pass (the bundle's pruning,
/// then IdAttributePlugin), so a bundled heading gets its id and a pruned element's id
/// never counts.
#[test]
fn the_id_attribute_plugin_runs_after_bundles_are_resolved_and_pruned() {
    if !has_node() {
        return;
    }
    let cfg = config("eleventyConfig.addBundle(\"html\");");
    let t = site(&[
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.add_plugin(\"idattribute\");\n",
        ),
        ("package.json", "{}"),
        ("eleventy.config.js", &cfg),
        (
            "index.njk",
            "{% html %}<h2>Inside</h2>{% endhtml %}<h2>Outside</h2>{% getBundle \"html\" %}",
        ),
        (
            "pruned.njk",
            "<script id=\"x\" src=\"\"></script><p id=\"x\">kept</p>",
        ),
    ]);
    let o = run(t.path(), "build");
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "<h2 id=\"outside\">Outside</h2><h2 id=\"inside\">Inside</h2>"
    );
    assert_eq!(
        fs::read_to_string(t.path().join("_site/pruned/index.html")).unwrap(),
        "<p id=\"x\">kept</p>"
    );
}

/// An integer-named config transform runs in 11ty before the bundle's code goes in, so it sees
/// `/*__EleventyBundle:get:...*/` text, and what it echoes of it gets the code too (real 11ty
/// 3.1.8, probe `r1493-int` in brrrty/corpus).
#[test]
fn an_early_transform_on_a_page_with_a_get_bundle_call_sees_11tys_text() {
    if !has_node() {
        return;
    }
    let add = r#"eleventyConfig.addBundle("css"); eleventyConfig.addTransform("0", (h) => h.replace("x", "y") + "|" + h.length + "|" + h.replace(/</g, "&lt;"));"#;
    let t = bundle_site(&[
        ("eleventy.config.js", &config(add)),
        (
            "index.njk",
            "{% css %}a{color:red}{% endcss %}\n<style>{% getBundle \"css\" %}</style>x<a href=\"{% getBundleFileUrl \"css\" %}\">f</a>",
        ),
    ]);
    assert_eq!(
        built(&t),
        "\n<style>a{color:red}</style>y<a href=\"/6hWWMOcF-m.css\">f</a>|140|\n&lt;style>a{color:red}&lt;/style>x&lt;a href=\"/6hWWMOcF-m.css\">f&lt;/a>"
    );
}

/// A transform that strips comments takes 11ty's placeholder, and the code with it (probes
/// `r1493-strip` and `r1493-strip-selector`).
#[test]
fn a_comment_stripping_transform_removes_a_late_bundles_code() {
    if !has_node() {
        return;
    }
    let strip = r#"eleventyConfig.addTransform("strip", (h) => h.replace(/\/\*[^]*?\*\//g, ""));"#;
    let cases = [
        (
            "{ delayed: true }",
            "{% css %}a{}{% endcss %}<p></p><i>{% getBundle \"css\" %}</i>",
        ),
        (
            "{ bundleHtmlContentFromSelector: \"style\" }",
            "<style>a{}</style><p></p><i>{% getBundle \"css\" %}</i>",
        ),
    ];
    for (options, page) in cases {
        let add = format!("{strip}\n  eleventyConfig.addBundle(\"css\", {options});");
        let t = bundle_site(&[("eleventy.config.js", &config(&add)), ("index.njk", page)]);
        assert_eq!(built(&t), "<p></p><i></i>", "{options}");
    }
}

/// `__` and `*` in 11ty's placeholder are Markdown emphasis, so a `getBundle` inside a
/// paragraph or a heading never gets its code; a link to the bundle's file does (probe
/// `r1493-md`).
#[test]
fn a_get_bundle_in_a_markdown_paragraph_is_emphasis_as_in_11ty() {
    if !has_node() {
        return;
    }
    let t = bundle_site(&[
        (
            "eleventy.config.js",
            &config("eleventyConfig.addBundle(\"css\");"),
        ),
        (
            "index.md",
            "{% css %}a{}{% endcss %}\n\nBODY <i>{% getBundle \"css\" %}</i>\n\n[l]({% getBundleFileUrl \"css\" %})\n\n## H {% getBundle \"css\" %}\n",
        ),
    ]);
    let seen = "/<em><strong>EleventyBundle:get:css:default:EleventyBundle</strong></em>/";
    assert_eq!(
        built(&t),
        format!(
            "<p>BODY <i>{seen}</i></p>\n<p><a href=\"/X1RutGBrXC.css\">l</a></p>\n<h2>H {seen}</h2>\n"
        )
    );
}

/// A call from JavaScript returns 11ty's text too (probe `r1493-js`).
#[test]
fn get_bundle_from_javascript_returns_11tys_text() {
    if !has_node() {
        return;
    }
    let add = r#"const c = eleventyConfig; c.addBundle("css");
  c.addShortcode("viajs", () => { const s = c.getShortcodes(); return s.getBundle("css") + s.getBundleFileUrl("css", "b") + s.getBundle("css", ""); });
  c.addShortcode("seen", () => c.getShortcodes().getBundle("css").replace(/\//g, "\\"));"#;
    let t = bundle_site(&[
        ("eleventy.config.js", &config(add)),
        (
            "index.njk",
            "{% css %}a{}{% endcss %}<i>{% viajs %}</i><b>{% seen %}</b>",
        ),
    ]);
    assert_eq!(
        built(&t),
        r"<i>a{}a{}</i><b>\*__EleventyBundle:get:css:default:EleventyBundle__*\</b>"
    );
}

/// 11ty finds its placeholders by their text, so one written by hand is swapped too (probe
/// `r1493-hand`).
#[test]
fn a_hand_written_placeholder_is_swapped_as_in_11ty() {
    if !has_node() {
        return;
    }
    let key =
        |t: &str, n: &str, b: &str| format!("/*__EleventyBundle:{t}:{n}:{b}:EleventyBundle__*/");
    let page = format!(
        "{{% css %}}a{{}}{{% endcss %}}\n<p>{}</p>\n<p>{}</p>\n<p>{}</p>\n<p>/*__EleventyBundle:get:css:default</p>\n<p>{}</p>\n<p>/*__EleventyBundle:x{}</p>\n",
        key("get", "css", "default"),
        key("nope", "css", "default"),
        key("get", "js", ""),
        key("get", "css", "a:b"),
        key("get", "css", "default"),
    );
    let add =
        "eleventyConfig.addBundle(\"css\"); eleventyConfig.addBundle(\"js\", { delayed: true });";
    let t = bundle_site(&[("eleventy.config.js", &config(add)), ("index.njk", &page)]);
    assert_eq!(
        built(&t),
        format!(
            "\n<p>a{{}}</p>\n<p></p>\n<p></p>\n<p>/*__EleventyBundle:get:css:default</p>\n<p>{}</p>\n<p>/*__EleventyBundle:xa{{}}</p>\n",
            key("get", "css", "a:b"),
        )
    );
}

/// For a bundle the config doesn't add, 11ty's transform throws (probe `r1493-unknown`).
#[test]
fn a_hand_written_placeholder_for_an_unknown_bundle_is_an_error() {
    if !has_node() {
        return;
    }
    let t = bundle_site(&[
        (
            "eleventy.config.js",
            &config("eleventyConfig.addBundle(\"css\");"),
        ),
        (
            "index.njk",
            "<p>/*__EleventyBundle:get:nope:default:EleventyBundle__*/</p>",
        ),
    ]);
    let o = run(t.path(), "build");
    let s = text(&o);
    assert!(!o.status.success(), "{s}");
    assert!(s.contains("the bundle `nope`"), "{s}");
}

/// The selector's plucker leaves an element whose text has the start of a placeholder (probe
/// `r1493-pluck`).
#[test]
fn an_element_with_the_start_of_a_placeholder_is_not_plucked() {
    if !has_node() {
        return;
    }
    let add = "eleventyConfig.addBundle(\"css\", { bundleHtmlContentFromSelector: \"style\" });";
    let t = bundle_site(&[
        ("eleventy.config.js", &config(add)),
        (
            "index.njk",
            "<style>/*__EleventyBundle: note */</style><style>b{}</style><i>{% getBundle \"css\" %}</i>",
        ),
    ]);
    assert_eq!(
        built(&t),
        "<style>/*__EleventyBundle: note */</style><i>b{}</i>"
    );
}

/// U+E000 is a Private Use Area character (icon fonts use it): it is text like any other.
#[test]
fn an_early_transform_on_a_bundle_free_page_with_a_private_use_glyph_still_runs() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        (
            "eleventy.config.js",
            &config("eleventyConfig.addTransform(\"0\", (s) => s.replace(\"x\", \"y\"));"),
        ),
        ("package.json", "{}"),
        ("index.njk", "<i>\u{E000}</i> x"),
    ]);
    let o = run(t.path(), "build");
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "<i>\u{E000}</i> y"
    );
}

/// With bundles on, a page that holds a literal U+E000 but no `getBundle` call keeps it, and an
/// early transform runs on it.
#[test]
fn an_early_transform_on_a_page_with_a_private_use_glyph_and_no_get_bundle_still_runs() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        (
            "eleventy.config.js",
            &config(
                "eleventyConfig.addBundle(\"css\");\n  eleventyConfig.addTransform(\"0\", (s) => s.replace(\"x\", \"y\"));",
            ),
        ),
        ("package.json", "{}"),
        ("index.njk", "<i>\u{E000}</i> x"),
    ]);
    let o = run(t.path(), "build");
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "<i>\u{E000}</i> y"
    );
}

fn css_site(index: &str) -> tempfile::TempDir {
    site(&[
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        (
            "eleventy.config.js",
            &config("eleventyConfig.addBundle(\"css\");"),
        ),
        ("package.json", "{}"),
        ("index.njk", index),
    ])
}

fn built(t: &tempfile::TempDir) -> String {
    let o = run(t.path(), "build");
    assert!(o.status.success(), "{}", text(&o));
    fs::read_to_string(t.path().join("_site/index.html")).unwrap()
}

/// 11ty hoists a non-default bucket printed 2+ times into `default` (`hoistBucket`).
#[test]
fn a_bucket_printed_twice_is_hoisted_into_default() {
    if !has_node() {
        return;
    }
    let t = css_site(
        "{% css \"a\" %}x{}{% endcss %}<style>{% getBundle \"css\", \"a\" %}</style><style>{% getBundle \"css\", \"a\" %}</style><style>{% getBundle \"css\" %}</style>",
    );
    assert_eq!(built(&t), "<style>x{}</style>");
}

/// A bucket printed once stays where it is, and hoisted code follows what `default` held.
#[test]
fn a_bucket_printed_once_is_not_hoisted_and_hoisted_code_follows_default() {
    if !has_node() {
        return;
    }
    let t = css_site(
        "{% css %}d{}{% endcss %}{% css \"a\" %}x{}{% endcss %}{% css \"b\" %}y{}{% endcss %}<i>{% getBundle \"css\", \"a\" %}{% getBundle \"css\", \"a\" %}</i><b>{% getBundle \"css\", \"b\" %}</b><u>{% getBundle \"css\" %}</u>",
    );
    assert_eq!(built(&t), "<i></i><b>y{}</b><u>d{}\nx{}</u>");
}

/// `getBundle` with an empty bucket reads `default`, as 11ty's `bucket || "default"` does.
#[test]
fn get_bundle_with_an_empty_bucket_reads_default() {
    if !has_node() {
        return;
    }
    let t = css_site("{% css %}d{}{% endcss %}<style>{% getBundle \"css\", \"\" %}</style>");
    assert_eq!(built(&t), "<style>d{}</style>");
}

const FILE_CFG: &str = "eleventyConfig.addBundle(\"css\", { toFileDirectory: \"dist\" });";

#[test]
fn get_bundle_file_url_writes_a_hashed_file_in_to_file_directory() {
    if !has_node() {
        return;
    }
    let cfg = config(FILE_CFG);
    let t = bundle_site(&[
        ("eleventy.config.js", &cfg),
        (
            "index.njk",
            "{% css %}a{color:red}{% endcss %}<link rel=\"stylesheet\" href=\"{% getBundleFileUrl \"css\" %}\">",
        ),
        (
            "other.liquid",
            "{% css %}a{color:red}{% endcss %}{% getBundleFileUrl \"css\" %}",
        ),
        ("empty.njk", "[{% getBundleFileUrl \"css\" %}]"),
    ]);
    let o = run(t.path(), "build");
    assert!(o.status.success(), "{}", text(&o));
    let out = t.path().join("_site");
    // sha256 of the code, base64url, first 10 characters; named by the bundle.
    assert_eq!(
        fs::read_to_string(out.join("index.html")).unwrap(),
        "<link rel=\"stylesheet\" href=\"/dist/6hWWMOcF-m.css\">"
    );
    assert_eq!(
        fs::read_to_string(out.join("other/index.html")).unwrap(),
        "/dist/6hWWMOcF-m.css"
    );
    assert_eq!(
        fs::read_to_string(out.join("dist/6hWWMOcF-m.css")).unwrap(),
        "a{color:red}"
    );
    // No code, no file and no URL.
    assert_eq!(
        fs::read_to_string(out.join("empty/index.html")).unwrap(),
        "[]"
    );
}

#[test]
fn a_selector_moves_matching_elements_into_the_bundle_except_eleventy_ignore() {
    if !has_node() {
        return;
    }
    let cfg = config(
        "eleventyConfig.addBundle(\"css\", { toFileDirectory: \"dist\", bundleHtmlContentFromSelector: \"style\" });\n  eleventyConfig.addBundle(\"js\", { toFileDirectory: \"dist\", bundleHtmlContentFromSelector: \"script\" });",
    );
    let t = bundle_site(&[
        ("eleventy.config.js", &cfg),
        (
            "index.njk",
            "<style>a{color:red}</style><p>x</p><style eleventy:ignore>b{}</style><script>console.log(1)</script><style>{% getBundle \"css\" %}</style><script type=\"module\" src=\"{% getBundleFileUrl \"js\" %}\"></script>",
        ),
    ]);
    let o = run(t.path(), "build");
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "<p>x</p><style>b{}</style><style>a{color:red}</style><script type=\"module\" src=\"/dist/CihokcEcBW.js\"></script>"
    );
    assert_eq!(
        fs::read_to_string(t.path().join("_site/dist/CihokcEcBW.js")).unwrap(),
        "console.log(1)"
    );
}

#[test]
fn an_unreadable_selector_is_refused_by_name() {
    if !has_node() {
        return;
    }
    let cfg = config(
        "eleventyConfig.addBundle(\"css\", { bundleHtmlContentFromSelector: \"head > style\" });",
    );
    let t = bundle_site(&[("eleventy.config.js", &cfg), ("index.njk", "x")]);
    let o = run(t.path(), "build");
    assert!(!o.status.success(), "{}", text(&o));
    assert!(
        text(&o).contains("bundleHtmlContentFromSelector"),
        "{}",
        text(&o)
    );
}

#[test]
fn a_to_file_directory_with_a_leading_slash_is_refused_by_name() {
    if !has_node() {
        return;
    }
    // 11ty prints `//dist/<hash>.css` for it, which Brrrty doesn't reproduce.
    let t = bundle_site(&[
        (
            "eleventy.config.js",
            &config("eleventyConfig.addBundle(\"css\", { toFileDirectory: \"/dist\" });"),
        ),
        ("index.njk", "{% getBundleFileUrl \"css\" %}"),
    ]);
    let o = run(t.path(), "build");
    let all = text(&o);
    assert!(all.contains("toFileDirectory"), "{all}");
    assert!(all.contains("leading slash"), "{all}");
    assert!(!t.path().join("_site/index.html").exists(), "{all}");
}

/// 11ty 3.1.8 (corpus probe `bundle-order-site-d`, run 50136241781): the RSS plugin's
/// `renderTransforms` runs the bundle plugin's pluck on each entry, which moves the post's
/// `<style>` out of the entry and into the post's own bundle, ahead of what the layout adds
/// when the post is written. So the entry has no `<style>` and the page's bundle starts with
/// the post's own element.
#[test]
fn a_feed_entry_plucks_into_its_posts_bundle_ahead_of_the_layout() {
    if !has_node() {
        return;
    }
    let cfg =
        config("eleventyConfig.addBundle(\"css\", { bundleHtmlContentFromSelector: \"style\" });");
    let t = site(&[
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.add_plugin(\"rss\", #{ type: \"atom\", output_path: \"/feed.xml\", collection: #{ name: \"posts\", limit: 0 }, metadata: #{ title: \"T\", subtitle: \"S\", language: \"en\", base: \"https://example.com/\", author: #{ name: \"A\" } } });\n",
        ),
        ("package.json", "{}"),
        ("eleventy.config.js", &cfg),
        (
            "_includes/base.njk",
            "<head><style>.layout{}</style><style>{% getBundle \"css\" %}</style></head><body>{{ content | safe }}</body>",
        ),
        (
            "p.md",
            "---\nlayout: base.njk\ntags: posts\ntitle: Hi\ndate: 2024-01-02\n---\n<style>.page{}</style>\n\nbody",
        ),
    ]);
    let o = run(t.path(), "build");
    assert!(o.status.success(), "{}", text(&o));
    let page = fs::read_to_string(t.path().join("_site/p/index.html")).unwrap();
    assert!(page.contains("<style>.page{}\n.layout{}</style>"), "{page}");
    let feed = fs::read_to_string(t.path().join("_site/feed.xml")).unwrap();
    assert!(!feed.contains("style"), "{feed}");
    assert!(feed.contains("&lt;p&gt;body&lt;/p&gt;"), "{feed}");
}

/// A bundle with `bundleHtmlContentFromSelector` is delayed: the config's transforms see its
/// placeholder, not the code, whether they are added before or after `addBundle`, so an edit they
/// make to the text never touches that code (real 11ty 3.1.8, probes `1147-edit` and
/// `1147-edit-first` in brrrty/corpus).
#[test]
fn a_config_transform_on_a_page_with_a_selector_bundle_sees_the_placeholder() {
    if !has_node() {
        return;
    }
    let add = "eleventyConfig.addBundle(\"css\", { bundleHtmlContentFromSelector: \"style\" });";
    let edit = "eleventyConfig.addTransform(\"edit\", (s) => s.replace(\"x\", \"y\").replace(\"red\", \"blue\"));";
    for cfg in [format!("{add}\n  {edit}"), format!("{edit}\n  {add}")] {
        let t = bundle_site(&[
            ("eleventy.config.js", &config(&cfg)),
            (
                "index.njk",
                "<style>a{color:red}</style>\n<style>{% getBundle \"css\" %}</style>\n<p>x</p>",
            ),
        ]);
        let o = run(t.path(), "build");
        assert!(o.status.success(), "{}", text(&o));
        assert_eq!(
            fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
            "\n<style>a{color:red}</style>\n<p>y</p>",
            "{cfg}"
        );
    }
}

/// The code of a selector bundle goes in where a `delayed` one does: after the config's own and
/// `immediate` plugins' transforms, before its queued plugins' (real 11ty 3.1.8, probes
/// `1147-order` and `1147-plugin`).
#[test]
fn a_selector_bundle_swaps_its_code_in_before_the_plugins_transforms() {
    if !has_node() {
        return;
    }
    let mark = r#"const mark = (name) => (h) => h.replace("<p>", "<p>" + name + (h.includes("a{}") ? ":in " : ":out "));"#;
    let bundle = r#"c.addBundle("css", { bundleHtmlContentFromSelector: "style" });"#;
    let queued = r#"c.addPlugin((c) => { c.addTransform("queued", mark("queued")); });"#;
    let cases = [
        (
            format!("{queued}\n  c.addTransform(\"own\", mark(\"own\"));\n  {bundle}"),
            "<p>queued:in own:out </p><i>a{}</i>",
        ),
        (
            format!(
                "{bundle}\n  {queued}\n  c.addPlugin((c) => {{ c.addTransform(\"immediate\", mark(\"immediate\")); }}, {{ immediate: true }});"
            ),
            "<p>queued:in immediate:out </p><i>a{}</i>",
        ),
    ];
    for (add, want) in cases {
        let cfg = format!("module.exports = (c) => {{\n  {mark}\n  {add}\n}};\n");
        let t = bundle_site(&[
            ("eleventy.config.js", &cfg),
            (
                "index.njk",
                "<style>a{}</style><p></p><i>{% getBundle \"css\" %}</i>",
            ),
        ]);
        let o = run(t.path(), "build");
        assert!(o.status.success(), "{}", text(&o));
        assert_eq!(
            fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
            want,
            "{add}"
        );
    }
}

/// Builds `page` with the bundle options and a transform that rewrites and echoes its input.
fn delayed_page(bundle: &str, transform_first: bool, page: &str, rewrite: &str) -> String {
    let tx = format!(
        "eleventyConfig.addTransform(\"seen\", (c) => c.replace({rewrite}) + \"\\n\" + c.replace(/</g, \"&lt;\"));"
    );
    let add = if transform_first {
        format!("{tx}\n  {bundle}")
    } else {
        format!("{bundle}\n  {tx}")
    };
    let t = bundle_site(&[("eleventy.config.js", &config(&add)), ("index.njk", page)]);
    let o = run(t.path(), "build");
    assert!(o.status.success(), "{}", text(&o));
    fs::read_to_string(t.path().join("_site/index.html")).unwrap()
}

const SVG_PAGE: &str =
    "{% svg %}<b></b>{% endsvg %}\n<div>{% getBundle \"svg\" %}</div>\n<b></b>\n";

/// `addBundle(name, { delayed: true })` is read (11ty's `setDelayed`), not refused: the code goes
/// in AFTER the config's transforms, whichever order they were registered in, so a transform
/// sees the placeholder, not the code (real 11ty 3.1.8 probes `bundle-delayed-tx-after` and
/// `-tx-before` in brrrty/corpus).
#[test]
fn a_delayed_bundle_swaps_its_code_in_after_the_transforms() {
    if !has_node() {
        return;
    }
    let want = "\n<div><b></b></div>\n<i></i>\n\n\n&lt;div><b></b>&lt;/div>\n&lt;b>&lt;/b>\n";
    for first in [false, true] {
        let out = delayed_page(
            "eleventyConfig.addBundle(\"svg\", { delayed: true });",
            first,
            SVG_PAGE,
            "/<b><\\/b>/g, \"<i></i>\"",
        );
        assert_eq!(out, want, "transform first: {first}");
    }
}

/// A truthy `delayed` is `Boolean(delayed)` (probe `bundle-delayed-truthy`).
#[test]
fn a_truthy_delayed_is_delayed() {
    if !has_node() {
        return;
    }
    let out = delayed_page(
        "eleventyConfig.addBundle(\"svg\", { delayed: \"yes\" });",
        false,
        SVG_PAGE,
        "/<b><\\/b>/g, \"<i></i>\"",
    );
    assert_eq!(
        out,
        "\n<div><b></b></div>\n<i></i>\n\n\n&lt;div><b></b>&lt;/div>\n&lt;b>&lt;/b>\n"
    );
}

/// `delayed: true` together with a selector: the content is still plucked, but the code goes in
/// after the transforms, which don't see it (probe `bundle-delayed-selector`).
#[test]
fn delayed_wins_over_a_selector() {
    if !has_node() {
        return;
    }
    let out = delayed_page(
        "eleventyConfig.addBundle(\"css\", { bundleHtmlContentFromSelector: \"style\", delayed: true });",
        false,
        "<style>a{color:red}</style>\n<style>{% getBundle \"css\" %}</style>\n<p>x</p>\n",
        "/red/g, \"blue\"",
    );
    assert_eq!(
        out,
        "\n<style>a{color:red}</style>\n<p>x</p>\n\n\n&lt;style>a{color:red}&lt;/style>\n&lt;p>x&lt;/p>\n"
    );
}

/// `delayed: false` is read, not refused, and swaps early like any bundle.
#[test]
fn delayed_false_is_read() {
    if !has_node() {
        return;
    }
    let out = delayed_page(
        "eleventyConfig.addBundle(\"svg\", { delayed: false });",
        false,
        SVG_PAGE,
        "/<b><\\/b>/g, \"<i></i>\"",
    );
    assert!(out.contains("<div><i></i></div>"), "{out}");
}

/// A site adds the bundle plugin itself: `addPlugin(require("@11ty/eleventy-plugin-bundle"))`.
/// Brrrty runs bundles natively, so the package's own source (it calls `htmlTransformer.remove`)
/// must not run as config.
#[test]
fn add_plugin_of_the_bundle_package_registers_the_default_bundles() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        (
            "node_modules/@11ty/eleventy-plugin-bundle/package.json",
            "{\"name\":\"@11ty/eleventy-plugin-bundle\",\"version\":\"3.0.6\",\"main\":\"index.js\"}",
        ),
        (
            "node_modules/@11ty/eleventy-plugin-bundle/index.js",
            "module.exports = function (c) { c.htmlTransformer.remove('html', () => {}); c.addBundle('css'); };\n",
        ),
        (
            "eleventy.config.js",
            "const b = require(\"@11ty/eleventy-plugin-bundle\");\nmodule.exports = (c) => { c.addPlugin(b); };\n",
        ),
        ("package.json", "{}"),
        (
            "index.njk",
            "{% css %}a{color:red}{% endcss %}{% js %}let a;{% endjs %}\n<style>{% getBundle \"css\" %}</style><script>{% getBundle \"js\" %}</script>",
        ),
    ]);
    let o = run(t.path(), "build");
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "\n<style>a{color:red}</style><script>let a;</script>"
    );
}

/// eleventy-plugin-webc 0.11 adds the bundle plugin with `{ hoistDuplicateBundlesFor }`, an option
/// the bundle plugin ignores: it is still the default bundles, run natively.
#[test]
fn add_plugin_of_the_bundle_package_ignores_hoist_duplicate_bundles_for() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        (
            "node_modules/@11ty/eleventy-plugin-bundle/package.json",
            "{\"name\":\"@11ty/eleventy-plugin-bundle\",\"version\":\"3.0.6\",\"main\":\"index.js\"}",
        ),
        (
            "node_modules/@11ty/eleventy-plugin-bundle/index.js",
            "module.exports = function (c) { c.htmlTransformer.remove('html', () => {}); c.addBundle('css'); };\n",
        ),
        (
            "eleventy.config.js",
            "const b = require(\"@11ty/eleventy-plugin-bundle\");\nmodule.exports = (c) => { c.addPlugin(b, { hoistDuplicateBundlesFor: [\"css\", \"js\"] }); };\n",
        ),
        ("package.json", "{}"),
        (
            "index.njk",
            "{% css %}a{color:red}{% endcss %}{% js %}let a;{% endjs %}\n<style>{% getBundle \"css\" %}</style><script>{% getBundle \"js\" %}</script>",
        ),
    ]);
    let o = run(t.path(), "build");
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "\n<style>a{color:red}</style><script>let a;</script>"
    );
}

/// Builds a page with a CSS and a JS bundle, the bundle package (3.0.7, a stand-in that would
/// refuse if it ran as config) added by `config`.
fn added_bundle_package(config: &str) -> (bool, String) {
    let t = site(&[
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        (
            "node_modules/@11ty/eleventy-plugin-bundle/package.json",
            "{\"name\":\"@11ty/eleventy-plugin-bundle\",\"version\":\"3.0.7\",\"main\":\"index.js\"}",
        ),
        (
            "node_modules/@11ty/eleventy-plugin-bundle/index.js",
            "module.exports = function (c) { c.htmlTransformer.remove('html', () => {}); c.addBundle('css'); };\n",
        ),
        (
            "eleventy.config.js",
            &format!(
                "const b = require(\"@11ty/eleventy-plugin-bundle\");\nmodule.exports = (c) => {{ {config} }};\n"
            ),
        ),
        ("package.json", "{}"),
        (
            "index.njk",
            "{% css %}a{color:red}{% endcss %}{% js %}let a;{% endjs %}\n<style>{% getBundle \"css\" %}</style><script>{% getBundle \"js\" %}</script>",
        ),
    ]);
    let o = run(t.path(), "build");
    let page = fs::read_to_string(t.path().join("_site/index.html")).unwrap_or_default();
    match o.status.success() {
        true => (true, page),
        false => (false, text(&o)),
    }
}

/// The plugin never reads an option it doesn't define (a site passes `transform`, singular, holding
/// a function), and an empty `transforms` is its default: neither keeps the bundles from running
/// natively, however the site orders its own `addBundle`.
#[test]
fn add_plugin_of_the_bundle_package_with_options_that_change_nothing() {
    if !has_node() {
        return;
    }
    for config in [
        "c.addPlugin(b, { transform: [async function (code) { return 'x'; }] });",
        "c.addPlugin(b, { transform: [function (code) { return 'x'; }] }); c.addBundle('css');",
        "c.addPlugin(b, { transforms: [] });",
        "c.addPlugin(b, { transforms: undefined, somethingElse: 1 });",
        // `addBundle` only calls `setTransforms` for a truthy value.
        "c.addPlugin(b, { transforms: null });",
        "c.addPlugin(b, { transforms: false });",
        "c.addPlugin(b); c.addBundle('extra', { transforms: null });",
    ] {
        let (ok, out) = added_bundle_package(config);
        assert!(ok, "{config}: {out}");
        assert_eq!(
            out, "\n<style>a{color:red}</style><script>let a;</script>",
            "{config}"
        );
    }
}

/// The plugin's `transforms` go to each of its bundles (`addBundle`), where they run over the
/// bundle's code.
#[test]
fn add_plugin_of_the_bundle_package_runs_its_transforms() {
    if !has_node() {
        return;
    }
    for (config, expected) in [
        (
            "c.addPlugin(b, { transforms: [async function (code) { return this.type; }] });",
            "\n<style>css</style><script>js</script>",
        ),
        (
            "c.addPlugin(b, { transforms: [function () { return 'x'; }, function (code) { return code + 'y'; }] });",
            "\n<style>xy</style><script>xy</script>",
        ),
    ] {
        let (ok, out) = added_bundle_package(config);
        assert!(ok, "{config}: {out}");
        assert_eq!(out, expected, "{config}");
    }
}

/// 11ty throws "Array expected to setTransforms" for anything but a list, and fails to call an
/// entry that isn't a function: both are refused by the option's name. A transform that throws
/// stops the page with its reason.
#[test]
fn transforms_11ty_cannot_run_are_refused() {
    if !has_node() {
        return;
    }
    for (config, expected) in [
        (
            "c.addPlugin(b, { transforms: function () { return 'x'; } });",
            "addBundle (option `transforms`)",
        ),
        (
            "c.addBundle('css', { transforms: ['x'] });",
            "addBundle (option `transforms`)",
        ),
        (
            "c.addPlugin(b, { transforms: [function () { throw new Error('no minifier'); }] });",
            "no minifier",
        ),
        (
            "c.addPlugin(b, { transforms: [() => new Uint16Array(1)] });",
            "a Uint16Array object",
        ),
    ] {
        let (ok, out) = added_bundle_package(config);
        assert!(!ok, "{config}: {out}");
        // The report wraps the reason wherever the temporary path's length puts it.
        let words: Vec<&str> = out.split_whitespace().filter(|w| *w != "│").collect();
        assert!(words.join(" ").contains(expected), "{config}: {out}");
    }
}

/// eleventy-plugin-webc nests bundle 1.x, which keeps its own lists and never calls 11ty's
/// `addBundle`. A later bundle 3 call therefore creates 11ty's `css` and `js` with its
/// `transforms`: the names 1.x took must not swallow them.
#[test]
fn bundle_3_transforms_run_after_a_nested_bundle_1() {
    if !has_node() {
        return;
    }
    let nested = "node_modules/some-plugin/node_modules/@11ty/eleventy-plugin-bundle";
    let t = site(&[
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        (
            "node_modules/@11ty/eleventy-plugin-bundle/package.json",
            "{\"name\":\"@11ty/eleventy-plugin-bundle\",\"version\":\"3.0.7\",\"main\":\"index.js\"}",
        ),
        (
            "node_modules/@11ty/eleventy-plugin-bundle/index.js",
            "module.exports = function (c) { c.htmlTransformer.remove('html', () => {}); };\n",
        ),
        (
            &format!("{nested}/index.js"),
            "function eleventyBundlePlugin(c) {}\nObject.defineProperty(eleventyBundlePlugin, 'eleventyPackage', { value: '@11ty/eleventy-plugin-bundle' });\nmodule.exports = eleventyBundlePlugin;\nmodule.exports.normalizeOptions = (o) => ({ hoistDuplicateBundlesFor: [], ...o });\n",
        ),
        (
            "eleventy.config.js",
            "const one = require(\"./node_modules/some-plugin/node_modules/@11ty/eleventy-plugin-bundle\");\nconst three = require(\"@11ty/eleventy-plugin-bundle\");\nmodule.exports = (c) => { c.addPlugin(one); c.addPlugin(three, { transforms: [function () { return 'x'; }] }); };\n",
        ),
        ("package.json", "{}"),
        (
            "index.njk",
            "{% css %}a{color:red}{% endcss %}<style>{% getBundle \"css\" %}</style>",
        ),
    ]);
    let o = run(t.path(), "build");
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "<style>x</style>"
    );
}

/// A stand-in for bundle 1.0.5 that registers what its `eleventy.shortcodes.js` does: each call
/// has its own lists and `transforms`, and the last call's shortcodes and transform win.
const BUNDLE_1_STAND_IN: &str = r#"
function eleventyBundlePlugin(c, options = {}) {
  const transforms = options.transforms || [];
  const code = { css: [], js: [], html: [] };
  for (const name of Object.keys(code)) {
    c.addPairedShortcode(name, (content) => { code[name].push(content); return ""; });
  }
  c.addShortcode("getBundle", (name) => `[[bundle ${name}]]`);
  c.addTransform("@11ty/eleventy-bundle", async function (content) {
    for (const name of Object.keys(code)) {
      let out = code[name].join("\n");
      for (const f of transforms) out = await f(out);
      content = content.replaceAll(`[[bundle ${name}]]`, () => out);
    }
    return content;
  });
}
Object.defineProperty(eleventyBundlePlugin, "eleventyPackage", { value: "@11ty/eleventy-plugin-bundle" });
module.exports = eleventyBundlePlugin;
module.exports.normalizeOptions = (o) => ({ hoistDuplicateBundlesFor: [], ...o });
"#;

/// Bundle 1.x with `transforms` runs as config JS, where its own shortcodes and transform do the
/// work. Refusing `transforms` by name is for bundle 3 only: here it must neither refuse nor drop them.
#[test]
fn bundle_1_x_transforms_run_wherever_the_plugin_is_added() {
    if !has_node() {
        return;
    }
    let nested = "node_modules/some-plugin/node_modules/@11ty/eleventy-plugin-bundle";
    let one =
        "{\"name\":\"@11ty/eleventy-plugin-bundle\",\"version\":\"1.0.5\",\"main\":\"index.js\"}";
    let three =
        "{\"name\":\"@11ty/eleventy-plugin-bundle\",\"version\":\"3.0.7\",\"main\":\"index.js\"}";
    let three_js =
        "module.exports = function (c) { c.htmlTransformer.remove('html', () => {}); };\n";
    // (the top-level copy's version, the config; `top` is that copy, `nested` a 1.0.5 one)
    let mut wrong = Vec::new();
    for (top, config) in [
        (1, "c.addPlugin(top, { transforms: [f] });"),
        (
            1,
            "c.addPlugin(top); c.addPlugin(top, { transforms: [f] });",
        ),
        (
            1,
            "c.addPlugin(nested); c.addPlugin(top, { transforms: [f] });",
        ),
        (
            3,
            "c.addPlugin(top); c.addPlugin(nested, { transforms: [f] });",
        ),
    ] {
        let (package, source) = match top {
            1 => (one, BUNDLE_1_STAND_IN),
            _ => (three, three_js),
        };
        let t = site(&[
            ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
            (
                "node_modules/@11ty/eleventy-plugin-bundle/package.json",
                package,
            ),
            ("node_modules/@11ty/eleventy-plugin-bundle/index.js", source),
            (&format!("{nested}/package.json"), one),
            (&format!("{nested}/index.js"), BUNDLE_1_STAND_IN),
            (
                "eleventy.config.js",
                &format!(
                    "const top = require(\"@11ty/eleventy-plugin-bundle\");\nconst nested = require(\"./{nested}\");\nconst f = () => 'x';\nmodule.exports = (c) => {{ {config} }};\n"
                ),
            ),
            ("package.json", "{}"),
            (
                "index.njk",
                "{% css %}a{}{% endcss %}<style>{% getBundle \"css\" %}</style>",
            ),
        ]);
        let o = run(t.path(), "build");
        let page = fs::read_to_string(t.path().join("_site/index.html")).unwrap_or_default();
        if !o.status.success() || page != "<style>x</style>" {
            wrong.push(format!("{config} {:?} {page:?}", o.status.code()));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// eleventy-plugin-webc 0.11.2 nests eleventy-plugin-bundle 1.0.5, whose package source never calls
/// `addBundle` (so as config JS no bundles register): 1.x is the default bundles, run natively.
#[test]
fn add_plugin_of_bundle_package_1_x_registers_the_default_bundles() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        (
            "node_modules/@11ty/eleventy-plugin-bundle/package.json",
            "{\"name\":\"@11ty/eleventy-plugin-bundle\",\"version\":\"1.0.5\",\"main\":\"index.js\"}",
        ),
        (
            "node_modules/@11ty/eleventy-plugin-bundle/index.js",
            "module.exports = function (c) { c.htmlTransformer.remove('html', () => {}); c.addBundle('css'); };\n",
        ),
        (
            "eleventy.config.js",
            "const b = require(\"@11ty/eleventy-plugin-bundle\");\nmodule.exports = (c) => { c.addPlugin(b, { hoistDuplicateBundlesFor: [\"css\", \"js\"] }); };\n",
        ),
        ("package.json", "{}"),
        (
            "index.njk",
            "{% css %}a{color:red}{% endcss %}{% js %}let a;{% endjs %}\n<style>{% getBundle \"css\" %}</style><script>{% getBundle \"js\" %}</script>",
        ),
    ]);
    let o = run(t.path(), "build");
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "\n<style>a{color:red}</style><script>let a;</script>"
    );
}

/// eleventy-plugin-webc nests its own copy of the bundle package (here: only under the webc
/// plugin's `node_modules`, none above the config) and adds it from its plugin function. The copy
/// tags itself with `eleventyPackage`; it is still the default bundles, run natively.
#[test]
fn nested_copy_of_the_bundle_package_registers_the_default_bundles() {
    if !has_node() {
        return;
    }
    let nested = "node_modules/some-plugin/node_modules/@11ty/eleventy-plugin-bundle";
    let t = site(&[
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        (
            &format!("{nested}/package.json"),
            "{\"name\":\"@11ty/eleventy-plugin-bundle\",\"version\":\"1.0.5\",\"main\":\"index.js\"}",
        ),
        (
            &format!("{nested}/index.js"),
            "function eleventyBundlePlugin(c) { c.htmlTransformer.remove('html', () => {}); }\nObject.defineProperty(eleventyBundlePlugin, 'eleventyPackage', { value: '@11ty/eleventy-plugin-bundle' });\nmodule.exports = eleventyBundlePlugin;\nmodule.exports.normalizeOptions = (o) => ({ hoistDuplicateBundlesFor: [], ...o });\n",
        ),
        (
            "node_modules/some-plugin/package.json",
            "{\"name\":\"some-plugin\",\"main\":\"index.js\"}",
        ),
        (
            "node_modules/some-plugin/index.js",
            "const b = require(\"@11ty/eleventy-plugin-bundle\");\nmodule.exports = (c) => { c.addPlugin(b, { hoistDuplicateBundlesFor: [] }); };\n",
        ),
        (
            "eleventy.config.js",
            "module.exports = (c) => { c.addPlugin(require(\"some-plugin\")); };\n",
        ),
        ("package.json", "{}"),
        (
            "index.njk",
            "{% css %}a{color:red}{% endcss %}{% js %}let a;{% endjs %}\n<style>{% getBundle \"css\" %}</style><script>{% getBundle \"js\" %}</script>",
        ),
    ]);
    let o = run(t.path(), "build");
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "\n<style>a{color:red}</style><script>let a;</script>"
    );
}

/// 11ty prunes empty `<style>`, `<script>` and `<link rel="stylesheet">` only once a bundle manager
/// exists (`getBundleManagers()` non-empty). Bundle 1.x never calls `addBundle`, so with it 11ty
/// keeps them (an empty bundle prints as an empty string).
#[test]
fn bundle_1_x_keeps_empty_style_script_and_link_tags() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        (
            "node_modules/@11ty/eleventy-plugin-bundle/package.json",
            "{\"name\":\"@11ty/eleventy-plugin-bundle\",\"version\":\"1.0.5\",\"main\":\"index.js\"}",
        ),
        (
            "node_modules/@11ty/eleventy-plugin-bundle/index.js",
            "module.exports = function (c) { c.htmlTransformer.remove('html', () => {}); c.addBundle('css'); };\n",
        ),
        (
            "eleventy.config.js",
            "const b = require(\"@11ty/eleventy-plugin-bundle\");\nmodule.exports = (c) => { c.addPlugin(b); };\n",
        ),
        ("package.json", "{}"),
        (
            "index.njk",
            "<style>{% getBundle \"css\" %}</style><script>{% getBundle \"js\" %}</script><link rel=\"stylesheet\" href=\"{% getBundleFileUrl \"css\" %}\">",
        ),
    ]);
    let o = run(t.path(), "build");
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "<style></style><script></script><link rel=\"stylesheet\" href=\"\">"
    );
}

/// A nested copy of the bundle package is told by its source: a major Brrrty doesn't know (2.x
/// calls `addBundle` from its plugin body) is not run as native 1.x: it runs as JavaScript, with the untested-version warning.
#[test]
fn nested_copy_of_an_unknown_bundle_major_refuses() {
    if !has_node() {
        return;
    }
    let nested = "node_modules/some-plugin/node_modules/@11ty/eleventy-plugin-bundle";
    let t = site(&[
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        (
            &format!("{nested}/package.json"),
            "{\"name\":\"@11ty/eleventy-plugin-bundle\",\"version\":\"2.0.2\",\"main\":\"index.js\"}",
        ),
        (
            &format!("{nested}/index.js"),
            "function eleventyBundlePlugin(c) { c.addBundle('css', {}); }\nObject.defineProperty(eleventyBundlePlugin, 'eleventyPackage', { value: '@11ty/eleventy-plugin-bundle' });\nmodule.exports = eleventyBundlePlugin;\nmodule.exports.normalizeOptions = (o) => ({ hoistDuplicateBundlesFor: [], ...o });\n",
        ),
        (
            "node_modules/some-plugin/package.json",
            "{\"name\":\"some-plugin\",\"main\":\"index.js\"}",
        ),
        (
            "node_modules/some-plugin/index.js",
            "const b = require(\"@11ty/eleventy-plugin-bundle\");\nmodule.exports = (c) => { c.addPlugin(b); };\n",
        ),
        (
            "eleventy.config.js",
            "module.exports = (c) => { c.addPlugin(require(\"some-plugin\")); };\n",
        ),
        ("package.json", "{}"),
        ("index.njk", "x"),
    ]);
    let o = run(t.path(), "build");
    assert!(
        text(&o).contains("eleventy-plugin-bundle is at version unknown")
            && text(&o).contains("runs as JavaScript"),
        "{}",
        text(&o)
    );
}

/// 1.0.0 and 1.0.1 have no hoisting and write an empty bundle file for an empty bucket's
/// `getBundleFileUrl`, which the native path doesn't: they are not emulated, so they refuse.
#[test]
fn top_level_bundle_1_0_1_refuses_as_an_untested_version() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        (
            "node_modules/@11ty/eleventy-plugin-bundle/package.json",
            "{\"name\":\"@11ty/eleventy-plugin-bundle\",\"version\":\"1.0.1\",\"main\":\"index.js\"}",
        ),
        (
            "node_modules/@11ty/eleventy-plugin-bundle/index.js",
            "module.exports = function (c) { c.htmlTransformer.remove('html', () => {}); };\n",
        ),
        (
            "eleventy.config.js",
            "const b = require(\"@11ty/eleventy-plugin-bundle\");\nmodule.exports = (c) => { c.addPlugin(b); };\n",
        ),
        ("package.json", "{}"),
        ("index.njk", "x"),
    ]);
    let o = run(t.path(), "build");
    assert!(
        text(&o).contains("eleventy-plugin-bundle is at version 1.0.1")
            && text(&o).contains("runs as JavaScript"),
        "{}",
        text(&o)
    );
}

/// A nested copy whose `normalizeOptions` has no `hoistDuplicateBundlesFor` is 1.0.0/1.0.1: not
/// emulated, so it runs as JavaScript with the untested-version warning.
#[test]
fn nested_bundle_copy_without_hoisting_refuses() {
    if !has_node() {
        return;
    }
    let nested = "node_modules/some-plugin/node_modules/@11ty/eleventy-plugin-bundle";
    let t = site(&[
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        (
            &format!("{nested}/package.json"),
            "{\"name\":\"@11ty/eleventy-plugin-bundle\",\"version\":\"1.0.1\",\"main\":\"index.js\"}",
        ),
        (
            &format!("{nested}/index.js"),
            "function eleventyBundlePlugin(c) { c.htmlTransformer.remove('html', () => {}); }\nObject.defineProperty(eleventyBundlePlugin, 'eleventyPackage', { value: '@11ty/eleventy-plugin-bundle' });\nmodule.exports = eleventyBundlePlugin;\nmodule.exports.normalizeOptions = (o) => o || {};\n",
        ),
        (
            "node_modules/some-plugin/package.json",
            "{\"name\":\"some-plugin\",\"main\":\"index.js\"}",
        ),
        (
            "node_modules/some-plugin/index.js",
            "const b = require(\"@11ty/eleventy-plugin-bundle\");\nmodule.exports = (c) => { c.addPlugin(b); };\n",
        ),
        (
            "eleventy.config.js",
            "module.exports = (c) => { c.addPlugin(require(\"some-plugin\")); };\n",
        ),
        ("package.json", "{}"),
        ("index.njk", "x"),
    ]);
    let o = run(t.path(), "build");
    assert!(
        text(&o).contains("eleventy-plugin-bundle is at version unknown")
            && text(&o).contains("runs as JavaScript"),
        "{}",
        text(&o)
    );
}

/// 11ty's bundle plugin hoists a default bundle only when `hoistDuplicateBundlesFor` lists it
/// (the list defaults to `[]`): `hoist: list.includes(name)`.
fn hoist_list_site(options: &str) -> tempfile::TempDir {
    site(&[
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        (
            "node_modules/@11ty/eleventy-plugin-bundle/package.json",
            "{\"name\":\"@11ty/eleventy-plugin-bundle\",\"version\":\"3.0.6\",\"main\":\"index.js\"}",
        ),
        (
            "node_modules/@11ty/eleventy-plugin-bundle/index.js",
            "module.exports = function (c) { c.htmlTransformer.remove('html', () => {}); c.addBundle('css'); };\n",
        ),
        (
            "eleventy.config.js",
            &format!(
                "const b = require(\"@11ty/eleventy-plugin-bundle\");\nmodule.exports = (c) => {{ c.addPlugin(b{options}); }};\n"
            ),
        ),
        ("package.json", "{}"),
        (
            "index.njk",
            "{% css \"x\" %}a{}{% endcss %}{% html \"y\" %}<p>h</p>{% endhtml %}<s>{% getBundle \"css\", \"x\" %}</s><s>{% getBundle \"css\", \"x\" %}</s>|{% getBundle \"html\", \"y\" %}|{% getBundle \"html\", \"y\" %}",
        ),
    ])
}

#[test]
fn default_bundles_hoist_only_what_hoist_duplicate_bundles_for_lists() {
    if !has_node() {
        return;
    }
    for (options, want) in [
        ("", "<s>a{}</s><s>a{}</s>|<p>h</p>|<p>h</p>"),
        (
            ", { hoistDuplicateBundlesFor: [] }",
            "<s>a{}</s><s>a{}</s>|<p>h</p>|<p>h</p>",
        ),
        (
            ", { hoistDuplicateBundlesFor: [\"css\", \"js\"] }",
            "<s></s><s></s>|<p>h</p>|<p>h</p>",
        ),
    ] {
        let t = hoist_list_site(options);
        let o = run(t.path(), "build");
        assert!(o.status.success(), "{}", text(&o));
        let got = fs::read_to_string(t.path().join("_site/index.html")).unwrap();
        assert!(got.contains(want), "options `{options}`: {got}");
    }
}

/// 11ty's bundle plugin passes `toFileDirectory: "bundle"` to each default bundle, so
/// `getBundleFileUrl` files land in `/bundle/`.
#[test]
fn default_bundles_write_their_files_to_the_bundle_folder() {
    if !has_node() {
        return;
    }
    let t = hoist_list_site("");
    fs::write(
        t.path().join("index.njk"),
        "{% css \"x\" %}a{}{% endcss %}{% getBundleFileUrl \"css\", \"x\" %}",
    )
    .unwrap();
    let o = run(t.path(), "build");
    assert!(o.status.success(), "{}", text(&o));
    let got = fs::read_to_string(t.path().join("_site/index.html")).unwrap();
    assert!(
        got.starts_with("/bundle/") && got.ends_with(".css"),
        "{got}"
    );
    let dir = t.path().join("_site/bundle");
    assert!(
        dir.is_dir() && fs::read_dir(dir).unwrap().count() == 1,
        "{got}"
    );
}

/// An `11ty.js` page whose `bundle` export is `export_js`, in a layout that prints the css bundle.
fn export_site(add: &str, export_js: &str) -> tempfile::TempDir {
    let page = format!(
        "exports.data = {{ layout: \"l.njk\" }};\nexports.bundle = {export_js};\nexports.render = () => \"\";\n"
    );
    bundle_site(&[
        ("eleventy.config.js", &config(add)),
        (
            "_includes/l.njk",
            "<style>{% getBundle \"css\" %}</style><b>{% getBundle \"css\", \"b\" %}</b>",
        ),
        ("index.11ty.js", &page),
    ])
}

fn built_page(t: &tempfile::TempDir) -> String {
    let o = run(t.path(), "build");
    assert!(o.status.success(), "{}", text(&o));
    fs::read_to_string(t.path().join("_site/index.html")).unwrap()
}

/// 11ty's `addExportsToBundles`: the `bundle` export of an `11ty.js` template is added to the page's
/// bundles, as a string (every bundle), by bundle name, or by bundle name and bucket.
#[test]
fn an_11ty_js_bundle_export_reaches_the_page_bundles() {
    if !has_node() {
        return;
    }
    let add = "eleventyConfig.addBundle(\"css\");";
    let t = export_site(add, "{ css: \"a{color:red}\" }");
    assert_eq!(built_page(&t), "<style>a{color:red}</style><b></b>");
    let t = export_site(add, "\"a{color:red}\"");
    assert_eq!(built_page(&t), "<style>a{color:red}</style><b></b>");
    let t = export_site(
        add,
        "{ css: { default: \"d{}\", b: \"x{}\" }, js: \"ignored\" }",
    );
    assert_eq!(built_page(&t), "<style>d{}</style><b>x{}</b>");
}

/// `bundleExportKey: false` turns the export off; another string renames it.
#[test]
fn bundle_export_key_false_ignores_the_export_and_a_string_renames_it() {
    if !has_node() {
        return;
    }
    let t = export_site(
        "eleventyConfig.addBundle(\"css\", { bundleExportKey: false });",
        "{ css: \"a{}\" }",
    );
    assert_eq!(built_page(&t), "<b></b>");
    let t = export_site(
        "eleventyConfig.addBundle(\"css\", { bundleExportKey: \"mine\" });",
        "{ css: \"a{}\" }",
    );
    assert_eq!(built_page(&t), "<b></b>");
    let page = "exports.data = { layout: \"l.njk\" };\nexports.mine = { css: \"m{}\" };\nexports.render = () => \"\";\n";
    let t = export_site(
        "eleventyConfig.addBundle(\"css\", { bundleExportKey: \"mine\" });",
        "{}",
    );
    fs::write(t.path().join("index.11ty.js"), page).unwrap();
    assert_eq!(built_page(&t), "<style>m{}</style><b></b>");
}

/// eleventy-plugin-bundle 1.x has no export key, so 11ty ignores the export there.
#[test]
fn a_1_x_bundle_ignores_the_export() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        (
            "node_modules/@11ty/eleventy-plugin-bundle/package.json",
            "{\"name\":\"@11ty/eleventy-plugin-bundle\",\"version\":\"1.0.5\",\"main\":\"index.js\"}",
        ),
        (
            "node_modules/@11ty/eleventy-plugin-bundle/index.js",
            "module.exports = function (c) { c.htmlTransformer.remove('html', () => {}); c.addBundle('css'); };\n",
        ),
        (
            "eleventy.config.js",
            "const b = require(\"@11ty/eleventy-plugin-bundle\");\nmodule.exports = (c) => { c.addPlugin(b); };\n",
        ),
        ("package.json", "{}"),
        ("_includes/l.njk", "<style>{% getBundle \"css\" %}</style>"),
        (
            "index.11ty.js",
            "exports.data = { layout: \"l.njk\" };\nexports.bundle = { css: \"a{}\" };\nexports.render = () => \"\";\n",
        ),
    ]);
    assert_eq!(built_page(&t), "<style></style>");
}

/// brrrty#981: another plugin that needs 11ty's posthtml pass (`inputPathToUrl`, heading ids) must
/// not bring the pruning with it: with only bundle 1.x, 11ty has no bundle manager and keeps them.
#[test]
fn bundle_1_x_keeps_empty_tags_when_another_html_plugin_runs() {
    if !has_node() {
        return;
    }
    for plugin in ["inputpathtourl", "idattribute"] {
        let rhai = format!("config.set_js_config(\"node\");\nconfig.add_plugin(\"{plugin}\");\n");
        let t = site(&[
            ("brrrty.config.rhai", rhai.as_str()),
            (
                "node_modules/@11ty/eleventy-plugin-bundle/package.json",
                "{\"name\":\"@11ty/eleventy-plugin-bundle\",\"version\":\"1.0.5\",\"main\":\"index.js\"}",
            ),
            (
                "node_modules/@11ty/eleventy-plugin-bundle/index.js",
                "module.exports = function (c) { c.htmlTransformer.remove('html', () => {}); c.addBundle('css'); };\n",
            ),
            (
                "eleventy.config.js",
                "const b = require(\"@11ty/eleventy-plugin-bundle\");\nmodule.exports = (c) => { c.addPlugin(b); };\n",
            ),
            ("package.json", "{}"),
            (
                "index.njk",
                "<style></style><script type=\"module\">{% getBundle \"js\" %}</script>",
            ),
        ]);
        let o = run(t.path(), "build");
        assert!(o.status.success(), "{plugin}: {}", text(&o));
        assert_eq!(
            fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
            "<style></style><script type=\"module\"></script>",
            "{plugin}"
        );
    }
}

/// brrrty#981, brrrty#1071: bundle 3 added after a nested 1.x creates 11ty's bundle managers, so
/// the empty tags are pruned again.
#[test]
fn bundle_3_added_after_a_nested_bundle_1_prunes_empty_tags() {
    if !has_node() {
        return;
    }
    let nested = "node_modules/some-plugin/node_modules/@11ty/eleventy-plugin-bundle";
    let t = site(&[
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        (
            "node_modules/@11ty/eleventy-plugin-bundle/package.json",
            "{\"name\":\"@11ty/eleventy-plugin-bundle\",\"version\":\"3.0.7\",\"main\":\"index.js\"}",
        ),
        (
            "node_modules/@11ty/eleventy-plugin-bundle/index.js",
            "module.exports = function (c) {};\n",
        ),
        (
            &format!("{nested}/index.js"),
            "function eleventyBundlePlugin(c) {}\nObject.defineProperty(eleventyBundlePlugin, 'eleventyPackage', { value: '@11ty/eleventy-plugin-bundle' });\nmodule.exports = eleventyBundlePlugin;\nmodule.exports.normalizeOptions = (o) => ({ hoistDuplicateBundlesFor: [], ...o });\n",
        ),
        (
            "eleventy.config.js",
            "const one = require(\"./node_modules/some-plugin/node_modules/@11ty/eleventy-plugin-bundle\");\nconst three = require(\"@11ty/eleventy-plugin-bundle\");\nmodule.exports = (c) => { c.addPlugin(one); c.addPlugin(three); };\n",
        ),
        ("package.json", "{}"),
        (
            "index.njk",
            "<style></style>{% css %}a{}{% endcss %}<style>{% getBundle \"css\" %}</style>",
        ),
    ]);
    let o = run(t.path(), "build");
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "<style>a{}</style>"
    );
}

/// 11ty adds the `delayed` swap from a plugin queued ahead of the config's own, so it runs after
/// the transforms the config adds itself (or through an `immediate` plugin) and before those of its
/// plugins. A name a plugin adds again keeps its first place. The output is real 11ty 3.1.8's
/// (probe `delayed-order` in brrrty/corpus).
#[test]
fn a_delayed_bundle_swaps_its_code_in_before_the_plugins_transforms() {
    if !has_node() {
        return;
    }
    let cfg = r#"module.exports = (c) => {
  const mark = (name) => (h) => h.replace("<p>", "<p>" + name + (h.includes("<b>") ? ":in " : ":out "));
  c.addPlugin((c) => { c.addTransform("queued", mark("queued")); c.addTransform("shared", mark("sharedPlugin")); });
  c.addPlugin((c) => { c.addTransform("immediate", mark("immediate")); }, { immediate: true });
  c.addBundle("svg", { hoist: false, delayed: true });
  c.addTransform("direct", mark("direct"));
  c.addTransform("shared", mark("sharedConfig"));
  c.on("eleventy.before", () => {});
};
"#;
    let t = bundle_site(&[
        ("eleventy.config.js", cfg),
        (
            "index.njk",
            "{% svg %}<b>x</b>{% endsvg %}<p></p><div>{% getBundle \"svg\" %}</div>\n",
        ),
    ]);
    let o = run(t.path(), "build");
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "<p>queued:in sharedPlugin:out direct:out immediate:out </p><div><b>x</b></div>\n"
    );
}

/// A site with bundle 3 (`three`) and a plugin's nested bundle 1.x (`one`), whose config runs `config`.
fn both_bundles_site(config: &str, files: &[(&str, &str)]) -> tempfile::TempDir {
    let nested = "node_modules/some-plugin/node_modules/@11ty/eleventy-plugin-bundle";
    let nested_index = format!("{nested}/index.js");
    let config = format!(
        "const one = require(\"./{nested}\");\nconst three = require(\"@11ty/eleventy-plugin-bundle\");\nmodule.exports = (c) => {{ {config} }};\n"
    );
    let mut all = vec![
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        (
            "node_modules/@11ty/eleventy-plugin-bundle/package.json",
            "{\"name\":\"@11ty/eleventy-plugin-bundle\",\"version\":\"3.0.7\",\"main\":\"index.js\"}",
        ),
        (
            "node_modules/@11ty/eleventy-plugin-bundle/index.js",
            "module.exports = function (c) { c.htmlTransformer.remove('html', () => {}); };\n",
        ),
        (
            nested_index.as_str(),
            "function eleventyBundlePlugin(c) {}\nObject.defineProperty(eleventyBundlePlugin, 'eleventyPackage', { value: '@11ty/eleventy-plugin-bundle' });\nmodule.exports = eleventyBundlePlugin;\nmodule.exports.normalizeOptions = (o) => ({ hoistDuplicateBundlesFor: [], ...o });\n",
        ),
        ("eleventy.config.js", config.as_str()),
        ("package.json", "{}"),
    ];
    all.extend_from_slice(files);
    site(&all)
}

/// Once bundle 1.x is added (WebC's nested copy, from its plugin function), `getBundle` reads 1.x's
/// own lists, with 1.x's options. What the config's `addBundle` made is still a bundle 3 manager:
/// tags are pruned, and what its selector or a later `{% css %}` collects is never printed. A
/// bundle 3 `addPlugin` after it takes the reading back. Expected pages are real 11ty 3.1.8's
/// (brrrty/corpus `probes/1071-*`, with eleventy-plugin-webc 0.11.2 and bundle 3.0.7).
#[test]
fn a_page_reads_the_lists_of_the_bundle_plugin_added_last() {
    if !has_node() {
        return;
    }
    // As WebC adds it: from a plugin function, hoisting css and js.
    let webc =
        "c.addPlugin((c) => c.addPlugin(one, { hoistDuplicateBundlesFor: [\"css\", \"js\"] }));";
    let hoisted =
        "<style>a{}\nb{}</style><link rel=\"stylesheet\" href=\"/bundle/zed0RLOFY-.css\">\n";
    let apart = "<style>a{}</style><style>b{}</style><style>b{}</style><link rel=\"stylesheet\" href=\"/bundle/X1RutGBrXC.css\">\n";
    let none = "<style>q{}</style>[]\n";
    let mut wrong = Vec::new();
    for (config, index, other) in [
        (
            format!("{webc} c.addBundle(\"css\", {{ bundleHtmlContentFromSelector: \"style\" }});"),
            "<link rel=\"stylesheet\" href=\"/bundle/zed0RLOFY-.css\">\n",
            "[]\n",
        ),
        (
            format!("{webc} c.addBundle(\"css\", {{ toFileDirectory: \"mine\", hoist: false, transforms: [() => \"t{{}}\"] }});"),
            hoisted,
            none,
        ),
        (
            format!("{webc} c.addBundle(\"css\", {{ delayed: true, outputFileExtension: \"txt\" }});"),
            hoisted,
            none,
        ),
        (
            format!("{webc} c.addPlugin((c) => c.addBundle(\"css\", {{ toFileDirectory: \"late\" }}));"),
            "\n",
            none,
        ),
        (
            "c.addBundle(\"css\", { toFileDirectory: \"mine\" }); c.addPlugin(three); c.addPlugin(one);".to_string(),
            apart,
            none,
        ),
        (
            "c.addBundle(\"css\", { bundleHtmlContentFromSelector: \"style\", toFileDirectory: \"mine\" }); c.addPlugin(one); c.addPlugin(three);".to_string(),
            "<style>a{}\nb{}</style><style></style><style></style><link rel=\"stylesheet\" href=\"/mine/zed0RLOFY-.css\">\n",
            "<style>q{}</style>[q{}]\n",
        ),
    ] {
        let t = both_bundles_site(&config, &[
            (
                "index.njk",
                "{% css %}a{}{% endcss %}{% css \"x\" %}b{}{% endcss %}<style>{% getBundle \"css\" %}</style><style>{% getBundle \"css\", \"x\" %}</style><style>{% getBundle \"css\", \"x\" %}</style><link rel=\"stylesheet\" href=\"{% getBundleFileUrl \"css\" %}\">\n",
            ),
            (
                "other.njk",
                "<style>{% getBundle \"css\" %}</style><style>q{}</style>[{% getBundle \"css\" %}]<style></style>\n",
            ),
        ]);
        let o = run(t.path(), "build");
        let page = |p: &str| fs::read_to_string(t.path().join("_site").join(p)).unwrap_or_default();
        let got = (page("index.html"), page("other/index.html"));
        if !o.status.success() || got != (index.to_string(), other.to_string()) {
            wrong.push(format!("{config}\n got {got:?}\n {}", text(&o)));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// 11ty hands a template's `bundle` export to the bundle 3 manager (`addToPage`), so once `getBundle`
/// reads bundle 1.x's lists it is never printed, in either form. With bundle 3 added last it is.
/// Expected pages are real 11ty 3.1.8's (brrrty/corpus `probes/1071-r-*`).
#[test]
fn a_bundle_export_goes_to_the_manager_even_when_the_page_reads_bundle_1() {
    if !has_node() {
        return;
    }
    let webc = "c.addPlugin((c) => c.addPlugin(one)); c.addBundle(\"css\", { toFileDirectory: \"mine\" });";
    let three_last = "c.addPlugin(one); c.addPlugin(three);";
    let mut wrong = Vec::new();
    for (config, expected) in [
        (webc, "<p>x</p>[]"),
        (three_last, "<p>x</p><style>e{}</style>[e{}]"),
    ] {
        for export in [
            "{ css: \"e{}\" }",
            "\"e{}\"",
            "{ css: { default: \"e{}\" } }",
        ] {
            let page = format!(
                "module.exports = class {{\n  data() {{ return {{ layout: \"l.njk\" }}; }}\n  get bundle() {{ return {export}; }}\n  render() {{ return \"<p>x</p>\"; }}\n}};\n"
            );
            let t = both_bundles_site(
                config,
                &[
                    (
                        "_includes/l.njk",
                        "{{ content | safe }}<style>{% getBundle \"css\" %}</style>[{% getBundle \"css\" %}]",
                    ),
                    ("index.11ty.js", &page),
                ],
            );
            let o = run(t.path(), "build");
            let got = fs::read_to_string(t.path().join("_site/index.html")).unwrap_or_default();
            if !o.status.success() || got != expected {
                wrong.push(format!("{config} {export}\n got {got:?}\n {}", text(&o)));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A feed's entry goes through the same order: a config transform sees the placeholder, and the
/// entry gets the code after it (real 11ty 3.1.8 `renderTransforms`, probe `1147-feed`).
#[test]
fn a_config_transform_on_a_feed_entry_sees_a_selector_bundles_placeholder() {
    if !has_node() {
        return;
    }
    let cfg = config(
        "eleventyConfig.addBundle(\"css\", { bundleHtmlContentFromSelector: \"style\" });\n  eleventyConfig.addTransform(\"own\", (s) => s.replace(\"<p>\", \"<p>own\" + (s.includes(\".page{}\") ? \":in \" : \":out \")));",
    );
    let t = site(&[
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.add_plugin(\"rss\", #{ type: \"atom\", output_path: \"/feed.xml\", collection: #{ name: \"posts\", limit: 0 }, metadata: #{ title: \"T\", subtitle: \"S\", language: \"en\", base: \"https://example.com/\", author: #{ name: \"A\" } } });\n",
        ),
        ("package.json", "{}"),
        ("eleventy.config.js", &cfg),
        (
            "p.njk",
            "---\ntags: posts\ntitle: Hi\ndate: 2024-01-02\n---\n<style>.page{}</style>\n<p>body</p><i>{% getBundle \"css\" %}</i>",
        ),
    ]);
    let o = run(t.path(), "build");
    assert!(o.status.success(), "{}", text(&o));
    let page = fs::read_to_string(t.path().join("_site/p/index.html")).unwrap();
    assert_eq!(page, "\n<p>own:out body</p><i>.page{}</i>");
    let feed = fs::read_to_string(t.path().join("_site/feed.xml")).unwrap();
    assert!(
        feed.contains("&lt;p&gt;own:out body&lt;/p&gt;&lt;i&gt;.page{}&lt;/i&gt;"),
        "{feed}"
    );
}

/// 11ty writes a Buffer a bundle's `transforms` returns as its UTF-8 text, and hands the next
/// function in the list the Buffer itself. Expected output is real 11ty 3.1.8's.
#[test]
fn a_bundle_transform_may_return_a_buffer() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        (
            "eleventy.config.js",
            "module.exports = (c) => {\n  c.addBundle(\"css\", { transforms: [async (code) => Buffer.from(code.replace(\"a\", \"é\"))] });\n  c.addBundle(\"two\", { transforms: [(code) => Buffer.from(code), (code) => `${Buffer.isBuffer(code)}:${code}`] });\n  c.addBundle(\"arr\", { transforms: [(code) => new Uint8Array(Buffer.from(code))] });\n};\n",
        ),
        ("package.json", "{}"),
        (
            "index.njk",
            "{% css %}a{}{% endcss %}{% two %}b{}{% endtwo %}{% arr %}c{}{% endarr %}<style>{% getBundle \"css\" %}</style>[{% getBundle \"two\" %}][{% getBundle \"arr\" %}]<link href=\"{% getBundleFileUrl \"css\" %}\">\n",
        ),
    ]);
    let o = run(t.path(), "build");
    assert!(o.status.success(), "{}", text(&o));
    let out = t.path().join("_site");
    assert_eq!(
        fs::read_to_string(out.join("index.html")).unwrap(),
        "<style>é{}</style>[true:b{}][99,123,125]<link href=\"/grsX894sfv.css\">\n"
    );
    assert_eq!(
        fs::read_to_string(out.join("grsX894sfv.css")).unwrap(),
        "é{}"
    );
}

/// What a bundle's `transforms` gives as bytes goes into the page as `String(bytes)`, and into the
/// bundle's file as the bytes themselves, named by the hash of a Buffer's bytes but of a
/// Uint8Array's string. Empty bytes are truthy, so 11ty writes an empty file. Expected output is
/// real 11ty 3.1.8's.
#[test]
fn a_bundle_transforms_bytes_differ_between_the_page_and_the_file() {
    if !has_node() {
        return;
    }
    let cases: [(&str, &str, &str, &[u8]); 6] = [
        (
            "(code) => new Uint8Array(Buffer.from(code))",
            "99,123,125",
            "SEoJ4tqDi9",
            b"c{}",
        ),
        ("() => new Uint8Array(0)", "", "47DEQpj8HB", b""),
        ("() => Buffer.from('')", "", "47DEQpj8HB", b""),
        (
            "(code) => Buffer.from('\\ufeffa{}')",
            "\u{feff}a{}",
            "UW4EHJxNlH",
            "\u{feff}a{}".as_bytes(),
        ),
        (
            "() => Buffer.from([97, 255, 98])",
            "a\u{fffd}b",
            "Ac4CQdKg5x",
            b"a\xffb",
        ),
        (
            "() => new Uint8Array([97, 255, 98])",
            "97,255,98",
            "_BFBqDQTdX",
            b"a\xffb",
        ),
    ];
    for (transform, page, hash, file) in cases {
        let config = format!(
            "module.exports = (c) => {{ c.addBundle(\"css\", {{ transforms: [{transform}] }}); }};\n"
        );
        let t = site(&[
            ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
            ("eleventy.config.js", &config),
            ("package.json", "{}"),
            (
                "index.njk",
                "{% css %}c{}{% endcss %}[{% getBundle \"css\" %}]<link href=\"{% getBundleFileUrl \"css\" %}\">\n",
            ),
        ]);
        let o = run(t.path(), "build");
        assert!(o.status.success(), "{transform}: {}", text(&o));
        let out = t.path().join("_site");
        assert_eq!(
            fs::read_to_string(out.join("index.html")).unwrap(),
            format!("[{page}]<link href=\"/{hash}.css\">\n"),
            "{transform}"
        );
        assert_eq!(
            fs::read(out.join(format!("{hash}.css"))).unwrap(),
            file,
            "{transform}"
        );
    }
}

/// A list a bundle's `transforms` gives prints as its string, even one that looks like the reply
/// Brrrty's worker makes for bytes. The first is checked against real 11ty 3.1.8.
#[test]
fn a_bundle_transform_may_return_a_list() {
    if !has_node() {
        return;
    }
    for (list, page) in [("['x', 'y']", "x,y"), ("['x', 'y', true]", "x,y,true")] {
        let config = format!(
            "module.exports = (c) => {{ c.addBundle(\"css\", {{ transforms: [() => {list}] }}); }};\n"
        );
        let t = site(&[
            ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
            ("eleventy.config.js", &config),
            ("package.json", "{}"),
            (
                "index.njk",
                "{% css %}a{}{% endcss %}[{% getBundle \"css\" %}]\n",
            ),
        ]);
        let o = run(t.path(), "build");
        assert!(o.status.success(), "{list}: {}", text(&o));
        assert_eq!(
            fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
            format!("[{page}]\n"),
            "{list}"
        );
    }
}

/// Builds `index.njk` with a `delayed` css bundle under `pathPrefix: "/p/"` and the HTML `<base>`
/// plugin, plus the config line `transform`.
fn delayed_file_url_under_a_prefix(transform: &str, page: &str) -> String {
    let add = format!(
        "eleventyConfig.addBundle(\"css\", {{ delayed: true, toFileDirectory: \"b\" }});\n  {transform}\n  return {{ pathPrefix: \"/p/\" }};"
    );
    let t = site(&[
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.add_plugin(\"htmlbase\");\n",
        ),
        ("eleventy.config.js", &config(&add)),
        ("package.json", "{}"),
        ("index.njk", page),
    ]);
    let o = run(t.path(), "build");
    assert!(o.status.success(), "{}", text(&o));
    fs::read_to_string(t.path().join("_site/index.html")).unwrap()
}

const STRIP: &str =
    r#"eleventyConfig.addTransform("strip", (h) => h.replace(/\/\*[^]*?\*\//g, ""));"#;
const SEE: &str =
    r#"eleventyConfig.addTransform("see", (h) => h.replace(/\/\*__EleventyBundle/g, "/*SEEN"));"#;

/// The URL callback sees the placeholder, and so do the config's transforms after it (real 11ty
/// 3.1.8, probes `rev1727-base-strip` and `w1730-bucket-*`).
#[test]
fn a_delayed_bundles_file_url_is_a_placeholder_to_the_transforms_under_a_path_prefix() {
    if !has_node() {
        return;
    }
    let page =
        r#"{% css %}a{}{% endcss %}<link rel="stylesheet" href="{% getBundleFileUrl "css" %}">"#;
    assert_eq!(
        delayed_file_url_under_a_prefix(STRIP, page),
        r#"<link rel="stylesheet" href="/p">"#
    );
    // A bundle with no code leaves the prefix the callback put on its placeholder.
    let page = r#"{% css "a b" %}a{}{% endcss %}<a href="{% getBundleFileUrl "css", "a b" %}">1</a><a href="{% getBundleFileUrl "css" %}">2</a>"#;
    assert_eq!(
        delayed_file_url_under_a_prefix("", page),
        r#"<a href="/p/b/X1RutGBrXC.css">1</a><a href="/p">2</a>"#
    );
    assert_eq!(
        delayed_file_url_under_a_prefix(SEE, page),
        r#"<a href="/p/*SEEN:file:css:a b:EleventyBundle__*/">1</a><a href="/p/*SEEN:file:css:default:EleventyBundle__*/">2</a>"#
    );
}

/// The same for a feed's entry (`renderTransforms`) with a full base URL: `new URL()` gets the
/// placeholder, and percent-encodes a bucket's space, so that bucket has no code (real 11ty
/// 3.1.8, probes `w1730-direct-*`).
#[test]
fn a_feed_entry_with_a_full_base_url_has_a_delayed_file_url_as_a_placeholder() {
    if !has_node() {
        return;
    }
    let page = r#"{% css %}a{}{% endcss %}{% css "a b" %}b{}{% endcss %}{% set h %}<a href="{% getBundleFileUrl "css" %}">x</a><a href="{% getBundleFileUrl "css", "a b" %}">y</a>{% endset %}{{ h | renderTransforms({url:"/",outputPath:"_site/index.html",inputPath:"./index.njk"}, "https://e.com/") | safe }}"#;
    assert_eq!(
        delayed_file_url_under_a_prefix("", page),
        r#"<a href="https://e.com/p/b/X1RutGBrXC.css">x</a><a href="https://e.com/p">y</a>"#
    );
    assert_eq!(
        delayed_file_url_under_a_prefix(STRIP, page),
        r#"<a href="https://e.com/p">x</a><a href="https://e.com/p">y</a>"#
    );
}
