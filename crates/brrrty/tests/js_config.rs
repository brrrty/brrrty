//! `config.set_js_config("node")`: the site's 11ty config runs in Node and what
//! it recorded is applied to the build.

use std::fs;
use std::path::Path;
use std::process::{Command, Output};
use std::time::{Duration, Instant};

#[path = "support/node_version.rs"]
mod node_version;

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

fn run(dir: &Path, cmd: &str, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(dir)
        .arg(cmd)
        .args(args)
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

const CONFIG: &str = r#"module.exports = function (eleventyConfig) {
  eleventyConfig.addPassthroughCopy("a").addPassthroughCopy("b");
  eleventyConfig.addGlobalData("who", "world");
  eleventyConfig.setQuietMode(true);
  return { dir: { input: "src" } };
};
"#;

fn fixture(rhai: &str) -> tempfile::TempDir {
    site(&[
        ("brrrty.config.rhai", rhai),
        ("eleventy.config.js", CONFIG),
        ("src/index.njk", "hello {{ who }}"),
        ("a/x.txt", "x"),
        ("b/y.txt", "y"),
    ])
}

#[test]
fn the_recorded_config_is_applied_to_the_build() {
    if !has_node() {
        return;
    }
    let t = fixture("config.set_js_config(\"node\");\n");
    let o = run(t.path(), "build", &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert!(!text(&o).contains("config-unverified"), "{}", text(&o));
    let out = t.path().join("_site");
    assert_eq!(
        fs::read_to_string(out.join("index.html")).unwrap(),
        "hello world"
    );
    assert_eq!(fs::read_to_string(out.join("a/x.txt")).unwrap(), "x");
    assert_eq!(fs::read_to_string(out.join("b/y.txt")).unwrap(), "y");
}

#[test]
fn the_flag_turns_it_on_and_off() {
    if !has_node() {
        return;
    }
    let t = fixture("");
    let o = run(t.path(), "build", &["--js-config=node"]);
    assert!(o.status.success(), "{}", text(&o));
    assert!(t.path().join("_site/a/x.txt").exists());
    let t = fixture("config.set_js_config(\"node\");\n");
    run(t.path(), "build", &["--js-config=off"]);
    assert!(!t.path().join("_site/a/x.txt").exists());
}

#[test]
fn off_is_the_default_and_changes_nothing() {
    let t = fixture("");
    // Without the line the 11ty config is not run: the site is read from
    // the project folder, so nothing is copied.
    run(t.path(), "build", &[]);
    assert!(!t.path().join("_site/a/x.txt").exists());
}

#[test]
fn rhai_lines_win_over_the_js_config() {
    if !has_node() {
        return;
    }
    let t =
        fixture("config.set_js_config(\"node\");\nconfig.add_global_data(\"who\", \"rhai\");\n");
    let o = run(t.path(), "build", &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "hello rhai"
    );
}

#[test]
fn doctor_lists_unsupported_methods_with_file_and_line() {
    if !has_node() {
        return;
    }
    let t = fixture("config.set_js_config(\"node\");\n");
    let o = run(t.path(), "doctor", &[]);
    assert!(o.status.success(), "{}", text(&o));
    let s = text(&o);
    assert!(s.contains("setQuietMode"), "{s}");
    assert!(s.contains("eleventy.config.js:4"), "{s}");
}

#[test]
fn add_javascript_function_is_recorded_not_unsupported() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        (
            "eleventy.config.js",
            "module.exports = function (c) {\n  c.addJavaScriptFunction(\"helper\", () => 1);\n};\n",
        ),
        ("index.njk", "hi"),
    ]);
    let s = text(&run(t.path(), "doctor", &[]));
    assert!(!s.contains("addJavaScriptFunction"), "{s}");
}

fn build_with(files: &[(&str, &str)], args: &[&str]) -> (tempfile::TempDir, Output) {
    let mut all = vec![("brrrty.config.rhai", "config.set_js_config(\"node\");\n")];
    all.extend_from_slice(files);
    let t = site(&all);
    let o = run(t.path(), "build", args);
    (t, o)
}

#[test]
fn returned_formats_and_engines_are_applied() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            (
                "eleventy.config.js",
                r#"module.exports = () => ({ dir: { input: "src" }, markdownTemplateEngine: "njk", templateFormats: [" MD "] });"#,
            ),
            ("src/index.md", "{% set x = \"nj\" %}{{ x }}"),
            ("src/other.html", "other"),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    let out = t.path().join("_site");
    assert!(
        fs::read_to_string(out.join("index.html"))
            .unwrap()
            .contains("nj")
    );
    assert!(!out.join("other.html").exists() && !out.join("other/index.html").exists());
}

#[test]
fn a_returned_key_brrrty_does_not_apply_is_a_warning() {
    if !has_node() {
        return;
    }
    let (_t, o) = build_with(
        &[
            (
                "eleventy.config.js",
                r#"module.exports = () => ({ dir: { input: "src" }, somethingNew: 1 });"#,
            ),
            ("src/index.html", "hi"),
        ],
        &[],
    );
    let s = text(&o);
    assert!(s.contains("somethingNew"), "{s}");
}

#[test]
fn the_dot_eleventy_js_file_is_looked_up_first() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            (
                "eleventy.config.js",
                r#"module.exports = () => ({ dir: { input: "src" } });"#,
            ),
            (
                ".eleventy.js",
                r#"module.exports = () => ({ dir: { input: "other" } });"#,
            ),
            ("src/a.html", "src"),
            ("other/b.html", "other"),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert!(t.path().join("_site/b/index.html").exists() || t.path().join("_site/b.html").exists());
    assert!(!t.path().join("_site/a/index.html").exists());
}

#[test]
fn an_esm_config_export_is_merged_into_the_return_value() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            (
                "eleventy.config.mjs",
                "export default function () {}\nexport const config = { dir: { input: \"src\" } };\n",
            ),
            ("src/index.html", "hi"),
            ("index.html", "wrong"),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "hi"
    );
}

#[test]
fn js_format_names_are_checked_like_rhai_ones() {
    if !has_node() {
        return;
    }
    let (_t, o) = build_with(
        &[
            (
                "eleventy.config.js",
                r#"module.exports = (c) => { c.setTemplateFormats([".md"]); };"#,
            ),
            ("index.md", "x"),
        ],
        &[],
    );
    assert!(!o.status.success(), "{}", text(&o));
    assert!(text(&o).contains(".md"), "{}", text(&o));
}

#[test]
fn rhai_added_formats_merge_with_js_set_formats() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            (
                "eleventy.config.js",
                r#"module.exports = (c) => { c.setTemplateFormats(["md"]); };"#,
            ),
            ("index.md", "md"),
            ("p.njk", "njk"),
            ("q.html", "html"),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert!(!t.path().join("_site/q/index.html").exists());
    // Rhai adds njk on top of the JS set.
    let t = site(&[
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.add_template_formats(\"njk\");\n",
        ),
        (
            "eleventy.config.js",
            r#"module.exports = (c) => { c.setTemplateFormats(["md"]); };"#,
        ),
        ("index.md", "md"),
        ("p.njk", "njk"),
        ("q.html", "html"),
    ]);
    let o = run(t.path(), "build", &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert!(t.path().join("_site/p/index.html").exists());
    assert!(!t.path().join("_site/q/index.html").exists());
}

#[test]
fn passthrough_options_are_a_warning() {
    if !has_node() {
        return;
    }
    let (_t, o) = build_with(
        &[
            (
                "eleventy.config.js",
                r#"module.exports = (c) => { c.addPassthroughCopy("a", { expand: true }); };"#,
            ),
            ("a/x.txt", "x"),
            ("index.html", "hi"),
        ],
        &[],
    );
    let s = text(&o);
    assert!(s.contains("options other than `filter`"), "{s}");
}

#[test]
fn a_passthrough_filter_that_is_not_globs_is_an_error() {
    if !has_node() {
        return;
    }
    for filter in [
        "(p) => true",
        "/txt$/",
        "[\"*.txt\", () => true]",
        "\"@(a|b).txt\"",
    ] {
        let config = format!(
            r#"module.exports = (c) => {{ c.addPassthroughCopy("a", {{ filter: {filter} }}); }};"#
        );
        let (t, o) = build_with(
            &[
                ("eleventy.config.js", config.as_str()),
                ("a/x.txt", "x"),
                ("index.html", "hi"),
            ],
            &[],
        );
        let s = text(&o);
        assert!(!o.status.success(), "{filter}: {s}");
        assert!(s.contains("filter"), "{filter}: {s}");
        assert!(!t.path().join("_site/a/x.txt").exists(), "{filter}: {s}");
    }
}

#[test]
fn an_esm_config_export_is_deep_merged_into_the_return_value() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            ("package.json", r#"{"type":"module"}"#),
            (
                "eleventy.config.js",
                "export default function () { return { dir: { output: \"out\" } }; }\nexport const config = { dir: { input: \"src\" } };\n",
            ),
            ("src/index.md", "src"),
            ("other/index.md", "other"),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert!(t.path().join("out/index.html").is_file(), "{}", text(&o));
    assert!(!t.path().join("out/other/index.html").exists());
}

#[test]
fn an_esm_config_export_wins_over_the_return_value() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            ("package.json", r#"{"type":"module"}"#),
            (
                "eleventy.config.js",
                "export default function () { return { dir: { input: \"other\" } }; }\nexport const config = { dir: { input: \"src\" } };\n",
            ),
            ("src/index.md", "src"),
            ("other/index.md", "other"),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    let html = fs::read_to_string(t.path().join("_site/index.html")).unwrap();
    assert!(html.contains("src"), "{html}");
}

#[test]
fn an_esm_config_export_concatenates_arrays_like_11tys_merge() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            ("package.json", r#"{"type":"module"}"#),
            (
                "eleventy.config.js",
                "export default function () { return { templateFormats: [\"njk\"] }; }\nexport const config = { templateFormats: [\"md\"] };\n",
            ),
            ("a.md", "a"),
            ("b.njk", "b"),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert!(
        t.path().join("_site/a/index.html").is_file(),
        "{}",
        text(&o)
    );
    assert!(
        t.path().join("_site/b/index.html").is_file(),
        "{}",
        text(&o)
    );
}

#[test]
fn an_override_prefixed_export_key_replaces_instead_of_merging() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            ("package.json", r#"{"type":"module"}"#),
            (
                "eleventy.config.js",
                "export default function () { return { templateFormats: [\"njk\"] }; }\nexport const config = { \"override:templateFormats\": [\"md\"] };\n",
            ),
            ("a.md", "a"),
            ("b.njk", "b"),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert!(
        t.path().join("_site/a/index.html").is_file(),
        "{}",
        text(&o)
    );
    assert!(!t.path().join("_site/b/index.html").exists());
}

#[test]
fn a_nested_override_key_under_a_missing_returned_key_is_stripped() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            ("package.json", r#"{"type":"module"}"#),
            (
                "eleventy.config.js",
                "export default function () { return {}; }\nexport const config = { dir: { \"override:input\": \"src\" } };\n",
            ),
            ("src/a.md", "a"),
            ("b.md", "b"),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert!(
        t.path().join("_site/a/index.html").is_file(),
        "{}",
        text(&o)
    );
    assert!(!t.path().join("_site/b/index.html").exists());
}

#[test]
fn a_plain_returned_object_wins_over_a_non_plain_export_value() {
    if !has_node() {
        return;
    }
    for exported in ["undefined", "\"x\""] {
        let cfg = format!(
            "export default function () {{ return {{ dir: {{ input: \"src\" }} }}; }}\nexport const config = {{ dir: {exported} }};\n"
        );
        let (t, o) = build_with(
            &[
                ("package.json", r#"{"type":"module"}"#),
                ("eleventy.config.js", cfg.as_str()),
                ("src/a.md", "a"),
                ("b.md", "b"),
            ],
            &[],
        );
        assert!(o.status.success(), "{exported}: {}", text(&o));
        assert!(
            t.path().join("_site/a/index.html").is_file(),
            "{exported}: {}",
            text(&o)
        );
        assert!(!t.path().join("_site/b/index.html").exists());
    }
}

#[test]
fn the_missing_config_help_lists_the_files_in_lookup_order() {
    let t = site(&[("brrrty.config.rhai", "config.set_js_config(\"node\");\n")]);
    let o = run(t.path(), "build", &[]);
    let out = text(&o);
    let a = out.find(".eleventy.js").expect(&out);
    let b = out.find("eleventy.config.js").expect(&out);
    assert!(a < b, "{out}");
}

const FILTER_CONFIG: &str = r#"module.exports = function (eleventyConfig) {
  eleventyConfig.addFilter("shout", (s) => String(s).toUpperCase() + "!");
  eleventyConfig.addAsyncFilter("later", async (s) => { await null; return s + "?"; });
  eleventyConfig.addFilter("pageUrl", function () { return this.page.url; });
  eleventyConfig.addNunjucksFilter("njkOnly", (s) => "njk:" + s);
  eleventyConfig.addLiquidFilter("liqOnly", (s) => "liq:" + s);
  eleventyConfig.addNunjucksFilter("kw", (s, n, o) => s + n + o.sep);
  eleventyConfig.addFilter("boom", (s) => { throw new Error("nope " + s); });
  return { dir: { input: "src" } };
};
"#;

#[test]
fn config_filters_run_in_node_for_each_engine() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
            ("eleventy.config.js", FILTER_CONFIG),
            (
                "src/a.njk",
                "{{ 'a' | shout }}|{{ 'b' | later }}|{{ '' | pageUrl }}|{{ 'c' | njkOnly }}|{{ 'x' | kw(1, sep='-') }}",
            ),
            (
                "src/b.liquid",
                "{{ 'a' | shout }}|{{ 'b' | later }}|{{ '' | pageUrl }}|{{ 'c' | liqOnly }}",
            ),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    let a = fs::read_to_string(t.path().join("_site/a/index.html")).unwrap();
    assert_eq!(a, "A!|b?|/a/|njk:c|x1-");
    let b = fs::read_to_string(t.path().join("_site/b/index.html")).unwrap();
    assert_eq!(b, "A!|b?|/b/|liq:c");
}

#[test]
fn an_engine_only_filter_is_not_in_the_other_engine() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
            ("eleventy.config.js", FILTER_CONFIG),
            ("src/b.liquid", "{{ 'c' | njkOnly }}"),
        ],
        &[],
    );
    assert!(!o.status.success(), "{}", text(&o));
    assert!(!t.path().join("_site/b/index.html").exists());
}

#[test]
fn a_rhai_filter_of_the_same_name_wins() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            (
                "brrrty.config.rhai",
                "config.set_js_config(\"node\");\nconfig.add_filter(\"shout\", |s| `rhai ${s}`);\n",
            ),
            ("eleventy.config.js", FILTER_CONFIG),
            ("src/a.njk", "{{ 'a' | shout }}"),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/a/index.html")).unwrap(),
        "rhai a"
    );
}

#[test]
fn a_throwing_filter_refuses_its_page_naming_filter_and_place() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
            ("eleventy.config.js", FILTER_CONFIG),
            ("src/a.njk", "{{ 'a' | boom }}"),
            ("src/ok.njk", "fine"),
        ],
        &[],
    );
    let s = text(&o);
    assert!(s.contains("boom"), "{s}");
    assert!(s.contains("nope a"), "{s}");
    assert!(s.contains("eleventy.config.js:8"), "{s}");
    assert!(!t.path().join("_site/a/index.html").exists());
}

/// 11ty 3's `eleventy` data has the folders, in a config function's `this` as in a template
/// (brrrty#976: a shortcode reads a file from `this.eleventy.directories.input`).
#[test]
fn a_config_functions_eleventy_has_the_directories() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (c) {
  const show = function () { return JSON.stringify(this.eleventy.directories) + ("layouts" in this.eleventy.directories); };
  c.addFilter("f", show);
  c.addShortcode("s", show);
  c.addPairedShortcode("p", show);
  return { dir: { input: "src", data: "../data", includes: "inc" } };
};
"#;
    let (t, o) = build_with(
        &[
            ("eleventy.config.js", config),
            (
                "src/a.njk",
                "{{ 1 | f | safe }}\n{% s %}\n{% p %}{% endp %}",
            ),
            ("src/b.liquid", "{{ 1 | f }}\n{% s %}\n{% p %}{% endp %}"),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    let one =
        r#"{"input":"./src/","data":"./data/","includes":"./src/inc/","output":"./_site/"}true"#;
    for page in ["a", "b"] {
        let html = fs::read_to_string(t.path().join(format!("_site/{page}/index.html"))).unwrap();
        assert_eq!(html, [one; 3].join("\n"), "{page}");
    }
}

const RUN_MODE_CONFIG: &str = r#"module.exports = function (eleventyConfig) {
  eleventyConfig.addFilter("mode", function () { return this.eleventy.env.runMode; });
  return { dir: { input: "src" } };
};
"#;

#[test]
fn an_explicit_js_data_off_is_kept_with_a_js_config() {
    if !has_node() {
        return;
    }
    let files = [
        ("eleventy.config.js", RUN_MODE_CONFIG),
        ("src/_data/env.js", "module.exports = { v: 'ran' };"),
        ("src/a.njk", "[{{ env.v }}]"),
    ];
    // Without a say, the config's Node runs data files too.
    let (t, o) = build_with(&files, &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/a/index.html")).unwrap(),
        "[ran]"
    );
    // Said off, in the flag or the config: they stay off.
    let (t, o) = build_with(&files, &["--js-data=off"]);
    let html = fs::read_to_string(t.path().join("_site/a/index.html")).unwrap_or_default();
    assert!(!html.contains("ran"), "flag: {html}\n{}", text(&o));
    let mut all = files.to_vec();
    all.push((
        "brrrty.config.rhai",
        "config.set_js_config(\"node\");\nconfig.set_js_data(\"off\");\n",
    ));
    let t = site(&all);
    let o = run(t.path(), "build", &[]);
    let html = fs::read_to_string(t.path().join("_site/a/index.html")).unwrap_or_default();
    assert!(!html.contains("ran"), "config: {html}\n{}", text(&o));
}

#[test]
fn the_kept_node_runs_in_the_builds_run_mode() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        ("eleventy.config.js", RUN_MODE_CONFIG),
        (
            "src/_data/env.js",
            "module.exports = { v: process.env.ELEVENTY_RUN_MODE };",
        ),
        ("src/a.njk", "{{ env.v }}|{{ '' | mode }}"),
    ]);
    let flags = brrrty::options::Flags {
        serve: true,
        ..Default::default()
    };
    let mut opts = brrrty::options::build_options(t.path(), &flags).expect("options");
    opts.run_mode = brrrty_core::RunMode::Serve;
    opts.write_to = Some(t.path().join("_serve"));
    let report = brrrty_core::build(&opts, &brrrty_markdown::MarkdownIt::new());
    assert!(!report.has_errors(), "{:?}", report.problems);
    assert_eq!(
        fs::read_to_string(t.path().join("_serve/a/index.html")).unwrap(),
        "serve|serve"
    );
}

const THIS_CONFIG: &str = r#"module.exports = function (eleventyConfig) {
  eleventyConfig.addFilter("shout", (s) => String(s).toUpperCase());
  eleventyConfig.addFilter("writeCtx", function () { this.ctx.x = 1; return "w"; });
  eleventyConfig.addFilter("readEnv", function () { return this.env; });
  return { dir: { input: "src" } };
};
"#;

#[test]
fn this_env_and_a_write_to_this_ctx_refuse_naming_the_filter() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            ("eleventy.config.js", THIS_CONFIG),
            ("src/a.njk", "{{ '' | writeCtx }}"),
            ("src/b.njk", "{{ '' | readEnv }}"),
            ("src/ok.njk", "fine"),
        ],
        &[],
    );
    let s = text(&o);
    assert!(s.contains("this.ctx"), "{s}");
    assert!(s.contains("this.env"), "{s}");
    assert!(s.contains("writeCtx"), "{s}");
    assert!(!t.path().join("_site/a/index.html").exists());
    assert!(!t.path().join("_site/b/index.html").exists());
}

/// A config whose filters and shortcodes list their `this` two ways.
const THIS_KEYS_CONFIG: &str = r#"module.exports = function (c) {
  const keys = function () { return Object.keys(this).join(); };
  const forIn = function () { const k = []; for (const x in this) k.push(x); return k.join(); };
  for (const [n, f] of Object.entries({ keys, forIn })) {
    c.addFilter(n, f);
    c.addShortcode(n + "Short", f);
    c.addPairedShortcode(n + "Pair", f);
  }
  return { dir: { input: "src" } };
};
"#;

/// The keys of a Nunjucks filter's and shortcode's `this`, in 11ty 3.1.8's order (brrrty#1084):
/// the expected text is what 11ty wrote for these.
#[test]
fn a_nunjucks_this_lists_the_keys_11ty_gives_it() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            ("eleventy.config.js", THIS_KEYS_CONFIG),
            (
                "src/a.njk",
                "{{ 1 | keys }}\n{{ 1 | forIn }}\n{% keysShort %}\n{% forInShort %}\n{% keysPair %}x{% endkeysPair %}",
            ),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/a/index.html")).unwrap(),
        "env,ctx,blocks,exported,page,eleventy\n\
         env,ctx,blocks,exported,page,eleventy,constructor,init,lookup,setVariable,getVariables,addBlock,getBlock,getSuper,addExport,getExported\n\
         ctx,env,page,eleventy\n\
         ctx,env,page,eleventy\n\
         ctx,env,page,eleventy"
    );
}

/// The same `this` on the site's own environment (`setLibrary("njk", env)`), by the installed
/// 11ty: before 2.0.0-canary.19 it adds nothing to Nunjucks's own.
#[test]
fn an_njk_librarys_filter_this_lists_the_keys_11ty_gives_it() {
    if !has_node() {
        return;
    }
    let config = format!(
        "{}\nmodule.exports = function (c) {{ c.setLibrary(\"njk\", env); c.addFilter(\"keys\", function () {{ return Object.keys({{ ...this }}).join(); }}); return {{ dir: {{ input: \"src\" }} }}; }};",
        NJK_STUB_ENV.replace("RENDER", "this.getFilter(\"keys\").call({ ctx: data }, 1)")
    );
    for (version, keys) in [
        ("1.0.2", "env,ctx,blocks,exported"),
        ("2.0.1", "env,ctx,blocks,exported,page,eleventy"),
        ("3.1.8", "env,ctx,blocks,exported,page,eleventy"),
    ] {
        let package = format!(r#"{{"name":"@11ty/eleventy","version":"{version}"}}"#);
        let (t, o) = build_with(
            &[
                ("node_modules/@11ty/eleventy/package.json", &package),
                ("eleventy.config.js", &config),
                (".eleventy.js", &config),
                ("src/a.njk", "{{ 1 }}"),
            ],
            &[],
        );
        assert!(o.status.success(), "{version}\n{}", text(&o));
        assert_eq!(
            fs::read_to_string(t.path().join("_site/a/index.html")).unwrap(),
            keys,
            "{version}"
        );
    }
}

/// A filter is handed the `SafeString` Nunjucks makes of `safe`, as in 11ty (brrrty#396).
#[test]
fn a_safestring_given_to_a_config_filter_is_a_safestring() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (c) {
  c.addFilter("shout", (s) => String(s).toUpperCase());
  c.addFilter("same", (s) => s);
  c.addFilter("kind", (s, t) => (s instanceof String) + ":" + (t instanceof String) + ":" + typeof s);
  return { dir: { input: "src" } };
};"#;
    let (t, o) = build_with(
        &[
            ("node_modules/nunjucks/index.js", NUNJUCKS_STANDIN),
            ("eleventy.config.js", config),
            (
                "src/a.njk",
                "{{ 'x' | safe | shout }}|{{ '<b>' | safe | same }}|{{ '<b>' | same }}|{{ 'a' | safe | kind('b' | safe) }}|{{ 'a' | kind('b') }}",
            ),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/a/index.html")).unwrap(),
        "X|<b>|&lt;b&gt;|true:true:object|false:false:string"
    );
}

/// pnpm puts `nunjucks` beside `@11ty/eleventy`, not in the site's `node_modules`: it is still
/// the copy 11ty loads, so the filter gets its `SafeString` (brrrty#1156).
#[test]
fn a_safestring_is_made_with_the_nunjucks_only_11ty_can_reach() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            (
                "node_modules/@11ty/eleventy/package.json",
                r#"{"name":"@11ty/eleventy","version":"3.1.8","main":"index.js"}"#,
            ),
            (
                "node_modules/@11ty/eleventy/index.js",
                "module.exports = {};",
            ),
            (
                "node_modules/@11ty/eleventy/node_modules/nunjucks/index.js",
                NUNJUCKS_STANDIN,
            ),
            (
                "eleventy.config.js",
                r#"module.exports = function (c) {
  c.addFilter("up", (s) => (s instanceof String) + ":" + String(s).toUpperCase());
  return { dir: { input: "src" } };
};"#,
            ),
            ("src/a.njk", r#"{{ "a&b" | escape | up }}"#),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/a/index.html")).unwrap(),
        "true:A&amp;AMP;B"
    );
}

/// Without the site's `nunjucks` to build a `SafeString` with, the call is refused, naming it.
#[test]
fn a_safestring_given_to_a_config_filter_without_nunjucks_refuses_naming_it() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            ("eleventy.config.js", THIS_CONFIG),
            ("src/a.njk", "{{ 'x' | safe | shout }}"),
            ("src/ok.njk", "{{ 'x' | shout }}"),
        ],
        &[],
    );
    let s = text(&o);
    assert!(s.contains("SafeString") && s.contains("shout"), "{s}");
    assert!(!t.path().join("_site/a/index.html").exists());
    assert_eq!(
        fs::read_to_string(t.path().join("_site/ok/index.html")).unwrap(),
        "X"
    );
}

/// Nunjucks's own `SafeString`, as `nunjucks/src/runtime.js` defines it: a `String` subclass
/// holding `val`, with `toString` and `valueOf` returning it.
const NUNJUCKS_STANDIN: &str = r#"function SafeString(val) {
  if (typeof val !== "string") return val;
  this.val = val;
  this.length = val.length;
}
SafeString.prototype = Object.create(String.prototype, { length: { value: 0, writable: true, configurable: true } });
SafeString.prototype.valueOf = function () { return this.val; };
SafeString.prototype.toString = function () { return this.val; };
module.exports = { runtime: { SafeString } };
"#;

#[test]
fn a_nunjucks_safestring_a_config_filter_returns_is_written_unescaped() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            ("node_modules/nunjucks/index.js", NUNJUCKS_STANDIN),
            (
                "eleventy.config.js",
                r#"const { SafeString } = require("nunjucks").runtime;
module.exports = function (eleventyConfig) {
  eleventyConfig.addFilter("wrap", (s) => new SafeString("<b>" + s + "</b>"));
  eleventyConfig.addFilter("plain", (s) => "<b>" + s + "</b>");
  eleventyConfig.addNunjucksFilter("wrapn", (s) => new SafeString("<i>" + s + "</i>"));
  return { dir: { input: "src" } };
};"#,
            ),
            (
                "src/a.njk",
                "{{ 'hi' | wrap }}|{{ 'hi' | plain }}|{{ 'hi' | wrapn }}",
            ),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/a/index.html")).unwrap(),
        "<b>hi</b>|&lt;b&gt;hi&lt;/b&gt;|<i>hi</i>"
    );
}

/// LiquidJS writes a non-primitive output with `String(value)`, so a `SafeString` is its text.
#[test]
fn a_safestring_a_config_filter_returns_is_written_as_its_text_in_liquid() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            ("node_modules/nunjucks/index.js", NUNJUCKS_STANDIN),
            (
                "eleventy.config.js",
                r#"const { SafeString } = require("nunjucks").runtime;
module.exports = function (eleventyConfig) {
  eleventyConfig.addFilter("wrap", (s) => new SafeString("<b>" + s + "</b>"));
  return { dir: { input: "src" } };
};"#,
            ),
            ("src/b.liquid", "{{ 'hi' | wrap }}"),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/b/index.html")).unwrap(),
        "<b>hi</b>"
    );
}

/// Only a Nunjucks or Liquid filter call knows what a returned `SafeString` becomes: a computed
/// value can't carry the safe marking, so it is refused, not written escaped.
#[test]
fn a_safestring_a_computed_value_returns_is_refused_not_written_escaped() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            ("node_modules/nunjucks/index.js", NUNJUCKS_STANDIN),
            (
                "eleventy.config.js",
                r#"const { SafeString } = require("nunjucks").runtime;
module.exports = function (eleventyConfig) {
  eleventyConfig.addGlobalData("eleventyComputed", { t: () => new SafeString("<b>hi</b>") });
  return { dir: { input: "src" } };
};"#,
            ),
            ("src/a.njk", "{{ t }}"),
        ],
        &[],
    );
    let written = fs::read_to_string(t.path().join("_site/a/index.html")).unwrap_or_default();
    assert!(
        !written.contains("&lt;"),
        "written escaped: {written}\n{}",
        text(&o)
    );
    assert!(!o.status.success(), "{}", text(&o));
}

/// A Liquid filter's `this.context.environments` is the data the template renders with: no
/// assigns, loop variables or include parameters. The output is 11ty 3.1.8's for these files.
#[test]
fn a_liquid_filter_reads_the_pages_data_from_this_context() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (c) {
  c.addFilter("fill", function (s) {
    const env = this.context.environments;
    return s.replace(/\{([\w.]+)\}/g, (_, path) => {
      const v = path.split(".").reduce((o, k) => (o == null ? o : o[k]), env);
      return v === undefined ? "-" : String(v);
    });
  });
  c.addAsyncFilter("fillLater", async function (list) {
    const env = this.context.environments;
    return list.map((s) => s.replace("{title}", env.title));
  });
  c.addFilter("keys", function () {
    return Object.keys(this.context.environments).join(",");
  });
};
"#;
    let (t, o) = build_with(
        &[
            ("eleventy.config.js", config),
            ("_data/site.json", r#"{"name":"Site"}"#),
            (
                "index.liquid",
                "---\nlayout: base.liquid\ntitle: Home\nitems: [\"{title} a\", \"b {title}\"]\n---\n{% assign local = \"L\" %}{% for n in (1..2) %}[{{ \"{title} {local} {n} {forloop.index}\" | fill }}]{% endfor %}\n{% increment count %} {% increment count %} {{ \"{count}\" | fill }}\n{% include \"part\", passed: \"P\" %}\n{{ items | fillLater | join: \"|\" }}\n{{ \"{site.name} {page.url} {page.fileSlug} {layout} {missing}\" | fill }}\n{{ \"\" | keys }}\n",
            ),
            (
                "_includes/part.liquid",
                "<p>{{ \"{title} {passed} {local}\" | fill }}</p>\n",
            ),
            (
                "_includes/base.liquid",
                "{{ content }}<footer>{{ \"{title} {local} {site.name}\" | fill }}</footer>\n",
            ),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "[Home - - -][Home - - -]\n0 1 2\n<p>Home - -</p>\n\nHome a|b Home\nSite /  base.liquid -\nsite,eleventy,pkg,layout,title,items,page,collections,count\n<footer>Home - Site</footer>\n"
    );
}

/// `increment` and `decrement` add a counter to the data when they first run, so the keys are in
/// that order. The output is 11ty 3.1.8's.
#[test]
fn a_liquid_filter_sees_counters_in_the_order_they_were_made() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (c) {
  c.addFilter("keys", function () { return Object.keys(this.context.environments).join(","); });
};
"#;
    let (t, o) = build_with(
        &[
            ("eleventy.config.js", config),
            ("_includes/count.liquid", "{% increment inner %}"),
            (
                "index.liquid",
                "---\nzed: 5\n---\n{% increment zeta %}{% increment alpha %}{% include \"count\" %}{% decrement zed %}{% increment beta %}{% increment alpha %}\n{{ \"\" | keys }}",
            ),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "000401\neleventy,pkg,zed,page,collections,zeta,alpha,inner,beta"
    );
}

/// 11ty runs a collection's function before any page renders, so what it reads of a page's data has
/// no count in it. A function that a page calls later may see one.
#[test]
fn a_collection_that_copies_or_sorts_by_data_a_page_counts_in_builds() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (c) {
  c.addCollection("copies", (api) => api.getFilteredByTag("m").map((i) => ({ url: i.url, data: { ...i.data } })));
  c.addCollection("sorted", (api) => api.getFilteredByTag("m").sort((a, b) => b.data.n - a.data.n));
  c.addFilter("title", (i) => i.data.title);
  c.addFilter("count", (i) => i.data.extra);
};
"#;
    let files = [
        ("eleventy.config.js", config),
        (
            "one.liquid",
            "---\ntags: m\ntitle: One\nn: 1\n---\n{% increment n %}{% increment extra %}",
        ),
        (
            "two.liquid",
            "---\ntags: m\ntitle: Two\nn: 2\n---\n{% increment n %}",
        ),
        (
            "copies.liquid",
            "{% for i in collections.copies %}[{{ i.url }} {{ i.data.title }} {{ i.data.n }}]{% endfor %}",
        ),
        (
            "sorted.liquid",
            "{% for i in collections.sorted %}[{{ i.url }} {{ i | title }}]{% endfor %}",
        ),
    ];
    let (t, o) = build_with(&files, &[]);
    assert!(o.status.success(), "{}", text(&o));
    let read = |f: &str| fs::read_to_string(t.path().join("_site").join(f)).unwrap();
    assert_eq!(read("copies/index.html"), "[/one/ One 1][/two/ Two 2]");
    assert_eq!(read("sorted/index.html"), "[/two/ Two][/one/ One]");
    assert_eq!(read("one/index.html"), "10");

    let reader = (
        "reader.liquid",
        "{% for i in collections.m %}[{{ i | count }}]{% endfor %}",
    );
    let (_t, o) = build_with(&[&files[..], &[reader]].concat(), &[]);
    assert!(!o.status.success(), "{}", text(&o));
    let said = text(&o);
    assert!(said.contains("reader.liquid"), "{said}");
    assert!(
        said.contains("reads `extra` of another page's `data`"),
        "{said}"
    );
}

/// Where Brrrty has no `environments` for a filter, one that only has the word `context` in its
/// source still runs, before and after the same filter ran where there are some. The output is
/// 11ty 3.1.8's.
#[test]
fn a_liquid_filter_that_only_names_context_runs_without_environments() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (c) {
  c.addFilter("note", function (s) { const context = { a: 1 }; return s + context.a; });
  c.addFilter("arrow", (s, context) => s + (context || "none"));
  c.addAsyncFilter("later", async function (s) { const context = "c"; return s + context; });
};
"#;
    let (t, o) = build_with(
        &[
            ("eleventy.config.js", config),
            (
                "_includes/part.liquid",
                "[{{ \"x\" | note }}{{ \"x\" | arrow }}{{ \"x\" | later }}{{ \"x\" | arrow: p }}]",
            ),
            (
                "index.liquid",
                "{% render \"part\", p: \"P\" %}{{ \"o\" | note }}{{ \"o\" | arrow }}{% render \"part\", p: \"P\" %}",
            ),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "[x1xnonexcxP]o1onone[x1xnonexcxP]"
    );
}

/// What a Liquid filter can't be given of `this.context` refuses the page by name.
#[test]
fn a_liquid_filter_is_refused_what_brrrty_lacks_of_this_context() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (c) {
  c.addFilter("scopes", function () { return this.context.scopes.length; });
  c.addFilter("write", function () { this.context.environments.title = "x"; return ""; });
  c.addFilter("title", function () { return this.context.environments.title; });
};
"#;
    for (template, why) in [
        ("{{ 1 | scopes }}", "this.context.scopes"),
        ("{{ 1 | write }}", "this.context.environments"),
        ("{% render \"part\" %}", "partial"),
    ] {
        let (t, o) = build_with(
            &[
                ("eleventy.config.js", config),
                ("index.liquid", template),
                ("_includes/part.liquid", "{{ 1 | title }}"),
            ],
            &[],
        );
        assert!(!o.status.success(), "{template}: {}", text(&o));
        assert!(text(&o).contains(why), "{template}: {}", text(&o));
        assert!(!t.path().join("_site/index.html").exists(), "{template}");
    }
}

/// Data Brrrty can't hand over (a function, a class instance, what holds one) isn't missing for a
/// filter that reads the template's variables: a read, an `in`, an own-property check or a listing
/// refuses the page, in each engine and in what the page includes or is wrapped in. A filter that
/// reads another key gets it.
#[test]
fn a_filter_is_refused_data_that_cant_cross_from_the_templates_variables() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (c) {
  const vars = (self) => (self.context ? self.context.environments : self.ctx);
  c.addFilter("get", function (k) { return typeof vars(this)[k]; });
  c.addFilter("has", function (k) { return String(k in vars(this)); });
  c.addFilter("own", function (k) { return String(Object.prototype.hasOwnProperty.call(vars(this), k)); });
  c.addFilter("keys", function () { return Object.keys(vars(this)).join(","); });
};
"#;
    let build = |ext: &str, body: &str, part: &str, layout: &str| {
        build_with(
            &[
                ("eleventy.config.js", config),
                ("_data/fn.js", "module.exports = () => () => 1;"),
                (
                    "_data/inst.js",
                    "class A { constructor() { this.x = 1; } }\nmodule.exports = () => new A();",
                ),
                ("_data/list.js", "module.exports = () => [() => 1];"),
                (
                    "index.11tydata.js",
                    "module.exports = { own: new WeakMap(), ok: \"fine\" };",
                ),
                (
                    &format!("index.{ext}"),
                    &format!("---\nlayout: base.{ext}\n---\n{body}"),
                ),
                (&format!("_includes/part.{ext}"), part),
                (
                    &format!("_includes/base.{ext}"),
                    &format!("{{{{ content }}}}{layout}"),
                ),
            ],
            &[],
        )
    };
    let ok = r#"{{ "ok" | get }} {{ "ok" | has }} {{ "ok" | own }} {{ "none" | get }}"#;
    let mut wrong = Vec::new();
    for ext in ["liquid", "njk"] {
        let include = format!("{{% include \"part.{ext}\" %}}");
        let (t, o) = build(ext, &format!("{ok}{include}"), ok, ok);
        assert!(o.status.success(), "{ext}: {}", text(&o));
        assert_eq!(
            fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
            "string true true undefined".repeat(3),
            "{ext}"
        );
        let mut reads = vec![(r#"{{ "x" | keys }}"#.to_string(), "`", false)];
        for how in ["has", "own"] {
            reads.push((format!("{{{{ \"fn\" | {how} }}}}"), "fn", false));
        }
        for key in ["fn", "inst", "list", "own"] {
            let everywhere = key == "fn";
            reads.push((format!("{{{{ \"{key}\" | get }}}}"), key, everywhere));
        }
        for (read, key, everywhere) in &reads {
            for (place, body, part, layout) in [
                ("page", read.as_str(), "", ""),
                ("include", include.as_str(), read.as_str(), ""),
                ("layout", "", "", read.as_str()),
            ] {
                if place != "page" && !everywhere {
                    continue;
                }
                let (t, o) = build(ext, body, part, layout);
                if o.status.success()
                    || t.path().join("_site/index.html").exists()
                    || !text(&o).contains(key)
                {
                    wrong.push(format!("{ext} {place}: {read}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "not refused:\n{}", wrong.join("\n"));
    // A variable the template sets is its own, whatever the data had.
    let (t, o) = build("njk", r#"{% set fn = "mine" %}{{ "fn" | get }}"#, "", "");
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "string"
    );
}

/// What a template or a computed value sets over data that can't cross. The output is 11ty 3.1.8's.
/// Set whole it is known, but not where 11ty lists it; set inside, the rest is still lacking.
#[test]
fn a_filter_reads_what_was_set_over_data_that_cant_cross() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (c) {
  const vars = (self) => (self.context ? self.context.environments : self.ctx);
  c.addFilter("get", function (k) { return typeof vars(this)[k]; });
  c.addFilter("keys", function () { return Object.keys(vars(this)).join(","); });
};
"#;
    let whole = "---\neleventyComputed:\n  fn: whole\n---\n";
    let nested = "---\neleventyComputed:\n  fn:\n    x: nested\n---\n";
    let (get, keys) = (r#"{{ "fn" | get }}"#, r#"{{ "" | keys }}"#);
    let set = r#"{% set fn = "mine" %}"#;
    let pages = [
        ("whole.liquid", format!("{whole}{get}"), Some("string")),
        ("whole.njk", format!("{whole}{get}"), Some("string")),
        ("set.njk", format!("{set}{get}"), Some("string")),
        ("nested.liquid", format!("{nested}{get}"), None),
        ("nested.njk", format!("{nested}{get}"), None),
        ("whole.liquid", format!("{whole}{keys}"), None),
        ("whole.njk", format!("{whole}{keys}"), None),
        ("set.njk", format!("{set}{keys}"), None),
    ];
    let mut wrong = Vec::new();
    for (name, page, expected) in &pages {
        let (t, o) = build_with(
            &[
                ("eleventy.config.js", config),
                ("_data/fn.js", "module.exports = () => () => 1;"),
                (name, page),
            ],
            &[],
        );
        let stem = name.split('.').next().unwrap();
        let got = fs::read_to_string(t.path().join(format!("_site/{stem}/index.html"))).ok();
        if got.as_deref() != *expected || o.status.success() != expected.is_some() {
            wrong.push(format!("{name}: {page}\n{got:?}\n{}", text(&o)));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
}

/// `this.ctx` lists what the template set in the order it did, and a key the data has in its place.
/// The order is 11ty 3.1.8's.
#[test]
fn a_nunjucks_filter_lists_variables_in_the_order_they_were_set() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (c) {
  c.addFilter("keys", function () { return Object.keys(this.ctx).join(","); });
};
"#;
    let (t, o) = build_with(
        &[
            ("eleventy.config.js", config),
            ("_data/ok.json", "\"fine\""),
            (
                "index.njk",
                r#"{% set ok = "mine" %}{% set zz = 1 %}{% set aa = 1 %}{% set zz = 2 %}{{ "" | keys }}"#,
            ),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "ok,eleventy,pkg,page,collections,zz,aa"
    );
}

/// A permalink and a computed value are rendered with the data too.
#[test]
fn a_filter_in_a_permalink_or_computed_value_is_refused_data_that_cant_cross() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (c) {
  c.addFilter("get", function (k) {
    return typeof (this.context ? this.context.environments : this.ctx)[k];
  });
};
"#;
    for ext in ["liquid", "njk"] {
        for (key, front) in [
            ("fn", "permalink: '/{{ \"fn\" | get }}/'"),
            ("fn", "eleventyComputed:\n  v: '{{ \"fn\" | get }}'"),
            ("ok", "permalink: '/{{ \"ok\" | get }}/'"),
            ("ok", "eleventyComputed:\n  v: '{{ \"ok\" | get }}'"),
        ] {
            let (_t, o) = build_with(
                &[
                    ("eleventy.config.js", config),
                    ("_data/fn.js", "module.exports = () => () => 1;"),
                    ("_data/ok.json", "\"fine\""),
                    (
                        &format!("index.{ext}"),
                        &format!("---\n{front}\n---\n{{{{ v }}}}"),
                    ),
                ],
                &[],
            );
            assert_eq!(
                o.status.success(),
                key == "ok",
                "{ext} {front}: {}",
                text(&o)
            );
        }
    }
}

/// The data is still there after an await, and each page's filter gets its own.
#[test]
fn an_async_liquid_filter_reads_each_pages_data_after_an_await() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (c) {
  c.addAsyncFilter("later", async function (s) {
    await new Promise((r) => setTimeout(r, 5));
    return `${s}:${this.context.environments.title}:${"title" in this.context.environments}`;
  });
};
"#;
    let (t, o) = build_with(
        &[
            ("eleventy.config.js", config),
            ("a.liquid", "---\ntitle: A\n---\n{{ 1 | later }}"),
            ("b.liquid", "---\ntitle: B\n---\n{{ 1 | later }}"),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    let page = |p: &str| fs::read_to_string(t.path().join(p)).unwrap();
    assert_eq!(page("_site/a/index.html"), "1:A:true");
    assert_eq!(page("_site/b/index.html"), "1:B:true");
}

const CTX_CONFIG: &str = r#"module.exports = function (eleventyConfig) {
  eleventyConfig.addShortcode("where", function () {
    return `${this.ctx.page.url}|${this.ctx.title}|${this.ctx.local}|${this.page.url}`;
  });
  eleventyConfig.addPairedShortcode("pwhere", function (body) {
    return `${body}@${this.ctx.page.url}`;
  });
  eleventyConfig.addFilter("vars", function (s) {
    const v = this.getVariables();
    return `${s}:${v.title}:${v.page.url}:${this.ctx.local}`;
  });
  return { dir: { input: "src" } };
};
"#;

#[test]
fn nunjucks_this_ctx_and_get_variables_see_the_pages_variables() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            ("eleventy.config.js", CTX_CONFIG),
            (
                "src/a.njk",
                "---\ntitle: T\n---\n{% set local = \"L\" %}{% where %}|{% pwhere %}b{% endpwhere %}|{{ \"x\" | vars }}",
            ),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/a/index.html")).unwrap(),
        "/a/|T|L|/a/|b@/a/|x:T:/a/:L"
    );
}

/// A filter's own `this` has no `getFilter` in 11ty (Nunjucks or Liquid), so a filter that
/// branches on `"getFilter" in this` takes the same branch as in 11ty (brrrty#689).
#[test]
fn a_nunjucks_filters_this_has_no_get_filter() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (c) {
  c.addFilter("probe", function () { return String("getFilter" in this); });
  return { dir: { input: "src" } };
};
"#;
    let (t, o) = build_with(
        &[
            ("eleventy.config.js", config),
            ("src/index.njk", "{{ 1 | probe }}"),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "false"
    );
}

/// `@11ty/eleventy-navigation` calls its filter with `eleventyConfig` as `this`, and checks
/// `"getFilter" in eleventyConfig`; `getFilter("url")` is 11ty's url filter (brrrty#689).
#[test]
fn the_config_object_has_get_filter_and_gives_the_url_filter() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (c) {
  const helper = function (p) {
    if (!("getFilter" in this) || !("addFilter" in this)) throw new Error("no getFilter in config");
    return this.getFilter("url")(p) + "|" + typeof this.getFilter("nope") + "|" + ("nope" in this);
  };
  c.addFilter("viaConfig", function (p) { return c.getFilter("url")(p); });
  c.addFilter("viaCall", function (p) { return helper.call(c, p); });
  return { dir: { input: "src" }, pathPrefix: "/pre/" };
};
"#;
    let (t, o) = build_with(
        &[
            ("eleventy.config.js", config),
            (
                "src/index.njk",
                "{{ \"/a/\" | viaConfig }} {{ \"/b/\" | viaCall }}",
            ),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/pre/index.html"))
            .or_else(|_| fs::read_to_string(t.path().join("_site/index.html")))
            .unwrap(),
        "/pre/a/ /pre/b/|undefined|false"
    );
}

/// A config that calls `getFilter("url")` while it loads (before the template setup) must not
/// leave later render-time calls answering `undefined` (brrrty#689).
#[test]
fn get_filter_called_at_config_time_does_not_stale_the_render_time_answer() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (c) {
  const early = c.getFilter("url");
  c.addFilter("viaConfig", function (p) { return c.getFilter("url")(p); });
  return { dir: { input: "src" }, pathPrefix: "/pre/" };
};
"#;
    let (t, o) = build_with(
        &[
            ("eleventy.config.js", config),
            ("src/index.njk", "{{ \"/a/\" | viaConfig }}"),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/pre/index.html"))
            .or_else(|_| fs::read_to_string(t.path().join("_site/index.html")))
            .unwrap(),
        "/pre/a/"
    );
}

/// An async Nunjucks filter reads `this.ctx` like a sync one (brrrty#367).
#[test]
fn an_async_nunjucks_filter_gets_this_ctx() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (c) {
  c.addNunjucksAsyncFilter("af", function (s, cb) { cb(null, s + "@" + this.ctx.page.url); });
  return { dir: { input: "src" } };
};
"#;
    let (t, o) = build_with(
        &[
            ("eleventy.config.js", config),
            ("src/index.njk", "{{ \"b\" | af }}"),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "b@/"
    );
}

/// A function that reads `this.ctx` runs once per call, as in 11ty: work it does before the
/// read (a counter) isn't repeated.
#[test]
fn a_function_reading_this_ctx_runs_once_per_call() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (eleventyConfig) {
  let n = 0;
  eleventyConfig.addShortcode("c", function () { n++; return n + ":" + this.ctx.page.url; });
  return { dir: { input: "src" } };
};
"#;
    let (t, o) = build_with(
        &[
            ("eleventy.config.js", config),
            ("src/index.njk", "{% c %} {% c %}"),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "1:/ 2:/"
    );
}

/// Reading `this.ctx` where nothing in the function's source says it could can't be seen ahead
/// of the call, so it refuses rather than guess. A helper given `this` is seen (the
/// `js-config-nunjucks-this-ctx` fixture).
#[test]
fn reading_this_ctx_through_eval_refuses() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (eleventyConfig) {
  eleventyConfig.addShortcode("h", function () { return eval(["th", "is.c", "tx.title"].join("")); });
  return { dir: { input: "src" } };
};
"#;
    let (t, o) = build_with(
        &[("eleventy.config.js", config), ("src/index.njk", "{% h %}")],
        &[],
    );
    assert!(text(&o).contains("this.ctx"), "{}", text(&o));
    assert!(!t.path().join("_site/index.html").exists());
}

const SHORTCODE_CONFIG: &str = r#"module.exports = function (eleventyConfig) {
  eleventyConfig.addShortcode("sum", (a, b) => a + b);
  eleventyConfig.addShortcode("greet", function (name, o) {
    return `hi ${name}${o && o.punct ? o.punct : ""}|${this.page.url}`;
  });
  eleventyConfig.addShortcode("blank", (x) => `[${JSON.stringify(x)}]`);
  eleventyConfig.addShortcode("html", () => "<b>");
  eleventyConfig.addAsyncShortcode("later", async (s) => { await null; return s + "?"; });
  eleventyConfig.addPairedShortcode("box", (body, cls) => `<div class="${cls}">${body}</div>`);
  eleventyConfig.addPairedAsyncShortcode("abox", async (body, cls) => { await null; return `<p ${cls}>${body}</p>`; });
  eleventyConfig.addNunjucksShortcode("njkOnly", () => "njk");
  eleventyConfig.addShortcode("boom", () => { throw new Error("nope"); });
  return { dir: { input: "src" } };
};
"#;

#[test]
fn nunjucks_shortcodes_run_in_node_sync_async_and_paired() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
            ("eleventy.config.js", SHORTCODE_CONFIG),
            (
                "src/a.njk",
                concat!(
                    "{% sum 1, 2 %}|{% greet \"A, B\", punct=\"!\" %}|{% blank %}|{% later \"b\" %}|{% html %}|{% njkOnly %}|",
                    "{% box \"c\" %}{% set v = \"a&b\" %}{{ v }}{% if v %}!{% endif %}{% endbox %}|{% abox \"d\" %}x{% endabox %}"
                ),
            ),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    let a = fs::read_to_string(t.path().join("_site/a/index.html")).unwrap();
    assert_eq!(
        a,
        "3|hi A, B!|/a/|[\"\"]|b?|<b>|njk|<div class=\"c\">a&amp;b!</div>|<p d>x</p>"
    );
}

#[test]
fn a_throwing_shortcode_refuses_its_page_naming_shortcode_and_place() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
            ("eleventy.config.js", SHORTCODE_CONFIG),
            ("src/a.njk", "{% boom %}"),
            ("src/ok.njk", "fine"),
        ],
        &[],
    );
    let s = text(&o);
    assert!(s.contains("the shortcode `boom`"), "{s}");
    assert!(s.contains("nope"), "{s}");
    assert!(s.contains("eleventy.config.js:12"), "{s}");
    assert!(!t.path().join("_site/a/index.html").exists());
}

#[test]
fn liquid_shortcodes_run_in_node_sync_async_and_paired() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
            ("eleventy.config.js", SHORTCODE_CONFIG),
            (
                "src/a.liquid",
                concat!(
                    "{% sum 1, 2 %}|{% greet \"A, B\" v %}|{% blank %}|{% later \"b\" %}|{% html %}|",
                    "{% box \"c\" %}{% assign w = \"a&b\" %}{{ w }}{% if w %}!{% endif %}{% endbox %}|{% abox v %}x{% endabox %}"
                ),
            ),
            ("src/_data/v.json", "\"V\""),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    let a = fs::read_to_string(t.path().join("_site/a/index.html")).unwrap();
    assert_eq!(
        a,
        "3|hi A, B|/a/|[undefined]|b?|<b>|<div class=\"c\">a&b!</div>|<p V>x</p>"
    );
}

#[test]
fn a_throwing_liquid_shortcode_refuses_its_page() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
            ("eleventy.config.js", SHORTCODE_CONFIG),
            ("src/a.liquid", "{% boom %}"),
            ("src/ok.liquid", "fine"),
        ],
        &[],
    );
    let s = text(&o);
    assert!(s.contains("the shortcode `boom`"), "{s}");
    assert!(s.contains("nope"), "{s}");
    assert!(!t.path().join("_site/a/index.html").exists());
}

const SHORTCODE_EDGE_CONFIG: &str = r#"module.exports = function (eleventyConfig) {
  eleventyConfig.addShortcode("num", () => 0);
  eleventyConfig.addShortcode("f", () => false);
  eleventyConfig.addPairedShortcode("show", (b, a) => `[${b}|${a}]`);
  eleventyConfig.addPairedShortcode("pnum", () => 3);
  eleventyConfig.addPairedShortcode("parr", () => ["<b>", 2]);
  eleventyConfig.addPairedShortcode("pobj", () => ({a: 1}));
  eleventyConfig.addPairedShortcode("pnull", () => null);
  eleventyConfig.addPairedAsyncShortcode("pasync", async () => [1, 2]);
  return { dir: { input: "src" } };
};
"#;

fn edge_build(file: &str, body: &str) -> String {
    let (t, o) = build_with(
        &[
            ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
            ("eleventy.config.js", SHORTCODE_EDGE_CONFIG),
            (file, body),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    fs::read_to_string(t.path().join("_site/a/index.html")).unwrap()
}

#[test]
fn liquid_shortcode_falsy_return_writes_nothing() {
    if !has_node() {
        return;
    }
    assert_eq!(edge_build("src/a.liquid", "{% num %}|{% f %}"), "|");
}

#[test]
fn paired_shortcode_args_are_evaluated_before_the_body() {
    if !has_node() {
        return;
    }
    assert_eq!(
        edge_build("src/a.njk", "{% show w %}{% set w = \"in\" %}{% endshow %}"),
        "[|undefined]"
    );
    assert_eq!(
        edge_build(
            "src/a.liquid",
            "{% show w %}{% assign w = \"in\" %}{% endshow %}"
        ),
        "[|undefined]"
    );
}

#[test]
fn nunjucks_paired_shortcode_non_string_return_prints_undefined() {
    if !has_node() {
        return;
    }
    assert_eq!(
        edge_build("src/a.njk", "{% pnum %}x{% endpnum %}"),
        "undefined"
    );
}

#[test]
fn nunjucks_paired_shortcode_array_and_object_return_print_escaped_to_string() {
    if !has_node() {
        return;
    }
    assert_eq!(
        edge_build(
            "src/a.njk",
            "{% parr %}x{% endparr %}|{% pobj %}x{% endpobj %}|{% pnull %}x{% endpnull %}|{% pasync %}x{% endpasync %}"
        ),
        "&lt;b&gt;,2|[object Object]|undefined|1,2"
    );
}

// Expected from 11ty 3.1.8: src/Util/TransformsUtil.js `runAll` calls each transform in
// registration order with `this = { inputPath, outputPath, url, page }` and `(content,
// outputPath)`, awaiting it (`page.outputFileExtension` is the engine's, `html` for njk, Template.js:449); src/Template.js `#renderPageEntryWithLayoutsAndTransforms` runs
// them on the layout-wrapped content of every output.
const TRANSFORM_CONFIG: &str = r#"module.exports = function (eleventyConfig) {
  eleventyConfig.addTransform("stamp", function (content, outputPath) {
    return content + "<!--" + this.page.outputPath + "|" + outputPath + "|" + this.page.url + "|" + this.page.inputPath + "|" + this.page.outputFileExtension + "-->";
  });
  eleventyConfig.addTransform("shout", async function (content, outputPath) {
    await null;
    return this.outputPath.endsWith(".html") ? content.toUpperCase() : content;
  });
  eleventyConfig.addTransform("boom", function (content) {
    if (content.includes("EXPLODE")) throw new Error("nope");
    return content;
  });
  return { dir: { input: "src" } };
};
"#;

#[test]
fn transforms_run_in_order_on_every_output() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            ("eleventy.config.js", TRANSFORM_CONFIG),
            ("src/a.njk", "a{{ 1 + 1 }}"),
            ("src/b.md", "# b"),
            ("src/feed.njk", "---\npermalink: feed.xml\n---\nx<y>"),
            ("src/off.njk", "---\npermalink: false\n---\nnope"),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    let read = |p: &str| fs::read_to_string(t.path().join(p)).unwrap();
    assert_eq!(
        read("_site/a/index.html"),
        "A2<!--./_SITE/A/INDEX.HTML|./_SITE/A/INDEX.HTML|/A/|./SRC/A.NJK|HTML-->"
    );
    assert_eq!(
        read("_site/b/index.html"),
        "<H1>B</H1>\n<!--./_SITE/B/INDEX.HTML|./_SITE/B/INDEX.HTML|/B/|./SRC/B.MD|HTML-->"
    );
    assert_eq!(
        read("_site/feed.xml"),
        "x<y><!--./_site/feed.xml|./_site/feed.xml|/feed.xml|./src/feed.njk|html-->"
    );
    assert!(!t.path().join("_site/off").exists());
}

// 11ty's `TransformsUtil.runAll` keeps whatever a transform returns, and `Template.write`
// writes a Buffer as its bytes; the next transform gets the Buffer as its content.
#[test]
fn a_transform_returning_a_buffer_writes_its_bytes_and_the_next_transform_gets_a_buffer() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (c) {
  c.addTransform("buf", function (content) {
    return this.page.outputPath.endsWith(".html") ? Buffer.from(content) : content;
  });
  c.addTransform("kind", function (content) {
    return this.page.outputPath.endsWith(".html") ? (Buffer.isBuffer(content) ? content.toString() + "|buffer" : content + "|string") : content;
  });
  return { dir: { input: "src" } };
};
"#;
    let (t, o) = build_with(
        &[("eleventy.config.js", config), ("src/index.html", "hi")],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "hi|buffer"
    );
}

// 11ty writes a Buffer's bytes whatever they are; text can't hold invalid UTF-8, so Brrrty
// refuses it as its own refusal, not as the site's function throwing.
#[test]
fn a_transform_returning_a_non_utf8_buffer_is_refused_naming_the_buffer() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (c) {
  c.addTransform("bad", function (content) {
    return this.page.outputPath.endsWith(".html") ? Buffer.from([0xff, 0x61]) : content;
  });
  return { dir: { input: "src" } };
};
"#;
    let (t, o) = build_with(
        &[("eleventy.config.js", config), ("src/index.html", "hi")],
        &[],
    );
    let s = text(&o);
    assert!(
        s.contains("`bad`") && s.contains("Buffer") && s.contains("isn't valid UTF-8"),
        "{s}"
    );
    assert!(
        !s.contains("threw") && !s.contains("11ty stops") && !s.contains("brrrty-worker"),
        "{s}"
    );
    assert!(!t.path().join("_site/index.html").exists());
}

#[test]
fn a_throwing_transform_refuses_its_page_naming_the_transform() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            ("eleventy.config.js", TRANSFORM_CONFIG),
            ("src/bad.njk", "EXPLODE"),
            ("src/ok.njk", "fine"),
        ],
        &[],
    );
    let s = text(&o);
    assert!(
        s.contains("boom") && s.contains("nope") && s.contains("eleventy.config.js"),
        "{s}"
    );
    assert!(!t.path().join("_site/bad/index.html").exists());
    assert!(t.path().join("_site/ok/index.html").exists());
}

// The feed plugin's `renderTransforms` runs the site's transforms on every entry (11ty
// 3.1.8 `defaultConfig.js` and `TransformsUtil.runAll`), with the entry's own `page`.
#[test]
fn a_feed_runs_the_config_transforms_on_each_entry() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            (
                "brrrty.config.rhai",
                "config.set_js_config(\"node\");\nconfig.add_plugin(\"rss\", #{ type: \"atom\", output_path: \"/feed.xml\", collection: #{ name: \"posts\" }, metadata: #{ title: \"T\", base: \"https://example.com/\" } });\n",
            ),
            ("eleventy.config.js", TRANSFORM_CONFIG),
            ("src/p.md", "---\ntags: posts\n---\nhi"),
            ("src/ok.njk", "fine"),
        ],
        &[],
    );
    let s = text(&o);
    let feed = fs::read_to_string(t.path().join("_site/feed.xml")).expect(&s);
    assert!(
        feed.contains("&lt;P&gt;HI&lt;/P&gt;"),
        "the entry went through `shout`: {feed}"
    );
    assert!(
        feed.contains("./_SITE/P/INDEX.HTML|./_SITE/P/INDEX.HTML|/P/|./SRC/P.MD|HTML--&gt;"),
        "the entry's own page, not the feed's: {feed}"
    );
    assert!(t.path().join("_site/ok/index.html").exists());
}

// The same pass runs the heading ids of IdAttributePlugin, and the feed's base URL goes last.
#[test]
fn a_feed_entry_gets_heading_ids_and_the_base_url() {
    if !has_node() {
        return;
    }
    let plugin = "const POSTHTML_PLUGIN_NAME = \"11ty/eleventy/id-attribute\";\nfunction IdAttributePlugin(c, options = {}) {\n  const sel = \"[id],h1,h2,h3,h4,h5,h6\", checkDuplicates = 1;\n  c.htmlTransformer.addPosthtmlPlugin(\"html\", () => {}, { name: POSTHTML_PLUGIN_NAME });\n}\n";
    let (t, o) = build_with(
        &[
            (
                "brrrty.config.rhai",
                "config.set_js_config(\"node\");\nconfig.add_plugin(\"rss\", #{ type: \"atom\", output_path: \"/feed.xml\", collection: #{ name: \"posts\" }, metadata: #{ title: \"T\", base: \"https://example.com/\" } });\n",
            ),
            (
                "eleventy.config.js",
                &format!(
                    "{plugin}module.exports = (c) => {{ c.addPlugin(IdAttributePlugin); return {{}}; }};\n"
                ),
            ),
            (
                "p.md",
                "---\ntags: posts\n---\n## Hi there\n\n![x](/a.png)\n",
            ),
        ],
        &[],
    );
    let s = text(&o);
    let feed = fs::read_to_string(t.path().join("_site/feed.xml")).expect(&s);
    assert!(
        feed.contains("&lt;h2 id=&quot;hi-there&quot;&gt;Hi there&lt;/h2&gt;"),
        "{feed}"
    );
    assert!(
        feed.contains("src=&quot;https://example.com/a.png&quot;"),
        "{feed}"
    );
}

// 11ty 3.1.8 `UserConfig.addPlugin`: a plugin is a function (or `{ configFunction }`) called
// with the config and its options, after the config function returns, in the order added.
#[test]
fn add_plugin_runs_local_plugins_against_the_recorder() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            (
                "eleventy.config.js",
                r#"const local = require("./plugins/local.js");
module.exports = function (c) {
  c.addPlugin(local, { word: "hi" });
  c.addPlugin({ configFunction(cfg, opts) { cfg.addFilter("viaObject", (s) => s + (opts.tag || "?")); } }, { tag: "!" });
  c.addTransform("direct", (content) => content + "[direct]");
  c.addGlobalData("order", "after");
  return { dir: { input: "src" } };
};
"#,
            ),
            (
                "plugins/local.js",
                r#"module.exports = function (cfg, opts) {
  cfg.addFilter("greet", (s) => opts.word + " " + s);
  cfg.addPassthroughCopy({ "assets": "static" }, { expand: false });
  cfg.addTransform("fromPlugin", (content) => content + "[plugin]");
};
"#,
            ),
            ("assets/a.txt", "asset"),
            (
                "src/a.njk",
                "{{ 'x' | greet }}|{{ 'y' | viaObject }}|{{ order }}",
            ),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    let a = fs::read_to_string(t.path().join("_site/a/index.html")).unwrap();
    assert_eq!(a, "hi x|y!|after[direct][plugin]");
    assert_eq!(
        fs::read_to_string(t.path().join("_site/static/a.txt")).unwrap(),
        "asset"
    );
}

/// 11ty 3.1.8 `UserConfig.addPlugin`: while a plugin runs (`processPlugins` enables plugin
/// execution), a nested `addPlugin` runs the inner plugin at once, so its transform is added
/// before the outer plugin's later ones (and a transform replaced by name keeps its place).
#[test]
fn a_nested_plugin_runs_at_once_so_its_transform_comes_before_the_outer_plugins_later_ones() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            (
                "eleventy.config.js",
                r#"const outer = require("./plugins/outer.js");
module.exports = function (c) {
  c.addPlugin(outer);
  c.addTransform("direct", (content) => content + "[direct]");
  return { dir: { input: "src" } };
};
"#,
            ),
            (
                "plugins/outer.js",
                r#"const inner = require("./inner.js");
module.exports = function (cfg) {
  cfg.addPlugin(inner);
  cfg.addTransform("after", (content) => content + "[after]");
};
"#,
            ),
            (
                "plugins/inner.js",
                r#"module.exports = function (cfg) {
  cfg.addTransform("inner", (content) => content + "[inner]");
};
"#,
            ),
            ("src/a.njk", "x"),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    let a = fs::read_to_string(t.path().join("_site/a/index.html")).unwrap();
    assert_eq!(a, "x[direct][inner][after]");
}

/// Doctor reports the JS config: mode, config file, each JS function (hottest first, with its
/// calls and time) and each unsupported method with its place.
#[test]
fn doctor_reports_the_js_config_functions_and_unsupported_methods() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        (
            "eleventy.config.js",
            "module.exports = function (c) {\n  c.addFilter(\"shout\", (s) => String(s).toUpperCase());\n  c.addFilter(\"idle\", (s) => s);\n  c.addShortcode(\"hi\", () => \"hi\");\n  c.setQuietMode(true);\n};\n",
        ),
        (
            "index.njk",
            "{{ 'a' | shout }}{{ 'b' | shout }}{{ 'c' | shout }}{% hi %}",
        ),
    ]);
    let out = run(t.path(), "doctor", &[]);
    let s = text(&out);
    assert!(s.contains("JavaScript config: on"), "{s}");
    assert!(s.contains("eleventy.config.js"), "{s}");
    assert!(s.contains("filter shout"), "{s}");
    assert!(
        s.contains("eleventyConfig.setQuietMode") && s.contains("eleventy.config.js:5"),
        "{s}"
    );
    let json: serde_json::Value =
        serde_json::from_slice(&run(t.path(), "doctor", &["--json"]).stdout).unwrap();
    let js = &json["jsConfig"];
    assert_eq!(js["mode"], "node", "{json}");
    assert_eq!(js["file"], "eleventy.config.js", "{json}");
    let fns = js["functions"].as_array().unwrap();
    // Slowest first, so which function leads depends on timing: find `shout` by name.
    let shout = fns.iter().find(|f| f["name"] == "shout").unwrap();
    assert_eq!(shout["kind"], "filter", "{json}");
    assert_eq!(shout["calls"], 3, "{json}");
    assert!(shout["ms"].is_number(), "{json}");
    let ms: Vec<f64> = fns.iter().map(|f| f["ms"].as_f64().unwrap()).collect();
    assert!(
        ms.windows(2).all(|w| w[0] >= w[1]),
        "not slowest first: {json}"
    );
    let idle = fns.iter().find(|f| f["name"] == "idle").unwrap();
    assert_eq!(idle["calls"], 0, "{json}");
    assert!(
        fns.iter()
            .any(|f| f["kind"] == "shortcode" && f["name"] == "hi")
    );
    let un = js["unsupported"].as_array().unwrap();
    assert_eq!(un[0]["method"], "setQuietMode", "{json}");
    assert_eq!(un[0]["file"], "eleventy.config.js", "{json}");
    assert_eq!(un[0]["line"], 5, "{json}");
}

/// Without the JS config there is no report.
#[test]
fn doctor_has_no_js_config_section_when_it_is_off() {
    let t = site(&[("index.md", "hi\n")]);
    let json: serde_json::Value =
        serde_json::from_slice(&run(t.path(), "doctor", &["--json"]).stdout).unwrap();
    assert_eq!(json["jsConfig"]["mode"], "off", "{json}");
    assert_eq!(json["jsConfig"]["functions"], serde_json::json!([]));
}

/// A method the JS config can't run and that changes the output blocks the build, wherever the
/// call sits (here: inside a helper module the config calls).
#[test]
fn an_unrun_output_changing_method_blocks_the_build() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            (
                "eleventy.config.js",
                r#"const addHelpers = require("eleventy-helpers"); module.exports = function (c) { addHelpers(c); return { dir: { input: "src" } }; };"#,
            ),
            (
                "node_modules/eleventy-helpers/index.js",
                r#"module.exports = function (c) { c.addFilter("shout", s => s); c.setLibrary("liquid", {}); };"#,
            ),
            ("src/index.md", "*x*"),
        ],
        &[],
    );
    let s = text(&o);
    assert!(!o.status.success(), "{s}");
    assert!(s.contains("setLibrary"), "{s}");
    assert!(!t.path().join("_site/index.html").exists(), "{s}");
}

/// `addNunjucksGlobal` data values are Nunjucks globals: pages, includes and macros read them, and
/// the page's own data hides them. Other engines do not see them.
#[test]
fn nunjucks_globals_reach_nunjucks_templates() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            (
                "eleventy.config.js",
                r#"module.exports = function (c) {
  c.addNunjucksGlobal("site", "Hello");
  c.addNunjucksGlobal("nav", { items: [1, 2], on: true });
  c.addNunjucksGlobal("shadowed", "global");
  return { dir: { input: "src" } };
};"#,
            ),
            (
                "src/index.njk",
                "---\nshadowed: page\n---\n{{ site }}|{{ nav.items | join(\",\") }}|{{ shadowed }}|{% include \"part.njk\" %}",
            ),
            ("src/_includes/part.njk", "inc:{{ site }}"),
            ("src/l.liquid", "[{{ site }}]"),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    let out = t.path().join("_site");
    assert_eq!(
        fs::read_to_string(out.join("index.html")).unwrap(),
        "Hello|1,2|page|inc:Hello"
    );
    assert_eq!(fs::read_to_string(out.join("l/index.html")).unwrap(), "[]");
}

/// `addNunjucksGlobal` functions are callable from Nunjucks templates, with their arguments, and
/// a function inside an object global is callable as a method.
#[test]
fn nunjucks_global_functions_are_callable() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            (
                "eleventy.config.js",
                r#"module.exports = function (c) {
  c.addNunjucksGlobal("greet", (name, n) => "Hi " + name + " x" + n);
  c.addNunjucksGlobal("util", { twice: (x) => x * 2 });
  return { dir: { input: "src" } };
};"#,
            ),
            (
                "src/index.njk",
                r#"{{ greet("Bo", 2) }}|{{ util.twice(21) }}|{% include "part.njk" %}"#,
            ),
            ("src/_includes/part.njk", r#"inc:{{ greet("In", 1) }}"#),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "Hi Bo x2|42|inc:Hi In x1"
    );
}

/// `addDateParsing` callbacks run in order on each page's `date` (undefined when it has none), with
/// `this.page`; a truthy return replaces the value, which 11ty then reads as a string or a Date.
#[test]
fn add_date_parsing_callbacks_set_page_dates() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            (
                "eleventy.config.js",
                r#"module.exports = function (c) {
  c.addDateParsing(function (v) { return typeof v === "string" && /^\d+\/\d+\/\d+$/.test(v) ? v.split("/").reverse().join("-") : undefined; });
  c.addDateParsing(function (v) { return this.page.inputPath.endsWith("fixed.njk") ? new Date(Date.UTC(2001, 1, 3)) : undefined; });
  return { dir: { input: "src" } };
};"#,
            ),
            (
                "src/a.njk",
                "---\ndate: 06/05/2020\n---\n{{ page.date.toISOString() }}",
            ),
            (
                "src/fixed.njk",
                "---\ndate: 2019-01-01\n---\n{{ page.date.toISOString() }}",
            ),
            (
                "src/plain.njk",
                "---\ndate: 2018-07-08\n---\n{{ page.date.toISOString() }}",
            ),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    let out = t.path().join("_site");
    let read = |p: &str| fs::read_to_string(out.join(p)).unwrap();
    assert_eq!(read("a/index.html"), "2020-05-06T00:00:00.000Z");
    assert_eq!(read("fixed/index.html"), "2001-02-03T00:00:00.000Z");
    assert_eq!(read("plain/index.html"), "2018-07-08T00:00:00.000Z");
}

/// An `addDateParsing` callback that returns an Invalid Date (a luxon `DateTime` that failed to
/// parse, here a `new Date(NaN)`) gives the page an Invalid Date as `page.date`, as 11ty does: the
/// page still builds, a permalink function reads the date, and the page prints `Invalid Date`.
#[test]
fn add_date_parsing_invalid_date_becomes_page_date() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            (
                "eleventy.config.js",
                r#"module.exports = function (c) {
  c.addDateParsing(function (v) { return typeof v === "string" && v.startsWith("bad") ? new Date(NaN) : undefined; });
  return { dir: { input: "src" } };
};"#,
            ),
            (
                "src/src.11tydata.js",
                r#"module.exports = { permalink: (data) => (isNaN(data.page.date.getTime()) ? "Invalid/" + data.page.fileSlug + ".html" : data.page.fileSlug + "/index.html") };"#,
            ),
            (
                "src/a.njk",
                "---
date: bad 1
---
{{ page.date }}",
            ),
            (
                "src/b.njk",
                "---
date: 2019-01-01
---
{{ page.date.toISOString() }}",
            ),
            (
                "src/c.njk",
                "---
date: 2018-01-01
---
{% for p in collections.all %}{{ p.inputPath }}|{% endfor %}",
            ),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    let out = t.path().join("_site");
    let read = |p: &str| fs::read_to_string(out.join(p)).unwrap();
    assert_eq!(read("Invalid/a.html"), "Invalid Date");
    assert_eq!(read("b/index.html"), "2019-01-01T00:00:00.000Z");
    assert_eq!(read("c/index.html"), "./src/a.njk|./src/c.njk|./src/b.njk|");
}

/// An Invalid Date is a Date object everywhere: a Nunjucks method call reads `NaN`, Liquid's
/// `empty` and `size` treat it as they treat any Date, and a shortcode that returns it prints
/// `Invalid Date`.
#[test]
fn invalid_date_page_date_is_a_date_in_every_engine() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            (
                "eleventy.config.js",
                r#"module.exports = function (c) {
  c.addDateParsing(function (v) { return typeof v === "string" && v.startsWith("bad") ? new Date(NaN) : undefined; });
  return { dir: { input: "src" } };
};"#,
            ),
            (
                "src/src.11tydata.js",
                r#"module.exports = { permalink: (data) => data.page.fileSlug + "/index.html" };"#,
            ),
            (
                "src/a.njk",
                "---
date: bad 1
---
{{ page.date.getTime() }}|{{ page.date.getFullYear() }}",
            ),
            (
                "src/b.liquid",
                "---
date: bad 1
---
{% if page.date == empty %}empty{% else %}full{% endif %}|{{ page.date.size }}",
            ),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    let out = t.path().join("_site");
    let read = |p: &str| fs::read_to_string(out.join(p)).unwrap();
    assert_eq!(read("a/index.html"), "NaN|NaN");
    assert_eq!(read("b/index.html"), "empty|0");
}

/// With a `.11ty.js` template the order 11ty adds templates in is file-read timing; an Invalid Date
/// makes the date sort depend on that order, so a read of a sorted collection is refused.
#[test]
fn invalid_date_with_unknown_add_order_refuses_collection_reads() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            (
                "eleventy.config.js",
                r#"module.exports = function (c) {
  c.addDateParsing(function (v) { return typeof v === "string" && v.startsWith("bad") ? new Date(NaN) : undefined; });
  return { dir: { input: "src" } };
};"#,
            ),
            (
                "src/t.11ty.js",
                "module.exports = { data: { date: '2024-02-01' }, render: () => 'js' };\n",
            ),
            (
                "src/a.njk",
                "---
date: bad 1
---
A",
            ),
            (
                "src/c.njk",
                "---
date: 2018-01-01
---
{% for p in collections.all %}{{ p.inputPath }}|{% endfor %}",
            ),
        ],
        &[],
    );
    let out = text(&o);
    assert!(!o.status.success(), "{out}");
    assert!(out.contains("Invalid Date"), "{out}");
    assert!(!t.path().join("_site/c/index.html").exists(), "{out}");
}

/// `addDateParsing` together with `addPreprocessor`: the date callback sees `this.page` with the
/// `addPage` keys (`templateSyntax`, no `date` yet), and the preprocessor gets the page as the build
/// has it by then, `date` and `templateSyntax` included, so the page builds.
#[test]
fn add_date_parsing_with_a_preprocessor_builds() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            (
                "eleventy.config.js",
                r#"module.exports = function (c) {
  c.addPreprocessor("stamp", "*", function (data, content) { return data.page.date.toISOString() + " " + data.page.templateSyntax + " " + data.page.outputFileExtension; });
  c.addDateParsing(function (v) { return this.page.templateSyntax === "njk" && !("date" in this.page) ? new Date(Date.UTC(2001, 1, 3)) : undefined; });
  return { dir: { input: "src" } };
};"#,
            ),
            ("src/a.njk", "---\ndate: 2019-01-01\n---\nx"),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    let out = t.path().join("_site");
    assert_eq!(
        fs::read_to_string(out.join("a/index.html")).unwrap(),
        "2001-02-03T00:00:00.000Z njk html"
    );
}

/// Any unsupported method blocks unless it's known to leave the pages alone, not only a list of
/// known bad ones.
#[test]
fn an_unlisted_output_changing_method_blocks_the_build() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            (
                "eleventy.config.js",
                r#"const addHelpers = require("eleventy-helpers"); module.exports = function (c) { addHelpers(c); return { dir: { input: "src" } }; };"#,
            ),
            (
                "node_modules/eleventy-helpers/index.js",
                r#"module.exports = function (c) { c.addFilter("shout", s => s.toUpperCase()); c.setLibrary("liquid", {}); };"#,
            ),
            ("src/index.njk", r#"{{ "x" | shout }}"#),
        ],
        &[],
    );
    let s = text(&o);
    assert!(!o.status.success(), "{s}");
    assert!(s.contains("setLibrary"), "{s}");
    assert!(!t.path().join("_site/index.html").exists(), "{s}");
}

/// `addWatchTarget` only feeds 11ty's watcher, so a build neither warns nor changes output.
#[test]
fn add_watch_target_builds_without_a_warning() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            (
                "eleventy.config.js",
                r#"module.exports = function (c) { c.addFilter("shout", s => s.toUpperCase()); c.addWatchTarget("./x.css"); return { dir: { input: "src" } }; };"#,
            ),
            ("src/index.njk", r#"{{ "x" | shout }}"#),
        ],
        &[],
    );
    let s = text(&o);
    assert!(o.status.success(), "{s}");
    assert!(!s.contains("addWatchTarget"), "{s}");
    assert!(!s.contains("config-unsupported"), "{s}");
    assert!(t.path().join("_site/index.html").exists(), "{s}");
}

/// `setServerOptions` and `setServerPassthroughCopyBehavior` only configure the dev server,
/// so a build neither warns nor changes output.
#[test]
fn server_config_methods_build_without_a_warning() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            (
                "eleventy.config.js",
                r#"module.exports = function (c) { c.setServerPassthroughCopyBehavior("copy"); c.setServerOptions({ domDiff: false }); return { dir: { input: "src" } }; };"#,
            ),
            ("src/index.njk", "hi"),
        ],
        &[],
    );
    let s = text(&o);
    assert!(o.status.success(), "{s}");
    assert!(!s.contains("setServer"), "{s}");
    assert!(!s.contains("config-unsupported"), "{s}");
    assert!(t.path().join("_site/index.html").exists(), "{s}");
}

/// `setDataDeepMerge(true)` is 11ty 3's default, so it changes nothing; `false` does.
#[test]
fn set_data_deep_merge_true_builds_and_false_refuses() {
    if !has_node() {
        return;
    }
    let cfg = |arg: &str| {
        format!(
            "module.exports = function (eleventyConfig) {{\n  eleventyConfig.setDataDeepMerge({arg});\n  return {{ dir: {{ input: \".\", output: \"_site\" }} }};\n}};\n"
        )
    };
    let (t, o) = build_with(&[(".eleventy.js", &cfg("true")), ("a.md", "hi\n")], &[]);
    let s = text(&o);
    assert!(o.status.success(), "{s}");
    assert!(t.path().join("_site/a/index.html").exists(), "{s}");
    let (_t, o) = build_with(&[(".eleventy.js", &cfg("false")), ("a.md", "hi\n")], &[]);
    let s = text(&o);
    assert!(!o.status.success(), "{s}");
    assert!(s.contains("setDataDeepMerge"), "{s}");
}

/// A config that throws still gives doctor a report, with the error as the blocker.
#[test]
fn doctor_json_reports_a_config_that_throws() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        (
            "eleventy.config.js",
            "module.exports = function () { throw new Error(\"boom\"); };\n",
        ),
        ("index.md", "hi\n"),
    ]);
    let out = run(t.path(), "doctor", &["--json"]);
    let json: serde_json::Value = serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|e| panic!("not JSON ({e}): {}", text(&out)));
    assert_eq!(json["jsConfig"]["mode"], "node", "{json}");
    assert!(json.to_string().contains("boom"), "{json}");
    assert!(!json["groups"].as_array().unwrap().is_empty(), "{json}");
}

/// 11ty's IdAttributePlugin (no options) in the JS config builds natively: headings get ids,
/// and the plugin's `htmlTransformer` call doesn't refuse the page.
#[test]
fn the_id_attribute_plugin_in_the_js_config_runs_natively() {
    if !has_node() {
        return;
    }
    let plugin = "const POSTHTML_PLUGIN_NAME = \"11ty/eleventy/id-attribute\";\nfunction IdAttributePlugin(c, options = {}) {\n  const sel = \"[id],h1,h2,h3,h4,h5,h6\", checkDuplicates = 1;\n  c.htmlTransformer.addPosthtmlPlugin(\"html\", () => {}, { name: POSTHTML_PLUGIN_NAME });\n}\n";
    let t = site(&[
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        (
            "eleventy.config.js",
            &format!(
                "{plugin}module.exports = (c) => {{ c.addPlugin(IdAttributePlugin); return {{}}; }};\n"
            ),
        ),
        ("index.md", "## Hi there\n"),
    ]);
    let o = run(t.path(), "build", &[]);
    let s = text(&o);
    assert!(o.status.success(), "{s}");
    let html = fs::read_to_string(t.path().join("_site/index.html")).expect(&s);
    assert!(html.contains("<h2 id=\"hi-there\">Hi there</h2>"), "{html}");
}

const RENDER_PLUGIN: &str = "function eleventyRenderPlugin(c, options = {}) {\n  async function _renderStringShortcodeFn() {}\n  let opts = { tagName: \"renderTemplate\", tagNameFile: \"renderFile\" };\n  c.addNunjucksTag(opts.tagName, () => ({}));\n}\neleventyRenderPlugin.eleventyPackage = \"@11ty/eleventy/render-plugin\";\n";

/// 11ty's RenderPlugin (no options) in the JS config builds natively: `renderTemplate` renders
/// its body, and the plugin's own tag registrations aren't run.
#[test]
fn the_render_plugin_in_the_js_config_runs_natively() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        (
            "eleventy.config.js",
            &format!(
                "{RENDER_PLUGIN}module.exports = (c) => {{ c.addPlugin(eleventyRenderPlugin); return {{}}; }};\n"
            ),
        ),
        (
            "index.njk",
            "{% renderTemplate \"md\" %}\n*hi*\n{% endrenderTemplate %}",
        ),
    ]);
    let o = run(t.path(), "build", &[]);
    let s = text(&o);
    assert!(o.status.success(), "{s}");
    let html = fs::read_to_string(t.path().join("_site/index.html")).expect(&s);
    assert_eq!(html.trim(), "<p><em>hi</em></p>", "{s}");
}

/// 11ty 2's RenderPlugin adds no `renderContent` filter, so the config's own is the one there
/// is, wherever it is added.
#[test]
fn on_11ty_2_the_configs_render_content_filter_isnt_replaced_by_the_plugins() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        (
            "node_modules/@11ty/eleventy/package.json",
            r#"{"name":"@11ty/eleventy","version":"2.0.1","main":"index.js"}"#,
        ),
        ("node_modules/@11ty/eleventy/index.js", ""),
        (
            "eleventy.config.js",
            &format!(
                "{RENDER_PLUGIN}module.exports = (c) => {{ c.addFilter(\"renderContent\", (s) => `SYNC:${{s}}`); c.addPlugin(eleventyRenderPlugin); return {{}}; }};\n"
            ),
        ),
        ("l.liquid", "{{ \"*a*\" | renderContent: \"md\" }}"),
        ("n.njk", "{{ \"*a*\" | renderContent(\"md\") }}"),
    ]);
    let o = run(t.path(), "build", &[]);
    let s = text(&o);
    assert!(o.status.success(), "{s}");
    for page in ["_site/l/index.html", "_site/n/index.html"] {
        let html = fs::read_to_string(t.path().join(page)).expect(&s);
        assert_eq!(html.trim(), "SYNC:*a*", "{page}\n{s}");
    }
}

/// 11ty 3.1.8 keeps transforms in an object, so an integer-like name sorts ahead of the
/// `@11ty/eleventy/html-transformer` one (which adds heading ids): transform `0` sees the
/// page before the ids exist, a named one sees them.
#[test]
fn an_integer_named_transform_runs_before_the_html_transformer() {
    if !has_node() {
        return;
    }
    let plugin = "const POSTHTML_PLUGIN_NAME = \"11ty/eleventy/id-attribute\";\nfunction IdAttributePlugin(c, options = {}) {\n  const sel = \"[id],h1,h2,h3,h4,h5,h6\", checkDuplicates = 1;\n  c.htmlTransformer.addPosthtmlPlugin(\"html\", () => {}, { name: POSTHTML_PLUGIN_NAME });\n}\n";
    let config = format!(
        "{plugin}module.exports = (c) => {{\n  c.addPlugin(IdAttributePlugin);\n  c.addTransform(\"late\", (s) => s.replace(\"<h2 id=\\\"hi\\\">\", \"<h2 late>\"));\n  c.addTransform(\"0\", (s) => s.replace(\"<h2 id=\\\"hi\\\">\", \"<h2 early>\"));\n  return {{}};\n}};\n"
    );
    let t = site(&[
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        ("eleventy.config.js", &config),
        ("index.md", "## Hi\n"),
    ]);
    let o = run(t.path(), "build", &[]);
    let s = text(&o);
    assert!(o.status.success(), "{s}");
    let html = fs::read_to_string(t.path().join("_site/index.html")).expect(&s);
    assert!(html.contains("<h2 late>Hi</h2>"), "{html}");
}

// Expected from 11ty: a shortcode that returns a Date prints `Date#toString()` in the
// process's local zone, like a filter does.
#[test]
fn nunjucks_shortcode_date_return_prints_in_the_local_zone() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (c) {
  c.addShortcode("d", () => new Date(0));
  c.addPairedShortcode("pd", () => new Date(0));
  c.addFilter("fd", () => new Date(0));
  return { dir: { input: "src" } };
};
"#;
    let t = site(&[
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        ("eleventy.config.js", config),
        ("src/a.njk", "{% d %}|{% pd %}x{% endpd %}|{{ 1 | fd }}"),
    ]);
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .arg("build")
        .env_remove("BRRRTY_NODE")
        .env("TZ", "America/Chicago")
        .output()
        .expect("run brrrty");
    assert!(o.status.success(), "{}", text(&o));
    let one = "Wed Dec 31 1969 18:00:00 GMT-0600 (Central Standard Time)";
    assert_eq!(
        fs::read_to_string(t.path().join("_site/a/index.html")).unwrap(),
        format!("{one}|{one}|{one}")
    );
}

// `addPlugin` of `@11ty/eleventy-plugin-rss` / `-syntaxhighlight` at a version Brrrty's native
// plugin is byte-identical for uses the native one. The stub packages throw if their code runs.
const RSS_PKG: &str = "node_modules/@11ty/eleventy-plugin-rss";
const HL_PKG: &str = "node_modules/@11ty/eleventy-plugin-syntaxhighlight";

fn rss_stub(version: &str, body: &str) -> Vec<(String, String)> {
    vec![
        (
            format!("{RSS_PKG}/package.json"),
            format!(
                "{{\"name\":\"@11ty/eleventy-plugin-rss\",\"version\":\"{version}\",\"type\":\"module\",\"main\":\"index.js\"}}"
            ),
        ),
        (format!("{RSS_PKG}/index.js"), body.to_string()),
    ]
}

fn build_files(files: &[(String, String)], args: &[&str]) -> (tempfile::TempDir, Output) {
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    build_with(&refs, args)
}

const FEED_OPTIONS: &str = r#"{ type: "atom", outputPath: "/feed.xml", collection: { name: "posts", limit: 0 }, metadata: { title: "T", subtitle: "S", language: "en", base: "https://example.com/", author: { name: "A" } } }"#;

#[test]
fn add_plugin_of_the_rss_package_builds_the_native_feed() {
    if !has_node() {
        return;
    }
    let throws = "export const feedPlugin = () => { throw new Error('the package ran as JS'); };\nexport default () => { throw new Error('the package ran as JS'); };\n";
    let mut files = rss_stub("3.1.0", throws);
    files.push((
        "eleventy.config.mjs".into(),
        format!(
            "import {{ feedPlugin }} from \"@11ty/eleventy-plugin-rss\";\nexport default (c) => {{ c.addPlugin(feedPlugin, {FEED_OPTIONS}); }};\n"
        ),
    ));
    files.push((
        "p.md".into(),
        "---\ntags: posts\ntitle: Hi\ndate: 2024-01-02\n---\nbody".into(),
    ));
    let (t, o) = build_files(&files, &[]);
    let s = text(&o);
    assert!(o.status.success(), "{s}");
    let js = fs::read_to_string(t.path().join("_site/feed.xml")).expect(&s);

    // The same feed from the Rhai config.
    let rhai = site(&[
        (
            "brrrty.config.rhai",
            "config.add_plugin(\"rss\", #{ type: \"atom\", output_path: \"/feed.xml\", collection: #{ name: \"posts\", limit: 0 }, metadata: #{ title: \"T\", subtitle: \"S\", language: \"en\", base: \"https://example.com/\", author: #{ name: \"A\" } } });\n",
        ),
        (
            &format!("{RSS_PKG}/package.json"),
            "{\"name\":\"@11ty/eleventy-plugin-rss\",\"version\":\"3.1.0\"}",
        ),
        (
            "p.md",
            "---\ntags: posts\ntitle: Hi\ndate: 2024-01-02\n---\nbody",
        ),
    ]);
    let r = run(rhai.path(), "build", &[]);
    assert!(r.status.success(), "{}", text(&r));
    let native = fs::read_to_string(rhai.path().join("_site/feed.xml")).unwrap();
    assert_eq!(js, native);
}

const RSS2_OPTIONS: &str = r#"{ type: "rss", outputPath: "/feed.xml", collection: { name: "posts", limit: 0 }, metadata: { title: "T", subtitle: "S", language: "en", base: "https://example.com/", author: { name: "A" } } }"#;

fn rss2_files(tz_sensitive_page: &str) -> Vec<(String, String)> {
    let throws = "export const feedPlugin = () => { throw new Error('the package ran as JS'); };\nexport default () => { throw new Error('the package ran as JS'); };\n";
    let mut files = rss_stub("2.0.4", throws);
    files.push((
        "eleventy.config.mjs".into(),
        format!(
            "import {{ feedPlugin }} from \"@11ty/eleventy-plugin-rss\";\nexport default (c) => {{ c.addPlugin(feedPlugin, {RSS2_OPTIONS}); }};\n"
        ),
    ));
    files.push((
        "p.md".into(),
        "---\ntags: posts\ntitle: Hi\nsummary: Sum\ndate: 2024-01-02\n---\nbody".into(),
    ));
    files.push(("d.njk".into(), tz_sensitive_page.into()));
    files
}

fn build_in_zone(files: &[(String, String)], zone: &str) -> (tempfile::TempDir, Output) {
    let mut all = vec![("brrrty.config.rhai", "config.set_js_config(\"node\");\n")];
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    all.extend(refs);
    let t = site(&all);
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .arg("build")
        .env_remove("BRRRTY_NODE")
        .env("TZ", zone)
        .output()
        .expect("run brrrty");
    (t, o)
}

// Version 2.0.4 of the plugin: its feed template has no `script`, `summary` or icon, and
// `dateToRfc822` writes `GMT` for UTC.
#[test]
fn add_plugin_of_rss_2_writes_the_2x_feed_in_utc() {
    if !has_node() {
        return;
    }
    let files = rss2_files("{{ 1704153600000 | dateToRfc822 }}");
    let (t, o) = build_in_zone(&files, "UTC");
    let s = text(&o);
    assert!(o.status.success(), "{s}");
    let feed = fs::read_to_string(t.path().join("_site/feed.xml")).expect(&s);
    assert_eq!(
        feed,
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<rss version=\"2.0\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xml:base=\"https://example.com/\" xmlns:atom=\"http://www.w3.org/2005/Atom\">\n  <channel>\n    <title>T</title>\n    <link>https://example.com/</link>\n    <atom:link href=\"https://example.com/feed.xml\" rel=\"self\" type=\"application/rss+xml\" />\n    <description>S</description>\n    <language>en</language>\n    <item>\n      <title>Hi</title>\n      <link>https://example.com/p/</link>\n      <description>&lt;p&gt;body&lt;/p&gt;\n</description>\n      <pubDate>Tue, 02 Jan 2024 00:00:00 GMT</pubDate>\n      <dc:creator>A</dc:creator>\n      <guid>https://example.com/p/</guid>\n    </item>\n  </channel>\n</rss>"
    );
    // The filter in a page of the site is version 2's too.
    let page = fs::read_to_string(t.path().join("_site/d/index.html")).expect(&s);
    assert_eq!(page, "Tue, 02 Jan 2024 00:00:00 GMT");
}

#[test]
fn add_plugin_of_rss_2_atom_feed_has_no_summary_or_script_line() {
    if !has_node() {
        return;
    }
    let mut files = rss2_files("x");
    for (name, body) in files.iter_mut() {
        if name == "eleventy.config.mjs" {
            *body = body.replace("type: \"rss\"", "type: \"atom\", script: \"/s.js\"");
        }
    }
    let (t, o) = build_in_zone(&files, "UTC");
    let s = text(&o);
    assert!(o.status.success(), "{s}");
    let feed = fs::read_to_string(t.path().join("_site/feed.xml")).expect(&s);
    assert!(
        feed.contains("xml:lang=\"en\">\n  <title>T</title>"),
        "{feed}"
    );
    assert!(
        feed.contains("<id>https://example.com/p/</id>\n    <content type=\"html\">"),
        "{feed}"
    );
    assert!(
        !feed.contains("summary>") && !feed.contains("<script"),
        "{feed}"
    );
}

// ICU's US zone names start in 1970; before that Node prints `GMT-6`, written `GMT`.
// -315576000000 is 1960-01-01T12:00:00Z.
#[test]
fn add_plugin_of_rss_2_zone_word_follows_the_instant() {
    if !has_node() {
        return;
    }
    let files = rss2_files("{{ -315576000000 | dateToRfc822 }}");
    let (t, o) = build_in_zone(&files, "America/Chicago");
    let s = text(&o);
    assert!(o.status.success(), "{s}");
    let page = fs::read_to_string(t.path().join("_site/d/index.html")).expect(&s);
    assert_eq!(page, "Fri, 01 Jan 1960 06:00:00 GMT");
}

// Version 2.0.4 writes the zone's local wall time and its en-US short name (or `GMT` when
// that name is `GMT+1` and the like), the same on every machine. 1704153600000 is
// 2024-01-02T00:00:00Z.
#[test]
fn add_plugin_of_rss_2_writes_every_zone() {
    if !has_node() {
        return;
    }
    let files = rss2_files("{{ 1704153600000 | dateToRfc822 }}|{{ 1719921600000 | dateToRfc822 }}");
    for (zone, want) in [
        (
            "America/Chicago",
            "Mon, 01 Jan 2024 18:00:00 CST|Tue, 02 Jul 2024 07:00:00 CDT",
        ),
        (
            "America/Phoenix",
            "Mon, 01 Jan 2024 17:00:00 MST|Tue, 02 Jul 2024 05:00:00 MST",
        ),
        (
            "Pacific/Honolulu",
            "Mon, 01 Jan 2024 14:00:00 HST|Tue, 02 Jul 2024 02:00:00 HST",
        ),
        (
            "Europe/Berlin",
            "Tue, 02 Jan 2024 01:00:00 GMT|Tue, 02 Jul 2024 14:00:00 GMT",
        ),
    ] {
        let (t, o) = build_in_zone(&files, zone);
        let s = text(&o);
        assert!(o.status.success(), "{zone}: {s}");
        let page = fs::read_to_string(t.path().join("_site/d/index.html")).expect(&s);
        assert_eq!(page, want, "{zone}");
    }
    let (t, o) = build_in_zone(&files, "America/Chicago");
    let s = text(&o);
    let feed = fs::read_to_string(t.path().join("_site/feed.xml")).expect(&s);
    assert!(
        feed.contains("<pubDate>Mon, 01 Jan 2024 18:00:00 CST</pubDate>"),
        "{feed}"
    );
}

// 2.0.4 never reads `collection.sort`, so a value 3.x would refuse builds.
#[test]
fn add_plugin_of_rss_2_ignores_collection_sort() {
    if !has_node() {
        return;
    }
    let mut files = rss2_files("x");
    for (name, body) in files.iter_mut() {
        if name == "eleventy.config.mjs" {
            *body = body.replace("name: \"posts\"", "name: \"posts\", sort: \"date\"");
        }
    }
    let (t, o) = build_in_zone(&files, "UTC");
    let s = text(&o);
    assert!(o.status.success(), "{s}");
    assert!(t.path().join("_site/feed.xml").exists(), "{s}");
}

#[test]
fn add_plugin_of_the_rss_default_export_adds_the_filters_natively() {
    if !has_node() {
        return;
    }
    let throws = "export default () => { throw new Error('the package ran as JS'); };\n";
    let mut files = rss_stub("3.1.0", throws);
    files.push((
        "eleventy.config.mjs".into(),
        "import rss from \"@11ty/eleventy-plugin-rss\";\nexport default (c) => { c.addPlugin(rss); };\n".into(),
    ));
    files.push((
        "i.njk".into(),
        "{{ 'https://x.org/a/' | absoluteUrl('https://y.org') }}".into(),
    ));
    let (t, o) = build_files(&files, &[]);
    let s = text(&o);
    assert!(o.status.success(), "{s}");
    let html = fs::read_to_string(t.path().join("_site/i/index.html")).expect(&s);
    assert_eq!(html, "https://x.org/a/");
}

#[test]
fn an_untested_rss_version_runs_as_js_with_a_warning() {
    if !has_node() {
        return;
    }
    let body =
        "export const feedPlugin = (c) => { c.addFilter('fromPackage', () => 'ran as JS'); };\n";
    let mut files = rss_stub("2.0.0", body);
    files.push((
        "eleventy.config.mjs".into(),
        "import { feedPlugin } from \"@11ty/eleventy-plugin-rss\";\nexport default (c) => { c.addPlugin(feedPlugin, { type: \"atom\" }); };\n".into(),
    ));
    files.push(("i.njk".into(), "{{ 1 | fromPackage }}".into()));
    let (t, o) = build_files(&files, &[]);
    let s = text(&o);
    assert!(o.status.success(), "{s}");
    assert!(
        s.contains("version 2.0.0") && s.contains("eleventy-plugin-rss"),
        "{s}"
    );
    let html = fs::read_to_string(t.path().join("_site/i/index.html")).expect(&s);
    assert_eq!(html, "ran as JS");
}

#[test]
fn add_plugin_of_the_syntaxhighlight_package_highlights_natively() {
    if !has_node() {
        return;
    }
    let md = "```js\nlet a = 1;\n```\n";
    let files: Vec<(String, String)> = vec![
        (
            format!("{HL_PKG}/package.json"),
            "{\"name\":\"@11ty/eleventy-plugin-syntaxhighlight\",\"version\":\"5.0.2\",\"main\":\".eleventy.js\"}".into(),
        ),
        (
            format!("{HL_PKG}/.eleventy.js"),
            "module.exports = function () { throw new Error('the package ran as JS'); };\n".into(),
        ),
        (
            "eleventy.config.js".into(),
            "const hl = require(\"@11ty/eleventy-plugin-syntaxhighlight\");\nmodule.exports = (c) => { c.addPlugin(hl, { trim: false, preAttributes: { tabindex: 0 } }); };\n".into(),
        ),
        ("a.md".into(), md.into()),
    ];
    let (t, o) = build_files(&files, &[]);
    let s = text(&o);
    assert!(o.status.success(), "{s}");
    let js = fs::read_to_string(t.path().join("_site/a/index.html")).expect(&s);

    let rhai = site(&[
        (
            "brrrty.config.rhai",
            "config.add_plugin(\"syntaxhighlight\", #{ trim: false, pre_attributes: object(#{ tabindex: 0 }) });\n",
        ),
        ("a.md", md),
    ]);
    let r = run(rhai.path(), "build", &[]);
    assert!(r.status.success(), "{}", text(&r));
    let native = fs::read_to_string(rhai.path().join("_site/a/index.html")).unwrap();
    assert!(js.contains("language-js"), "{js}");
    assert_eq!(js, native);
}

fn hl_stub(body: &str) -> Vec<(String, String)> {
    vec![
        (
            format!("{HL_PKG}/package.json"),
            "{\"name\":\"@11ty/eleventy-plugin-syntaxhighlight\",\"version\":\"5.0.2\",\"main\":\".eleventy.js\"}".into(),
        ),
        (format!("{HL_PKG}/.eleventy.js"), body.to_string()),
    ]
}

#[test]
fn an_unknown_syntaxhighlight_option_runs_the_package_as_js_with_a_warning() {
    if !has_node() {
        return;
    }
    let mut files = hl_stub(
        "module.exports = function (c) { c.addFilter('fromPackage', () => 'ran as JS'); };\n",
    );
    files.push((
        "eleventy.config.js".into(),
        "const hl = require(\"@11ty/eleventy-plugin-syntaxhighlight\");\nmodule.exports = (c) => { c.addPlugin(hl, { lineSeparator: \"<br>\", bogus: 1 }); };\n".into(),
    ));
    files.push(("i.njk".into(), "{{ 1 | fromPackage }}".into()));
    let (t, o) = build_files(&files, &[]);
    let s = text(&o);
    assert!(o.status.success(), "{s}");
    assert!(s.contains("bogus"), "{s}");
    assert!(!s.contains("add_plugin("), "{s}");
    let html = fs::read_to_string(t.path().join("_site/i/index.html")).expect(&s);
    assert_eq!(html, "ran as JS");
}

#[test]
fn an_unknown_feed_option_runs_the_package_as_js_with_a_warning() {
    if !has_node() {
        return;
    }
    let body =
        "export const feedPlugin = (c) => { c.addFilter('fromPackage', () => 'ran as JS'); };\n";
    let mut files = rss_stub("3.1.0", body);
    files.push((
        "eleventy.config.mjs".into(),
        "import { feedPlugin } from \"@11ty/eleventy-plugin-rss\";\nexport default (c) => { c.addPlugin(feedPlugin, { type: \"atom\", bogus: 1 }); };\n".into(),
    ));
    files.push(("i.njk".into(), "{{ 1 | fromPackage }}".into()));
    let (t, o) = build_files(&files, &[]);
    let s = text(&o);
    assert!(o.status.success(), "{s}");
    assert!(s.contains("bogus"), "{s}");
    assert!(!s.contains("add_plugin("), "{s}");
    let html = fs::read_to_string(t.path().join("_site/i/index.html")).expect(&s);
    assert_eq!(html, "ran as JS");
}

#[test]
fn adding_the_syntaxhighlight_package_twice_is_not_a_config_error() {
    if !has_node() {
        return;
    }
    let mut files = hl_stub("module.exports = function () {};\n");
    files.push((
        "eleventy.config.js".into(),
        "const hl = require(\"@11ty/eleventy-plugin-syntaxhighlight\");\nmodule.exports = (c) => { c.addPlugin(hl); c.addPlugin(hl, { trim: false }); };\n".into(),
    ));
    files.push(("i.njk".into(), "ok".into()));
    let (t, o) = build_files(&files, &[]);
    let s = text(&o);
    assert!(o.status.success(), "{s}");
    assert!(!s.contains("called twice"), "{s}");
    assert_eq!(
        fs::read_to_string(t.path().join("_site/i/index.html")).expect(&s),
        "ok"
    );
}

/// What `brrrty init` writes (a Rhai `add_plugin`) and the JS config's own `addPlugin` of the
/// same package describe one call: the JS one, as 11ty reads it, is the one that counts.
#[test]
fn a_rhai_add_plugin_of_syntaxhighlight_and_the_js_one_are_not_a_config_error() {
    if !has_node() {
        return;
    }
    let md = "```js\nlet a = 1;\n```\n";
    let stub =
        hl_stub("module.exports = function () { throw new Error('the package ran as JS'); };\n");
    let build = |rhai: &str, js: &str| {
        let mut files: Vec<(&str, &str)> = vec![
            ("brrrty.config.rhai", rhai),
            ("eleventy.config.js", js),
            ("a.md", md),
        ];
        for (p, b) in &stub {
            files.push((p, b));
        }
        let t = site(&files);
        let o = run(t.path(), "build", &[]);
        let s = text(&o);
        assert!(o.status.success(), "{s}");
        assert!(!s.contains("called twice"), "{s}");
        fs::read_to_string(t.path().join("_site/a/index.html")).expect(&s)
    };
    let js = "const hl = require(\"@11ty/eleventy-plugin-syntaxhighlight\");\nmodule.exports = (c) => { c.addPlugin(hl); };\n";
    let both = build(
        "config.set_js_config(\"node\");\nconfig.add_plugin(\"syntaxhighlight\", #{ pre_attributes: object(#{ tabindex: 0 }) });\n",
        js,
    );
    let only_js = build("config.set_js_config(\"node\");\n", js);
    assert!(both.contains("language-js"), "{both}");
    assert_eq!(both, only_js);
}

#[test]
fn a_rhai_add_plugin_of_the_rss_feed_and_the_js_one_are_not_a_config_error() {
    if !has_node() {
        return;
    }
    let throws = "export const feedPlugin = () => { throw new Error('the package ran as JS'); };\nexport default () => { throw new Error('the package ran as JS'); };\n";
    let mut files = rss_stub("3.1.0", throws);
    files.push((
        "eleventy.config.mjs".into(),
        format!(
            "import {{ feedPlugin }} from \"@11ty/eleventy-plugin-rss\";\nexport default (c) => {{ c.addPlugin(feedPlugin, {FEED_OPTIONS}); }};\n"
        ),
    ));
    files.push((
        "p.md".into(),
        "---\ntags: posts\ntitle: Hi\ndate: 2024-01-02\n---\nbody".into(),
    ));
    files.push((
        "brrrty.config.rhai".into(),
        "config.set_js_config(\"node\");\nconfig.add_plugin(\"rss\", #{ type: \"atom\", output_path: \"/feed.xml\", collection: #{ name: \"posts\", limit: 0 }, metadata: #{ title: \"T\", subtitle: \"S\", language: \"en\", base: \"https://example.com/\", author: #{ name: \"A\" } } });\n".into(),
    ));
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let t = site(&refs);
    let o = run(t.path(), "build", &[]);
    let s = text(&o);
    assert!(o.status.success(), "{s}");
    assert!(!s.contains("Virtual template conflict"), "{s}");
    assert!(t.path().join("_site/feed.xml").is_file(), "{s}");
}

/// Builds a site whose JS config adds the same feed twice, with an optional Rhai file.
fn build_two_identical_js_feeds(rhai: Option<&str>) -> String {
    let throws = "export const feedPlugin = () => { throw new Error('the package ran as JS'); };\nexport default () => { throw new Error('the package ran as JS'); };\n";
    let mut files = rss_stub("3.1.0", throws);
    files.push((
        "eleventy.config.mjs".into(),
        format!(
            "import {{ feedPlugin }} from \"@11ty/eleventy-plugin-rss\";\nexport default (c) => {{ c.addPlugin(feedPlugin, {FEED_OPTIONS}); c.addPlugin(feedPlugin, {FEED_OPTIONS}); }};\n"
        ),
    ));
    files.push((
        "p.md".into(),
        "---\ntags: posts\ntitle: Hi\ndate: 2024-01-02\n---\nbody".into(),
    ));
    if let Some(r) = rhai {
        files.push(("brrrty.config.rhai".into(), r.into()));
    }
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let t = site(&refs);
    let o = run(t.path(), "build", &[]);
    text(&o)
}

#[test]
fn two_identical_js_feeds_are_a_virtual_template_conflict() {
    if !has_node() {
        return;
    }
    let s = build_two_identical_js_feeds(Some("config.set_js_config(\"node\");\n"));
    assert!(s.contains("Virtual template conflict"), "{s}");
}

#[test]
fn two_identical_js_feeds_after_a_rhai_ported_one_are_a_virtual_template_conflict() {
    if !has_node() {
        return;
    }
    let s = build_two_identical_js_feeds(Some(
        "config.set_js_config(\"node\");\nconfig.add_plugin(\"rss\", #{ type: \"atom\", output_path: \"/feed.xml\", collection: #{ name: \"posts\", limit: 0 }, metadata: #{ title: \"T\", subtitle: \"S\", language: \"en\", base: \"https://example.com/\", author: #{ name: \"A\" } } });\n",
    ));
    assert!(s.contains("Virtual template conflict"), "{s}");
}

#[test]
fn the_untested_rss_filters_warning_does_not_mention_virtual_templates() {
    if !has_node() {
        return;
    }
    let mut files = rss_stub(
        "2.0.0",
        "export default (c) => { c.addFilter('fromPackage', () => 'ran as JS'); };\n",
    );
    files.push((
        "eleventy.config.mjs".into(),
        "import rss from \"@11ty/eleventy-plugin-rss\";\nexport default (c) => { c.addPlugin(rss); };\n".into(),
    ));
    files.push(("i.njk".into(), "{{ 1 | fromPackage }}".into()));
    let (_t, o) = build_files(&files, &[]);
    let s = text(&o);
    assert!(o.status.success(), "{s}");
    assert!(s.contains("version 2.0.0"), "{s}");
    assert!(!s.contains("virtual templates"), "{s}");
}

#[test]
fn get_bundle_managers_is_keyed_by_the_added_bundle_names() {
    if !has_node() {
        return;
    }
    let cfg = r#"function plug(eleventyConfig) {
  eleventyConfig.addBundle("svg", { hoist: false });
  const managers = eleventyConfig.getBundleManagers();
  if (!managers["svg"]) throw new Error("missing");
  managers["svg"].addToPage("/", "<svg></svg>");
}
export default function (eleventyConfig) {
  eleventyConfig.addPlugin(plug);
}
"#;
    let t = site(&[
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        (".eleventy.js", cfg),
        ("package.json", "{\"type\":\"module\"}"),
        ("index.md", "# hi\n"),
    ]);
    let o = run(t.path(), "doctor", &[]);
    assert!(o.status.success(), "{}", text(&o));
    let s = text(&o);
    assert!(!s.contains("config-error"), "{s}");
    assert!(!s.contains("threw"), "{s}");
}

/// A stand-in for the `posthtml` package 11ty resolves: the tree is `[html]`, a plugin edits
/// it in place (or returns another), and `process` gives `{ html }`. The real package is
/// checked against 11ty on the corpus.
const STUB_POSTHTML: &[(&str, &str)] = &[
    (
        "node_modules/@11ty/eleventy/package.json",
        "{\"name\":\"@11ty/eleventy\",\"version\":\"3.1.8\",\"main\":\"index.js\"}",
    ),
    (
        "node_modules/@11ty/eleventy/index.js",
        "module.exports = {};\n",
    ),
    (
        "node_modules/posthtml/index.js",
        "module.exports = function posthtml() {\n  const plugins = [];\n  return {\n    use(p) { plugins.push(p); return this; },\n    async process(html, options) {\n      let tree = [html];\n      for (const p of plugins) { const r = await p(tree); if (Array.isArray(r)) tree = r; }\n      return { html: tree.join(\"\") };\n    },\n  };\n};\n",
    ),
];

fn with_stub<'a>(files: &[(&'a str, &'a str)]) -> Vec<(&'a str, &'a str)> {
    let mut all = STUB_POSTHTML.to_vec();
    all.extend_from_slice(files);
    all
}

/// A feed entry goes through the config's posthtml plugins too, with the entry's page.
#[test]
fn a_posthtml_plugin_from_the_config_runs_on_a_feed_entry() {
    if !has_node() {
        return;
    }
    let cfg = r#"module.exports = (c) => {
  c.htmlTransformer.addPosthtmlPlugin("html", function (ctx) {
    return function (tree) { tree[0] = tree[0] + "<!--" + ctx.url + "-->"; };
  });
  return {};
};
"#;
    let (t, o) = build_with(
        &with_stub(&[
            (
                "brrrty.config.rhai",
                "config.set_js_config(\"node\");\nconfig.add_plugin(\"rss\", #{ type: \"atom\", output_path: \"/feed.xml\", collection: #{ name: \"posts\" }, metadata: #{ title: \"T\", base: \"https://example.com/\" } });\n",
            ),
            ("eleventy.config.js", cfg),
            ("p.md", "---\ntags: posts\n---\nhi\n"),
        ]),
        &[],
    );
    let s = text(&o);
    let feed = fs::read_to_string(t.path().join("_site/feed.xml")).expect(&s);
    assert!(
        feed.contains("&lt;p&gt;hi&lt;/p&gt;\n&lt;!--/p/--&gt;"),
        "{feed}"
    );
}

/// A posthtml plugin the config registers runs in Node, on each page whose output
/// extension it names, with the page's context (`url`, `outputPath`, `page`).
#[test]
fn a_posthtml_plugin_from_the_config_runs_in_node() {
    if !has_node() {
        return;
    }
    let cfg = r#"module.exports = (c) => {
  c.htmlTransformer.addPosthtmlPlugin("html", function (ctx) {
    return function (tree) { tree[0] = tree[0] + "<!--" + ctx.url + "|" + ctx.outputPath + "|" + ctx.page.url + "|" + ctx.tag + "-->"; };
  }, { pluginOptions: { tag: "T" } });
  return {};
};
"#;
    let (t, o) = build_with(
        &with_stub(&[
            ("eleventy.config.js", cfg),
            ("index.md", "hi\n"),
            ("a.njk", "---\npermalink: a.txt\n---\nplain\n"),
        ]),
        &[],
    );
    let s = text(&o);
    assert!(o.status.success(), "{s}");
    let html = fs::read_to_string(t.path().join("_site/index.html")).expect(&s);
    assert_eq!(html, "<p>hi</p>\n<!--/|./_site/index.html|/|T-->", "{s}");
    // Not an `html` output: left alone.
    assert_eq!(
        fs::read_to_string(t.path().join("_site/a.txt")).unwrap(),
        "plain\n"
    );
}

/// 11ty runs every posthtml plugin in one pass, highest priority first, ties in the order added.
#[test]
fn posthtml_plugins_run_in_priority_order() {
    if !has_node() {
        return;
    }
    let cfg = r#"const add = (name, priority) => (c) => c.htmlTransformer.addPosthtmlPlugin("html", () => (tree) => { tree[0] += "[" + name + "]"; }, { priority });
module.exports = (c) => {
  add("low", -1)(c);
  add("a", 0)(c);
  add("high", 5)(c);
  add("b", 0)(c);
  return {};
};
"#;
    let (t, o) = build_with(
        &with_stub(&[("eleventy.config.js", cfg), ("index.md", "hi\n")]),
        &[],
    );
    let s = text(&o);
    assert!(o.status.success(), "{s}");
    let html = fs::read_to_string(t.path().join("_site/index.html")).expect(&s);
    assert_eq!(html, "<p>hi</p>\n[high][a][b][low]", "{s}");
}

/// A plugin that loads a native addon (eleventy-img does, through sharp) on its first call makes
/// the worker ask for the build to run again. The new worker has to hold the config's functions
/// too, with the numbers the pages' calls name them by.
#[test]
fn a_posthtml_plugin_still_runs_when_the_build_runs_again() {
    if !has_node() {
        return;
    }
    let cfg = r#"module.exports = (c) => {
  c.htmlTransformer.addPosthtmlPlugin("html", () => (tree) => {
    try { process.dlopen({ exports: {} }, "/nonexistent.node"); } catch (e) {}
    tree[0] += "<!--ran-->";
  });
  return {};
};
"#;
    let (t, o) = build_with(
        &with_stub(&[("eleventy.config.js", cfg), ("index.md", "hi\n")]),
        &[],
    );
    let s = text(&o);
    assert!(o.status.success(), "{s}");
    let html = fs::read_to_string(t.path().join("_site/index.html")).expect(&s);
    assert_eq!(html, "<p>hi</p>\n<!--ran-->", "{s}");
}

/// sharp's prebuilt addon only computes on the buffers and options it is handed, so loading it
/// doesn't make the worker run the whole build again (eleventy-img loads it on its first image,
/// and the rerun doubled the Node time of every image-heavy build).
#[test]
fn loading_sharps_addon_does_not_run_the_build_again() {
    if !has_node() {
        return;
    }
    let cfg = r#"'use strict';
module.exports = (c) => {
  c.addFilter("up", (s) => String(s).toUpperCase());
  c.htmlTransformer.addPosthtmlPlugin("html", () => (tree) => {
    try { process.dlopen({ exports: {} }, "/nonexistent/node_modules/@img/sharp-linux-x64/lib/sharp-linux-x64.node"); } catch (e) {}
    tree[0] += "<!--ran-->";
  });
  return {};
};
"#;
    // The stub as strict code, so the only thing that could send the build back is the addon.
    let strict_posthtml = format!("'use strict';\n{}", STUB_POSTHTML[2].1);
    let mut files: Vec<(&str, &str)> = STUB_POSTHTML[..2].to_vec();
    files.push(("node_modules/posthtml/index.js", &strict_posthtml));
    files.extend([
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        ("eleventy.config.js", cfg),
        ("index.njk", "{{ 'x' | up }}\n"),
    ]);
    let t = site(&files);
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .args(["build", "--no-order-check"])
        .env("BRRRTY_JS_TRACE", "1")
        .output()
        .expect("run brrrty");
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    let html = fs::read_to_string(t.path().join("_site/index.html")).expect(&out);
    assert!(html.contains("<!--ran-->"), "{html}");
    assert_eq!(out.matches("the data files loaded").count(), 1, "{out}");
}

/// The rerun trusts that loading the config again numbers its functions as the first load did.
/// A config that registers them in another order the second time would have pages call the wrong
/// function, so the build stops and says so.
#[test]
fn a_config_that_numbers_its_functions_differently_on_the_rerun_is_refused() {
    if !has_node() {
        return;
    }
    if node_version::older_than(
        22,
        15,
        "only a frozen build runs the calls again, and it takes module load hooks",
    ) {
        return;
    }
    let cfg = r#"const fs = require("fs");
module.exports = (c) => {
  const seen = __dirname + "/.seen";
  const second = fs.readFileSync(seen, "utf8") === "1";
  fs.writeFileSync(seen, "1");
  const fa = ["a", () => "A"], fb = ["b", () => "B"];
  for (const [n, f] of second ? [fb, fa] : [fa, fb]) c.addFilter(n, f);
  c.htmlTransformer.addPosthtmlPlugin("html", () => (tree) => {
    try { process.dlopen({ exports: {} }, "/nonexistent.node"); } catch (e) {}
  });
  return {};
};
"#;
    let t = site(&with_stub(&[
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        ("eleventy.config.js", cfg),
        // There before the build: a file the first run made would be away for the second.
        (".seen", "0"),
        ("_data/d.js", "module.exports = { x: 1 };\n"),
        ("index.njk", "{{ d.x }}{{ 'x' | a }}{{ 'x' | b }}"),
    ]));
    // A small site's build walks from the start, so nothing sends it back.
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .args(["build", "--no-order-check"])
        .env_remove("BRRRTY_NODE")
        .env("BRRRTY_JS_EXPORTS", "freeze")
        .output()
        .expect("run brrrty");
    let s = text(&o);
    assert!(!o.status.success(), "{s}");
    assert!(s.contains("different numbers"), "{s}");
}

/// `--output` and `--input` win over the config, and plugins read the winner from
/// `eleventyConfig.directories` as they register (eleventy-img writes its files there).
#[test]
fn the_flags_set_the_directories_plugins_see() {
    if !has_node() {
        return;
    }
    let cfg = r#"module.exports = (c) => {
  c.addGlobalData("dirs", c.directories.input + "|" + c.directories.output);
  return { dir: { input: "src", output: "out" } };
};
"#;
    let t = site(&[
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        ("eleventy.config.js", cfg),
        ("pages/index.njk", "{{ dirs }}"),
    ]);
    let o = run(
        t.path(),
        "build",
        &["--input", "pages", "--output", "/tmp/brrrty-flag-out-test"],
    );
    let s = text(&o);
    assert!(o.status.success(), "{s}");
    let got = fs::read_to_string("/tmp/brrrty-flag-out-test/index.html").expect(&s);
    let _ = fs::remove_dir_all("/tmp/brrrty-flag-out-test");
    assert_eq!(got, "./pages/|/tmp/brrrty-flag-out-test/", "{s}");
}

/// A plugin that throws stops the build at the page, naming the plugin's file and line.
#[test]
fn a_posthtml_plugin_that_throws_is_reported_at_the_page() {
    if !has_node() {
        return;
    }
    let cfg = "module.exports = (c) => {\n  c.htmlTransformer.addPosthtmlPlugin(\"html\", () => (tree) => {\n    throw new Error(\"no good\");\n  });\n  return {};\n};\n";
    let (_t, o) = build_with(
        &with_stub(&[("eleventy.config.js", cfg), ("index.md", "hi\n")]),
        &[],
    );
    let s = text(&o);
    assert!(!o.status.success(), "{s}");
    assert!(s.contains("index.md"), "{s}");
    assert!(s.contains("no good"), "{s}");
    assert!(s.contains("eleventy.config.js:3"), "{s}");
}

/// Native plugins (IdAttributePlugin) and Node ones run in priority order: a plugin added
/// after the native one at the same priority sees the heading ids (plugins added in the config
/// body come first, as in 11ty: they run before the queued `addPlugin` calls).
#[test]
fn a_node_plugin_after_a_native_one_sees_its_output() {
    if !has_node() {
        return;
    }
    let plugin = "const POSTHTML_PLUGIN_NAME = \"11ty/eleventy/id-attribute\";\nfunction IdAttributePlugin(c, options = {}) {\n  const sel = \"[id],h1,h2,h3,h4,h5,h6\", checkDuplicates = 1;\n  c.htmlTransformer.addPosthtmlPlugin(\"html\", () => {}, { name: POSTHTML_PLUGIN_NAME });\n}\n";
    let cfg = format!(
        "{plugin}module.exports = (c) => {{\n  c.addPlugin(IdAttributePlugin);\n  c.addPlugin((c) => c.htmlTransformer.addPosthtmlPlugin(\"html\", () => (tree) => {{ tree[0] = tree[0].replace(/id=\"([a-z-]+)\"/, \"data-seen=\\\"$1\\\"\"); }}));\n  return {{}};\n}};\n"
    );
    let (t, o) = build_with(
        &with_stub(&[("eleventy.config.js", &cfg), ("index.md", "## Hi there\n")]),
        &[],
    );
    let s = text(&o);
    assert!(o.status.success(), "{s}");
    let html = fs::read_to_string(t.path().join("_site/index.html")).expect(&s);
    assert!(
        html.contains("<h2 data-seen=\"hi-there\">Hi there</h2>"),
        "{html}"
    );
}

/// What a plugin writes into the output directory (as eleventy-img does) is build output:
/// the build waits for writes the plugin started, and a second build keeps the files.
#[test]
fn files_a_posthtml_plugin_writes_are_kept_as_build_output() {
    if !has_node() {
        return;
    }
    let cfg = r#"const fs = require("node:fs");
const path = require("node:path");
module.exports = (c) => {
  c.htmlTransformer.addPosthtmlPlugin("html", (ctx) => async (tree) => {
    const dir = path.join(path.dirname(ctx.outputPath), "img");
    fs.mkdirSync(dir, { recursive: true });
    await new Promise((r) => setTimeout(r, 20));
    await fs.promises.writeFile(path.join(dir, "awaited.txt"), "a");
    // Started and not awaited: the build still waits for it.
    setTimeout(() => fs.writeFileSync(path.join(dir, "late.txt"), "l"), 300);
  });
  return {};
};
"#;
    let (t, o) = build_with(
        &with_stub(&[("eleventy.config.js", cfg), ("index.md", "hi\n")]),
        &[],
    );
    let s = text(&o);
    assert!(o.status.success(), "{s}");
    let img = t.path().join("_site/img");
    assert_eq!(fs::read_to_string(img.join("awaited.txt")).expect(&s), "a");
    assert_eq!(fs::read_to_string(img.join("late.txt")).expect(&s), "l");
    let o = run(t.path(), "build", &[]);
    let s = text(&o);
    assert!(o.status.success(), "{s}");
    assert!(img.join("awaited.txt").exists(), "{s}");
    assert!(img.join("late.txt").exists(), "{s}");
}

// Expected from 11ty 3.1.8: src/Template.js `runPreprocessors` calls each preprocessor whose
// extensions match the input path (`*` is all) with `this = { inputPath }` and `(data, content)`
// in registration order, before the page renders. `false` skips the page (the others still
// run); a truthy return replaces the content; any other return keeps it. Changes to `data` stay.
const PREPROCESSOR_CONFIG: &str = r#"module.exports = function (eleventyConfig) {
  eleventyConfig.addPreprocessor("drafts", "*", (data, content) => {
    if (data.draft) {
      data.title = data.title + " (draft)";
      if (process.env.ELEVENTY_RUN_MODE === "build") return false;
    }
  });
  eleventyConfig.addPreprocessor("shout", "md,txt", function (data, content) {
    return content.toUpperCase() + "|" + this.inputPath;
  });
  return { dir: { input: "src" } };
};
"#;

const PREPROCESSOR_FILES: [(&str, &str); 6] = [
    ("eleventy.config.js", PREPROCESSOR_CONFIG),
    ("src/post.njk", "---\ntitle: Post\n---\n{{ title }}"),
    (
        "src/draft.njk",
        "---\ntitle: Wip\ndraft: true\ntags: post\n---\n{{ title }}",
    ),
    ("src/note.md", "---\ntitle: Note\n---\nhello"),
    ("src/list.njk", "{{ collections.post | length }}"),
    (
        "src/plain.njk",
        "---\ntitle: Plain\ndraft: true\ntags: post\n---\n{{ title }}",
    ),
];

#[test]
fn a_preprocessor_skips_a_page_and_changes_data_and_content() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(&PREPROCESSOR_FILES, &[]);
    assert!(o.status.success(), "{}", text(&o));
    let read = |p: &str| fs::read_to_string(t.path().join(p)).unwrap();
    assert_eq!(read("_site/post/index.html"), "Post");
    // Both draft pages are skipped in a build, and not in the collection.
    assert!(!t.path().join("_site/draft").exists());
    assert!(!t.path().join("_site/plain").exists());
    assert_eq!(read("_site/list/index.html"), "0");
    // A string return replaces the content, `this.inputPath` is the page's.
    assert_eq!(
        read("_site/note/index.html"),
        "<p>HELLO|./src/note.md</p>\n"
    );
}

#[test]
fn a_preprocessor_keeps_a_page_in_serve_with_the_data_it_changed() {
    if !has_node() {
        return;
    }
    let t = site(
        &[
            &[("brrrty.config.rhai", "config.set_js_config(\"node\");\n")][..],
            &PREPROCESSOR_FILES[..],
        ]
        .concat(),
    );
    let flags = brrrty::options::Flags {
        serve: true,
        ..Default::default()
    };
    let mut opts = brrrty::options::build_options(t.path(), &flags).expect("options");
    opts.run_mode = brrrty_core::RunMode::Serve;
    opts.write_to = Some(t.path().join("_serve"));
    let report = brrrty_core::build(&opts, &brrrty_markdown::MarkdownIt::new());
    assert!(!report.has_errors(), "{:?}", report.problems);
    let read = |p: &str| fs::read_to_string(t.path().join(p)).unwrap();
    assert_eq!(read("_serve/draft/index.html"), "Wip (draft)");
    assert_eq!(read("_serve/list/index.html"), "2");
}

// Expected from 11ty 3.1.8: `getData()` runs `addPage` before the preprocessors, so they read
// `data.page` with `inputPath`, `fileSlug`, `filePathStem`, `outputFileExtension`,
// `templateSyntax` and `date` (no `url` or `outputPath` yet).
#[test]
fn a_preprocessor_reads_the_page_keys_11ty_has_set_by_then() {
    if !has_node() {
        return;
    }
    let cfg = r#"module.exports = (c) => {
  c.addPreprocessor("pg", "njk", (data) => {
    if (data.page.fileSlug === "p") return false;
    data.title = [data.page.inputPath, data.page.filePathStem, data.page.outputFileExtension,
      data.page.templateSyntax, data.page.date instanceof Date, "url" in data.page].join("|");
  });
  return { dir: { input: "src" } };
};
"#;
    let (t, o) = build_with(
        &[
            ("eleventy.config.js", cfg),
            ("src/p.njk", "hello"),
            ("src/q.njk", "{{ title }}"),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert!(!t.path().join("_site/p").exists());
    assert_eq!(
        fs::read_to_string(t.path().join("_site/q/index.html")).unwrap(),
        "./src/q.njk|/q|html|njk|true|false"
    );
}

#[test]
fn a_preprocessor_writing_to_page_is_refused_with_its_cause() {
    if !has_node() {
        return;
    }
    let cfg = r#"module.exports = (c) => {
  c.addPreprocessor("mv", "njk", (data) => { data.page.fileSlug = "x"; });
  return { dir: { input: "src" } };
};
"#;
    let (_t, o) = build_with(&[("eleventy.config.js", cfg), ("src/q.njk", "q")], &[]);
    // The message is wrapped where the worker's path, in the temp folder, puts it.
    let s = text(&o).replace('│', " ");
    let unwrapped = s.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(unwrapped.contains("changes the data it is given"), "{s}");
}

#[test]
fn a_skipped_preprocessed_page_may_change_its_layout() {
    if !has_node() {
        return;
    }
    let cfg = r#"module.exports = (c) => {
  c.addPreprocessor("gone", "njk", (data) => { data.layout = "nope.njk"; return false; });
  return { dir: { input: "src" } };
};
"#;
    let (t, o) = build_with(&[("eleventy.config.js", cfg), ("src/q.njk", "q")], &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert!(!t.path().join("_site/q").exists());
}

#[test]
fn a_throwing_preprocessor_refuses_its_page_naming_the_preprocessor() {
    if !has_node() {
        return;
    }
    let cfg = r#"module.exports = (c) => {
  c.addPreprocessor("boom", "njk", (data) => { if (data.bad) throw new Error("nope"); });
  return { dir: { input: "src" } };
};
"#;
    let (t, o) = build_with(
        &[
            ("eleventy.config.js", cfg),
            ("src/ok.njk", "ok"),
            ("src/bad.njk", "---\nbad: true\n---\nx"),
        ],
        &[],
    );
    let s = text(&o);
    assert!(s.contains("boom") && s.contains("nope"), "{s}");
    assert!(!s.contains("not supported by Brrrty yet"), "{s}");
    assert_eq!(
        fs::read_to_string(t.path().join("_site/ok/index.html")).unwrap(),
        "ok"
    );
}

#[test]
fn a_nunjucks_async_filter_gets_a_callback() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
            (
                ".eleventy.js",
                r#"module.exports = function (eleventyConfig) {
  eleventyConfig.addNunjucksAsyncFilter("tagit", function (v, callback) {
    Promise.resolve().then(() => callback(null, v + "?t=1"));
  });
};
"#,
            ),
            ("index.njk", "{{ \"a.css\" | tagit }}"),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    let a = fs::read_to_string(t.path().join("_site/index.html")).unwrap();
    assert_eq!(a, "a.css?t=1");
}

#[test]
fn a_nunjucks_async_filter_callback_error_names_the_filter() {
    if !has_node() {
        return;
    }
    let (_t, o) = build_with(
        &[
            ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
            (
                ".eleventy.js",
                r#"module.exports = function (eleventyConfig) {
  eleventyConfig.addNunjucksAsyncFilter("tagit", function (v, callback) {
    Promise.resolve().then(() => callback(new Error("nope")));
  });
};
"#,
            ),
            ("index.njk", "{{ \"a.css\" | tagit }}"),
        ],
        &[],
    );
    let out = text(&o);
    assert!(!o.status.success(), "{out}");
    assert!(out.contains("tagit") && out.contains("nope"), "{out}");
    assert!(!out.contains("js-worker-failed"), "{out}");
}

#[test]
fn a_nunjucks_filter_with_the_async_flag_gets_a_callback() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
            (
                ".eleventy.js",
                r#"module.exports = function (eleventyConfig) {
  eleventyConfig.addNunjucksFilter("tagit", function (v, cb) {
    Promise.resolve().then(() => cb(null, v + "?t=1"));
  }, true);
};
"#,
            ),
            ("index.njk", "{{ \"a.css\" | tagit }}"),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    let a = fs::read_to_string(t.path().join("_site/index.html")).unwrap();
    assert_eq!(a, "a.css?t=1");
}

#[test]
fn an_async_function_filter_waits_for_a_delayed_callback() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
            (
                ".eleventy.js",
                r#"module.exports = function (eleventyConfig) {
  eleventyConfig.addNunjucksAsyncFilter("tagit", async function (v, cb) {
    setTimeout(() => cb(null, v + "!"), 20);
  });
};
"#,
            ),
            ("index.njk", "{{ \"a.css\" | tagit }}"),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    let a = fs::read_to_string(t.path().join("_site/index.html")).unwrap();
    assert_eq!(a, "a.css!");
}

#[test]
fn a_non_plain_config_return_loses_to_the_esm_export() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            ("package.json", "{\"type\":\"module\"}"),
            ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
            (
                "eleventy.config.js",
                r#"class Cfg { constructor() { this.dir = { input: "src" }; } }
export default function () { return new Cfg(); }
export const config = { templateFormats: ["md"] };
"#,
            ),
            ("src/a.md", "a"),
            ("b.md", "b"),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert!(t.path().join("_site/b/index.html").exists(), "{}", text(&o));
    assert!(t.path().join("_site/src/a/index.html").exists());
    assert!(!t.path().join("_site/a/index.html").exists());
}

/// A config function handed the whole `collections` object (11ty hands it
/// over as is): it reads one collection, lists the names, and gets the same
/// collection item object on every call.
#[test]
fn config_filters_are_handed_the_collections_object() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (eleventyConfig) {
  eleventyConfig.addFilter("names", (c) => Object.keys(c).sort().join(","));
  eleventyConfig.addFilter("count", (c, name) => c[name].length);
  eleventyConfig.addFilter("firstUrl", (list) => list[0].url);
  const seen = [];
  eleventyConfig.addFilter("same", (list) => { seen.push(list[0]); return seen.every((x) => x === seen[0]); });
  return { dir: { input: "src" } };
};
"#;
    let (t, o) = build_with(
        &[
            ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
            ("eleventy.config.js", config),
            ("src/p1.md", "---\ntags: post\n---\none\n"),
            ("src/p2.md", "---\ntags: post\n---\ntwo\n"),
            (
                "src/a.njk",
                "{{ collections | names }}|{{ collections | count('post') }}|{{ collections.post | firstUrl }}|{{ collections.post | same }}|{{ collections.post | same }}",
            ),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    let a = fs::read_to_string(t.path().join("_site/a/index.html")).unwrap();
    assert_eq!(a, "all,post|2|/p1/|true|true");
}

/// A config function that walks `collections.all` and reads each item's
/// `data` (what eleventy-navigation does): the items carry their data.
#[test]
fn config_filter_walks_collections_all_item_data() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (eleventyConfig) {
  eleventyConfig.addFilter("nav", (all) => all
    .filter((i) => i.data && i.data.eleventyNavigation)
    .map((i) => ({ key: i.data.eleventyNavigation.key, url: i.url, input: i.inputPath, out: i.outputPath, stem: i.filePathStem }))
    .sort((a, b) => a.key.localeCompare(b.key))
    .map((e) => `${e.key}=${e.url}=${e.input}=${e.out}=${e.stem}`)
    .join(";"));
  return { dir: { input: "src" } };
};
"#;
    let (t, o) = build_with(
        &[
            ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
            ("eleventy.config.js", config),
            (
                "src/b.md",
                "---\neleventyNavigation:\n  key: Beta\n---\nb\n",
            ),
            (
                "src/a.md",
                "---\neleventyNavigation:\n  key: Alpha\n---\na\n",
            ),
            ("src/c.md", "no nav\n"),
            ("src/nav.njk", "{{ collections.all | nav }}"),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    let a = fs::read_to_string(t.path().join("_site/nav/index.html")).unwrap();
    assert_eq!(
        a,
        "Alpha=/a/=./src/a.md=./_site/a/index.html=/a;Beta=/b/=./src/b.md=./_site/b/index.html=/b"
    );
}

/// Other item fields a config function may read from `collections.all`.
#[test]
fn config_filter_reads_more_collection_item_fields() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (eleventyConfig) {
  eleventyConfig.addFilter("probe", (all) => all.map((i) => [
    i.fileSlug, i.data.page.url, i.data.title, i.page.url, i.page.fileSlug,
    i.date instanceof Date, Object.keys(i.data).includes("collections"),
    typeof i.data.eleventyNavigation, i.groupNumber,
  ].join("|")).sort().join(";"));
  return { dir: { input: "src" } };
};
"#;
    let (t, o) = build_with(
        &[
            ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
            ("eleventy.config.js", config),
            ("src/a.md", "---\ntitle: A\n---\na\n"),
            ("src/nav.njk", "{{ collections.all | probe }}"),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    let a = fs::read_to_string(t.path().join("_site/nav/index.html")).unwrap();
    assert_eq!(
        a,
        "a|/a/|A|/a/|a|true|true|undefined|0;nav|/nav/||/nav/|nav|true|true|undefined|0"
    );
}

/// A config function returns what holds collection items (eleventy-navigation
/// returns entries that carry the item's `data` and `url`), and a template
/// walks it.
#[test]
fn config_filter_returns_entries_holding_collection_items() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (eleventyConfig) {
  eleventyConfig.addFilter("entries", (all) => all
    .filter((i) => i.data.eleventyNavigation)
    .map((i) => ({ key: i.data.eleventyNavigation.key, url: i.url, title: i.data.title, data: i.data, item: i }))
    .sort((a, b) => a.key.localeCompare(b.key)));
  return { dir: { input: "src" } };
};
"#;
    let (t, o) = build_with(
        &[
            ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
            ("eleventy.config.js", config),
            (
                "src/b.md",
                "---\ntitle: B\neleventyNavigation:\n  key: Beta\n---\nb\n",
            ),
            (
                "src/a.md",
                "---\ntitle: A\neleventyNavigation:\n  key: Alpha\n---\na\n",
            ),
            (
                "src/nav.njk",
                "{% for e in collections.all | entries %}<a href=\"{{ e.url }}\">{{ e.title }}/{{ e.data.title }}/{{ e.item.url }}/{{ e.data.page.url }}</a>{% endfor %}",
            ),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    let a = fs::read_to_string(t.path().join("_site/nav/index.html")).unwrap();
    assert_eq!(
        a,
        "<a href=\"/a/\">A/A//a///a/</a><a href=\"/b/\">B/B//b///b/</a>"
    );
}

/// The shape eleventy-navigation returns: copies of each item's
/// `eleventyNavigation` data plus its `page.url`, nested by `parent`.
#[test]
fn config_filter_returns_navigation_entries() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (eleventyConfig) {
  function find(nodes, key = "") {
    const pages = [];
    for (const entry of nodes) {
      if (entry.data && entry.data.eleventyNavigation) {
        const nav = entry.data.eleventyNavigation;
        if ((!key && !nav.parent) || nav.parent === key) {
          pages.push(Object.assign({}, nav, {
            pluginType: "eleventy-navigation",
            url: nav.url || entry.data.page.url,
            title: nav.title || nav.key,
          }, key ? { parentKey: key } : {}));
        }
      }
    }
    return pages.sort((a, b) => (a.order || 0) - (b.order || 0)).map((e) => {
      if (e.key) e.children = find(nodes, e.key);
      return e;
    });
  }
  eleventyConfig.addFilter("nav", (all) => find(all));
  return { dir: { input: "src" } };
};
"#;
    let (t, o) = build_with(
        &[
            ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
            ("eleventy.config.js", config),
            (
                "src/b.md",
                "---\neleventyNavigation:\n  key: Beta\n  parent: Alpha\n---\nb\n",
            ),
            (
                "src/a.md",
                "---\neleventyNavigation:\n  key: Alpha\n---\na\n",
            ),
            (
                "src/nav.njk",
                "{% for e in collections.all | nav %}{{ e.title }}{{ e.url }}{% for c in e.children %}[{{ c.title }}{{ c.url }}{{ c.parentKey }}]{% endfor %}{% endfor %}",
            ),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    let a = fs::read_to_string(t.path().join("_site/nav/index.html")).unwrap();
    assert_eq!(a, "Alpha/a/[Beta/b/Alpha]");
}

/// eleventy-navigation's entries hold the item's whole `data` (`{ data, ...nav }`),
/// including its `collections`, which a template may leave unread.
#[test]
fn config_filter_returns_entries_holding_item_data() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (eleventyConfig) {
  eleventyConfig.addFilter("nav", (all) => all
    .filter((i) => i.data && i.data.eleventyNavigation)
    .map((i) => Object.assign({ data: i.data }, i.data.eleventyNavigation, { url: i.data.page.url })));
  return { dir: { input: "src" } };
};
"#;
    let (t, o) = build_with(
        &[
            ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
            ("eleventy.config.js", config),
            (
                "src/a.md",
                "---\ntitle: Aa\neleventyNavigation:\n  key: Alpha\n---\na\n",
            ),
            (
                "src/nav.njk",
                "{% for e in collections.all | nav %}{{ e.key }}{{ e.url }}{{ e.data.title }}{{ e.data.page.url }}{% endfor %}",
            ),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    let a = fs::read_to_string(t.path().join("_site/nav/index.html")).unwrap();
    assert_eq!(a, "Alpha/a/Aa/a/");
}

/// A plugin installed from npm that builds navigation entries from
/// `collections.all` (the shape eleventy-navigation has) runs for real.
#[test]
fn installed_navigation_plugin_filter_gets_collection_items() {
    if !has_node() {
        return;
    }
    let plugin = r#"function find(nodes, key = "") {
  const out = [];
  for (const e of nodes) {
    const n = e.data && e.data.eleventyNavigation;
    if (n && ((!key && !n.parent) || n.parent === key)) {
      out.push(Object.assign({}, n, { pluginType: "eleventy-navigation", url: n.url || e.data.page.url, title: n.title || n.key }));
    }
  }
  return out.sort((a, b) => (a.order || 0) - (b.order || 0)).map((x) => { x.children = find(nodes, x.key); return x; });
}
module.exports = { configFunction(c) { c.addFilter("eleventyNavigation", (all) => find(all)); } };
"#;
    let (t, o) = build_with(
        &[
            (
                "eleventy.config.js",
                "const nav = require(\"@11ty/eleventy-navigation\");\nmodule.exports = (c) => { c.addPlugin(nav); return { dir: { input: \"src\" } }; };\n",
            ),
            (
                "node_modules/@11ty/eleventy-navigation/package.json",
                "{\"name\":\"@11ty/eleventy-navigation\",\"version\":\"0.0.0\",\"main\":\"index.js\"}",
            ),
            ("node_modules/@11ty/eleventy-navigation/index.js", plugin),
            ("src/a.md", "---\neleventyNavigation: {key: A}\n---\na\n"),
            (
                "src/b.md",
                "---\neleventyNavigation: {key: B, parent: A}\n---\nb\n",
            ),
            (
                "src/index.njk",
                "{% for e in collections.all | eleventyNavigation %}{{ e.key }}{% for c in e.children %}>{{ c.key }}{% endfor %}{% endfor %}",
            ),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    let a = fs::read_to_string(t.path().join("_site/index.html")).unwrap();
    assert_eq!(a, "A>B");
}

/// An entry that holds an item's `data` still refuses a template that reads
/// the item's `collections`, rather than printing a wrong value.
#[test]
fn reading_collections_of_returned_item_data_is_refused() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (eleventyConfig) {
  eleventyConfig.addFilter("firstData", (all) => ({ data: all[0].data }));
  return { dir: { input: "src" } };
};
"#;
    let (_t, o) = build_with(
        &[
            ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
            ("eleventy.config.js", config),
            ("src/a.md", "a\n"),
            (
                "src/nav.njk",
                "{% set e = collections.all | firstData %}{{ e.data.collections | length }}",
            ),
        ],
        &[],
    );
    assert!(!o.status.success(), "{}", text(&o));
    assert!(
        text(&o).contains("`data.collections` of a collection item"),
        "{}",
        text(&o)
    );
}

/// An item a config function returns is the collection's own item (it goes
/// back by id), so a template that reads its `templateContent` gets the
/// rendered content, as in 11ty.
#[test]
fn reading_template_content_of_returned_item_gives_its_content() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (eleventyConfig) {
  eleventyConfig.addFilter("first", (all) => ({ item: all[0] }));
  return { dir: { input: "src" } };
};
"#;
    let (t, o) = build_with(
        &[
            ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
            ("eleventy.config.js", config),
            ("src/a.md", "a\n"),
            (
                "src/nav.njk",
                "{% set e = collections.all | first %}[{{ e.item.templateContent | safe }}]",
            ),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    let nav = fs::read_to_string(t.path().join("_site/nav/index.html")).unwrap();
    assert_eq!(nav, "[<p>a</p>\n]");
}

/// A config function reads `templateContent` and `content` of collection
/// items whose pages rendered before the page that calls it, as 11ty does
/// (the content the page has without its layout). The page that reads it
/// waits for the items' pages, wherever it sorts.
#[test]
fn config_filter_reads_template_content_of_collection_items() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (eleventyConfig) {
  eleventyConfig.addFilter("contents", (list) => list.map((i) => i.templateContent).join("|"));
  eleventyConfig.addFilter("sizes", (list) => list.map((i) => i.content.length).join(","));
  eleventyConfig.addFilter("urls", (list) => list.map((i) => i.url).join(","));
  return { dir: { input: "src" } };
};
"#;
    let (t, o) = build_with(
        &[
            ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
            ("eleventy.config.js", config),
            ("src/p1.md", "---\ntags: post\n---\none\n"),
            ("src/p2.md", "---\ntags: post\n---\ntwo\n"),
            (
                "src/a.njk",
                "{{ collections.post | contents | safe }}#{{ collections.post | sizes }}",
            ),
            // Reads no content: builds as before, whatever order.
            ("src/b.njk", "{{ collections.post | urls }}"),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    let a = fs::read_to_string(t.path().join("_site/a/index.html")).unwrap();
    assert_eq!(a, "<p>one</p>\n|<p>two</p>\n#11,11");
    let b = fs::read_to_string(t.path().join("_site/b/index.html")).unwrap();
    assert_eq!(b, "/p1/,/p2/");
}

/// An item first handed to the worker under a config collection is reached
/// by a page through `collections.all`, another root: its content still
/// arrives, so the page builds.
#[test]
fn config_filter_reads_content_of_an_item_reached_through_a_second_root() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (eleventyConfig) {
  eleventyConfig.addCollection("mine", (api) => api.getAll());
  eleventyConfig.addFilter("contents", (list) => list.map((i) => i.templateContent).join("|"));
  return { dir: { input: "src" } };
};
"#;
    let (t, o) = build_with(
        &[
            ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
            ("eleventy.config.js", config),
            ("src/p1.md", "---\ntags: post\n---\none\n"),
            (
                "src/a.njk",
                "---\neleventyExcludeFromCollections: true\n---\n{{ collections.all | contents | safe }}",
            ),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    let a = fs::read_to_string(t.path().join("_site/a/index.html")).unwrap();
    assert_eq!(a, "<p>one</p>\n");
}

/// Two pages read item content through a function, each in its own request:
/// both build, whichever reply comes back first.
#[test]
fn two_pages_reading_template_content_through_a_function_both_build() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (eleventyConfig) {
  eleventyConfig.addFilter("contents", (list) => list.map((i) => i.templateContent).join("|"));
  return { dir: { input: "src" } };
};
"#;
    let (t, o) = build_with(
        &[
            ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
            ("eleventy.config.js", config),
            ("src/p1.md", "---\ntags: post\n---\none\n"),
            ("src/a.njk", "{{ collections.post | contents | safe }}"),
            ("src/b.njk", "{{ collections.post | contents | safe }}"),
            ("src/c.njk", "{{ collections.post | contents | safe }}"),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    for page in ["a", "b", "c"] {
        let got = fs::read_to_string(t.path().join(format!("_site/{page}/index.html"))).unwrap();
        assert_eq!(got, "<p>one</p>\n", "{page}");
    }
}

/// A function read from the layout of a page outside the collection builds
/// like the same read made by the template.
#[test]
fn config_function_reading_template_content_from_a_layout_builds() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (eleventyConfig) {
  eleventyConfig.addFilter("contents", (list) => list.map((i) => i.templateContent).join("|"));
  return { dir: { input: "src" } };
};
"#;
    let (t, o) = build_with(
        &[
            ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
            ("eleventy.config.js", config),
            ("src/p1.md", "---\ntags: post\n---\none\n"),
            (
                "src/_includes/base.njk",
                "{{ content | safe }}+{{ collections.post | contents | safe }}",
            ),
            ("src/index.md", "---\nlayout: base.njk\n---\nhome\n"),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    let got = fs::read_to_string(t.path().join("_site/index.html")).unwrap();
    assert_eq!(got, "<p>home</p>\n+<p>one</p>\n");
}

/// A page whose own content a config function reads through a collection
/// it is in is the circular read 11ty stops on: named, not a wrong value.
#[test]
fn config_filter_reading_own_template_content_is_refused() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (eleventyConfig) {
  eleventyConfig.addFilter("contents", (list) => list.map((i) => i.templateContent).join("|"));
  return { dir: { input: "src" } };
};
"#;
    let (t, o) = build_with(
        &[
            ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
            ("eleventy.config.js", config),
            (
                "src/p1.njk",
                "---\ntags: post\n---\n{{ collections.post | contents }}\n",
            ),
        ],
        &[],
    );
    assert!(!o.status.success(), "{}", text(&o));
    assert!(text(&o).contains("templateContent"), "{}", text(&o));
    assert!(!t.path().join("_site/p1/index.html").exists());
}

/// `BRRRTY_JS_TRACE` names, for each JS collection, the first items' input paths in the order
/// handed to the worker, so a collection order that differs from 11ty's can be read off a log.
#[test]
fn the_trace_lists_a_js_collections_first_items_in_hand_over_order() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (eleventyConfig) {
  eleventyConfig.addCollection("all2", (api) => api.getAll());
  return { dir: { input: "src" } };
};
"#;
    let t = site(&[
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        ("eleventy.config.js", config),
        ("src/p1.md", "---\ndate: 2020-01-01\n---\none\n"),
        ("src/p2.md", "---\ndate: 2021-01-01\n---\ntwo\n"),
    ]);
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .args(["build", "--no-order-check"])
        .env("BRRRTY_JS_TRACE", "1")
        .output()
        .expect("run brrrty");
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    let line = out
        .lines()
        .find(|l| l.contains("collection all2 items:"))
        .unwrap_or_else(|| panic!("no collection trace line in:\n{out}"));
    let (a, b) = (line.find("p1.md"), line.find("p2.md"));
    assert!(a.is_some() && b.is_some() && a < b, "{line}");
}

/// `addCollection` in a JS config: the function gets 11ty's collection API
/// over the pages added so far, and its result is `collections.<name>`.
#[test]
fn js_add_collection_runs_with_the_collection_api() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (eleventyConfig) {
  eleventyConfig.addCollection("newest", (api) => api.getFilteredByTag("post").reverse().slice(0, 2));
  eleventyConfig.addCollection("both", (api) => api.getFilteredByTags("post", "pinned"));
  eleventyConfig.addCollection("count", (api) => [api.getAll().length, api.getAllSorted().length]);
  return { dir: { input: "src" } };
};
"#;
    let (t, o) = build_with(
        &[
            ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
            ("eleventy.config.js", config),
            (
                "src/p1.md",
                "---\ntags: post\ndate: 2020-01-01\ntitle: One\n---\none\n",
            ),
            (
                "src/p2.md",
                "---\ntags: [post, pinned]\ndate: 2021-01-01\ntitle: Two\n---\ntwo\n",
            ),
            (
                "src/p3.md",
                "---\ntags: post\ndate: 2022-01-01\ntitle: Three\n---\nthree\n",
            ),
            (
                "src/a.njk",
                "{% for p in collections.newest %}{{ p.data.title }},{% endfor %}|{% for p in collections.both %}{{ p.data.title }},{% endfor %}|{{ collections.count | join('/') }}",
            ),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    let a = fs::read_to_string(t.path().join("_site/a/index.html")).unwrap();
    assert_eq!(a, "Three,Two,|Two,|4/4");
}

/// A JS `addCollection` that throws, or asks for what Brrrty can't give yet,
/// stops the pages that read it with a named reason.
#[test]
fn js_add_collection_failures_are_named() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (eleventyConfig) {
  eleventyConfig.addCollection("boom", (api) => { throw new Error("no luck"); });
  eleventyConfig.addCollection("globbed", (api) => api.getFilteredByGlob("src/[ab].md"));
  return { dir: { input: "src" } };
};
"#;
    let (_t, o) = build_with(
        &[
            ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
            ("eleventy.config.js", config),
            ("src/p1.md", "---\ntags: post\n---\none\n"),
            ("src/a.njk", "{{ collections.boom | length }}"),
            ("src/b.njk", "{{ collections.globbed | length }}"),
        ],
        &[],
    );
    let out = text(&o);
    assert!(!o.status.success(), "{out}");
    assert!(
        out.contains("collection `boom` failed") && out.contains("no luck"),
        "{out}"
    );
    assert!(
        out.contains("the glob `src/[ab].md`") && out.contains("doesn't support"),
        "{out}"
    );
}

/// A filter that errors on a failed collection (`join` on what is not an
/// array) still gets the named "which failed" refusal, not its TypeError.
#[test]
fn js_failed_collection_read_by_join_is_named() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (eleventyConfig) {
  eleventyConfig.addCollection("boom", (api) => { throw new Error("no luck"); });
  return { dir: { input: "src" } };
};
"#;
    let (_t, o) = build_with(
        &[
            ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
            ("eleventy.config.js", config),
            ("src/a.njk", "{{ collections.boom | join }}"),
        ],
        &[],
    );
    let out = text(&o);
    assert!(!o.status.success(), "{out}");
    assert!(
        out.contains("this page reads `collections.boom`, which failed"),
        "{out}"
    );
    assert!(!out.contains("TypeError"), "{out}");
}

/// `getFilteredByGlob` in a JS `addCollection`: globs are read from the
/// project root, case-insensitively, a string or an array, in `getAllSorted`
/// order (11ty 3.1.8, picomatch).
#[test]
fn js_add_collection_get_filtered_by_glob() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (eleventyConfig) {
  const t = (items) => items.map((i) => i.data.title).join(",");
  eleventyConfig.addCollection("probe", (api) => [
    t(api.getFilteredByGlob("./src/posts/**/*.md")),
    t(api.getFilteredByGlob("src/posts/*.md")),
    t(api.getFilteredByGlob("posts/**/*.md")),
    t(api.getFilteredByGlob("./SRC/Posts/*/*.MD")),
    t(api.getFilteredByGlob(["src/extra.md", "./src/posts/2024/*.md"])),
  ].map((s) => ({ data: { title: s } })));
  return { dir: { input: "src" } };
};
"#;
    let (t, o) = build_with(
        &[
            ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
            ("eleventy.config.js", config),
            (
                "src/posts/a.md",
                "---\ndate: 2022-01-01\ntitle: A\n---\na\n",
            ),
            (
                "src/posts/2024/b.md",
                "---\ndate: 2020-01-01\ntitle: B\n---\nb\n",
            ),
            ("src/extra.md", "---\ndate: 2021-01-01\ntitle: X\n---\nx\n"),
            (
                "src/x.njk",
                "{% for p in collections.probe %}[{{ p.data.title }}]{% endfor %}",
            ),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    let x = fs::read_to_string(t.path().join("_site/x/index.html")).unwrap();
    assert!(x.starts_with("[B,A][A][][B][B,X]"), "{x}");
}

/// `getFilteredByGlobs` gets its own named error (not the wrong method's name).
#[test]
fn js_add_collection_unsupported_calls_name_themselves() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (eleventyConfig) {
  eleventyConfig.addCollection("globs", (api) => api.getFilteredByGlobs("src/*.md", "x/*.md"));
  return { dir: { input: "src" } };
};
"#;
    let (_t, o) = build_with(
        &[
            ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
            ("eleventy.config.js", config),
            ("src/a.njk", "{{ collections.globs | length }}"),
        ],
        &[],
    );
    let out = text(&o);
    assert!(!o.status.success(), "{out}");
    assert!(
        out.contains("getFilteredByGlobs is not supported by Brrrty yet"),
        "{out}"
    );
}

/// `getSortedByDate` sorts by date alone: pages with the same date stay in the
/// order 11ty added them (unlike `getAllSorted`, which then sorts by input path).
#[test]
fn js_add_collection_get_sorted_by_date() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (eleventyConfig) {
  eleventyConfig.addCollection("bydate", (api) => api.getSortedByDate());
  return { dir: { input: "src" } };
};
"#;
    let (t, o) = build_with(
        &[
            ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
            ("eleventy.config.js", config),
            ("src/a.md", "---\ndate: 2022-01-01\ntitle: A\n---\na\n"),
            ("src/b.md", "---\ndate: 2020-01-01\ntitle: B\n---\nb\n"),
            ("src/c.md", "---\ndate: 2021-01-01\ntitle: C\n---\nc\n"),
            (
                "src/x.njk",
                "{% for p in collections.bydate %}{{ p.data.title }},{% endfor %}",
            ),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    let x = fs::read_to_string(t.path().join("_site/x/index.html")).unwrap();
    assert!(x.starts_with("B,C,A,"), "{x}");
}

/// When 11ty's add order is unknown (a `.11ty.js` template), `getSortedByDate`
/// still works if no two pages share a date, and refuses when two do.
#[test]
fn js_add_collection_get_sorted_by_date_unordered() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (eleventyConfig) {
  eleventyConfig.addCollection("bydate", (api) => api.getSortedByDate());
  return { dir: { input: "src" } };
};
"#;
    let page = "module.exports = { data: { permalink: \"t/\", date: \"2019-01-01\" }, render() { return \"t\"; } };\n";
    let run = |second: &str| {
        build_with(
            &[
                ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
                ("eleventy.config.js", config),
                ("src/t.11ty.js", page),
                ("src/a.md", "---\ndate: 2022-01-01\ntitle: A\n---\na\n"),
                (
                    "src/b.md",
                    &format!("---\ndate: {second}\ntitle: B\n---\nb\n"),
                ),
                (
                    "src/x.njk",
                    "---\ndate: 2018-01-01\n---\n{% for p in collections.bydate %}{{ p.data.title }},{% endfor %}",
                ),
            ],
            &[],
        )
    };
    let (t, o) = run("2020-01-01");
    let x = fs::read_to_string(t.path().join("_site/x/index.html"));
    assert!(
        x.as_deref().is_ok_and(|x| x.contains("B,A,")),
        "{x:?} {}",
        text(&o)
    );
    let (_t, o) = run("2022-01-01");
    let out = text(&o);
    assert!(
        out.contains("getSortedByDate() keeps pages with the same date"),
        "{out}"
    );
}

/// Pages of one paginated template that share a date don't depend on file-read
/// timing (11ty adds them together): `getSortedByDate` keeps them in page
/// order even when a `.11ty.js` template makes the add order unknown.
#[test]
fn js_add_collection_get_sorted_by_date_ties_within_a_template() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (eleventyConfig) {
  eleventyConfig.addCollection("bydate", (api) => api.getSortedByDate());
  return { dir: { input: "src" } };
};
"#;
    let page = "module.exports = { data: { permalink: \"t/\", date: \"2017-01-01\" }, render() { return \"t\"; } };\n";
    let (t, o) = build_with(
        &[
            ("eleventy.config.js", config),
            ("src/t.11ty.js", page),
            (
                "src/p.md",
                "---\nitems: [1, 2]\npagination:\n  data: items\n  size: 1\n  addAllPagesToCollections: true\npermalink: \"p/{{ pagination.pageNumber }}/\"\ndate: 2019-01-01\n---\np\n",
            ),
            (
                "src/x.njk",
                "---\ndate: 2018-01-01\n---\n{% for p in collections.bydate %}{{ p.url }},{% endfor %}",
            ),
        ],
        &[],
    );
    let x = fs::read_to_string(t.path().join("_site/x/index.html"));
    assert!(
        x.as_deref()
            .is_ok_and(|x| x.contains("/t/,/x/,/p/0/,/p/1/,")),
        "{x:?} {}",
        text(&o)
    );
}

/// A refusal inside an `addCollection` callback names the user's callback in
/// `eleventy.config.js` (not the worker's wrapper), is not a determinism
/// failure, and the pages that don't read the collection are still written.
#[test]
fn js_add_collection_refusal_names_the_callback() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (c) {
  c.addCollection("x", (api) => api.getAll().map((i) => Object.keys(i.data.collections).length));
  c.addCollection("mut", (api) => { api.getAll().forEach((i) => { i.data.m = 1; }); return []; });
  return { dir: { input: "src" } };
};
"#;
    let (t, o) = build_with(
        &[
            ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
            ("eleventy.config.js", config),
            ("src/p1.md", "---\ntags: post\n---\none\n"),
            ("src/a.njk", "{{ collections.x | dump }}"),
            ("src/b.njk", "{{ collections.mut | dump }}"),
            ("src/c.njk", "plain"),
        ],
        &[],
    );
    let out = text(&o);
    assert!(out.contains("eleventy.config.js"), "{out}");
    assert!(!out.contains("brrrty-worker"), "{out}");
    assert!(!out.contains("js-data-impure"), "{out}");
    assert!(t.path().join("_site/c/index.html").exists(), "{out}");
}

/// A collection item is one JS object across calls, as in 11ty: a filter
/// that keys a cache on the item (a `WeakMap`, as plugins do) sees the same
/// item again.
#[test]
fn js_collection_item_is_the_same_object_across_calls() {
    if !has_node() {
        return;
    }
    let config = r#"const seen = new WeakMap();
module.exports = function (eleventyConfig) {
  eleventyConfig.addFilter("mark", (item) => {
    if (seen.has(item)) return "again";
    seen.set(item, true);
    return "first";
  });
  eleventyConfig.addFilter("same", (a, b) => a === b);
  return { dir: { input: "src" } };
};
"#;
    let (t, o) = build_with(
        &[
            ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
            ("eleventy.config.js", config),
            ("src/p1.md", "---\ntags: post\ndate: 2020-01-01\n---\none\n"),
            (
                "src/a.njk",
                "{{ collections.post[0] | mark }},{{ collections.post[0] | mark }},{{ collections.post[0] | same(collections.post[0]) }},{{ collections.post[0] | same(collections.all[0]) }}",
            ),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    let a = fs::read_to_string(t.path().join("_site/a/index.html")).unwrap();
    assert_eq!(a, "first,again,true,true");
}

/// A function that returns collection items gives back the items Brrrty
/// handed it, by id: it does not write each item's whole merged data out
/// again. Items carry the site's global data, so a filter that returns the
/// whole collection used to write it once per item, and a site with
/// thousands of pages ran the build out of memory (#199).
#[test]
fn js_returning_collection_items_does_not_resend_their_data() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (eleventyConfig) {
  eleventyConfig.addGlobalData("big", "x".repeat(100000));
  eleventyConfig.addFilter("keep", (items) => items.filter(() => true));
  return { dir: { input: "src" } };
};
"#;
    let mut files = vec![
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        ("eleventy.config.js", config),
        (
            "src/a.njk",
            "{% for i in collections.all | keep %}{{ i.url }}{% endfor %}",
        ),
    ];
    let names: Vec<String> = (0..40).map(|n| format!("src/p{n}.md")).collect();
    for n in &names {
        files.push((n, "---\ntags: post\n---\nx\n"));
    }
    let t = site(&files);
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .arg("build")
        .env_remove("BRRRTY_NODE")
        .env("BRRRTY_JS_TRACE", "1")
        .output()
        .expect("run brrrty");
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    let a = fs::read_to_string(t.path().join("_site/a/index.html")).unwrap();
    assert!(a.contains("/p0/") && a.contains("/p39/"), "{a}");
    let mb: f64 = out
        .lines()
        .filter_map(|l| {
            l.split(" MB of replies")
                .next()?
                .rsplit(' ')
                .next()?
                .parse::<f64>()
                .ok()
        })
        .fold(0.0, f64::max);
    assert!(mb < 1.0, "replies were {mb} MB:\n{out}");
}

// Expected from 11ty 3.1.8: `runPreprocessors` also runs on a `.11ty.js` template, with its
// data (`data()` merged in); `false` skips the page, data it sets is what `render` reads, and
// any other return leaves the page alone.
#[test]
fn a_preprocessor_runs_on_a_javascript_template() {
    if !has_node() {
        return;
    }
    let cfg = r#"module.exports = (c) => {
  c.addPreprocessor("drafts", "*", (data, content) => {
    if (data.draft) return false;
    if (data.retitle) data.title = "set by preprocessor";
  });
  return { dir: { input: "src" } };
};
"#;
    let page = |data: &str| {
        format!(
            "module.exports = {{ data() {{ return {{ {data} }}; }}, render(data) {{ return `<p>${{data.title}}</p>`; }} }};\n"
        )
    };
    let (t, o) = build_with(
        &[
            ("eleventy.config.js", cfg),
            ("package.json", "{\"type\":\"commonjs\"}"),
            ("src/p.11ty.js", &page("title: \"x\"")),
            ("src/d.11ty.js", &page("title: \"x\", draft: true")),
            ("src/r.11ty.js", &page("title: \"x\", retitle: true")),
            ("src/q.md", "hi"),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    let read = |p: &str| fs::read_to_string(t.path().join(p)).unwrap();
    assert_eq!(read("_site/p/index.html"), "<p>x</p>");
    assert_eq!(read("_site/r/index.html"), "<p>set by preprocessor</p>");
    assert!(!t.path().join("_site/d").exists());
    assert_eq!(read("_site/q/index.html"), "<p>hi</p>\n");
}

// 11ty 3.1.8 renders a string a preprocessor returns for a `.11ty.js` template as its whole
// output (see the `js-preprocess-js-templates` fixture); an object or function it returns
// would be taken as a new template instance, which Brrrty doesn't model: it refuses, loudly,
// instead of ignoring the replacement.
#[test]
fn a_preprocessor_replacing_a_javascript_template_with_an_object_is_refused() {
    if !has_node() {
        return;
    }
    let cfg = r#"module.exports = (c) => {
  c.addPreprocessor("swap", "*", () => ({ render: () => "other" }));
  return { dir: { input: "src" } };
};
"#;
    let (_t, o) = build_with(
        &[
            ("eleventy.config.js", cfg),
            ("package.json", "{\"type\":\"commonjs\"}"),
            (
                "src/p.11ty.js",
                "module.exports = { render() { return \"<p>x</p>\"; } };\n",
            ),
        ],
        &[],
    );
    let out = text(&o);
    assert!(!o.status.success(), "{out}");
    assert!(
        out.contains(
            "the preprocessor `swap` replaced this JavaScript template's content with an object"
        ),
        "{out}"
    );
}

const ALIAS_FILES: [(&str, &str); 3] = [
    (
        ".eleventy.js",
        "module.exports = function (eleventyConfig) {\n  eleventyConfig.addLayoutAlias(\"post\", \"layouts/post.njk\");\n  return { dir: { input: \".\", output: \"_site\" } };\n};\n",
    ),
    (
        "_includes/layouts/post.njk",
        "<main>{{ content | safe }}</main>",
    ),
    ("a.md", "---\nlayout: post\n---\nhi\n"),
];

#[test]
fn add_layout_alias_is_applied() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(&ALIAS_FILES, &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert!(!text(&o).contains("addLayoutAlias"), "{}", text(&o));
    let page = fs::read_to_string(t.path().join("_site/a/index.html")).unwrap();
    assert!(page.contains("<main>") && page.contains("hi"), "{page}");
}

#[test]
fn rhai_layout_alias_wins_over_the_js_config() {
    if !has_node() {
        return;
    }
    let mut files = ALIAS_FILES.to_vec();
    files.push((
        "_includes/other.njk",
        "<section>{{ content | safe }}</section>",
    ));
    files.push((
        "brrrty.config.rhai",
        "config.set_js_config(\"node\");\nconfig.add_layout_alias(\"post\", \"other.njk\");\n",
    ));
    let t = site(&files);
    let o = run(t.path(), "build", &[]);
    assert!(o.status.success(), "{}", text(&o));
    let page = fs::read_to_string(t.path().join("_site/a/index.html")).unwrap();
    assert!(page.contains("<section>"), "{page}");
}

const CHAIN_CFG: &str = r#"module.exports = (c) => {
  c.addFilter("mk", () => [3, 1, 2]);
  c.addFilter("same", (x) => x);
  c.addFilter("sortIt", (a) => a.sort());
  c.addFilter("join2", (a) => a.join(","));
  return { dir: { input: "src" } };
};
"#;

// Expected from 11ty 3.1.8: a list one filter returned is the next filter's own to sort.
#[test]
fn a_filter_sorts_in_place_the_list_the_filter_before_it_returned() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            ("eleventy.config.js", CHAIN_CFG),
            ("src/p.njk", "{{ 0 | mk | sortIt | join2 }}"),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/p/index.html")).unwrap(),
        "1,2,3"
    );
}

// What a filter sorts must be nobody else's: page data, a list a filter handed back
// unchanged, and a value kept in a variable are still refused.
#[test]
fn an_in_place_sort_of_anything_else_is_still_refused() {
    if !has_node() {
        return;
    }
    for (name, tpl, data) in [
        ("data", "{{ list | sortIt | join2 }}", true),
        ("passed on", "{{ list | same | sortIt | join2 }}", true),
        (
            "variable",
            "{% set x = 0 | mk %}{{ x | sortIt | join2 }}{{ x | join2 }}",
            false,
        ),
    ] {
        let mut files = vec![("eleventy.config.js", CHAIN_CFG), ("src/p.njk", tpl)];
        if data {
            files.push(("src/_data/list.js", "module.exports = [3, 1, 2];\n"));
        }
        let (t, o) = build_with(&files, &[]);
        let out = text(&o);
        assert_eq!(o.status.code(), Some(1), "{name}: {out}");
        assert!(
            out.contains("changes the data it is given"),
            "{name}: {out}"
        );
        assert!(!t.path().join("_site/p/index.html").exists(), "{name}");
    }
}

// The refusal for a filter that sorts its argument in place says how to fix it.
#[test]
fn an_in_place_sort_refusal_names_sorting_a_copy() {
    if !has_node() {
        return;
    }
    let (_t, o) = build_with(
        &[
            ("eleventy.config.js", CHAIN_CFG),
            ("src/p.njk", "{{ list | sortIt | join2 }}"),
            ("src/_data/list.js", "module.exports = [3, 1, 2];\n"),
        ],
        &[],
    );
    let out = text(&o);
    assert_eq!(o.status.code(), Some(1), "{out}");
    assert!(out.contains("[...arr].sort("), "{out}");
}

const KEPT_CFG: &str = r#"module.exports = (c) => {
  const cache = [3, 1, 2];
  let last = null;
  c.addFilter("mkc", () => cache);
  c.addFilter("mkl", () => (last = [3, 1, 2]));
  c.addFilter("peek", () => last.join(","));
  c.addFilter("sortIt", (a) => a.sort());
  c.addFilter("join2", (a) => a.join(","));
  return { dir: { input: "src" } };
};
"#;

// Expected from 11ty 3.1.8 (the review's fixture): `.sort()` sorts the list itself, so a list
// the filter also keeps is sorted too. Brrrty must match, or refuse; never sort a copy.
#[test]
fn a_list_the_filter_also_keeps_is_sorted_itself() {
    if !has_node() {
        return;
    }
    for (tpl, want) in [
        (
            "{{ 0 | mkc | sortIt | join2 }} {{ 0 | mkc | join2 }}",
            "1,2,3 1,2,3",
        ),
        (
            "{{ 0 | mkl | sortIt | join2 }} {{ 0 | peek }}",
            "1,2,3 1,2,3",
        ),
    ] {
        let (t, o) = build_with(&[("eleventy.config.js", KEPT_CFG), ("src/p.njk", tpl)], &[]);
        let page = t.path().join("_site/p/index.html");
        if o.status.success() {
            assert_eq!(fs::read_to_string(page).unwrap(), want, "{tpl}");
        } else {
            assert!(text(&o).contains("changes the data it is given"), "{tpl}");
        }
    }
}

const REPLAY_CFG: &str = r#"module.exports = (c) => {
  c.addFilter("getKeys", (o) => Object.keys(o));
  c.addFilter("filterTagList", (t) => (t || []).filter((x) => !["all", "posts"].includes(x)));
  c.addFilter("sortAlphabetically", (s) => (s || []).sort((a, b) => a.localeCompare(b)));
  return { dir: { input: "src" } };
};
"#;

const TAG_PAGES: &str = r#"---js
const pagination = { data: "collections", size: 1, alias: "tag", filter: ["all", "posts"] };
const eleventyExcludeFromCollections = true;
const eleventyComputed = { permalink: function (data) { return `/tags/${this.slugify(data.tag)}/`; } };
---
{{ tag }}
"#;

// The review's fixture: the replay check runs the calls again in another order and must
// give the same answers, so a chain builds beside a paginated page over the collections.
#[test]
fn a_chained_sort_builds_where_the_replay_check_runs() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            ("eleventy.config.js", REPLAY_CFG),
            ("src/a.md", "---\ntags: [zeta, alpha]\n---\n"),
            ("src/b.md", "---\ntags: [beta]\n---\n"),
            (
                "src/t1.njk",
                "{% for t in collections | getKeys | filterTagList | sortAlphabetically %}{{ t }} {% endfor %}",
            ),
            ("src/tp.njk", TAG_PAGES),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/t1/index.html")).unwrap(),
        "alpha beta zeta "
    );
}

const FAR_CFG: &str = r#"module.exports = (c) => {
  c.addFilter("mkl", () => [3, 1, 2]);
  c.addFilter("cp", (a) => a.slice());
  c.addFilter("times10", (a) => a.map((x) => x * 10));
  c.addFilter("sortIt", (a) => a.sort((x, y) => x - y));
  c.addFilter("join2", (a) => a.join(","));
  return { dir: { input: "src" } };
};
"#;

// The review's fixture: lists freed along a chain must not be taken for the one a later
// filter is given. Expected `10,20,30` (what 11ty gives) or a refusal, never `1,2,3`.
#[test]
fn a_chain_of_new_lists_sorts_the_last_one() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            ("eleventy.config.js", FAR_CFG),
            ("src/p.njk", "{{ 0 | mkl | cp | times10 | sortIt | join2 }}"),
        ],
        &[],
    );
    if o.status.success() {
        assert_eq!(
            fs::read_to_string(t.path().join("_site/p/index.html")).unwrap(),
            "10,20,30"
        );
    } else {
        assert!(
            text(&o).contains("changes the data it is given"),
            "{}",
            text(&o)
        );
    }
}

// The review's fixtures: a list that data Brrrty holds also contains is the data, so sorting
// it in place changes `g` in 11ty (`1,2,3 1,2,3`). Brrrty must match it or refuse.
#[test]
fn a_list_global_data_holds_is_not_the_filters_own() {
    if !has_node() {
        return;
    }
    for (data, mk, tpl) in [
        (
            r#"c.addGlobalData("g", shared);"#,
            "() => shared",
            "{{ 0 | mk | sortIt | join2 }} {{ g | join2 }}",
        ),
        (
            r#"c.addGlobalData("g", { a: shared });"#,
            "() => shared",
            "{{ 0 | mk | sortIt | join2 }} {{ g.a | join2 }}",
        ),
    ] {
        let cfg = format!(
            "const shared = [3, 1, 2];\nmodule.exports = (c) => {{\n  {data}\n  c.addFilter(\"mk\", {mk});\n  c.addFilter(\"sortIt\", (a) => a.sort());\n  c.addFilter(\"join2\", (a) => a.join(\",\"));\n  return {{ dir: {{ input: \"src\" }} }};\n}};\n"
        );
        let (t, o) = build_with(&[("eleventy.config.js", &cfg), ("src/p.njk", tpl)], &[]);
        if o.status.success() {
            assert_eq!(
                fs::read_to_string(t.path().join("_site/p/index.html")).unwrap(),
                "1,2,3 1,2,3",
                "{tpl}"
            );
        } else {
            assert!(
                text(&o).contains("changes the data it is given"),
                "{tpl}: {}",
                text(&o)
            );
        }
    }
}

#[test]
fn a_module_the_config_requires_may_add_to_a_built_in_prototype() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ""),
        (
            "eleventy.config.js",
            "require('./poly.js');\nmodule.exports = function (c) {\n  c.addFilter('up', (s) => String(s).toUpperCase());\n  return { dir: { input: 'src' } };\n};\n",
        ),
        (
            "poly.js",
            "if (!Array.prototype.lastItem) {\n  Object.defineProperty(Array.prototype, 'lastItem', { value: function () { return this[this.length - 1]; }, configurable: true, writable: true });\n}\n",
        ),
        ("src/index.njk", "---\n---\n{{ 'hi' | up }}"),
    ]);
    let o = run(t.path(), "build", &["--js-config=node", "--js-data=node"]);
    let out = text(&o);
    assert!(!out.contains("js-data-impure"), "{out}");
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "HI",
        "{out}"
    );
}

#[test]
fn a_data_file_that_overrides_a_built_in_method_is_refused_and_named() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ""),
        (
            "eleventy.config.js",
            "module.exports = function (c) {\n  return { dir: { input: 'src' } };\n};\n",
        ),
        (
            "src/_data/bad.js",
            "Array.prototype.map = function () { return []; };\nmodule.exports = { a: 1 };\n",
        ),
        ("src/index.njk", "---\n---\n{{ bad.a }}"),
    ]);
    let o = run(t.path(), "build", &["--js-config=node", "--js-data=node"]);
    let out = text(&o);
    assert!(out.contains("js-data-impure"), "{out}");
    assert!(out.contains("src/_data/bad.js"), "{out}");
}

#[test]
fn a_config_time_polyfill_does_not_send_a_frozen_build_back() {
    if !has_node() {
        return;
    }
    if node_version::older_than(22, 15, "nothing is frozen without module load hooks") {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ""),
        (
            "eleventy.config.js",
            "'use strict';\nrequire('./poly.js');\nmodule.exports = function (c) {\n  c.addFilter('up', (s) => String(s).toUpperCase());\n  return { dir: { input: 'src' } };\n};\n",
        ),
        (
            "poly.js",
            "'use strict';\nif (!Array.prototype.lastItem) {\n  Object.defineProperty(Array.prototype, 'lastItem', { value: function () { return this[this.length - 1]; }, configurable: true, writable: true });\n}\n",
        ),
        ("src/_data/d.js", "module.exports = { a: 'x' };\n"),
        ("src/index.njk", "---\n---\n{{ d.a | up }}"),
    ]);
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .args(["build", "--js-config=node", "--js-data=node"])
        .env_remove("BRRRTY_NODE")
        .env("BRRRTY_JS_TRACE", "1")
        .env("BRRRTY_JS_EXPORTS", "freeze")
        .output()
        .expect("run brrrty");
    let out = text(&o);
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "X",
        "{out}"
    );
    assert!(out.contains("frozen"), "{out}");
    assert!(!out.contains("sent back"), "{out}");
}

#[test]
fn watch_ignores_is_a_set_so_add_does_not_throw() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            (
                ".eleventy.js",
                r#"module.exports = function (eleventyConfig) {
  eleventyConfig.watchIgnores.add("src/fonts/**");
  return { dir: { input: "src" } };
};"#,
            ),
            ("src/index.md", "hi"),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert!(t.path().join("_site/index.html").exists());
}

/// `eleventyConfig.browserSyncConfig = {...}` is read only by 11ty's dev server: a build ignores it.
#[test]
fn browser_sync_config_assignment_is_a_build_no_op() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            (
                ".eleventy.js",
                r#"module.exports = function (c) {
  c.browserSyncConfig = { https: true };
  return { dir: { input: "src" } };
};"#,
            ),
            ("src/index.html", "<h1>hi</h1>"),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        std::fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "<h1>hi</h1>"
    );
}

/// `eleventyConfig.dataFilterSelectors` is a `Set`, as in 11ty (serverless-only; a build ignores it).
#[test]
fn data_filter_selectors_is_a_set() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            (
                ".eleventy.js",
                r#"module.exports = function (eleventyConfig) {
  eleventyConfig.dataFilterSelectors.add("headers");
  if (!eleventyConfig.dataFilterSelectors.has("headers") || eleventyConfig.dataFilterSelectors.size !== 1) {
    throw new Error("not a Set");
  }
  return { dir: { input: "src", output: "_site" } };
};"#,
            ),
            ("src/index.html", "<p>hi</p>"),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        std::fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "<p>hi</p>"
    );
}

/// `setUseGitIgnore(false)` in a config that runs in Node: files a `.gitignore` lists build.
#[test]
fn use_git_ignore_false_builds_files_a_gitignore_lists() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            (
                ".eleventy.js",
                r#"module.exports = function (eleventyConfig) {
  eleventyConfig.setUseGitIgnore(false);
  return { dir: { input: "src" } };
};"#,
            ),
            (".gitignore", "src/ignored.md\n"),
            ("src/index.md", "hi"),
            ("src/ignored.md", "there"),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert!(t.path().join("_site/index.html").exists());
    assert!(t.path().join("_site/ignored/index.html").exists());
}

/// With no `setUseGitIgnore` call, a config that runs in Node still honors `.gitignore`.
#[test]
fn use_git_ignore_defaults_to_reading_gitignore() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            (
                ".eleventy.js",
                r#"module.exports = function (eleventyConfig) {
  eleventyConfig.addGlobalData("x", 1);
  return { dir: { input: "src" } };
};"#,
            ),
            (".gitignore", "src/ignored.md\n"),
            ("src/index.md", "hi"),
            ("src/ignored.md", "there"),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert!(t.path().join("_site/index.html").exists());
    assert!(!t.path().join("_site/ignored/index.html").exists());
}

/// 11ty sets `useGitIgnore = !!enabled`: a falsy non-boolean turns it off,
/// a truthy one leaves it on, and no argument turns it off.
#[test]
fn use_git_ignore_coerces_its_argument_like_11ty() {
    if !has_node() {
        return;
    }
    for (arg, ignored_builds) in [
        ("0", true),
        ("", true),
        ("\"yes\"", false),
        ("process.env.NOPE_X", true),
    ] {
        let config = format!(
            "module.exports = function (eleventyConfig) {{\n  eleventyConfig.setUseGitIgnore({arg});\n  return {{ dir: {{ input: \"src\" }} }};\n}};"
        );
        let (t, o) = build_with(
            &[
                (".eleventy.js", config.as_str()),
                (".gitignore", "src/ignored.md\n"),
                ("src/index.md", "hi"),
                ("src/ignored.md", "there"),
            ],
            &[],
        );
        assert!(o.status.success(), "{arg}: {}", text(&o));
        assert_eq!(
            t.path().join("_site/ignored/index.html").exists(),
            ignored_builds,
            "setUseGitIgnore({arg})"
        );
    }
}

/// 11ty calls a function given to `addGlobalData` once and keeps its result:
/// a function that returns a computed-data function (the official i18n
/// plugin's `eleventyComputed.page.lang`) gives a computed `page.lang`.
#[test]
fn a_global_data_function_is_called_once_and_its_computed_function_runs() {
    if !has_node() {
        return;
    }
    let t = site(&[
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        (
            "eleventy.config.js",
            r#"module.exports = function (c) {
  c.addGlobalData("eleventyComputed.page.lang", () => (data) => data.lang);
  c.addGlobalData("eleventyComputed.up", () => (data) => data.lang.toUpperCase());
  return { dir: { input: "src" } };
};
"#,
        ),
        (
            "src/p.liquid",
            "---\nlang: es\n---\n{{ page.lang }}|{{ up }}|{{ page.url }}",
        ),
    ]);
    let o = run(t.path(), "build", &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/p/index.html")).unwrap(),
        "es|ES|/p/"
    );
}

#[test]
fn a_config_computed_exclusion_decides_collection_membership() {
    if !has_node() {
        return;
    }
    let t = site(&[
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        ("package.json", r#"{"type":"module"}"#),
        (
            "eleventy.config.js",
            "export default function (c) { c.addGlobalData('eleventyComputed.eleventyExcludeFromCollections', function () { return data => (data.draft ? true : (data.eleventyExcludeFromCollections ?? false)); }); return { dir: { input: 'src' } }; }\n",
        ),
        ("src/a.md", "---\ntags: post\ntitle: A\n---\n"),
        ("src/b.md", "---\ntags: post\ndraft: true\ntitle: B\n---\n"),
        (
            "src/index.njk",
            "{% for p in collections.post %}{{ p.data.title }};{% endfor %}",
        ),
    ]);
    let o = run(t.path(), "build", &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "A;"
    );
}

/// `webc` is a template format: listing it turns WebC on, as the plugin does in 11ty.
#[test]
fn template_formats_accept_webc() {
    if !has_node() {
        return;
    }
    for cfg in [
        r#"export default function (c) { c.setTemplateFormats(["webc", "md"]); }"#,
        r#"export default function (c) { c.addTemplateFormats("webc"); }"#,
        r#"export default function () { return { templateFormats: ["webc", "md"] }; }"#,
    ] {
        let t = site(&[
            ("package.json", r#"{"type":"module"}"#),
            ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
            ("eleventy.config.js", cfg),
            ("_components/my-card.webc", "<b><slot></slot></b>"),
            ("index.webc", "<my-card>hi</my-card>"),
        ]);
        let o = run(t.path(), "build", &[]);
        assert!(o.status.success(), "{cfg}: {}", text(&o));
        assert_eq!(
            fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
            "<b>hi</b>",
            "{cfg}"
        );
        assert!(!t.path().join("_site/_components").exists(), "{cfg}");
    }
}

/// WebC's expressions (`@text`, `:attr`, `webc:if`, `webc:for`) run in the JS config's
/// runtime, reading the page's data (front matter and `_data`).
#[test]
fn webc_expressions_read_the_pages_data() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("package.json", r#"{"type":"module"}"#),
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        (
            "eleventy.config.js",
            r#"export default function (c) { c.addTemplateFormats("webc"); }"#,
        ),
        ("_data/items.json", r#"["a", "<b>"]"#),
        (
            "_components/my-card.webc",
            "<i @text=\"name\"></i><i @text=\"$data.title\"></i>",
        ),
        (
            "index.webc",
            "---\ntitle: Hi & bye\n---\n<h1 @text=\"title.toUpperCase()\"></h1><my-card :name=\"title + '!'\"></my-card>\n<ul><li webc:for=\"item of items\" @text=\"item\"></li></ul><p webc:if=\"items.length > 5\">many</p><p webc:else :class=\"'few'\">few</p>",
        ),
    ]);
    let o = run(t.path(), "build", &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "<h1>HI &amp; BYE</h1><i>Hi &amp; bye!</i><i>Hi &amp; bye</i>\n<ul><li>a</li>\n<li>&lt;b&gt;</li></ul><p class=\"few\">few</p>"
    );
}

/// The plugin gives WebC the config's filters and shortcodes as helpers: callable by name and
/// as `webc.helpers.<name>`, in the page and in its components.
#[test]
fn webc_expressions_call_the_configs_filters_and_shortcodes_as_helpers() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("package.json", r#"{"type":"module"}"#),
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        (
            "eleventy.config.js",
            r#"export default function (c) {
  c.addTemplateFormats("webc");
  c.addFilter("shout", (s) => String(s).toUpperCase());
  c.addShortcode("twice", (s) => s + s);
}"#,
        ),
        ("_components/my-card.webc", "<i @text=\"shout('c')\"></i>"),
        (
            "index.webc",
            "<b @text=\"shout('a')\"></b><u @text=\"webc.helpers.twice('b')\"></u><my-card></my-card>",
        ),
    ]);
    let o = run(t.path(), "build", &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "<b>A</b><u>bb</u><i>C</i>"
    );
}

/// `getBundle` and `getBundleFileUrl` (the bundle plugin's shortcodes) are WebC helpers too: the
/// filter wrapper for the same name must not replace them.
#[test]
fn webc_expressions_call_the_bundle_plugins_helpers() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("package.json", r#"{"type":"module"}"#),
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        (
            "eleventy.config.js",
            r#"export default function (c) { c.addTemplateFormats("webc"); c.addBundle("css"); }"#,
        ),
        (
            "index.webc",
            "<p @raw=\"getBundle('css')\"></p><u @raw=\"webc.helpers.getBundleFileUrl('css')\"></u>",
        ),
    ]);
    let o = run(t.path(), "build", &[]);
    assert!(o.status.success(), "{}", text(&o));
    let out = fs::read_to_string(t.path().join("_site/index.html")).unwrap();
    assert_eq!(out, "<p></p><u></u>");
}

/// A WebC page's `<style>` and `<script>` go to the page's bundles (the plugin hands the render's
/// `css`/`js` and buckets to the bundle plugin's shortcodes), and `getBundle` reads them back.
#[test]
fn webc_styles_and_scripts_go_into_the_pages_bundles() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("package.json", r#"{"type":"module"}"#),
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        (
            "eleventy.config.js",
            r#"export default function (c) { c.addTemplateFormats("webc"); c.addBundle("css"); c.addBundle("js"); }"#,
        ),
        (
            "_components/my-card.webc",
            "<b>card</b><style>b{color:blue}</style>",
        ),
        (
            "index.webc",
            "<!doctype html><html><head><style @raw=\"getBundle('css')\" webc:keep></style><script @raw=\"getBundle('js')\" webc:keep></script></head><body><my-card></my-card><style>p{color:red}</style><script>alert(1)</script></body></html>",
        ),
    ]);
    let o = run(t.path(), "build", &[]);
    assert!(o.status.success(), "{}", text(&o));
    let out = fs::read_to_string(t.path().join("_site/index.html")).unwrap();
    assert!(!out.contains("/*__EleventyBundle:"), "{out}");
    assert!(out.contains("b{color:blue}"), "{out}");
    assert!(out.contains("p{color:red}"), "{out}");
    assert!(out.contains("alert(1)"), "{out}");
}

/// A config with only some of the bundles (`addBundle("css")` without `js`) has nowhere for a
/// WebC page's `<script>`: it refuses, as with no bundles at all, instead of dropping the code.
#[test]
fn webc_script_without_a_js_bundle_refuses() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("package.json", r#"{"type":"module"}"#),
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        (
            "eleventy.config.js",
            r#"export default function (c) { c.addTemplateFormats("webc"); c.addBundle("css"); }"#,
        ),
        (
            "index.webc",
            "<!doctype html><html><body><style>p{color:red}</style><script>alert(1)</script></body></html>",
        ),
    ]);
    let o = run(t.path(), "build", &[]);
    assert!(!o.status.success(), "{}", text(&o));
    assert!(text(&o).contains("`js`"), "{}", text(&o));
    assert!(!t.path().join("_site/index.html").exists());
}

/// A component's `<script webc:setup>` runs once per page: what it declares (`const`, `let`,
/// `function`) is what the component's expressions read, under its props.
#[test]
fn webc_setup_declarations_are_the_components_data() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("package.json", r#"{"type":"module"}"#),
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        (
            "eleventy.config.js",
            r#"export default function (c) { c.addTemplateFormats("webc"); }"#,
        ),
        (
            "_components/my-card.webc",
            "<script webc:setup>\nconst shout = (s) => s.toUpperCase() + '!';\nlet greeting = 'hello';\nfunction twice(s) { return s + s; }\n</script><i @text=\"shout(greeting)\"></i><i @text=\"twice(name)\"></i><i @text=\"greeting\"></i>",
        ),
        (
            "index.webc",
            "---\ntitle: Hi\n---\n<my-card name=\"ab\"></my-card><my-card name=\"c\" greeting=\"over\"></my-card>",
        ),
    ]);
    let o = run(t.path(), "build", &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "<i>HELLO!</i><i>abab</i><i>hello</i><i>OVER!</i><i>cc</i><i>over</i>"
    );
}

/// A `webc:setup` script that throws stops the build, naming the component.
#[test]
fn a_throwing_webc_setup_is_refused_naming_the_component() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("package.json", r#"{"type":"module"}"#),
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        (
            "eleventy.config.js",
            r#"export default function (c) { c.addTemplateFormats("webc"); }"#,
        ),
        (
            "_components/my-card.webc",
            "<script webc:setup>const x = nope.deep;</script><i @text=\"x\"></i>",
        ),
        ("index.webc", "<my-card></my-card>"),
    ]);
    let o = run(t.path(), "build", &[]);
    assert!(!o.status.success(), "{}", text(&o));
    let out = text(&o);
    assert!(
        out.contains("webc:setup")
            && out.contains("my-card.webc")
            && out.contains("failed")
            && out.contains("reading 'deep'"),
        "{out}"
    );
}

const SETUP_HELPERS_CONFIG: &str = r#"export default function (config) {
  config.addTemplateFormats("webc");
  config.addBundle("css");
  config.addGlobalData("site", { name: "Demo" });
  // Pages have data of the same name as this filter.
  config.addFilter("menu", (items) => items.map((i) => i.url).sort());
  config.addFilter("here", function () { return this.page.url; });
  config.addShortcode("badge", (s) => `[${s}]`);
  config.addFilter("leak", () => { globalThis.page = { url: "/leaked/" }; });
  config.addNunjucksFilter("njkOnly", (s) => s);
  return { dir: { input: "src" }, htmlTemplateEngine: "webc", markdownTemplateEngine: "webc" };
}
"#;

/// Three pages, two with data called `menu` as the config's filter is, in the layout `base`.
fn setup_helpers_site(base: &str, more: &[(&str, &str)]) -> tempfile::TempDir {
    let mut files = vec![
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        ("package.json", "{ \"type\": \"module\" }\n"),
        ("eleventy.config.js", SETUP_HELPERS_CONFIG),
        ("src/_includes/base.webc", base),
        (
            "src/a.md",
            "---\nlayout: base.webc\nmenu:\n  key: a\nnjkOnly: data\n---\nA page.\n",
        ),
        (
            "src/b.md",
            "---\nlayout: base.webc\nmenu:\n  key: b\n  order: 2\nnjkOnly: data\n---\nB page.\n",
        ),
        (
            "src/c.html",
            "---\nlayout: base.webc\nnjkOnly: data\n---\n<p>C page.</p>\n",
        ),
    ];
    files.extend_from_slice(more);
    site(&files)
}

/// brrrty#1352: a `webc:setup` script calls the config's filters and shortcodes by name, and a
/// helper wins over page data of its name, in expressions too. The script runs once per build, and
/// what it read (`site`, `collections`) is the same for every page, so they all share the run. The
/// expected bytes are 11ty 3.1.8's with plugin-webc 0.11.2 (corpus `probes/webc-setup-helpers`).
#[test]
fn webc_setup_calls_the_configs_filters_over_page_data_of_their_name() {
    if !has_node() {
        return;
    }
    let base = r#"<!doctype html>
<html>
<head>
<script webc:setup>
  const { name } = site,
    links = menu(collections.all),
    mark = badge(name),
    kind = typeof menu + "," + typeof njkOnly;
</script>
<title @text="name"></title>
</head>
<body><p @text="links.join(' ')"></p><i @text="mark"></i><b @text="kind"></b><u @text="typeof menu"></u><s @text="typeof njkOnly"></s><my-note></my-note><main @html="content"></main></body>
</html>
"#;
    let note = r#"<script webc:setup>
  const count = menu(collections.all).length;
</script>
<em @text="count + ' ' + typeof menu"></em>
"#;
    // One with a `.11ty.js` template too, whose site has its `collections` guarded.
    let js = (
        "src/d.11ty.js",
        "export const data = { eleventyExcludeFromCollections: true };\nexport default () => 'js';\n",
    );
    for more in [&[][..], &[js][..]] {
        let mut files = vec![("_components/my-note.webc", note)];
        files.extend_from_slice(more);
        let t = setup_helpers_site(base, &files);
        let o = run(t.path(), "build", &[]);
        assert!(o.status.success(), "{}", text(&o));
        for (page, letter) in [("a", "A"), ("b", "B"), ("c", "C")] {
            assert_eq!(
                fs::read_to_string(t.path().join(format!("_site/{page}/index.html"))).unwrap(),
                format!(
                    "<!doctype html>\n<html>\n<head>\n\n<title>Demo</title>\n</head>\n\
                     <body><p>/a/ /b/ /c/</p><i>[Demo]</i><b>function,string</b><u>function</u>\
                     <s>string</s>\n<em>3 function</em>\n<main><p>{letter} page.</p>\n</main>\n\n\
                     </body>\n</html>"
                )
            );
        }
    }
}

/// A setup whose result follows the page is still refused: 11ty gives every page the first one's
/// (corpus `probes/webc-setup-page` wrote `/c/` on all three), whether the script reads the page's
/// data itself, a filter it calls reads `this.page`, or it adds to the page's bundle.
#[test]
fn a_webc_setup_that_follows_the_page_is_refused() {
    if !has_node() {
        return;
    }
    for (script, expr) in [
        ("const url = here();", "url"),
        ("const url = page.url;", "url"),
        ("const url = () => here();", "url()"),
        ("const url = css('p{}', 'default', page.url);", "typeof url"),
    ] {
        let base = format!(
            "<!doctype html>\n<html><head><script webc:setup>{script}</script></head><body><p @text=\"{expr}\"></p></body></html>\n"
        );
        let t = setup_helpers_site(&base, &[]);
        let o = run(t.path(), "build", &[]);
        let out = text(&o);
        assert!(!o.status.success(), "{script}: {out}");
        assert!(
            out.contains("base.webc") && out.contains("(`page`)") && out.contains("once per build"),
            "{script}: {out}"
        );
    }
}

/// brrrty#1352: a filter called `type` is that, not the transform's own `type`, in a
/// `webc:type="js"`, and a helper called on `this` reads the script's data there. The expected bytes
/// are 11ty 3.1.8's with plugin-webc 0.11.2 (corpus `probes/webc-this`).
#[test]
fn webc_type_js_reads_a_filter_called_type_and_calls_helpers_on_this() {
    if !has_node() {
        return;
    }
    let page = r#"---
title: Hi
---
<p><script webc:type="js">typeof type + type("x");</script></p>
<p @text="typeof type"></p>
<p @text="this.told()"></p>
<p @text="told()"></p>
<p><script webc:type="js">this.told();</script></p>
"#;
    let config = r#"export default function (config) {
  config.addTemplateFormats("webc");
  config.addFilter("type", (s) => `T${s}`);
  config.addFilter("told", function () { return [this.title, this.page.url, "title" in this].join(); });
  return { dir: { input: "src" }, htmlTemplateEngine: "webc" };
}
"#;
    let t = site(&[
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        ("package.json", "{ \"type\": \"module\" }\n"),
        ("eleventy.config.js", config),
        ("src/a.webc", page),
    ]);
    let o = run(t.path(), "build", &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/a/index.html")).unwrap(),
        "<p>functionTx</p>\n<p>function</p>\n<p>Hi,/a/,false</p>\n<p>,/a/,false</p>\n<p>Hi,/a/,false</p>\n"
    );
}

/// `page` in a component that isn't given it is, in 11ty, that of whichever page called a filter
/// last: plugin-webc's helpers write it on the global object. Six pages with one such component all
/// got `/f/` (corpus `probes/webc-global-page`), so it is refused, and `$data.page` is the page's.
#[test]
fn a_component_that_reads_page_without_being_given_it_is_refused() {
    if !has_node() {
        return;
    }
    let build = |component: &str| {
        let base = "<!doctype html>\n<html><body><my-foot></my-foot></body></html>\n";
        let t = setup_helpers_site(base, &[("_components/my-foot.webc", component)]);
        let o = run(t.path(), "build", &[]);
        (t, o)
    };
    for component in [
        "<i @text=\"page.url\"></i>",
        "<i @text=\"typeof page === `undefined` ? `none` : page.url\"></i>",
        "<i><script webc:type=\"js\">this.page.url;</script></i>",
        "<i @text=\"eleventy.generator\"></i>",
        // As plugin-webc's own code may, where Brrrty runs it.
        "<i @text=\"leak() || page.url\"></i>",
    ] {
        let (_t, o) = build(component);
        // A long temporary folder, as on macOS, wraps the file's name onto two lines.
        let out = text(&o).replace("\n  │ ", "");
        assert!(!o.status.success(), "{component}: {out}");
        assert!(
            out.contains("my-foot.webc") && out.contains("`$data."),
            "{component}: {out}"
        );
    }
    let (t, o) = build("<i @text=\"$data.page.url\"></i>");
    assert!(o.status.success(), "{}", text(&o));
    for page in ["a", "b", "c"] {
        let html = fs::read_to_string(t.path().join(format!("_site/{page}/index.html"))).unwrap();
        assert!(html.contains(&format!("<i>/{page}/</i>")), "{html}");
    }
}

/// A site with a `.11ty.js` template guards its `collections`; a WebC page's expressions still
/// see the page's data.
#[test]
fn webc_expressions_work_beside_an_11ty_js_template() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("package.json", r#"{"type":"module"}"#),
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        (
            "eleventy.config.js",
            r#"export default function (c) { c.addTemplateFormats("webc"); }"#,
        ),
        (
            "t.11ty.js",
            "export default function (data) { return `<p>${data.title}</p>`; }\nexport const data = { title: 'js' };",
        ),
        (
            "index.webc",
            "---\ntitle: Hi\n---\n<h1 @text=\"title\"></h1><b webc:for=\"p of collections.all\" @text=\"p.url\"></b>",
        ),
    ]);
    let o = run(t.path(), "build", &[]);
    assert!(o.status.success(), "{}", text(&o));
    let out = fs::read_to_string(t.path().join("_site/index.html")).unwrap();
    assert!(out.starts_with("<h1>Hi</h1><b>"), "{out}");
}

/// A page's data (with the collections, which hold every page) goes to the worker once per
/// page render, not once per expression: a build with a few expressions per page and a loop over
/// every page took 120 s at 100 pages when each expression sent it all again.
#[test]
fn webc_expressions_do_not_resend_the_pages_data() {
    if !has_node() {
        return;
    }
    let body = "x".repeat(10_000);
    let mut files = vec![
        ("package.json".to_string(), r#"{"type":"module"}"#.to_string()),
        ("brrrty.config.rhai".to_string(), "config.set_js_config(\"node\");\n".to_string()),
        (
            "eleventy.config.js".to_string(),
            r#"export default function (c) { c.addTemplateFormats("webc"); }"#.to_string(),
        ),
        (
            "_includes/layout.webc".to_string(),
            "<h1 @text=\"title\"></h1><h2 @text=\"title\"></h2><div @raw=\"content\"></div><p webc:if=\"tags\" @text=\"tags\"></p><ul><li webc:for=\"p of collections.all\" @text=\"p.url\"></li></ul>".to_string(),
        ),
    ];
    for i in 0..60 {
        files.push((
            format!("p{i}.md"),
            format!("---\ntitle: P{i}\ntags: post\nlayout: layout.webc\n---\n{body}\n"),
        ));
    }
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let t = site(&refs);
    let started = std::time::Instant::now();
    let o = run(t.path(), "build", &[]);
    assert!(o.status.success(), "{}", text(&o));
    // About 2 s in a debug build; sending the data for every expression took over a minute.
    assert!(
        started.elapsed() < std::time::Duration::from_secs(25),
        "60 pages took {:?}",
        started.elapsed()
    );
    assert!(
        fs::read_to_string(t.path().join("_site/p7/index.html"))
            .unwrap()
            .contains("<h1>P7</h1>")
    );
}

/// A non-template extension in the JS config's `templateFormats` is copied through.
#[test]
fn template_formats_copy_non_template_extensions() {
    if !has_node() {
        return;
    }
    for cfg in [
        r#"export default function (c) { c.setTemplateFormats(["md", "jpg"]); }"#,
        r#"export default function () { return { templateFormats: ["md", "jpg"] }; }"#,
    ] {
        let t = site(&[
            ("package.json", r#"{"type":"module"}"#),
            ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
            ("eleventy.config.js", cfg),
            ("index.md", "# hi"),
            ("pic.jpg", "JPGDATA"),
        ]);
        let o = run(t.path(), "build", &[]);
        assert!(o.status.success(), "{cfg}: {}", text(&o));
        assert!(t.path().join("_site/index.html").exists(), "{cfg}");
        assert_eq!(
            fs::read(t.path().join("_site/pic.jpg")).unwrap(),
            b"JPGDATA",
            "{cfg}"
        );
    }
}

/// `templateFormatsAdded` reads as a flat array of every format added (11ty's `concat`).
#[test]
fn template_formats_added_reads_as_an_array() {
    if !has_node() {
        return;
    }
    let cfg = r#"module.exports = function (eleventyConfig) {
  if (eleventyConfig.templateFormatsAdded?.includes("scss")) throw new Error("already added");
  for (const ext of ["scss"]) {
    if (!eleventyConfig.templateFormatsAdded?.includes(ext)) eleventyConfig.addTemplateFormats([ext]);
  }
  if (!eleventyConfig.templateFormatsAdded.includes("scss")) throw new Error("not added");
  eleventyConfig.addExtension("scss", { outputFileExtension: "css", compile(c) { return () => c.toUpperCase(); } });
};
"#;
    let t = site(&[
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        ("eleventy.config.js", cfg),
        ("src/s.scss", "a{b:c}"),
        ("src/index.md", "hi"),
    ]);
    let o = run(t.path(), "build", &["--input", "src"]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/s.css")).unwrap(),
        "A{B:C}"
    );
    assert!(t.path().join("_site/index.html").exists());
}

/// `markdownTemplateEngine` can name an engine `addExtension` registered: 11ty runs the
/// Markdown source through that extension's `compile` (with the page's data), then markdown-it.
#[test]
fn markdown_template_engine_can_be_a_custom_extension() {
    if !has_node() {
        return;
    }
    let cfg = r#"export default function (eleventyConfig) {
  eleventyConfig.addTemplateFormats("vto");
  eleventyConfig.addExtension("vto", { compile: (src) => async (data) => src.toUpperCase() + "[" + data.who + "]" });
  return { markdownTemplateEngine: "vto" };
}
"#;
    let t = site(&[
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        ("eleventy.config.mjs", cfg),
        ("a.md", "---\nwho: me\n---\n# hi\n"),
        ("b.vto", "hello"),
    ]);
    let o = run(t.path(), "build", &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/a/index.html")).unwrap(),
        "<h1>HI</h1>\n<p>[me]</p>\n"
    );
    assert_eq!(
        fs::read_to_string(t.path().join("_site/b/index.html")).unwrap(),
        "HELLO[undefined]"
    );
}

const CUSTOM_MD_CONFIG: &str = r#"export default function (eleventyConfig) {
  eleventyConfig.addTemplateFormats("vto");
  eleventyConfig.addExtension("vto", { compile: (src) => async (data) => src.toUpperCase() });
  return { markdownTemplateEngine: "vto" };
}
"#;

fn custom_md_site(files: &[(&str, &str)]) -> (tempfile::TempDir, Output) {
    let mut all = vec![
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        ("eleventy.config.mjs", CUSTOM_MD_CONFIG),
    ];
    all.extend_from_slice(files);
    let t = site(&all);
    let o = run(t.path(), "build", &[]);
    (t, o)
}

/// Every other place a `.md` file meets `markdownTemplateEngine` either runs the custom
/// engine or is refused: a `.md` layout is refused, not read as plain Markdown.
#[test]
fn custom_markdown_engine_refuses_a_md_layout() {
    if !has_node() {
        return;
    }
    let (t, o) = custom_md_site(&[
        ("a.md", "---\nlayout: l.md\n---\nbody\n"),
        ("_includes/l.md", "wrap {{ content }}"),
    ]);
    let out = text(&o);
    assert!(!t.path().join("_site/a/index.html").exists(), "{out}");
    assert!(out.contains("markdownTemplateEngine"), "{out}");
}

/// A `.md` permalink with template syntax goes through `compile` as a whole, not rendered
/// by a built-in language: here it is upper-cased, `{{ }}` and all.
#[test]
fn custom_markdown_engine_runs_a_md_permalink_with_syntax_through_compile() {
    if !has_node() {
        return;
    }
    let (t, o) = custom_md_site(&[("a.md", "---\npermalink: /{{ page.fileSlug }}/\n---\nbody\n")]);
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    assert!(
        t.path()
            .join("_site/{{ PAGE.FILESLUG }}/index.html")
            .exists(),
        "{out}"
    );
}

/// Whether `dir` holds an entry spelled exactly `name`: `exists` also says yes to another case
/// of it where the filesystem ignores case, as macOS's does.
fn has_entry(dir: &Path, name: &str) -> bool {
    fs::read_dir(dir)
        .expect("read_dir")
        .any(|e| e.expect("entry").file_name() == name)
}

/// 11ty runs the engine's `compile` on every `.md` permalink, plain or not (`/abc/` is
/// `/ABC/` here): Brrrty runs it through the extension too.
#[test]
fn custom_markdown_engine_runs_a_plain_md_permalink_through_compile() {
    if !has_node() {
        return;
    }
    let (t, o) = custom_md_site(&[("a.md", "---\npermalink: /abc/\n---\nbody\n")]);
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    assert!(t.path().join("_site/ABC/index.html").exists(), "{out}");
    assert!(!has_entry(&t.path().join("_site"), "abc"), "{out}");
}

/// An engine that returns its text as it is leaves a plain permalink alone, and a
/// permalink from a directory data file goes through it the same way.
#[test]
fn custom_markdown_engine_with_identity_compile_builds_permalinks() {
    if !has_node() {
        return;
    }
    let cfg = r#"module.exports = function (eleventyConfig) {
  eleventyConfig.addExtension("vto", { key: "vto", compile: (c) => (d) => c });
  return { markdownTemplateEngine: "vto" };
};
"#;
    let t = site(&[
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        ("eleventy.config.js", cfg),
        ("package.json", "{}"),
        ("404.md", "---\ntitle: T\npermalink: /404.html\n---\nhi\n"),
        ("d/d.json", "{\"permalink\": \"/d/x.html\"}"),
        ("d/x.md", "hi\n"),
        ("a.md", "hi\n"),
    ]);
    let o = run(t.path(), "build", &[]);
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    assert!(t.path().join("_site/404.html").exists(), "{out}");
    assert!(t.path().join("_site/a/index.html").exists(), "{out}");
    assert!(t.path().join("_site/d/x.html").exists(), "{out}");
}

/// An engine whose `compile` copies its data object builds permalink pages: the copy reads
/// every key but never looks inside `collections`.
#[test]
fn custom_markdown_engine_that_copies_its_data_builds_permalinks() {
    if !has_node() {
        return;
    }
    let cfg = r#"module.exports = function (eleventyConfig) {
  eleventyConfig.addExtension("vto", { key: "vto", compile: (c) => (d) => { const all = { ...d }; return c; } });
  return { markdownTemplateEngine: "vto" };
};
"#;
    let t = site(&[
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        ("eleventy.config.js", cfg),
        ("package.json", "{}"),
        ("404.md", "---\ntitle: T\npermalink: /404.html\n---\nhi\n"),
        ("d/d.json", "{\"permalink\": \"/d/x.html\"}"),
        ("d/x.md", "hi\n"),
        ("a.md", "hi\n"),
    ]);
    let o = run(t.path(), "build", &[]);
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    assert!(t.path().join("_site/404.html").exists(), "{out}");
    assert!(t.path().join("_site/a/index.html").exists(), "{out}");
    assert!(t.path().join("_site/d/x.html").exists(), "{out}");
}

/// What the engine sees as `collections` has the type 11ty's `{}` has: an object, not a function
/// (11ty 3.1.8 writes `404-object.html`).
#[test]
fn custom_markdown_engine_sees_collections_as_an_object_in_a_permalink() {
    if !has_node() {
        return;
    }
    let cfg = r#"module.exports = function (eleventyConfig) {
  eleventyConfig.addExtension("vto", { key: "vto", compile: (c) => (d) => c.replace(".html", "-" + typeof d.collections + (Array.isArray(d.collections) ? "-arr" : "") + ".html") });
  return { markdownTemplateEngine: "vto" };
};
"#;
    let t = site(&[
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        ("eleventy.config.js", cfg),
        ("package.json", "{}"),
        ("404.md", "---\ntitle: T\npermalink: /404.html\n---\nhi\n"),
    ]);
    let o = run(t.path(), "build", &[]);
    let out = text(&o);
    assert!(t.path().join("_site/404-object.html").exists(), "{out}");
    assert!(!t.path().join("_site/404-function.html").exists(), "{out}");
}

/// An engine that reads inside `collections` in a permalink is still refused, not given a
/// guess.
#[test]
fn custom_markdown_engine_that_reads_collections_in_a_permalink_is_refused() {
    if !has_node() {
        return;
    }
    let cfg = r#"module.exports = function (eleventyConfig) {
  eleventyConfig.addExtension("vto", { key: "vto", compile: (c) => (d) => String(d.collections.all.length) });
  return { markdownTemplateEngine: "vto" };
};
"#;
    let t = site(&[
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        ("eleventy.config.js", cfg),
        ("package.json", "{}"),
        ("404.md", "---\ntitle: T\npermalink: /404.html\n---\nhi\n"),
    ]);
    let o = run(t.path(), "build", &[]);
    let out = text(&o);
    assert!(!t.path().join("_site/404.html").exists(), "{out}");
    assert!(out.contains("collections"), "{out}");
    assert!(out.contains("`vto` extension"), "{out}");
    assert!(!out.contains("brrrty-worker-source"), "{out}");
}

/// The same for a plain `eleventyComputed` string on a `.md` page: it goes through `compile`.
#[test]
fn custom_markdown_engine_runs_a_plain_md_computed_string_through_compile() {
    if !has_node() {
        return;
    }
    let cfg = r#"export default function (eleventyConfig) {
  eleventyConfig.addTemplateFormats("vto");
  eleventyConfig.addExtension("vto", { compile: (src) => async (data) => src.toUpperCase() + (data.title || "") });
  return { markdownTemplateEngine: "vto" };
}
"#;
    let t = site(&[
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        ("eleventy.config.mjs", cfg),
        (
            "a.md",
            "---\neleventyComputed:\n  title: plain\n---\nbody\n",
        ),
    ]);
    let o = run(t.path(), "build", &[]);
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    assert_eq!(
        fs::read_to_string(t.path().join("_site/a/index.html")).unwrap(),
        "<p>BODY\nPLAIN</p>\n",
        "{out}"
    );
}

const CUSTOM_HTML_CONFIG: &str = r#"export default function (eleventyConfig) {
  eleventyConfig.addTemplateFormats("vto");
  eleventyConfig.addExtension("vto", { compile: (src) => async (data) => src.toUpperCase() });
  return { htmlTemplateEngine: "vto" };
}
"#;

fn custom_html_site(files: &[(&str, &str)]) -> (tempfile::TempDir, Output) {
    let mut all = vec![
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        ("eleventy.config.mjs", CUSTOM_HTML_CONFIG),
    ];
    all.extend_from_slice(files);
    let t = site(&all);
    let o = run(t.path(), "build", &[]);
    (t, o)
}

/// `htmlTemplateEngine` can name an engine `addExtension` registered: 11ty runs the `.html`
/// source through that extension's `compile`, and no Markdown step follows.
#[test]
fn html_template_engine_can_be_a_custom_extension() {
    if !has_node() {
        return;
    }
    let (t, o) = custom_html_site(&[("a.html", "<p>hi</p>\n")]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/a/index.html")).unwrap(),
        "<P>HI</P>\n"
    );
}

/// A `.html` layout would run through the custom engine, which Brrrty doesn't run there:
/// refused, not read as plain text.
#[test]
fn custom_html_engine_refuses_a_html_layout() {
    if !has_node() {
        return;
    }
    let (t, o) = custom_html_site(&[
        ("a.md", "---\nlayout: l.html\n---\nbody\n"),
        ("_includes/l.html", "wrap {{ content }}"),
    ]);
    let out = text(&o);
    assert!(!t.path().join("_site/a/index.html").exists(), "{out}");
    assert!(out.contains("htmlTemplateEngine"), "{out}");
}

/// 11ty runs `compile` on every `.html` permalink, plain or not: so does Brrrty.
#[test]
fn custom_html_engine_runs_a_plain_html_permalink_through_compile() {
    if !has_node() {
        return;
    }
    let (t, o) = custom_html_site(&[("a.html", "---\npermalink: /abc/\n---\nbody\n")]);
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    assert!(t.path().join("_site/ABC/index.html").exists(), "{out}");
}

/// The same for a plain `eleventyComputed` string on a `.html` page.
#[test]
fn custom_html_engine_runs_a_plain_html_computed_string_through_compile() {
    if !has_node() {
        return;
    }
    let (t, o) = custom_html_site(&[(
        "a.html",
        "---\neleventyComputed:\n  title: plain\n---\nbody\n",
    )]);
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    assert!(t.path().join("_site/a/index.html").exists(), "{out}");
}

const THROWING_EVENT: &str = r#"module.exports = function (eleventyConfig) {
  eleventyConfig.on("eleventy.after", () => { throw new Error("boom"); });
  return { dir: { input: "src" } };
};
"#;

#[test]
fn a_throwing_event_handler_names_the_event_and_the_place() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        ("eleventy.config.js", THROWING_EVENT),
        ("src/a.md", "hi\n"),
    ]);
    let o = run(t.path(), "build", &[]);
    let out = text(&o);
    assert!(!o.status.success(), "{out}");
    assert!(
        out.contains("eleventy.after handler threw Error: boom (eleventy.config.js:2:"),
        "{out}"
    );
    assert!(!out.contains("JavaScript data"), "{out}");
    assert_eq!(out.matches("11ty stops").count(), 0, "{out}");
}

#[test]
fn event_handlers_are_refused_by_name_in_serve() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        ("eleventy.config.js", THROWING_EVENT),
        ("src/a.md", "hi\n"),
    ]);
    let flags = brrrty::options::Flags {
        serve: true,
        ..Default::default()
    };
    let mut opts = brrrty::options::build_options(t.path(), &flags).expect("options");
    opts.run_mode = brrrty_core::RunMode::Serve;
    opts.write_to = Some(t.path().join("_serve"));
    let report = brrrty_core::build(&opts, &brrrty_markdown::MarkdownIt::new());
    let all = format!("{:?}", report.problems);
    assert!(all.contains("on(eleventy.after) in serve"), "{all}");
    assert!(!t.path().join("_serve/a/index.html").exists(), "{all}");
}

/// With JavaScript data off the handlers can't run, and a build that skipped them would write
/// less than 11ty does: it refuses by name instead, and writes nothing.
#[test]
fn event_handlers_with_js_data_off_refuse_the_build_by_name() {
    if !has_node() {
        return;
    }
    for (flags, rhai) in [
        (&["--js-data", "off"][..], ""),
        (&[][..], "config.set_js_data(\"off\");\n"),
    ] {
        let t = site(&[
            (
                "brrrty.config.rhai",
                &format!("config.set_js_config(\"node\");\n{rhai}"),
            ),
            ("eleventy.config.js", THROWING_EVENT),
            ("src/a.md", "hi\n"),
        ]);
        let mut args = vec![];
        args.extend_from_slice(flags);
        let o = run(t.path(), "build", &args);
        let out = text(&o);
        assert!(!o.status.success(), "{flags:?} {rhai}: {out}");
        assert!(
            out.contains("eleventy.after") && out.contains("--js-data"),
            "{out}"
        );
        assert!(!t.path().join("_site").exists(), "{out}");
    }
}

/// A markdown library the config sets with `setLibrary("md", ...)` renders the site's Markdown,
/// in Node, with the page as `env.page` (11ty calls `mdLib.render(str, data)`).
#[test]
fn set_library_md_renders_the_sites_markdown_in_node() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            (
                "eleventy.config.js",
                r#"module.exports = function (c) {
  c.setLibrary("md", { render: (src, env) => "<stub " + env.page.inputPath + ">" + src.trim() + "</stub>\n" });
  c.amendLibrary("md", (md) => { md.amended = true; });
  return { dir: { input: "src" } };
};"#,
            ),
            ("src/index.md", "*hello*"),
            ("src/two.md", "{{ 1 }}"),
        ],
        &[],
    );
    let s = text(&o);
    assert!(o.status.success(), "{s}");
    assert!(
        !s.contains("setLibrary") && !s.contains("amendLibrary"),
        "{s}"
    );
    let out = t.path().join("_site");
    assert_eq!(
        fs::read_to_string(out.join("index.html")).unwrap(),
        "<stub ./src/index.md>*hello*</stub>\n"
    );
    assert_eq!(
        fs::read_to_string(out.join("two/index.html")).unwrap(),
        "<stub ./src/two.md>1</stub>\n"
    );
}

/// The markdown library's render is not replayed by the order check (the ruling on #118): a
/// library that counts its calls builds, where a shortcode that counts is refused.
#[test]
fn a_markdown_library_render_is_not_replayed_by_the_order_check() {
    if !has_node() {
        return;
    }
    let mut files = vec![(
        "eleventy.config.js".to_string(),
        r#"let n = 0;
module.exports = function (c) {
  c.setLibrary("md", { render: (src) => "<p>" + src.trim() + " " + (++n) + "</p>\n" });
  return { dir: { input: "src" } };
};"#
        .to_string(),
    )];
    for i in 0..8 {
        files.push((format!("src/p{i}.md"), format!("page {i}")));
    }
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let (t, o) = build_with(&refs, &[]);
    let s = text(&o);
    assert!(o.status.success(), "{s}");
    assert!(t.path().join("_site/p3/index.html").is_file(), "{s}");
}

/// A library that throws fails that page by name; the other pages still build.
#[test]
fn a_markdown_library_that_throws_fails_the_page() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            (
                "eleventy.config.js",
                r#"module.exports = function (c) {
  c.setLibrary("md", { render: (src) => { if (src.includes("boom")) throw new Error("kaboom"); return "ok"; } });
  return { dir: { input: "src" } };
};"#,
            ),
            ("src/index.md", "fine"),
            ("src/bad.md", "boom"),
        ],
        &[],
    );
    let s = text(&o);
    assert!(!o.status.success(), "{s}");
    assert!(s.contains("kaboom"), "{s}");
    assert!(s.contains("bad.md"), "{s}");
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "ok"
    );
}

/// A markdown-it plugin keeps its own state in `env` (markdown-it-anchor 10 reads
/// `env.markdownItAnchor` before it sets it). A key the page's data doesn't have is undefined in
/// 11ty too, so reading it (and setting it) writes the same page.
#[test]
fn a_markdown_library_setting_its_own_env_state_builds() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            (
                "eleventy.config.js",
                r#"module.exports = function (c) {
  c.setLibrary("md", { render: (s, env) => { env.pluginState = env.pluginState || { n: 0 }; env.pluginState.n++; return "<p>" + s.trim() + " " + env.pluginState.n + "</p>\n"; } });
  return { dir: { input: "src" } };
};"#,
            ),
            ("src/index.md", "x"),
        ],
        &[],
    );
    let s = text(&o);
    assert!(o.status.success(), "{s}");
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "<p>x 1</p>\n"
    );
}

/// markdown-it itself reads `env.references` without setting it (an unresolved `[label]`): with
/// the real library, such a page still builds. (Plugin state is covered by
/// `a_markdown_library_setting_its_own_env_state_builds`.)
#[test]
fn real_markdown_it_reading_env_state_it_never_sets_builds() {
    if !has_node() {
        return;
    }
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/js-config-markdown-library-highlight/site");
    // Every package the config requires must be installed, else skip.
    if !["markdown-it"]
        .iter()
        .all(|p| fixture.join("node_modules").join(p).exists())
    {
        return;
    }
    let t = tempfile::tempdir().unwrap();
    copy_tree(&fixture, t.path());
    fs::write(
        t.path().join("eleventy.config.js"),
        r#"const markdownIt = require("markdown-it");
module.exports = function (c) {
  c.setLibrary("md", markdownIt({ html: true }));
  return { dir: { input: "src" } };
};"#,
    )
    .unwrap();
    fs::write(t.path().join("src/index.md"), "See [note] here.\n").unwrap();
    let o = run(t.path(), "build", &[]);
    let s = text(&o);
    assert!(o.status.success(), "{s}");
    let html = fs::read_to_string(t.path().join("_site/index.html")).unwrap();
    assert!(html.contains("See [note] here."), "{html}");
}

/// 11ty gives the library the page's whole data as `env`: a library that reads `env.layout` or
/// `env.title` gets the front matter's values.
#[test]
fn a_markdown_library_reading_front_matter_keys_in_env_builds() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            (
                "eleventy.config.js",
                r#"module.exports = function (c) {
  c.setLibrary("md", { render: (s, env) => { const title = env.title || "Untitled"; return "<p>" + env.layout + " " + title + " " + ("tags" in env) + " " + env.page.inputPath + "</p>\n"; } });
  return { dir: { input: "src" } };
};"#,
            ),
            (
                "src/index.md",
                "---\nlayout: layouts/post.njk\ntitle: Hi\n---\nx",
            ),
            ("src/_includes/layouts/post.njk", "{{ content | safe }}"),
        ],
        &[],
    );
    let s = text(&o);
    assert!(o.status.success(), "{s}");
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "<p>layouts/post.njk Hi false ./src/index.md</p>\n"
    );
}

/// A data key that is not plain data (a function from a data file) can't cross into the library's
/// `env`, so a read of it refuses that page by name instead of writing `undefined`.
#[test]
fn a_markdown_library_reading_a_non_plain_env_key_refuses_the_page() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            (
                "eleventy.config.js",
                r#"module.exports = function (c) {
  c.setLibrary("md", { render: (src, env) => "<p>" + (src.includes("use") ? typeof env.helper : env.page.inputPath) + "</p>\n" });
  return { dir: { input: "src" } };
};"#,
            ),
            ("src/index.md", "use"),
            (
                "src/index.11tydata.js",
                "module.exports = { helper: () => 1 };",
            ),
            ("src/fine.md", "plain"),
        ],
        &[],
    );
    let s = text(&o);
    assert!(!o.status.success(), "{s}");
    assert!(s.contains("env.helper"), "{s}");
    assert!(s.contains("index.md"), "{s}");
    assert!(!t.path().join("_site/index.html").exists(), "{s}");
    assert_eq!(
        fs::read_to_string(t.path().join("_site/fine/index.html")).unwrap(),
        "<p>./src/fine.md</p>\n"
    );
}

/// Writes to a key the page's data has reach the layout in 11ty (`env` is the page's data):
/// refused by name, not dropped.
#[test]
fn a_markdown_library_writing_a_data_key_refuses_the_page() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            (
                "eleventy.config.js",
                r#"module.exports = function (c) {
  c.setLibrary("md", { render: (s, env) => { env.title = (env.title || "").toUpperCase(); return "<p>" + env.title + "</p>\n"; } });
  return { dir: { input: "src" } };
};"#,
            ),
            ("src/index.md", "---\ntitle: hi\nlayout: l.njk\n---\nx"),
            ("src/_includes/l.njk", "{{ title }}|{{ content | safe }}"),
        ],
        &[],
    );
    let s = text(&o);
    assert!(!o.status.success(), "{s}");
    assert!(s.contains("env.title"), "{s}");
    assert!(!t.path().join("_site/index.html").exists(), "{s}");
}

/// Enumerating `env` must not silently skip keys that weren't passed (a function from a data
/// file): 11ty lists them, so the page is refused by name.
#[test]
fn a_markdown_library_enumerating_env_with_an_unpassed_key_refuses_the_page() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            (
                "eleventy.config.js",
                r#"module.exports = function (c) {
  c.setLibrary("md", { render: (s, env) => "<p>" + Object.keys(env).filter((k) => k.startsWith("h")).join(",") + "</p>\n" });
  return { dir: { input: "src" } };
};"#,
            ),
            ("src/index.md", "x"),
            (
                "src/index.11tydata.js",
                "module.exports = { helper: () => 1, hello: 'x' };",
            ),
        ],
        &[],
    );
    let s = text(&o);
    assert!(!o.status.success(), "{s}");
    assert!(s.contains("env.helper"), "{s}");
    assert!(!t.path().join("_site/index.html").exists(), "{s}");
}

/// Data shared by every page (a global data file) is one object in the library, as in 11ty, so it
/// crosses into Node once per build, not once per page.
#[test]
fn a_markdown_library_gets_global_data_as_one_shared_object() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            (
                "eleventy.config.js",
                r#"module.exports = function (c) {
  let last;
  c.setLibrary("md", { render: (s, env) => { const same = last === env.big; last = env.big; return "<p>" + (same ? "same" : "new") + " " + env.big.items.length + "</p>\n"; } });
  return { dir: { input: "src" } };
};"#,
            ),
            ("src/_data/big.json", r#"{"items":[1,2,3]}"#),
            ("src/a.md", "x"),
            ("src/b.md", "x"),
        ],
        &[],
    );
    let s = text(&o);
    assert!(o.status.success(), "{s}");
    let a = std::fs::read_to_string(t.path().join("_site/a/index.html")).unwrap();
    let b = std::fs::read_to_string(t.path().join("_site/b/index.html")).unwrap();
    let mut both = [a.trim(), b.trim()];
    both.sort_unstable();
    assert_eq!(both, ["<p>new 3</p>", "<p>same 3</p>"], "{s}");
}

/// A library that dereferences a data key (`env.title.toUpperCase()`) and one that reads a key
/// only when another is set both get the real data in the one render.
#[test]
fn a_markdown_library_dereferencing_data_keys_in_env_builds() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            (
                "eleventy.config.js",
                r#"module.exports = function (c) {
  c.setLibrary("md", { render: (s, env) => "<p>" + env.title.toUpperCase() + " " + (env.a ? env.b : "none") + " " + env.tags.includes("x") + "</p>\n" });
  return { dir: { input: "src" } };
};"#,
            ),
            (
                "src/index.md",
                "---\ntitle: hi\na: 1\nb: two\ntags: [x]\n---\nx",
            ),
        ],
        &[],
    );
    let s = text(&o);
    assert!(o.status.success(), "{s}");
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "<p>HI two true</p>\n"
    );
}

/// Renderer rules in `brrrty.config.rhai` and a markdown library from the 11ty config would both
/// change the same library, so each page is refused by name.
#[test]
fn rhai_markdown_rules_and_a_js_markdown_library_refuse_pages() {
    if !has_node() {
        return;
    }
    let t = site(&[
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.amend_library(\"md\", |md| { md.renderer.rules.link_open = |tokens, idx, options, env, renderer| renderer.render_token(tokens, idx, options); });\n",
        ),
        (
            "eleventy.config.js",
            r#"module.exports = function (c) { c.setLibrary("md", { render: () => "x" }); return { dir: { input: "src" } }; };"#,
        ),
        ("src/index.md", "hi"),
    ]);
    let o = run(t.path(), "build", &[]);
    let s = text(&o);
    assert!(!o.status.success(), "{s}");
    assert!(s.contains("amend_library"), "{s}");
    assert!(!t.path().join("_site/index.html").exists(), "{s}");
}

/// A highlighter set in `brrrty.config.rhai` can't reach the markdown-it library from the 11ty
/// config unless that config calls `addPlugin(syntaxHighlight)` itself: refuse, don't skip it.
#[test]
fn a_rhai_highlighter_with_a_js_markdown_library_and_no_js_plugin_refuses_pages() {
    if !has_node() {
        return;
    }
    let t = site(&[
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.add_plugin(\"syntaxhighlight\");\n",
        ),
        (
            "eleventy.config.js",
            r#"module.exports = function (c) { c.setLibrary("md", { render: () => "x" }); return { dir: { input: "src" } }; };"#,
        ),
        ("src/index.md", "```js\nconst a = 1;\n```\n"),
    ]);
    let o = run(t.path(), "build", &[]);
    let s = text(&o);
    assert!(!o.status.success(), "{s}");
    assert!(s.contains("syntaxhighlight"), "{s}");
    assert!(s.contains("addPlugin"), "{s}");
    assert!(!t.path().join("_site/index.html").exists(), "{s}");
}

/// The HTML `<base>` plugin under a `pathPrefix` other than `/`: it is native, with no
/// `config-todo` from its `addUrlTransform` call, and puts the prefix on the root-relative URLs
/// of every HTML page (not on relative, full or protocol-relative ones).
#[test]
fn html_base_plugin_under_a_path_prefix_rewrites_root_relative_urls() {
    if !has_node() {
        return;
    }
    let plugin = r#"function eleventyHtmlBasePlugin(c, options = {}) {
  c.addFilter("addPathPrefixToFullUrl", (u) => u);
  c.htmlTransformer.addUrlTransform(["html"], (u) => u, { priority: -2 });
}
eleventyHtmlBasePlugin.eleventyPackage = "@11ty/eleventy/html-base-plugin";
module.exports = function (c) {
  c.addPlugin(eleventyHtmlBasePlugin);
  return { pathPrefix: "/blog/", dir: { input: "src" } };
};
"#;
    let t = site(&[
        ("eleventy.config.js", plugin),
        (
            "src/index.njk",
            "<a href=\"/x/\">a</a><img src=\"/i.png\" srcset=\"/a.png 1x, /b.png 2x\"><a href=\"y/\">r</a><a href=\"https://example.com/z\">f</a><a href=\"//cdn.example.org/s.js\">p</a><a href=\"#top\">h</a><p>{{ \"/q/\" | htmlBaseUrl }}</p>",
        ),
    ]);
    let o = run(t.path(), "build", &["--js-config=node"]);
    let s = text(&o);
    assert!(o.status.success(), "{s}");
    assert!(!s.contains("config-todo"), "{s}");
    let html = fs::read_to_string(t.path().join("_site/index.html")).unwrap();
    for want in [
        "<a href=\"/blog/x/\">a</a>",
        "src=\"/blog/i.png\"",
        "srcset=\"/blog/a.png 1x, /blog/b.png 2x\"",
        "<a href=\"y/\">r</a>",
        "<a href=\"https://example.com/z\">f</a>",
        "<a href=\"//cdn.example.org/s.js\">p</a>",
        "<a href=\"#top\">h</a>",
        "<p>/blog/q/</p>",
    ] {
        assert!(html.contains(want), "{want} not in {html}");
    }
}

/// Under a `pathPrefix`, a delayed bundle's file URL (`getBundleFileUrl`) carries the prefix like
/// a bundle without a selector: the HTML `<base>` callback puts it on the placeholder.
#[test]
fn html_base_path_prefix_covers_a_delayed_bundles_file_url() {
    if !has_node() {
        return;
    }
    let plugin = r#"function eleventyHtmlBasePlugin(c, options = {}) {
  c.addFilter("addPathPrefixToFullUrl", (u) => u);
  c.htmlTransformer.addUrlTransform(["html"], (u) => u, { priority: -2 });
}
eleventyHtmlBasePlugin.eleventyPackage = "@11ty/eleventy/html-base-plugin";
module.exports = function (c) {
  c.addPlugin(eleventyHtmlBasePlugin);
  c.addBundle("css", { toFileDirectory: "bundle", bundleHtmlContentFromSelector: "style" });
  c.addBundle("js", { toFileDirectory: "bundle" });
  return { pathPrefix: "/blog/", dir: { input: "src" } };
};
"#;
    let t = site(&[
        ("eleventy.config.js", plugin),
        (
            "src/index.njk",
            "<link rel=\"stylesheet\" href=\"{% getBundleFileUrl \"css\" %}\"><script src=\"{% getBundleFileUrl \"js\" %}\"></script>{% js %}alert(1){% endjs %}<style>p{color:red}</style>",
        ),
    ]);
    let o = run(t.path(), "build", &["--js-config=node"]);
    let s = text(&o);
    assert!(o.status.success(), "{s}");
    let html = fs::read_to_string(t.path().join("_site/index.html")).unwrap();
    assert!(html.contains("href=\"/blog/bundle/"), "{html}");
    assert!(html.contains("src=\"/blog/bundle/"), "{html}");
}

/// `renderTransforms` with a full base URL puts the config's `pathPrefix` on the URLs, as
/// the HTML `<base>` plugin does in 11ty, whatever the plugin's own `baseHref` is. The
/// expected files are real 11ty 3.1.8's.
#[test]
fn render_transforms_with_a_full_base_url_keeps_the_path_prefix() {
    if !has_node() {
        return;
    }
    let feed = r##"---
permalink: /feed.xml
---
{% set h %}<a href="/a//b/">x</a><a href="r/">r</a>{% endset %}{{ h | renderTransforms({url:"/p/",outputPath:"_site/p/index.html",inputPath:"./src/p.md"}, "https://e.com/") | safe }}
"##;
    let more = r##"---
permalink: /more.xml
---
{% set h %}<a href="/a/">1</a><a href="../r">2</a><a href="#h">3</a><a href="?q=1">4</a><a href="">5</a><a href="//cdn.example/x">6</a><a href="https://o.com/y">7</a><a href="mailto:a@b.c">8</a><a href="/blog/z/">9</a><a href="/a b/é?x=a b#c d">10</a><img src="/i.png" srcset="/a.png 1x, b.png 2x">{% endset %}
{% for base in ["https://e.com/", "https://e.com/sub/dir/", "https://e.com", "//e.com/", "/x/", "/", "x/"] %}{{ base }}
{{ h | renderTransforms({url:"/p/q/",outputPath:"_site/p/q/index.html",inputPath:"./src/p.md"}, base) | safe }}
{% endfor %}nourl
{{ h | renderTransforms({outputPath:"_site/p/index.html",inputPath:"./src/p.md"}, "https://e.com/") | safe }}
none
{{ h | renderTransforms({url:"/p/q/",outputPath:"_site/p/index.html",inputPath:"./src/p.md"}) | safe }}
"##;
    let feed_out = r##"<a href="https://e.com/blog/a/b/">x</a><a href="https://e.com/blog/p/r/">r</a>
"##;
    let more_out = r##"
https://e.com/
<a href="https://e.com/blog/a/">1</a><a href="https://e.com/blog/p/r">2</a><a href="https://e.com/blog/p/q/#h">3</a><a href="https://e.com/blog/p/q/">4</a><a href="https://e.com/blog/p/q/">5</a><a href="https://cdn.example/blog/x">6</a><a href="https://o.com/y">7</a><a href="mailto:a@b.c">8</a><a href="https://e.com/blog/blog/z/">9</a><a href="https://e.com/blog/a%20b/%C3%A9?x=a%20b#c%20d">10</a><img src="https://e.com/blog/i.png" srcset="https://e.com/blog/a.png 1x, https://e.com/blog/p/q/b.png 2x">
https://e.com/sub/dir/
<a href="https://e.com/blog/a/">1</a><a href="https://e.com/blog/p/r">2</a><a href="https://e.com/blog/p/q/#h">3</a><a href="https://e.com/blog/p/q/">4</a><a href="https://e.com/blog/p/q/">5</a><a href="https://cdn.example/blog/x">6</a><a href="https://o.com/y">7</a><a href="mailto:a@b.c">8</a><a href="https://e.com/blog/blog/z/">9</a><a href="https://e.com/blog/a%20b/%C3%A9?x=a%20b#c%20d">10</a><img src="https://e.com/blog/i.png" srcset="https://e.com/blog/a.png 1x, https://e.com/blog/p/q/b.png 2x">
https://e.com
<a href="https://e.com/blog/a/">1</a><a href="https://e.com/blog/p/r">2</a><a href="https://e.com/blog/p/q/#h">3</a><a href="https://e.com/blog/p/q/">4</a><a href="https://e.com/blog/p/q/">5</a><a href="https://cdn.example/blog/x">6</a><a href="https://o.com/y">7</a><a href="mailto:a@b.c">8</a><a href="https://e.com/blog/blog/z/">9</a><a href="https://e.com/blog/a%20b/%C3%A9?x=a%20b#c%20d">10</a><img src="https://e.com/blog/i.png" srcset="https://e.com/blog/a.png 1x, https://e.com/blog/p/q/b.png 2x">
//e.com/
<a href="/e.com/a/">1</a><a href="../r">2</a><a href="#h">3</a><a href="?q=1">4</a><a href=".">5</a><a href="//cdn.example/x">6</a><a href="https://o.com/y">7</a><a href="mailto:a@b.c">8</a><a href="/e.com/blog/z/">9</a><a href="/e.com/a b/é?x=a b#c d">10</a><img src="/e.com/i.png" srcset="/e.com/a.png 1x, b.png 2x">
/x/
<a href="/x/a/">1</a><a href="../r">2</a><a href="#h">3</a><a href="?q=1">4</a><a href=".">5</a><a href="//cdn.example/x">6</a><a href="https://o.com/y">7</a><a href="mailto:a@b.c">8</a><a href="/x/blog/z/">9</a><a href="/x/a b/é?x=a b#c d">10</a><img src="/x/i.png" srcset="/x/a.png 1x, b.png 2x">
/
<a href="/a/">1</a><a href="../r">2</a><a href="#h">3</a><a href="?q=1">4</a><a href=".">5</a><a href="//cdn.example/x">6</a><a href="https://o.com/y">7</a><a href="mailto:a@b.c">8</a><a href="/blog/z/">9</a><a href="/a b/é?x=a b#c d">10</a><img src="/i.png" srcset="/a.png 1x, b.png 2x">
x/
<a href="/x/a/">1</a><a href="../r">2</a><a href="#h">3</a><a href="?q=1">4</a><a href=".">5</a><a href="//cdn.example/x">6</a><a href="https://o.com/y">7</a><a href="mailto:a@b.c">8</a><a href="/x/blog/z/">9</a><a href="/x/a b/é?x=a b#c d">10</a><img src="/x/i.png" srcset="/x/a.png 1x, b.png 2x">
nourl
<a href="https://e.com/blog/a/">1</a><a href="https://e.com/blog/r">2</a><a href="https://e.com/blog/#h">3</a><a href="https://e.com/blog/?q=1">4</a><a href="https://e.com/blog/">5</a><a href="https://cdn.example/blog/x">6</a><a href="https://o.com/y">7</a><a href="mailto:a@b.c">8</a><a href="https://e.com/blog/blog/z/">9</a><a href="https://e.com/blog/a%20b/%C3%A9?x=a%20b#c%20d">10</a><img src="https://e.com/blog/i.png" srcset="https://e.com/blog/a.png 1x, https://e.com/blog/b.png 2x">
"##;
    // Without a base, the plugin's own `baseHref` decides.
    for (options, no_base) in [
        (
            "",
            r##"<a href="/blog/a/">1</a><a href="../r">2</a><a href="#h">3</a><a href="?q=1">4</a><a href=".">5</a><a href="//cdn.example/x">6</a><a href="https://o.com/y">7</a><a href="mailto:a@b.c">8</a><a href="/blog/blog/z/">9</a><a href="/blog/a b/é?x=a b#c d">10</a><img src="/blog/i.png" srcset="/blog/a.png 1x, b.png 2x">
"##,
        ),
        (
            ", { baseHref: \"\" }",
            r##"<a href="/a/">1</a><a href="../r">2</a><a href="#h">3</a><a href="?q=1">4</a><a href=".">5</a><a href="//cdn.example/x">6</a><a href="https://o.com/y">7</a><a href="mailto:a@b.c">8</a><a href="/blog/z/">9</a><a href="/a b/é?x=a b#c d">10</a><img src="/i.png" srcset="/a.png 1x, b.png 2x">
"##,
        ),
    ] {
        for prefix in ["/blog/", "blog"] {
            let config = format!(
                "module.exports = (c) => {{\n  c.addPlugin(c.resolvePlugin(\"@11ty/eleventy/html-base-plugin\"){options});\n  return {{ pathPrefix: \"{prefix}\", dir: {{ input: \"src\" }} }};\n}};\n"
            );
            let t = site(&[
                ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
                ("eleventy.config.js", &config),
                ("src/f.njk", feed),
                ("src/more.njk", more),
            ]);
            let o = run(t.path(), "build", &[]);
            let s = text(&o);
            assert!(o.status.success(), "{s}");
            let read = |p: &str| fs::read_to_string(t.path().join(p)).unwrap();
            assert_eq!(read("_site/feed.xml"), feed_out, "{options} {prefix}");
            assert_eq!(
                read("_site/more.xml"),
                format!("{more_out}none\n{no_base}"),
                "{options} {prefix}"
            );
        }
    }
}

/// 11ty's `inputPathToUrl` filter returns the content map's URL, which is `page.url` and so
/// carries no `pathPrefix`: a returned prefix doesn't change it and doesn't refuse the pages.
#[test]
fn a_returned_path_prefix_leaves_the_input_path_to_url_filter_alone() {
    if !has_node() {
        return;
    }
    let t = site(&[
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.add_plugin(\"inputpathtourl\");\n",
        ),
        (
            "eleventy.config.js",
            "module.exports = function () { return { pathPrefix: \"/sub/\", dir: { input: \"src\" } }; };\n",
        ),
        (
            "src/index.njk",
            "<a href=\"{{ 'about.njk' | inputPathToUrl }}\">a</a> <a href=\"{{ '/x/' | url }}\">x</a>",
        ),
        ("src/about.njk", "about"),
    ]);
    let o = run(t.path(), "build", &[]);
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    let html = std::fs::read_to_string(t.path().join("_site/index.html")).unwrap();
    assert_eq!(
        html, "<a href=\"/about/\">a</a> <a href=\"/sub/x/\">x</a>",
        "{out}"
    );
}

/// A build script's `--config` names a config outside the root: Node mode loads that one.
#[test]
fn node_mode_loads_the_config_the_build_script_names() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        (
            "package.json",
            "{\"scripts\":{\"build\":\"eleventy --config apps/site/eleventy.config.js\"},\"devDependencies\":{\"@11ty/eleventy\":\"3.1.8\"}}\n",
        ),
        (
            "apps/site/eleventy.config.js",
            "module.exports = function (c) {\n  c.addFilter(\"shout\", (s) => s.toUpperCase());\n  return { dir: { input: \"apps/site/src\" } };\n};\n",
        ),
        ("apps/site/src/index.njk", "{{ \"hi\" | shout }}"),
    ]);
    let o = run(t.path(), "build", &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "HI"
    );
}

/// Node mode with no config to load: pages are refused, not built without the config.
#[test]
fn node_mode_without_a_config_file_refuses_pages() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        ("package.json", "{}"),
        ("index.njk", "{{ \"hi\" | shout }}"),
    ]);
    let o = run(t.path(), "build", &[]);
    let out = text(&o);
    assert!(!o.status.success(), "{out}");
    assert!(out.contains("config-todo"), "{out}");
    assert!(!t.path().join("_site/index.html").exists(), "{out}");
}

/// The objects the `eleventy.config`, `eleventy.extensionmap` and `eleventy.directories`
/// handlers receive are kept and read while pages render: a member Brrrty doesn't model
/// refuses the page by name, never a silent `undefined` (brrrty#337).
#[test]
fn an_unmodelled_member_of_an_init_event_object_refuses_at_render_time() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        (
            "eleventy.config.js",
            r#"module.exports = function (c) {
  let cfg, map, dirs;
  c.on("eleventy.config", (x) => { cfg = x; });
  c.on("eleventy.extensionmap", (x) => { map = x; });
  c.on("eleventy.directories", (x) => { dirs = x; });
  c.addFilter("probe", (which) => String({ cfg, map, dirs }[which].neverModelled));
  c.addFilter("keys", (k) => map.getExtensionsFromKey(k).join(","));
  return { dir: { input: "src" } };
};"#,
        ),
        (
            "src/ok.njk",
            "{{ 'x' | keys }}|{{ '11ty.js' | keys }}|[{{ 'nope' | keys }}]",
        ),
    ]);
    let o = run(t.path(), "build", &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/ok/index.html")).unwrap(),
        "|11ty.js,11ty.cjs,11ty.mjs|[]"
    );
    for which in ["cfg", "map", "dirs"] {
        fs::write(
            t.path().join("src/bad.njk"),
            format!("{{{{ '{which}' | probe }}}}"),
        )
        .unwrap();
        let o = run(t.path(), "build", &[]);
        let out = text(&o);
        assert!(!o.status.success(), "{which}: {out}");
        assert!(
            out.contains("`neverModelled` is not supported by Brrrty yet"),
            "{which}: {out}"
        );
    }
}

#[test]
fn an_async_nunjucks_filter_reading_this_env_reports_its_own_refusal() {
    if !has_node() {
        return;
    }
    let (_t, o) = build_with(
        &[
            (
                "eleventy.config.js",
                "module.exports = function (c) {\n  c.addNunjucksAsyncFilter(\"af\", function (s, cb) { cb(null, s + String(this.env)); });\n  return { dir: { input: \"src\" } };\n};\n",
            ),
            ("src/index.njk", "{{ 'b' | af }}"),
        ],
        &[],
    );
    let s = text(&o);
    assert!(s.contains("this.env"), "{s}");
    assert!(s.contains("eleventy.config.js"), "{s}");
    assert!(!s.contains("js-data-impure"), "{s}");
    assert!(!s.contains("brrrty-worker"), "{s}");
}

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for e in fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let target = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_tree(&e.path(), &target);
        } else {
            fs::copy(e.path(), target).unwrap();
        }
    }
}

/// Every file under `dir` outside `node_modules`, relative to it, sorted.
fn files_outside_node_modules(dir: &Path, rel: &Path, out: &mut Vec<String>) {
    for e in fs::read_dir(dir).unwrap() {
        let e = e.unwrap();
        let name = e.file_name();
        if name == "node_modules" {
            continue;
        }
        let r = rel.join(&name);
        if e.file_type().unwrap().is_dir() {
            files_outside_node_modules(&e.path(), &r, out);
        } else {
            out.push(r.display().to_string());
        }
    }
    out.sort();
}

/// `brrrty doctor` writes nothing: a site with `eleventyImageTransformPlugin` and a remote
/// `<img>` leaves no `.cache` (eleventy-fetch) and no image files in the output folder.
#[test]
fn doctor_writes_no_files_for_the_image_plugin_with_a_remote_image() {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    if !has_node() {
        return;
    }
    if node_version::older_than(22, 0, "the installed eleventy-img and its packages need it") {
        return;
    }
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/eleventy-img");
    let png = fs::read(fixture.join("expected/img/sFuQdgu1q2-32.png")).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut s) = stream else { continue };
            let png = png.clone();
            std::thread::spawn(move || {
                let mut buf = [0u8; 4096];
                let _ = s.read(&mut buf);
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    png.len()
                );
                let _ = s.write_all(head.as_bytes());
                let _ = s.write_all(&png);
            });
        }
    });
    let t = tempfile::tempdir().unwrap();
    copy_tree(&fixture.join("site"), t.path());
    fs::write(
        t.path().join("src/remote.njk"),
        format!("<img src=\"http://127.0.0.1:{port}/a.png\" alt=\"\">\n"),
    )
    .unwrap();
    let mut before = Vec::new();
    files_outside_node_modules(t.path(), Path::new(""), &mut before);
    let o = run(t.path(), "doctor", &[]);
    assert!(o.status.success(), "{}", text(&o));
    let s = text(&o);
    assert!(o.status.success(), "{s}");
    let mut after = Vec::new();
    files_outside_node_modules(t.path(), Path::new(""), &mut after);
    assert_eq!(before, after, "doctor wrote files:\n{s}");
}

/// A global `eleventyComputed` function reads each collection item's raw
/// source with `await item.template.read()`, as a backlinks plugin does:
/// `{ content }` is the body without the front matter.
#[test]
fn a_computed_function_reads_the_raw_source_of_collection_items() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (eleventyConfig) {
  eleventyConfig.addCollection("notes", (c) => c.getAll().filter((t) => t.filePathStem.startsWith("/notes/")));
  return { dir: { input: "src" } };
};
"#;
    let computed = r#"module.exports = {
  async rawLength(data) {
    if (!data.page.filePathStem.startsWith("/notes/")) return;
    let n = 0;
    for (const note of data.collections.notes) {
      const { content } = await note.template.read();
      n += content.length;
    }
    return n;
  },
};
"#;
    let (t, o) = build_with(
        &[
            ("eleventy.config.js", config),
            ("src/_data/eleventyComputed.js", computed),
            ("src/notes/a.md", "---\ntitle: A\n---\nlinks to [[b]]\n"),
            (
                "src/notes/b.md",
                "---\ntitle: B\n---\nhello {{ rawLength }}\n",
            ),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    // "links to [[b]]\n" is 15 characters, "hello {{ rawLength }}\n" is 22.
    let b = fs::read_to_string(t.path().join("_site/notes/b/index.html")).unwrap();
    assert!(b.contains("hello 37"), "{b}");
}

/// Only `read()` of an item's `template` is supported: any other member
/// still refuses the page, with a message that says so.
#[test]
fn reading_another_member_of_an_items_template_is_refused() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (eleventyConfig) {
  eleventyConfig.addFilter("inc", (all) => all[0].template.inputContent);
  return { dir: { input: "src" } };
};
"#;
    let (_t, o) = build_with(
        &[
            ("eleventy.config.js", config),
            ("src/a.md", "a\n"),
            ("src/nav.njk", "{{ collections.all | inc }}"),
        ],
        &[],
    );
    assert!(!o.status.success(), "{}", text(&o));
    assert!(
        text(&o).contains("reads `template.inputContent` of a collection item"),
        "{}",
        text(&o)
    );
}

/// `template.read()` gives the file as it is on disk, before any
/// preprocessor changed the page's text (`page.rawInput` is after them).
#[test]
fn template_read_gives_the_source_before_preprocessors() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (c) {
  c.addPreprocessor("up", "md", (data, content) => content.toUpperCase());
  c.addFilter("raw", async (all) => (await all[0].template.read()).content);
  return { dir: { input: "src" } };
};
"#;
    let (t, o) = build_with(
        &[
            ("eleventy.config.js", config),
            ("src/a.md", "---\ntitle: A\n---\nhello\n"),
            ("src/nav.njk", "{{ collections.all | raw }}"),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    let n = fs::read_to_string(t.path().join("_site/nav/index.html")).unwrap();
    assert_eq!(n, "hello\n", "{n}");
}

/// A member of `read()`'s result Brrrty doesn't carry (`excerpt`) refuses
/// the page, and names it.
#[test]
fn reading_an_uncarried_member_of_template_read_is_refused() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (c) {
  c.addFilter("ex", async (all) => (await all[0].template.read()).excerpt);
  return { dir: { input: "src" } };
};
"#;
    let (_t, o) = build_with(
        &[
            ("eleventy.config.js", config),
            ("src/a.md", "a\n"),
            ("src/nav.njk", "{{ collections.all | ex }}"),
        ],
        &[],
    );
    assert!(!o.status.success(), "{}", text(&o));
    assert!(
        text(&o).contains("`template.read().excerpt`"),
        "{}",
        text(&o)
    );
}

#[test]
fn get_collections_returns_the_collections_added_so_far() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            (
                "eleventy.config.js",
                r#"module.exports = function (eleventyConfig) {
  const before = Object.keys(eleventyConfig.getCollections()).length;
  eleventyConfig.addCollection("posts", (api) => api.getAll());
  const names = Object.keys(eleventyConfig.getCollections());
  eleventyConfig.addGlobalData("names", before + ":" + names.join(","));
};"#,
            ),
            ("index.njk", "---\n---\n{{ names }}\n"),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    let s = fs::read_to_string(t.path().join("_site/index.html")).unwrap();
    assert!(s.contains("0:posts"), "{s}");
}

/// A filter that returns a `URL` prints as its `href`, in Nunjucks and Liquid, as 11ty does
/// (brrrty#481).
#[test]
fn a_url_a_filter_returns_prints_as_its_href() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            (
                "eleventy.config.js",
                "module.exports = (c) => {\n  c.addFilter(\"abs\", (p) => new URL(p, \"https://example.com\"));\n  return { dir: { input: \"src\" } };\n};\n",
            ),
            ("src/a.njk", "<a href=\"{{ \"/x/\" | abs }}\">x</a>"),
            ("src/b.liquid", "<a href=\"{{ \"/x/\" | abs }}\">x</a>"),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    for page in ["a", "b"] {
        let html = fs::read_to_string(t.path().join(format!("_site/{page}/index.html"))).unwrap();
        assert_eq!(html, "<a href=\"https://example.com/x/\">x</a>", "{page}");
    }
}

/// A `URL` that a second filter takes is still the object there (`.pathname`), which Brrrty
/// can't hand on exactly, so the chain is refused rather than written as text.
#[test]
fn a_url_handed_to_another_filter_is_still_refused() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            (
                "eleventy.config.js",
                "module.exports = (c) => {\n  c.addFilter(\"abs\", (p) => new URL(p, \"https://example.com\"));\n  c.addFilter(\"path\", (u) => u.pathname);\n  return { dir: { input: \"src\" } };\n};\n",
            ),
            ("src/a.njk", "{{ \"/x/\" | abs | path }}"),
        ],
        &[],
    );
    assert!(!o.status.success(), "{}", text(&o));
    assert!(text(&o).contains("URL"), "{}", text(&o));
    assert!(!t.path().join("_site/a/index.html").exists());
}

/// A `URL` a filter returns is only safe to print: every other use of it (a property, a second
/// filter, `set`/`assign` then a property) is 11ty's object, so Brrrty refuses the page naming
/// `URL` and never writes the empty `[]` (brrrty#481, bounce 1).
#[test]
fn a_url_a_filter_returns_is_refused_unless_printed() {
    if !has_node() {
        return;
    }
    let cases = [
        ("a.liquid", "[{{ \"/x/\" | abs | path }}]"),
        (
            "b.liquid",
            "{% assign u = \"/x/\" | abs %}[{{ u.pathname }}]",
        ),
        ("c.njk", "{% set u = \"/x/\" | abs %}[{{ u.pathname }}]"),
        ("d.njk", "[{{ (\"/x/\" | abs).pathname }}]"),
        ("e.njk", "[{{ \"/x/\" | abs | path }}]"),
        ("f.liquid", "[{{ \"/x/\" | abs | size }}]"),
        ("g.njk", "[{{ \"/x/\" | abs | length }}]"),
        ("h.liquid", "[{{ \"/x/\" | abs | split: \"/\" | size }}]"),
        ("i.njk", "{% set u = \"/x/\" | abs %}[{{ u | path }}]"),
        ("j.liquid", "{% assign u = \"/x/\" | abs %}[{{ u | path }}]"),
        (
            "k.njk",
            "{% set u = \"/x/\" | abs %}{% if u == \"https://example.com/x/\" %}[same]{% endif %}",
        ),
    ];
    for (name, source) in cases {
        let (t, o) = build_with(
            &[
                (
                    "eleventy.config.js",
                    "module.exports = (c) => {\n  c.addFilter(\"abs\", (p) => new URL(p, \"https://example.com\"));\n  c.addFilter(\"path\", (u) => u.pathname);\n  return { dir: { input: \"src\" } };\n};\n",
                ),
                (&format!("src/{name}"), source),
            ],
            &[],
        );
        let stem = name.split('.').next().unwrap();
        let out = t.path().join(format!("_site/{stem}/index.html"));
        // 11ty writes `[/x/]` (or, for a comparison of the object, no match); Brrrty never
        // writes `[]` and never writes a page it can't stand behind.
        assert!(
            !o.status.success() && !out.exists() && text(&o).contains("URL"),
            "{name}: status {:?}, wrote {:?}\n{}",
            o.status,
            fs::read_to_string(&out).ok(),
            text(&o)
        );
    }
}

#[test]
fn event_handlers_get_the_configs_dir_not_the_command_line_output() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            (
                "eleventy.config.js",
                "const fs = require(\"fs\"), path = require(\"path\");\nmodule.exports = function (c) {\n  c.on(\"eleventy.after\", ({ dir, directories }) => {\n    fs.mkdirSync(dir.output, { recursive: true });\n    fs.writeFileSync(path.join(dir.output, \"hook.txt\"), \"hi\\n\");\n    fs.writeFileSync(\"dirs.txt\", directories.output + \"\\n\");\n  });\n};\n",
            ),
            ("index.md", "hello"),
        ],
        &["--output", "out"],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert!(
        t.path().join("_site/hook.txt").exists(),
        "hook.txt not in _site"
    );
    assert!(!t.path().join("out/hook.txt").exists(), "hook.txt in out");
    assert!(t.path().join("out/index.html").exists());
    let d = std::fs::read_to_string(t.path().join("dirs.txt")).unwrap();
    assert_eq!(d.trim(), "./out/");
}

#[test]
fn event_dir_is_the_configs_own_dir_object() {
    if !has_node() {
        return;
    }
    let cfg = "const fs = require(\"fs\");\nmodule.exports = function (c) {\n  c.setOutputDirectory(\"dist\");\n  c.on(\"eleventy.after\", ({ dir, directories }) => {\n    fs.writeFileSync(\"ev.json\", JSON.stringify({ dir, same: dir === c.dir, cfg: c.dir, out: directories.output }));\n  });\n  return { dir: { output: \"ret\" } };\n};\n";
    for (args, want_out) in [(vec![], "./ret/"), (vec!["--output", "out"], "./out/")] {
        let (t, o) = build_with(&[("eleventy.config.js", cfg), ("index.md", "hello")], &args);
        assert!(o.status.success(), "{}", text(&o));
        let v: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(t.path().join("ev.json")).unwrap())
                .unwrap();
        assert_eq!(v["dir"], v["cfg"], "event dir differs from userConfig.dir");
        assert_eq!(v["same"], true, "event dir is not userConfig.dir itself");
        assert_eq!(v["dir"]["output"], "ret");
        assert_eq!(v["out"], want_out);
    }
}

const UNDEFINED_PAGINATION_CONFIG: &str = r#"module.exports = function (c) {
  c.addCollection("notes", (api) => api.getFilteredByGlob("src/n/*.md"));
  return { dir: { input: "src" } };
};
"#;

/// A page that paginates a collection that no template tags and the loaded JS
/// config doesn't add paginates nothing: 11ty writes no pages for it, and the
/// other pages that read `collections` build.
#[test]
fn js_config_undefined_paginated_collection_writes_no_pages() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
            (".eleventy.js", UNDEFINED_PAGINATION_CONFIG),
            ("src/n/a.md", "---\ntags: [personal]\n---\nhi\n"),
            (
                "src/p.njk",
                "---\npagination:\n  data: collections.photos\n  size: 2\n  alias: posts\npermalink: \"/photos/{{ pagination.pageNumber }}/\"\n---\n{% for p in posts %}{{ p.url }}{% endfor %}\n",
            ),
            ("src/c.njk", "{{ collections.notes | length }}"),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/c/index.html")).unwrap(),
        "1"
    );
    assert!(!t.path().join("_site/photos").exists());
}

/// A collection the JS config adds still paginates.
#[test]
fn js_config_added_collection_still_paginates() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
            (".eleventy.js", UNDEFINED_PAGINATION_CONFIG),
            ("src/n/a.md", "---\ntags: [personal]\n---\nhi\n"),
            (
                "src/p.njk",
                "---\npagination:\n  data: collections.notes\n  size: 2\n  alias: posts\npermalink: \"/notes/{{ pagination.pageNumber }}/\"\n---\n{% for p in posts %}{{ p.url }}{% endfor %}\n",
            ),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/notes/0/index.html")).unwrap(),
        "/n/a/\n"
    );
}

/// `generatePageOnEmptyData` still writes one empty page for a collection
/// nothing defines, as it does for any empty paginated data.
#[test]
fn js_config_undefined_collection_with_generate_page_on_empty_data() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
            (".eleventy.js", UNDEFINED_PAGINATION_CONFIG),
            (
                "src/p.njk",
                "---\npagination:\n  data: collections.photos\n  size: 2\n  alias: posts\n  generatePageOnEmptyData: true\npermalink: \"/photos/{{ pagination.pageNumber }}/\"\n---\nn={{ posts | length }}\n",
            ),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/photos/0/index.html")).unwrap(),
        "n=0\n"
    );
}

/// A Nunjucks `sort` attribute path may go through an item's
/// `template.parsed` (`path.parse(inputPath)`): the pages come out in the
/// order of the files' base names. Any other `template` member refuses.
#[test]
fn sort_by_an_items_template_parsed_name() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (eleventyConfig) {
  eleventyConfig.addCollection("projs", (api) => api.getFilteredByGlob("src/p/*.md"));
  return { dir: { input: "src" } };
};
"#;
    let files = |attr: &str| {
        vec![
            ("eleventy.config.js".to_string(), config.to_string()),
            (
                "src/p/b.md".to_string(),
                "---\ntitle: B\n---\nb\n".to_string(),
            ),
            (
                "src/p/a.md".to_string(),
                "---\ntitle: A\n---\na\n".to_string(),
            ),
            (
                "src/index.njk".to_string(),
                format!(
                    "{{% for p in collections.projs | sort(false, true, \"{attr}\") %}}[{{{{ p.url }}}}]{{% endfor %}}"
                ),
            ),
        ]
    };
    let run_with = |attr: &str| {
        let owned = files(attr);
        let borrowed: Vec<(&str, &str)> = owned
            .iter()
            .map(|(a, b)| (a.as_str(), b.as_str()))
            .collect();
        build_with(&borrowed, &[])
    };
    let (t, o) = run_with("template.parsed.name");
    assert!(o.status.success(), "{}", text(&o));
    let html = fs::read_to_string(t.path().join("_site/index.html")).unwrap();
    assert_eq!(html.trim(), "[/p/a/][/p/b/]");
    let (_t, o) = run_with("template.parsed.base");
    assert!(o.status.success(), "{}", text(&o));
    let (_t, o) = run_with("template.inputContent");
    assert!(!o.status.success(), "{}", text(&o));
    assert!(
        text(&o).contains("`template` of a collection item"),
        "{}",
        text(&o)
    );
}

/// An item's `template.parsed` reads the same in every engine and path, not
/// only in a Nunjucks `sort` attribute: member access in Nunjucks and a
/// `sort:` path in Liquid. Any other `template` member still refuses, and
/// the refusal says what is supported.
#[test]
fn an_items_template_parsed_reads_in_every_engine() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (eleventyConfig) {
  eleventyConfig.addCollection("projs", (api) => api.getFilteredByGlob("src/p/*.md"));
  return { dir: { input: "src" } };
};
"#;
    let run_with = |name: &str, body: &str| {
        let owned = [
            ("eleventy.config.js", config),
            ("src/p/a.tar.md", "---\ntitle: A\n---\na\n"),
            ("src/p/b.md", "---\ntitle: B\n---\nb\n"),
            (name, body),
        ];
        build_with(&owned, &[])
    };
    let (t, o) = run_with(
        "src/index.njk",
        "{% for p in collections.projs %}[{{ p.template.parsed.name }}]{% endfor %}",
    );
    assert!(o.status.success(), "{}", text(&o));
    let html = fs::read_to_string(t.path().join("_site/index.html")).unwrap();
    assert_eq!(html.trim(), "[a.tar][b]");
    let (t, o) = run_with(
        "src/index.liquid",
        "{% assign s = collections.projs | sort: \"template.parsed.name\" %}{% for p in s %}[{{ p.url }}]{% endfor %}",
    );
    assert!(o.status.success(), "{}", text(&o));
    let html = fs::read_to_string(t.path().join("_site/index.html")).unwrap();
    assert_eq!(html.trim(), "[/p/a.tar/][/p/b/]");
    let (_t, o) = run_with(
        "src/index.njk",
        "{% for p in collections.projs %}{{ p.template.inputContent }}{% endfor %}",
    );
    assert!(!o.status.success(), "{}", text(&o));
    let out = text(&o);
    assert!(out.contains("`template` of a collection item"), "{out}");
    assert!(out.contains("`template.parsed`"), "{out}");
}

/// An item's `template.fileSlugStr` is the item's `page.fileSlug`, in Nunjucks
/// and Liquid.
#[test]
fn an_items_template_file_slug_str_is_its_file_slug() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (eleventyConfig) {
  eleventyConfig.addCollection("sections", (api) => api.getFilteredByGlob("src/sections/*.md"));
  return { dir: { input: "src" } };
};
"#;
    for (name, body) in [
        (
            "src/index.njk",
            "{% for s in collections.sections %}<section id=\"{{ s.template.fileSlugStr }}\">{{ s.page.fileSlug }}</section>{% endfor %}",
        ),
        (
            "src/index.liquid",
            "{% for s in collections.sections %}<section id=\"{{ s.template.fileSlugStr }}\">{{ s.page.fileSlug }}</section>{% endfor %}",
        ),
    ] {
        let owned = [
            ("eleventy.config.js", config),
            ("src/sections/one.md", "---\ntitle: One\n---\nSec one\n"),
            ("src/sections/two.md", "---\ntitle: Two\n---\nSec two\n"),
            (name, body),
        ];
        let (t, o) = build_with(&owned, &[]);
        assert!(o.status.success(), "{name}: {}", text(&o));
        let html = fs::read_to_string(t.path().join("_site/index.html")).unwrap();
        assert_eq!(
            html.trim(),
            "<section id=\"one\">one</section><section id=\"two\">two</section>",
            "{name}"
        );
    }
}

#[test]
fn liquid_property_filters_read_an_items_template_parsed() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (eleventyConfig) {
  eleventyConfig.addCollection("projs", (api) => api.getFilteredByGlob("src/p/*.md"));
  return { dir: { input: "src" } };
};
"#;
    let run = |body: &str| {
        let owned = [
            ("eleventy.config.js", config),
            ("src/p/a.tar.md", "---\ntitle: A\n---\na\n"),
            ("src/p/b.md", "---\ntitle: B\n---\nb\n"),
            ("src/index.liquid", body),
        ];
        let (t, o) = build_with(&owned, &[]);
        assert!(o.status.success(), "{}", text(&o));
        fs::read_to_string(t.path().join("_site/index.html")).unwrap()
    };
    for (body, want) in [
        (
            "{% assign s = collections.projs | where: \"template.parsed.name\", \"b\" %}{% for p in s %}[{{ p.url }}]{% endfor %}",
            "[/p/b/]",
        ),
        (
            "{% assign s = collections.projs | find: \"template.parsed.name\", \"b\" %}[{{ s.url }}]",
            "[/p/b/]",
        ),
        (
            "{% assign g = collections.projs | group_by: \"template.parsed.ext\" %}{% for x in g %}[{{ x.name }}:{{ x.items.size }}]{% endfor %}",
            "[.md:2]",
        ),
    ] {
        assert_eq!(run(body).trim(), want, "{body}");
    }
}

/// `getFilteredByGlob` with brace alternatives (`{blog,docs}`) matches each
/// alternative, and a collection built from it can be paginated.
#[test]
fn js_get_filtered_by_glob_braces() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = (c) => {
  c.addCollection("m", (api) => api.getFilteredByGlob("content/uk/{blog,docs}/*.md").map((i) => ({ data: i.data, url: i.url, stubUrl: "/en" + i.url })));
  return { dir: { input: "." , output: "dist" } };
};
"#;
    let (t, o) = build_with(
        &[
            ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
            ("eleventy.config.js", config),
            ("content/uk/blog/a.md", "---\ndate: 2022-01-01\n---\na\n"),
            ("content/uk/other/b.md", "---\ndate: 2022-01-01\n---\nb\n"),
            (
                "src/stubs.njk",
                "---\npagination:\n  data: collections.m\n  size: 1\n  alias: item\npermalink: \"{{ item.stubUrl }}\"\n---\nstub {{ item.url }}\n",
            ),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    let dir = ["dist", "_site"]
        .iter()
        .map(|d| t.path().join(d))
        .find(|d| d.exists())
        .unwrap();
    let stub = fs::read_to_string(dir.join("en/content/uk/blog/a/index.html")).unwrap();
    assert!(stub.contains("stub /content/uk/blog/a/"), "{stub}");
    assert!(!dir.join("en/content/uk/other/b/index.html").exists());
}

/// `getFilteredByGlob("blog/{,**/}*.md")` (this folder and every subfolder)
/// matches both a page and a nested page.
#[test]
fn js_get_filtered_by_glob_empty_brace_alternative() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = (c) => {
  c.addCollection("posts", (api) => api.getFilteredByGlob("blog/{,**/}*.md"));
  return { dir: { input: "." } };
};
"#;
    let (t, o) = build_with(
        &[
            ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
            ("eleventy.config.js", config),
            ("blog/a.md", "---\n---\nA\n"),
            ("blog/sub/b.md", "---\n---\nB\n"),
            (
                "list.njk",
                "---\npermalink: list.txt\n---\n{% for p in collections.posts %}{{ p.url }}\n{% endfor %}",
            ),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    let list = fs::read_to_string(t.path().join("_site/list.txt")).unwrap();
    assert!(list.contains("/blog/a/"), "{list}");
    assert!(list.contains("/blog/sub/b/"), "{list}");
}

// 11ty merges the config's collections over the built-in ones, so
// `addCollection("all", ...)` replaces `collections.all`.
#[test]
fn add_collection_all_replaces_the_built_in_all() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            (
                "eleventy.config.js",
                "module.exports = c => { c.addCollection(\"all\", col => col.getFilteredByGlob(\"src/posts/*.md\").reverse()); return { dir: { input: \"src\" } }; };\n",
            ),
            ("src/posts/p.md", "---\ntitle: P\n---\n"),
            (
                "src/index.njk",
                "---\ntitle: Index\n---\n{% for s in collections.all %}{{ s.data.title }}|{% endfor %}",
            ),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html"))
            .unwrap()
            .trim(),
        "P|"
    );
}

const ALL_CONFIG: &str = "module.exports = c => { c.addCollection(\"all\", col => col.getFilteredByGlob(\"src/posts/*.md\").reverse()); return { dir: { input: \"src\" } }; };\n";

// Paginating `collections.all` reads the config's `all`, after the posts.
#[test]
fn paginating_a_config_all_collection() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            ("eleventy.config.js", ALL_CONFIG),
            ("src/posts/a.md", "---\ndate: 2020-01-01\ntitle: A\n---\n"),
            ("src/posts/b.md", "---\ndate: 2020-01-02\ntitle: B\n---\n"),
            (
                "src/list.njk",
                "---\npagination:\n  data: collections.all\n  size: 1\npermalink: \"list/{{ pagination.pageNumber }}/\"\n---\n{% for p in pagination.items %}{{ p.data.title }}{% endfor %}",
            ),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    let read = |f: &str| {
        fs::read_to_string(t.path().join(f))
            .unwrap()
            .trim()
            .to_string()
    };
    assert_eq!(read("_site/list/0/index.html"), "B");
    assert_eq!(read("_site/list/1/index.html"), "A");
}

// Paginating `collections` itself lists the config's `all` too.
#[test]
fn paginating_collections_sees_the_config_all() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            ("eleventy.config.js", ALL_CONFIG),
            ("src/posts/a.md", "---\ntags: t\n---\nA"),
            (
                "src/k.njk",
                "---\npagination:\n  data: collections\n  size: 1\npermalink: \"k/{{ pagination.pageNumber }}/\"\n---\n{{ pagination.items[0] }}:{{ collections.all.length }}",
            ),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    let all: String = (0..3)
        .filter_map(|i| fs::read_to_string(t.path().join(format!("_site/k/{i}/index.html"))).ok())
        .collect();
    assert!(all.contains("all:1"), "{all}");
}

#[test]
fn get_filters_shortcodes_and_paired_shortcodes_return_what_is_registered() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            (
                "eleventy.config.mjs",
                r#"export default function (eleventyConfig) {
  eleventyConfig.addFilter("shout", (s) => String(s).toUpperCase());
  eleventyConfig.addShortcode("hi", () => "hello");
  eleventyConfig.addPairedShortcode("wrap", (c) => `<b>${c}</b>`);
  const f = eleventyConfig.getFilters();
  const s = eleventyConfig.getShortcodes();
  const p = eleventyConfig.getPairedShortcodes();
  eleventyConfig.addGlobalData("seen", Object.keys(f).concat(Object.keys(s), Object.keys(p)).join(","));
}
"#,
            ),
            ("i.njk", r#"{{ "a" | shout }} {% hi %} seen={{ seen }}"#),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    let html = fs::read_to_string(t.path().join("_site/i/index.html")).unwrap();
    for name in ["shout", "hi", "wrap"] {
        assert!(html.contains(name), "{html}");
    }
}

/// 11ty's `getFilters()`, `getShortcodes()` and `getPairedShortcodes()` hold only what the
/// universal methods registered; engine-specific registrations stay out. `getFilter(name)` is
/// the universal filter, else a JavaScript function, and never an engine-only filter.
#[test]
fn get_filters_leave_out_engine_specific_registrations() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            (
                "eleventy.config.mjs",
                r#"export default function (eleventyConfig) {
  eleventyConfig.addNunjucksFilter("njkOnly", (s) => s);
  eleventyConfig.addJavaScriptFunction("jsOnly", (s) => s);
  eleventyConfig.addLiquidShortcode("liqOnly", () => "x");
  eleventyConfig.addPairedNunjucksShortcode("pairedNjkOnly", (c) => c);
  eleventyConfig.addFilter("uni", (s) => s);
  const keys = (o) => Object.keys(o).filter((k) => ["njkOnly", "jsOnly", "liqOnly", "pairedNjkOnly", "uni"].includes(k)).join("+");
  eleventyConfig.addGlobalData("f", keys(eleventyConfig.getFilters()));
  eleventyConfig.addGlobalData("s", keys(eleventyConfig.getShortcodes()));
  eleventyConfig.addGlobalData("p", keys(eleventyConfig.getPairedShortcodes()));
  eleventyConfig.addGlobalData("g", ["njkOnly", "jsOnly", "uni"].map((n) => n + ":" + typeof eleventyConfig.getFilter(n)).join(","));
}
"#,
            ),
            (
                "i.njk",
                r#"f=[{{ f }}] s=[{{ s }}] p=[{{ p }}] g=[{{ g }}]"#,
            ),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    let html = fs::read_to_string(t.path().join("_site/i/index.html")).unwrap();
    assert!(html.contains("f=[uni] s=[] p=[]"), "{html}");
    assert!(
        html.contains("g=[njkOnly:undefined,jsOnly:function,uni:function]"),
        "{html}"
    );
}

/// An `addExtension` engine whose `compileOptions.permalink` is a function (eleventy-plugin-vento):
/// 11ty calls it with the permalink and the input path; a function it returns is called with the
/// page's data, and its value is the permalink.
#[test]
fn extension_compile_options_permalink_function_places_pages() {
    if !has_node() {
        return;
    }
    let cfg = r#"export default function (eleventyConfig) {
  eleventyConfig.addTemplateFormats("vto");
  eleventyConfig.addExtension("vto", {
    compile: (src) => async (data) => src.replace("NAME", data.name),
    compileOptions: {
      permalink: async (p, inputPath) =>
        typeof p === "string" && p.includes("NAME") ? async (data) => p.replace("NAME", data.name) : p,
    },
  });
}
"#;
    let t = site(&[
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        ("eleventy.config.mjs", cfg),
        ("a.vto", "---\nname: x\npermalink: /p/NAME/\n---\nhi NAME\n"),
        ("b.vto", "---\npermalink: /plain/\n---\nb\n"),
    ]);
    let o = run(t.path(), "build", &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/p/x/index.html")).unwrap(),
        "hi x\n"
    );
    assert_eq!(
        fs::read_to_string(t.path().join("_site/plain/index.html")).unwrap(),
        "b\n"
    );
}

/// 11ty's bundle plugin registers `getBundle` and `getBundleFileUrl` as universal shortcodes, and
/// a paired shortcode per `addBundle` name: `getShortcodes()` and `getPairedShortcodes()` list
/// them (probed in 11ty 3.1.8: corpus `probes/shortcodes-list` and `shortcodes-list-bundle`).
#[test]
fn get_shortcodes_lists_the_bundle_plugins_shortcodes() {
    if !has_node() {
        return;
    }
    for (first, want) in [
        ("", "getBundle,getBundleFileUrl|"),
        (
            "eleventyConfig.addBundle(\"css\");\n  ",
            "getBundle,getBundleFileUrl|css",
        ),
    ] {
        let cfg = format!(
            r#"module.exports = function (eleventyConfig) {{
  {first}const single = Object.keys(eleventyConfig.getShortcodes()).sort().join(",");
  const paired = Object.keys(eleventyConfig.getPairedShortcodes()).sort().join(",");
  eleventyConfig.addGlobalData("seen", single + "|" + paired);
}};
"#
        );
        let t = site(&[
            (
                "brrrty.config.rhai",
                "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
            ),
            ("eleventy.config.js", &cfg),
            ("index.njk", "{{ seen }}"),
            ("package.json", "{}"),
        ]);
        let o = run(t.path(), "build", &[]);
        assert!(o.status.success(), "{}", text(&o));
        assert_eq!(
            fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
            want
        );
    }
}

/// An engine that reads `getShortcodes()` while the config loads (eleventy-plugin-vento) and calls
/// `getBundle` while rendering prints what the page collected, as 11ty does.
#[test]
fn an_extension_can_call_the_bundle_shortcode_from_get_shortcodes() {
    if !has_node() {
        return;
    }
    let cfg = r#"module.exports = function (eleventyConfig) {
  eleventyConfig.addBundle("css");
  const tags = eleventyConfig.getShortcodes();
  eleventyConfig.addTemplateFormats("vto");
  eleventyConfig.addExtension("vto", {
    compile: (src) => async (data) => src.replace("BUNDLE", String(tags.getBundle("css"))),
  });
};
"#;
    let t = site(&[
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        ("eleventy.config.js", cfg),
        ("_includes/l.vto", "<style>BUNDLE</style>|"),
        (
            "index.njk",
            "---\nlayout: l.vto\n---\n{% css %}a{b:c}{% endcss %}",
        ),
        ("package.json", "{}"),
    ]);
    let o = run(t.path(), "build", &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "<style>a{b:c}</style>|"
    );
}

/// An `addExtension` `compileOptions.permalink` function is also called for a page with no
/// `permalink`, with `undefined` and the input path: a string it returns is the page's permalink,
/// `undefined` leaves the default, and a function it returns is called with the page's data.
#[test]
fn extension_compile_options_permalink_function_places_pages_without_permalink() {
    if !has_node() {
        return;
    }
    let cfg = r#"export default function (eleventyConfig) {
  eleventyConfig.addTemplateFormats("foo");
  eleventyConfig.addExtension("foo", {
    outputFileExtension: "css",
    compile: (content) => () => content.toUpperCase(),
    compileOptions: {
      permalink: (contents, inputPath) => {
        if (inputPath.includes("/keep/")) return undefined;
        if (inputPath.includes("/fn/")) return (data) => "built/" + data.page.fileSlug + ".css";
        return inputPath.replace("./src/css/", "build/css/").replace("foo", "min.css");
      },
    },
  });
  return { dir: { input: "src" } };
}
"#;
    let t = site(&[
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        ("eleventy.config.mjs", cfg),
        ("src/css/main.foo", "a{b:c}\n"),
        ("src/keep/k.foo", "k{l:m}\n"),
        ("src/fn/f.foo", "f{g:h}\n"),
    ]);
    let o = run(t.path(), "build", &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/build/css/main.min.css")).unwrap(),
        "A{B:C}\n"
    );
    assert!(t.path().join("_site/keep/k.css").exists());
    assert!(t.path().join("_site/built/f.css").exists());
}

/// A permalink that only `eleventyComputed` gives, as `false` (a plugin that keeps pages outside
/// some folders out of the output), does not stop a page of an extension whose
/// `compileOptions.permalink` is a function: 11ty gives that function `undefined`, and the page
/// gets its default permalink (probed: corpus `probes/ext-hook-false`). A page the function
/// gives `false`, or of an extension with no such function, stays unwritten.
#[test]
fn computed_permalink_false_does_not_stop_a_page_of_an_extension_with_a_permalink_function() {
    if !has_node() {
        return;
    }
    let cfg = r#"export default function (eleventyConfig) {
  eleventyConfig.addTemplateFormats("foo");
  eleventyConfig.addExtension("foo", {
    outputFileExtension: "css",
    compile: (content) => () => content.toUpperCase(),
    compileOptions: {
      permalink: (contents, inputPath) => {
        if (inputPath.includes("/_")) return false;
      },
    },
  });
  eleventyConfig.addTemplateFormats("bar");
  eleventyConfig.addExtension("bar", {
    outputFileExtension: "css",
    compile: (content) => () => content.toUpperCase(),
  });
  eleventyConfig.addGlobalData("eleventyComputed.permalink", () => (data) => {
    return data.page.filePathStem.startsWith("/h1/") ? false : undefined;
  });
  return { dir: { input: "src" } };
}
"#;
    let t = site(&[
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        ("eleventy.config.mjs", cfg),
        ("src/h1/y.foo", "y{z:z}\n"),
        ("src/h1/_u.foo", "u{u:u}\n"),
        ("src/h1/w.bar", "w{w:w}\n"),
    ]);
    let o = run(t.path(), "build", &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/h1/y.css")).unwrap_or_default(),
        "Y{Z:Z}\n",
        "{}",
        text(&o)
    );
    assert!(!t.path().join("_site/h1/_u.css").exists());
    assert!(!t.path().join("_site/h1/w.css").exists());
}

const HOOK_CASES_CFG: &str = r#"export default function (eleventyConfig) {
  eleventyConfig.addTemplateFormats("foo");
  eleventyConfig.addExtension("foo", {
    outputFileExtension: "css",
    compile: (content) => () => content.toUpperCase(),
    compileOptions: {
      permalink: (contents, inputPath) => {
        if (inputPath.includes("/_")) return false;
      },
    },
  });
  eleventyConfig.addGlobalData("eleventyComputed.permalink", () => (data) => {
    return data.page.filePathStem.startsWith("/h1/") ? "/computed/h1/y.css" : undefined;
  });
  return { dir: { input: "src" } };
}
"#;

fn hook_cases_site(files: &[(&str, &str)]) -> tempfile::TempDir {
    let mut all = vec![
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        ("eleventy.config.mjs", HOOK_CASES_CFG),
    ];
    all.extend_from_slice(files);
    site(&all)
}

/// A computed permalink function's result never reaches `compileOptions.permalink`, even when it is
/// a string: the page takes the default permalink (probed: corpus `probes/ext-hook-computed`).
#[test]
fn computed_permalink_function_string_is_not_given_to_the_extensions_permalink_function() {
    if !has_node() {
        return;
    }
    let t = hook_cases_site(&[("src/h1/y.foo", "y{z:z}\n")]);
    let o = run(t.path(), "build", &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/h1/y.css")).unwrap_or_default(),
        "Y{Z:Z}\n",
        "{}",
        text(&o)
    );
    assert!(!t.path().join("_site/computed").exists());
}

/// A literal `false` in `eleventyComputed` is not a function's result: it reaches the hook, which
/// returns `undefined`, so nothing is written.
#[test]
fn literal_computed_permalink_false_still_reaches_the_extensions_permalink_function() {
    if !has_node() {
        return;
    }
    let t = hook_cases_site(&[
        (
            "src/e/e.json",
            r#"{"eleventyComputed":{"permalink":false}}"#,
        ),
        ("src/e/x.foo", "x{x:x}\n"),
    ]);
    let o = run(t.path(), "build", &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert!(!t.path().join("_site/e/x.css").exists(), "{}", text(&o));
}

/// A raw `permalink: false` reaches the hook, which returns `undefined`: nothing is written, and
/// it is not an error.
#[test]
fn raw_permalink_false_with_a_hook_returning_undefined_writes_nothing() {
    if !has_node() {
        return;
    }
    let t = hook_cases_site(&[
        ("src/b/b.json", r#"{"permalink":false}"#),
        ("src/b/x.foo", "x{x:x}\n"),
    ]);
    let o = run(t.path(), "build", &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert!(!t.path().join("_site/b/x.css").exists(), "{}", text(&o));
}

fn empty_result_hook_site(files: &[(&str, &str)]) -> tempfile::TempDir {
    let cfg = r#"export default function (eleventyConfig) {
  eleventyConfig.addTemplateFormats("foo");
  eleventyConfig.addExtension("foo", {
    outputFileExtension: "css",
    compile: (content) => () => content,
    compileOptions: { permalink: (contents, inputPath) => inputPath.includes("obj") ? {} : "" },
  });
  return { dir: { input: "src" } };
}
"#;
    let mut all = vec![
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        ("eleventy.config.mjs", cfg),
    ];
    all.extend_from_slice(files);
    site(&all)
}

/// A hook result of `{}` is a permalink object with no `build`: 11ty writes nothing.
#[test]
fn extension_permalink_function_returning_an_empty_object_writes_nothing() {
    if !has_node() {
        return;
    }
    let t = empty_result_hook_site(&[("src/obj.foo", "a{}")]);
    let o = run(t.path(), "build", &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert!(!t.path().join("_site/obj.css").exists(), "{}", text(&o));
}

/// A hook result of `""` is an empty permalink: 11ty crashes, Brrrty names the page.
#[test]
fn extension_permalink_function_returning_an_empty_string_is_refused() {
    if !has_node() {
        return;
    }
    let t = empty_result_hook_site(&[("src/empty.foo", "b{}")]);
    let o = run(t.path(), "build", &[]);
    let out = text(&o);
    assert!(!o.status.success(), "{out}");
    assert!(
        out.contains("empty.foo") && out.contains("empty string"),
        "{out}"
    );
    assert!(!t.path().join("_site/empty.css").exists(), "{out}");
}

/// A falsy `permalink` (`false`, `""`) is "no permalink" to 11ty's `_getLink`: the extension's
/// `compileOptions.permalink` is called (with `false` for `false`, `undefined` for `""`) and a
/// string it returns is the permalink as it is, not run through `compile`.
#[test]
fn extension_compile_options_permalink_function_runs_for_falsy_permalinks() {
    if !has_node() {
        return;
    }
    let cfg = r#"export default function (eleventyConfig) {
  eleventyConfig.addTemplateFormats("foo");
  eleventyConfig.addExtension("foo", {
    outputFileExtension: "css",
    compile: (content) => () => content.toUpperCase(),
    compileOptions: {
      permalink: (contents, inputPath) => {
        if (inputPath.includes("/keep/")) return contents === false ? false : undefined;
        return "build/" + String(contents) + "/" + inputPath.split("/").pop().replace("foo", "css");
      },
    },
  });
  return { dir: { input: "src" } };
}
"#;
    let t = site(&[
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        ("eleventy.config.mjs", cfg),
        ("src/off.foo", "---\npermalink: false\n---\na{b:c}\n"),
        ("src/empty.foo", "---\npermalink: \"\"\n---\na{b:c}\n"),
        ("src/keep/off.foo", "---\npermalink: false\n---\nk{l:m}\n"),
    ]);
    let o = run(t.path(), "build", &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert!(
        t.path().join("_site/build/false/off.css").exists(),
        "{}",
        text(&o)
    );
    assert!(
        t.path().join("_site/build/undefined/empty.css").exists(),
        "{}",
        text(&o)
    );
    assert!(!t.path().join("_site/keep").exists());
}

/// An `addExtension` `compile(content, inputPath)` and `getData(inputPath)` get 11ty's `inputPath`,
/// relative to the project with a leading `./`, not an absolute path.
#[test]
fn extension_compile_gets_relative_input_path() {
    if !has_node() {
        return;
    }
    let cfg = r#"export default function (eleventyConfig) {
  eleventyConfig.addTemplateFormats("css");
  eleventyConfig.addExtension("css", {
    outputFileExtension: "css",
    getData: async (path) => ({ seen: path }),
    compile: async (content, path) => {
      if (path !== "./s/main.css") return;
      return async () => content.toUpperCase();
    },
  });
}
"#;
    let t = site(&[
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        ("eleventy.config.mjs", cfg),
        ("index.md", "hi\n"),
        ("s/main.css", "a { color: red }\n"),
        ("s/part.css", "b { color: blue }\n"),
    ]);
    let o = run(t.path(), "build", &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/s/main.css")).unwrap(),
        "A { COLOR: RED }\n"
    );
    assert!(!t.path().join("_site/s/part.css").exists());
}

/// An `addExtension` `getData(inputPath)` and `getInstanceFromInputPath(inputPath)` get 11ty's
/// `./`-relative `inputPath` too.
#[test]
fn extension_get_data_gets_relative_input_path() {
    if !has_node() {
        return;
    }
    let cfg = r#"export default function (eleventyConfig) {
  eleventyConfig.addTemplateFormats("one,two");
  eleventyConfig.addExtension("one", {
    outputFileExtension: "txt",
    getData: async (path) => ({ seen: path }),
    compile: async () => async (data) => data.seen,
  });
  eleventyConfig.addExtension("two", {
    outputFileExtension: "txt",
    getData: true,
    getInstanceFromInputPath: async (path) => ({ data: { seen: path } }),
    compile: async () => async (data) => data.seen,
  });
}
"#;
    let t = site(&[
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        ("eleventy.config.mjs", cfg),
        ("d/a.one", "x\n"),
        ("d/b.two", "y\n"),
    ]);
    let o = run(t.path(), "build", &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/d/a.txt")).unwrap(),
        "./d/a.one"
    );
    assert_eq!(
        fs::read_to_string(t.path().join("_site/d/b.txt")).unwrap(),
        "./d/b.two"
    );
}

const PERMALINK_HOOK_CONFIG: &str = r#"export default function (eleventyConfig) {
  eleventyConfig.addFilter("up", (s) => s.toUpperCase());
  eleventyConfig.addTemplateFormats("vto");
  eleventyConfig.addExtension("vto", {
    compile: (src) => async (data) => src.replace("NAME", data.name),
    compileOptions: {
      permalink: async (p, inputPath) => {
        if (typeof p === "function") return async function (data) { return (await p.call(this, data)).replace("/fn/", "/hooked/"); };
        if (!p.includes("NAME")) return p;
        return async function (data) {
          return p.replace("NAME", data.name + "-" + this.up("t") + inputPath.replace(/\W/g, "_"));
        };
      },
    },
  });
}
"#;

fn permalink_hook_site(files: &[(&str, &str)]) -> tempfile::TempDir {
    let mut all = vec![
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        ("eleventy.config.mjs", PERMALINK_HOOK_CONFIG),
    ];
    all.extend_from_slice(files);
    site(&all)
}

/// 11ty runs every value it renders as a permalink through `compileOptions.permalink`, each
/// value of a `permalink` object too. The hook gets the input path 11ty gives it (`./a.vto`)
/// and the returned function runs with `this` = the config's JavaScript functions.
#[test]
fn extension_permalink_function_runs_for_object_values_with_11ty_arguments() {
    if !has_node() {
        return;
    }
    let t = permalink_hook_site(&[(
        "a.vto",
        "---\nname: x\npermalink:\n  build: /obj/NAME/\n---\nhi\n",
    )]);
    let o = run(t.path(), "build", &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/obj/x-T__a_vto/index.html")).unwrap(),
        "hi\n",
        "{}",
        text(&o)
    );
}

/// A `permalink` function from JS data goes to the hook first, and the function the hook
/// returns (here one wrapping it) is called with the page's data.
#[test]
fn extension_permalink_function_gets_a_data_function_permalink() {
    if !has_node() {
        return;
    }
    let t = permalink_hook_site(&[
        ("package.json", r#"{"type":"module"}"#),
        ("a.vto", "---\nname: x\n---\nhi\n"),
        (
            "a.11tydata.js",
            "export default { permalink: (data) => `/fn/${data.name}/` };\n",
        ),
    ]);
    let o = run(t.path(), "build", &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/hooked/x/index.html")).unwrap(),
        "hi\n",
        "{}",
        text(&o)
    );
}

/// A hook that returns neither a string nor a function is an error, not the text `false`.
#[test]
fn extension_permalink_function_refuses_a_result_that_is_not_a_string() {
    if !has_node() {
        return;
    }
    let cfg = r#"export default function (eleventyConfig) {
  eleventyConfig.addTemplateFormats("vto");
  eleventyConfig.addExtension("vto", {
    compile: (src) => async () => src,
    compileOptions: { permalink: async () => false },
  });
}
"#;
    let t = site(&[
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        ("eleventy.config.mjs", cfg),
        ("a.vto", "---\npermalink: /p/\n---\nhi\n"),
    ]);
    let o = run(t.path(), "build", &[]);
    let out = text(&o);
    assert!(!o.status.success(), "{out}");
    assert!(out.contains("must return a string or a function"), "{out}");
    assert!(!t.path().join("_site/false").exists(), "{out}");
}

/// eleventy-img answers from the files it finds on disk: a second `Image()` call for the same
/// image, with the output already written, reports the untransformed size. The order check
/// replays the build's calls in other workers, and those must not find the files the build
/// wrote, or the page gets (or is refused for) a different height than 11ty's first build.
#[test]
fn the_replays_do_not_see_the_images_the_build_wrote() {
    if !has_node() {
        return;
    }
    if node_version::older_than(22, 0, "the installed eleventy-img and its packages need it") {
        return;
    }
    let img = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/eleventy-img/site");
    if !img.join("node_modules/@11ty/eleventy-img").exists() {
        eprintln!("skipped: no eleventy-img fixture");
        return;
    }
    let cfg = r##"import Image from "@11ty/eleventy-img";
import path from "node:path";
export default function (eleventyConfig) {
  eleventyConfig.addGlobalData("eleventyComputed", {
    social: (data) => {
      if (typeof data.cover !== "string") return null;
      return Image(path.join("src", data.cover), {
        widths: [64], formats: ["jpeg"], urlPath: "/img/", outputDir: "_site/img/",
        manualCacheKey: "k",
        transform: (sharp) => sharp.flatten({ background: "#fff" })
          .resize({ width: 64, height: 40, fit: "contain", background: "#fff" }),
      }).then((s) => ({ url: s.jpeg[0].url, width: s.jpeg[0].width, height: s.jpeg[0].height }));
    },
  });
  return { dir: { input: "src" } };
}
"##;
    let t = site(&[
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        ("package.json", "{\"type\":\"module\"}\n"),
        ("eleventy.config.js", cfg),
        (
            "src/index.njk",
            "---\ncover: img/gradient.png\n---\nh={{ social.height }}\n",
        ),
    ]);
    fs::create_dir_all(t.path().join("src/img")).unwrap();
    fs::copy(
        img.join("src/img/gradient.png"),
        t.path().join("src/img/gradient.png"),
    )
    .unwrap();
    std::os::unix::fs::symlink(img.join("node_modules"), t.path().join("node_modules")).unwrap();
    let o = run(t.path(), "build", &[]);
    let s = text(&o);
    assert!(o.status.success(), "{s}");
    let html = fs::read_to_string(t.path().join("_site/index.html")).expect(&s);
    assert_eq!(html.trim(), "h=40", "{s}");
}

/// A build that is run again (sent back for the walk, or to render in 11ty's order) must not
/// find what its first run wrote: eleventy-img reports an image it finds on disk without its
/// `transform`, and 11ty builds once. `height` answers as it does.
fn a_rerun_build(filter: &str, pages: &[(&str, &str)]) -> Option<(tempfile::TempDir, String)> {
    if !has_node() {
        return None;
    }
    let cfg = format!(
        r##"import fs from "node:fs";
export default function (eleventyConfig) {{
  eleventyConfig.addFilter("height", (name) => {{
    const out = `_site/img/${{name}}.txt`;
    if (fs.existsSync(out)) return 42;
    fs.mkdirSync("_site/img", {{ recursive: true }});
    fs.writeFileSync(out, "x");
    return 40;
  }});
{filter}
}}
"##
    );
    let mut files = vec![
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        ("package.json", "{\"type\":\"module\"}\n"),
        ("eleventy.config.js", cfg.as_str()),
        ("_data/shared.js", "export default { list: [1] };\n"),
    ];
    files.extend_from_slice(pages);
    let t = site(&files);
    let o = run(t.path(), "build", &[]);
    let s = text(&o);
    assert!(o.status.success(), "{s}");
    Some((t, s))
}

#[test]
fn a_build_sent_back_does_not_see_what_its_first_run_wrote() {
    // More thrown errors than the worker watches: the build is sent back to walk the data.
    let Some((t, s)) = a_rerun_build(
        r##"  eleventyConfig.addFilter("noisy", () => {
    for (let i = 0; i < 600; i++) try { null.x; } catch {}
    return "";
  });"##,
        &[(
            "index.njk",
            "h={{ \"a\" | height }}{{ shared.list | noisy }}\n",
        )],
    ) else {
        return;
    };
    let html = fs::read_to_string(t.path().join("_site/index.html")).expect(&s);
    assert_eq!(html.trim(), "h=40", "{s}");
}

#[test]
fn a_build_run_again_in_order_does_not_see_what_its_first_run_wrote() {
    // A count of the calls: the order check finds it, and the pages render again in order.
    let Some((t, s)) = a_rerun_build(
        r##"  let n = 0;
  eleventyConfig.addFilter("seq", () => ++n);"##,
        &[
            ("a.njk", "h={{ \"a\" | height }} n={{ \"\" | seq }}\n"),
            ("b.njk", "h={{ \"b\" | height }} n={{ \"\" | seq }}\n"),
            ("c.njk", "h={{ \"c\" | height }} n={{ \"\" | seq }}\n"),
        ],
    ) else {
        return;
    };
    for (page, n) in [("a", 1), ("b", 2), ("c", 3)] {
        let html = fs::read_to_string(t.path().join(format!("_site/{page}/index.html"))).expect(&s);
        assert_eq!(html.trim(), format!("h=40 n={n}"), "{s}");
    }
}

/// A tool that leaves its output alone when it would write the same again, as Tailwind's CLI
/// does. It runs in a process of its own.
const UNCHANGED_TOOL: &str = r#"const fs = require("fs");
fs.mkdirSync("gen", { recursive: true });
let old = null;
try { old = fs.readFileSync("gen/s.css", "utf8"); } catch {}
if (old !== "body{}") fs.writeFileSync("gen/s.css", "body{}");
"#;

/// Build three pages of `page` with `config` as the 11ty config's body, no output folder to
/// start with, and give each page's text.
fn build_with_a_tool(config: &str, page: &str) -> Option<(tempfile::TempDir, Vec<String>)> {
    if !has_node() {
        return None;
    }
    let cfg = format!(
        r##"import fs from "node:fs";
import {{ execFileSync }} from "node:child_process";
const tool = () => execFileSync(process.execPath, ["tool.cjs"]);
export default function (c) {{
  let n = 0;
  c.addFilter("seq", () => ++n);
  c.addFilter("noisy", () => {{
    for (let i = 0; i < 600; i++) try {{ null.x; }} catch {{}}
    return "";
  }});
  c.addFilter("css", () => fs.readFileSync("gen/s.css", "utf8"));
  c.addFilter("has", () => fs.existsSync("gen/s.css"));
{config}
}}
"##
    );
    let page = format!("{page}\n");
    let t = site(&[
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        ("package.json", "{\"type\":\"module\"}\n"),
        ("eleventy.config.js", cfg.as_str()),
        ("tool.cjs", UNCHANGED_TOOL),
        ("_data/shared.js", "export default { list: [1] };\n"),
        ("a.njk", page.as_str()),
        ("b.njk", page.as_str()),
        ("c.njk", page.as_str()),
    ]);
    let o = run(t.path(), "build", &[]);
    let s = text(&o);
    assert!(o.status.success(), "{s}");
    assert!(!t.path().join(".brrrty-rerun").exists(), "{s}");
    let pages = ["a", "b", "c"]
        .iter()
        .map(|p| {
            let html = fs::read_to_string(t.path().join(format!("_site/{p}/index.html")));
            html.expect(&s).trim().to_string()
        })
        .collect();
    Some((t, pages))
}

const TOOL_BEFORE: &str = r#"  c.on("eleventy.before", () => { tool(); });"#;

#[test]
fn a_build_run_again_in_order_sees_what_an_unchanged_tool_made() {
    let page = "{{ \"\" | has }} {{ \"\" | css }} {{ \"\" | seq }}";
    let Some((_t, pages)) = build_with_a_tool(TOOL_BEFORE, page) else {
        return;
    };
    assert_eq!(pages, ["true body{} 1", "true body{} 2", "true body{} 3"]);
}

#[test]
fn a_build_sent_back_sees_what_an_unchanged_tool_made() {
    let page = "{{ \"\" | has }} {{ \"\" | css }}{{ shared.list | noisy }}";
    let Some((_t, pages)) = build_with_a_tool(TOOL_BEFORE, page) else {
        return;
    };
    assert_eq!(pages, ["true body{}"; 3]);
}

#[test]
fn an_after_handler_of_a_build_run_again_reads_what_an_unchanged_tool_made() {
    let config = format!(
        "{TOOL_BEFORE}\n  c.on(\"eleventy.after\", () => {{ fs.writeFileSync(\"after.txt\", fs.readFileSync(\"gen/s.css\", \"utf8\")); }});"
    );
    let Some((t, pages)) = build_with_a_tool(&config, "{{ \"\" | seq }}") else {
        return;
    };
    assert_eq!(pages, ["1", "2", "3"]);
    let after = fs::read_to_string(t.path().join("after.txt")).unwrap();
    assert_eq!(after, "body{}");
}

#[test]
fn a_handler_of_a_build_run_again_reads_what_its_unchanged_tool_made() {
    let config = r#"  let css = "";
  c.on("eleventy.before", () => { tool(); css = fs.readFileSync("gen/s.css", "utf8"); });
  c.addFilter("kept", () => css);"#;
    let Some((_t, pages)) = build_with_a_tool(config, "{{ \"\" | kept }} {{ \"\" | seq }}") else {
        return;
    };
    assert_eq!(pages, ["body{} 1", "body{} 2", "body{} 3"]);
}

/// The tool itself starts from the files the first run began with, so it answers as it does
/// in 11ty's one build. (`brrrtyPure`: the order check doesn't run it once more.)
#[test]
fn a_tool_a_filter_starts_does_not_find_what_the_first_run_wrote() {
    let config = r#"  const code = `const fs = require("fs"); const f = "made.txt";
    process.stdout.write(fs.existsSync(f) ? "old" : "new"); fs.writeFileSync(f, "x");`;
  let once;
  const made = () => (once ??= String(execFileSync(process.execPath, ["-e", code])));
  c.addFilter("made", made, { brrrtyPure: true });"#;
    let Some((_t, pages)) = build_with_a_tool(config, "{{ \"\" | made }} {{ \"\" | seq }}") else {
        return;
    };
    assert_eq!(pages, ["new 1", "new 2", "new 3"]);
}

/// The order check's workers load the config again while the build's own files are there: the
/// config must find what it found the first time.
#[test]
fn a_config_that_looks_for_its_own_output_as_it_loads_finds_none() {
    let config = r#"  const h = fs.existsSync("o.txt") ? 42 : 40;
  fs.writeFileSync("o.txt", "x");
  c.addFilter("h", () => h);"#;
    for (page, want) in [
        ("{{ \"\" | h }}", ["40", "40", "40"]),
        ("{{ \"\" | h }} {{ \"\" | seq }}", ["40 1", "40 2", "40 3"]),
    ] {
        let Some((_t, pages)) = build_with_a_tool(config, page) else {
            return;
        };
        assert_eq!(pages, want);
    }
}

/// What a handler writes before the build is there for the pages, in the order check too.
#[test]
fn a_file_a_before_handler_writes_is_there_for_the_pages() {
    let config = r#"  c.on("eleventy.before", () => {
    fs.mkdirSync("gen", { recursive: true });
    fs.writeFileSync("gen/s.css", "body{}");
  });"#;
    for (page, want) in [
        ("{{ \"\" | has }} {{ \"\" | css }}", ["true body{}"; 3]),
        (
            "{{ \"\" | has }} {{ \"\" | css }}{{ \"\" | seq }}",
            ["true body{}1", "true body{}2", "true body{}3"],
        ),
    ] {
        let Some((_t, pages)) = build_with_a_tool(config, page) else {
            return;
        };
        assert_eq!(pages, want);
    }
}

/// The order check's workers run the handler too, while the build's pages read what it wrote: a
/// file they emptied to write the same again would be read empty. A file that can't be written
/// twice shows whether they do: the handler then leaves a note.
#[test]
fn the_order_check_does_not_write_the_same_file_again() {
    for write in [
        r#"fs.writeFileSync("gen/s.css", "body{}");"#,
        r#"await fs.promises.writeFile("gen/s.css", Buffer.from("body{}"));"#,
        r#"await new Promise((ok, no) => fs.writeFile("gen/s.css", "body{}", "utf8", (e) => e ? no(e) : ok()));"#,
    ] {
        let config = format!(
            r#"  c.on("eleventy.before", async () => {{
    fs.mkdirSync("gen", {{ recursive: true }});
    try {{
      {write}
      fs.chmodSync("gen/s.css", 0o444);
    }} catch (e) {{
      fs.writeFileSync("again.txt", String(e));
    }}
  }});"#
        );
        let Some((t, pages)) = build_with_a_tool(&config, "{{ \"\" | css }}{{ \"\" | seq }}")
        else {
            return;
        };
        assert_eq!(pages, ["body{}1", "body{}2", "body{}3"], "{write}");
        let again = fs::read_to_string(t.path().join("again.txt"));
        assert!(again.is_err(), "{write}: {again:?}");
    }
}

/// The ways to write "body{}" and not wait for it.
const NOT_WAITED_FOR: [&str; 3] = [
    // The callback is one too many, and is never called.
    r#"fs.promises.writeFile("gen/s.css", "body{}", "utf8", () => {});"#,
    r#"fs.writeFile("gen/s.css", "body{}", () => {});"#,
    r#"fs.promises.writeFile("gen/s.css", (function* () { yield "body"; yield "{}"; })());"#,
];

/// What the `after` handler read of the file that `write` makes, and what it holds after the build.
/// `busy(n, times)` keeps Node's four threads that write at work.
fn written_without_waiting(filter: &str, handler: &str, args: &[&str]) -> [String; 2] {
    let config = format!(
        r#"import fs from "node:fs";
import {{ pbkdf2 }} from "node:crypto";
const busy = (n, times) => {{
  for (let i = 0; i < n; i++) pbkdf2("a", "b", times, 64, "sha512", () => {{}});
}};
export default function (c) {{
  {filter}
  c.on("eleventy.before", () => {{
    let first = true;
    try {{ fs.mkdirSync("gen"); }} catch {{ first = false; }}
    {handler}
  }});
  c.on("eleventy.after", () => fs.writeFileSync("seen.txt", fs.readFileSync("gen/s.css", "utf8")));
}}
"#
    );
    let (t, o) = build_with(
        &[
            ("package.json", "{\"type\":\"module\"}\n"),
            ("eleventy.config.js", &config),
            ("a.njk", "{{ \"a\" | wait }}"),
        ],
        args,
    );
    assert!(o.status.success(), "{}", text(&o));
    ["seen.txt", "gen/s.css"].map(|p| fs::read_to_string(t.path().join(p)).unwrap())
}

/// The order check's workers run the `before` handler too. One that found a file the build had
/// emptied and not yet written took it for a file to write, emptied it after the build had written
/// it, and was stopped before its own write: the file stayed empty.
///
/// The build's write goes on once a worker has begun its own (or after a second, when none does
/// before), which empties the file only after 4 pieces of work, and writes it well after the check
/// has compared: after 8 more, or after a timer.
#[test]
fn the_order_check_leaves_no_file_empty_that_a_handler_does_not_wait_for() {
    if !has_node() {
        return;
    }
    let filter = r#"c.addAsyncFilter("wait", async (s) => { await new Promise((r) => setTimeout(r, 1000)); return s; });"#;
    for write in [
        r#"fs.promises.writeFile("gen/s.css", "body{}"); fs.writeFileSync("begun", ""); busy(8, 1000000);"#,
        r#"fs.promises.writeFile("gen/s.css", (async function* () { await new Promise((r) => setTimeout(r, 2000)); yield "body{}"; })()); fs.writeFileSync("begun", "");"#,
    ] {
        let handler = format!(
            r#"async function* slow() {{
      for (let i = 0; i < 100 && !fs.readdirSync(".").includes("begun"); i++) await new Promise((r) => setTimeout(r, 10));
      yield "body{{}}";
    }}
    if (first) return void fs.promises.writeFile("gen/s.css", slow());
    busy(4, 300000);
    {write}"#
        );
        let got = written_without_waiting(filter, &handler, &[]);
        assert_eq!(got, ["body{}", "body{}"], "{write}");
    }
}

/// The `before` handler writes the file in the build's Node. A replay writes it again, without
/// ending at once, and says so (`second`), which the `seq` filter of the build's Node waits for.
/// `replay` is what a replay does to start it, and `then` what `seq` does after waiting.
fn written_by_a_replay(replay: &str, then: &str) -> String {
    format!(
        r#"import fs from "node:fs";
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const has = (f) => fs.readdirSync(".").includes(f);
// The build's Node is the first to run the handler.
let isReplay = false;
globalThis.writeSlowly = async () => {{
  fs.promises.writeFile("gen/s.css", (async function* () {{ await sleep(1500); yield "body{{}}"; }})());
  await sleep(100);
  fs.writeFileSync("second", "");
}};
export default function (c) {{
  let n = 0;
  c.addAsyncFilter("seq", async () => {{
    const k = ++n;
    if (!isReplay) for (let i = 0; i < 100 && !has("second"); i++) await sleep(10);
    {then}
    return k;
  }});
  c.on("eleventy.before", async () => {{
    try {{ fs.mkdirSync("build"); }} catch {{ isReplay = globalThis.isReplay = true; }}
    if (!isReplay) {{
      fs.rmSync("second", {{ force: true }});
      fs.mkdirSync("gen", {{ recursive: true }});
      fs.writeFileSync("gen/s.css", "body{{}}");
      return;
    }}
    {replay}
  }});
}}
"#
    )
}

/// A build made again one page at a time uses one of the order check's two Nodes. The other was
/// stopped at once, and a file it was writing stayed empty. Its modules load in the reverse of
/// the build's order, so it is the one that loads `z.11ty.js` first, and writes.
#[test]
fn the_order_check_node_a_serial_build_does_not_use_leaves_no_file_empty() {
    if !has_node() {
        return;
    }
    let config = written_by_a_replay("", "");
    let module = |name: &str| {
        let write = if name == "z" {
            "if (globalThis.loaded.length === 1 && globalThis.isReplay) await globalThis.writeSlowly();\n"
        } else {
            ""
        };
        format!(
            "(globalThis.loaded ??= []).push(\"{name}\");\n{write}export default () => \"{name}\";\n"
        )
    };
    let (x, y, z) = (module("x"), module("y"), module("z"));
    let (t, o) = build_with(
        &[
            ("package.json", "{\"type\":\"module\"}\n"),
            ("eleventy.config.js", &config),
            ("a.njk", "{{ \"x\" | seq }}"),
            ("b.njk", "{{ \"x\" | seq }}"),
            ("c.njk", "{{ \"x\" | seq }}"),
            ("x.11ty.js", &x),
            ("y.11ty.js", &y),
            ("z.11ty.js", &z),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    let css = fs::read_to_string(t.path().join("gen/s.css")).unwrap();
    assert_eq!(css, "body{}", "{}", text(&o));
}

/// A build can fail without the order check having run (a function throws), or because of what
/// it found (only the build's Node throws): either way, its Nodes finish what they were writing.
#[test]
fn a_failed_build_leaves_no_file_empty_that_the_order_check_was_writing() {
    if !has_node() {
        return;
    }
    for throw in [
        r#"throw new Error("boom");"#,
        r#"if (!isReplay) throw new Error("boom");"#,
    ] {
        a_failed_build_leaves_the_file_whole(throw);
    }
}

fn a_failed_build_leaves_the_file_whole(throw: &str) {
    let config = written_by_a_replay(
        r#"try { fs.mkdirSync("taken"); } catch { return; }
    await writeSlowly();"#,
        throw,
    );
    let (t, o) = build_with(
        &[
            ("package.json", "{\"type\":\"module\"}\n"),
            ("eleventy.config.js", &config),
            ("a.njk", "{{ \"x\" | seq }}"),
        ],
        &[],
    );
    assert!(!o.status.success(), "{}", text(&o));
    assert!(text(&o).contains("boom"), "{}", text(&o));
    let css = fs::read_to_string(t.path().join("gen/s.css")).unwrap();
    assert_eq!(css, "body{}", "{}", text(&o));
}

/// `brrrty build` with these files, stopped after `limit`: `None`.
fn build_within(files: &[(String, String)], limit: Duration) -> (tempfile::TempDir, Option<bool>) {
    let mut all = vec![
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        ("package.json", "{\"type\":\"module\"}\n"),
    ];
    all.extend(files.iter().map(|(rel, body)| (&**rel, &**body)));
    let t = site(&all);
    let mut child = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .arg("build")
        .env_remove("BRRRTY_NODE")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            return (t, Some(status.success()));
        }
        if start.elapsed() > limit {
            let _ = child.kill();
            let _ = child.wait();
            return (t, None);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The order check finds a difference (`seq`) with more requests on their way than the pipe to
/// Node holds, and Node stops reading them while a template waits for one of Brrrty's filters:
/// somebody has to answer it, or neither side ever goes on.
#[test]
fn a_difference_while_a_template_asks_for_a_filter_ends_the_build() {
    if !has_node() {
        return;
    }
    let mut files = vec![(
        "eleventy.config.js".to_string(),
        r#"export default function (c) {
  let n = 0, last = 0;
  c.addFilter("seq", () => ++n);
  c.addFilter("len", (x) => { last = x.length; return last; });
}
"#
        .to_string(),
    )];
    for i in 100..160 {
        files.push(if i < 102 || i % 2 == 0 {
            let long = "x".repeat(60000);
            (
                format!("p{i}.njk"),
                format!("{{{{ 'x' | seq }}}}{{{{ '{i}{long}' | len }}}}"),
            )
        } else {
            (
                format!("p{i}.11ty.js"),
                r#"export default function () { return "<p>" + this.inputPathToUrl("/p100.njk") + "</p>"; }"#
                    .to_string(),
            )
        });
    }
    let (t, ended) = build_within(&files, Duration::from_secs(90));
    assert_eq!(ended, Some(true), "the build hangs (`None`) or fails");
    let page = fs::read_to_string(t.path().join("_site/p103/index.html")).unwrap();
    assert_eq!(page, "<p>/p100/</p>");
}

/// Once a replay has found a difference, its Node leaves out the calls it was sent and hasn't
/// started, whether they wait for something or keep Node busy: the build is made again, and waits.
#[test]
fn a_replay_makes_no_more_calls_after_a_difference() {
    if !has_node() {
        return;
    }
    for wait in [
        "await new Promise((r) => setTimeout(r, 30));",
        "Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 30);",
    ] {
        let config = format!(
            r#"import fs from "node:fs";
export default function (c) {{
  let n = 0;
  c.addAsyncFilter("seq", async () => {{
    const k = ++n;
    fs.appendFileSync(`calls-${{process.pid}}`, "x");
    {wait}
    return k;
  }});
}}
"#
        );
        let mut files = vec![("eleventy.config.js".to_string(), config)];
        for i in 100..160 {
            files.push((format!("p{i}.njk"), "{{ 'x' | seq }}".to_string()));
        }
        let (t, ended) = build_within(&files, Duration::from_secs(90));
        assert_eq!(ended, Some(true), "{wait}");
        // By Node: the build's, the one that finds the difference, and those of the build made again.
        let mut calls: Vec<u64> = fs::read_dir(t.path())
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with("calls-"))
            .map(|e| e.metadata().unwrap().len())
            .collect();
        calls.sort_unstable();
        assert!(calls.len() > 2, "{wait} {calls:?}");
        assert!(calls[0] < 20, "{wait} {calls:?}");
    }
}

/// A write that never ends is waited for once in the build's Node: it gives up on it, and the next
/// wait (before the `after` handlers) doesn't start over. The order check's Node, which runs the
/// handler again, has one wait of its own in between.
#[test]
fn a_write_that_never_ends_is_waited_for_once() {
    if !has_node() {
        return;
    }
    let config = r#"import fs from "node:fs";
export default function (c) {
  let start;
  c.on("eleventy.before", () => {
    start = Date.now();
    fs.promises.writeFile("never.txt", (async function* () { await new Promise(() => {}); })());
  });
  c.on("eleventy.after", () => fs.writeFileSync("took.txt", String(Date.now() - start)));
}
"#;
    let t = site(&[
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        ("package.json", "{\"type\":\"module\"}\n"),
        ("eleventy.config.js", config),
        ("a.njk", "a"),
    ]);
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .arg("build")
        .env_remove("BRRRTY_NODE")
        .env("BRRRTY_JS_FILES_WAIT_MS", "4000")
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", text(&o));
    let took: u64 = fs::read_to_string(t.path().join("took.txt"))
        .unwrap()
        .parse()
        .unwrap();
    assert!(took < 10000, "{took} ms: {}", text(&o));
}

/// A write goes on only between the calls of the site's functions, and a build can be over soon:
/// the `after` handlers still find whole what the build wrote.
#[test]
fn an_after_handler_reads_whole_files_a_before_handler_did_not_wait_for() {
    if !has_node() {
        return;
    }
    let filter = r#"c.addFilter("wait", (s) => { Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 200); return s; });"#;
    for write in NOT_WAITED_FOR {
        let handler = format!("{write}\n    busy(8, 400000);");
        let got = written_without_waiting(filter, &handler, &["--no-order-check"]);
        assert_eq!(got, ["body{}", "body{}"], "{write}");
    }
}

/// A plugin may start to read files as the config adds it, and not wait. 11ty has work of its own
/// before it runs the `before` handlers, and the files are read by then: a handler that writes
/// them again must not have the plugin read them empty.
#[test]
fn a_before_handler_starts_after_the_files_the_config_reads() {
    if !has_node() {
        return;
    }
    let config = r#"import fs from "node:fs";
import { readFile } from "node:fs/promises";
export default function (c) {
  const read = (async () => {
    let all = "";
    for (let i = 0; i < 40; i++) all += (await readFile("token.txt", "utf8")) || "-";
    return all;
  })();
  c.on("eleventy.before", () => {
    fs.writeFileSync("token.txt", "");
    setTimeout(() => fs.writeFileSync("token.txt", "x"), 100);
  });
  c.on("eleventy.after", async () => fs.writeFileSync("seen.txt", await read));
}
"#;
    for args in [&[][..], &["--no-order-check"]] {
        let (t, o) = build_with(
            &[
                ("package.json", "{\"type\":\"module\"}\n"),
                ("eleventy.config.js", config),
                ("token.txt", "x"),
                ("a.njk", "a"),
            ],
            args,
        );
        let s = text(&o);
        assert!(o.status.success(), "{s}");
        let seen = fs::read_to_string(t.path().join("seen.txt")).expect(&s);
        assert_eq!(seen, "x".repeat(40), "{args:?}");
    }
}

/// A file only the first run wrote is still there when the build is done, as is one that was
/// there before it.
#[test]
fn a_build_run_again_loses_no_file() {
    let config = r#"  fs.appendFileSync("log.txt", "x");
  fs.mkdirSync("runs/deep", { recursive: true });
  fs.writeFileSync(`runs/deep/${process.pid}.txt`, "x");"#;
    let Some((t, _)) = build_with_a_tool(config, "{{ \"\" | seq }}") else {
        return;
    };
    // The first run, the one in order, and the order check's workers of both.
    let runs = fs::read_dir(t.path().join("runs/deep")).unwrap().count();
    assert!(runs >= 4, "{runs}");
    assert_eq!(
        fs::read_to_string(t.path().join("tool.cjs")).unwrap(),
        UNCHANGED_TOOL
    );
}

/// What makes the build run again: in order, or sent back for the walk. Each with the text the
/// three pages get from it.
const RERUNS: [(&str, [&str; 3]); 2] = [
    ("{{ \"\" | seq }}", ["1", "2", "3"]),
    ("{{ shared.list | noisy }}", ["", "", ""]),
];

/// 11ty loads the config before it reads the input folder, so a page the config writes as it
/// loads is built, in a build run again too, with handlers or without.
#[test]
fn a_build_run_again_has_the_page_its_config_wrote() {
    let writes = r#"  fs.mkdirSync("posts", { recursive: true });
  fs.writeFileSync("posts/p.md", "made");"#;
    for handler in ["", "  c.on(\"eleventy.before\", () => {});"] {
        for (rerun, want) in RERUNS {
            let config = format!("{writes}\n{handler}");
            let Some((t, pages)) = build_with_a_tool(&config, rerun) else {
                return;
            };
            assert_eq!(pages, want, "{handler}{rerun}");
            let made = fs::read_to_string(t.path().join("_site/posts/p/index.html"));
            assert!(
                made.is_ok_and(|h| h.contains("made")),
                "the page is missing: {handler}{rerun}"
            );
        }
    }
}

#[test]
fn a_build_run_again_has_the_data_its_config_wrote() {
    for writes in [
        r#"  fs.writeFileSync("_data/m.json", '{"v":7}');"#,
        r#"  fs.writeFileSync("_data/m.js", "export default { v: 7 };");"#,
    ] {
        for (rerun, want) in RERUNS {
            let page = format!("{{{{ m.v }}}}{rerun}");
            let Some((_t, pages)) = build_with_a_tool(writes, &page) else {
                return;
            };
            assert_eq!(pages, want.map(|w| format!("7{w}")), "{writes}{rerun}");
        }
    }
}

/// What an `eleventy.after` handler removes stays removed: the first run's copy of it, which
/// was out of the way, isn't put back after it.
#[test]
fn a_file_an_after_handler_removes_does_not_come_back() {
    let config = format!(
        "{TOOL_BEFORE}\n  c.on(\"eleventy.after\", () => fs.rmSync(\"gen\", {{ recursive: true }}));"
    );
    for (rerun, want) in RERUNS {
        let Some((t, pages)) = build_with_a_tool(&config, rerun) else {
            return;
        };
        assert_eq!(pages, want);
        assert!(!t.path().join("gen").exists(), "{rerun}");
    }
}

/// The output folder holds what the last run wrote, not also what only the first one did. The
/// mark's name says which load of the config made it. (`brrrtyPure`: the order check's workers
/// make none.)
#[test]
fn a_build_run_again_leaves_no_output_of_its_first_run() {
    let config = r#"  const load = fs.readFileSync("package.json", "utf8").length;
  fs.appendFileSync("package.json", "\n");
  c.addFilter("mark", () => {
    fs.mkdirSync("_site/marks", { recursive: true });
    fs.writeFileSync(`_site/marks/${load}.txt`, "x");
    return "";
  }, { brrrtyPure: true });"#;
    for (rerun, want) in RERUNS {
        let page = format!("{{{{ \"\" | mark }}}}{rerun}");
        let Some((t, pages)) = build_with_a_tool(config, &page) else {
            return;
        };
        assert_eq!(pages, want);
        let marks: Vec<_> = fs::read_dir(t.path().join("_site/marks"))
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(marks.len(), 1, "{rerun}: {marks:?}");
    }
}

/// Every file a build wrote into `dir`, relative to it, sorted.
fn written(dir: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(at) = todo.pop() {
        for e in fs::read_dir(&at).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                todo.push(p);
            } else {
                let rel = p.strip_prefix(dir).unwrap();
                found.push(rel.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    found.sort();
    found
}

/// Build a site that writes images as eleventy-img does, with `config` as the rest of the 11ty
/// config's body and `rerun` in its three pages. `alone`: there is no place outside the project
/// for the first run's files.
fn build_with_images(
    config: &str,
    rerun: &str,
    alone: bool,
) -> Option<(tempfile::TempDir, String)> {
    if !has_node() {
        return None;
    }
    let cfg = format!(
        r##"import fs from "node:fs";
export default function (c) {{
  let n = 0;
  c.addFilter("seq", () => ++n);
  c.addFilter("noisy", () => {{
    for (let i = 0; i < 600; i++) try {{ null.x; }} catch {{}}
    return "";
  }});
  c.addFilter("height", (name) => {{
    const out = `_site/img/${{name}}.png`;
    if (fs.existsSync(out)) return 42;
    fs.mkdirSync("_site/img", {{ recursive: true }});
    fs.writeFileSync(out, "x");
    return 40;
  }});
{config}
}}
"##
    );
    let page = format!("{{{{ page.fileSlug | height }}}} {rerun}\n");
    let t = site(&[
        (
            "site/brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        ("site/package.json", "{\"type\":\"module\"}\n"),
        ("site/eleventy.config.js", cfg.as_str()),
        ("site/pics/z.png", "z"),
        (
            "site/src/_data/shared.js",
            "export default { list: [1] };\n",
        ),
        ("site/src/a.njk", page.as_str()),
        ("site/src/b.njk", page.as_str()),
        ("site/src/c.njk", page.as_str()),
    ]);
    let root = t.path().join("site");
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_brrrty"));
    cmd.current_dir(&root)
        .arg("build")
        .env_remove("BRRRTY_NODE");
    if alone {
        // A home folder in the project is no place outside it, nor is a parent folder that
        // can't be written to.
        for var in ["HOME", "XDG_STATE_HOME", "LOCALAPPDATA", "USERPROFILE"] {
            cmd.env(var, &root);
        }
        set_writable(t.path(), false);
    }
    let o = cmd.output().expect("run brrrty");
    set_writable(t.path(), true);
    let s = text(&o);
    assert!(o.status.success(), "{s}");
    assert_eq!(fs::read_dir(t.path()).unwrap().count(), 1, "{s}");
    assert!(!root.join(".brrrty-rerun").exists(), "{s}");
    Some((t, s))
}

#[cfg(unix)]
fn set_writable(dir: &Path, yes: bool) {
    use std::os::unix::fs::PermissionsExt;
    let mode = if yes { 0o755 } else { 0o555 };
    fs::set_permissions(dir, fs::Permissions::from_mode(mode)).unwrap();
}

#[cfg(not(unix))]
fn set_writable(_: &Path, _: bool) {}

/// The first run's files are out of the way where no glob of the site's finds them.
#[test]
fn a_build_run_again_copies_nothing_of_its_first_run() {
    for alone in [false, true] {
        for (copy, z) in [
            (r#""**/*.png""#, "pics/z.png"),
            (r#"{ "**/*.png": "assets" }"#, "assets/z.png"),
        ] {
            for (rerun, texts) in RERUNS {
                let config = format!(
                    "  c.addPassthroughCopy({copy});\n  return {{ dir: {{ input: \"src\" }} }};"
                );
                let Some((t, s)) = build_with_images(&config, rerun, alone) else {
                    return;
                };
                let out = t.path().join("site/_site");
                let mut want = vec![
                    "a/index.html",
                    "b/index.html",
                    "c/index.html",
                    "img/a.png",
                    "img/b.png",
                    "img/c.png",
                    z,
                ];
                want.sort_unstable();
                assert_eq!(written(&out), want, "{copy} {rerun} alone: {alone}\n{s}");
                for (page, text) in ["a", "b", "c"].iter().zip(texts) {
                    let html = fs::read_to_string(out.join(page).join("index.html")).unwrap();
                    assert_eq!(html.trim(), format!("40 {text}").trim(), "{copy} {rerun}");
                }
            }
        }
    }
}

/// Nor does the site's own code that lists the project's folder.
#[test]
fn a_build_run_again_hides_its_first_runs_files_from_the_sites_code() {
    let config = r#"  c.addFilter("list", () => fs.readdirSync(".", { recursive: true })
    .filter((f) => f.includes("rerun") || (f.endsWith(".png") && !f.startsWith("_site"))).join());
  return { dir: { input: "src" } };"#;
    for (rerun, texts) in RERUNS {
        let page = format!("{{{{ \"\" | list }}}} {rerun}");
        let Some((t, s)) = build_with_images(config, &page, false) else {
            return;
        };
        for (page, text) in ["a", "b", "c"].iter().zip(texts) {
            let html = fs::read_to_string(t.path().join(format!("site/_site/{page}/index.html")));
            let want = format!("40 pics/z.png {text}");
            assert_eq!(html.unwrap().trim(), want.trim(), "{rerun}\n{s}");
        }
    }
}

/// With no place outside the project the files stay in it, and copying the whole project passes
/// them by.
#[test]
fn files_kept_in_the_project_are_not_copied_with_it() {
    let config =
        "  c.addPassthroughCopy({ \".\": \"all\" });\n  return { dir: { input: \"src\" } };";
    let Some((t, s)) = build_with_images(config, "{{ \"\" | seq }}", true) else {
        return;
    };
    let files = written(&t.path().join("site/_site"));
    assert!(
        files.contains(&"all/pics/z.png".to_string()),
        "{files:?}\n{s}"
    );
    let moved: Vec<_> = files.iter().filter(|f| f.contains("rerun")).collect();
    assert!(moved.is_empty(), "{moved:?}\n{s}");
}

/// A build is also run again when a page asks to highlight a language that no file names and
/// that changes other grammars. Its config and handlers run again like any other's.
#[test]
fn a_build_run_again_for_a_grammar_loads_its_config_again() {
    if !has_node() {
        return;
    }
    let t = site(&[
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.add_plugin(\"syntaxhighlight\");\n",
        ),
        ("package.json", "{\"type\":\"module\"}\n"),
        (
            "eleventy.config.js",
            r##"import fs from "node:fs";
export default function (c) {
  fs.mkdirSync("posts", { recursive: true });
  fs.writeFileSync("posts/p.md", "made");
  c.on("eleventy.before", () => fs.writeFileSync("posts/q.md", "handled"));
}
"##,
        ),
        (
            "a.md",
            "{% assign t = \"~\" | append: \"~~\" %}{% assign l = \"css-ex\" | append: \"tras\" %}\n\n{{ t }}{{ l }}\nx\n{{ t }}\n",
        ),
        ("b.njk", "b\n"),
    ]);
    let s = text(&run(t.path(), "build", &[]));
    for page in ["b", "posts/p", "posts/q"] {
        let html = t.path().join(format!("_site/{page}/index.html"));
        assert!(html.is_file(), "{page}: {s}");
    }
}

fn img_site(cfg: &str, pages: &[(&str, &str)]) -> Option<tempfile::TempDir> {
    if !has_node() {
        return None;
    }
    let img = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/eleventy-img/site");
    if !img.join("node_modules/@11ty/eleventy-img").exists() {
        eprintln!("skipped: no eleventy-img fixture");
        return None;
    }
    let mut files = vec![
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        ("package.json", "{\"type\":\"module\"}\n"),
        ("eleventy.config.js", cfg),
    ];
    files.extend_from_slice(pages);
    let t = site(&files);
    fs::create_dir_all(t.path().join("src/img")).unwrap();
    fs::copy(
        img.join("src/img/gradient.png"),
        t.path().join("src/img/gradient.png"),
    )
    .unwrap();
    std::os::unix::fs::symlink(img.join("node_modules"), t.path().join("node_modules")).unwrap();
    Some(t)
}

/// `brrrty doctor` ran the config's JS before the build, and an image written under `_site/` by
/// a plugin whose options name that folder was still there for the build, which then got
/// eleventy-img's answer for an image it finds on disk (the size without the `transform`).
/// A memoized `Image()` per image, as sites write it, and an empty `_site` before doctor.
#[test]
fn doctor_leaves_no_images_for_the_build_to_find() {
    if node_version::older_than(22, 0, "the installed eleventy-img and its packages need it") {
        return;
    }
    let cfg = r##"import Image from "@11ty/eleventy-img";
import path from "node:path";
const memo = new Map();
export default function (eleventyConfig) {
  eleventyConfig.addGlobalData("eleventyComputed", {
    social: (data) => {
      if (typeof data.cover !== "string") return null;
      if (!memo.has(data.cover)) memo.set(data.cover, Image(path.join("src", data.cover), {
        widths: [64], formats: ["jpeg"], urlPath: "/img/", outputDir: "_site/img/",
        manualCacheKey: "k",
        transform: (sharp) => sharp.flatten({ background: "#fff" })
          .resize({ width: 64, height: 40, fit: "contain", background: "#fff" }),
      }).then((s) => ({ height: s.jpeg[0].height })));
      return memo.get(data.cover);
    },
  });
  return { dir: { input: "src" } };
}
"##;
    let page = "---\ncover: img/gradient.png\n---\nh={{ social.height }}\n";
    let Some(t) = img_site(cfg, &[("src/a.njk", page), ("src/b.njk", page)]) else {
        return;
    };
    let d = run(t.path(), "doctor", &[]);
    assert!(
        !t.path().join("_site").exists(),
        "doctor wrote into _site: {}",
        text(&d)
    );
    let o = run(t.path(), "build", &[]);
    let s = text(&o);
    assert!(o.status.success(), "{s}");
    for f in ["a", "b"] {
        let html = fs::read_to_string(t.path().join(format!("_site/{f}/index.html"))).expect(&s);
        assert_eq!(html.trim(), "h=40", "{s}");
    }
}

/// The replays run in the folder the build ran in, so a computed value that comes from the
/// working folder or an absolute path is the same in every pass, and the order check passes.
#[test]
fn the_replays_see_the_same_paths_as_the_build() {
    if !has_node() {
        return;
    }
    let t = site(&[
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        ("package.json", "{\"type\":\"module\"}\n"),
        (
            "eleventy.config.js",
            "import path from \"node:path\";\nexport default function (c) {\n  c.addGlobalData(\"eleventyComputed\", { abs: (data) => path.resolve(data.page.inputPath) + \"|\" + process.cwd() });\n  return { dir: { input: \"src\" } };\n}\n",
        ),
        ("src/index.njk", "{{ abs }}\n"),
    ]);
    let o = run(t.path(), "build", &[]);
    let s = text(&o);
    assert!(o.status.success(), "{s}");
    let html = fs::read_to_string(t.path().join("_site/index.html")).expect(&s);
    let root = fs::canonicalize(t.path()).unwrap();
    assert_eq!(
        html.trim(),
        format!("{0}/src/index.njk|{0}", root.display()),
        "{s}"
    );
}

fn files_under(dir: &Path) -> Vec<String> {
    fn walk(base: &Path, at: &Path, out: &mut Vec<String>) {
        for e in fs::read_dir(at).unwrap().flatten() {
            let p = e.path();
            if e.file_name() == "node_modules" {
                continue;
            }
            out.push(p.strip_prefix(base).unwrap().display().to_string());
            if p.is_dir() {
                walk(base, &p, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out.sort();
    out
}

/// Doctor leaves the project as it found it wherever a plugin writes: in a configured output
/// folder that is not `_site`, or outside it (`public/img`). Then a build into another folder,
/// as the corpus harness does after doctor, still gets the transformed image size.
#[test]
fn doctor_leaves_the_project_as_it_found_it_wherever_images_go() {
    if node_version::older_than(22, 0, "the installed eleventy-img and its packages need it") {
        return;
    }
    let cfg = r##"import Image from "@11ty/eleventy-img";
import path from "node:path";
const memo = new Map();
const opts = (dir) => ({
  widths: [64], formats: ["jpeg"], urlPath: "/img/",
  outputDir: path.join(import.meta.dirname, dir),
  manualCacheKey: "k" + dir,
  transform: (sharp) => sharp.flatten({ background: "#fff" })
    .resize({ width: 64, height: 40, fit: "contain", background: "#fff" }),
});
export default function (eleventyConfig) {
  eleventyConfig.addGlobalData("eleventyComputed", {
    inside: (data) => {
      if (typeof data.cover !== "string") return null;
      if (!memo.has("i")) memo.set("i", Image(path.join("src", data.cover), opts("docs/img")).then((s) => s.jpeg[0].height));
      return memo.get("i");
    },
    outside: (data) => {
      if (typeof data.cover !== "string") return null;
      if (!memo.has("o")) memo.set("o", Image(path.join("src", data.cover), opts("public/img")).then((s) => s.jpeg[0].height));
      return memo.get("o");
    },
  });
  return { dir: { input: "src", output: "docs" } };
}
"##;
    let page = "---\ncover: img/gradient.png\n---\ni={{ inside }} o={{ outside }}\n";
    let Some(t) = img_site(cfg, &[("src/a.njk", page)]) else {
        return;
    };
    let before = files_under(t.path());
    let d = run(t.path(), "doctor", &[]);
    assert_eq!(
        files_under(t.path()),
        before,
        "doctor left files: {}",
        text(&d)
    );
    let o = run(t.path(), "build", &["--output", "elsewhere"]);
    let s = text(&o);
    assert!(o.status.success(), "{s}");
    let html = fs::read_to_string(t.path().join("elsewhere/a/index.html")).expect(&s);
    assert_eq!(html.trim(), "i=40 o=40", "{s}");
}

/// A site whose JS config takes about three seconds, so a test can act while doctor runs.
fn slow_site(extra: &[(&str, &str)]) -> tempfile::TempDir {
    let mut files = vec![
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        ("package.json", "{\"type\":\"module\"}\n"),
        (
            "eleventy.config.js",
            "export default function (c) {\n  c.addGlobalData(\"eleventyComputed\", { slow: async () => { await new Promise((r) => setTimeout(r, 3000)); return 1; } });\n  return { dir: { input: \"src\" } };\n}\n",
        ),
        ("src/index.njk", "{{ slow }}\n"),
    ];
    files.extend_from_slice(extra);
    site(&files)
}

/// Doctor never removes a file inside a folder that already existed: a post saved in an
/// editor while it runs stays.
#[test]
fn doctor_keeps_a_file_the_user_saves_while_it_runs() {
    if !has_node() {
        return;
    }
    let t = slow_site(&[]);
    let root = t.path().to_path_buf();
    let writer = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(1000));
        fs::write(root.join("src/new-post.md"), "hello\n").unwrap();
        fs::create_dir_all(root.join("src/drafts")).unwrap();
    });
    let d = run(t.path(), "doctor", &[]);
    writer.join().unwrap();
    assert!(
        t.path().join("src/new-post.md").exists(),
        "doctor deleted a file the user saved: {}",
        text(&d)
    );
}

/// A folder doctor could not list at the start is never swept: its files were there before.
#[cfg(unix)]
#[test]
fn doctor_does_not_sweep_a_folder_it_could_not_list() {
    use std::os::unix::fs::PermissionsExt;
    if !has_node() {
        return;
    }
    let t = slow_site(&[("sub/old.txt", "old\n")]);
    let sub = t.path().join("sub");
    fs::set_permissions(&sub, fs::Permissions::from_mode(0o000)).unwrap();
    if fs::read_dir(&sub).is_ok() {
        // Running as root: permissions don't stop the listing.
        fs::set_permissions(&sub, fs::Permissions::from_mode(0o755)).unwrap();
        return;
    }
    let again = sub.clone();
    let restorer = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(1500));
        fs::set_permissions(&again, fs::Permissions::from_mode(0o755)).unwrap();
    });
    let d = run(t.path(), "doctor", &[]);
    restorer.join().unwrap();
    fs::set_permissions(&sub, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(
        sub.join("old.txt").exists(),
        "doctor deleted a file from a folder it could not list: {}",
        text(&d)
    );
}

/// A new file directly in `.cache` or the output folder is doctor's, and goes.
#[test]
fn doctor_removes_new_files_directly_in_the_output_folder_and_cache() {
    if !has_node() {
        return;
    }
    let t = slow_site(&[("_site/keep.txt", "x\n"), (".cache/old.txt", "x\n")]);
    let cfg = t.path().join("eleventy.config.js");
    let body = fs::read_to_string(&cfg).unwrap().replace(
        "return 1;",
        "(await import(\"node:fs\")).writeFileSync(\"_site/made.txt\", \"x\"); (await import(\"node:fs\")).writeFileSync(\".cache/made.txt\", \"x\"); return 1;",
    );
    fs::write(&cfg, body).unwrap();
    let d = run(t.path(), "doctor", &[]);
    let s = text(&d);
    assert!(t.path().join("_site/keep.txt").exists(), "{s}");
    assert!(t.path().join(".cache/old.txt").exists(), "{s}");
    assert!(!t.path().join("_site/made.txt").exists(), "{s}");
    assert!(!t.path().join(".cache/made.txt").exists(), "{s}");
}

/// Doctor removes new files directly in the site's own output folder when that folder is not
/// `_site` and already existed (a `docs/CNAME`), so the build that follows doesn't find them.
#[test]
fn doctor_cleans_new_files_in_a_configured_output_folder_that_existed() {
    if node_version::older_than(22, 0, "the installed eleventy-img and its packages need it") {
        return;
    }
    let cfg = r##"import Image from "@11ty/eleventy-img";
import path from "node:path";
import fs from "node:fs";
const memo = new Map();
export default function (eleventyConfig) {
  eleventyConfig.addGlobalData("eleventyComputed", {
    h: (data) => {
      if (typeof data.cover !== "string") return null;
      fs.writeFileSync("docs/made.txt", "x");
      if (!memo.has("i")) memo.set("i", Image(path.join("src", data.cover), {
        widths: [64], formats: ["jpeg"], urlPath: "/",
        outputDir: path.join(import.meta.dirname, "docs"),
        manualCacheKey: "k",
        transform: (sharp) => sharp.flatten({ background: "#fff" })
          .resize({ width: 64, height: 40, fit: "contain", background: "#fff" }),
      }).then((s) => s.jpeg[0].height));
      return memo.get("i");
    },
  });
  return { dir: { input: "src", output: "docs" } };
}
"##;
    let page = "---\ncover: img/gradient.png\n---\nh={{ h }}\n";
    let Some(t) = img_site(cfg, &[("src/a.njk", page), ("docs/CNAME", "example.org\n")]) else {
        return;
    };
    let before = files_under(t.path());
    let d = run(t.path(), "doctor", &[]);
    assert_eq!(
        files_under(t.path()),
        before,
        "doctor left files: {}",
        text(&d)
    );
    let o = run(t.path(), "build", &["--output", "elsewhere"]);
    let s = text(&o);
    assert!(o.status.success(), "{s}");
    let html = fs::read_to_string(t.path().join("elsewhere/a/index.html")).expect(&s);
    assert_eq!(html.trim(), "h=40", "{s}");
}

/// A plugin that writes under `directories.output` (eleventy-img's transform plugin does) writes
/// into doctor's scratch folder, not into an existing `_site/img/` of the site.
#[test]
fn doctor_gives_plugins_its_scratch_folder_as_the_output_folder() {
    let cfg = r##"import path from "node:path";
import fs from "node:fs";
export default function (eleventyConfig) {
  eleventyConfig.addGlobalData("eleventyComputed", {
    out: () => {
      const f = path.join(eleventyConfig.directories.output, "img", "made.txt");
      fs.mkdirSync(path.dirname(f), { recursive: true });
      fs.writeFileSync(f, "x");
      return "ok";
    },
  });
  return { dir: { input: "src" } };
}
"##;
    let t = tempfile::tempdir().expect("tempdir");
    let w = |p: &str, c: &str| {
        let f = t.path().join(p);
        fs::create_dir_all(f.parent().unwrap()).unwrap();
        fs::write(f, c).unwrap();
    };
    w("eleventy.config.js", cfg);
    w("package.json", "{\"type\":\"module\"}");
    w("src/index.njk", "out={{ out }}\n");
    w("_site/img/old.txt", "old");
    let before = files_under(t.path());
    let d = run(
        t.path(),
        "doctor",
        &["--js-config", "node", "--js-data", "node"],
    );
    assert_eq!(
        files_under(t.path()),
        before,
        "doctor wrote into the site: {}",
        text(&d)
    );
}

/// 11ty renders every page at once, so an async shortcode that awaits real
/// work (an image pipeline) overlaps across pages. The worker must let a page's
/// call start while earlier ones wait.
#[test]
fn async_shortcodes_overlap_across_pages() {
    if !has_node() {
        return;
    }
    let mut files: Vec<(String, String)> = vec![
        (
            "eleventy.config.js".into(),
            r#"export default function (cfg) {
  cfg.addAsyncShortcode("slow", async function (n) {
    await new Promise((r) => setTimeout(r, 200));
    return "slow" + n;
  });
  return { dir: { input: "src" } };
}
"#
            .into(),
        ),
        ("package.json".into(), "{\"type\":\"module\"}".into()),
    ];
    for i in 0..30 {
        files.push((format!("src/p{i}.njk"), format!("{{% slow {i} %}}")));
    }
    let files: Vec<(&str, &str)> = files
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let t = site(&files);
    let start = std::time::Instant::now();
    let o = run(
        t.path(),
        "build",
        &[
            "--input",
            "src",
            "--js-config",
            "node",
            "--js-data",
            "node",
            "--no-order-check",
        ],
    );
    let took = start.elapsed();
    assert!(o.status.success(), "{}", text(&o));
    for i in 0..30 {
        let got = fs::read_to_string(t.path().join(format!("_site/p{i}/index.html"))).unwrap();
        assert_eq!(got, format!("slow{i}"));
    }
    // 30 x 200 ms in a row is 6 s; overlapped it is about 0.2 s plus startup.
    assert!(
        took < std::time::Duration::from_millis(3500),
        "30 pages awaiting 200 ms each took {took:?}: the worker runs them one after another"
    );
}

/// A page's quick calls get their replies while another page's slow call still waits: here the
/// slow one ends only once the other page has made three calls, one after the other. Neither the
/// replies nor the question whether a function is pure (asked at its first call) may wait for it.
#[test]
fn a_pages_calls_do_not_wait_for_another_pages_slow_call() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("package.json", "{\"type\":\"module\"}"),
        (
            "eleventy.config.js",
            r#"let begin;
const begun = new Promise((r) => {
  begin = r;
  setTimeout(r, 4000).unref();
});
let calls = 0;
export default function (cfg) {
  cfg.addAsyncShortcode("slow", async () => {
    begin();
    const until = Date.now() + 4000;
    while (calls < 3 && Date.now() < until) await new Promise((r) => setTimeout(r, 5));
    return calls < 3 ? `gave up after ${calls}` : "saw all three";
  });
  cfg.addAsyncShortcode("quick", async (n) => {
    await begun;
    calls++;
    return "q" + n;
  });
  return { dir: { input: "src" } };
}
"#,
        ),
        ("src/a.njk", "{% slow %}"),
        ("src/b.njk", "{% quick 1 %}{% quick 2 %}{% quick 3 %}"),
    ]);
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .args(["build", "--input", "src", "--js-config", "node"])
        .args(["--js-data", "node", "--no-order-check"])
        .env_remove("BRRRTY_NODE")
        // Two pages at once, however few cores the machine has.
        .env("RAYON_NUM_THREADS", "2")
        .output()
        .expect("run brrrty");
    assert!(o.status.success(), "{}", text(&o));
    let page =
        |n: &str| fs::read_to_string(t.path().join(format!("_site/{n}/index.html"))).unwrap();
    assert_eq!(page("b"), "q1q2q3");
    assert_eq!(page("a"), "saw all three");
}

/// A feed that renders before its posts' content is ready renders again. The site's transforms
/// run on its entries once, when all of them are there, not on the draft too: a plugin that
/// encodes images would do all of its work twice.
#[test]
fn a_feeds_draft_does_not_run_the_sites_posthtml_plugins() {
    if !has_node() {
        return;
    }
    let throws = "export const feedPlugin = () => { throw new Error('the package ran as JS'); };\nexport default () => { throw new Error('the package ran as JS'); };\n";
    let mut files = rss_stub("3.1.0", throws);
    // In strict mode: a sloppy one makes Brrrty run the build a second time.
    files.extend(with_stub(&[]).iter().map(|(name, body)| {
        let strict = if name.ends_with("posthtml/index.js") {
            "\"use strict\";\n"
        } else {
            ""
        };
        (name.to_string(), format!("{strict}{body}"))
    }));
    files.push((
        "eleventy.config.mjs".into(),
        format!(
            r#"import {{ feedPlugin }} from "@11ty/eleventy-plugin-rss";
export default (c) => {{
  c.addPlugin(feedPlugin, {FEED_OPTIONS});
  c.addAsyncShortcode("later", async () => {{
    await new Promise((r) => setTimeout(r, 400));
    return "later";
  }});
  c.htmlTransformer.addPosthtmlPlugin("html", (ctx) => (tree) => {{
    process.stderr.write(`RAN ${{ctx.page.url}}\n`);
    return tree;
  }});
}};
"#
        ),
    ));
    files.push((
        "old.njk".into(),
        "---\ntags: posts\ntitle: Old\ndate: 2024-01-02\n---\n<p>{% later %}</p>".into(),
    ));
    files.push((
        "new.njk".into(),
        "---\ntags: posts\ntitle: New\ndate: 2024-01-03\n---\n<p>now</p>".into(),
    ));
    let (t, o) = build_files(&files, &["--no-order-check"]);
    let s = text(&o);
    assert!(o.status.success(), "{s}");
    let feed = fs::read_to_string(t.path().join("_site/feed.xml")).expect(&s);
    assert!(feed.contains("&lt;p&gt;later&lt;/p&gt;"), "{feed}");
    assert!(feed.contains("&lt;p&gt;now&lt;/p&gt;"), "{feed}");
    // Once for the page, once for the feed's entry.
    for url in ["/old/", "/new/"] {
        let ran = s.lines().filter(|l| *l == format!("RAN {url}")).count();
        assert_eq!(ran, 2, "the plugin ran {ran} times for {url}\n{s}");
    }
}

/// 11ty puts the universal shortcodes (`addShortcode`, `addAsyncShortcode`, `addPairedShortcode`)
/// on `this` in a function-style JavaScript template, as it does the filters; the engine-only
/// ones stay off it. A shortcode registered in a loop from a required module is no different.
#[test]
fn universal_shortcodes_are_on_this_in_a_javascript_template() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            (
                "brrrty.config.rhai",
                "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
            ),
            (
                ".eleventy.js",
                r#"const sc = require("./lib/sc.js");
module.exports = function (c) {
  Object.keys(sc).forEach((n) => c.addShortcode(n, sc[n]));
  c.addAsyncShortcode("later", async (s) => s + "?");
  c.addPairedShortcode("wrap", (body, t) => "<" + t + ">" + body + "</" + t + ">");
  c.addNunjucksShortcode("njkOnly", () => "n");
  return { dir: { input: "site", output: "dist" } };
};
"#,
            ),
            (
                "lib/sc.js",
                "module.exports = { upper: (l) => l.map((x) => x.toUpperCase()).join(\",\") };\n",
            ),
            (
                "site/_includes/idx.11ty.js",
                "module.exports = function (d) { return `<p>${this.upper(d.items)}|${typeof this.njkOnly}|${this.wrap('b', 'i')}</p>${this.later('q').constructor.name}`; };\n",
            ),
            (
                "site/index.md",
                "---\nlayout: idx.11ty.js\nitems: [a, b]\n---\nhello\n",
            ),
        ],
        &["--output", "out"],
    );
    assert!(o.status.success(), "{}", text(&o));
    let html = fs::read_to_string(t.path().join("out/index.html")).unwrap();
    assert!(
        html.contains("<p>A,B|undefined|<i>b</i></p>Promise"),
        "{html}"
    );
}

/// 11ty keeps the functions on a JavaScript template's `this` in one map: the last registration
/// of a name wins, whether it was a filter, a shortcode or one of the `addJavaScript*` methods.
#[test]
fn last_registration_wins_on_this_in_a_javascript_template() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            (
                "brrrty.config.rhai",
                "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
            ),
            (
                ".eleventy.js",
                r#"module.exports = function (c) {
  c.addShortcode("a", () => "SC");
  c.addFilter("a", () => "FILTER");
  c.addFilter("b", () => "FILTER");
  c.addShortcode("b", () => "SC");
  c.addJavaScriptShortcode("c", (s) => s.toUpperCase());
  c.addJavaScriptFunction("d", (s) => s + "!");
  c.addJavaScriptFilter("e", (s) => s + "?");
  c.addPairedJavaScriptShortcode("f", (body, t) => t + body);
  c.addJavaScriptFunction("g", () => "JS");
  c.addShortcode("g", () => "SC");
  c.addShortcode("h", () => "SC");
  c.addJavaScriptFunction("h", () => "JS");
  return { dir: { input: "site", output: "dist" } };
};
"#,
            ),
            (
                "site/_includes/idx.11ty.js",
                "module.exports = function (d) { return [this.a(), this.b(), this.c('x'), this.d('y'), this.e('z'), this.f('B', 'T'), this.g(), this.h()].join('|'); };\n",
            ),
            ("site/index.md", "---\nlayout: idx.11ty.js\n---\nhello\n"),
        ],
        &["--output", "out"],
    );
    assert!(o.status.success(), "{}", text(&o));
    let html = fs::read_to_string(t.path().join("out/index.html")).unwrap();
    assert!(html.contains("FILTER|SC|X|y!|z?|TB|SC|JS"), "{html}");
}

/// `addMarkdownHighlighter(fn)` from a plugin in `node_modules` is the markdown library's
/// `highlight` option (11ty sets it on the library), so a fenced block renders through it.
#[test]
fn add_markdown_highlighter_from_a_plugin_highlights_fences() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            (
                "node_modules/fake-hl/index.js",
                "module.exports = (cfg) => cfg.addMarkdownHighlighter((code, lang) => `<pre class=\"hl ${lang}\">${code.toUpperCase()}</pre>`);\n",
            ),
            (
                "eleventy.config.js",
                r#"module.exports = function (c) {
  c.addPlugin(require("fake-hl"));
  c.setLibrary("md", {
    opts: {},
    set(o) { Object.assign(this.opts, o); },
    render(src) {
      const m = /```(\w+)\n([\s\S]*?)```/.exec(src);
      return this.opts.highlight(m[2], m[1]) + "\n";
    },
  });
  return { dir: { input: "src" } };
};"#,
            ),
            ("src/index.md", "# Hi\n\n```js\nlet a = 1;\n```\n"),
        ],
        &[],
    );
    let s = text(&o);
    assert!(o.status.success(), "{s}");
    assert!(!s.contains("addMarkdownHighlighter"), "{s}");
    let html = fs::read_to_string(t.path().join("_site/index.html")).unwrap();
    assert!(html.contains("<pre class=\"hl js\">LET A = 1;"), "{html}");
}

/// A highlighter that wraps the one given before it reads that as `eleventyConfig.markdownHighlighter`,
/// `null` before there is one. It may be one a plugin gave, or that of the syntaxhighlight plugin,
/// which Brrrty otherwise runs itself.
#[test]
fn a_markdown_highlighter_can_wrap_the_one_before_it() {
    if !has_node() {
        return;
    }
    let library = r#"c.setLibrary("md", {
    opts: {},
    set(o) { Object.assign(this.opts, o); },
    render(src) {
      return src.replace(/```(\w+)\n([\s\S]*?)```/g, (_, lang, code) => this.opts.highlight(code.trim(), lang));
    },
  });"#;
    let wraps = r#"c.addPlugin((c) => {
    const before = c.markdownHighlighter;
    c.addMarkdownHighlighter((str, lang) => (lang === "mermaid" ? `<pre class="mermaid">${str}</pre>` : before ? before(str, lang) : "none"));
  });"#;
    let page = [("src/index.md", "```js\na\n```\n\n```mermaid\ng\n```\n")];
    let built = |first: &str| {
        let config = format!(
            "module.exports = function (c) {{\n  const start = c.markdownHighlighter;\n  c.addFilter('start', () => String(start));\n  {first}\n  {wraps}\n  {library}\n  return {{ dir: {{ input: 'src' }} }};\n}};"
        );
        let (t, o) = build_highlight("5.0.2", &config, &page);
        assert!(o.status.success(), "{}", text(&o));
        fs::read_to_string(t.path().join("_site/index.html")).unwrap()
    };
    let own = "c.addPlugin((c) => { c.addMarkdownHighlighter((str, lang) => `<pre class=\"${lang}\">${str}</pre>`); });";
    let package = "c.addPlugin(require('@11ty/eleventy-plugin-syntaxhighlight'));";
    for (first, js) in [
        (own, "<pre class=\"js\">a</pre>"),
        (package, "<pre>stub</pre>"),
        ("", "none"),
    ] {
        let html = built(first);
        assert!(html.contains(js), "{first}: {html}");
        assert!(html.contains("<pre class=\"mermaid\">g</pre>"), "{html}");
    }
}

/// A collection function that changes the items it was given and keeps them
/// (a memo), and a second one that returns the kept items: the worker forgot
/// the first call's items, so the refusal names that, not a bare Proxy.
#[test]
fn js_collection_returning_kept_changed_items_names_the_cause() {
    if !has_node() {
        return;
    }
    let config = r#"let cache;
const all = (c) => (cache ??= c.getFilteredByGlob("src/p/*.md").map((p) => { p.url = "/x/"; return p; }));
module.exports = function (eleventyConfig) {
  eleventyConfig.addCollection("first", (c) => all(c));
  eleventyConfig.addCollection("second", (c) => all(c).filter(() => true));
  return { dir: { input: "src" } };
};
"#;
    let (_t, o) = build_with(
        &[
            (
                "brrrty.config.rhai",
                "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
            ),
            ("eleventy.config.js", config),
            ("src/p/1.md", "---\npermalink: false\n---\n"),
            ("src/p/2.md", "---\npermalink: false\n---\n"),
        ],
        &[],
    );
    let out = text(&o);
    assert!(!o.status.success(), "{out}");
    assert!(out.contains("collection `second` failed"), "{out}");
    assert!(
        out.contains("an item an earlier call changed and kept"),
        "{out}"
    );
}

/// `BRRRTY_JS_TRACE` splits the wait on Node by the kind of request, so a slow site's log says
/// which kind to go after.
#[test]
fn the_js_trace_splits_the_wait_on_node_by_request_kind() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        (
            "eleventy.config.js",
            "module.exports = (c) => { c.addFilter(\"up\", (s) => String(s).toUpperCase()); return {}; };\n",
        ),
        ("index.njk", "{{ 'x' | up }}\n"),
    ]);
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .args(["build", "--no-order-check"])
        .env("BRRRTY_JS_TRACE", "1")
        .output()
        .expect("run brrrty");
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    assert!(
        out.lines().any(|l| l.starts_with("note:   ")
            && l.contains(" requests, ")
            && l.contains("s waiting on Node")),
        "{out}"
    );
}

/// The trace also splits the `call` wait by the function called, so a log says which function
/// to go after, not only which kind of request.
#[test]
fn the_js_trace_splits_the_call_wait_by_function() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        (
            "eleventy.config.js",
            "module.exports = (c) => { c.addFilter(\"up\", (s) => String(s).toUpperCase()); return {}; };\n",
        ),
        (
            "_data/u.js",
            "module.exports = { shout: (s) => String(s).toUpperCase() };\n",
        ),
        ("index.njk", "{{ u.shout('x') }}\n"),
    ]);
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .args(["build"])
        .env("BRRRTY_JS_TRACE", "1")
        .output()
        .expect("run brrrty");
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    assert!(
        out.lines().any(|l| l.starts_with("note:   function #")
            && l.contains(" calls, ")
            && l.contains("s waiting on Node")),
        "{out}"
    );
}

#[test]
fn the_js_trace_names_the_functions_its_handles_stand_for() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        (
            "eleventy.config.js",
            "module.exports = (c) => { c.addFilter(\"upfilter\", (s) => String(s).toUpperCase()); return {}; };\n",
        ),
        ("index.njk", "{{ 'x' | upfilter }}\n"),
    ]);
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .args(["build"])
        .env("BRRRTY_JS_TRACE", "1")
        .output()
        .expect("run brrrty");
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    assert!(
        out.lines()
            .any(|l| l.starts_with("note: function #") && l.contains("\"upfilter\"")),
        "{out}"
    );
}

/// A stand-in for a `nunjucks.Environment`: enough of its API for `setLibrary("njk", env)`.
const NJK_STUB_ENV: &str = r#"const env = {
  filters: {},
  globals: {},
  getFilter(n) { if (!this.filters[n]) throw new Error("filter not found: " + n); return this.filters[n]; },
  addFilter(n, f) { this.filters[n] = f; },
  addGlobal(n, v) { this.globals[n] = v; },
  renderString(src, data) { return RENDER; },
};"#;

fn njk_stub_config(render: &str) -> String {
    format!(
        "{}\nmodule.exports = function (c) {{ c.setLibrary(\"njk\", env); return {{ dir: {{ input: \"src\" }} }}; }};",
        NJK_STUB_ENV.replace("RENDER", render)
    )
}

/// The site's own environment throwing is 11ty's failure too, and the help says so.
#[test]
fn an_njk_library_that_throws_fails_the_page_as_the_sites_own_error() {
    if !has_node() {
        return;
    }
    let (_t, o) = build_with(
        &[
            (
                "eleventy.config.js",
                &njk_stub_config(r#"(() => { throw new Error("kaboom"); })()"#),
            ),
            ("src/index.njk", "{{ 1 }}"),
        ],
        &[],
    );
    let s = text(&o);
    assert!(!o.status.success(), "{s}");
    assert!(s.contains("kaboom"), "{s}");
    assert!(s.contains("11ty stops the build when"), "{s}");
    assert!(!s.contains("gap in how Brrrty"), "{s}");
}

/// A filter Brrrty doesn't have and the environment lacks is Brrrty's gap, not the site's
/// throw: the help says 11ty builds it.
#[test]
fn an_njk_library_missing_a_filter_is_a_brrrty_gap_not_an_11ty_failure() {
    if !has_node() {
        return;
    }
    let (_t, o) = build_with(
        &[
            (
                "eleventy.config.js",
                &njk_stub_config(r#"this.getFilter("noSuchFilter")("x")"#),
            ),
            ("src/index.njk", "{{ 1 }}"),
        ],
        &[],
    );
    let s = text(&o);
    assert!(!o.status.success(), "{s}");
    assert!(s.contains("noSuchFilter"), "{s}");
    assert!(s.contains("gap in how Brrrty"), "{s}");
    assert!(!s.contains("11ty stops the build"), "{s}");
}

/// 11ty's own filters are on the site's environment: `url` runs for it, with the config's
/// `pathPrefix`.
#[test]
fn an_njk_library_gets_11tys_own_filters() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            (
                "eleventy.config.js",
                &njk_stub_config(
                    r#"this.getFilter("url")("/x/") + this.getFilter("slugify")("A B")"#,
                ),
            ),
            ("src/index.njk", "{{ 1 }}"),
        ],
        &[],
    );
    let s = text(&o);
    assert!(o.status.success(), "{s}");
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "/x/a-b"
    );
}

/// The environment calls its filters as nunjucks does: `getFilter(name).call(context, ...)`, with
/// the page's data as `context.ctx`.
fn njk_stub_ctx_config(render: &str, extra: &str) -> String {
    format!(
        "{}\nmodule.exports = function (c) {{ c.setLibrary(\"njk\", env); {extra} return {{ dir: {{ input: \"src\" }} }}; }};",
        NJK_STUB_ENV.replace("RENDER", render)
    )
}

/// A site's own filter runs once per call, and a filter Brrrty answers (`url`) doesn't render the
/// template again: 11ty writes `x#1 /y/`, a second round would write `x#2 /y/`.
#[test]
fn an_njk_library_runs_the_sites_filters_once_beside_a_filter_brrrty_answers() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            (
                "eleventy.config.js",
                &njk_stub_ctx_config(
                    r#"(() => { const c = { ctx: data }; return this.getFilter("count").call(c, "x") + " " + this.getFilter("url").call(c, "/y/"); })()"#,
                    r##"let n = 0; c.addFilter("count", (s) => s + "#" + (++n));"##,
                ),
            ),
            ("src/index.njk", "{{ 1 }}"),
        ],
        &[],
    );
    let s = text(&o);
    assert!(o.status.success(), "{s}");
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "x#1 /y/"
    );
}

/// 11ty's collection filters take collection items (which JSON can't carry): the next post of a
/// collection through the environment.
#[test]
fn an_njk_library_gets_the_collection_item_filters() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            (
                "eleventy.config.js",
                &njk_stub_config(
                    r#"(() => { const col = data.collections.post; const n = this.getFilter("getNextCollectionItem").call({ ctx: data }, col, col[0]); return n ? n.url : "none"; })()"#,
                ),
            ),
            ("src/posts/a.njk", "---\ntags: post\n---\n{{ 1 }}"),
            ("src/posts/b.njk", "---\ntags: post\n---\n{{ 1 }}"),
        ],
        &[],
    );
    let s = text(&o);
    assert!(o.status.success(), "{s}");
    assert_eq!(
        fs::read_to_string(t.path().join("_site/posts/a/index.html")).unwrap(),
        "/posts/b/"
    );
}

/// A config filter on the environment has 11ty's `this`: `page`, `eleventy` and `ctx` of the
/// template being rendered.
#[test]
fn an_njk_library_gives_config_filters_11tys_this() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            (
                "eleventy.config.js",
                &njk_stub_ctx_config(
                    r#"this.getFilter("where").call({ ctx: data }, "x")"#,
                    r#"c.addFilter("where", function (s) { return s + "@" + this.page.url + (this.ctx === undefined ? "!" : "") + (this.eleventy === undefined ? "?" : ""); });"#,
                ),
            ),
            ("src/index.njk", "{{ 1 }}"),
        ],
        &[],
    );
    let s = text(&o);
    assert!(o.status.success(), "{s}");
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "x@/"
    );
}

/// A `nunjucks` that counts how often a layout's source is compiled: `Template` compiles when it
/// first renders, as nunjucks's does, and the layout prints the count so far.
const NUNJUCKS_COMPILE_COUNTER: &str = r#"let compiled = 0;
class Template {
  constructor(src, env, path) { this.src = src; this.env = env; this.path = path; this.done = false; }
  render(ctx) {
    if (!this.done) { this.done = true; if (this.src.includes("LAYOUT")) compiled++; }
    return this.src.replace("{{compiles}}", String(compiled)).replace("{{content}}", String(ctx.content));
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

/// A layout shared by many pages is compiled once, as 11ty does (it keeps the compiled layout):
/// recompiling it for every page costs minutes on a site of a thousand pages.
#[test]
fn an_njk_library_compiles_a_shared_layout_once() {
    if !has_node() {
        return;
    }
    let mut files: Vec<(String, String)> = (0..5)
        .map(|i| {
            (
                format!("src/p{i}.njk"),
                format!("---\nlayout: l.njk\n---\npage {i}"),
            )
        })
        .collect();
    files.push((
        "src/_includes/l.njk".into(),
        "LAYOUT compiles={{compiles}} {{content}}".into(),
    ));
    files.push((
        "node_modules/nunjucks/index.js".into(),
        NUNJUCKS_COMPILE_COUNTER.into(),
    ));
    files.push((
        "eleventy.config.js".into(),
        r#"const nj = require("nunjucks");
module.exports = function (c) { c.setLibrary("njk", new nj.Environment()); return { dir: { input: "src" } }; };"#
            .into(),
    ));
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let (t, o) = build_with(&refs, &[]);
    let s = text(&o);
    assert!(o.status.success(), "{s}");
    for i in 0..5 {
        let out = fs::read_to_string(t.path().join(format!("_site/p{i}/index.html"))).unwrap();
        assert!(out.contains("compiles=1 "), "page {i}: {out}\n{s}");
    }
}

/// A `nunjucks` whose layouts call the site's `slow` filter on the page's `items`: `{{slow}}`.
const NUNJUCKS_CALLS_SLOW: &str = r#"class Template {
  constructor(src, env, path) { this.src = src; this.env = env; }
  render(ctx) {
    return this.src.replace("{{slow}}", () => String(this.env.getFilter("slow")(ctx.items))).replace("{{content}}", String(ctx.content));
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

/// A site's own filter that reads more of the site's data in one call than the limit (here 50
/// reads; a call gets 200,000) is refused, naming the filter and the limit, instead of the
/// build running on for the hour that a filter going over a thousand-page collection on every page
/// takes through Brrrty's layer around the site's data. The refusal is the same for every page
/// that calls it, so the replay check agrees with it.
#[test]
fn an_njk_library_refuses_a_site_filter_that_reads_too_much() {
    if !has_node() {
        return;
    }
    let mut files: Vec<(String, String)> = (0..5)
        .map(|i| {
            (
                format!("src/p{i}.njk"),
                format!("---\nlayout: l.njk\n---\npage {i}"),
            )
        })
        .collect();
    files.push((
        "src/_includes/l.njk".into(),
        "LAYOUT {{slow}} {{content}}".into(),
    ));
    files.push((
        "node_modules/nunjucks/index.js".into(),
        NUNJUCKS_CALLS_SLOW.into(),
    ));
    files.push((
        "eleventy.config.js".into(),
        r#"const nj = require("nunjucks");
module.exports = function (c) {
  c.setLibrary("njk", new nj.Environment());
  c.addGlobalData("items", () => Array.from({ length: 100 }, (_, i) => ({ a: i })));
  c.addFilter("slow", (items) => { let n = 0; for (const i of items) n += i.a; return n; });
  return { dir: { input: "src" } };
};"#
        .into(),
    ));
    let mut all = vec![("brrrty.config.rhai", "config.set_js_config(\"node\");\n")];
    all.extend(files.iter().map(|(a, b)| (a.as_str(), b.as_str())));
    let t = site(&all);
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .arg("build")
        .env("BRRRTY_JS_FILTER_READS_MAX", "50")
        .output()
        .expect("run brrrty");
    let s = text(&o);
    assert!(!o.status.success(), "{s}");
    assert!(s.contains("the filter `slow`"), "{s}");
    assert!(s.contains("reads more than 50 properties"), "{s}");
    assert!(!s.contains("11ty stops the build"), "{s}");
    assert!(!s.contains("js-data-impure"), "{s}");
}

const NUNJUCKS_PROBES_STACK: &str = r#"class Template {
  constructor(src, env, path) { this.src = src; this.env = env; }
  render(ctx) {
    try {
      return String(ctx.collections.all[0].templateContent) + this.src;
    } catch (e) {
      require("fs").appendFileSync(require("path").join(__dirname, "..", "..", "probe.txt"), new Error("probe").stack.split("\n").length + "\n");
      throw e;
    }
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

/// A refused read inside an njk render is thrown through nunjucks, which builds a pretty-printed
/// stack for it; a site whose pages each list others' content has thousands of them. Once a
/// call is refused its errors' stacks are never read, so none is captured: an error made after
/// the refusal in the same tick has no frames. The pages' own renders make the read: a layout's
/// is given every page's content.
#[test]
fn a_refused_read_in_an_njk_render_captures_no_stacks() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        ("src/a.njk", "---\nlayout: l.njk\n---\n{{ 1 }}a"),
        ("src/b.njk", "---\nlayout: l.njk\n---\n{{ 1 }}b"),
        ("src/_includes/l.njk", "L {{content}}"),
        ("node_modules/nunjucks/index.js", NUNJUCKS_PROBES_STACK),
        (
            "eleventy.config.js",
            r#"const nj = require("nunjucks");
module.exports = function (c) {
  c.setLibrary("njk", new nj.Environment());
  return { dir: { input: "src" } };
};"#,
        ),
    ]);
    let _ = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .arg("build")
        .output()
        .expect("run brrrty");
    let probe = std::fs::read_to_string(t.path().join("probe.txt")).unwrap_or_default();
    assert!(!probe.is_empty(), "the render never read the trapped key");
    assert!(
        probe.lines().all(|l| l == "1"),
        "an error made after a refusal captured frames: {probe}"
    );
}

/// A function that reads a collection item's content the worker can't be given (here the site's
/// code froze the item, so the content can't be filled in) made its page render again for ever:
/// 1.59 million refusals in ten minutes on a corpus site. A page that waited for content, got it
/// rendered, and still can't read it is refused, saying so.
#[test]
fn a_page_whose_function_cannot_be_given_an_items_content_is_refused_not_repeated() {
    if !has_node() {
        return;
    }
    let mut files: Vec<(String, String)> = (0..5)
        .map(|i| {
            (
                format!("src/item{i}.md"),
                format!("---\ntags: item\n---\nbody {i}\n"),
            )
        })
        .collect();
    files.push((
        "eleventy.config.js".to_string(),
        njk_stub_config(
            r#"(data.collections.item ? (data.collections.item.forEach((p) => Object.freeze(p)), data.collections.item.map((p) => p.templateContent.trim()).join("|")) : src)"#,
        ),
    ));
    files.push(("src/index.njk".to_string(), "{{ 1 }}".to_string()));
    files.push((
        "brrrty.config.rhai".to_string(),
        "config.set_js_config(\"node\");\n".to_string(),
    ));
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let t = site(&refs);
    let mut child = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .args(["build", "--no-order-check"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("run brrrty");
    let start = std::time::Instant::now();
    let status = loop {
        if let Some(s) = child.try_wait().unwrap() {
            break s;
        }
        if start.elapsed() > std::time::Duration::from_secs(30) {
            let _ = child.kill();
            let _ = child.wait();
            panic!("the build never ended: a frozen item's content is refused again and again");
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    assert!(!status.success());
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .args(["build", "--no-order-check"])
        .output()
        .expect("run brrrty");
    let out = text(&o);
    assert!(
        out.contains("could not be handed to the JavaScript function reading it"),
        "{out}"
    );
}

/// A dated page of the in-place sort fixtures.
fn dated(title: &str, date: &str) -> String {
    format!("---\ntitle: {title}\ndate: {date}\npermalink: false\n---\n{title}\n")
}

/// Expected from 11ty 3.1.8 (probe `coll-sort-shared`): collections that share one
/// `getFilteredByGlob` list see a later one's in-place sort or reverse, a collection computed
/// after it sees the new order, and a page paginated before it keeps its item.
#[test]
fn js_collections_sharing_a_glob_list_follow_an_in_place_sort() {
    if !has_node() {
        return;
    }
    let config = r#"const t = (l) => l.map((p) => p.data.title).join("");
module.exports = function (c) {
  let memo, rev, nest;
  const get = (col) => (memo ??= col.getFilteredByGlob("src/p/*.md"));
  c.addCollection("a", (col) => get(col));
  c.addCollection("b", (col) => get(col).sort((x) => (x.data.title === "B" ? -1 : 1)).filter((p) => p.data.title !== "C"));
  c.addCollection("c", (col) => get(col).slice());
  c.addCollection("d", (col) => (rev ??= col.getFilteredByGlob("src/p/*.md")));
  c.addCollection("e", (col) => rev.reverse());
  c.addCollection("f", (col) => ({ list: (nest ??= col.getFilteredByGlob("src/p/*.md")) }));
  c.addCollection("g", (col) => { nest.sort((x, y) => (x.data.title < y.data.title ? 1 : -1)); return nest.slice(0, 1); });
  c.addFilter("t", t);
  return { dir: { input: "src" } };
};
"#;
    let (t, o) = build_with(
        &[
            ("eleventy.config.js", config),
            ("src/p/A.md", &dated("A", "2024-01-01")),
            ("src/p/B.md", &dated("B", "2024-01-02")),
            ("src/p/C.md", &dated("C", "2024-01-03")),
            ("src/p/D.md", &dated("D", "2024-01-04")),
            (
                "src/index.njk",
                "---\npermalink: /out.txt\n---\na={{ collections.a | t }} b={{ collections.b | t }} c={{ collections.c | t }} d={{ collections.d | t }} e={{ collections.e | t }} f={{ collections.f.list | t }} g={{ collections.g | t }}",
            ),
            (
                "src/pag.njk",
                "---\npagination:\n  data: collections.a\n  size: 1\n  alias: it\npermalink: \"/pag/{{ pagination.pageNumber }}.txt\"\n---\n{{ it.data.title }} now={{ collections.a | t }}",
            ),
        ],
        &[],
    );
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    let read = |name: &str| fs::read_to_string(t.path().join("_site").join(name)).unwrap();
    assert_eq!(
        read("out.txt"),
        "a=BACD b=BAD c=BACD d=DCBA e=DCBA f=DCBA g=D"
    );
    for (i, title) in ["A", "B", "C", "D"].iter().enumerate() {
        assert_eq!(read(&format!("pag/{i}.txt")), format!("{title} now=BACD"));
    }
}

/// 11ty calls each callback once, and so must Brrrty beside a `.11ty.js` page, whose add order
/// it doesn't know: a sort in place must not land twice (this comparator reverses the list each
/// time). A callback that asks for that order is tried more than once, so one that sorts a
/// shared list too is refused, not built from what the tries left.
#[test]
fn js_collection_in_place_sort_lands_once_when_the_add_order_is_unknown() {
    if !has_node() {
        return;
    }
    let build = |c: &str| {
        let config = format!(
            r#"let memo;
const get = (c) => (memo ??= c.getFilteredByGlob("src/p/*.md"));
module.exports = function (c) {{
  c.addCollection("a", (col) => get(col));
  c.addCollection("b", (col) => get(col).sort(() => -1).slice(0, 2));
  c.addCollection("c", (col) => {c});
  c.addFilter("t", (l) => l.map((p) => p.data.title).join(""));
  return {{ dir: {{ input: "src" }} }};
}};
"#
        );
        build_with(
            &[
                ("eleventy.config.js", &config),
                ("src/p/A.md", &dated("A", "2024-01-01")),
                ("src/p/B.md", &dated("B", "2024-01-02")),
                ("src/p/C.md", &dated("C", "2024-01-03")),
                (
                    "src/x.11ty.js",
                    "module.exports = { data: { permalink: '/x.txt' }, render: () => 'x' };\n",
                ),
                (
                    "src/index.njk",
                    "---\npermalink: /out.txt\n---\na={{ collections.a | t }} b={{ collections.b | t }} c={{ collections.c | t }}",
                ),
            ],
            &[],
        )
    };
    let by_date = "col.getAll().filter((p) => p.data.title).sort((x, y) => x.date - y.date)";
    let (t, o) = build(by_date);
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    assert_eq!(
        fs::read_to_string(t.path().join("_site/out.txt")).unwrap(),
        "a=CBA b=CB c=ABC"
    );
    let (t, o) = build(&format!("[...get(col).sort(() => -1), ...{by_date}]"));
    let out = text(&o);
    assert!(!o.status.success(), "{out}");
    assert!(
        out.contains("in the order 11ty added them") || out.contains("in another order"),
        "{out}"
    );
    assert!(!t.path().join("_site/out.txt").exists(), "{out}");
}

/// A callback that catches the refusal of `getAll()` beside a `.11ty.js` page would go on
/// without the pages, which 11ty gives it: its result is the refusal all the same.
#[test]
fn js_collection_catching_the_add_order_refusal_is_still_refused() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (c) {
  c.addCollection("a", (col) => {
    try {
      return col.getAll().map((p) => p.inputPath);
    } catch (e) {
      return ["none"];
    }
  });
  return { dir: { input: "src" } };
};
"#;
    let (t, o) = build_with(
        &[
            ("eleventy.config.js", config),
            ("src/A.md", "A\n"),
            ("src/B.md", "B\n"),
            (
                "src/x.11ty.js",
                "module.exports = { data: { permalink: '/x.txt' }, render: () => 'x' };\n",
            ),
            (
                "src/index.njk",
                "---\npermalink: /out.txt\n---\n{{ collections.a | join(\",\") }}",
            ),
        ],
        &[],
    );
    let out = text(&o);
    assert!(!o.status.success(), "{out}");
    assert!(out.contains("in the order 11ty added them"), "{out}");
    assert!(!t.path().join("_site/out.txt").exists(), "{out}");
}

/// Only a sort or reverse of a `getFilteredByGlob` list is followed. A splice, or a sort of any
/// other list an earlier collection returned (by itself or inside its result), changes that
/// collection in 11ty too, so Brrrty refuses it, naming both.
#[test]
fn js_collection_changing_an_earlier_collections_array_otherwise_is_refused() {
    if !has_node() {
        return;
    }
    let glob = r#"col.getFilteredByGlob("src/p/*.md")"#;
    for (list, wrap, change) in [
        (glob, "l", "l.splice(0, 1)"),
        (glob, "l", "l.push(l[0])"),
        (glob, "({ inner: { l } })", "l.pop()"),
        ("col.getFilteredByTag(\"t\")", "l", "l.reverse()"),
        ("[3, 1, 2]", "l", "l.sort()"),
    ] {
        let config = format!(
            "let l;\nmodule.exports = (c) => {{\n  c.addCollection(\"a\", (col) => {{ l = {list}; return {wrap}; }});\n  c.addCollection(\"b\", () => {{ {change}; return []; }});\n  return {{ dir: {{ input: \"src\" }} }};\n}};\n"
        );
        let page = |t: &str, d: &str| format!("---\ntitle: {t}\ndate: {d}\ntags: t\n---\n{t}\n");
        let (_t, o) = build_with(
            &[
                ("eleventy.config.js", &config),
                ("src/p/A.md", &page("A", "2024-01-01")),
                ("src/p/B.md", &page("B", "2024-01-02")),
                ("src/p/C.md", &page("C", "2024-01-03")),
                ("src/index.njk", "{{ collections.b | length }}"),
            ],
            &[],
        );
        let out = text(&o);
        assert!(!o.status.success(), "{list} {change}: {out}");
        assert!(
            out.contains("collection `b`")
                && out.contains("in place")
                && out.contains("collection `a`"),
            "{list} {change}: {out}"
        );
    }
}

/// In 11ty a filter that sorts a shared collection in place changes it for every page
/// rendered after it. Brrrty refuses the page that calls the filter, so a later page that
/// reads the collection must be refused too, naming the filter and the collection, not
/// written with the old order. A later page that reads another collection is unaffected.
#[test]
fn a_page_after_one_whose_filter_sorts_a_collection_in_place_is_refused() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (c) {
  let memo;
  c.addCollection("uniq", (col) => (memo ??= col.getFilteredByGlob("src/p/*.md")).filter(() => true));
  c.addCollection("other", (col) => col.getFilteredByGlob("src/p/*.md").filter(() => true));
  c.addFilter("by_date", (list) => list.sort((a, b) => b.data.rank - a.data.rank));
  return { dir: { input: "src" } };
};
"#;
    let item = |n: u32| format!("---\ntitle: T{n}\nrank: {n}\n---\nx\n");
    let reads = |name: &str, f: &str, link: &str| {
        format!(
            "---\npermalink: {link}.txt\n---\n{{% for i in collections.{name}{f} %}}{{{{ i.data.title }}}},{{% endfor %}}"
        )
    };
    let (t, o) = build_with(
        &[
            ("eleventy.config.js", config),
            ("src/p/p1.md", &item(1)),
            ("src/p/p2.md", &item(2)),
            ("src/p/p3.md", &item(3)),
            ("src/a.njk", &reads("uniq", "", "a")),
            ("src/b.njk", &reads("uniq", " | by_date", "b")),
            ("src/c.njk", &reads("other", "", "c")),
            ("src/y.njk", &reads("uniq", "", "y")),
            ("src/z.njk", &reads("uniq", "", "z")),
        ],
        &[],
    );
    let out = text(&o);
    let site = t.path().join("_site");
    // Before the sort, 11ty's page sees the old order.
    assert_eq!(
        fs::read_to_string(site.join("a.txt")).unwrap(),
        "T1,T2,T3,",
        "{out}"
    );
    // Another collection is not what the sort changed.
    assert_eq!(
        fs::read_to_string(site.join("c.txt")).unwrap(),
        "T1,T2,T3,",
        "{out}"
    );
    for name in ["y", "z"] {
        match fs::read_to_string(site.join(format!("{name}.txt"))) {
            Ok(got) => assert_eq!(got, "T3,T2,T1,", "{name}: {out}"),
            Err(_) => {
                let line = out
                    .lines()
                    .find(|l| l.contains(&format!("src/{name}.njk")))
                    .unwrap_or_else(|| panic!("no refusal for {name}: {out}"));
                assert!(
                    line.contains("by_date") && line.contains("`uniq`"),
                    "{name}: {out}"
                );
            }
        }
    }
}

/// A config filter reads `item.template.frontMatter` of collection items: `data` is the front
/// matter only (not the data cascade) and `content` the body after it.
#[test]
fn config_filter_reads_template_front_matter_of_collection_items() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (c) {
  c.addFilter("titles", function (coll) {
    return coll.map((p) => p.template.frontMatter.data.title + ":" + JSON.stringify(p.template.frontMatter.data.cascade) + ":" + p.template.frontMatter.content.trim()).join(",");
  });
  c.addCollection("pages", (api) => api.getFilteredByGlob("src/pages/*.md"));
  return { dir: { input: "src", output: "_site" } };
};
"#;
    let (t, o) = build_with(
        &[
            ("package.json", r#"{"name":"fx","private":true}"#),
            (".eleventy.js", config),
            ("src/pages/a.md", "---\ntitle: One\n---\nbody a\n"),
            ("src/pages/b.md", "---\ntitle: Two\n---\nbody b\n"),
            ("src/pages/pages.json", r#"{"cascade":"x"}"#),
            (
                "src/t.njk",
                "---\npermalink: /t.txt\n---\n{{ collections.pages | titles }}",
            ),
        ],
        &["--js-config", "node", "--js-data", "node"],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/t.txt"))
            .unwrap()
            .trim(),
        "One:undefined:body a,Two:undefined:body b"
    );
}

/// A collection item's hidden worker keys (`$frontMatter`, `$unpreprocessed`) don't count
/// towards its `length` in nunjucks or its `size` in liquid: both match an item without them.
#[test]
fn item_key_count_skips_hidden_worker_keys() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            ("package.json", r#"{"name":"fx","private":true}"#),
            (
                ".eleventy.js",
                "module.exports = () => ({ dir: { input: \"src\", output: \"_site\" } });\n",
            ),
            ("src/pages/a.md", "---\ntitle: One\n---\nbody a\n"),
            (
                "src/k.njk",
                "---\npermalink: /k.txt\n---\n{% for p in collections.all %}{% if p.data.title %}{{ p | length }}{% endif %}{% endfor %}",
            ),
            (
                "src/l.liquid",
                "---\npermalink: /l.txt\n---\n{% for p in collections.all %}{% if p.data.title %}{{ p.size }}{% endif %}{% endfor %}",
            ),
        ],
        &["--js-config", "node", "--js-data", "node"],
    );
    assert!(o.status.success(), "{}", text(&o));
    let read = |p: &str| fs::read_to_string(t.path().join(p)).unwrap();
    assert_eq!(read("_site/k.txt").trim(), "13");
    assert_eq!(read("_site/l.txt").trim(), "13");
}

#[test]
fn get_filter_at_config_time_returns_the_url_filter() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            (
                "eleventy.config.js",
                "module.exports = function (c) {\n  const early = c.getFilter(\"url\");\n  c.addFilter(\"late\", function (p) { return \"early:\" + (typeof early === \"function\" ? early(p) : typeof early) + \" late:\" + c.getFilter(\"url\")(p); });\n  return { dir: { input: \"src\" }, pathPrefix: \"/pre/\" };\n};\n",
            ),
            ("src/index.njk", "{{ \"/a/\" | late }}"),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    let a = fs::read_to_string(t.path().join("_site/index.html")).unwrap();
    assert_eq!(a, "early:/pre/a/ late:/pre/a/");
}

#[test]
fn early_get_filter_stays_the_built_in_after_a_later_add_filter() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            (
                "eleventy.config.js",
                "module.exports = function (c) {\n  const early = c.getFilter(\"url\");\n  c.addFilter(\"url\", function (p) { return \"custom:\" + p; });\n  c.addFilter(\"probe\", function (p) { return early(p); });\n  return { dir: { input: \"src\" }, pathPrefix: \"/pre/\" };\n};\n",
            ),
            ("src/index.njk", "{{ \"/a/\" | probe }}"),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    let a = fs::read_to_string(t.path().join("_site/index.html")).unwrap();
    assert_eq!(a, "/pre/a/");
}

#[test]
fn early_get_filter_returns_functions_for_the_3x_built_ins() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            (
                "eleventy.config.js",
                "module.exports = function (c) {\n  const names = [\"url\", \"slug\", \"log\", \"getCollectionItemIndex\", \"getCollectionItem\", \"getPreviousCollectionItem\", \"getNextCollectionItem\", \"inputPathToUrl\", \"renderTransforms\", \"nope\"];\n  const seen = names.map((n) => n + \"=\" + typeof c.getFilter(n));\n  c.addFilter(\"seen\", () => seen.join(\" \"));\n  return { dir: { input: \"src\" } };\n};\n",
            ),
            ("src/index.njk", "{{ 1 | seen }}"),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    let a = fs::read_to_string(t.path().join("_site/index.html")).unwrap();
    assert_eq!(
        a,
        "url=function slug=function log=function getCollectionItemIndex=function getCollectionItem=function getPreviousCollectionItem=function getNextCollectionItem=function inputPathToUrl=function renderTransforms=function nope=undefined"
    );
}

/// What an early `getFilter` returns for a collection item filter, and what a Liquid template
/// calls by that name, find the neighbour.
#[test]
fn early_and_liquid_collection_item_filters_find_the_neighbour() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            (
                "eleventy.config.js",
                "module.exports = function (c) {\n  const next = c.getFilter(\"getNextCollectionItem\");\n  c.addFilter(\"nextUrl\", function (list) { return next.call(this, list)?.url; });\n  return { dir: { input: \"src\" } };\n};\n",
            ),
            (
                "src/a.njk",
                "---\ntags: p\n---\n{{ collections.p | nextUrl }}",
            ),
            (
                "src/b.liquid",
                "---\ntags: p\n---\n{% assign prev = collections.p | getPreviousCollectionItem %}{{ prev.url }}",
            ),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    let read = |p: &str| fs::read_to_string(t.path().join("_site").join(p)).unwrap();
    assert_eq!(read("a/index.html"), "/b/");
    assert_eq!(read("b/index.html"), "/a/");
}

#[test]
fn a_collection_that_cannot_hold_an_undated_page_still_builds() {
    if !has_node() {
        return;
    }
    // `tags.njk` paginates `allTags`, which fails (`getAll()` with an unknown
    // order), so it has no date Brrrty can read. `pages` is a glob that can
    // never hold it, so a page reading `pages` must still build.
    let config = r#"module.exports = function (c) {
  c.addCollection("pages", (col) => [...col.getFilteredByGlob("src/posts/*.md")]);
  c.addCollection("allTags", (col) => {
    const seen = new Set();
    for (const p of col.getAll()) for (const t of p.data.tags || []) seen.add(t);
    return [...seen].map((t) => ({ slug: t, title: t }));
  });
  return { dir: { input: "src" } };
};
"#;
    let (t, o) = build_with(
        &[
            ("eleventy.config.js", config),
            (
                "src/tags.njk",
                "---\npagination: {data: collections.allTags, size: 1, alias: one}\npermalink: \"tags/{{ one.slug }}/\"\n---\n{{ one.title }}\n",
            ),
            ("src/posts/one.md", "---\ntags: [a, b]\n---\none\n"),
            ("src/posts/two.md", "---\ntags: [c]\n---\ntwo\n"),
            (
                "src/x.11ty.js",
                "module.exports = class { data() { return { permalink: \"x.txt\" }; } render() { return \"x\"; } };\n",
            ),
            (
                "src/list.njk",
                "---\npermalink: list.txt\n---\n{% for p in collections.pages %}{{ p.url }}{% endfor %}\n",
            ),
        ],
        &["--js-data=node"],
    );
    let said = text(&o);
    let list = fs::read_to_string(t.path().join("_site/list.txt")).unwrap_or_default();
    assert!(
        list.contains("/posts/one/") && list.contains("/posts/two/"),
        "list.txt: {list:?}\n{said}"
    );
    assert!(said.contains("allTags"), "{said}");
    assert!(!said.contains("src/list.njk"), "{said}");
}

#[test]
fn a_collection_that_could_hold_an_undated_page_is_still_refused() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (c) {
  c.addCollection("everything", (col) => col.getFilteredByGlob("src/*.njk"));
  c.addCollection("allTags", (col) => { throw new Error("nope"); });
  return { dir: { input: "src" } };
};
"#;
    let (t, o) = build_with(
        &[
            ("eleventy.config.js", config),
            (
                "src/tags.njk",
                "---\npagination: {data: collections.allTags, size: 1, alias: one}\npermalink: \"tags/{{ one.slug }}/\"\n---\n{{ one.title }}\n",
            ),
            (
                "src/list.njk",
                "---\npermalink: list.txt\n---\n{% for p in collections.everything %}{{ p.url }}{% endfor %}\n",
            ),
        ],
        &["--js-data=node"],
    );
    let said = text(&o);
    assert!(!t.path().join("_site/list.txt").exists(), "{said}");
    assert!(said.contains("a page Brrrty couldn't build"), "{said}");
}

/// A paginator of a collection that failed is left out, and so is every list it would be in. Its
/// date is fine, so the refusal must not blame one (brrrty#1128).
#[test]
fn a_list_holding_a_refused_paginator_does_not_blame_its_date() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (c) {
  c.addCollection("broken", (col) => { throw new Error("nope"); });
  return { dir: { input: "src" } };
};
"#;
    let (t, o) = build_with(
        &[
            ("eleventy.config.js", config),
            (
                "src/pages.njk",
                "---\npagination: {data: collections.broken, size: 1, alias: one}\npermalink: \"pages/{{ one.slug }}/\"\n---\n{{ one.title }}\n",
            ),
            (
                "src/list.njk",
                "---\npermalink: list.txt\n---\n{% for p in collections.all %}{{ p.url }}{% endfor %}\n",
            ),
        ],
        &["--js-data=node"],
    );
    let said = text(&o);
    assert!(!t.path().join("_site/list.txt").exists(), "{said}");
    assert!(
        said.contains("holds src/pages.njk, a page Brrrty couldn't build"),
        "{said}"
    );
    assert!(!said.contains("date"), "{said}");
}

/// `getFilter("slugify")` while the config loads is 11ty's own filter, callable later in a
/// collection callback; every built-in filter name answers a function at config time (brrrty#712).
#[test]
fn get_filter_slugify_at_config_time_works_in_a_collection() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (eleventyConfig) {
  const slugifyTag = eleventyConfig.getFilter("slugify");
  const kinds = ["url", "slug", "slugify", "log", "inputPathToUrl", "renderTransforms", "getCollectionItem", "getPreviousCollectionItem", "getNextCollectionItem"]
    .map((n) => typeof eleventyConfig.getFilter(n)).join(",");
  eleventyConfig.addCollection("tagMeta", () => [{ slug: slugifyTag("Hello World") + "|" + kinds }]);
  return { dir: { input: "src" } };
};
"#;
    let (t, o) = build_with(
        &[
            ("eleventy.config.js", config),
            ("src/index.njk", "{{ collections.tagMeta[0].slug }}"),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "hello-world|function,function,function,function,function,function,function,function,function"
    );
}

#[test]
fn namespace_prefixes_filters_shortcodes_and_paired_shortcodes() {
    if !has_node() {
        return;
    }
    let cfg = "module.exports = function (c) {\n\
  c.namespace(\"my_\", () => {\n\
    c.addFilter(\"shout\", (s) => String(s).toUpperCase());\n\
    c.addShortcode(\"sc\", () => \"SC\");\n\
    c.addPairedShortcode(\"pair\", (body) => \"[\" + body + \"]\");\n\
    c.namespace(\"in_\", () => c.addFilter(\"deep\", () => \"DEEP\"));\n\
  });\n\
  c.addFilter(\"plain\", () => \"PLAIN\");\n\
  c.namespace(\"\", () => c.addFilter(\"bare\", () => \"BARE\"));\n\
  return { dir: { input: \"src\" } };\n};\n";
    let page = "---\n---\n{{ \"hi\" | my_shout }} {% my_sc %} {% my_pair %}x{% endmy_pair %} {{ 1 | in_deep }} {{ 1 | in_plain }} {{ 1 | in_bare }}\n";
    let (t, o) = build_with(&[("eleventy.config.js", cfg), ("src/index.njk", page)], &[]);
    let s = text(&o);
    assert!(!s.contains("not supported"), "{s}");
    let out = fs::read_to_string(t.path().join("_site/index.html")).unwrap();
    assert_eq!(out.trim(), "HI SC [x] DEEP PLAIN BARE", "{s}");
}

// 11ty's `namespace` is async and clears the prefix a microtask after the callback, so sync
// registrations right after an un-awaited call still carry it (here `plain` is `in_plain`).
#[test]
fn namespace_prefix_outlives_an_unawaited_call_until_the_microtask() {
    if !has_node() {
        return;
    }
    let cfg = "module.exports = function (c) {\n\
  c.namespace(\"a_\", async () => { await null; c.addFilter(\"late\", () => \"LATE\"); });\n\
  c.addFilter(\"sync\", () => \"SYNC\");\n\
  return { dir: { input: \"src\" } };\n};\n";
    let page = "---\n---\n{{ 1 | a_late }} {{ 1 | a_sync }}\n";
    let (t, o) = build_with(&[("eleventy.config.js", cfg), ("src/index.njk", page)], &[]);
    let s = text(&o);
    let out = fs::read_to_string(t.path().join("_site/index.html")).unwrap();
    assert_eq!(out.trim(), "LATE SYNC", "{s}");
}

#[test]
fn namespace_prefixes_collections_global_data_and_nunjucks_globals() {
    if !has_node() {
        return;
    }
    let cfg = "module.exports = function (c) {\n\
  c.namespace(\"my_\", () => {\n\
    c.addCollection(\"things\", () => [\"a\", \"b\"]);\n\
    c.addGlobalData(\"site\", { t: \"T\" });\n\
    c.addNunjucksGlobal(\"g\", \"G\");\n\
  });\n\
  return { dir: { input: \"src\" } };\n};\n";
    let page = "---\n---\n[{% for x in collections.my_things %}{{ x }}{% endfor %}][{{ my_site.t }}][{{ my_g }}]\n";
    let (t, o) = build_with(&[("eleventy.config.js", cfg), ("src/index.njk", page)], &[]);
    let s = text(&o);
    let out = fs::read_to_string(t.path().join("_site/index.html")).unwrap();
    assert_eq!(out.trim(), "[ab][T][G]", "{s}");
}

#[test]
fn namespace_applies_to_a_plugin_added_inside_it() {
    if !has_node() {
        return;
    }
    let cfg = "module.exports = function (c) {\n\
  c.addPlugin((cc) => cc.addFilter(\"other\", () => \"OTHER\"));\n\
  c.namespace(\"my_\", () => c.addPlugin((cc) => cc.addFilter(\"pf\", () => \"PF\")));\n\
  return { dir: { input: \"src\" } };\n};\n";
    let page = "---\n---\n{{ 1 | my_pf }} {{ 1 | other }}\n";
    let (t, o) = build_with(&[("eleventy.config.js", cfg), ("src/index.njk", page)], &[]);
    let s = text(&o);
    let out = fs::read_to_string(t.path().join("_site/index.html")).unwrap();
    assert_eq!(out.trim(), "PF OTHER", "{s}");
}

// brrrty#742: a page refused for changing a shared collection must not make a
// later page's in-place sort of a chained filter's own result refuse too. Page order made it
// intermittent, so the build runs several times.
#[test]
fn a_chained_in_place_sort_survives_another_pages_refused_shared_sort() {
    if !has_node() {
        return;
    }
    let config = r#"const sortDateByKey = (c, key = "date") => c.sort((a, b) => new Date(b[key]) - new Date(a[key]));
module.exports = function (eleventyConfig) {
  eleventyConfig.addNunjucksFilter("sortDateByKey", sortDateByKey);
  eleventyConfig.addNunjucksFilter("mark", (c) => { c[0].seen = [1]; return c; });
  eleventyConfig.addNunjucksFilter("byYear", (list, y) => list.filter((b) => new Date(b.dateRead).getUTCFullYear() === y));
  eleventyConfig.addNunjucksFilter("years", (list) => [...new Set(list.map((b) => new Date(b.dateRead).getUTCFullYear()))].sort().reverse());
  return { dir: { input: "src" } };
};
"#;
    let books = r#"{"read":[{"t":"a","dateRead":"2023-01-02"},{"t":"b","dateRead":"2024-03-01"},{"t":"c","dateRead":"2024-05-01"}]}"#;
    let post = |n: u32| format!("---\ntags: posts\ndate: 2024-0{n}-01\n---\nx\n");
    let index = r#"{% for p in collections.posts | mark | sortDateByKey("date") %}{{ p.url }} {% endfor %}"#;
    let page = r#"{%- for y in books.read | years %}{{ y }}:{% for b in books.read | byYear(y) | sortDateByKey("dateRead") %}{{ b.t }}{% endfor %} {% endfor %}"#;
    let mut missing = 0;
    for _ in 0..40 {
        let (t, o) = build_with(
            &[
                ("eleventy.config.js", config),
                ("src/_data/books.json", books),
                ("src/posts/p1.md", &post(1)),
                ("src/posts/p2.md", &post(2)),
                ("src/posts/p3.md", &post(3)),
                ("src/index.njk", index),
                ("src/books.njk", page),
            ],
            &[],
        );
        let out = text(&o);
        assert!(
            out.contains("changes the data it is given"),
            "index.njk is still refused: {out}"
        );
        match fs::read_to_string(t.path().join("_site/books/index.html")) {
            Ok(got) => assert_eq!(got, "2024:cb 2023:a ", "{out}"),
            Err(_) => missing += 1,
        }
    }
    assert_eq!(
        missing, 0,
        "books/index.html was missing in {missing} of 40 builds"
    );
}

// brrrty#745: a page refused for changing a shared collection must not make a
// later call lose which of its arguments are `SafeString`s. One call per build was affected,
// so the build runs several times.
#[test]
fn a_safestring_argument_stays_one_after_another_pages_refused_shared_sort() {
    if !has_node() {
        return;
    }
    let config = r#"const sortDateByKey = (c, key = "date") => c.sort((a, b) => new Date(b[key]) - new Date(a[key]));
module.exports = function (eleventyConfig) {
  eleventyConfig.addNunjucksFilter("sortDateByKey", sortDateByKey);
  eleventyConfig.addNunjucksFilter("mark", (c) => { c[0].seen = [1]; return c; });
  eleventyConfig.addNunjucksFilter("pick", (list, s) => (s instanceof String) + ":");
  return { dir: { input: "src" } };
};
"#;
    let post = |n: u32| format!("---\ntags: posts\ndate: 2024-0{n}-01\n---\nx\n");
    let index = r#"{% for p in collections.posts | mark | sortDateByKey("date") %}{{ p.url }} {% endfor %}"#;
    let safe =
        r#"{% for i in [1,2,3,4,5,6] %}{{ books.read | pick("<b>x</b>" | safe) }}{% endfor %}"#;
    let mut wrong = Vec::new();
    for n in 0..40 {
        let (t, o) = build_with(
            &[
                ("node_modules/nunjucks/index.js", NUNJUCKS_STANDIN),
                ("package.json", r#"{"type":"commonjs"}"#),
                ("eleventy.config.js", config),
                ("src/_data/books.json", r#"{"read":[{"t":"a"},{"t":"b"}]}"#),
                ("src/posts/p1.md", &post(1)),
                ("src/posts/p2.md", &post(2)),
                ("src/posts/p3.md", &post(3)),
                ("src/index.njk", index),
                ("src/safe.njk", safe),
            ],
            &[],
        );
        let out = text(&o);
        assert!(
            out.contains("changes the data it is given"),
            "index.njk is still refused: {out}"
        );
        let got = fs::read_to_string(t.path().join("_site/safe/index.html")).unwrap_or_default();
        if got != "true:true:true:true:true:true:" {
            wrong.push(format!("build {n}: {got:?}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// 11ty's HTML pass (posthtml) turns the `undefined` of a custom template whose `compile` gave
/// nothing into the text `undefined`, and the page is written. With no posthtml plugin the
/// page is skipped (`compile_returning_undefined_skips_the_file`).
#[test]
fn undefined_compile_is_written_as_text_when_a_posthtml_plugin_runs() {
    if !has_node() {
        return;
    }
    let cfg = r#"module.exports = (c) => {
  c.htmlTransformer.addPosthtmlPlugin("html", function () { return function () {}; });
  c.addTemplateFormats("txt2");
  c.addExtension("txt2", {
    read: true,
    compile(content) {
      if (!content.includes("keep")) return;
      return () => "kept";
    },
  });
  return {};
};
"#;
    let (t, o) = build_with(
        &with_stub(&[
            ("eleventy.config.js", cfg),
            ("kept.txt2", "keep\n"),
            ("dropped.txt2", "other\n"),
        ]),
        &[],
    );
    let s = text(&o);
    assert!(o.status.success(), "{s}");
    let out = t.path().join("_site");
    assert_eq!(
        fs::read_to_string(out.join("kept/index.html")).unwrap(),
        "kept"
    );
    assert_eq!(
        fs::read_to_string(out.join("dropped/index.html")).expect(&s),
        "undefined"
    );
}

/// A named transform runs after 11ty's HTML pass, so it gets the text `"undefined"` of a custom
/// template whose `compile` gave nothing (11ty writes `undefined!`); an integer-named one runs
/// before and would get a real `undefined`, which Brrrty refuses rather than guess.
#[test]
fn undefined_compile_meets_named_and_integer_transforms() {
    if !has_node() {
        return;
    }
    let cfg = |name: &str| {
        format!(
            r#"module.exports = (c) => {{
  c.htmlTransformer.addPosthtmlPlugin("html", function () {{ return function () {{}}; }});
  c.addTransform("{name}", (content) => content + "!");
  c.addTemplateFormats("txt2");
  c.addExtension("txt2", {{ read: true, compile() {{ return; }} }});
  return {{}};
}};
"#
        )
    };
    let named = cfg("late");
    let (t, o) = build_with(
        &with_stub(&[("eleventy.config.js", &named), ("dropped.txt2", "x\n")]),
        &[],
    );
    let s = text(&o);
    assert!(o.status.success(), "{s}");
    assert_eq!(
        fs::read_to_string(t.path().join("_site/dropped/index.html")).expect(&s),
        "undefined!"
    );
    let int = cfg("0");
    let (_t, o) = build_with(
        &with_stub(&[("eleventy.config.js", &int), ("dropped.txt2", "x\n")]),
        &[],
    );
    assert!(!o.status.success(), "{}", text(&o));
}

/// brrrty#763: the refusal for an undefined result under an integer-named transform names the
/// function that gave it: `render` for an `.11ty.js` page, `compile` for a custom extension.
#[test]
fn undefined_result_refusal_names_the_right_function() {
    if !has_node() {
        return;
    }
    let cfg = r#"module.exports = (c) => {
  c.htmlTransformer.addPosthtmlPlugin("html", function () { return function () {}; });
  c.addTransform("0", (content) => content);
  c.addTemplateFormats("txt2");
  c.addExtension("txt2", { read: true, compile() { return; } });
  return {};
};
"#;
    let (_t, o) = build_with(
        &with_stub(&[
            ("eleventy.config.js", cfg),
            ("dropped.11ty.js", "module.exports = { render() {} };\n"),
        ]),
        &[],
    );
    let s = text(&o);
    assert!(!o.status.success(), "{s}");
    assert!(s.contains("`render` gave `undefined`"), "{s}");
    assert!(!s.contains("`compile` gave"), "{s}");
    let (_t, o) = build_with(
        &with_stub(&[("eleventy.config.js", cfg), ("dropped.txt2", "x\n")]),
        &[],
    );
    let s = text(&o);
    assert!(!o.status.success(), "{s}");
    assert!(s.contains("`compile` gave `undefined`"), "{s}");
}

/// brrrty#754: whether 11ty's HTML pass runs is decided by the output's extension, not "html":
/// a posthtml plugin for `css` makes a custom extension's undefined `compile` write `undefined`
/// to `dropped.css`.
#[test]
fn undefined_compile_meets_a_posthtml_plugin_for_another_extension() {
    if !has_node() {
        return;
    }
    let cfg = r#"module.exports = (c) => {
  c.htmlTransformer.addPosthtmlPlugin("css", function () { return function () {}; });
  c.addTemplateFormats("txt2");
  c.addExtension("txt2", { outputFileExtension: "css", read: true, compile() { return; } });
  return {};
};
"#;
    let (t, o) = build_with(
        &with_stub(&[("eleventy.config.js", cfg), ("dropped.txt2", "x\n")]),
        &[],
    );
    let s = text(&o);
    assert!(o.status.success(), "{s}");
    assert_eq!(
        fs::read_to_string(t.path().join("_site/dropped.css")).expect(&s),
        "undefined"
    );
}

/// brrrty#754: an `.11ty.js` page whose `render` gives nothing meets the same HTML pass as a
/// custom template: with a posthtml plugin 11ty writes the text `undefined`.
#[test]
fn undefined_render_of_an_11ty_js_page_meets_the_html_pass() {
    if !has_node() {
        return;
    }
    let cfg = r#"module.exports = (c) => {
  c.htmlTransformer.addPosthtmlPlugin("html", function () { return function () {}; });
  return {};
};
"#;
    let page = "module.exports = { render() {} };\n";
    let (t, o) = build_with(
        &with_stub(&[("eleventy.config.js", cfg), ("dropped.11ty.js", page)]),
        &[],
    );
    let s = text(&o);
    assert!(o.status.success(), "{s}");
    assert_eq!(
        fs::read_to_string(t.path().join("_site/dropped/index.html")).expect(&s),
        "undefined"
    );
}

/// A string an extension's `compileOptions.permalink` function returns is the permalink as it is:
/// 11ty does not run it through the extension's `compile` (probed: corpus `probes/ext-hook-computed`).
#[test]
fn a_string_from_an_extension_permalink_function_is_not_compiled() {
    if !has_node() {
        return;
    }
    let cfg = r#"module.exports = function (c) {
  c.addTemplateFormats("css2");
  c.addExtension("css2", {
    outputFileExtension: "css",
    useLayouts: false,
    compile: (t) => async () => t.toUpperCase(),
    compileOptions: {
      permalink: (contents, inputPath) => "/from-hook/" + require("path").basename(inputPath) + ".css",
    },
  });
  return { dir: { input: "src", output: "_site" } };
};
"#;
    let t = site(&[
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        ("eleventy.config.js", cfg),
        ("src/f/x.css2", "f{f:f}"),
    ]);
    let o = run(t.path(), "build", &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/from-hook/x.css2.css")).unwrap(),
        "F{F:F}"
    );
    assert!(!has_entry(&t.path().join("_site"), "FROM-HOOK"));
}

#[test]
fn liquid_user_shortcodes_replace_built_in_tags_of_the_same_name() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            (
                "eleventy.config.js",
                "module.exports = function (c) {\n  c.addPairedShortcode(\"comment\", () => \"<!-- comment -->\");\n  c.addShortcode(\"echo\", () => \"E\");\n  return { dir: { input: \"src\" } };\n};\n",
            ),
            (
                "src/a.liquid",
                "before\n{% comment %}hidden{% endcomment %}\n{% echo \"x\" %}\nafter",
            ),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    let a = fs::read_to_string(t.path().join("_site/a/index.html")).unwrap();
    assert_eq!(a, "before\n<!-- comment -->\nE\nafter");
}

/// A site that adds the syntaxhighlight plugin and also its own paired `highlight` shortcode:
/// the site's own shortcode is registered last, so it receives the evaluated `'xml'` -> `xml`.
#[test]
fn a_user_paired_highlight_shortcode_beside_the_plugin_gets_the_evaluated_language() {
    if !has_node() {
        return;
    }
    let mut files =
        hl_stub("module.exports = function () { throw new Error('the package ran as JS'); };\n");
    files.push((
        "eleventy.config.js".into(),
        "const hl = require(\"@11ty/eleventy-plugin-syntaxhighlight\");\nmodule.exports = (c) => {\n  c.addPlugin(hl);\n  c.addPairedShortcode('highlight', (content, lang) => '```' + lang + content + '\\n```\\n');\n};\n".into(),
    ));
    files.push((
        "a.md".into(),
        "{% highlight 'xml' %}\n<a b=\"c\">x</a>\n{% endhighlight %}\n".into(),
    ));
    let (t, o) = build_files(&files, &[]);
    let s = text(&o);
    assert!(o.status.success(), "{s}");
    let html = fs::read_to_string(t.path().join("_site/a/index.html")).expect(&s);
    assert!(html.contains("language-xml"), "{html}");
    assert!(!html.contains("language-'xml'"), "{html}");
    assert!(html.contains("token"), "{html}");
}

/// A function from JavaScript data compared with `!=` / `==` against a boolean or number is
/// decided without printing it: JavaScript never equals a function to `false` or a number.
#[test]
fn a_function_from_js_data_compares_with_a_boolean_in_nunjucks() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            ("package.json", "{\"type\":\"module\"}\n"),
            ("eleventy.config.js", "export default () => ({});\n"),
            (
                "a.11tydata.js",
                "export default { permalink: () => \"/x/\" };\n",
            ),
            ("a.njk", "---\ntitle: a\n---\nA"),
            (
                "b.njk",
                "---\npermalink: /b/\n---\n{% for p in collections.all %}{% if p.data.permalink != false %}Y{% else %}N{% endif %}{% if p.data.permalink == false %}E{% endif %}{% if p.data.permalink == 0 %}Z{% endif %}{% endfor %}",
            ),
        ],
        &["--js-data=node"],
    );
    let s = text(&o);
    assert!(o.status.success(), "{s}");
    assert_eq!(
        fs::read_to_string(t.path().join("_site/b/index.html")).expect(&s),
        "YY"
    );
}

/// A function with its own `valueOf`, or a class with a `static toString`, converts to a
/// primitive by that code (`f == false` is true when `f.valueOf` gives 0), so the compare
/// can't be decided without it: Brrrty refuses rather than writing the wrong answer.
#[test]
fn a_function_with_its_own_conversion_is_refused_in_a_nunjucks_compare() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            ("package.json", "{\"type\":\"module\"}\n"),
            ("eleventy.config.js", "export default () => ({});\n"),
            (
                "a.11tydata.js",
                "const f = () => \"/x/\"; f.valueOf = () => 0;\nclass K { static toString() { return \"1\"; } }\nexport default { permalink: f, k: K };\n",
            ),
            ("a.njk", "---\ntitle: a\n---\nA"),
            (
                "b.njk",
                "---\npermalink: /b/\n---\n{% for p in collections.all %}{% if p.data.permalink == false %}E{% endif %}{% if p.data.k == true %}T{% endif %}{% endfor %}",
            ),
        ],
        &["--js-data=node"],
    );
    let s = text(&o);
    assert!(!o.status.success(), "{s}");
    assert!(!t.path().join("_site/b/index.html").exists(), "{s}");
    assert!(s.contains("function"), "{s}");
}

/// A function with its own `toString` is still a function Brrrty can call: as a `permalink`
/// function and as a helper a Nunjucks template calls. Only converting it refuses.
#[test]
fn a_function_with_its_own_tostring_can_still_be_called() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            ("package.json", "{\"type\":\"module\"}\n"),
            ("eleventy.config.js", "export default () => ({});\n"),
            (
                "a.11tydata.js",
                "const f = (data) => \"/x/\"; f.toString = () => \"custom\";\nconst h = (s) => s + \"!\"; h.toString = () => \"h\";\nexport default { permalink: f, h };\n",
            ),
            ("a.njk", "---\ntitle: a\n---\n{{ h('hi') }}"),
        ],
        &["--js-data=node"],
    );
    let s = text(&o);
    assert!(o.status.success(), "{s}");
    assert_eq!(
        fs::read_to_string(t.path().join("_site/x/index.html")).expect(&s),
        "hi!"
    );
}

#[test]
fn the_eleventy_config_event_models_exists_cache() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            (
                "eleventy.config.js",
                "module.exports = function (c) {\n  let cfg;\n  c.on(\"eleventy.config\", (x) => { cfg = x; });\n  c.addFilter(\"cached\", (p) => String(cfg.existsCache.exists(p)));\n  return { dir: { input: \"src\" } };\n};\n",
            ),
            (
                "src/a.njk",
                "{{ 'src/a.njk' | cached }} {{ 'src/nope.njk' | cached }}",
            ),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    let html = fs::read_to_string(t.path().join("_site/a/index.html")).unwrap();
    assert_eq!(html.trim(), "true false");
}

#[test]
fn exists_cache_models_the_eleventy_members_and_names_the_rest() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            (
                "eleventy.config.js",
                "module.exports = function (c) {\n  let cfg;\n  c.on(\"eleventy.config\", (x) => { cfg = x; });\n  c.addFilter(\"dir\", (p) => String(cfg.existsCache.isDirectory(p)));\n  c.addFilter(\"ex\", (p) => String(cfg.existsCache.exists(p)));\n  c.addFilter(\"set\", (p) => { cfg.existsCache.set(p, true); return String(cfg.existsCache.exists(\"./\" + p)); });\n  return { dir: { input: \"src\" } };\n};\n",
            ),
            (
                "src/a.njk",
                "{{ 'src' | dir }} {{ 'src/a.njk' | dir }} {{ 'src/zzz' | dir }} {{ 'src/c' | ex }} {{ 'fake' | set }} {{ 'fake' | ex }}",
            ),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    let html = fs::read_to_string(t.path().join("_site/a/index.html")).unwrap();
    assert_eq!(html.trim(), "true false false false true false");
}

#[test]
fn exists_cache_members_brrrty_does_not_model_are_named() {
    if !has_node() {
        return;
    }
    let (_t, o) = build_with(
        &[
            (
                "eleventy.config.js",
                "module.exports = function (c) {\n  let cfg;\n  c.on(\"eleventy.config\", (x) => { cfg = x; });\n  c.addFilter(\"bad\", () => String(cfg.existsCache.markExists(\"x\")));\n  return { dir: { input: \"src\" } };\n};\n",
            ),
            ("src/a.njk", "{{ 1 | bad }}"),
        ],
        &[],
    );
    assert!(!o.status.success());
    assert!(
        text(&o).contains("existsCache: `markExists` is not supported by Brrrty yet"),
        "{}",
        text(&o)
    );
}

#[test]
fn exists_cache_members_shared_with_11tys_own_lookups_are_named() {
    if !has_node() {
        return;
    }
    let (_t, o) = build_with(
        &[
            (
                "eleventy.config.js",
                "module.exports = function (c) {\n  let cfg;\n  c.on(\"eleventy.config\", (x) => { cfg = x; });\n  c.addFilter(\"bad\", () => [cfg.existsCache.has(\"x\"), cfg.existsCache.size, cfg.existsCache.lookupCount].join());\n  return { dir: { input: \"src\" } };\n};\n",
            ),
            ("src/a.njk", "{{ 1 | bad }}"),
        ],
        &[],
    );
    assert!(!o.status.success());
    assert!(
        text(&o).contains("existsCache: `has` is not supported by Brrrty yet"),
        "{}",
        text(&o)
    );
}

// 11ty keeps the Buffer an `addExtension` render function resolves to and writes its bytes.
#[test]
fn an_extension_render_function_resolving_to_a_buffer_writes_its_bytes() {
    if !has_node() {
        return;
    }
    let cfg = r#"module.exports = function (config) {
  config.addTemplateFormats("txx");
  config.addExtension("txx", {
    outputFileExtension: "css",
    compile: function (input) {
      return async function () { return Buffer.from(input.toUpperCase()); };
    },
  });
  return { dir: { input: "src", output: "_site" } };
};
"#;
    let t = site(&[
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        ("eleventy.config.js", cfg),
        ("src/a.txx", "a { color: red }"),
        ("src/index.md", "x"),
    ]);
    let o = run(t.path(), "build", &["--input", "src"]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read(t.path().join("_site/a.css")).unwrap(),
        b"A { COLOR: RED }"
    );
}

// 11ty hands an extension render's Buffer to the page's first transform as a Buffer when no
// layout wraps the page; a page with a layout gets the layout's text.
#[test]
fn an_extension_render_buffer_reaches_the_first_transform_as_a_buffer_without_a_layout() {
    if !has_node() {
        return;
    }
    let cfg = r#"module.exports = function (config) {
  config.addTemplateFormats("txx");
  config.addExtension("txx", {
    outputFileExtension: "css",
    compile: function (input) {
      return async function () { return Buffer.from(input); };
    },
  });
  config.addTransform("t", function (c) { return (Buffer.isBuffer(c) ? "buf:" : "str:") + c; });
  return { dir: { input: "src", output: "_site" } };
};
"#;
    let t = site(&[
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        ("eleventy.config.js", cfg),
        ("src/a.txx", "a{}"),
        ("src/p1.txx", "b{}"),
        ("src/p2.txx", "c{}"),
        ("src/l.txx", "---\nlayout: l.njk\n---\nl{}"),
        ("src/_includes/l.njk", "[{{ content | safe }}]"),
        ("src/index.md", "x"),
    ]);
    let o = run(t.path(), "build", &["--input", "src"]);
    assert!(o.status.success(), "{}", text(&o));
    let read = |f: &str| fs::read_to_string(t.path().join("_site").join(f)).unwrap();
    assert_eq!(read("a.css"), "buf:a{}");
    assert_eq!(read("p1.css"), "buf:b{}");
    assert_eq!(read("p2.css"), "buf:c{}");
    assert_eq!(read("l.css"), "str:[l{}]");
    assert_eq!(read("index.html"), "str:<p>x</p>\n");
}

// 11ty's JavaScript.normalize turns a sync Buffer into toString(): invalid bytes become U+FFFD.
#[test]
fn a_sync_11ty_js_render_buffer_is_lossy_text() {
    if !has_node() {
        return;
    }
    let cfg = r#"module.exports = function (config) {
  return { dir: { input: "src", output: "_site" } };
};
"#;
    let t = site(&[
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        ("eleventy.config.js", cfg),
        (
            "src/b.11ty.js",
            "module.exports = { render() { return Buffer.from([0x61, 0xff, 0x62]); } };",
        ),
        ("src/index.md", "x"),
    ]);
    let o = run(t.path(), "build", &["--input", "src"]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read(t.path().join("_site/b/index.html")).unwrap(),
        "a\u{fffd}b".as_bytes()
    );
}

const JS_ONLY_DIRS: &str = r#"module.exports = () => ({ dir: { input: "./src", includes: "/_includes", data: "/_data", output: "_site" } });
"#;

#[test]
fn js_only_dir_folders_are_joined_onto_the_input_folder() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            ("brrrty.config.rhai", "#{}"),
            (".eleventy.js", JS_ONLY_DIRS),
            ("src/_data/x.json", r#"{"a":"hello"}"#),
            ("src/_includes/p.njk", "[inc]"),
            ("src/index.njk", r#"{{ x.a }}{% include "p.njk" %}"#),
        ],
        &["--js-config", "node"],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "hello[inc]"
    );
    assert!(!t.path().join("_site/_includes").exists());
}

#[test]
fn js_only_dir_that_contains_the_input_is_refused_like_rhai() {
    if !has_node() {
        return;
    }
    let cfg = r#"module.exports = () => ({ dir: { input: "src", data: ".." } });
"#;
    let (_t, o) = build_with(
        &[
            ("brrrty.config.rhai", "#{}"),
            (".eleventy.js", cfg),
            ("src/index.njk", "x"),
        ],
        &["--js-config", "node"],
    );
    assert!(!o.status.success(), "{}", text(&o));
    assert!(
        text(&o).contains("a folder that contains the input folder"),
        "{}",
        text(&o)
    );
}

/// `setDateTimeZone(zone, { adapter })` (11ty 4) is read, not refused: the page builds.
#[test]
fn set_date_time_zone_with_an_adapter_builds() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            (
                "eleventy.config.js",
                r#"export default function (c) { c.setDateTimeZone("America/Chicago", { adapter: (parts, zone) => new Date(Date.UTC(parts.year, parts.month - 1, parts.day)) }); return { dir: { input: "src" } }; }"#,
            ),
            ("package.json", r#"{"type":"module"}"#),
            ("src/index.md", "---\ntitle: hi\n---\nhello"),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert!(!text(&o).contains("config-todo"), "{}", text(&o));
    let html = fs::read_to_string(t.path().join("_site/index.html")).unwrap();
    assert_eq!(html.trim(), "<p>hello</p>");
}

/// With a time zone set, a front matter date string with no offset is read in that zone;
/// one with an offset keeps it, and an unquoted YAML date stays UTC.
#[test]
fn set_date_time_zone_reads_dates_without_an_offset_in_the_zone() {
    if !has_node() {
        return;
    }
    let page = |date: &str| format!("---\ndate: {date}\n---\n{{{{ page.date.toISOString() }}}}");
    let (t, o) = build_with(
        &[
            (
                "eleventy.config.js",
                r#"module.exports = function (c) { c.setDateTimeZone("America/Chicago"); return { dir: { input: "src" } }; };"#,
            ),
            ("src/a.njk", &page("\"2020-06-15\"")),
            ("src/b.njk", &page("\"2020-01-15T10:00:00\"")),
            ("src/c.njk", &page("\"2020-06-15T10:00:00Z\"")),
            ("src/d.njk", &page("2020-06-15")),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    let read = |p: &str| fs::read_to_string(t.path().join("_site").join(p)).unwrap();
    assert_eq!(read("a/index.html"), "2020-06-15T05:00:00.000Z");
    assert_eq!(read("b/index.html"), "2020-01-15T16:00:00.000Z");
    assert_eq!(read("c/index.html"), "2020-06-15T10:00:00.000Z");
    assert_eq!(read("d/index.html"), "2020-06-15T00:00:00.000Z");
}

/// A zone name the tz database doesn't have is an error at config time, as in 11ty.
#[test]
fn set_date_time_zone_with_an_unknown_zone_is_refused() {
    if !has_node() {
        return;
    }
    let (_t, o) = build_with(
        &[
            (
                "eleventy.config.js",
                r#"module.exports = function (c) { c.setDateTimeZone("Mars/Olympus"); return { dir: { input: "src" } }; };"#,
            ),
            ("src/a.njk", "x"),
        ],
        &[],
    );
    assert!(!o.status.success());
    assert!(text(&o).contains("Mars/Olympus"), "{}", text(&o));
}

/// A build of `files` with the process zone forced to UTC.
fn build_in_utc(files: &[(&str, &str)]) -> (tempfile::TempDir, Output) {
    let mut all = vec![("brrrty.config.rhai", "config.set_js_config(\"node\");\n")];
    all.extend_from_slice(files);
    let t = site(&all);
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .arg("build")
        .env_remove("BRRRTY_NODE")
        .env("TZ", "UTC")
        .output()
        .expect("run brrrty");
    (t, o)
}

/// 11ty 4 reads the date in a file name through the same zone as front matter strings.
#[test]
fn set_date_time_zone_reads_file_name_dates_in_the_zone() {
    if !has_node() {
        return;
    }
    let (t, o) = build_in_utc(&[
        (
            "eleventy.config.js",
            r#"module.exports = function (c) { c.setDateTimeZone("America/Chicago"); return { dir: { input: "src" } }; };"#,
        ),
        ("src/2020-06-15-post.njk", "{{ page.date.toISOString() }}"),
    ]);
    assert!(o.status.success(), "{}", text(&o));
    let html = fs::read_to_string(t.path().join("_site/2020-06-15-post/index.html")).unwrap();
    assert_eq!(html, "2020-06-15T05:00:00.000Z");
}

/// Liquid's `date` filter prints in the configured zone by default.
#[test]
fn set_date_time_zone_is_the_liquid_date_filters_default_zone() {
    if !has_node() {
        return;
    }
    let (t, o) = build_in_utc(&[
        (
            "eleventy.config.js",
            r#"module.exports = function (c) { c.setDateTimeZone("America/Chicago"); return { dir: { input: "src" } }; };"#,
        ),
        (
            "src/a.liquid",
            "---\ndate: 2020-06-15\n---\n{{ page.date | date: \"%Y-%m-%d %H:%M\" }}",
        ),
    ]);
    assert!(o.status.success(), "{}", text(&o));
    let html = fs::read_to_string(t.path().join("_site/a/index.html")).unwrap();
    assert_eq!(html, "2020-06-14 19:00");
}

/// `setLiquidOptions({ timezoneOffset })` wins over the zone, as `Object.assign` order has it.
#[test]
fn liquid_timezone_offset_option_wins_over_set_date_time_zone() {
    if !has_node() {
        return;
    }
    let (t, o) = build_in_utc(&[
        (
            "eleventy.config.js",
            r#"module.exports = function (c) { c.setDateTimeZone("America/Chicago"); c.setLiquidOptions({ timezoneOffset: 0 }); return { dir: { input: "src" } }; };"#,
        ),
        (
            "src/a.liquid",
            "---\ndate: 2020-06-15\n---\n{{ page.date | date: \"%Y-%m-%d %H:%M\" }}",
        ),
    ]);
    assert!(o.status.success(), "{}", text(&o));
    let html = fs::read_to_string(t.path().join("_site/a/index.html")).unwrap();
    assert_eq!(html, "2020-06-15 00:00");
}

/// LiquidJS gets the zone name as `timezoneOffset`, so `%Z` prints the name as configured.
#[test]
fn set_date_time_zone_names_the_zone_in_liquid_date_z() {
    if !has_node() {
        return;
    }
    let (t, o) = build_in_utc(&[
        (
            "eleventy.config.js",
            r#"module.exports = function (c) { c.setDateTimeZone("America/Chicago"); return { dir: { input: "src" } }; };"#,
        ),
        (
            "src/a.liquid",
            "---\ndate: 2020-06-15\n---\n{{ page.date | date: \"%Z|%z\" }}\n{{ \"2020-01-15T12:00:00Z\" | date: \"%Z|%z\" }}",
        ),
    ]);
    assert!(o.status.success(), "{}", text(&o));
    let html = fs::read_to_string(t.path().join("_site/a/index.html")).unwrap();
    assert_eq!(html, "America/Chicago|-0500\nAmerica/Chicago|-0600");
}

/// 11ty 2.0.1's `getLocaleUrlsMap` differs from 3.1.8's (a page outside a language folder has no
/// `lang`, a paginated template is listed once per language, a page is left out of its own
/// entry): the 2.x plugin is built with 2.x's rules, here with no `lang` for a page in no folder.
#[test]
fn the_i18n_plugin_of_eleventy_2x_is_built_with_2x_rules() {
    if !has_node() {
        return;
    }
    let pkg = r#"function EleventyPlugin(c, o){ c.on("eleventy.contentMap", () => {}); c.addFilter("locale_url", () => ""); /* __locale_page_resolved */ } module.exports={EleventyI18nPlugin:EleventyPlugin};"#;
    let t = site(&[
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        ("package.json", r#"{"name":"x"}"#),
        (
            "node_modules/@11ty/eleventy/package.json",
            r#"{"name":"@11ty/eleventy","version":"2.0.1","main":"index.js"}"#,
        ),
        ("node_modules/@11ty/eleventy/index.js", pkg),
        (
            "eleventy.config.js",
            "const { EleventyI18nPlugin } = require('@11ty/eleventy');\nmodule.exports = (c) => { c.addPlugin(EleventyI18nPlugin, { defaultLanguage: 'en', errorMode: 'allow-fallback' }); return { dir: { input: 'src' } }; };\n",
        ),
        (
            "src/en/p.liquid",
            "{% assign l = page.url | locale_links %}{% for x in l %}{{ x.lang }}={{ x.url }};{% endfor %}",
        ),
        (
            "src/fr/p.liquid",
            "{% assign l = page.url | locale_links %}{% for x in l %}{{ x.lang }}={{ x.url }};{% endfor %}",
        ),
    ]);
    let o = run(t.path(), "build", &[]);
    assert!(o.status.success(), "{}", text(&o));
    let en = fs::read_to_string(t.path().join("_site/en/p/index.html")).unwrap();
    // 2.x leaves the page out of its own entry: 3.x would list `en=/en/p/` too.
    assert_eq!(en, "fr=/fr/p/;");
}

/// A JavaScript layout's `this.page` is whichever page renders it first, but `locale_url` of a
/// URL no language has a page for is the same for all of them (40 of 40 builds of 11ty 3.1.8 on
/// a site of this shape). A URL with a page per language still depends on the page, and is
/// refused.
#[test]
fn a_layouts_locale_url_is_written_when_no_page_changes_it() {
    if !has_node() {
        return;
    }
    let pkg = r#"function eleventyI18nPlugin(c, o){ c.addFilter("locale_url", () => ""); /* __locale_page_resolved */ } eleventyI18nPlugin.eleventyPackage = "@11ty/eleventy/i18n-plugin"; module.exports={EleventyI18nPlugin:eleventyI18nPlugin};"#;
    let build = |url: &str| {
        let layout = format!(
            "module.exports = {{ render(d) {{ return this.locale_url('{url}') + d.content; }} }};\n"
        );
        let t = site(&[
            (
                "brrrty.config.rhai",
                "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
            ),
            ("package.json", r#"{"name":"x"}"#),
            (
                "node_modules/@11ty/eleventy/package.json",
                r#"{"name":"@11ty/eleventy","version":"3.1.8","main":"index.js"}"#,
            ),
            ("node_modules/@11ty/eleventy/index.js", pkg),
            (
                "eleventy.config.js",
                "const { EleventyI18nPlugin } = require('@11ty/eleventy');\nmodule.exports = (c) => { c.addPlugin(EleventyI18nPlugin, { defaultLanguage: 'en' }); return { dir: { input: 'src' } }; };\n",
            ),
            ("src/_includes/l.11ty.js", &layout),
            ("src/en/c.md", "---\nlayout: l.11ty.js\n---\nen\n"),
            ("src/es/c.md", "---\nlayout: l.11ty.js\n---\nes\n"),
        ]);
        let o = run(t.path(), "build", &[]);
        (t, o)
    };
    let (t, o) = build("/thanks/");
    assert!(o.status.success(), "{}", text(&o));
    for lang in ["en", "es"] {
        let page = fs::read_to_string(t.path().join(format!("_site/{lang}/c/index.html"))).unwrap();
        assert_eq!(page, format!("/thanks/<p>{lang}</p>\n"));
    }
    let (_t, o) = build("/c/");
    assert!(!o.status.success(), "{}", text(&o));
    // The message wraps.
    assert!(text(&o).contains("calls `this.locale_url`"), "{}", text(&o));
}

#[test]
fn a_config_loads_once_when_no_page_calls_a_function() {
    if !has_node() {
        return;
    }
    // The config registers a filter, but no page uses it: the order check has no calls to
    // replay, so it must not load the config in two more Nodes.
    let t = site(&[
        (
            "eleventy.config.js",
            r#"module.exports = function (eleventyConfig) {
  require("fs").appendFileSync(__dirname + "/loads.log", "x");
  eleventyConfig.addFilter("up", (s) => String(s).toUpperCase());
  return { dir: { input: "src" } };
};
"#,
        ),
        ("src/index.njk", "plain"),
    ]);
    let o = run(t.path(), "build", &["--js-config", "node"]);
    assert!(o.status.success(), "{}", text(&o));
    let loads = fs::read_to_string(t.path().join("loads.log")).unwrap();
    assert_eq!(loads, "x", "the config loaded {} times", loads.len());
}

/// `setUseTemplateCache` only toggles 11ty's in-memory compile cache: it never changes written
/// pages, so it must not refuse them (brrrty#939).
#[test]
fn set_use_template_cache_does_not_refuse_pages() {
    if !has_node() {
        return;
    }
    for arg in ["true", "false"] {
        let cfg = format!(
            "module.exports = function (c) {{\n  c.setUseTemplateCache({arg});\n  return {{ dir: {{ input: \"src\" }} }};\n}};\n"
        );
        let t = site(&[
            ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
            ("eleventy.config.js", &cfg),
            ("src/index.njk", "hello"),
        ]);
        let o = run(t.path(), "build", &[]);
        assert!(o.status.success(), "{arg}: {}", text(&o));
        assert_eq!(
            std::fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
            "hello",
            "{arg}"
        );
    }
}

const LOGGER_CONFIG: &str = r#"module.exports = function (eleventyConfig) {
  eleventyConfig.on("eleventy.after", async () => {
    eleventyConfig.logger.logWithOptions({ prefix: "[x]", message: "done", type: "info" });
    eleventyConfig.logger.info("plain info");
    eleventyConfig.logger.warn("plain warn");
    eleventyConfig.logger.log("plain log");
  });
  return { dir: { input: "src" } };
};
"#;

#[test]
fn the_config_logger_has_the_console_logger_methods() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        ("eleventy.config.js", LOGGER_CONFIG),
        ("src/index.md", "# hi\n"),
    ]);
    let o = run(t.path(), "build", &[]);
    let err = String::from_utf8_lossy(&o.stderr).to_string();
    assert!(o.status.success(), "{}", text(&o));
    for line in ["[x] done", "plain info", "plain warn", "plain log"] {
        assert!(err.contains(line), "missing {line:?} on stderr: {err}");
    }
    assert!(t.path().join("_site/index.html").exists());
}

/// Plugin 4.2's export is an object, not a function. The stub's own markdown highlighter is
/// what the site's markdown-it must get; Brrrty's native version never calls the rest.
const HIGHLIGHT_4_STUB: &str = r#"module.exports = {
  initArguments: {},
  configFunction: function (c) {
    c.addLiquidTag("highlight", () => ({}));
    c.addMarkdownHighlighter((str) => "<pre>stub</pre>");
  },
};
"#;

fn build_highlight_4(config: &str, files: &[(&str, &str)]) -> (tempfile::TempDir, Output) {
    build_highlight("4.2.0", config, files)
}

const PRISM_PACKAGE: &str = "node_modules/prismjs/package.json";

fn build_highlight(
    version: &str,
    config: &str,
    files: &[(&str, &str)],
) -> (tempfile::TempDir, Output) {
    let pkg = "node_modules/@11ty/eleventy-plugin-syntaxhighlight";
    let package_json = format!("{pkg}/package.json");
    let main = format!("{pkg}/.eleventy.js");
    let manifest = format!(
        r#"{{ "name": "@11ty/eleventy-plugin-syntaxhighlight", "version": "{version}", "main": ".eleventy.js" }}"#
    );
    let mut all = vec![
        ("eleventy.config.js", config),
        (package_json.as_str(), manifest.as_str()),
        (main.as_str(), HIGHLIGHT_4_STUB),
    ];
    if !files.iter().any(|(path, _)| *path == PRISM_PACKAGE) {
        all.push((
            PRISM_PACKAGE,
            r#"{ "name": "prismjs", "version": "1.30.0" }"#,
        ));
    }
    all.extend_from_slice(files);
    build_with(&all, &[])
}

const HIGHLIGHT_4_CONFIG: &str = r#"const highlight = require("@11ty/eleventy-plugin-syntaxhighlight");
module.exports = function (c) {
  c.addPlugin(highlight);
  return { dir: { input: "src" } };
};
"#;

/// The expected files are real 11ty 3.1.6 with plugin 4.2.0 on these sources.
#[test]
fn syntaxhighlight_4_is_highlighted_as_plugin_4_does() {
    if !has_node() {
        return;
    }
    let (t, o) = build_highlight_4(
        HIGHLIGHT_4_CONFIG,
        &[
            ("src/md.md", include_str!("data/syntaxhighlight-4/md.md")),
            (
                "src/njk.njk",
                include_str!("data/syntaxhighlight-4/njk.njk"),
            ),
            (
                "src/liquid.liquid",
                include_str!("data/syntaxhighlight-4/liquid.liquid"),
            ),
        ],
    );
    assert!(o.status.success(), "{}", text(&o));
    for (page, expected) in [
        ("md", include_str!("data/syntaxhighlight-4/md.html")),
        ("njk", include_str!("data/syntaxhighlight-4/njk.html")),
        ("liquid", include_str!("data/syntaxhighlight-4/liquid.html")),
    ] {
        let got = fs::read_to_string(t.path().join(format!("_site/{page}/index.html"))).unwrap();
        assert_eq!(got, expected, "{page}");
    }
}

/// Plugin 4 throws on a language Prism doesn't have.
#[test]
fn syntaxhighlight_4_throws_on_an_unknown_language() {
    if !has_node() {
        return;
    }
    let (_t, o) = build_highlight_4(
        HIGHLIGHT_4_CONFIG,
        &[("src/md.md", "```nolang-xyz\nx\n```\n")],
    );
    assert!(!o.status.success(), "{}", text(&o));
    assert!(
        text(&o).contains("is not a valid Prism.js language"),
        "{}",
        text(&o)
    );
}

/// When Prism's diff plugin loads differs in every version. The expected files are real 11ty
/// 3.1.8 with that plugin version on these sources.
#[test]
fn syntaxhighlight_diff_blocks_match_the_installed_version() {
    if !has_node() {
        return;
    }
    macro_rules! case {
        ($version:literal, $dir:literal) => {
            (
                $version,
                include_str!(concat!("data/", $dir, "/md.md")),
                include_str!(concat!("data/", $dir, "/md.html")),
                include_str!(concat!("data/", $dir, "/njk.njk")),
                include_str!(concat!("data/", $dir, "/njk.html")),
            )
        };
    }
    let mut wrong = Vec::new();
    for (version, md, md_html, njk, njk_html) in [
        case!("4.2.0", "syntaxhighlight-4-diff-lang"),
        case!("5.0.0", "syntaxhighlight-5-0-0"),
        case!("5.0.0", "syntaxhighlight-5-0-0-diff-lang"),
        case!("5.0.1", "syntaxhighlight-5-0-1"),
    ] {
        let (t, o) = build_highlight(
            version,
            HIGHLIGHT_4_CONFIG,
            &[("src/md.md", md), ("src/njk.njk", njk)],
        );
        for (page, expected) in [("md", md_html), ("njk", njk_html)] {
            let got = fs::read_to_string(t.path().join(format!("_site/{page}/index.html")))
                .unwrap_or_else(|_| text(&o));
            if got != expected {
                wrong.push(format!("{version} {page}:\n{got}\nexpected:\n{expected}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
}

/// Plugin 3.x writes the language's class first whatever the attributes say, splits a tag's
/// lines on `\n` only, and loads the diff plugin as 4.2 does. The expected files are real 11ty
/// 2.0.1 with plugin 3.2.2 on these sources.
#[test]
fn syntaxhighlight_3_is_highlighted_as_plugin_3_does() {
    if !has_node() {
        return;
    }
    macro_rules! page {
        ($dir:literal, $name:literal, $ext:literal) => {
            (
                $name,
                concat!("src/", $name, ".", $ext),
                include_str!(concat!("data/", $dir, "/", $name, ".", $ext)),
                include_str!(concat!("data/", $dir, "/", $name, ".html")),
            )
        };
    }
    macro_rules! site {
        ($dir:literal) => {
            vec![page!($dir, "md", "md"), page!($dir, "njk", "njk")]
        };
        ($dir:literal, liquid) => {
            vec![
                page!($dir, "md", "md"),
                page!($dir, "njk", "njk"),
                page!($dir, "liquid", "liquid"),
            ]
        };
    }
    let options = r#"{ alwaysWrapLineHighlights: true, lineSeparator: "\n", preAttributes: { tabindex: 0, class: "mine", "data-a": "b" }, codeAttributes: { "data-lang": "x" }, errorOnInvalidLanguage: false, languages: ["no-such-language"] }"#;
    let mut wrong = Vec::new();
    for (site, config, pages) in [
        (
            "base",
            HIGHLIGHT_4_CONFIG.to_string(),
            site!("syntaxhighlight-3", liquid),
        ),
        (
            "edges",
            highlight_config(options),
            site!("syntaxhighlight-3-edges", liquid),
        ),
        (
            "diff",
            HIGHLIGHT_4_CONFIG.to_string(),
            site!("syntaxhighlight-3-diff"),
        ),
    ] {
        let files: Vec<_> = pages.iter().map(|p| (p.1, p.2)).collect();
        let (t, o) = build_highlight("3.2.2", &config, &files);
        for (name, _, _, expected) in pages {
            let got = fs::read_to_string(t.path().join(format!("_site/{name}/index.html")))
                .unwrap_or_else(|_| text(&o));
            if got != expected {
                wrong.push(format!("{site} {name}:\n{got}\nexpected:\n{expected}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
}

/// 3.x has no `njk` alias, so real 11ty fails on one.
#[test]
fn syntaxhighlight_3_throws_on_njk() {
    if !has_node() {
        return;
    }
    for language in ["njk", "nunjucks", "diff-njk"] {
        let page = format!("```{language}\nx\n```\n");
        let (_t, o) = build_highlight("3.2.2", HIGHLIGHT_4_CONFIG, &[("src/md.md", &page)]);
        assert!(!o.status.success(), "{}", text(&o));
        assert!(
            text(&o).contains("is not a valid Prism.js language"),
            "{}",
            text(&o)
        );
    }
}

/// 3.x allows Prism from 1.26, whose grammars aren't Brrrty's: such a site's plugin isn't
/// Brrrty's to run.
#[test]
fn syntaxhighlight_3_needs_the_prism_brrrty_has() {
    if !has_node() {
        return;
    }
    let (_t, o) = build_highlight(
        "3.2.2",
        HIGHLIGHT_4_CONFIG,
        &[
            (
                PRISM_PACKAGE,
                r#"{ "name": "prismjs", "version": "1.26.0" }"#,
            ),
            ("src/md.md", "```js\nx\n```\n"),
        ],
    );
    assert!(text(&o).contains("Prism 1.26.0"), "{}", text(&o));
}

/// 2.x reads only `templateFormats`, wraps every line, gives Prism no language name in a tag
/// (so templating languages are highlighted without their markup), and its Liquid tag writes an
/// empty block, as liquidjs 9 and later give its tokens no `raw`. The expected files are real
/// 11ty 3.1.8 with plugin 2.0.3 on these sources.
#[test]
fn syntaxhighlight_2_is_highlighted_as_plugin_2_does() {
    if !has_node() {
        return;
    }
    let options = r#"{ alwaysWrapLineHighlights: false, lineSeparator: "\n", preAttributes: { tabindex: 0 }, codeAttributes: { "data-lang": "x" }, trim: false, errorOnInvalidLanguage: false, languages: ["no-such-language"] }"#;
    let mut sites = vec![
        ("syntaxhighlight-2", HIGHLIGHT_4_CONFIG.to_string()),
        ("syntaxhighlight-2-edges", highlight_config(options)),
        ("syntaxhighlight-2-crlf", HIGHLIGHT_4_CONFIG.to_string()),
    ];
    for language in ["diff", "django", "html", "jsx", "liquid", "markdown", "php"] {
        let dir = format!("syntaxhighlight-2-lang/{language}");
        sites.push((dir.leak(), HIGHLIGHT_4_CONFIG.to_string()));
    }
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data");
    let mut wrong = Vec::new();
    for (site, config) in sites {
        let read = |file: String| fs::read_to_string(data.join(site).join(file)).unwrap();
        let pages: Vec<_> = ["md.md", "njk.njk", "liquid.liquid"]
            .iter()
            .map(|file| (format!("src/{file}"), read(file.to_string())))
            .collect();
        let files: Vec<_> = pages.iter().map(|(p, s)| (&**p, &**s)).collect();
        let (t, o) = build_highlight("2.0.3", &config, &files);
        for name in ["md", "njk", "liquid"] {
            let expected = read(format!("{name}.html"));
            let got = fs::read_to_string(t.path().join(format!("_site/{name}/index.html")))
                .unwrap_or_else(|_| text(&o));
            if got != expected {
                wrong.push(format!("{site} {name}:\n{got}\nexpected:\n{expected}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
}

/// 2.0's Liquid tag writes an empty block, as 11ty does, so the build says where code was
/// left out: once for each tag, in a page, a layout or an include. A tag with no code says
/// nothing.
#[test]
fn syntaxhighlight_2_warns_when_its_liquid_tag_drops_code() {
    if !has_node() {
        return;
    }
    let tag = "{% highlight js %}\nvar a;\n{% endhighlight %}\n";
    let page = format!("---\nlayout: base.liquid\n---\ntext\n{tag}{{% include 'part' %}}\n");
    let layout = format!("---\ntitle: x\n---\n{{{{ content }}}}\n{tag}");
    let markdown = format!("---\nlayout: base.liquid\n---\n\n{tag}");
    let (t, o) = build_highlight(
        "2.0.3",
        &highlight_config(r#"{ templateFormats: ["liquid", "md"] }"#),
        &[
            ("src/page.liquid", &page),
            ("src/other.md", &markdown),
            (
                "src/empty.liquid",
                "{% highlight js %}\n \n{% endhighlight %}\n{% highlight css %}{% endhighlight %}\n",
            ),
            ("src/_includes/base.liquid", &layout),
            ("src/_includes/part.liquid", tag),
        ],
    );
    let said = text(&o);
    assert!(o.status.success(), "{said}");
    assert_eq!(said.matches("syntax-highlight-empty").count(), 4, "{said}");
    for at in [
        "src/page.liquid:5:",
        "src/other.md:5:",
        "src/_includes/base.liquid:5:",
        "src/_includes/part.liquid:1:",
    ] {
        assert!(said.contains(at), "{at}\n{said}");
    }
    assert!(said.contains("3.2.2"), "{said}");
    assert!(!said.contains("src/empty.liquid"), "{said}");
    let written = fs::read_to_string(t.path().join("_site/page/index.html")).unwrap();
    assert!(!written.contains("var"), "{written}");
}

/// 2.x has no `diff-` languages and no `njk` alias, so real 11ty fails on one.
#[test]
fn syntaxhighlight_2_throws_on_diff_prefixes_and_njk() {
    if !has_node() {
        return;
    }
    for language in ["diff-js", "njk"] {
        let page = format!("```{language}\nx\n```\n");
        let (_t, o) = build_highlight("2.0.3", HIGHLIGHT_4_CONFIG, &[("src/md.md", &page)]);
        assert!(!o.status.success(), "{}", text(&o));
        assert!(
            text(&o).contains("is not a valid Prism.js language"),
            "{}",
            text(&o)
        );
    }
}

/// A site locked to Prism 1.23.0, with 11ty 0.x: 2.x highlights as that release does, whose
/// `javascript` and `bash` grammars (and others) differ from 1.30.0's. The expected files are
/// real 11ty 0.8.3 with plugin 2.0.3 and Prism 1.23.0 on these sources.
#[test]
fn syntaxhighlight_2_with_prism_1_23_highlights_as_that_release_does() {
    if !has_node() {
        return;
    }
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/syntaxhighlight-2-prism-123");
    let read = |file: &str| fs::read_to_string(data.join(file)).unwrap();
    let (md, njk) = (read("md.md"), read("njk.njk"));
    let (t, o) = build_highlight(
        "2.0.3",
        HIGHLIGHT_4_CONFIG,
        &[
            (PRISM_PACKAGE, PRISM_1_23),
            (
                ELEVENTY_PACKAGE,
                r#"{ "name": "@11ty/eleventy", "version": "0.8.3" }"#,
            ),
            ("src/md.md", &md),
            ("src/njk.njk", &njk),
        ],
    );
    for name in ["md", "njk"] {
        let got = fs::read_to_string(t.path().join(format!("_site/{name}/index.html")))
            .unwrap_or_else(|_| text(&o));
        assert_eq!(got, read(&format!("{name}.html")), "{name}");
    }
}

/// The ported config reads the installed Prism too.
#[test]
fn syntaxhighlight_2_ported_config_highlights_with_the_installed_prism_1_23() {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/syntaxhighlight-2-prism-123");
    let read = |file: &str| fs::read_to_string(data.join(file)).unwrap();
    let md = read("md.md");
    let (t, o) = build_with(
        &[
            (
                "brrrty.config.rhai",
                "config.add_plugin(\"syntaxhighlight\");\n#{ dir: #{ input: \"src\" } }\n",
            ),
            (
                "node_modules/@11ty/eleventy-plugin-syntaxhighlight/package.json",
                r#"{ "name": "@11ty/eleventy-plugin-syntaxhighlight", "version": "2.0.3" }"#,
            ),
            (PRISM_PACKAGE, PRISM_1_23),
            ("src/md.md", &md),
        ],
        &[],
    );
    let got = fs::read_to_string(t.path().join("_site/md/index.html")).unwrap_or_else(|_| text(&o));
    assert_eq!(got, read("md.html"));
}

/// With 11ty 0.x, the Liquid tag of 2.x writes its code (liquidjs 6 tokens have `raw`), which
/// Brrrty doesn't reproduce: a page using the tag is refused.
#[test]
fn syntaxhighlight_2_refuses_its_liquid_tag_with_11ty_0() {
    if !has_node() {
        return;
    }
    let (_t, o) = build_highlight(
        "2.0.3",
        HIGHLIGHT_4_CONFIG,
        &[
            (
                ELEVENTY_PACKAGE,
                r#"{ "name": "@11ty/eleventy", "version": "0.12.1" }"#,
            ),
            (
                "src/a.liquid",
                "{% highlight js %}\nx\n{% endhighlight %}\n",
            ),
        ],
    );
    assert!(!o.status.success(), "{}", text(&o));
    assert!(
        text(&o).contains("Liquid tag with 11ty 0.x"),
        "{}",
        text(&o)
    );
}

/// With a Prism whose grammars Brrrty doesn't have, the plugin isn't Brrrty's to run.
#[test]
fn syntaxhighlight_2_needs_a_prism_brrrty_has() {
    if !has_node() {
        return;
    }
    let (_t, o) = build_highlight(
        "2.0.3",
        HIGHLIGHT_4_CONFIG,
        &[
            (
                PRISM_PACKAGE,
                r#"{ "name": "prismjs", "version": "1.22.0" }"#,
            ),
            ("src/md.md", "```js\nx\n```\n"),
        ],
    );
    assert!(text(&o).contains("Prism 1.22.0"), "{}", text(&o));
}

/// Prism 1.23.0 has only the languages Brrrty has its grammars for: another is refused, not
/// highlighted with 1.30.0's.
#[test]
fn syntaxhighlight_2_with_prism_1_23_refuses_a_language_it_lacks() {
    if !has_node() {
        return;
    }
    let (_t, o) = build_highlight(
        "2.0.3",
        HIGHLIGHT_4_CONFIG,
        &[
            (PRISM_PACKAGE, PRISM_1_23),
            ("src/md.md", "```ruby\nx\n```\n"),
        ],
    );
    assert!(!o.status.success(), "{}", text(&o));
    assert!(text(&o).contains("`ruby` grammar"), "{}", text(&o));
}

const PRISM_1_23: &str = r#"{ "name": "prismjs", "version": "1.23.0" }"#;
const ELEVENTY_PACKAGE: &str = "node_modules/@11ty/eleventy/package.json";

/// A markdown-it stand-in that highlights each fence with the plugin's highlighter.
const HIGHLIGHT_LIBRARY_CONFIG: &str = r#"const highlight = require("@11ty/eleventy-plugin-syntaxhighlight");
module.exports = function (c) {
  c.addPlugin(highlight);
  let options;
  c.setLibrary("md", {
    set(o) { options = o; },
    render(source) {
      const call = /^call (\S+)/m.exec(source);
      if (call) return options.highlight("x", call[1]);
      return source.replace(/```(\S+)\n([^]*?)```/g, (_, lang, code) => options.highlight(code, lang));
    },
  });
  return { dir: { input: "src" } };
};
"#;

/// With plain `diff` and a `diff-` language in one site, what 4.2.0 and 5.0.0 write depends on
/// which page renders first. That is refused whether Brrrty or the site's own markdown-it
/// highlights, wherever the languages are named; 5.0.1 and later don't depend on it.
#[test]
fn syntaxhighlight_refuses_diff_blocks_that_depend_on_page_order() {
    if !has_node() {
        return;
    }
    let plain = "```diff\n-a\n```\n";
    let lang = "```diff-js\n-a\n```\n";
    let from_data = "---\nlang: diff-js\n---\n```{{ lang }}\n-a\n```\n";
    let mut wrong = Vec::new();
    for config in [HIGHLIGHT_4_CONFIG, HIGHLIGHT_LIBRARY_CONFIG] {
        let library = config == HIGHLIGHT_LIBRARY_CONFIG;
        for (version, other, refused) in [
            ("4.2.0", lang, true),
            ("5.0.0", lang, true),
            ("4.2.0", from_data, true),
            ("5.0.0", from_data, true),
            ("5.0.2", lang, false),
            ("4.2.0", plain, false),
            ("5.0.0", plain, false),
        ] {
            let (_t, o) =
                build_highlight(version, config, &[("src/a.md", plain), ("src/b.md", other)]);
            let out = text(&o);
            if o.status.success() == refused
                || (refused && !out.contains("depends on the order it renders pages in"))
            {
                wrong.push(format!("{version}, library {library}, {other:?}:\n{out}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
}

/// Prism as one build has it: each block names the languages highlighted before it, so any other
/// order of the pages shows.
const HIGHLIGHT_ORDER_STUB: &str = r#"const loaded = [];
module.exports = {
  initArguments: {},
  configFunction: function (c) {
    c.addLiquidTag("highlight", () => ({}));
    c.addMarkdownHighlighter((str, lang) => `<pre>${lang} after [${loaded.push(lang) && loaded.slice(0, -1).join(" ")}]</pre>`);
  },
};
"#;

fn build_highlight_order(
    version: &str,
    config: &str,
    files: &[(&str, &str)],
) -> (tempfile::TempDir, Output) {
    let mut all = vec![(
        "node_modules/@11ty/eleventy-plugin-syntaxhighlight/.eleventy.js",
        HIGHLIGHT_ORDER_STUB,
    )];
    all.extend_from_slice(files);
    build_highlight(version, config, &all)
}

/// Loading `regex`, `actionscript` and the like changes grammars other pages are highlighted
/// with, so with the site's own markdown-it a fence in a changed grammar depends on the order
/// pages render in. Those pages render in 11ty's order, on every build, also when only data names
/// the language that changes the grammar. The order is real 11ty 3.1.8's on these pages
/// (brrrty/corpus, `library-order-*`).
#[test]
fn syntaxhighlight_library_renders_in_eleventys_order_when_a_grammar_changes() {
    if !has_node() {
        return;
    }
    let js = "```js\nlet a;\n```\n";
    let regex = "```regex\na+\n```\n";
    let undated: Vec<(String, &str)> = (1..=7)
        .map(|n| (format!("src/p{n}.md"), if n == 3 { regex } else { js }))
        .collect();
    let undated: Vec<(&str, &str)> = undated.iter().map(|(p, t)| (p.as_str(), *t)).collect();
    let many = "---\npagination:\n  data: list\n  size: 1\nlist: [x, y]\npermalink: \"many-{{ pagination.pageNumber }}/\"\n---\n```js\nlet a;\n```\n";
    let dated = [
        ("src/about.md", "```liquid\na\n```\n"),
        ("src/posts/2019-01-01-first.md", "```liquid\na\n```\n"),
        ("src/posts/2020-01-01-as.md", "```actionscript\na\n```\n"),
        ("src/posts/2020-01-02-last.md", "```liquid\na\n```\n"),
        ("src/2017-01-01-many.md", many),
        (
            "src/index.njk",
            "{% for p in collections.all %}{{ p.url }} {% endfor %}",
        ),
    ];
    // No file has this fence as written: the data holds its backticks as JSON escapes.
    let from_data = [
        ("src/a.md", js),
        ("src/b.md", "{{ block }}\n"),
        ("src/c.md", js),
        (
            "src/_data/block.json",
            r#""\u0060\u0060\u0060regex\na+\n\u0060\u0060\u0060""#,
        ),
    ];
    let mut wrong = Vec::new();
    for (version, builds, files, expected) in [
        (
            "5.0.2",
            6,
            &undated[..],
            &[
                ("p1", "js after []"),
                ("p2", "js after [js]"),
                ("p3", "regex after [js js]"),
                ("p4", "js after [js js regex]"),
                ("p7", "js after [js js regex js js js]"),
            ][..],
        ),
        (
            "4.2.0",
            2,
            &dated[..],
            &[
                ("many-0", "js after []"),
                ("many-1", "js after [js]"),
                ("posts/2019-01-01-first", "liquid after [js js]"),
                ("posts/2020-01-01-as", "actionscript after [js js liquid]"),
                (
                    "posts/2020-01-02-last",
                    "liquid after [js js liquid actionscript]",
                ),
                ("about", "liquid after [js js liquid actionscript liquid]"),
            ][..],
        ),
        (
            "5.0.0",
            2,
            &from_data[..],
            &[
                ("a", "js after []"),
                ("b", "regex after [js]"),
                ("c", "js after [js regex]"),
            ][..],
        ),
    ] {
        for _ in 0..builds {
            let (t, o) = build_highlight_order(version, HIGHLIGHT_LIBRARY_CONFIG, files);
            if !o.status.success() {
                wrong.push(text(&o));
                break;
            }
            for (page, html) in expected {
                let got = fs::read_to_string(t.path().join(format!("_site/{page}/index.html")))
                    .unwrap_or_default();
                if got.trim() != format!("<pre>{html}</pre>") {
                    wrong.push(format!("{page}: {got}, not {html}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
}

/// Where Brrrty can't tell that the site's markdown-it highlighted every page's code in 11ty's
/// order, a fence in a grammar that another page changes is refused, by name.
#[test]
fn syntaxhighlight_library_refuses_changed_grammars_in_an_unsure_order() {
    if !has_node() {
        return;
    }
    let js = "```js\nlet a;\n```\n";
    let regex = "```regex\na+\n```\n";
    let filter = HIGHLIGHT_LIBRARY_CONFIG.replace(
        "  return {",
        "  c.addFilter(\"code\", (lang) => { options.highlight(\"x\", lang); return lang; });\n  return {",
    );
    let nested = HIGHLIGHT_LIBRARY_CONFIG.replace(
        "  return {",
        "  c.addPlugin(eleventyRenderPlugin);\n  return {",
    );
    let nested = format!("{RENDER_PLUGIN}{nested}");
    let mut wrong = Vec::new();
    for (what, config, extra, refused) in [
        ("nothing else", HIGHLIGHT_LIBRARY_CONFIG, vec![], false),
        (
            "a filter highlights too",
            filter.as_str(),
            vec![("src/f.liquid", "{{ \"js\" | code }}")],
            true,
        ),
        (
            "Brrrty highlights code itself",
            HIGHLIGHT_LIBRARY_CONFIG,
            vec![("src/t.liquid", "{% highlight css %}a {}{% endhighlight %}")],
            true,
        ),
        (
            "a page 11ty tries twice",
            HIGHLIGHT_LIBRARY_CONFIG,
            vec![
                (
                    "src/0.md",
                    "---\nn: 1\n---\n{% for p in collections.late %}{{ p.templateContent }}{% endfor %}\n\n```js\na\n```\n",
                ),
                ("src/z.md", "---\ntags: late\n---\n```js\na\n```\n"),
            ],
            true,
        ),
        (
            "the order follows file-read timing",
            HIGHLIGHT_LIBRARY_CONFIG,
            vec![
                ("src/x/x.11tydata.js", "module.exports = { a: 1 };"),
                ("src/x/p.md", js),
                ("src/y/y.11tydata.js", "module.exports = { a: 1 };"),
                ("src/y/p.md", js),
            ],
            true,
        ),
        (
            "a page that fails",
            HIGHLIGHT_LIBRARY_CONFIG,
            vec![("src/bad.md", "{% nosuchtag %}\n\n```js\na\n```\n")],
            true,
        ),
        (
            "a page renders Markdown inside another template",
            nested.as_str(),
            vec![(
                "src/n.liquid",
                "{% renderTemplate \"md\" %}\n```js\na\n```\n{% endrenderTemplate %}",
            )],
            true,
        ),
    ] {
        let mut files = vec![("src/a.md", js), ("src/b.md", regex), ("src/c.md", js)];
        files.extend(extra);
        let (_t, o) = build_highlight_order("5.0.2", config, &files);
        let out = text(&o);
        let named = out.contains("changes Prism's `javascript` grammar")
            && out.contains("src/b.md:1 names the language `regex`");
        if o.status.success() == refused || named != refused {
            wrong.push(format!("{what}:\n{out}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
}

/// `{% raw %}` right after a fence's language writes nothing, so the language is the word before
/// it (or none), not one a template picks: the pages build unless that word is a language that
/// changes a grammar, which Brrrty's own highlighter refuses.
#[test]
fn syntaxhighlight_reads_a_fence_language_before_a_raw_tag() {
    if !has_node() {
        return;
    }
    let mut wrong = Vec::new();
    for config in [HIGHLIGHT_4_CONFIG, HIGHLIGHT_LIBRARY_CONFIG] {
        let library = config == HIGHLIGHT_LIBRARY_CONFIG;
        for (info, refused) in [
            ("html{% raw %}", false),
            ("{% raw %}", false),
            ("{%raw %}", false),
            ("regex{% raw %}", true),
        ] {
            let other = format!("```{info}\n<b>{{{{ x }}}}</b>\n```\n{{% endraw %}}\n");
            let files = [("src/a.md", "```js\nlet a;\n```\n"), ("src/b.md", &other)];
            let (_t, o) = build_highlight("4.2.0", config, &files);
            let out = text(&o);
            let named = out.contains("changes Prism's `javascript` grammar")
                && out.contains("names the language `regex`");
            // The library's Prism has the changed grammar: its pages render in 11ty's order.
            let refused = refused && !library;
            if o.status.success() == refused || named != refused {
                wrong.push(format!("library {library}, {info:?}:\n{out}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
}

/// A library that highlights `diff` code no fence names (a container plugin, say) is refused
/// too: the check on page order can't see it.
#[test]
fn syntaxhighlight_refuses_diff_code_a_library_highlights_outside_a_fence() {
    if !has_node() {
        return;
    }
    for (version, refused) in [("4.2.0", true), ("5.0.0", true), ("5.0.2", false)] {
        let (_t, o) = build_highlight(
            version,
            HIGHLIGHT_LIBRARY_CONFIG,
            &[("src/a.md", "call diff\n")],
        );
        assert_eq!(o.status.success(), !refused, "{version}: {}", text(&o));
        if refused {
            assert!(text(&o).contains("no fence names"), "{}", text(&o));
        }
    }
}

/// A site's own markdown-it gets the installed plugin's own highlighter.
#[test]
fn syntaxhighlight_4_gives_the_sites_markdown_library_its_highlighter() {
    if !has_node() {
        return;
    }
    let config = r#"const highlight = require("@11ty/eleventy-plugin-syntaxhighlight");
module.exports = function (c) {
  c.addPlugin(highlight);
  let options;
  c.setLibrary("md", {
    set(o) { options = o; },
    render(source) { return options.highlight("x", "js"); },
  });
  return { dir: { input: "src" } };
};
"#;
    let (t, o) = build_highlight_4(config, &[("src/md.md", "text\n")]);
    assert!(o.status.success(), "{}", text(&o));
    let got = fs::read_to_string(t.path().join("_site/md/index.html")).unwrap();
    assert_eq!(got, "<pre>stub</pre>");
}

fn highlight_config(options: &str) -> String {
    HIGHLIGHT_4_CONFIG.replace(
        "c.addPlugin(highlight);",
        &format!("c.addPlugin(highlight, {options});"),
    )
}

/// Plugin 5.0.0 has no `languages` option (5.0.1 added it) and ignores it. The expected file is
/// real 11ty 3.1.8 with plugin 5.0.0 on this source.
#[test]
fn syntaxhighlight_5_0_0_ignores_the_languages_option() {
    if !has_node() {
        return;
    }
    let (t, o) = build_highlight(
        "5.0.0",
        &highlight_config(r#"{ languages: ["yaml"] }"#),
        &[(
            "src/md.md",
            include_str!("data/syntaxhighlight-5-0-0-languages/md.md"),
        )],
    );
    assert!(o.status.success(), "{}", text(&o));
    let got = fs::read_to_string(t.path().join("_site/md/index.html")).unwrap();
    assert_eq!(
        got,
        include_str!("data/syntaxhighlight-5-0-0-languages/md.html")
    );
}

/// Every version Brrrty has its own copy of, and which options that version reads. One it
/// doesn't read is ignored, whatever it holds, as in 11ty.
#[test]
fn syntaxhighlight_reads_the_options_the_installed_version_reads() {
    if !has_node() {
        return;
    }
    let front_matter = include_str!("data/syntaxhighlight-5-0-0-languages/md.md");
    let unknown = "```nolang-xyz\nx\n```\n";
    let mut wrong = Vec::new();
    // (version, reads `errorOnInvalidLanguage`, throws without it, reads `languages`)
    for (version, reads_error, throws, reads_languages) in [
        ("4.2.0", false, true, false),
        ("5.0.0", true, false, false),
        ("5.0.1", true, false, true),
        ("5.0.2", true, false, true),
    ] {
        let mut check =
            |what: &str, options: &str, page: &str, want: &dyn Fn(bool, &str) -> bool| {
                let (t, o) =
                    build_highlight(version, &highlight_config(options), &[("src/md.md", page)]);
                let html =
                    fs::read_to_string(t.path().join("_site/md/index.html")).unwrap_or_default();
                if !want(o.status.success(), &html) {
                    wrong.push(format!("{version} {what}:\n{html}\n{}", text(&o)));
                }
            };
        for (value, asked) in [("true", true), ("false", false)] {
            let fails = if reads_error { asked } else { throws };
            check(
                &format!("errorOnInvalidLanguage: {value}"),
                &format!("{{ errorOnInvalidLanguage: {value} }}"),
                unknown,
                &|ok, _| ok != fails,
            );
        }
        check(
            "languages",
            r#"{ languages: ["yaml"] }"#,
            front_matter,
            &|ok, html| ok && html.contains("token key atrule") == reads_languages,
        );
        if !reads_languages {
            check(
                "languages holding a function",
                "{ languages: () => {} }",
                front_matter,
                &|ok, html| ok && html.contains("front-matter"),
            );
        }
        check(
            "the options every version reads",
            r#"{ lineSeparator: "@@", alwaysWrapLineHighlights: true, preAttributes: { "data-p": "1" }, codeAttributes: { "data-c": "2" } }"#,
            "```js\na\nb\n```\n",
            &|ok, html| {
                ok && ["@@", "highlight-line", r#"data-p="1""#, r#"data-c="2""#]
                    .iter()
                    .all(|s| html.contains(s))
            },
        );
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
}

/// A version Brrrty hasn't been checked against is not taken for the one before it.
#[test]
fn syntaxhighlight_at_an_unchecked_version_is_not_native() {
    if !has_node() {
        return;
    }
    let (_t, o) = build_highlight(
        "5.0.3",
        HIGHLIGHT_4_CONFIG,
        &[("src/md.md", "```js\na\n```\n")],
    );
    assert!(text(&o).contains("5.0.3"), "{}", text(&o));
}

/// Posts whose permalink has no extension, moved by a collection callback that writes onto the
/// live items (brrrty#291). Corpus probe `item-outputpath`, 11ty 3.0.0 and 3.1.8.
const MOVING_CONFIG: &str = r#"module.exports = function (c) {
  let kept;
  c.addCollection("cats", (col) => {
    kept = col.getFilteredByGlob("src/posts/*.md");
    return [...new Set(kept.flatMap((p) => p.data.categories))].sort();
  });
  c.addCollection("moved", (col) => {
    const posts = col.getFilteredByGlob("src/posts/*.md");
    for (let i = 0; i < posts.length; i++) {
      posts[i].data.permalink += ".html";
      posts[i].outputPath += "/index.html";
      posts[i].data.categories = posts[i].data.categories.map((x) => x.toLowerCase());
    }
    return posts;
  });
  c.addCollection("seen", (col) =>
    col.getAllSorted().filter((p) => p.data.categories).map((p) => `${p.outputPath},${p.data.permalink},${p.data.categories},${p.page.outputPath},${kept.includes(p)}`),
  );
  c.addTransform("t", function (content, outputPath) {
    return `${content}[t:${outputPath},${this.outputPath},${this.page.outputPath}]`;
  });
  c.on("eleventy.after", ({ results }) => {
    const list = results.map((r) => `${r.inputPath} ${r.outputPath} ${r.url}`).sort();
    require("node:fs").writeFileSync("_site/results.txt", list.join("\n") + "\n");
  });
  return { dir: { input: "src" } };
};
"#;

const MOVED_A: &str = "---\npermalink: /2020/a\ndate: 2020-01-01\ncategories: [Red, Blue]\nlayout: post.njk\n---\nBody a\n";
const MOVED_B: &str = "---\npermalink: /2020/b\ndate: 2020-01-02\ncategories: [Green]\nlayout: post.njk\n---\nBody b\n";

#[test]
fn js_collection_writes_to_output_path_and_data_reach_the_pages() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            ("eleventy.config.js", MOVING_CONFIG),
            ("src/posts/a.md", MOVED_A),
            ("src/posts/b.md", MOVED_B),
            (
                "src/_includes/post.njk",
                r#"{{ content | safe }}<{{ permalink }}|{{ categories | join(",") }}|{{ page.outputPath }}|{{ page.url }}>"#,
            ),
            (
                "src/index.njk",
                r#"---
permalink: /index.html
---
{% for p in collections.moved %}{{ p.outputPath }} {{ p.url }} {{ p.data.permalink }} {{ p.data.categories | join(",") }} {{ p.page.outputPath }}
{% endfor %}{% for p in collections.all %}{{ p.inputPath }}={{ p.outputPath }};{% endfor %}
{{ collections.seen | join("\n") | safe }}
{{ collections.cats | join(",") }}
"#,
            ),
            (
                "src/paged.njk",
                r#"---
pagination:
  data: collections.moved
  size: 1
  alias: post
permalink: /p/{{ post.fileSlug }}.txt
---
{{ post.outputPath }} {{ post.data.categories | join(",") }}"#,
            ),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    let read = |p: &str| fs::read_to_string(t.path().join("_site").join(p)).unwrap();
    assert_eq!(
        read("2020/a/index.html"),
        "<p>Body a</p>\n</2020/a.html|red,blue|./_site/2020/a|/2020/a>[t:./_site/2020/a,./_site/2020/a,./_site/2020/a]"
    );
    assert_eq!(
        read("2020/b/index.html"),
        "<p>Body b</p>\n</2020/b.html|green|./_site/2020/b|/2020/b>[t:./_site/2020/b,./_site/2020/b,./_site/2020/b]"
    );
    assert_eq!(
        read("index.html"),
        "./_site/2020/a/index.html /2020/a /2020/a.html red,blue ./_site/2020/a
./_site/2020/b/index.html /2020/b /2020/b.html green ./_site/2020/b
./src/posts/a.md=./_site/2020/a/index.html;./src/posts/b.md=./_site/2020/b/index.html;./src/index.njk=./_site/index.html;./src/paged.njk=./_site/p/a.txt;
./_site/2020/a/index.html,/2020/a.html,red,blue,./_site/2020/a,true
./_site/2020/b/index.html,/2020/b.html,green,./_site/2020/b,true
blue,green,red
[t:./_site/index.html,./_site/index.html,./_site/index.html]"
    );
    assert_eq!(
        read("p/a.txt"),
        "./_site/2020/a/index.html red,blue[t:./_site/p/a.txt,./_site/p/a.txt,./_site/p/a.txt]"
    );
    assert_eq!(
        read("results.txt"),
        "./src/index.njk ./_site/index.html /
./src/paged.njk ./_site/p/a.txt /p/a.txt
./src/paged.njk ./_site/p/b.txt /p/b.txt
./src/posts/a.md ./_site/2020/a/index.html /2020/a
./src/posts/b.md ./_site/2020/b/index.html /2020/b
"
    );
}

/// 11ty's HTML pass goes by `page.outputPath`, which a write to the item's `outputPath` leaves as
/// it was: a page moved to an `index.html` gets no heading ids. Up to 3.0.0-alpha.10 the pass goes
/// by the moved path, and it does (probe `item-outputpath-html`).
#[test]
fn js_collection_moved_page_gets_the_html_pass_only_before_eleventy_3() {
    if !has_node() {
        return;
    }
    let config = "const POSTHTML_PLUGIN_NAME = \"11ty/eleventy/id-attribute\";\nfunction IdAttributePlugin(c, options = {}) {\n  const sel = \"[id],h1,h2,h3,h4,h5,h6\", checkDuplicates = 1;\n  c.htmlTransformer.addPosthtmlPlugin(\"html\", () => {}, { name: POSTHTML_PLUGIN_NAME });\n}
module.exports = (c) => {
  c.addPlugin(IdAttributePlugin);
  c.addCollection(\"moved\", (col) => {
    const posts = col.getFilteredByGlob(\"src/posts/*.md\");
    for (const p of posts) p.outputPath += \"/index.html\";
    return posts;
  });
  return { dir: { input: \"src\" } };
};
";
    for (version, moved) in [
        ("3.0.0-alpha.10", "<h1 id=\"moved\">Moved</h1>\n"),
        ("3.1.8", "<h1>Moved</h1>\n"),
    ] {
        let pkg = format!(r#"{{"name":"@11ty/eleventy","version":"{version}"}}"#);
        let (t, o) = build_with(
            &[
                ("node_modules/@11ty/eleventy/package.json", pkg.as_str()),
                ("eleventy.config.js", config),
                ("src/posts/a.md", "---\npermalink: /2020/a\n---\n# Moved\n"),
                ("src/plain.md", "# Plain\n"),
            ],
            &[],
        );
        assert!(o.status.success(), "{version}: {}", text(&o));
        let read = |p: &str| fs::read_to_string(t.path().join("_site").join(p)).unwrap();
        assert_eq!(read("2020/a/index.html"), moved, "{version}");
        assert_eq!(
            read("plain/index.html"),
            "<h1 id=\"plain\">Plain</h1>\n",
            "{version}"
        );
    }
}

/// The extension check runs on the paths the callbacks leave, as in 11ty: a page none of them
/// moves is refused as before, and so is one moved to a path without an extension.
#[test]
fn js_collection_leaving_a_path_without_an_extension_is_refused() {
    if !has_node() {
        return;
    }
    let config = |write: &str| {
        format!(
            r#"module.exports = (c) => {{
  c.addCollection("moved", (col) => {{
    const posts = col.getFilteredByGlob("src/posts/*.md");
    for (const p of posts) {{ {write} }}
    return posts;
  }});
  return {{ dir: {{ input: "src" }} }};
}};
"#
        )
    };
    let index = "---\npermalink: /index.html\n---\n{{ collections.moved.length }}";
    let one = r#"if (p.fileSlug === "a") p.outputPath += "/index.html";"#;
    let (t, o) = build_with(
        &[
            ("eleventy.config.js", &config(one)),
            ("src/posts/a.md", "---\npermalink: /2020/a\n---\na\n"),
            ("src/posts/b.md", "---\npermalink: /2020/b\n---\nb\n"),
            ("src/index.njk", index),
        ],
        &[],
    );
    let out = text(&o);
    assert!(!o.status.success(), "{out}");
    assert!(
        out.contains("Permalink `/2020/b` has no file extension"),
        "{out}"
    );
    assert!(
        !out.contains("Permalink `/2020/a` has no file extension"),
        "{out}"
    );
    assert!(!t.path().join("_site/2020/b").exists(), "{out}");
    assert!(!t.path().join("_site/index.html").exists(), "{out}");
    // Out of a good path into one without an extension, and out of the output folder.
    for (write, why) in [
        (r#"p.outputPath = "./_site/x";"#, "has no file extension"),
        (
            r#"p.outputPath = "./_site/../../x.html";"#,
            "outside the output folder",
        ),
        (
            r#"p.outputPath = "elsewhere/x.html";"#,
            "outside the output folder",
        ),
    ] {
        let (t, o) = build_with(
            &[
                ("eleventy.config.js", &config(write)),
                ("src/posts/a.md", "a\n"),
                ("src/index.njk", index),
            ],
            &[],
        );
        let out = text(&o);
        assert!(!o.status.success(), "{write}: {out}");
        assert!(out.contains(why), "{write}: {out}");
        assert!(!t.path().join("_site/posts/a/index.html").exists(), "{out}");
    }
}

/// `eleventyAllowMissingExtension` holds for the path a callback moves the page to, as for its
/// permalink (probe `item-outputpath-edges`, 11ty 3.0.0 and 3.1.8).
#[test]
fn js_collection_moves_a_flagged_page_to_a_path_without_an_extension() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = (c) => {
  c.addCollection("w", (col) => {
    for (const p of col.getAllSorted()) p.outputPath = "./_site/moved-flag";
    return [];
  });
  c.addTransform("t", (content, o) => `${content}[${o}]`);
  return { dir: { input: "src" } };
};
"#;
    let (t, o) = build_with(
        &[
            ("eleventy.config.js", config),
            (
                "src/flag.njk",
                "---\npermalink: /flag\neleventyAllowMissingExtension: true\n---\nflag {{ page.url }}\n",
            ),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/moved-flag")).unwrap(),
        "flag /flag\n[./_site/flag]"
    );
    assert!(!t.path().join("_site/flag").exists());
}

/// Before 3.0.0-beta.2, 11ty has no extension check, for a path a callback set either (probe
/// `noext-moved`, 11ty 2.0.1 and 3.0.0-beta.1).
#[test]
fn js_collection_moves_a_page_to_a_path_without_an_extension_before_eleventy_3() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = (c) => {
  c.addCollection("w", (col) => {
    for (const p of col.getFilteredByGlob("src/posts/*.md")) p.outputPath = "./_site/moved";
    return [];
  });
  return { dir: { input: "src" } };
};
"#;
    let (t, o) = build_with(
        &[
            ("eleventy.config.js", config),
            (
                "node_modules/@11ty/eleventy/package.json",
                r#"{"version":"2.0.1"}"#,
            ),
            (
                "src/posts/a.md",
                "---\npermalink: /a.html\n---\nmoved {{ page.url }}\n",
            ),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/moved")).unwrap(),
        "<p>moved /a.html</p>\n"
    );
    assert!(!t.path().join("_site/a.html").exists());
}

/// Up to 3.0.0-alpha.10, 11ty hands transforms the path a callback set, as their argument and as
/// `this.outputPath`; `this.page.outputPath` stays what the permalink gave. From alpha.11 on all
/// three are the permalink's (probes `item-outputpath` and `item-outputpath-transform`).
#[test]
fn transforms_get_the_moved_path_before_eleventy_3() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (c) {
  c.addCollection("moved", (col) => {
    const posts = col.getFilteredByGlob("src/posts/*.md");
    for (const p of posts) p.outputPath += "/index.html";
    return posts;
  });
  c.addTransform("min", function (content, outputPath) {
    const out = outputPath.endsWith(".html") ? content.replace(/\s+/g, " ") + "<!--min-->" : content;
    return `${out}[${outputPath},${this.outputPath},${this.page.outputPath}]`;
  });
  return { dir: { input: "src" } };
};
"#;
    let moved = "<p>Body</p> <p>a</p> <!--min-->[./_site/2020/a/index.html,./_site/2020/a/index.html,./_site/2020/a]";
    // Before 3.0.0-alpha.6 `outputPath` has no `./` (probed on 2.0.1, corpus `probe/1721`).
    let bare = moved.replace("./_site", "_site");
    let kept = "<p>Body</p>\n<p>a</p>\n[./_site/2020/a,./_site/2020/a,./_site/2020/a]";
    for (version, expected) in [
        ("1.0.2", bare.as_str()),
        ("2.0.1", bare.as_str()),
        ("3.0.0-alpha.10", moved),
        ("3.0.0-alpha.11", kept),
        ("3.0.0", kept),
    ] {
        let pkg = format!(r#"{{"name":"@11ty/eleventy","version":"{version}"}}"#);
        let (t, o) = build_with(
            &[
                ("node_modules/@11ty/eleventy/package.json", pkg.as_str()),
                (".eleventy.js", config),
                (
                    "src/posts/a.md",
                    "---\npermalink: /2020/a\n---\nBody\n\na\n",
                ),
            ],
            &[],
        );
        assert!(o.status.success(), "{version}: {}", text(&o));
        assert_eq!(
            fs::read_to_string(t.path().join("_site/2020/a/index.html")).unwrap(),
            expected,
            "{version}"
        );
    }
}

/// Before 3.0.0-alpha.6 every `outputPath` starts with the output folder as the config or
/// `--output` wrote it, without the slashes at its end; from there on always with `./` (probed on
/// 1.0.2, 2.0.1, 3.0.0-alpha.5, alpha.14, 3.1.0 and 3.1.8, corpus `probe/1721b`).
#[test]
fn output_paths_start_with_the_output_folder_as_written_before_eleventy_3() {
    if !has_node() {
        return;
    }
    for (written, flag, old, new) in [
        ("", "", "_site", "./_site"),
        ("_site", "", "_site", "./_site"),
        ("_site/", "", "_site", "./_site"),
        ("./_site", "", "./_site", "./_site"),
        ("./_site/", "", "./_site", "./_site"),
        ("./out/_site", "", "./out/_site", "./out/_site"),
        ("./_site", "_site/cli", "_site/cli", "./_site/cli"),
        ("_site", "./_site/cli", "./_site/cli", "./_site/cli"),
    ] {
        let output = match written {
            "" => String::new(),
            dir => format!(r#", output: "{dir}""#),
        };
        let config = format!(
            r#"module.exports = function (c) {{
  c.addTransform("t", (content, o) => `${{content}}[${{o}}]`);
  return {{ dir: {{ input: "src"{output} }} }};
}};
"#
        );
        let flag_arg = format!("--output={flag}");
        let args: &[&str] = if flag.is_empty() { &[] } else { &[&flag_arg] };
        for (version, shown) in [("2.0.1", old), ("3.1.8", new)] {
            let pkg = format!(r#"{{"name":"@11ty/eleventy","version":"{version}"}}"#);
            let (t, o) = build_with(
                &[
                    ("node_modules/@11ty/eleventy/package.json", pkg.as_str()),
                    (".eleventy.js", config.as_str()),
                    ("src/a.liquid", "---\ntags: a\n---\na"),
                    (
                        "src/index.liquid",
                        "{{ page.outputPath }} {% for i in collections.a %}{{ i.outputPath }} {{ i.data.page.outputPath }}{% endfor %}",
                    ),
                ],
                args,
            );
            let case = format!("{version}, output {written:?}, --output {flag:?}");
            assert!(o.status.success(), "{case}: {}", text(&o));
            let item = format!("{shown}/a/index.html");
            assert_eq!(
                fs::read_to_string(t.path().join(new).join("index.html")).unwrap(),
                format!("{shown}/index.html {item} {item}[{shown}/index.html]"),
                "{case}"
            );
        }
    }
}

/// `eleventy.after` gets a moved page's `outputPath` as the function set it, with or without the
/// `./`, whichever way the output folder is written (probed on 2.0.1, 3.0.0-alpha.5, alpha.14,
/// 3.1.0 and 3.1.8, corpus `probe/1721b`).
#[test]
fn after_handlers_get_a_moved_path_as_the_function_set_it() {
    if !has_node() {
        return;
    }
    for version in ["2.0.1", "3.1.8"] {
        for output in ["_site", "./_site"] {
            let pkg = format!(r#"{{"name":"@11ty/eleventy","version":"{version}"}}"#);
            let config = format!(
                r#"module.exports = function (c) {{
  c.addCollection("moved", (col) => {{
    for (const p of col.getFilteredByTag("bare")) p.outputPath = "_site/bare.html";
    for (const p of col.getFilteredByTag("dot")) p.outputPath = "./_site/dot.html";
    return [];
  }});
  c.on("eleventy.after", ({{ results }}) => {{
    require("node:fs").writeFileSync("_site/results.txt", results.map((r) => r.outputPath).sort().join(" "));
  }});
  return {{ dir: {{ input: "src", output: "{output}" }} }};
}};
"#
            );
            let (t, o) = build_with(
                &[
                    ("node_modules/@11ty/eleventy/package.json", pkg.as_str()),
                    (".eleventy.js", config.as_str()),
                    ("src/a.liquid", "---\ntags: bare\n---\na"),
                    ("src/b.liquid", "---\ntags: dot\n---\nb"),
                ],
                &[],
            );
            let case = format!("{version}, output {output}");
            assert!(o.status.success(), "{case}: {}", text(&o));
            let read = |p: &str| fs::read_to_string(t.path().join("_site").join(p)).unwrap();
            assert_eq!(
                read("results.txt"),
                "./_site/dot.html _site/bare.html",
                "{case}"
            );
            assert_eq!(
                (read("bare.html"), read("dot.html")),
                ("a".into(), "b".into()),
                "{case}"
            );
        }
    }
}

/// The keys of `page` in each version's order. On a paginated page, 2.0.0-canary.9 to 3.1.0 list
/// those set for that page first (probed on 1.0.2, 2.0.1, 3.0.0-alpha.5, alpha.14, 3.1.0 and
/// 3.1.8, corpus `probe/1721b` and `1721c`).
#[test]
fn page_keys_are_in_each_versions_order() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (c) {
  c.addFilter("keynames", (o) => Object.keys(o).join(","));
  return { dir: { input: "src" } };
};
"#;
    let paginated = "---\nlist: [x, y]\npagination:\n  data: list\n  size: 1\n";
    let computed = format!(
        "{paginated}eleventyComputed:\n  page:\n    mine: m\n---\n{{{{ page | keynames }}}}"
    );
    let other = format!(
        "{paginated}eleventyComputed:\n  x: \"{{{{ page.url }}}}\"\n---\n{{{{ page | keynames }}}}"
    );
    let paginated = format!("{paginated}---\n{{{{ page | keynames }}}}");
    const STEM: &str = "inputPath,fileSlug,filePathStem,outputFileExtension";
    for (version, keys, first) in [
        ("1.0.2", format!("date,{STEM}"), false),
        ("2.0.1", format!("date,{STEM},templateSyntax"), true),
        (
            "3.0.0-alpha.5",
            format!("date,{STEM},templateSyntax,rawInput"),
            true,
        ),
        (
            "3.0.0-alpha.14",
            format!("date,{STEM},templateSyntax,rawInput"),
            true,
        ),
        (
            "3.1.0",
            format!("{STEM},templateSyntax,date,rawInput"),
            true,
        ),
        (
            "3.1.8",
            format!("{STEM},templateSyntax,date,rawInput"),
            false,
        ),
    ] {
        let pkg = format!(r#"{{"name":"@11ty/eleventy","version":"{version}"}}"#);
        let (t, o) = build_with(
            &[
                ("node_modules/@11ty/eleventy/package.json", pkg.as_str()),
                (".eleventy.js", config),
                ("src/index.liquid", "{{ page | keynames }}"),
                ("src/pag.liquid", paginated.as_str()),
                ("src/comp.liquid", computed.as_str()),
                ("src/x.liquid", other.as_str()),
            ],
            &[],
        );
        assert!(o.status.success(), "{version}: {}", text(&o));
        let read = |p: &str| fs::read_to_string(t.path().join("_site").join(p)).unwrap();
        assert_eq!(
            read("index.html"),
            format!("{keys},url,outputPath"),
            "{version}"
        );
        for n in ["", "1/"] {
            let page = read(&format!("pag/{n}index.html"));
            let comp = read(&format!("comp/{n}index.html"));
            let x = read(&format!("x/{n}index.html"));
            if version == "1.0.2" {
                // Its computed data sets them, and `outputPath` first.
                assert_eq!(x, format!("{keys},outputPath,url"), "{version}");
            } else {
                assert_eq!(x, page, "{version}");
            }
            if first {
                assert_eq!(page, format!("url,outputPath,{keys}"), "{version}");
                assert_eq!(comp, format!("url,outputPath,mine,{keys}"), "{version}");
            } else {
                assert_eq!(page, format!("{keys},url,outputPath"), "{version}");
            }
        }
    }
}

/// With no language named, 11ty 1 takes `renderTemplate`'s text as plain HTML: it has no
/// `page.templateSyntax` to go by (`src/Plugins/RenderPlugin.js`; corpus `probe/1721b`,
/// `1721d-render`).
#[test]
fn render_template_without_a_language_is_plain_text_on_eleventy_1() {
    for (version, shown) in [("1.0.2", "{{ 1 | plus: 1 }}"), ("2.0.1", "2")] {
        let pkg = format!(r#"{{"name":"@11ty/eleventy","version":"{version}"}}"#);
        let t = site(&[
            ("node_modules/@11ty/eleventy/package.json", pkg.as_str()),
            ("brrrty.config.rhai", "config.add_plugin(\"render\");\n"),
            (
                "index.liquid",
                "{% renderTemplate %}{{ 1 | plus: 1 }}{% endrenderTemplate %}",
            ),
        ]);
        let o = run(t.path(), "build", &[]);
        assert!(o.status.success(), "{version}: {}", text(&o));
        let html = fs::read_to_string(t.path().join("_site/index.html")).unwrap();
        assert_eq!(html, shown, "{version}");
    }
}

/// Two pages moved to one path collide, as in 11ty, which checks after the callbacks.
#[test]
fn js_collection_moving_two_pages_to_one_path_collides() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = (c) => {
  c.addCollection("moved", (col) => col.getFilteredByGlob("src/posts/*.md").map((p) => { p.outputPath = "./_site/same.html"; return p; }));
  return { dir: { input: "src" } };
};
"#;
    let (_t, o) = build_with(
        &[
            ("eleventy.config.js", config),
            ("src/posts/a.md", "a\n"),
            ("src/posts/b.md", "b\n"),
        ],
        &[],
    );
    let out = text(&o);
    assert!(!o.status.success(), "{out}");
    assert!(out.contains("2 pages write to same.html"), "{out}");
}

/// The writes Brrrty can't follow are refused, never dropped: another item's `data`, a key
/// 11ty reads again to build or place the page, a removed key, a change further in, and any
/// write by a callback that asks for an add order Brrrty doesn't know.
#[test]
fn js_collection_writes_brrrty_cannot_follow_are_refused() {
    if !has_node() {
        return;
    }
    let glob = r#"col.getFilteredByGlob("src/posts/*.md")"#;
    let all = r#"col.getAll().filter((p) => p.data.title).sort((x, y) => x.date - y.date)"#;
    let build = |list: &str, write: &str, js_page: bool| {
        let config = format!(
            r#"module.exports = (c) => {{
  c.addCollection("moved", (col) => {{
    const posts = {list};
    posts.forEach((p, i) => {{ {write} }});
    return posts;
  }});
  return {{ dir: {{ input: "src" }} }};
}};
"#
        );
        let (a, b) = (dated("A", "2024-01-01"), dated("B", "2024-01-02"));
        let mut files = vec![
            ("eleventy.config.js", config.as_str()),
            ("src/posts/a.md", a.as_str()),
            ("src/posts/b.md", b.as_str()),
            (
                "src/index.njk",
                "---\npermalink: /out.txt\n---\n{{ collections.moved.length }}",
            ),
        ];
        if js_page {
            files.push((
                "src/x.11ty.js",
                "module.exports = { data: { permalink: '/x.txt' }, render: () => 'x' };\n",
            ));
        }
        let (t, o) = build_with(&files, &[]);
        let out = text(&o);
        assert!(!o.status.success(), "{write}: {out}");
        assert!(!t.path().join("_site/out.txt").exists(), "{write}: {out}");
        out
    };
    for write in [
        "p.data.near = posts[0].data;",
        r#"p.data.tags = ["x"];"#,
        r#"p.data.layout = "x.njk";"#,
        "delete p.data.title;",
        "p.data.page.fileSlug = 'x';",
        "p.url = '/x/';",
        "p.date = new Date(0);",
        "p.templateContent = 'x';",
        "p.__proto__ = { n: 1 };",
        "p.fn = () => 1;",
        "p.copy = posts[0].data;",
        "p.outputPath = 1;",
        "Object.defineProperty(p.data, 'late', { get: () => 1 });",
    ] {
        let out = build(glob, write, false);
        assert!(
            out.contains("changes the data it is given"),
            "{write}: {out}"
        );
    }
    let out = build(all, r#"p.data.title += "!";"#, true);
    assert!(out.contains("in the order 11ty added them"), "{out}");
    assert!(
        out.contains("it writes `data.title` onto the pages it is given"),
        "{out}"
    );
    assert!(
        out.contains("getFilteredByGlob()") && out.contains("getSortedByDate()"),
        "{out}"
    );
}

/// A map of pages made with `reduce` and no initial value is the first page with the others set
/// on it by url (brrrty#1696). The expected output is real 11ty 3.1.8's (corpus probe `1696`):
/// its first page there is `l.liquid`, also beside a `.11ty.js` page. (The pages are dated, as
/// 11ty adds undated ones in the order the disk answers.)
#[test]
fn js_collection_map_of_pages_by_url_reduced_without_a_start() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = (c) => {
  c.addCollection("byUrl", (api) =>
    api.getAll().reduce((map, page) => { map[page.url] = page; return map; }));
  return { dir: { input: "src" } };
};
"#;
    let b = "---\ndate: 2024-01-01\npermalink: /b.txt\n---\n[{{ collections.byUrl[\"/a/\"].data.title }}][{{ collections.byUrl[\"/nope/\"].data.title }}][{{ collections.byUrl[\"/c/\"].data.title }}]";
    let l = "---\ndate: 2024-01-01\npermalink: /l.txt\n---\n[{{ collections.byUrl[\"/a/\"].data.title }}][{{ collections.byUrl[\"/c/\"].data.title }}]";
    let page = "module.exports = { data: { permalink: '/x.txt' }, render: () => 'x' };\n";
    let files = |js: bool, more: &[(&'static str, &'static str)]| {
        let mut files = vec![
            ("eleventy.config.js", config),
            ("src/a.md", "---\ntitle: A\ndate: 2024-01-01\n---\na\n"),
            ("src/c.md", "---\ntitle: C\ndate: 2024-01-01\n---\nc\n"),
        ];
        if js {
            files.push(("src/x.11ty.js", page));
        }
        files.extend_from_slice(more);
        files
    };
    for js in [false, true] {
        let mut all = files(js, &[]);
        all.push(("src/b.njk", b));
        all.push(("src/l.liquid", l));
        let (t, o) = build_with(&all, &[]);
        assert!(o.status.success(), "{js}: {}", text(&o));
        let read = |p: &str| fs::read_to_string(t.path().join("_site").join(p)).unwrap();
        assert_eq!(read("b.txt").trim(), "[A][][C]", "{js}");
        assert_eq!(read("l.txt").trim(), "[A][C]", "{js}");
    }
    // The `function` spelling, read by a filter and by a `.11ty.js` page.
    let functions = r#"module.exports = (c) => {
  c.addCollection("byUrl", function (api) {
    return api.getAll().reduce(function (map, p) {
      map[p.url] = p;
      return map;
    });
  });
  c.addFilter("pick", (map, url) => map[url] && map[url].data.title);
  c.addFilter("keys", (map) => Object.keys(map).join());
  return { dir: { input: "src" } };
};
"#;
    let js = "module.exports = { data: { date: '2024-01-01', permalink: '/x.txt' }, render: ({ collections }) => collections.byUrl['/c/'].data.title };\n";
    let reads = "---\ndate: 2024-01-01\npermalink: /o.txt\n---\n[{{ collections.byUrl | pick(\"/a/\") }}][{{ collections.byUrl | pick(\"/nope/\") }}]";
    let lists = "---\ndate: 2024-01-01\npermalink: /k.txt\n---\n{{ collections.byUrl | keys }}";
    let mut all = files(false, &[("src/x.11ty.js", js), ("src/o.njk", reads)]);
    all[0].1 = functions;
    let (t, o) = build_with(&all, &[]);
    assert!(o.status.success(), "{}", text(&o));
    let read = |p: &str| fs::read_to_string(t.path().join("_site").join(p)).unwrap();
    assert_eq!(read("o.txt").trim(), "[A][]");
    assert_eq!(read("x.txt"), "C");
    all.push(("src/k.njk", lists));
    let (t, o) = build_with(&all, &[]);
    let said = text(&o).split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(!o.status.success(), "{said}");
    assert!(said.contains("reads the names of"), "{said}");
    assert!(!said.contains("names in `collections`"), "{said}");
    assert!(!t.path().join("_site/k.txt").exists(), "{said}");
    // What is the first page's own, or lists the map, follows which page is first. So does it
    // once another page holds items, which makes them anew.
    let pages = "---\npagination:\n  data: collections.all\n  size: 99\npermalink: /p.txt\n---\n{{ pagination.items.length }}";
    for read in [
        "{{ collections.byUrl.url }}",
        "{{ collections.byUrl.data.title }}",
        "{% for k, v in collections.byUrl %}{{ k }}{% endfor %}",
        "{{ collections.byUrl | length }}",
    ] {
        for paged in [false, true] {
            let out = format!("---\ndate: 2024-01-01\npermalink: /o.txt\n---\n{read}");
            let mut all = files(true, &[]);
            all.push(("src/o.njk", &out));
            if paged {
                all.push(("src/p.njk", pages));
            }
            let (t, o) = build_with(&all, &[]);
            let said = text(&o);
            assert!(!o.status.success(), "{read} {paged}: {said}");
            assert!(
                said.contains("`collections.byUrl`"),
                "{read} {paged}: {said}"
            );
            assert!(
                !t.path().join("_site/o.txt").exists(),
                "{read} {paged}: {said}"
            );
        }
    }
}

/// What that callback sets on the first page is on it for everything that reads the page another
/// way, and the map can't be listed by paginating it (brrrty#1696). Real 11ty 3.1.8 (corpus probes
/// `r1736-pag`, `r1736-later`, `r1736-through`) writes 15 pages of names, counts `3,0,0,0` and shows
/// `/c/` on the first page; Brrrty gives the same or refuses.
#[test]
fn js_collection_map_of_pages_by_url_is_on_the_first_page() {
    if !has_node() {
        return;
    }
    let config = |more: &str| {
        format!(
            "module.exports = (c) => {{\n  c.addCollection('byUrl', (api) =>\n    api.getAll().reduce((map, page) => {{ map[page.url] = page; return map; }}));\n{more}\n  return {{ dir: {{ input: 'src' }} }};\n}};\n"
        )
    };
    let counts = |list: &str| {
        config(&format!(
            "  c.addCollection('later', (api) => api.{list}.map((p) => Object.keys(p).filter((k) => k[0] === '/').length).join());"
        ))
    };
    let out = |front: &str, text: &str| {
        format!("---\ndate: 2024-01-01\npermalink: /o.txt\n{front}---\n{text}")
    };
    let paged = |more: &str| {
        format!(
            "---\ndate: 2024-01-01\npagination:\n  data: collections.byUrl\n  size: 1\n{more}permalink: \"/o{{{{ pagination.pageNumber }}}}.txt\"\n---\n{{{{ pagination.items.length }}}}"
        )
    };
    let later = "{{ collections.later }}";
    let through = "{% for p in collections.all %}{{ p.url }}:{{ p[\"/c/\"].url }};{% endfor %}";
    // (config, page, what the page has where it is written).
    let cases = [
        (config(""), paged(""), None),
        (config(""), paged("  resolve: values\n"), None),
        (counts("getAll()"), out("", later), Some("3,0,0,0")),
        (counts("getAllSorted()"), out("", later), Some("0,3,0,0")),
        (
            config(
                "  c.addFilter('names', (l) => l.map((p) => Object.keys(p).filter((k) => k[0] === '/').length).join());",
            ),
            out("", "{{ collections.all | names }}"),
            Some("0,3,0,0"),
        ),
        (config(""), out("", through), None),
    ];
    for (config, page, expected) in &cases {
        for js in [false, true] {
            let mut files = vec![
                ("eleventy.config.js", config.as_str()),
                ("src/a.md", "---\ntitle: A\ndate: 2024-01-01\n---\na\n"),
                ("src/c.md", "---\ntitle: C\ndate: 2024-01-02\n---\nc\n"),
                ("src/z.md", "---\ntitle: Z\ndate: 2024-01-03\n---\nz\n"),
                ("src/o.njk", page.as_str()),
            ];
            if js {
                files.push((
                    "src/x.11ty.js",
                    "module.exports = { data: { date: '2024-01-04', permalink: '/x.txt' }, render: () => 'x' };\n",
                ));
            }
            let (t, o) = build_with(&files, &[]);
            let said = text(&o);
            let site = t.path().join("_site");
            if let (Some(expected), false) = (expected, js) {
                assert!(o.status.success(), "{page}: {said}");
                let got = fs::read_to_string(site.join("o.txt")).unwrap();
                assert_eq!(got.trim(), *expected);
                continue;
            }
            assert!(!o.status.success(), "{js} {page}: {said}");
            let named = said.contains("byUrl") || said.contains("collections.later");
            assert!(named, "{js} {page}: {said}");
            for name in ["o.txt", "o0.txt", "o1.txt"] {
                assert!(!site.join(name).exists(), "{js} {page}: {said}");
            }
        }
    }
}

/// A property a callback sets on its items (`p.year`) is on the live page everywhere it is held.
/// The expected output is real 11ty 3.1.8's (corpus probe `1165-own`).
#[test]
fn js_collection_properties_it_sets_on_its_items_are_read_back() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = (c) => {
  c.addCollection("dated", (api) => {
    const list = api.getFilteredByTag("post");
    for (const p of list) p.label = "L" + p.fileSlug;
    return list;
  });
  c.addCollection("sorted", (api) =>
    api.getFilteredByGlob("src/p/*.md").sort((a, b) => {
      a.year = a.date.getUTCFullYear();
      b.year = b.date.getUTCFullYear();
      return b.date - a.date;
    }));
  c.addCollection("later", (api) =>
    api.getFilteredByTag("post").map((p) => `${p.label}/${p.year}`));
  c.addCollection("again", (api) => {
    const list = api.getFilteredByTag("post");
    for (const p of list) {
      p.label += "!";
      p.meta = { slug: p.fileSlug, tags: ["x", p.year] };
    }
    return list;
  });
  return { dir: { input: "src" } };
};
"#;
    let (t, o) = build_with(
        &[
            ("package.json", r#"{"type":"commonjs"}"#),
            ("eleventy.config.js", config),
            (
                "src/p/one.md",
                "---\ntags: post\ndate: 2020-03-01\nlabel: own\n---\n{{ label }}\n",
            ),
            (
                "src/p/two.md",
                "---\ntags: post\ndate: 2021-03-01\n---\ntwo\n",
            ),
            (
                "src/a.njk",
                "{% for p in collections.dated %}{{ p.label }} {% endfor %}|{% for p in collections.sorted %}{{ p.year }} {% endfor %}|{% for p in collections.post %}{{ p.label }} {{ p.year }} {{ p.meta.slug }} {{ p.meta.tags | join(\",\") }} {{ p.data.label }};{% endfor %}|{% for p in collections.all %}{{ p.year }},{% endfor %}|{{ collections.later | join(\" \") }}\n",
            ),
            (
                "src/b.liquid",
                "{% for p in collections.again %}{{ p.label }} {{ p.year }} {{ p.meta.slug }};{% endfor %}\n",
            ),
            (
                "src/pg.njk",
                "---\npagination:\n  data: collections.dated\n  size: 1\n  alias: it\npermalink: /pg/{{ it.fileSlug }}.txt\n---\n{{ it.label }} {{ it.year }}\n",
            ),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    let read = |p: &str| fs::read_to_string(t.path().join("_site").join(p)).unwrap();
    assert_eq!(
        read("a/index.html"),
        "Lone! Ltwo! |2021 2020 |Lone! 2020 one x,2020 own;Ltwo! 2021 two x,2021 ;|2020,2021,,,,|Lone/2020 Ltwo/2021\n"
    );
    assert_eq!(read("b/index.html"), "Lone! 2020 one;Ltwo! 2021 two;\n");
    assert_eq!(read("pg/one.txt"), "Lone! 2020\n");
    assert_eq!(read("pg/two.txt"), "Ltwo! 2021\n");
    assert_eq!(read("p/one/index.html"), "<p>own</p>\n");
}

/// A value a callback wrote stays the callback's own object: what a later callback does to it is
/// on the page too.
#[test]
fn js_collection_changing_a_value_it_wrote_reaches_the_page() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = (c) => {
  const list = [];
  c.addCollection("a", (col) => col.getFilteredByGlob("src/posts/*.md").map((p) => { p.data.names = list; return p; }));
  c.addCollection("b", (col) => { list.push("later"); return []; });
  return { dir: { input: "src" } };
};
"#;
    let (t, o) = build_with(
        &[
            ("eleventy.config.js", config),
            (
                "src/posts/a.md",
                "---\npermalink: /a.txt\n---\n{{ names | join: ',' }}",
            ),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/a.txt")).unwrap(),
        "<p>later</p>\n"
    );
}

/// Collections whose callback links its items to each other (the prev and next idiom), on a site
/// whose add order isn't known. Corpus probe `item-links`, the same output from 11ty 3.1.8 and 2.0.1.
const LINKED: &[(&str, &str)] = &[
    (
        "eleventy.config.js",
        r#"module.exports = function (c) {
  let memo;
  const title = (p) => (p ? p.data.title : "-");
  c.addCollection("zero", (col) => (memo = col.getFilteredByGlob("src/snippets/*")));
  c.addCollection("snips", (col) => {
    const post = col.getFilteredByGlob("src/snippets/*");
    for (let i = 0; i < post.length; i++) {
      post[i].data["prevPost"] = post[i - 1];
      post[i].data["nextPost"] = post[i + 1];
    }
    return post.reverse();
  });
  c.addCollection("later", () => memo.map((p) => `${title(p.data.prevPost)}<${title(p)}>${title(p.data.nextPost)}`));
  c.addCollection("near", () => {
    memo.forEach((p) => { p.data.near = { list: [memo[0], p], n: memo.length }; });
    return memo;
  });
  return { dir: { input: "src" } };
};
"#,
    ),
    (
        "src/_includes/post.njk",
        r#"{{ content | safe }}[{{ prevPost.data.title }}|{{ prevPost.url }}|{{ nextPost.data.title }}|{{ nextPost.url }}|{{ near.list[0].data.title }}{{ near.list[1].data.title }}{{ near.n }}]
"#,
    ),
    (
        "src/snippets/one.njk",
        r#"---
title: One
date: 2024-01-01
layout: post.njk
---
prev={{ prevPost.data.title }} next={{ nextPost.data.title }} back={{ nextPost.data.prevPost.data.title }} far={{ nextPost.data.nextPost.data.title }}
"#,
    ),
    (
        "src/snippets/two.liquid",
        r#"---
title: Two
date: 2024-01-02
layout: post.njk
---
prev={{ prevPost.data.title }} next={{ nextPost.data.title }}{% if prevPost %} has{% endif %}
"#,
    ),
    (
        "src/snippets/three.md",
        r#"---
title: Three
date: 2024-01-03
layout: post.njk
---
prev={{ prevPost.data.title }} next={{ nextPost.data.title }}{% if nextPost %} has{% endif %}
"#,
    ),
    (
        "src/index.njk",
        r#"---
date: 2024-02-01
---
{% for s in collections.snips %}{{ s.data.title }}:{{ s.data.prevPost.data.title }}:{{ s.data.nextPost.url }}|{% endfor %}
{% for s in collections.zero %}{{ s.data.prevPost.data.title }},{% endfor %}
{% for s in collections.all %}{{ s.data.nextPost.data.title }},{% endfor %}
{{ collections.later | join("/") | safe }}
"#,
    ),
    (
        "src/paged.njk",
        r#"---
date: 2024-02-02
pagination:
  data: collections.snips
  size: 1
  alias: post
permalink: /p/{{ post.fileSlug }}.txt
---
{{ post.data.title }} {{ post.data.prevPost.data.title }} {{ post.data.nextPost.data.title }}
"#,
    ),
    (
        "src/t.11ty.js",
        r#"module.exports = class {
  data() { return { permalink: "/t.txt", date: "2024-02-03" }; }
  render({ collections }) {
    return collections.snips.map((s) => `${s.data.title} ${s.data.prevPost?.data.title} ${s.data.nextPost?.data.prevPost.data.title}`).join("\n");
  }
};
"#,
    ),
];

#[test]
fn js_collection_linking_its_items_builds_as_in_11ty() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(LINKED, &[]);
    assert!(o.status.success(), "{}", text(&o));
    for (page, want) in [
        (
            "index.html",
            "Three:Two:|Two:One:/snippets/three/|One::/snippets/two/|
,One,Two,
Two,Three,,,,,
-<One>Two/One<Two>Three/Two<Three>-
",
        ),
        ("p/one.txt", "One  Two\n"),
        ("p/two.txt", "Two One Three\n"),
        ("p/three.txt", "Three Two \n"),
        (
            "snippets/one/index.html",
            "prev= next=Two back=One far=Three\n[||Two|/snippets/two/|OneOne3]\n",
        ),
        (
            "snippets/two/index.html",
            "prev=One next=Three has\n[One|/snippets/one/|Three|/snippets/three/|OneTwo3]\n",
        ),
        (
            "snippets/three/index.html",
            "<p>prev=Two next=</p>\n[Two|/snippets/two/|||OneThree3]\n",
        ),
        (
            "t.txt",
            "Three Two undefined\nTwo One Two\nOne undefined One",
        ),
    ] {
        let got = fs::read_to_string(t.path().join("_site").join(page)).unwrap();
        assert_eq!(got, want, "{page}");
    }
}

/// Every way a page is reached gives the same object: through a link, a list of links, the
/// collection, the page's own data. Corpus probe `item-links-edges`, the same output from 11ty
/// 3.1.8 and 2.0.1.
const LINKED_IDENTITY: &[(&str, &str)] = &[
    (
        "eleventy.config.js",
        r#"module.exports = function (c) {
  c.addCollection("before", (col) => {
    const l = col.getFilteredByGlob("src/posts/*");
    return [{ name: "x", posts: l, first: l[0] }];
  });
  c.addCollection("posts", (col) => {
    const l = col.getFilteredByGlob("src/posts/*");
    l.forEach((p, i) => {
      p.data.prevPost = l[i - 1] ?? null;
      p.data.nextPost = l[i + 1];
      p.data.nav = { prev: l[i - 1], next: l[i + 1] };
      p.data.siblings = l;
      p.data.self = p;
    });
    return l;
  });
  c.addCollection("nexts", (col) => col.getFilteredByGlob("src/posts/*").map((p) => p.data.nextPost).filter(Boolean));
  c.addCollection("pairs", (col) => col.getFilteredByGlob("src/posts/*").map((p) => ({ p, next: p.data.nextPost })));
  c.addCollection("datas", (col) => col.getFilteredByGlob("src/posts/*").map((p) => p.data));
  c.addFilter("at", (list, item) => list.indexOf(item));
  c.addFilter("same", (a, b) => a === b);
  c.addFilter("uniq", (list) => new Set(list).size);
  c.addFilter("keys", (o) => Object.keys(o).filter((k) => /Post|nav|sib|self|title/.test(k)).join());
  c.addShortcode("nexttitle", function () { return this.ctx ? String(this.ctx.nextPost && this.ctx.nextPost.data.title) : "noctx"; });
  return { dir: { input: "src" } };
};
"#,
    ),
    (
        "src/_includes/l.njk",
        r#"{{ content | safe }}<{{ prevPost.url }}|{{ nextPost.data.title }}|{{ siblings.length }}|{{ self.data.title }}|{{ collections.posts | at(nextPost) }}|{{ siblings | at(self) }}>
"#,
    ),
    (
        "src/all.njk",
        r#"---
permalink: /all.txt
---
{% for s in collections.all %}{% if s.data.nextPost %}{{ s.data.title }}{{ s.data.nextPost.data.title }}{{ s.data.nextPost.data.page.url }}{% endif %}{% endfor %}{{ collections.t[0].data.prevPost.data.title }}
"#,
    ),
    (
        "src/before.njk",
        r#"---
permalink: /before.txt
---
{% for b in collections.before %}{{ b.first.data.nextPost.data.title }}{% for p in b.posts %}{{ p.data.prevPost.data.title }},{% endfor %}{{ b.posts | at(b.first) }}{% endfor %}
"#,
    ),
    (
        "src/content.njk",
        r#"---
permalink: /content.txt
---
{% for s in collections.posts %}{{ s.data.title }}:{{ s.data.nextPost.templateContent | safe }}|{% endfor %}
"#,
    ),
    (
        "src/content2.njk",
        r#"---
permalink: /content2.txt
---
{% for s in collections.posts %}{{ s.data.prevPost.data.prevPost.templateContent | safe }}|{% endfor %}
"#,
    ),
    (
        "src/datas.njk",
        r#"---
permalink: /datas.txt
---
{% for d in collections.datas %}{{ d.title }}{{ d.nextPost.data.title }}{{ d.siblings.length }},{% endfor %}
"#,
    ),
    (
        "src/deep.njk",
        r#"---
permalink: /deep.txt
---
{% set s = collections.posts[0] %}{{ s.data.nextPost.data.nextPost.data.nextPost.data.title }}{{ s.data.siblings[1].data.siblings[2].data.siblings[3].data.title }}
"#,
    ),
    (
        "src/deepkeys.njk",
        r#"---
permalink: /deepkeys.txt
---
{% set s = collections.posts[0] %}{{ s.data.nextPost.data.prevPost.data.nextPost.data | keys }}/{{ s.data.nextPost.data.prevPost.data.nextPost.data.prevPost.data | keys }}
"#,
    ),
    (
        "src/ident.njk",
        r#"---
permalink: /ident.txt
---
{% for s in collections.posts %}{{ collections.posts | at(s.data.nextPost) }},{{ s | same(s.data.self) }},{{ s.data.siblings | at(s) }},{{ s.data.nextPost.data.prevPost | same(s) }};{% endfor %}
"#,
    ),
    (
        "src/identeq.njk",
        r#"---
permalink: /identeq.txt
---
{% for s in collections.posts %}{% for q in collections.posts %}{{ "=" if q == s.data.nextPost else "." }}{{ "=" if q === s.data.self else "." }}{% endfor %};{% endfor %}
"#,
    ),
    (
        "src/identin.njk",
        r#"---
permalink: /identin.txt
---
{% for s in collections.posts %}{{ "in" if s.data.nextPost in collections.posts else "out" }}{% endfor %}
"#,
    ),
    (
        "src/js.11ty.js",
        r#"module.exports = { data: { permalink: "/js.txt" }, render({ collections: { posts, nexts } }) {
  return posts.map((p) => [posts.indexOf(p.data.nextPost), p.data.self === p, p.data.nextPost?.data.prevPost === p, nexts.includes(p), "nav" in p.data, p.data.siblings.map((s) => posts.indexOf(s)).join("")].join()).join("\n");
} };
"#,
    ),
    (
        "src/keys.njk",
        r#"---
permalink: /keys.txt
---
{% for s in collections.posts %}{{ s.data | keys }};{% if s.data.nextPost %}{{ s.data.nextPost.data | keys }}{% endif %}|{% endfor %}
"#,
    ),
    (
        "src/nexts.njk",
        r#"---
permalink: /nexts.txt
---
{% for p in collections.nexts %}{{ p.data.title }}{{ p.data.prevPost.data.title }}{{ collections.posts | at(p) }},{% endfor %}
"#,
    ),
    (
        "src/pairs.njk",
        r#"---
permalink: /pairs.txt
---
{% for x in collections.pairs %}{{ x.p.data.title }}{{ x.next.data.title }}{{ x.p.data.nextPost | same(x.next) }},{% endfor %}
"#,
    ),
    (
        "src/posts/a.md",
        r#"---
title: A
date: 2024-01-01
layout: l.njk
eleventyComputed:
  c: "{{ nextPost.data.title }}x"
---
A next={{ nextPost.data.title }} c={{ c }} nav={{ nav.next.url }} {% for s in siblings %}{{ s.data.title }}{% endfor %}
"#,
    ),
    (
        "src/posts/b.njk",
        r#"---
title: B
date: 2024-01-02
layout: l.njk
---
B {{ siblings | at(nextPost) }} {{ nextPost.data.prevPost | same(self) }} {% nexttitle %} {% if nav.prev %}P{% endif %}
"#,
    ),
    (
        "src/posts/c.liquid",
        r#"---
title: C
date: 2024-01-03
layout: l.njk
permalink: false
---
C {{ prevPost.data.title }}
"#,
    ),
    (
        "src/posts/d.md",
        r#"---
title: D
date: 2024-01-04
layout: l.njk
tags: [t]
---
D prev={{ prevPost.data.title }}{{ prevPost.url }} {{ nextPost.data.title }}.
"#,
    ),
    (
        "src/uniq.njk",
        r#"---
permalink: /uniq.txt
---
{{ collections.nexts.concat(collections.posts) | uniq }}
"#,
    ),
];

#[test]
fn js_collection_linked_items_are_the_items_of_the_collection() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(LINKED_IDENTITY, &[]);
    assert!(o.status.success(), "{}", text(&o));
    for (page, want) in [
        (
            "all.txt",
            r#"AB/posts/b/BCfalseCD/posts/d/C
"#,
        ),
        (
            "before.txt",
            r#"B,A,B,C,0
"#,
        ),
        (
            "content.txt",
            r#"A:B 2 true C P
|B:C B
|C:<p>D prev=Cfalse .</p>
|D:|
"#,
        ),
        (
            "content2.txt",
            r#"||<p>A next=B c=x nav=/posts/b/ ABCD</p>
|B 2 true C P
|
"#,
        ),
        (
            "datas.txt",
            r#"AB4,BC4,CD4,D4,
"#,
        ),
        (
            "deep.txt", r#"DD
"#,
        ),
        (
            "deepkeys.txt",
            r#"title,prevPost,nextPost,nav,siblings,self/title,prevPost,nextPost,nav,siblings,self
"#,
        ),
        (
            "ident.txt",
            r#"1,true,0,true;2,true,1,true;3,true,2,true;-1,true,3,false;
"#,
        ),
        (
            "identeq.txt",
            r#".==.....;...==...;.....==.;.......=;
"#,
        ),
        (
            "identin.txt",
            r#"inininout
"#,
        ),
        (
            "js.txt",
            r#"1,true,true,false,true,0123
2,true,true,true,true,0123
3,true,true,true,true,0123
-1,true,false,true,true,0123"#,
        ),
        (
            "keys.txt",
            r#"title,prevPost,nextPost,nav,siblings,self;title,prevPost,nextPost,nav,siblings,self|title,prevPost,nextPost,nav,siblings,self;title,prevPost,nextPost,nav,siblings,self|title,prevPost,nextPost,nav,siblings,self;title,prevPost,nextPost,nav,siblings,self|title,prevPost,nextPost,nav,siblings,self;|
"#,
        ),
        (
            "nexts.txt",
            r#"BA1,CB2,DC3,
"#,
        ),
        (
            "pairs.txt",
            r#"ABtrue,BCtrue,CDtrue,Dtrue,
"#,
        ),
        (
            "posts/a/index.html",
            r#"<p>A next=B c=x nav=/posts/b/ ABCD</p>
<|B|4|A|1|0>
"#,
        ),
        (
            "posts/b/index.html",
            r#"B 2 true C P
</posts/a/|C|4|B|2|1>
"#,
        ),
        (
            "posts/d/index.html",
            r#"<p>D prev=Cfalse .</p>
<false||4|D|-1|3>
"#,
        ),
        (
            "uniq.txt", r#"4
"#,
        ),
    ] {
        let got = fs::read_to_string(t.path().join("_site").join(page)).unwrap();
        assert_eq!(got, want, "{page}");
    }
}

/// A list with the related pages first, then the rest: a `Set` and `includes` see that a linked
/// page is the one in the collection.
#[test]
fn js_related_items_first_then_the_rest_lists_each_once() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (c) {
  c.addCollection("posts", (col) => {
    const l = col.getFilteredByGlob("src/p/*.md");
    l.forEach((p) => { p.data.related = l.filter((q) => q !== p); });
    return l;
  });
  c.addFilter("rest", (posts, related) => posts.filter((p) => !related.includes(p)));
  return { dir: { input: "src" } };
};
"#;
    let (t, o) = build_with(
        &[
            ("eleventy.config.js", config),
            POST_A,
            POST_B,
            ("src/p/c.md", "---\ndate: 2022-01-01\ntitle: C\n---\nc\n"),
            (
                "src/x.11ty.js",
                "module.exports = { data: { permalink: '/x.txt' }, render: ({ collections: { posts } }) => [...new Set([...posts[0].data.related, ...posts])].map((p) => p.data.title).join() };\n",
            ),
            (
                "src/index.njk",
                "{% for p in collections.posts | rest(collections.posts[0].data.related) %}{{ p.data.title }}{% endfor %}",
            ),
            (
                "src/l.liquid",
                "{% assign a = collections.posts[0] %}{% assign b = collections.posts[1] %}{% if a.data.related[0] == b %}same{% endif %}{% if a.data.related contains b %} in{% endif %}{% assign u = a.data.related | concat: collections.posts | uniq %} {{ u.size }}",
            ),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    for (page, want) in [
        ("x.txt", "B,C,A"),
        ("index.html", "A"),
        ("l/index.html", "same in 3"),
    ] {
        let got = fs::read_to_string(t.path().join("_site").join(page)).unwrap();
        assert_eq!(got, want, "{page}");
    }
}

/// A page that paginates linked items holds them in its own data, and a page whose data is only
/// complete after the collections (a computed key that reads them) is linked to: each is still one
/// object however it is reached, with its content.
#[test]
fn js_collection_links_to_paged_and_late_items_keep_their_identity() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (c) {
  c.addCollection("posts", (col) => {
    const l = col.getFilteredByGlob("src/p/*.md");
    l.forEach((p, i) => { p.data.nextPost = l[i + 1]; });
    return l;
  });
  c.addCollection("again", (col) => {
    const l = col.getFilteredByGlob("src/p/*.md");
    l.forEach((p, i) => { p.data.prevPost = l[i - 1]; });
    return l;
  });
  c.addFilter("at", (list, item) => list.indexOf(item));
  return { dir: { input: "src" } };
};
"#;
    let (t, o) = build_with(
        &[
            ("eleventy.config.js", config),
            (
                "src/p/p.11tydata.js",
                "module.exports = { eleventyComputed: { count: (data) => data.collections.posts.length } };\n",
            ),
            POST_A,
            POST_B,
            (
                "src/paged.njk",
                "---\npagination:\n  data: collections.posts\n  size: 1\n  alias: post\n  addAllPagesToCollections: true\ntags: paged\npermalink: /g/{{ post.fileSlug }}.txt\n---\n{{ collections.posts | at(post) }}{{ collections.posts | at(post.data.nextPost) }}{{ 'same' if post == collections.posts[pagination.pageNumber] }}",
            ),
            (
                "src/index.njk",
                "{% for g in collections.paged %}{{ collections.posts | at(g.data.post) }}{{ g.templateContent | safe }};{% endfor %}{% for p in collections.posts %}{{ p.data.count }}{{ collections.posts | at(p.data.nextPost) }}{{ collections.again | at(p.data.prevPost) }}{{ p.data.nextPost.data.count }}{{ 'same' if p.data.nextPost.data.prevPost == p }};{% endfor %}",
            ),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "001same;11-1same;21-12same;2-10;"
    );
}

/// Items (and a list) that a config's functions keep from a collection callback, on pages whose
/// data is only complete after the collections. Corpus probe `item-memo-rich`, the same output
/// from 11ty 3.1.8 and 2.0.1.
const KEPT_ITEMS: &[(&str, &str)] = &[
    (
        "eleventy.config.js",
        r#"let memo;
let siblings;
const byTitle = new Map();
module.exports = function (c) {
  c.addCollection("posts", (col) => {
    memo = col.getFilteredByGlob("src/p/*.md");
    siblings = [...memo];
    memo.forEach((p, i) => {
      p.data.nextPost = memo[i + 1];
      p.data.n = i;
      p.data.siblings = siblings;
      p.data.info = { place: [i, memo[0]] };
      byTitle.set(p.data.title, p);
    });
    return memo;
  });
  c.addCollection("later", (col) => {
    siblings.reverse();
    return col.getFilteredByGlob("src/p/*.md").map((p) => `${p.data.siblings[0].data.title}${p.data.nextPost ? memo.indexOf(p.data.nextPost) : "-"}`);
  });
  c.addFilter("known", (p) => (memo ? memo.indexOf(p) : "none"));
  c.addFilter("kept", (p) => (memo ? memo[p.data.n] === p && memo[p.data.n].data === p.data && byTitle.get(p.data.title) === p : "none"));
  c.addFilter("mine", (title) => byTitle.get(title));
  c.addFilter("nexts", (list) => list.map((p) => memo[memo.indexOf(p) + 1]).filter(Boolean));
  c.addFilter("late", (i) => memo[i].data.count);
  c.addFilter("sibs", (p) => p.data.siblings.map((s) => memo.indexOf(s)).join(""));
  c.addShortcode("where", function () { return memo.findIndex((p) => p.url === this.page.url); });
  return { dir: { input: "src" } };
};
"#,
    ),
    (
        "src/_includes/l.njk",
        r#"{{ content | safe }}<{{ nextPost | known }}|{{ self | known }}|{{ info.place[1] | known }}|{{ siblings[0] | known }}>
"#,
    ),
    (
        "src/p/p.11tydata.js",
        r#"module.exports = { eleventyComputed: { count: (data) => `c${data.collections.posts.length}${data.title}` } };
"#,
    ),
    (
        "src/p/a.md",
        r#"---
title: A
date: 2024-01-01
layout: l.njk
---
A {{ count }} {% where %}
"#,
    ),
    (
        "src/p/b.md",
        r#"---
title: B
date: 2024-01-02
layout: l.njk
---
B {{ count }} {% where %}
"#,
    ),
    (
        "src/p/c.md",
        r#"---
title: C
date: 2024-01-03
layout: l.njk
---
C {{ count }} {% where %}
"#,
    ),
    (
        "src/index.njk",
        r#"---
permalink: /index.txt
---
{% for p in collections.posts %}{{ p | known }}{{ p | kept }}{{ p.data.nextPost | known }}{{ p | sibs }}{{ p.data.info.place[1] | known }},{% endfor %}
{% for p in collections.all %}{{ p | known }},{% endfor %}
{% for p in collections.posts %}{% set q = p.data.title | mine %}{{ q.data.n }}{{ q.data.count }}{{ q.data.nextPost.url }}{{ "same" if q == p else "other" }},{% endfor %}
{% for p in collections.posts | nexts %}{{ p.data.n }}{{ p in collections.posts }}{{ p.templateContent | safe | length > 0 }},{% endfor %}
{{ 0 | late }}{{ 2 | late }}
{{ collections.later | join(",") }}
"#,
    ),
    (
        "src/js.11ty.js",
        r#"module.exports = { data: { permalink: "/js.txt" }, render({ collections: { posts } }) {
  return posts.map((p) => [this.known(p), this.kept(p), posts.indexOf(this.mine(p.data.title)), this.mine(p.data.title) === p].join()).join("\n");
} };
"#,
    ),
    (
        "src/paged.njk",
        r#"---
pagination:
  data: collections.posts
  size: 1
  alias: post
permalink: /g/{{ post.fileSlug }}.txt
---
{{ post | known }}{{ pagination.items[0] | known }}{{ post.data.nextPost | known }}
"#,
    ),
];

/// In 11ty an item is the live page: one a function kept from a collection callback is the one a
/// page hands it later, with all that was written onto it and computed since.
#[test]
fn js_collection_items_a_function_keeps_are_the_ones_pages_have() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(KEPT_ITEMS, &[]);
    assert!(o.status.success(), "{}", text(&o));
    for (page, want) in [
        (
            "index.txt",
            r#"0true12100,1true22100,2true-12100,
0,1,2,-1,-1,-1,
0c3A/p/b/same,1c3B/p/c/same,2c3Csame,
1truetrue,2truetrue,
c3Ac3C
C1,C2,C-
"#,
        ),
        (
            "js.txt",
            r#"0,true,0,true
1,true,1,true
2,true,2,true"#,
        ),
        (
            "g/a.txt", r#"001
"#,
        ),
        (
            "g/b.txt", r#"112
"#,
        ),
        (
            "g/c.txt", r#"22-1
"#,
        ),
        (
            "p/a/index.html",
            r#"<p>A c3A</p>
<1|-1|0|2>
"#,
        ),
        (
            "p/b/index.html",
            r#"<p>B c3B 1</p>
<2|-1|0|2>
"#,
        ),
        (
            "p/c/index.html",
            r#"<p>C c3C 2</p>
<-1|-1|0|2>
"#,
        ),
    ] {
        let got = fs::read_to_string(t.path().join("_site").join(page)).unwrap();
        assert_eq!(got, want, "{page}");
    }
}

/// The same for a callback that writes links, and one that writes a plain value. Corpus probes
/// `item-links-memo` and `item-values-memo` (11ty 3.1.8).
#[test]
fn js_collection_items_kept_with_one_written_key_are_the_ones_pages_have() {
    if !has_node() {
        return;
    }
    for write in ["p.data.nextPost = memo[i + 1];", "p.data.n = i;"] {
        let config = format!(
            r#"let memo;
module.exports = (c) => {{
  c.addCollection("posts", (col) => {{ memo = col.getFilteredByGlob("src/p/*.md"); memo.forEach((p, i) => {{ {write} }}); return memo; }});
  c.addFilter("known", (p) => String(memo ? memo.indexOf(p) : "none"));
  return {{ dir: {{ input: "src" }} }};
}};
"#
        );
        let (t, o) = build_with(
            &[
                ("eleventy.config.js", &config),
                POST_A,
                POST_B,
                (
                    "src/index.njk",
                    "{% for p in collections.posts %}{{ p | known }},{% endfor %}",
                ),
            ],
            &[],
        );
        assert!(o.status.success(), "{write}: {}", text(&o));
        assert_eq!(
            fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
            "0,1,",
            "{write}"
        );
    }
}

/// Nothing is written onto the items here, but their data is completed after the callback ran, by a
/// computed key that adds to it (B) or replaces the page's own (A). In strict code, whose items are
/// frozen, and in sloppy code.
#[test]
fn js_collection_items_kept_until_their_data_is_complete_are_the_ones_pages_have() {
    if !has_node() {
        return;
    }
    for strict in ["", "\"use strict\";\n"] {
        let config = format!(
            r#"{strict}let memo;
module.exports = (c) => {{
  c.addCollection("posts", (col) => {{ memo = col.getFilteredByGlob("src/p/*.md"); return memo.filter((p) => p.data.title); }});
  c.addFilter("known", (p) => String(memo ? memo.indexOf(p) + memo[memo.indexOf(p)].data.count : "none"));
  return {{ dir: {{ input: "src" }} }};
}};
"#
        );
        let data = format!(
            "{strict}module.exports = {{ eleventyComputed: {{ count: (d) => `c${{d.collections.posts.length}}` }} }};\n"
        );
        let (t, o) = build_with(
            &[
                ("eleventy.config.js", &config),
                ("src/p/p.11tydata.js", &data),
                (
                    "src/p/a.md",
                    "---\ndate: 2024-01-01\ntitle: A\ncount: 9\nlast: z\n---\na\n",
                ),
                ("src/p/b.md", "---\ndate: 2024-01-02\ntitle: B\n---\nb\n"),
                (
                    "src/index.njk",
                    "{% for p in collections.posts %}{{ p | known }},{% endfor %}",
                ),
            ],
            &[],
        );
        assert!(o.status.success(), "{strict}: {}", text(&o));
        assert_eq!(
            fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
            "0c2,1c2,",
            "{strict}"
        );
    }
}

/// A list a callback wrote onto its items stays the callback's own, also when a page paginates the
/// collection before a later callback sorts it.
#[test]
fn js_collection_changing_a_list_it_wrote_after_a_page_paginates_reaches_the_pages() {
    if !has_node() {
        return;
    }
    let config = r#"let list;
module.exports = (c) => {
  c.addCollection("posts", (col) => { const l = col.getFilteredByGlob("src/p/*.md"); list = [...l]; l.forEach((p) => { p.data.siblings = list; }); return l; });
  c.addCollection("later", () => { list.reverse(); return []; });
  c.addFilter("first", (p) => p.data.siblings[0].data.title);
  return { dir: { input: "src" } };
};
"#;
    let (t, o) = build_with(
        &[
            ("eleventy.config.js", config),
            ("src/p/a.md", "---\ndate: 2024-01-01\ntitle: A\n---\na\n"),
            ("src/p/b.md", "---\ndate: 2024-01-02\ntitle: B\n---\nb\n"),
            (
                "src/paged.njk",
                "---\npagination:\n  data: collections.posts\n  size: 1\npermalink: /g/{{ pagination.pageNumber }}.txt\n---\nx",
            ),
            (
                "src/index.njk",
                "{% for s in collections.posts[0].data.siblings %}{{ s.data.title }}{% endfor %}{{ collections.posts[0] | first }}",
            ),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "BAB"
    );
}

const LINKING_CONFIG: &str = r#"module.exports = function (c) {
  c.addCollection("snips", (col) => {
    const post = col.getFilteredByGlob("src/snippets/*.njk");
    for (let i = 0; i < post.length; i++) {
      post[i].data["prevPost"] = post[i - 1];
      post[i].data["nextPost"] = post[i + 1];
    }
    return post.reverse();
  });
  c.addFilter("linked", (list, title) => list.filter((p) => p.data.nextPost?.data.title === title));
  return { dir: { input: "src" } };
};
"#;
const SNIP_ONE: &str = "---\ntitle: One\ndate: 2024-01-01\n---\n";
const SNIP_TWO: &str = "---\ntitle: Two\ndate: 2024-01-02\n---\nok";

/// The links go on for ever, as in 11ty.
#[test]
fn js_collection_links_are_followed_however_deep() {
    if !has_node() {
        return;
    }
    let hops = "nextPost.data.prevPost.data.".repeat(20);
    let (t, o) = build_with(
        &[
            ("eleventy.config.js", LINKING_CONFIG),
            (
                "src/snippets/one.njk",
                &format!("{SNIP_ONE}{{{{ {hops}title }}}}{{% if {hops}prevPost %}}x{{% endif %}}"),
            ),
            ("src/snippets/two.njk", SNIP_TWO),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/snippets/one/index.html")).unwrap(),
        "One"
    );
}

/// A filter that is given linked items and gives some of them back, on a site whose add order isn't
/// known: the items cross to Node and back as the pages they are.
#[test]
fn js_filter_returns_linked_collection_items() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            ("eleventy.config.js", LINKING_CONFIG),
            ("src/snippets/one.njk", &format!("{SNIP_ONE}first")),
            ("src/snippets/two.njk", SNIP_TWO),
            (
                "src/x.11ty.js",
                "module.exports = { data: { permalink: '/x.txt' }, render: () => 'x' };\n",
            ),
            (
                "src/index.njk",
                r#"{% for p in collections.snips | linked("Two") %}{{ p.url }} {{ p.templateContent }} {{ p.data.nextPost.url }}{% endfor %}"#,
            ),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "/snippets/one/ first /snippets/two/"
    );
}

/// A write of a key whose own value Brrrty doesn't have yet is refused each time, also when an
/// earlier callback wrote the same value.
#[test]
fn js_collection_repeating_a_refused_write_is_refused_again() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (c) {
  for (const name of ["one", "two"]) c.addCollection(name, (col) => col.getFilteredByGlob("src/p/*.md").map((p) => { p.data.count = 7; return p; }));
  return { dir: { input: "src" } };
};
"#;
    let (t, o) = build_with(
        &[
            ("eleventy.config.js", config),
            (
                "src/p/p.11tydata.js",
                "module.exports = { eleventyComputed: { count: (data) => data.collections.all.length } };\n",
            ),
            POST_A,
            ("src/index.njk", "{{ collections.two.length }}"),
        ],
        &[],
    );
    let out = text(&o);
    assert!(!o.status.success(), "{out}");
    assert!(out.contains("collection `two` failed"), "{out}");
    assert!(!t.path().join("_site/index.html").exists(), "{out}");
}

const UNKNOWN_ORDER_PAGE: (&str, &str) = (
    "src/t.11ty.js",
    "module.exports = { data: { permalink: \"t/\" }, render() { return \"t\"; } };\n",
);
const POST_A: (&str, &str) = ("src/p/a.md", "---\ndate: 2020-01-01\ntitle: A\n---\na\n");
const POST_B: (&str, &str) = ("src/p/b.md", "---\ndate: 2021-01-01\ntitle: B\n---\nb\n");

/// Every callback has the same item: a list kept from an earlier callback sees what a later one
/// writes, and a write through such a list reaches the pages, also where the add order isn't known.
#[test]
fn js_collection_items_are_one_object_for_every_callback() {
    if !has_node() {
        return;
    }
    let config = r#"let memo;
module.exports = function (c) {
  c.addCollection("zero", (col) => (memo = col.getFilteredByGlob("src/p/*.md")));
  c.addCollection("first", (col) => {
    const all = col.getFilteredByGlob("src/p/*.md");
    all.forEach((p, i) => { p.data.prev = all[i - 1]; });
    return all;
  });
  c.addCollection("flagged", () => { memo.forEach((p) => { p.data.flag = "F" + p.data.title; }); return memo; });
  c.addCollection("later", () => memo.map((p) => p.data.prev?.data.flag ?? "-").join("/"));
  return { dir: { input: "src" } };
};
"#;
    let (t, o) = build_with(
        &[
            ("eleventy.config.js", config),
            UNKNOWN_ORDER_PAGE,
            POST_A,
            POST_B,
            (
                "src/index.njk",
                "{% for s in collections.zero %}{{ s.data.title }}={{ s.data.prev.data.title }}{{ s.data.prev.data.flag }}{{ s.data.flag }},{% endfor %}[{{ collections.later | safe }}]",
            ),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "A=FA,B=AFAFB,[-/FA]"
    );
}

/// A callback that asks for the unknown add order and writes onto its items is refused, whatever
/// it does with the error, and so is a later collection that reads what it wrote, and no other.
#[test]
fn js_collection_writes_in_an_unknown_add_order_are_refused() {
    if !has_node() {
        return;
    }
    for write in [
        "all.forEach((p) => { p.data.first = all[0].data.title; });",
        "all.forEach((p) => { p.data.first = p.data.first ?? all[0].data.title; });",
        "all.forEach((p, i) => { p.data.first = all[i - 1]; });",
        "try { all[0].data.first = 'x'; } catch {}",
        "try { all[0].outputPath = './_site/x.html'; } catch {}",
    ] {
        let config = format!(
            r#"module.exports = function (c) {{
  c.addCollection("first", (col) => {{
    const all = col.getAll().filter((p) => p.data.title);
    {write}
    return all.sort((a, b) => a.date - b.date);
  }});
  c.addCollection("later", (col) => col.getFilteredByGlob("src/p/*.md").map((p) => p.data.first ?? "-").join("/"));
  c.addCollection("titles", (col) => col.getFilteredByGlob("src/p/*.md").map((p) => p.data.title).join("/"));
  return {{ dir: {{ input: "src" }} }};
}};
"#
        );
        let (t, o) = build_with(
            &[
                ("eleventy.config.js", &config),
                UNKNOWN_ORDER_PAGE,
                POST_A,
                POST_B,
                (
                    "src/index.njk",
                    "{% for s in collections.first %}{{ s.data.title }}{% endfor %}",
                ),
                ("src/later.njk", "{{ collections.later }}"),
                ("src/titles.njk", "{{ collections.titles }}"),
            ],
            &[],
        );
        let out = text(&o);
        assert!(!o.status.success(), "{write}: {out}");
        assert!(
            out.contains("onto the pages it is given") && out.contains("getFilteredByGlob()"),
            "{write}: {out}"
        );
        assert!(!t.path().join("_site/index.html").exists(), "{out}");
        let read = |page: &str| fs::read_to_string(t.path().join("_site").join(page)).ok();
        // 11ty's items hold what was written there, which `later` would show.
        let later = (!write.contains("data.first")).then_some("-/-");
        assert_eq!(read("later/index.html").as_deref(), later, "{write}: {out}");
        assert_eq!(
            read("titles/index.html").as_deref(),
            Some("A/B"),
            "{write}: {out}"
        );
    }
}

/// A site whose only config is `brrrty.config.rhai` with `add_plugin("syntaxhighlight")`, as
/// `brrrty init` ports it, plus `files`.
fn build_ported_highlight(files: &[(&str, &str)]) -> (tempfile::TempDir, Output) {
    let mut all = vec![(
        "brrrty.config.rhai",
        "config.add_plugin(\"syntaxhighlight\");\n#{ dir: #{ input: \"src\" } }\n",
    )];
    all.extend_from_slice(files);
    let t = site(&all);
    let o = run(t.path(), "build", &[]);
    (t, o)
}

/// The installed or locked plugin version picks what the Rhai highlighter writes.
#[test]
fn a_ported_syntaxhighlight_plugin_highlights_as_the_installed_version_does() {
    for (path, json) in [
        (
            "node_modules/@11ty/eleventy-plugin-syntaxhighlight/package.json",
            r#"{ "version": "4.2.0" }"#,
        ),
        (
            "package-lock.json",
            r#"{ "packages": { "node_modules/@11ty/eleventy-plugin-syntaxhighlight": { "version": "4.2.0" } } }"#,
        ),
        (
            "package.json",
            r#"{ "devDependencies": { "@11ty/eleventy-plugin-syntaxhighlight": "^4.2.0" } }"#,
        ),
    ] {
        let (t, o) = build_ported_highlight(&[
            (path, json),
            ("src/md.md", include_str!("data/syntaxhighlight-4/md.md")),
        ]);
        assert!(o.status.success(), "{path}: {}", text(&o));
        let got = fs::read_to_string(t.path().join("_site/md/index.html")).unwrap();
        assert_eq!(
            got,
            include_str!("data/syntaxhighlight-4/md.html"),
            "{path}"
        );
    }
}

#[test]
fn a_ported_syntaxhighlight_plugin_of_a_version_brrrty_lacks_is_an_error() {
    for version in ["3.0.0", "4.0.0"] {
        let manifest = format!(r#"{{ "version": "{version}" }}"#);
        let (_t, o) = build_ported_highlight(&[
            (
                "node_modules/@11ty/eleventy-plugin-syntaxhighlight/package.json",
                manifest.as_str(),
            ),
            ("src/md.md", "```js\nvar a;\n```\n"),
        ]);
        let s = text(&o);
        assert!(!o.status.success(), "{version}: {s}");
        assert!(
            s.contains("eleventy-plugin-syntaxhighlight") && s.contains(version),
            "{version}: {s}"
        );
    }
}

/// A layout that fails because a collection it reads couldn't be built names
/// that collection, not the error the missing value caused in a filter.
#[test]
fn a_layout_reading_a_failed_collection_names_it() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        (
            "eleventy.config.js",
            r#"module.exports = function (c) {
  c.addFilter("urls", function (list) { return list.filter((e) => e.url).join(); });
  c.addCollection("broken", () => { throw new Error("boom in broken"); });
  return { dir: { input: "src" } };
};
"#,
        ),
        (
            "src/_includes/l.njk",
            "{% set name = \"broken\" %}{{ collections[name] | urls }}{{ content | safe }}",
        ),
        ("src/a.md", "---\nlayout: l.njk\n---\nhi\n"),
    ]);
    let o = run(t.path(), "build", &[]);
    let said = text(&o);
    assert!(!o.status.success(), "{said}");
    assert!(
        said.contains("reads `collections.broken`, which failed"),
        "{said}"
    );
    assert!(!said.contains("TypeError"), "{said}");
}

/// brrrty#308: `htmlTemplateEngine: "webc"` with `.webc`, `.html` and `.md` pages in a `.webc`
/// layout named by a layout alias. The expected bytes are what 11ty 3.1.8 with
/// `@11ty/eleventy-plugin-webc` 0.11.2 writes for these files (brrrty/corpus
/// `probes/webc-alias-layout`).
#[test]
fn html_template_engine_webc_with_an_aliased_webc_layout_matches_11ty() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        (
            "eleventy.config.mjs",
            "export default function (config) {\n  config.addLayoutAlias(\"default\", \"layouts/default.webc\");\n  return { dir: { input: \"src\" }, htmlTemplateEngine: \"webc\" };\n}\n",
        ),
        (
            "src/_includes/layouts/default.webc",
            "<!doctype html>\n<html lang=\"en\"><head><title>T</title></head><body><main @html=\"content\"></main></body></html>\n",
        ),
        (
            "src/page.webc",
            "---\nlayout: default\n---\n<p>Hello <b>webc</b></p>\n",
        ),
        (
            "src/index.html",
            "---\nlayout: default\nname: there\n---\n<p @text=\"name\"></p>\n<p>{{ not liquid }}</p>\n",
        ),
        (
            "src/post.md",
            "---\nlayout: default\n---\n# Markdown\n\nA paragraph.\n",
        ),
    ]);
    let o = run(t.path(), "build", &[]);
    assert!(o.status.success(), "{}", text(&o));
    for (out, body) in [
        ("index.html", "<p>there</p>\n<p>{{ not liquid }}</p>\n"),
        ("page/index.html", "<p>Hello <b>webc</b></p>\n"),
        (
            "post/index.html",
            "<h1>Markdown</h1>\n<p>A paragraph.</p>\n",
        ),
    ] {
        assert_eq!(
            fs::read_to_string(t.path().join("_site").join(out)).unwrap(),
            format!(
                "<!doctype html>\n<html lang=\"en\">\n<head><title>T</title></head><body><main>{body}</main>\n</body>\n</html>"
            ),
            "{out}"
        );
    }
}

/// 11ty's class as the installed package has it, with `write` as 1.x to 3.x spell it.
const ELEVENTY_CJS: &str = "class Eleventy {\n  async write() {\n    return this.executeBuild(\"fs\");\n  }\n}\nmodule.exports = Eleventy;\n";

/// A site with `version` of `@11ty/eleventy` installed and a config that can `wrap(body)` its
/// `Eleventy.prototype.write`, as `eleventy-plugin-tailwindcss` 0.3 does. `body` runs with 11ty's
/// instance as `this`, and `original` is 11ty's own `write`. `setup` is the config function.
fn write_wrapping_site(
    version: &str,
    body: &str,
    setup: &str,
    files: &[(&str, &str)],
) -> (tempfile::TempDir, Output) {
    let package = format!(
        "{{\"name\":\"@11ty/eleventy\",\"version\":\"{version}\",\"main\":\"src/Eleventy.js\"}}"
    );
    let config = format!(
        r#"const fs = require("fs");
const path = require("path");
const read = () => fs.promises.readFile(__filename, "utf8");
const wrap = () => {{
  const Eleventy = require("@11ty/eleventy");
  const original = Eleventy.prototype.write;
  Eleventy.prototype.write = async function () {{
    {body}
  }};
}};
module.exports = {setup};
"#
    );
    let mut all = vec![
        ("node_modules/@11ty/eleventy/package.json", package.as_str()),
        ("node_modules/@11ty/eleventy/src/Eleventy.js", ELEVENTY_CJS),
        ("eleventy.config.js", config.as_str()),
        ("src/index.md", "hi\n"),
    ];
    all.extend_from_slice(files);
    build_with(&all, &[])
}

/// Writes `note.txt` into the output folder, then builds.
const WRITE_NOTE: &str = "fs.mkdirSync(this.outputDir, { recursive: true });
    fs.writeFileSync(path.join(this.outputDir, \"note.txt\"), `${this.inputDir} ${this.outputDir} ${this.isDryRun}`);
    fs.appendFileSync(\"order.txt\", \"write\\n\");
    return original.apply(this, arguments);";

/// What 11ty does with a `write` wrapper installed from a `setImmediate`.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Late {
    Runs,
    /// 11ty has called its own `write` by then, so it writes nothing of the wrapper's.
    LeftOut,
    /// 11ty itself does one or the other from build to build, or Brrrty can't tell.
    Refused,
}

/// A wrapper installed from a `setImmediate` runs only when something 11ty awaits before `write()`
/// waits on I/O. Each row but the refused ones is what 40 builds of real 11ty all did
/// (`probes/write-wrapper-timing` in brrrty/corpus).
fn check_late_wrappers(version: &str, rows: &[(&str, Late)]) {
    if !has_node() {
        return;
    }
    let json = ("src/_data/x.json", "{\"a\":1}");
    let js = (
        "src/_data/x.js",
        "module.exports = async () => { await require(\"fs\").promises.readFile(__filename); return {}; };",
    );
    for &(case, expected) in rows {
        let (then, files): (&str, &[(&str, &str)]) = match case {
            "plain" => ("", &[]),
            "json" => ("", &[json]),
            "engine" => ("ret.dataTemplateEngine = \"njk\";", &[json]),
            "engine, no data" => ("ret.dataTemplateEngine = \"njk\";", &[]),
            "extension" => (
                "c.addDataExtension(\"foo\", (s) => ({ s }));",
                &[("src/_data/x.foo", "a")],
            ),
            "js data" => ("", &[js]),
            "global data reads" => (
                "c.addGlobalData(\"g\", async () => (await read()).length);",
                &[],
            ),
            "global data" => ("c.addGlobalData(\"g\", async () => 1);", &[]),
            "event reads" => (
                "c.on(\"eleventy.config\", async () => { await read(); });",
                &[],
            ),
            "plugin reads" => ("c.addPlugin(async () => { await read(); });", &[]),
            "plugin" => ("c.addPlugin(async () => {});", &[]),
            "config reads" => ("return read().then(() => ret);", &[]),
            "config" => ("return Promise.resolve(ret);", &[]),
            other => panic!("{other}"),
        };
        let setup = format!(
            "(c) => {{\n  const ret = {{ dir: {{ input: \"src\" }} }};\n  setImmediate(wrap);\n  {then}\n  return ret;\n}}"
        );
        let (t, o) = write_wrapping_site(version, WRITE_NOTE, &setup, files);
        let s = text(&o);
        let note = t.path().join("_site/note.txt").exists();
        let page = t.path().join("_site/index.html").exists();
        let got = match (o.status.success(), note, page) {
            (true, true, true) => Late::Runs,
            (true, false, true) => Late::LeftOut,
            (false, false, false) if s.contains("wraps Eleventy's `write`") => Late::Refused,
            _ => panic!("{version}, {case}: note {note}, page {page}: {s}"),
        };
        // Without module load hooks Brrrty may not know whether 11ty calls it, and refuses.
        let refused_there = got == Late::Refused
            && node_version::older_than(
                22,
                15,
                "a late wrapper is refused without module load hooks",
            );
        if !refused_there {
            assert_eq!(got, expected, "{version}, {case}: {s}");
        }
    }
}

#[test]
fn a_late_eleventy_write_wrapper_on_11ty_3() {
    check_late_wrappers(
        "3.1.8",
        &[
            ("plain", Late::LeftOut),
            ("json", Late::LeftOut),
            ("engine", Late::LeftOut),
            ("extension", Late::LeftOut),
            ("js data", Late::LeftOut),
            ("global data reads", Late::LeftOut),
            ("event reads", Late::Runs),
            ("plugin reads", Late::Runs),
            ("plugin", Late::LeftOut),
            ("config reads", Late::Runs),
            ("config", Late::LeftOut),
        ],
    );
}

#[test]
fn a_late_eleventy_write_wrapper_on_11ty_2() {
    check_late_wrappers(
        "2.0.1",
        &[
            ("plain", Late::LeftOut),
            ("engine", Late::LeftOut),
            ("extension", Late::LeftOut),
            ("js data", Late::LeftOut),
            ("global data reads", Late::LeftOut),
            ("event reads", Late::Runs),
            ("plugin reads", Late::LeftOut),
        ],
    );
}

/// 1.x loads the global data before `write()`.
#[test]
fn a_late_eleventy_write_wrapper_on_11ty_1() {
    check_late_wrappers(
        "1.0.2",
        &[
            ("plain", Late::LeftOut),
            ("json", Late::LeftOut),
            ("engine", Late::Runs),
            ("engine, no data", Late::LeftOut),
            ("extension", Late::Runs),
            ("js data", Late::Refused),
            ("global data reads", Late::Runs),
            ("global data", Late::LeftOut),
            ("event reads", Late::Runs),
            ("plugin reads", Late::Refused),
        ],
    );
}

/// 1.0.0 with nothing to wait for ran it in 16 to 21 of 40 builds.
#[test]
fn a_late_eleventy_write_wrapper_on_11ty_1_0_0() {
    check_late_wrappers(
        "1.0.0",
        &[
            ("plain", Late::Refused),
            ("json", Late::Refused),
            ("engine", Late::Runs),
            ("extension", Late::Runs),
            ("global data reads", Late::Runs),
            ("event reads", Late::Runs),
        ],
    );
}

const WRAP_NOW: &str = "(c) => {\n  c.on(\"beforeBuild\", () => fs.appendFileSync(\"order.txt\", \"beforeBuild\\n\"));\n  wrap();\n  return { dir: { input: \"src\" } };\n}";

/// 11ty always runs a wrapper installed while the config loads. The folders are what real 11ty
/// 3.1.8, 2.0.1 and 1.0.0 give it, and it runs before `beforeBuild`.
#[test]
fn a_plugin_that_wraps_eleventy_write_runs() {
    if !has_node() {
        return;
    }
    for (version, dirs) in [
        ("3.1.8", "./src/ ./_site/"),
        ("2.0.1", "src _site"),
        ("1.0.0", "src _site"),
    ] {
        let (t, o) = write_wrapping_site(version, WRITE_NOTE, WRAP_NOW, &[]);
        assert!(o.status.success(), "{}", text(&o));
        let note = fs::read_to_string(t.path().join("_site/note.txt")).unwrap_or_default();
        assert_eq!(note, format!("{dirs} false"), "{version}: {}", text(&o));
        // Once: the replay check's workers don't run it.
        let order = fs::read_to_string(t.path().join("order.txt")).unwrap();
        assert!(order.starts_with("write\nbeforeBuild\n"), "{order}");
        assert_eq!(order.matches("write").count(), 1, "{version}: {order}");
    }
}

/// What a wrapper does after 11ty's own `write` runs once the pages are written, and after the
/// `eleventy.after` handlers.
#[test]
fn an_eleventy_write_wrapper_goes_on_after_the_build() {
    if !has_node() {
        return;
    }
    let body = "const r = await original.apply(this, arguments);
    const page = fs.existsSync(path.join(this.outputDir, \"index.html\"));
    fs.writeFileSync(path.join(this.outputDir, \"after.txt\"), `${page} ${fs.existsSync(\"after-event\")}`);
    return r;";
    let setup = "(c) => {\n  c.on(\"eleventy.after\", () => fs.writeFileSync(\"after-event\", \"\"));\n  wrap();\n  return { dir: { input: \"src\" } };\n}";
    let (t, o) = write_wrapping_site("3.1.8", body, setup, &[]);
    assert!(o.status.success(), "{}", text(&o));
    let after = fs::read_to_string(t.path().join("_site/after.txt")).unwrap();
    assert_eq!(after, "true true", "{}", text(&o));
}

/// Brrrty has no 11ty instance or result to give the wrapper, so what it can't answer is named.
#[test]
fn an_eleventy_write_wrapper_that_needs_more_of_eleventy_is_refused_by_name() {
    if !has_node() {
        return;
    }
    for (body, named) in [
        ("await this.initWatch();", "`initWatch` is not supported"),
        (
            "const r = await original.apply(this, arguments);\n    console.log(r.length);",
            "`length` is not supported",
        ),
        (
            "const [copied] = await original.apply(this, arguments);",
            "`Symbol(Symbol.iterator)` is not supported",
        ),
        (
            "await original.apply(this, arguments);\n    return original.apply(this, arguments);",
            "builds more than once",
        ),
        ("return [];", "without calling 11ty's own `write`"),
    ] {
        let (_t, o) = write_wrapping_site("3.1.8", body, WRAP_NOW, &[]);
        let s = text(&o);
        assert!(!o.status.success(), "{body}: {s}");
        assert!(s.contains(named), "{body}: {s}");
    }
}

/// A wrapper spelled like 11ty's own method is still a wrapper.
#[test]
fn an_eleventy_write_wrapper_written_as_a_method_runs() {
    if !has_node() {
        return;
    }
    let setup = "() => {\n  const Eleventy = require(\"@11ty/eleventy\");\n  const original = Eleventy.prototype.write;\n  Object.assign(Eleventy.prototype, {\n    async write() {\n      fs.mkdirSync(this.outputDir, { recursive: true });\n      fs.writeFileSync(path.join(this.outputDir, \"note.txt\"), \"x\");\n      return original.apply(this, arguments);\n    },\n  });\n  return { dir: { input: \"src\" } };\n}";
    let (t, o) = write_wrapping_site("3.1.8", "", setup, &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert!(t.path().join("_site/note.txt").exists(), "{}", text(&o));
}

/// 11ty 3 is an ES module: a config that imports it wraps the same class.
#[test]
fn an_es_module_config_that_wraps_eleventy_write_runs() {
    if !has_node() {
        return;
    }
    if node_version::older_than(
        22,
        15,
        "Brrrty refuses the wrapper there, having no module load hooks",
    ) {
        return;
    }
    let (t, o) = build_with(
        &[
            (
                "node_modules/@11ty/eleventy/package.json",
                r#"{"name":"@11ty/eleventy","version":"3.1.8","type":"module","main":"./src/Eleventy.js","exports":{".":{"import":"./src/Eleventy.js","require":"./src/EleventyCommonJs.cjs"}}}"#,
            ),
            (
                "node_modules/@11ty/eleventy/src/Eleventy.js",
                "export class Eleventy {\n\tasync write() {\n\t\treturn this.executeBuild(\"fs\");\n\t}\n}\nexport default Eleventy;\n",
            ),
            (
                "node_modules/@11ty/eleventy/src/EleventyCommonJs.cjs",
                "module.exports = require(\"./Eleventy.js\");\n",
            ),
            ("package.json", r#"{"type":"module"}"#),
            (
                "eleventy.config.js",
                r#"import fs from "node:fs";
import path from "node:path";
import Eleventy from "@11ty/eleventy";
const original = Eleventy.prototype.write;
Eleventy.prototype.write = async function () {
  fs.mkdirSync(this.outputDir, { recursive: true });
  fs.writeFileSync(path.join(this.outputDir, "note.txt"), `${this.inputDir} ${this.outputDir}`);
  return original.apply(this, arguments);
};
export default () => ({ dir: { input: "src" } });
"#,
            ),
            ("src/index.md", "hi\n"),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    let note = fs::read_to_string(t.path().join("_site/note.txt")).unwrap_or_default();
    assert_eq!(note, "./src/ ./_site/", "{}", text(&o));
}

/// The expected files under `data/syntaxhighlight-jsfn` are real 11ty 3.1.6 with plugin 4.2.0
/// and 5.0.2 on these sources.
fn highlight_js_function(
    version: &str,
    options: &str,
    files: &[(&str, &str)],
) -> tempfile::TempDir {
    let config = format!(
        "const highlight = require(\"@11ty/eleventy-plugin-syntaxhighlight\");\nmodule.exports = function (c) {{\n  c.addPlugin(highlight{options});\n  return {{ dir: {{ input: \"src\" }} }};\n}};\n"
    );
    let (t, o) = build_highlight(version, &config, files);
    assert!(o.status.success(), "{version}: {}", text(&o));
    t
}

#[test]
fn a_javascript_template_calls_the_syntaxhighlight_plugin_s_highlight() {
    for version in ["4.2.0", "5.0.2"] {
        let t = highlight_js_function(
            version,
            ", { alwaysWrapLineHighlights: true, lineSeparator: \"\\n\", preAttributes: { tabindex: 0 } }",
            &[(
                "src/fn.11ty.js",
                "module.exports = class { render() { return this.highlight(\"js\", \"let a = 1;\\nlet b;\", \"0\"); } };\n",
            )],
        );
        let got = fs::read_to_string(t.path().join("_site/fn/index.html")).unwrap();
        assert_eq!(
            got,
            include_str!("data/syntaxhighlight-jsfn/fn.html"),
            "{version}"
        );
    }
}

#[test]
fn the_highlight_function_reads_its_arguments_as_the_plugin_does() {
    for (version, template, expected) in [
        (
            "4.2.0",
            include_str!("data/syntaxhighlight-jsfn/args-4.11ty.js"),
            include_str!("data/syntaxhighlight-jsfn/args-4.html"),
        ),
        (
            "5.0.2",
            include_str!("data/syntaxhighlight-jsfn/args-5.11ty.js"),
            include_str!("data/syntaxhighlight-jsfn/args-5.html"),
        ),
    ] {
        let t = highlight_js_function(
            version,
            "",
            &[
                ("src/args.11ty.js", template),
                (
                    "src/computed.11ty.js",
                    include_str!("data/syntaxhighlight-jsfn/computed.11ty.js"),
                ),
            ],
        );
        for (page, html) in [
            ("args", expected),
            (
                "computed",
                include_str!("data/syntaxhighlight-jsfn/computed.html"),
            ),
        ] {
            let got =
                fs::read_to_string(t.path().join(format!("_site/{page}/index.html"))).unwrap();
            assert_eq!(got, html, "{version} {page}");
        }
    }
}

/// 11ty runs the plugin after the config, so its `highlight` replaces the site's own.
#[test]
fn the_plugin_s_highlight_function_replaces_the_site_s_own() {
    let mine = "(a, b) => `<mine>${a}|${b}</mine>`";
    let config = format!(
        "const highlight = require(\"@11ty/eleventy-plugin-syntaxhighlight\");\nmodule.exports = function (c) {{\n  c.addJavaScriptFunction(\"highlight\", {mine});\n  c.addPlugin(highlight);\n  c.addPairedShortcode(\"highlight\", {mine});\n  return {{ dir: {{ input: \"src\" }} }};\n}};\n"
    );
    let (t, o) = build_highlight(
        "5.0.2",
        &config,
        &[(
            "src/js.11ty.js",
            "module.exports = function () { return this.highlight(\"js\", \"let a = 1;\"); };\n",
        )],
    );
    assert!(o.status.success(), "{}", text(&o));
    let got = fs::read_to_string(t.path().join("_site/js/index.html")).unwrap();
    assert_eq!(
        got,
        "<pre class=\"language-js\"><code class=\"language-js\"><span class=\"token keyword\">let</span> a <span class=\"token operator\">=</span> <span class=\"token number\">1</span><span class=\"token punctuation\">;</span></code></pre>"
    );
}

/// 3.2.2 adds no JavaScript function, and 4.2.0 only for the `11ty.js` format.
#[test]
fn a_plugin_that_adds_no_highlight_function_leaves_none() {
    for (version, options) in [("3.2.2", ""), ("4.2.0", ", { templateFormats: [\"md\"] }")] {
        let t = highlight_js_function(
            version,
            options,
            &[(
                "src/t.11ty.js",
                "module.exports = function () { return `${typeof this.highlight}`; };\n",
            )],
        );
        let got = fs::read_to_string(t.path().join("_site/t/index.html")).unwrap();
        assert_eq!(got, "undefined", "{version}");
    }
    let t = highlight_js_function(
        "5.0.2",
        ", { templateFormats: [\"md\"] }",
        &[(
            "src/t.11ty.js",
            "module.exports = function () { return `${typeof this.highlight}`; };\n",
        )],
    );
    let got = fs::read_to_string(t.path().join("_site/t/index.html")).unwrap();
    assert_eq!(got, "function");
}

/// Brrrty runs a second `addPlugin` of the highlighter as JavaScript. 11ty keeps the later
/// registration, so that one's function is the one templates get.
#[test]
fn a_second_syntaxhighlight_plugin_s_highlight_function_wins() {
    let package = "node_modules/@11ty/eleventy-plugin-syntaxhighlight";
    let (t, o) = build_with(
        &[
            (
                "eleventy.config.js",
                "const hl = require(\"@11ty/eleventy-plugin-syntaxhighlight\");\nmodule.exports = (c) => { c.addPlugin(hl); c.addPlugin(hl); return { dir: { input: \"src\" } }; };\n",
            ),
            (
                &format!("{package}/package.json"),
                "{\"name\":\"@11ty/eleventy-plugin-syntaxhighlight\",\"version\":\"5.0.2\",\"main\":\".eleventy.js\"}",
            ),
            (
                &format!("{package}/.eleventy.js"),
                "module.exports = (c) => { c.addJavaScriptFunction(\"highlight\", () => \"second\"); };\n",
            ),
            (
                "src/js.11ty.js",
                "module.exports = function () { return this.highlight(\"js\", \"let a;\"); };\n",
            ),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    let got = fs::read_to_string(t.path().join("_site/js/index.html")).unwrap();
    assert_eq!(got, "second");
}

/// The output with the lines of its wrapped messages joined.
fn unwrapped(o: &Output) -> String {
    let words: Vec<String> = text(o)
        .split_whitespace()
        .filter(|w| *w != "│")
        .map(str::to_string)
        .collect();
    words.join(" ")
}

/// 11ty keeps JavaScript functions in one map, so a `highlight` registered after the plugin's
/// replaces it, whichever kind it is and wherever the plugin was added. Real 11ty 3.1.8 with
/// plugin 5.0.2 (corpus probes `1015-later` and `1015-nested`).
#[test]
fn a_highlight_function_registered_after_the_plugin_wins() {
    if !has_node() {
        return;
    }
    let mine = "(a, b) => `<mine>${a}|${b}</mine>`";
    for (what, body) in [
        (
            "later",
            format!(
                "c.addPlugin(highlight); c.addPlugin((c) => c.addJavaScriptFunction(\"highlight\", {mine}));"
            ),
        ),
        (
            "nested",
            format!(
                "c.addPlugin((c) => {{ c.addPlugin(highlight); c.addFilter(\"highlight\", {mine}); }});"
            ),
        ),
    ] {
        let config = format!(
            "const highlight = require(\"@11ty/eleventy-plugin-syntaxhighlight\");\nmodule.exports = function (c) {{ {body} return {{ dir: {{ input: \"src\" }} }}; }};\n"
        );
        let (t, o) = build_highlight(
            "5.0.2",
            &config,
            &[(
                "src/js.11ty.js",
                "module.exports = function () { return this.highlight(\"js\", \"let a = 1;\"); };\n",
            )],
        );
        assert!(o.status.success(), "{what}: {}", text(&o));
        let got = fs::read_to_string(t.path().join("_site/js/index.html")).unwrap();
        assert_eq!(got, "<mine>js|let a = 1;</mine>", "{what}");
    }
}

/// 11ty places a JavaScript template when its `import()` finishes, so whether YAML it loads is
/// there for another page's Markdown front matter can't be known (real 11ty 3.1.8 rendered
/// `b` first in the corpus probes `1015-yaml-first` and `1015-yaml-js-js`).
#[test]
fn front_matter_that_depends_on_yaml_from_a_javascript_template_is_refused() {
    if !has_node() {
        return;
    }
    let yaml_js = "module.exports = function () { return this.highlight(\"yaml\", \"a: 1\"); };\n";
    let yaml_md = "```yaml\na: 1\n```\n";
    let front_js = "module.exports = function () { return this.highlight(\"markdown\", \"---\\ntitle: x\\n---\\n# Hi\"); };\n";
    let front_md = "```markdown\n---\ntitle: x\n---\n# Hi\n```\n";
    let own_js = "module.exports = function () { return this.highlight(\"yaml\", \"a: 1\") + this.highlight(\"markdown\", \"---\\ntitle: x\\n---\\n# Hi\"); };\n";
    let as_yaml = "<span class=\"token key atrule\">title</span>";
    let as_text = "language-yaml\">title: x</span>";
    // The files, and what page `b` has: a refusal naming the page that loads YAML, or HTML.
    for (files, refused, html) in [
        (
            vec![("src/a.11ty.js", yaml_js), ("src/b.md", front_md)],
            Some("src/a.11ty.js"),
            "",
        ),
        (
            vec![("src/a.11ty.js", yaml_js), ("src/b.11ty.js", front_js)],
            Some("src/a.11ty.js"),
            "",
        ),
        (
            vec![("src/a.md", yaml_md), ("src/b.11ty.js", front_js)],
            Some("src/a.md"),
            "",
        ),
        // Loaded for sure: by a page 11ty can place, or by the template itself.
        (
            vec![
                ("src/a.md", yaml_md),
                ("src/b.md", front_md),
                ("src/z.11ty.js", yaml_js),
            ],
            None,
            as_yaml,
        ),
        (vec![("src/b.11ty.js", own_js)], None, as_yaml),
        // Loaded by no page.
        (vec![("src/b.11ty.js", front_js)], None, as_text),
    ] {
        let names: Vec<&str> = files.iter().map(|(n, _)| *n).collect();
        let (t, o) = build_highlight("5.0.2", HIGHLIGHT_4_CONFIG, &files);
        let out = unwrapped(&o);
        if let Some(loader) = refused {
            assert!(!o.status.success(), "{names:?}: {out}");
            let said = format!("{loader} loads YAML");
            assert!(out.contains(&said), "{names:?}: {out}");
            assert!(out.contains("JavaScript templates"), "{names:?}: {out}");
        } else {
            assert!(o.status.success(), "{names:?}: {out}");
            let got = fs::read_to_string(t.path().join("_site/b/index.html")).unwrap();
            assert!(got.contains(html), "{names:?}: {got}");
        }
    }
}

/// Front matter is text until the page itself loads YAML, and highlighted from there on.
#[test]
fn front_matter_is_highlighted_once_the_template_itself_loaded_yaml() {
    if !has_node() {
        return;
    }
    let page = "const front = \"---\\ntitle: x\\n---\\n\";\nmodule.exports = function () { return [this.highlight(\"markdown\", front), this.highlight(\"yaml\", \"a: 1\"), this.highlight(\"markdown\", front)].join(\"<hr>\"); };\n";
    let (t, o) = build_highlight("5.0.2", HIGHLIGHT_4_CONFIG, &[("src/js.11ty.js", page)]);
    assert!(o.status.success(), "{}", text(&o));
    let got = fs::read_to_string(t.path().join("_site/js/index.html")).unwrap();
    let parts: Vec<&str> = got.split("<hr>").collect();
    assert!(
        parts[0].contains("language-yaml\">title: x</span>"),
        "{got}"
    );
    assert!(
        parts[2].contains("<span class=\"token key atrule\">title</span>"),
        "{got}"
    );
}

/// 11ty computes every page's data before it renders any content, so YAML loaded there is
/// loaded for every page, wherever 11ty places the one that loads it. A layout runs after
/// every page's content, so what it loads isn't. Real 11ty 3.1.8 with plugin 5.0.2 (corpus
/// probes `1015b-computed`, `1015b-permalink`, `1015b-layout` and `963c-*`).
#[test]
fn yaml_loaded_while_data_is_computed_is_loaded_for_every_page() {
    if !has_node() {
        return;
    }
    let front = "```markdown\n---\ntitle: x\n---\n# Hi\n```\n";
    let front_js = "module.exports = function () { return this.highlight(\"markdown\", \"---\\ntitle: x\\n---\\n# Hi\"); };\n";
    let yaml_js = "module.exports = function () { return this.highlight(\"yaml\", \"a: 1\"); };\n";
    let data = "data: { eleventyComputed: { shown: function () { return this.highlight(\"yaml\", \"a: 1\"); } } }";
    let computed = format!("module.exports = {{ {data}, render: (d) => d.shown }};\n");
    let unread = format!("module.exports = {{ {data}, render: () => \"a\" }};\n");
    let own = format!(
        "module.exports = {{ {data}, render: function (d) {{ return this.highlight(\"markdown\", \"---\\ntitle: x\\n---\\n# Hi\") + d.shown; }} }};\n"
    );
    let permalink = "module.exports = { data: { permalink: function () { this.highlight(\"yaml\", \"a: 1\"); return \"/a/\"; } }, render: () => \"a\" };\n";
    let layout_data = format!("module.exports = {{ {data}, render: (d) => d.content }};\n");
    let layout = "module.exports = function (d) { return this.highlight(\"yaml\", \"a: 1\") + d.content; };\n";
    let liquid = "---\neleventyComputed:\n  shown: \"{% highlight yaml %}a: 1{% endhighlight %}\"\n---\n{{ shown }}\n";
    let as_yaml = "<span class=\"token key atrule\">title</span>";
    let as_text = "language-yaml\">title: x</span>";
    // The files, the pages with front matter, and how 11ty writes it.
    for (what, files, pages, html) in [
        (
            "computed",
            vec![("src/a.11ty.js", computed.as_str()), ("src/b.md", front)],
            vec!["b"],
            as_yaml,
        ),
        (
            "computed, not read",
            vec![("src/a.11ty.js", &unread), ("src/b.md", front)],
            vec!["b"],
            as_yaml,
        ),
        (
            "computed by a later page",
            vec![("src/a.md", front), ("src/b.11ty.js", &computed)],
            vec!["a"],
            as_yaml,
        ),
        (
            "computed, and a JavaScript page that loads YAML",
            vec![
                ("src/a.11ty.js", &computed),
                ("src/b.md", front),
                ("src/c.11ty.js", front_js),
                ("src/z.11ty.js", yaml_js),
            ],
            vec!["b", "c"],
            as_yaml,
        ),
        (
            "the page's own computed data",
            vec![("src/a.11ty.js", &own)],
            vec!["a"],
            as_yaml,
        ),
        (
            "permalink",
            vec![("src/a.11ty.js", permalink), ("src/b.md", front)],
            vec!["b"],
            as_yaml,
        ),
        (
            "a layout's computed data",
            vec![
                ("src/_includes/l.11ty.js", &layout_data),
                ("src/a.md", front),
                ("src/b.md", "---\nlayout: l.11ty.js\n---\nhi\n"),
            ],
            vec!["a"],
            as_yaml,
        ),
        (
            "Liquid",
            vec![("src/a.md", front), ("src/b.md", liquid)],
            vec!["a"],
            as_yaml,
        ),
        (
            "a layout",
            vec![
                ("src/_includes/l.11ty.js", layout),
                ("src/a.md", "---\nlayout: l.11ty.js\n---\nhi\n"),
                ("src/b.md", front),
            ],
            vec!["b"],
            as_text,
        ),
    ] {
        let (t, o) = build_highlight("5.0.2", HIGHLIGHT_4_CONFIG, &files);
        assert!(o.status.success(), "{what}: {}", unwrapped(&o));
        for page in pages {
            let got =
                fs::read_to_string(t.path().join(format!("_site/{page}/index.html"))).unwrap();
            assert!(got.contains(html), "{what}, {page}: {got}");
        }
    }
}

/// The page order refusal says a JavaScript template asked for the language.
#[test]
fn a_diff_refusal_names_the_javascript_function() {
    if !has_node() {
        return;
    }
    let (_t, o) = build_highlight(
        "4.2.0",
        HIGHLIGHT_4_CONFIG,
        &[
            (
                "src/a.11ty.js",
                "module.exports = function () { return this.highlight(\"diff\", \"+a\\n-b\"); };\n",
            ),
            ("src/b.md", "```diff-js\n+let a;\n-let b;\n```\n"),
        ],
    );
    let out = unwrapped(&o);
    assert!(!o.status.success(), "{out}");
    assert!(
        out.contains("`this.highlight()` in a JavaScript template names the language `diff`"),
        "{out}"
    );
    assert!(!out.contains("{% highlight %}"), "{out}");
}

/// The plugin added in `brrrty.config.rhai` gives the function too, and a `highlight` function
/// from the 11ty config still replaces it.
#[test]
fn a_rhai_syntaxhighlight_plugin_gives_the_function() {
    if !has_node() {
        return;
    }
    let page = "module.exports = function () { return this.highlight(\"js\", \"a\"); };\n";
    for (own, expected) in [
        (
            "",
            "<pre class=\"language-js\"><code class=\"language-js\">a</code></pre>",
        ),
        (
            "c.addJavaScriptFunction(\"highlight\", (l, code) => `${l}|${code}`);",
            "js|a",
        ),
    ] {
        let config = format!(
            "module.exports = (c) => {{ {own} return {{ dir: {{ input: \"src\" }} }}; }};\n"
        );
        let (t, o) = build_with(
            &[
                (
                    "brrrty.config.rhai",
                    "config.set_js_config(\"node\");\nconfig.add_plugin(\"syntaxhighlight\");\n",
                ),
                ("eleventy.config.js", &config),
                ("src/js.11ty.js", page),
            ],
            &[],
        );
        assert!(o.status.success(), "{}", text(&o));
        let got = fs::read_to_string(t.path().join("_site/js/index.html")).unwrap();
        assert_eq!(got, expected);
    }
}

/// 11ty's `getFilters()` holds its own filters from the start, and each plugin's once that
/// plugin has run, so an engine that copies them (eleventy-plugin-vento) can call them. The
/// plugin here reads and calls them as eleventy-plugin-vento 7 does; the names and the rendered
/// text are 11ty 3.1.8's with the real plugin (corpus `probes/builtin-filters-getfilters`).
/// The probe also had `pathPrefix: "/sub/"`, which Brrrty refuses with the i18n plugin.
#[test]
fn get_filters_gives_an_extension_elevens_own_and_plugin_filters() {
    if !has_node() {
        return;
    }
    let pkg = r#"function eleventyI18nPlugin(c) { c.on("eleventy.contentMap", () => {}); /* __locale_page_resolved */ }
eleventyI18nPlugin.eleventyPackage = "@11ty/eleventy/i18n-plugin";
function HtmlBasePlugin(c) { c.addFilter("addPathPrefixToFullUrl", (u) => u); }
HtmlBasePlugin.eleventyPackage = "@11ty/eleventy/html-base-plugin";
module.exports = { I18nPlugin: eleventyI18nPlugin, HtmlBasePlugin };
"#;
    let cfg = r#"const { I18nPlugin, HtmlBasePlugin } = require("@11ty/eleventy");
function engine(c) {
  const filters = c.getFilters();
  c.addGlobalData("names", Object.keys(filters).join(" "));
  c.addTemplateFormats("vto");
  c.addExtension("vto", {
    compile: (src) => async (data) => {
      const { page, eleventy } = data;
      const out = [];
      for (const [i, part] of src.split(/\{\{ (.*?) \}\}/).entries()) {
        if (i % 2 === 0) { out.push(part); continue; }
        const [first, ...steps] = part.split(" |> ");
        let value = first.startsWith('"') ? JSON.parse(first) : data[first] ?? page[first.slice(5)];
        for (const step of steps) {
          const [name, ...args] = step.split(" ");
          value = name === "json" ? JSON.stringify(value) : await filters[name].apply({ page, eleventy }, [value, ...args.map((a) => JSON.parse(a))]);
        }
        out.push(value);
      }
      return out.join("");
    },
  });
}
module.exports = (c) => {
  c.addPlugin(I18nPlugin, { defaultLanguage: "en" });
  c.addPlugin(HtmlBasePlugin);
  c.addPlugin(engine);
  return { dir: { input: "src" } };
};
"#;
    let about = r#"---
title: "About Us & Them: FooBar Déjà"
---
slugify={{ title |> slugify }}
slug={{ title |> slug }}
url={{ "/a/b/" |> url }}
locale_url={{ "/en/about/" |> locale_url }}
locale_url_fr={{ "/en/about/" |> locale_url "fr" }}
locale_links={{ page.url |> locale_links |> json }}
locale_links_arg={{ "/en/about/" |> locale_links |> json }}
log={{ "x" |> log }}
inputpath={{ "./src/en/about.vto" |> inputPathToUrl }}
htmlbase={{ "x" |> htmlBaseUrl "https://x.org/" }}
"#;
    let t = site(&[
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        ("package.json", r#"{"name":"x"}"#),
        (
            "node_modules/@11ty/eleventy/package.json",
            r#"{"name":"@11ty/eleventy","version":"3.1.8","main":"index.js"}"#,
        ),
        ("node_modules/@11ty/eleventy/index.js", pkg),
        ("eleventy.config.js", cfg),
        ("src/en/about.vto", about),
        ("src/fr/about.vto", about),
        ("src/names.njk", "{{ names }}"),
    ]);
    let o = run(t.path(), "build", &[]);
    assert!(o.status.success(), "{}", text(&o));
    let read = |p: &str| fs::read_to_string(t.path().join("_site").join(p)).unwrap();
    assert_eq!(
        read("names/index.html"),
        "inputPathToUrl slug slugify url log getCollectionItemIndex getCollectionItem \
         getPreviousCollectionItem getNextCollectionItem renderTransforms locale_url \
         locale_links locale_page addPathPrefixToFullUrl htmlBaseUrl transformWithHtmlBase"
    );
    let common = "slugify=about-us-and-them-foobar-deja\n\
                  slug=about-us-and-them:-foobar-deja\n\
                  url=/a/b/\n";
    let fr = r#"[{"url":"/fr/about/","lang":"fr","label":"Français"}]"#;
    let en = r#"[{"url":"/en/about/","lang":"en","label":"English"}]"#;
    for (lang, own, links) in [("en", "en", fr), ("fr", "fr", en)] {
        assert_eq!(
            read(&format!("{lang}/about/index.html")),
            format!(
                "{common}locale_url=/{own}/about/\nlocale_url_fr=/fr/about/\n\
                 locale_links={links}\nlocale_links_arg={fr}\nlog=x\ninputpath=/en/about/\n\
                 htmlbase=https://x.org/{lang}/about/x\n"
            )
        );
    }
}

/// The files of a site with real-looking I18n and HTML base plugins (Brrrty runs its own) and
/// `config` as the body of the config function.
fn plugin_filters_site(config: &str, files: &[(&str, &str)]) -> tempfile::TempDir {
    let pkg = r#"function eleventyI18nPlugin(c) { c.on("eleventy.contentMap", () => {}); /* __locale_page_resolved */ }
eleventyI18nPlugin.eleventyPackage = "@11ty/eleventy/i18n-plugin";
function HtmlBasePlugin(c) { c.addFilter("addPathPrefixToFullUrl", (u) => u); }
HtmlBasePlugin.eleventyPackage = "@11ty/eleventy/html-base-plugin";
for (const p of [eleventyI18nPlugin, HtmlBasePlugin]) p.eleventyPluginOptions = { unique: true };
module.exports = { I18nPlugin: eleventyI18nPlugin, HtmlBasePlugin };
"#;
    let cfg = format!(
        r#"const {{ I18nPlugin, HtmlBasePlugin }} = require("@11ty/eleventy");
// An engine whose templates are the body of a function of `f` (what `getFilters()` gave), `data`
// and `line`, which writes one labelled result.
const engine = (c) => {{
  const f = c.getFilters();
  c.addTemplateFormats("eng");
  c.addExtension("eng", {{
    compile: (src) => async (data) => {{
      const out = [];
      const line = (label, value) => out.push(`${{label}}: ${{JSON.stringify(value)}}`);
      new Function("f", "data", "line", src)(f, data, line);
      return out.join("\n");
    }},
  }});
}};
module.exports = (c) => {{
{config}
  return {{ dir: {{ input: "src" }} }};
}};
"#
    );
    let mut all = vec![
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        ("package.json", r#"{"name":"x"}"#),
        (
            "node_modules/@11ty/eleventy/package.json",
            r#"{"name":"@11ty/eleventy","version":"3.1.8","main":"index.js"}"#,
        ),
        ("node_modules/@11ty/eleventy/index.js", pkg),
        ("eleventy.config.js", &cfg),
    ];
    all.extend_from_slice(files);
    site(&all)
}

/// The filters `getFilters()` gives are the last registered of each name, whichever plugin added
/// them, and read the page from the `this` they are called on. The expected text is 11ty 3.1.8's
/// (corpus `probes/getfilters-this`).
#[test]
fn get_filters_keeps_the_last_registered_and_reads_the_callers_page() {
    if !has_node() {
        return;
    }
    let src = r#"const self = { page: data.page, eleventy: data.eleventy };
const other = (url) => ({ page: { url } });
line("html this", f.htmlBaseUrl.call(self, "x", "https://x.org/"));
line("html method", f.htmlBaseUrl("x", "https://x.org/"));
line("html other page", f.htmlBaseUrl.call(other("/other/dir/"), "x", "https://x.org/"));
line("url this", f.my_url.call(self, "/about/"));
line("url other page", f.my_url.call(other("/fr/zz/"), "/about/"));
line("links this", f.my_links.call(self));
line("later", f.addPathPrefixToFullUrl.call(self, "/a/"));
line("slugify", f.slugify.call(self, "A b"));
"#;
    let t = plugin_filters_site(
        r#"  c.addPlugin(I18nPlugin, { defaultLanguage: "en", filters: { url: "my_url", links: "my_links" } });
  c.addPlugin(HtmlBasePlugin);
  c.addFilter("slugify", (s) => `own:${s}`);
  c.addPlugin((c) => c.addFilter("addPathPrefixToFullUrl", (s) => `later:${s}`));
  // 11ty adds a unique plugin once, so this doesn't put its filters back.
  c.addPlugin(HtmlBasePlugin);
  c.addPlugin(engine);"#,
        &[("src/en/about.eng", src), ("src/fr/about.eng", src)],
    );
    let o = run(t.path(), "build", &[]);
    assert!(o.status.success(), "{}", text(&o));
    for (lang, link) in [
        (
            "en",
            r#"{"url":"/fr/about/","lang":"fr","label":"Français"}"#,
        ),
        (
            "fr",
            r#"{"url":"/en/about/","lang":"en","label":"English"}"#,
        ),
    ] {
        let got = fs::read_to_string(t.path().join(format!("_site/{lang}/about/index.html")));
        assert_eq!(
            got.unwrap(),
            format!(
                "html this: \"https://x.org/{lang}/about/x\"\n\
                 html method: \"https://x.org/x\"\n\
                 html other page: \"https://x.org/other/dir/x\"\n\
                 url this: \"/{lang}/about/\"\n\
                 url other page: \"/fr/about/\"\n\
                 links this: [{link}]\n\
                 later: \"later:/a/\"\n\
                 slugify: \"own:A b\""
            )
        );
    }
}

/// With the I18n plugin, a JavaScript template's `getCollectionItem` filters are locale aware as
/// 11ty's are (`GetLocaleCollectionItem.js`): the neighbour is found in the default language, then
/// localized and looked up in `this.collections.all`, which a template's `this` lacks unless it
/// puts it there. The expected text is 11ty 3.1.8's (corpus `probes/1081-i18n-js`).
#[test]
fn the_i18n_collection_item_filters_are_locale_aware_in_javascript() {
    if !has_node() {
        return;
    }
    let src = r#"exports.render = function (d) {
  const pick = (re) => d.collections.all.filter((i) => re.test(i.inputPath)).sort((a, b) => (a.inputPath < b.inputPath ? -1 : 1));
  const all = pick(/\/en\/p\d/);
  const mixed = pick(/\/en\/(only|p2)\./);
  const out = [];
  const line = (k, v) => out.push(`${k}: ${v?.url}`);
  line("prev", this.getPreviousCollectionItem(all));
  line("own", this.getCollectionItem(all));
  line("next", this.getNextCollectionItem(all));
  line("untranslated", this.getPreviousCollectionItem(mixed));
  line("lang-arg", this.getPreviousCollectionItem(all, undefined, "fr"));
  this.collections = d.collections;
  line("prev-with-all", this.getPreviousCollectionItem(all));
  line("own-with-all", this.getCollectionItem(all));
  line("lang-arg-with-all", this.getPreviousCollectionItem(all, undefined, "fr"));
  this.collections = undefined;
  return out.join("\n");
};
"#;
    let njk = "{% set l = collections.all | pick %}njk: {{ l | prevOf }}\n";
    let t = plugin_filters_site(
        r#"  c.addPlugin(I18nPlugin, { defaultLanguage: "en" });
  // The real plugin's computed `page.lang`, which the stand-in package lacks.
  c.addGlobalData("eleventyComputed.page.lang", () => (data) => data.page.url.split("/")[1]);
  c.addFilter("pick", (a) => a.filter((i) => /\/en\/(p1|q)\./.test(i.inputPath)).sort((x, y) => (x.inputPath < y.inputPath ? -1 : 1)));
  c.addFilter("prevOf", function (list) { return c.getFilter("getPreviousCollectionItem").call(this, list)?.url; });"#,
        &[
            ("src/en/p1.md", "hi\n"),
            ("src/fr/p1.md", "hi\n"),
            ("src/en/only.md", "only\n"),
            ("src/en/p2.11ty.js", src),
            ("src/fr/p2.11ty.js", src),
            ("src/en/q.njk", njk),
            ("src/fr/q.njk", njk),
        ],
    );
    let o = run(t.path(), "build", &[]);
    assert!(o.status.success(), "{}", text(&o));
    let read = |page: &str| fs::read_to_string(t.path().join("_site").join(page)).unwrap();
    let none = "prev: undefined\nown: undefined\nnext: undefined";
    for (page, expected) in [
        (
            "en/p2/index.html",
            format!(
                "{none}\nuntranslated: undefined\nlang-arg: undefined\nprev-with-all: /en/p1/\nown-with-all: /en/p2/\nlang-arg-with-all: /fr/p1/"
            ),
        ),
        (
            "fr/p2/index.html",
            format!(
                "{none}\nuntranslated: /en/only/\nlang-arg: undefined\nprev-with-all: /fr/p1/\nown-with-all: /fr/p2/\nlang-arg-with-all: /fr/p1/"
            ),
        ),
        ("en/q/index.html", "njk: /en/p1/".to_string()),
        ("fr/q/index.html", "njk: /fr/p1/".to_string()),
    ] {
        assert_eq!(read(page).trim_end(), expected, "{page}");
    }
}

/// A `getCollectionItem` filter that is locale aware asks Brrrty for the page's
/// translations: called from a timer the render didn't wait for, the build ends
/// naming it, as for other filters, and not with a `TypeError` from the worker.
#[test]
fn the_i18n_collection_item_filters_called_after_the_render_are_named() {
    if !has_node() {
        return;
    }
    for name in [
        "getCollectionItem",
        "getPreviousCollectionItem",
        "getNextCollectionItem",
    ] {
        let late = format!(
            "exports.render = function (d) {{ setTimeout(() => {{ this.{name}(d.collections.all); }}, 5); return \"x\"; }};\n"
        );
        // Pages that wait keep the build running until the timer fires.
        let wait = "exports.render = async function () { await new Promise((r) => setTimeout(r, 20)); return \"w\"; };\n";
        let t = plugin_filters_site(
            r#"  c.addPlugin(I18nPlugin, { defaultLanguage: "en" });
  c.addGlobalData("eleventyComputed.page.lang", () => (data) => data.page.url.split("/")[1]);"#,
            &[
                ("src/en/late.11ty.js", &late),
                ("src/en/wait1.11ty.js", wait),
                ("src/en/wait2.11ty.js", wait),
            ],
        );
        let o = run(t.path(), "build", &[]);
        let out = text(&o);
        assert_eq!(o.status.code(), Some(1), "{out}");
        assert!(
            out.contains(&format!(
                "`this.{name}` is called in src/en/late.11ty.js after its render ended"
            )),
            "{out}"
        );
        assert!(!out.contains("TypeError"), "{out}");
    }
}

/// Called on nothing, a filter that reads `this.page` throws in 11ty (same probe): the page is
/// refused by the filter's name. One that never reaches `this` runs.
#[test]
fn a_plugin_filter_called_detached_is_refused_only_when_it_reads_the_page() {
    if !has_node() {
        return;
    }
    let plugins = r#"  c.addPlugin(I18nPlugin, { defaultLanguage: "en" });
  c.addPlugin(HtmlBasePlugin);
  c.addPlugin(engine);"#;
    for (name, call) in [
        ("htmlBaseUrl", r#"("x", "https://x.org/")"#),
        (
            "transformWithHtmlBase",
            r#"("<a href=x>", "https://x.org/")"#,
        ),
        ("locale_url", r#"("/about/")"#),
        ("locale_links", "()"),
        ("locale_page", "()"),
        ("inputPathToUrl", r#"("en/about.eng")"#),
    ] {
        let src = format!("const g = f.{name}; try {{ line('v', g{call}); }} catch {{}}");
        let t = plugin_filters_site(plugins, &[("src/en/about.eng", &src)]);
        let o = run(t.path(), "build", &[]);
        assert!(!o.status.success(), "{name}: {}", text(&o));
        let out = text(&o).replace("\n  │ ", " "); // the report wraps long lines
        assert!(out.contains(&format!("this.{name}")), "{name}: {out}");
        assert!(out.contains("(reading 'page')"), "{name}: {out}");
    }
    let src = r#"const { htmlBaseUrl, locale_url, locale_links, inputPathToUrl } = f;
line("base", htmlBaseUrl("x"));
line("override", htmlBaseUrl("x", "https://x.org/", "/p/"));
line("url", locale_url("/about/", "en"));
line("links", locale_links("/en/about/"));
line("full", inputPathToUrl("https://x.org/a"));
"#;
    let t = plugin_filters_site(plugins, &[("src/en/about.eng", src)]);
    let o = run(t.path(), "build", &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/en/about/index.html")).unwrap(),
        "base: \"x\"\noverride: \"https://x.org/p/x\"\nurl: \"/en/about/\"\nlinks: []\n\
         full: \"https://x.org/a\""
    );
}

/// In a paginated JavaScript template `this.page` stays the first page's (same probe), and so
/// does the page its filters read, called on `this` or detached. A JavaScript layout's is
/// whichever page 11ty renders first, so there a filter that reads it is refused.
#[test]
fn a_javascript_templates_filters_read_the_page_of_its_this() {
    if !has_node() {
        return;
    }
    let config = r#"  c.addPlugin(I18nPlugin, { defaultLanguage: "en" });
  c.addPlugin(HtmlBasePlugin);"#;
    let paged = r#"exports.data = { items: ["a", "b", "c"], pagination: { data: "items", size: 1 }, permalink: (d) => `/paged/${d.pagination.pageNumber}/` };
exports.render = function (d) {
  const { htmlBaseUrl } = this;
  return `own: ${d.page.url}\nthis: ${this.page.url}\nhtml: ${this.htmlBaseUrl("x", "https://x.org/")}\ndetached: ${htmlBaseUrl("x", "https://x.org/")}\n`;
};
"#;
    let t = plugin_filters_site(config, &[("src/paged.11ty.js", paged)]);
    let o = run(t.path(), "build", &[]);
    assert!(o.status.success(), "{}", text(&o));
    for n in 0..3 {
        assert_eq!(
            fs::read_to_string(t.path().join(format!("_site/paged/{n}/index.html"))).unwrap(),
            format!(
                "own: /paged/{n}/\nthis: /paged/0/\nhtml: https://x.org/paged/0/x\n\
                 detached: https://x.org/paged/0/x\n"
            )
        );
    }

    let layout =
        |call: &str| format!("exports.render = function (d) {{ return {call} + d.content; }};\n");
    let page = "---\nlayout: l.11ty.js\n---\nx";
    let ok = layout(r#"this.locale_url("/a/", "en") + this.inputPathToUrl("en/a.njk")"#);
    let t = plugin_filters_site(
        config,
        &[("src/_includes/l.11ty.js", &ok), ("src/en/a.njk", page)],
    );
    let o = run(t.path(), "build", &[]);
    assert!(o.status.success(), "{}", text(&o));
    let refused = layout(r#"this.locale_url("/a/")"#);
    let t = plugin_filters_site(
        config,
        &[
            ("src/_includes/l.11ty.js", &refused),
            ("src/en/a.njk", page),
            ("src/es/a.njk", page),
        ],
    );
    let o = run(t.path(), "build", &[]);
    assert!(!o.status.success(), "{}", text(&o));
    let out = text(&o).replace("\n  │ ", " ");
    assert!(out.contains("`this.locale_url`"), "{out}");
    assert!(out.contains("in a JavaScript layout"), "{out}");
}

/// eleventy-plugin-webc sets `this.page` to the page's on every helper call, so a filter reads
/// the open page wherever the expression is: in the page, in a component, in a component with a
/// `page` attribute, and as `webc.helpers.<name>`. The expected text is 11ty 3.1.8's with
/// plugin-webc 0.11.2 (corpus `probes/filter-webc-page`).
#[test]
fn webc_helpers_read_the_open_page_in_components_too() {
    if !has_node() {
        return;
    }
    let config = r#"  c.addPlugin(I18nPlugin, { defaultLanguage: "en" });
  c.addPlugin(HtmlBasePlugin);
  c.addTemplateFormats("webc");"#;
    let card = r#"<i @text="locale_url('/about/')"></i>
<i @text="webc.helpers.htmlBaseUrl('x', 'https://x.org/')"></i>
"#;
    let about = r#"<p @text="locale_url('/about/')"></p>
<p @text="webc.helpers.htmlBaseUrl('x', 'https://x.org/')"></p>
<p @text="['/about/'].map((u) => locale_url(u)).join()"></p>
<my-card></my-card>
<my-card page="attr"></my-card>
"#;
    let t = plugin_filters_site(
        config,
        &[
            ("_components/my-card.webc", card),
            ("src/en/about.webc", about),
            ("src/fr/about.webc", about),
        ],
    );
    let o = run(t.path(), "build", &[]);
    assert!(o.status.success(), "{}", text(&o));
    for lang in ["en", "fr"] {
        let card = format!("<i>/{lang}/about/</i>\n<i>https://x.org/{lang}/about/x</i>\n\n");
        assert_eq!(
            fs::read_to_string(t.path().join(format!("_site/{lang}/about/index.html"))).unwrap(),
            format!(
                "<p>/{lang}/about/</p>\n<p>https://x.org/{lang}/about/x</p>\n\
                 <p>/{lang}/about/</p>\n{card}{card}"
            )
        );
    }
}

/// `this` in a filter or shortcode that a WebC expression calls: the open page and `eleventy`
/// on what it is called on, however it is called, and nothing of the page's data. The expected
/// text is 11ty 3.1.8's with plugin-webc 0.11.2 (corpus `probes/filter-webc-this`).
#[test]
fn webc_helpers_get_the_page_on_whatever_they_are_called_on() {
    if !has_node() {
        return;
    }
    let config = r#"  c.addPlugin(I18nPlugin, { defaultLanguage: "en" });
  const tell = function (label) {
    return [label, this.page?.url, typeof this.eleventy, this.title, this.mark, typeof this.scopedOther].join("|");
  };
  c.addFilter("tell", tell);
  c.addFilter("scopedTell", tell);
  c.addFilter("scopedOther", (s) => s);
  c.addShortcode("tellCode", tell);
  c.addTemplateFormats("webc");"#;
    let card = r#"<i @text="tell('name')"></i>
<i @text="['map'].map(tell).join()"></i>
<i @text="webc.helpers.scopedTell('scoped')"></i>
<i @text="tell.call({ mark: 'm', page: { url: '/x/' } }, 'object')"></i>
<i @text="tellCode('shortcode')"></i>
<i @text="['/about/'].map((u) => locale_url(u)).join()"></i>
<i @text="locale_url.call({ page: { url: '/en/x/' } }, '/about/')"></i>
<i @text="[['/about/']].map((a) => locale_url.apply(undefined, a)).join()"></i>
"#;
    let about = format!("---\ntitle: T\n---\n{card}<my-card></my-card>\n");
    let t = plugin_filters_site(
        config,
        &[
            ("_components/my-card.webc", card),
            ("src/en/about.webc", &about),
            ("src/fr/about.webc", &about),
        ],
    );
    let o = run(t.path(), "build", &[]);
    assert!(o.status.success(), "{}", text(&o));
    let card = "<i>name|/fr/about/|object|||undefined</i>
<i>map|/fr/about/|object|||undefined</i>
<i>scoped|/fr/about/|object|||function</i>
<i>object|/fr/about/|object||m|undefined</i>
<i>shortcode|/fr/about/|object|||undefined</i>
<i>/fr/about/</i>
<i>/fr/about/</i>
<i>/fr/about/</i>
";
    assert_eq!(
        fs::read_to_string(t.path().join("_site/fr/about/index.html")).unwrap(),
        format!("{card}{card}\n")
    );
}

/// `getFilter()` finds a plugin's filters once it has run, and a filter reads the page of what it
/// is called on: a shortcode's `this`, an object with none, or computed data's `this`, which has
/// none either. The expected text is 11ty 3.1.8's (corpus `probes/filter-callers-page`).
#[test]
fn get_filter_gives_plugin_filters_that_read_the_callers_page() {
    if !has_node() {
        return;
    }
    let config = r#"  c.addPlugin(I18nPlugin, { defaultLanguage: "en" });
  c.addPlugin(HtmlBasePlugin);
  c.addPlugin((c) => {
    const names = ["locale_url", "htmlBaseUrl", "locale_page", "inputPathToUrl"];
    c.addGlobalData("found", names.map((n) => `${n}=${typeof c.getFilter(n)}`).join(" "));
    const both = (self) => c.getFilter("locale_url").call(self, "/about/") + " " + c.getFilter("htmlBaseUrl").call(self, "x", "https://x.org/");
    c.addShortcode("viaThis", function () { return both(this); });
    c.addShortcode("viaObject", () => both({}));
  });"#;
    let about = "{{ found }}\nthis: {% viaThis %}\nobject: {% viaObject %}\n";
    let liquid = "this: {% viaThis %}\nobject: {% viaObject %}\n";
    let computed = r#"exports.data = { eleventyComputed: { base: function () { return this.htmlBaseUrl("x", "https://x.org/"); } } };
exports.render = function (d) { return `computed: ${d.base}\nrender: ${this.locale_url("/about/")}\n`; };
"#;
    let t = plugin_filters_site(
        config,
        &[
            ("src/en/about.njk", about),
            ("src/fr/about.njk", about),
            ("src/fr/liquid.liquid", liquid),
            ("src/fr/computed.11ty.js", computed),
        ],
    );
    let o = run(t.path(), "build", &[]);
    assert!(o.status.success(), "{}", text(&o));
    let read = |p: &str| fs::read_to_string(t.path().join("_site").join(p)).unwrap();
    assert_eq!(
        read("fr/about/index.html"),
        "locale_url=function htmlBaseUrl=function locale_page=function inputPathToUrl=function\n\
         this: /fr/about/ https://x.org/fr/about/x\nobject: /en/about/ https://x.org/x\n"
    );
    assert_eq!(
        read("fr/liquid/index.html"),
        "this: /fr/about/ https://x.org/fr/liquid/x\nobject: /en/about/ https://x.org/x\n"
    );
    assert_eq!(
        read("fr/computed/index.html"),
        "computed: https://x.org/x\nrender: /fr/about/\n"
    );
}

/// brrrty#981: eleventy-plugin-webc loads `@11ty/webc` in an `eleventy.before` handler of its own.
/// Doctor renders the pages, so it runs that handler; the site's own handlers, which
/// may write into the site, still don't run there.
#[test]
fn doctor_loads_webc_as_the_plugin_does() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        ("package.json", "{}"),
        (
            "node_modules/@11ty/eleventy-plugin-webc/package.json",
            "{\"name\":\"@11ty/eleventy-plugin-webc\",\"version\":\"0.11.2\",\"main\":\"index.js\"}",
        ),
        (
            "node_modules/@11ty/eleventy-plugin-webc/index.js",
            "module.exports = function (c) {\n  c.addTemplateFormats('webc');\n  let _WebC;\n  c.on('eleventy.before', async () => { await null; _WebC = class { constructor(s) { this.s = s; } }; });\n  c.addExtension('webc', { outputFileExtension: 'html', compile: async (input) => { const page = new _WebC(input); return async () => page.s; } });\n};\n",
        ),
        (
            "eleventy.config.js",
            "const fs = require('node:fs');\nmodule.exports = (c) => {\n  let n = 0;\n  c.addFilter('count', () => ++n);\n  c.addPlugin(require('@11ty/eleventy-plugin-webc'));\n  c.on('eleventy.before', () => fs.writeFileSync('site-handler-ran', ''));\n};\n",
        ),
        ("index.webc", "<p>x</p>\n"),
        // A counter across pages sends the survey back to run one page at a time, in a second
        // worker, which loads `@11ty/webc` too.
        ("a.njk", "{{ 1 | count }}"),
        ("b.njk", "{{ 1 | count }}"),
    ]);
    let o = run(t.path(), "doctor", &[]);
    assert!(o.status.success(), "{}", text(&o));
    let s = text(&o);
    assert!(o.status.success(), "{s}");
    assert!(!s.contains("not a constructor"), "{s}");
    assert!(!t.path().join("site-handler-ran").exists(), "{s}");
}

/// brrrty#1763: eleventy-plugin-webc compiles `.webc` files with `addExtension`, which is where
/// it gives them the site's components. A `.webc` layout is compiled by it as a page is; the
/// extension here stands for the plugin, putting `x-card`'s markup where the tag is.
#[test]
fn a_webc_layout_is_compiled_by_the_extension_added_for_webc() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        (
            "eleventy.config.js",
            "module.exports = (c) => {\n  c.addTemplateFormats('webc');\n  c.addExtension('webc', {\n    outputFileExtension: 'html',\n    compile: async (input) => async (data) => input.replace('<x-card></x-card>', '<h1>card</h1>').replace('CONTENT', () => data.content),\n  });\n  return { dir: { input: 'src' } };\n};\n",
        ),
        (
            "src/_includes/base.webc",
            "<body><x-card></x-card><main>CONTENT</main></body>\n",
        ),
        (
            "src/_includes/post.webc",
            "---\nlayout: base.webc\n---\n<article>CONTENT</article>\n",
        ),
        ("src/a.webc", "---\nlayout: base.webc\n---\n<p>a</p>\n"),
        ("src/b.md", "---\nlayout: post.webc\n---\nb\n"),
    ]);
    let o = run(t.path(), "build", &[]);
    assert!(o.status.success(), "{}", text(&o));
    for (out, main) in [
        ("a/index.html", "<p>a</p>\n"),
        ("b/index.html", "<article><p>b</p>\n</article>\n"),
    ] {
        assert_eq!(
            fs::read_to_string(t.path().join("_site").join(out)).unwrap(),
            format!("<body><h1>card</h1><main>{main}</main></body>\n"),
            "{out}"
        );
    }
}

/// A stand-in for how `@11ty/webc` 0.11 runs scripts: an expression in a context whose variables
/// are its data and then Node's globals, and a `webc:type="render"` function as a module.
const WEBC_SCRIPTS: &str = r#"const { Module } = require("module");
const vm = require("vm");
class ModuleScript {
  static async evaluateScript(content, data) {
    const get = (_, k) => (Reflect.has(data, k) ? data[k] : Reflect.has(global, k) ? global[k] : undefined);
    return await new vm.Script(content).runInContext(vm.createContext(new Proxy({}, { get })));
  }
  static getModule(content, filePath) {
    const m = new Module();
    m._compile("module.exports = " + content, filePath);
    return m.exports;
  }
}
module.exports = { ModuleScript };
"#;

/// A stand-in for eleventy-plugin-webc 0.11.2: its helpers write `page` and `eleventy` on `this`,
/// the global object for a call by name. `{...}` is an expression, over the page's data in a
/// template and over `$data` alone in the component, which is where `<x-foot>` stands.
const WEBC_PLUGIN: &str = r#"const fs = require("node:fs");
const { ModuleScript } = require("./node_modules/@11ty/webc/src/moduleScript.cjs");
function withContext(data, fn) {
  return function (...args) {
    for (const key of ["eleventy", "page"]) if (data && data[key]) this[key] = data[key];
    return fn.call(this, ...args);
  };
}
async function fill(text, data) {
  let out = "";
  for (const part of text.split(/(\{[^}]*\})/)) {
    out += part.startsWith("{") ? await ModuleScript.evaluateScript(part.slice(1, -1), data) : part;
  }
  return out;
}
module.exports = (c) => {
  c.addFilter("shout", (s) => String(s).toUpperCase());
  c.addFilter("here", function () { return this.page.url; });
  c.addFilter("later", async function () { await null; return this.page.url; });
  c.addTemplateFormats("webc");
  c.addExtension("webc", {
    outputFileExtension: "html",
    compile: async function (input) {
      return async (data) => {
        const helpers = {};
        for (const name in this.config.javascriptFunctions) helpers[name] = withContext(data, this.config.javascriptFunctions[name]);
        const [before, after] = input.split("<x-foot></x-foot>");
        let out = await fill(before, { ...data, ...helpers });
        if (after === undefined) return out;
        const foot = fs.readFileSync("_components/x-foot.webc", "utf8");
        out += foot.startsWith("function") ? ModuleScript.getModule(foot, "x-foot.webc").call({}) : await fill(foot, { ...helpers, $data: data });
        return out + after;
      };
    },
  });
  return { dir: { input: "src" } };
};
"#;

/// Three pages in a `.webc` layout, built with those stand-ins.
fn webc_plugin_site(layout: &str, page: &str, foot: &str) -> (tempfile::TempDir, String, bool) {
    let page = |t: &str| format!("---\nlayout: base.webc\ntitle: {t}\n---\n{page}");
    let t = site(&[
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        ("eleventy.config.js", WEBC_PLUGIN),
        ("node_modules/@11ty/webc/src/moduleScript.cjs", WEBC_SCRIPTS),
        ("_components/x-foot.webc", foot),
        ("src/_includes/base.webc", layout),
        ("src/a.webc", &page("a")),
        ("src/b.webc", &page("b")),
        ("src/c.webc", &page("c")),
    ]);
    let o = run(t.path(), "build", &[]);
    (t, text(&o), o.status.success())
}

/// `page` and `eleventy` in a component that isn't given them are the globals the plugin's helpers
/// wrote last, and 11ty renders its layouts side by side: each of three pages got `c`'s (corpus
/// `probes/s1771-filter`). Brrrty's own WebC refuses that, and so does a layout the plugin renders.
#[test]
fn a_component_in_a_layout_the_webc_plugin_renders_that_reads_the_global_page_is_refused() {
    if !has_node() {
        return;
    }
    let layout = "<b>{shout(title)}</b>{content}<x-foot></x-foot>";
    for (key, foot) in [
        ("page", "<i>{page.url}</i>"),
        (
            "page",
            "<i>{typeof page === 'undefined' ? '' : page.url}</i>",
        ),
        ("page", "<i>{this.page.url}</i>"),
        ("eleventy", "<i>{eleventy.generator}</i>"),
        ("page", "function () { return page.url; }"),
        ("eleventy", "function () { return eleventy.generator; }"),
        // The filter's `this` is the global object too, and other pages render while it waits.
        ("page", "<i>{later()}</i>"),
    ] {
        let (_t, out, ok) = webc_plugin_site(layout, "<p>x</p>", foot);
        let out = out.replace("\n  │ ", " ");
        assert!(!ok, "{foot}: {out}");
        assert!(
            out.contains(&format!("reads `{key}` in a component that isn't given it"))
                && out.contains(&format!("`$data.{key}`")),
            "{foot}: {out}"
        );
    }
}

/// What is the page's own in 11ty too still builds: `$data.page`, `page` in the layout's markup, a
/// filter's `this.page`, and a component in a page's content, which 11ty renders page by page.
#[test]
fn a_page_read_that_is_the_pages_own_builds_in_a_layout_the_webc_plugin_renders() {
    if !has_node() {
        return;
    }
    let plain = "<b>{shout(title)}</b>{content}";
    for (layout, page, foot) in [
        (
            "<b>{shout(title)}</b>{content}<x-foot></x-foot>",
            "",
            "<i>{$data.page.url}</i>",
        ),
        ("<b>{shout(title)}</b>{content}<i>{page.url}</i>", "", ""),
        (
            "<b>{shout(title)}</b>{content}<x-foot></x-foot>",
            "",
            "<i>{here()}</i>",
        ),
        (plain, "<x-foot></x-foot>", "<i>{shout(''), page.url}</i>"),
    ] {
        let (t, out, ok) = webc_plugin_site(layout, page, foot);
        assert!(ok, "{layout} {foot}: {out}");
        for p in ["a", "b", "c"] {
            let html = fs::read_to_string(t.path().join(format!("_site/{p}/index.html"))).unwrap();
            assert_eq!(
                html,
                format!("<b>{}</b><i>/{p}/</i>", p.to_uppercase()),
                "{layout} {foot}"
            );
        }
    }
}

#[test]
fn a_url_transform_11ty_cannot_use_stops_the_build() {
    if !has_node() {
        return;
    }
    // 11ty 3.1.8 `TemplatePermalink.toHref` calls `endsWith` on what the last one gave.
    for (body, why) in [
        ("async () => \"/x/\"", "a Promise"),
        ("() => 5", "a number"),
        ("() => { throw new Error(\"no url\"); }", "no url"),
    ] {
        let config = format!(
            "module.exports = (c) => {{ c.addUrlTransform({body}); return {{ dir: {{ input: \"src\" }} }}; }};\n"
        );
        let t = site(&[
            ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
            ("eleventy.config.js", config.as_str()),
            ("src/index.njk", "hello"),
        ]);
        let o = run(t.path(), "build", &[]);
        assert!(!o.status.success(), "{body}: {}", text(&o));
        assert!(text(&o).contains(why), "{body}: {}", text(&o));
        assert!(text(&o).contains("addUrlTransform"), "{body}: {}", text(&o));
    }
}

/// A paginated page that an extension's `compileOptions.permalink` function places renders with
/// the `page` its computed data made, not the one the function saw while placing it: `page.lang`
/// (the i18n plugin's computed data) and any other computed `page` key. `plain` has no pagination.
#[test]
fn a_paginated_page_placed_by_an_extension_permalink_function_has_its_computed_page_keys() {
    if !has_node() {
        return;
    }
    let pkg = r#"function eleventyI18nPlugin(c, options) {
  c.on("eleventy.contentMap", () => {}); /* __locale_page_resolved */
  c.addGlobalData("eleventyComputed.page.lang", () => (data) =>
    (data.page.url || "").split("/")[1] || options.defaultLanguage);
}
eleventyI18nPlugin.eleventyPackage = "@11ty/eleventy/i18n-plugin";
module.exports = { I18nPlugin: eleventyI18nPlugin };
"#;
    let cfg = r#"const { I18nPlugin } = require("@11ty/eleventy");
module.exports = (c) => {
  c.addPlugin(I18nPlugin, { defaultLanguage: "en" });
  c.addGlobalData("eleventyComputed.page.section", () => (data) => (data.page.url || "").split("/")[2]);
  c.addTemplateFormats("vto");
  c.addExtension("vto", {
    compile: (src) => async (data) =>
      src.replace("PAGE", JSON.stringify([data.page.lang, data.page.section])).replace("CONTENT", data.content || ""),
    compileOptions: { permalink: (p) => p },
  });
  return { dir: { input: "src" } };
};
"#;
    let t = site(&[
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        ("package.json", r#"{"name":"x"}"#),
        (
            "node_modules/@11ty/eleventy/package.json",
            r#"{"name":"@11ty/eleventy","version":"3.1.8","main":"index.js"}"#,
        ),
        ("node_modules/@11ty/eleventy/index.js", pkg),
        ("eleventy.config.js", cfg),
        ("src/_includes/l.vto", "PAGE CONTENT"),
        (
            "src/fr/paged.vto",
            "---\nlayout: l.vto\nitems: [1]\npagination: {data: items, size: 1}\npermalink: \"/fr/paged/\"\n---\nbody",
        ),
        (
            "src/fr/plain.vto",
            "---\nlayout: l.vto\npermalink: \"/fr/plain/\"\n---\nbody",
        ),
    ]);
    let o = run(t.path(), "build", &[]);
    assert!(o.status.success(), "{}", text(&o));
    for name in ["plain", "paged"] {
        assert_eq!(
            fs::read_to_string(t.path().join(format!("_site/fr/{name}/index.html"))).unwrap(),
            format!("[\"fr\",\"{name}\"] body"),
            "{name}"
        );
    }
}

const ADD_TO_PAGE_CFG: &str = r#"module.exports = (c) => {
  c.addBundle("sprites", { hoist: false, delayed: true });
  const add = (url, code) => c.getBundleManagers().sprites.addToPage(url, code);
"#;

/// A posthtml plugin's `addToPage` reaches the page before the `delayed` swap, on the page's
/// own run and on a feed's entry of it (#1113).
#[test]
fn add_to_page_from_a_posthtml_plugin_reaches_the_page_and_its_feed_entry() {
    if !has_node() {
        return;
    }
    let cfg = format!(
        "{ADD_TO_PAGE_CFG}{}",
        r#"  c.htmlTransformer.addPosthtmlPlugin("html", function (ctx) {
    return function (tree) { add(ctx.url, "<symbol>" + ctx.url + "</symbol>"); };
  });
  return {};
};
"#
    );
    let (t, o) = build_with(
        &with_stub(&[
            (
                "brrrty.config.rhai",
                "config.set_js_config(\"node\");\nconfig.add_plugin(\"rss\", #{ type: \"atom\", output_path: \"/feed.xml\", collection: #{ name: \"posts\" }, metadata: #{ title: \"T\", base: \"https://example.com/\" } });\n",
            ),
            ("eleventy.config.js", &cfg),
            (
                "p.njk",
                "---\ntags: posts\n---\n<svg>{% getBundle \"sprites\" %}</svg>\n",
            ),
        ]),
        &[],
    );
    let s = text(&o);
    assert!(o.status.success(), "{s}");
    let page = fs::read_to_string(t.path().join("_site/p/index.html")).expect(&s);
    assert!(page.contains("<svg><symbol>/p/</symbol></svg>"), "{page}");
    let feed = fs::read_to_string(t.path().join("_site/feed.xml")).expect(&s);
    assert!(feed.contains("&lt;symbol&gt;/p/&lt;/symbol&gt;"), "{feed}");
}

/// Pages render in parallel, so code added to another page's bundle may arrive after that page
/// is written: refused by name (#1113).
#[test]
fn add_to_page_for_another_page_is_refused_by_name() {
    if !has_node() {
        return;
    }
    let cfg = format!(
        "{ADD_TO_PAGE_CFG}{}",
        r#"  c.addShortcode("other", function () { add("/elsewhere/", "<i></i>"); return ""; });
  return {};
};
"#
    );
    let (t, o) = build_with(
        &[
            ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
            ("eleventy.config.js", &cfg),
            ("p.njk", "{% other %}\n"),
        ],
        &[],
    );
    let s = text(&o);
    assert!(!o.status.success(), "{s}");
    assert!(s.contains("addToPage") && s.contains("/elsewhere/"), "{s}");
    assert!(!t.path().join("_site/p/index.html").exists(), "{s}");
}

/// A template reads the fields of a class instance a JS filter returned; every use that only
/// JavaScript can answer refuses the page.
#[test]
fn a_class_instance_from_a_filter_refuses_what_only_javascript_can_answer() {
    if !has_node() {
        return;
    }
    const CONFIG: &str = r#"
class Base { get label() { return "l"; } }
class Entry extends Base {
  constructor(n) { super(); this.name = n; }
  shout() { return this.name; }
}
module.exports = (config) => {
  config.addFilter("entries", (t) => [new Entry(t), new Entry(t)]);
  config.addFilter("name_of", (e) => e.name);
};
"#;
    for (name, use_of) in [
        ("method", "{{ e.shout() }}"),
        ("method_read", "{% if e.shout %}y{% endif %}"),
        ("getter", "{{ e.label }}"),
        ("constructor", "{{ e.constructor }}"),
        ("print", "{{ e }}"),
        ("join", "{{ list | join(',') }}"),
        ("dump", "{{ e | dump }}"),
        ("keys", "{% for k, v in e %}{{ k }}{% endfor %}"),
        ("compare", "{% if e == list[1] %}y{% endif %}"),
        ("handback", "{{ e | name_of }}"),
    ] {
        let page = format!("{{% set list = 'a' | entries %}}{{% set e = list[0] %}}{use_of}");
        let t = site(&[
            ("brrrty.config.rhai", "config.set_js_config(\"node\");"),
            ("eleventy.config.js", CONFIG),
            ("page.njk", &page),
        ]);
        let o = run(t.path(), "build", &[]);
        let out = text(&o);
        assert_eq!(o.status.code(), Some(1), "{name}: {out}");
        assert!(out.contains("an Entry object"), "{name}: {out}");
        assert!(!t.path().join("_site/page/index.html").exists(), "{name}");
    }
}

/// 11ty 3.1.8 (brrrty/corpus `probes/formats-1196-virtual`): what a plugin adds with
/// `addTemplateFormats` and `addTemplate` joins the returned `templateFormats` list, which
/// `brrrty init` ports into the Rhai config.
#[test]
fn a_plugins_formats_and_templates_join_the_ported_template_formats() {
    if !has_node() {
        return;
    }
    let t = site(&[
        (
            "node_modules/css-plugin/index.js",
            r#"module.exports = (c) => {
  c.addTemplateFormats("css");
  c.addExtension("css", { outputFileExtension: "css", compile: async (text) => async () => text.toUpperCase() });
  c.addTemplate("v.md", "virtual\n", {});
};
"#,
        ),
        (
            ".eleventy.js",
            r#"module.exports = function (c) {
  c.addPlugin(require("css-plugin"), {});
  return { templateFormats: ["md", "njk"], dir: { input: "src" } };
};
"#,
        ),
        ("src/a.md", "md\n"),
        ("src/b.njk", "n {{ 1 + 1 }}\n"),
        ("src/c.html", "h\n"),
        ("src/x.css", "a{}\n"),
    ]);
    let o = run(t.path(), "init", &["-y"]);
    assert!(o.status.success(), "{}", text(&o));
    let rhai = fs::read_to_string(t.path().join("brrrty.config.rhai")).unwrap();
    assert!(rhai.contains("templateFormats"), "{rhai}");
    let o = run(t.path(), "build", &[]);
    assert!(o.status.success(), "{}", text(&o));
    let out = |p: &str| fs::read_to_string(t.path().join("_site").join(p)).ok();
    assert_eq!(out("x.css").as_deref(), Some("A{}\n"), "{}", text(&o));
    assert_eq!(out("v/index.html").as_deref(), Some("<p>virtual</p>\n"));
    assert!(out("a/index.html").is_some() && out("b/index.html").is_some());
    assert!(out("c/index.html").is_none());
}

/// Build `files` with `config` as `.eleventy.js` twice: read by Node as it is, and ported by
/// `brrrty init`. Both must build.
fn build_plain_and_ported(
    files: &[(&str, &str)],
) -> Vec<(&'static str, tempfile::TempDir, String)> {
    ["node", "init"]
        .into_iter()
        .map(|how| {
            let t = if how == "node" {
                let (t, o) = build_with(files, &[]);
                assert!(o.status.success(), "{how}: {}", text(&o));
                return (how, t, text(&o));
            } else {
                site(files)
            };
            let o = run(t.path(), "init", &["-y"]);
            assert!(o.status.success(), "{how}: {}", text(&o));
            let o = run(t.path(), "build", &[]);
            assert!(o.status.success(), "{how}: {}", text(&o));
            (how, t, text(&o))
        })
        .collect()
}

/// 11ty 3.1.8 (brrrty/corpus `probes/review-1224-virtual-other` and `probes/virtual-1196-edges`):
/// a virtual template in a format `templateFormats` doesn't list isn't built, with a warning that
/// names it. A file at that path is copied as it is, not a conflict.
#[test]
fn a_virtual_template_in_an_unlisted_format_is_skipped_with_a_warning() {
    if !has_node() {
        return;
    }
    let files = [
        (
            "node_modules/virtual-plugin/index.js",
            r#"module.exports = (c) => {
  c.addTemplateFormats("liquid");
  c.addTemplate("v.njk", "virtual {{ 1 + 1 }}", {});
  c.addTemplate("w.html", "w", {});
  c.addTemplate("u.txt", "u", {});
  c.addTemplate("disk.njk", "virtual", {});
  c.addTemplate("l.liquid", "l", {});
};
"#,
        ),
        (
            ".eleventy.js",
            r#"module.exports = function (c) {
  c.addPlugin(require("virtual-plugin"), {});
  return { templateFormats: ["md"], dir: { input: "src" } };
};
"#,
        ),
        ("src/a.md", "md\n"),
        ("src/disk.njk", "disk {{ 1 }}\n"),
    ];
    for (how, t, out) in build_plain_and_ported(&files) {
        let at = |p: &str| t.path().join("_site").join(p);
        for (path, page) in [
            ("v.njk", "v"),
            ("w.html", "w"),
            ("u.txt", "u"),
            ("disk.njk", "disk"),
        ] {
            assert!(!at(page).exists(), "{how}: {page}: {out}");
            assert!(out.contains(&format!("src/{path}")), "{how}: {path}: {out}");
        }
        for page in ["a", "l"] {
            assert!(at(page).join("index.html").exists(), "{how}: {page}: {out}");
        }
        assert_eq!(
            fs::read_to_string(at("disk.njk")).expect(&out),
            "disk {{ 1 }}\n",
            "{how}"
        );
    }
}

/// 11ty 3.1.8 (brrrty/corpus `probes/review-1224b-copyfmt`): a format `templateFormats` lists
/// but no engine builds is copied, and a virtual template at the path of such a file stops the
/// build. Without the file it isn't built.
#[test]
fn a_virtual_template_at_the_path_of_a_copied_format_file_stops_the_build() {
    if !has_node() {
        return;
    }
    let files = [
        (
            ".eleventy.js",
            r#"module.exports = function (c) {
  c.addTemplate("x.css", "virtual{}", {});
  c.addTemplate("y.css", "virtual{}", {});
  return { templateFormats: ["md", "css"], dir: { input: "src" } };
};
"#,
        ),
        ("src/a.md", "md\n"),
        ("src/y.css", "disk{}\n"),
    ];
    let (_t, o) = build_with(&files, &[]);
    let out = text(&o);
    assert!(!o.status.success(), "{out}");
    assert!(out.contains("has the same path as a file"), "{out}");
    assert!(out.contains("src/y.css"), "{out}");

    let (t, o) = build_with(&files[..2], &[]);
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    assert!(t.path().join("_site/a/index.html").exists(), "{out}");
    assert!(!t.path().join("_site/x.css").exists(), "{out}");
    assert!(out.contains("no engine builds"), "{out}");
    assert!(!out.contains("isn't one of the project's"), "{out}");
}

/// 11ty 3.1.8 (brrrty/corpus `probes/virtual-1196-dup`): two virtual templates with one path stop
/// the build, whether or not their format is listed.
#[test]
fn two_unlisted_virtual_templates_with_one_path_stop_the_build() {
    if !has_node() {
        return;
    }
    let (_t, o) = build_with(
        &[
            (
                ".eleventy.js",
                r#"module.exports = function (c) {
  c.addTemplate("v.njk", "1", {});
  c.addTemplate("v.njk", "2", {});
  return { templateFormats: ["md"] };
};
"#,
            ),
            ("a.md", "md\n"),
        ],
        &[],
    );
    assert!(!o.status.success(), "{}", text(&o));
    assert!(
        text(&o).contains("Virtual template conflict"),
        "{}",
        text(&o)
    );
}

/// 11ty 3.1.8 (brrrty/corpus `probes/virtual-1196-feed`): the RSS plugin's feed is a virtual
/// `.njk` template, so it isn't built either when `templateFormats` leaves `njk` out.
#[test]
fn a_feed_is_skipped_with_a_warning_when_njk_is_not_a_format() {
    if !has_node() {
        return;
    }
    let throws = "export const feedPlugin = () => { throw new Error('the package ran as JS'); };\nexport default () => { throw new Error('the package ran as JS'); };\n";
    let mut files = rss_stub("3.1.0", throws);
    files.push((
        "eleventy.config.mjs".into(),
        format!(
            "import {{ feedPlugin }} from \"@11ty/eleventy-plugin-rss\";\nexport default (c) => {{ c.addPlugin(feedPlugin, {FEED_OPTIONS}); return {{ templateFormats: [\"md\"] }}; }};\n"
        ),
    ));
    files.push(("p.md".into(), "---\ntags: posts\n---\nbody".into()));
    let (t, o) = build_files(&files, &[]);
    let s = text(&o);
    assert!(o.status.success(), "{s}");
    assert!(t.path().join("_site/p/index.html").exists(), "{s}");
    assert!(!t.path().join("_site/feed.xml").exists(), "{s}");
    assert!(s.contains("eleventy-plugin-feed-t-atom.njk"), "{s}");
}

/// With `baseHref: ""` the HTML `<base>` plugin's default base is not the one the RSS plugin's
/// own copy would have, so the two together are refused.
#[test]
fn html_base_plugin_with_an_empty_base_href_and_rss_is_refused() {
    if !has_node() {
        return;
    }
    let t = site(&[
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.add_plugin(\"rss\", #{ feed: false });\n",
        ),
        (
            "eleventy.config.js",
            "module.exports = (c) => {\n  c.addPlugin(c.resolvePlugin(\"@11ty/eleventy/html-base-plugin\"), { baseHref: \"\" });\n  return { dir: { input: \"src\" } };\n};\n",
        ),
        ("src/index.njk", "<a href=\"/a//b/\">a</a>"),
    ]);
    let o = run(t.path(), "build", &[]);
    let s = text(&o);
    assert!(!o.status.success(), "{s}");
    assert!(s.contains("baseHref"), "{s}");
    assert!(!t.path().join("_site/index.html").exists(), "{s}");
}

/// `eleventy.after` handlers are given `results` as 11ty makes them: plain objects of their own,
/// which a handler may sort or change for the handlers after it, and with the `content` the build
/// wrote, whatever a handler does to the files first.
#[test]
fn after_handlers_get_results_they_can_change_with_the_content_the_build_wrote() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            (
                "eleventy.config.js",
                r#"const fs = require("node:fs"), util = require("node:util");
module.exports = (c) => {
  c.on("afterBuild", ({ results }) => {
    for (const r of results) fs.writeFileSync(r.outputPath, "changed");
    results.sort((a, b) => (a.url < b.url ? 1 : -1));
  });
  c.on("eleventy.after", ({ results }) => {
    results[0].content += "!";
    results.push({ url: "/mine/" });
    fs.writeFileSync("seen.txt", JSON.stringify(results));
    fs.writeFileSync("proxies.txt", String([results, ...results].some((r) => util.types.isProxy(r))));
  });
  return { dir: { input: "src" } };
};
"#,
            ),
            ("src/a.md", "\u{e9} \u{1f600} \"a\"\n"),
            ("src/b.html", "\u{feff}<p>b</p>\r\n"),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    let read = |p: &str| fs::read_to_string(t.path().join(p)).unwrap();
    assert_eq!(
        read("seen.txt"),
        [
            r#"[{"inputPath":"./src/b.html","outputPath":"./_site/b/index.html","url":"/b/","content":"<p>b</p>\r\n!"},"#,
            r#"{"inputPath":"./src/a.md","outputPath":"./_site/a/index.html","url":"/a/","content":"<p>é 😀 &quot;a&quot;</p>\n"},"#,
            r#"{"url":"/mine/"}]"#,
        ]
        .concat()
    );
    assert_eq!(read("proxies.txt"), "false");
    assert_eq!(read("_site/a/index.html"), "changed");
}

/// Before Node 22.15 no hook sees whether the site's code loaded 11ty. Brrrty finds out without
/// loading it itself, and a `write` replaced from an ES module is still found.
#[test]
fn a_node_without_load_hooks_loads_11ty_only_if_the_site_does() {
    if !has_node() {
        return;
    }
    let build = |config: &str| {
        let t = site(&[
            (
                "no-hooks.cjs",
                "delete require('node:module').registerHooks;\n",
            ),
            ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
            ("package.json", r#"{"type":"module"}"#),
            (
                "node_modules/@11ty/eleventy/package.json",
                r#"{"name":"@11ty/eleventy","version":"3.1.1","type":"module","exports":"./src/Eleventy.js"}"#,
            ),
            (
                "node_modules/@11ty/eleventy/src/Eleventy.js",
                "import fs from \"node:fs\";\nfs.writeFileSync(\"loaded.txt\", \"\");\nexport default class Eleventy {\n\tasync write() {\n\t\treturn 1;\n\t}\n}\n",
            ),
            ("eleventy.config.js", config),
            ("src/index.njk", "hello {{ 'x' | twice }}"),
        ]);
        let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
            .current_dir(t.path())
            .arg("build")
            .env_remove("BRRRTY_NODE")
            .env("NODE_OPTIONS", "--require ./no-hooks.cjs")
            .output()
            .expect("run brrrty");
        (t.path().join("loaded.txt").exists(), text(&o), t)
    };
    let (loaded, said, t) = build(
        "export default (c) => {\n  c.addPlugin((c) => c.addFilter(\"twice\", (s) => s + s));\n  return { dir: { input: \"src\" } };\n};\n",
    );
    let page = fs::read_to_string(t.path().join("_site/index.html"));
    assert_eq!(page.unwrap_or_default(), "hello xx", "{said}");
    assert!(!loaded, "11ty was loaded: {said}");

    let (loaded, said, _t) = build(
        "import Eleventy from \"@11ty/eleventy\";\nexport default (c) => {\n  Eleventy.prototype.write = async function () {\n    return 2;\n  };\n  c.addFilter(\"twice\", (s) => s + s);\n  return { dir: { input: \"src\" } };\n};\n",
    );
    assert!(loaded, "{said}");
    assert!(
        said.contains("a plugin that wraps Eleventy's `write` from an ES module"),
        "{said}"
    );
}

/// 11ty's `Eleventy` class can't be there without the CommonJS packages it imports. With none of
/// them in the `require` cache, nothing replaced `write`, and no script list is needed to say so.
#[test]
fn a_node_without_load_hooks_lists_no_scripts_to_rule_out_a_replaced_write() {
    if !has_node() {
        return;
    }
    let build = |config: &str| {
        let t = site(&[
            (
                "no-hooks.cjs",
                "delete require('node:module').registerHooks;\n",
            ),
            ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
            ("package.json", r#"{"type":"module"}"#),
            (
                "node_modules/@11ty/recursive-copy/package.json",
                r#"{"name":"@11ty/recursive-copy","version":"4.0.0"}"#,
            ),
            (
                "node_modules/@11ty/recursive-copy/index.js",
                "module.exports = 1;\n",
            ),
            (
                "node_modules/@11ty/eleventy/package.json",
                r#"{"name":"@11ty/eleventy","version":"3.1.1","type":"module","exports":"./src/Eleventy.js"}"#,
            ),
            (
                "node_modules/@11ty/eleventy/src/Eleventy.js",
                "import fs from \"node:fs\";\nimport {\n\tcopy,\n} from \"./TemplateWriter.js\";\nfs.writeFileSync(\"loaded.txt\", \"\");\nexport default class Eleventy {\n\tasync write() {\n\t\treturn copy;\n\t}\n}\n",
            ),
            (
                "node_modules/@11ty/eleventy/src/TemplateWriter.js",
                "import copy from \"@11ty/recursive-copy\";\nexport { copy };\n",
            ),
            ("eleventy.config.js", config),
            ("src/index.njk", "hello {{ 'x' | twice }}"),
        ]);
        let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
            .current_dir(t.path())
            .args(["build", "--no-order-check"])
            .env_remove("BRRRTY_NODE")
            .env("NODE_OPTIONS", "--require ./no-hooks.cjs")
            .env("BRRRTY_JS_TRACE", "1")
            .output()
            .expect("run brrrty");
        (t.path().join("loaded.txt").exists(), text(&o), t)
    };
    let (loaded, said, t) = build(
        "export default (c) => {\n  c.addFilter(\"twice\", (s) => s + s);\n  return { dir: { input: \"src\" } };\n};\n",
    );
    let page = fs::read_to_string(t.path().join("_site/index.html"));
    assert_eq!(page.unwrap_or_default(), "hello xx", "{said}");
    assert!(!loaded, "11ty was loaded: {said}");
    assert!(!said.contains("the inspector listed"), "{said}");

    let (loaded, said, _t) = build(
        "export default async (c) => {\n  const { default: Eleventy } = await import(\"@11ty/eleventy\");\n  Eleventy.prototype.write = async function () {\n    return 2;\n  };\n  c.addFilter(\"twice\", (s) => s + s);\n  return { dir: { input: \"src\" } };\n};\n",
    );
    assert!(loaded, "{said}");
    assert!(
        said.contains("a plugin that wraps Eleventy's `write` from an ES module"),
        "{said}"
    );
}

/// Listing what is loaded takes long once all of 11ty is. Where a package only 11ty uses is in the
/// `require` cache, the config's functions run without it.
#[test]
fn a_node_without_load_hooks_lists_no_scripts_where_the_config_loaded_11ty() {
    if !has_node() {
        return;
    }
    let t = site(&[
        (
            "no-hooks.cjs",
            "delete require('node:module').registerHooks;\n",
        ),
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        ("package.json", r#"{"type":"module"}"#),
        (
            "node_modules/@11ty/recursive-copy/package.json",
            r#"{"name":"@11ty/recursive-copy","version":"4.0.0"}"#,
        ),
        (
            "node_modules/@11ty/recursive-copy/index.js",
            "module.exports = 1;\n",
        ),
        (
            "node_modules/@11ty/eleventy/package.json",
            r#"{"name":"@11ty/eleventy","version":"3.1.1","type":"module","exports":"./src/Eleventy.js"}"#,
        ),
        (
            "node_modules/@11ty/eleventy/src/Eleventy.js",
            "import copy from \"@11ty/recursive-copy\";\nexport default class Eleventy {\n\tasync write() {\n\t\treturn copy;\n\t}\n}\n",
        ),
        (
            "eleventy.config.js",
            "import \"@11ty/eleventy\";\nexport default (c) => {\n  c.addPlugin((c) => c.addFilter(\"twice\", (s) => s + s));\n  return { dir: { input: \"src\" } };\n};\n",
        ),
        ("src/index.njk", "hello {{ 'x' | twice }}"),
    ]);
    let build = |args: &[&str]| {
        let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
            .current_dir(t.path())
            .arg("build")
            .args(args)
            .env_remove("BRRRTY_NODE")
            .env("NODE_OPTIONS", "--require ./no-hooks.cjs")
            .env("BRRRTY_JS_TRACE", "1")
            .output()
            .expect("run brrrty");
        assert!(o.status.success(), "{}", text(&o));
        text(&o)
    };
    let listed = "the inspector listed";
    let said = build(&[]);
    let (config, rest) = said
        .split_once("the config and its plugins ran")
        .unwrap_or_else(|| panic!("{said}"));
    assert!(!config.contains(listed), "{said}");
    assert!(rest.contains(listed), "for the record: {said}");
    let said = build(&["--no-order-check"]);
    assert!(!said.contains(listed), "no record is kept: {said}");
}

/// Every file under `_site`, with its text.
fn site_files(dir: &Path) -> Vec<(String, String)> {
    fn walk(at: &Path, root: &Path, out: &mut Vec<(String, String)>) {
        for e in fs::read_dir(at).into_iter().flatten().flatten() {
            let path = e.path();
            if path.is_dir() {
                walk(&path, root, out);
            } else {
                let rel = path.strip_prefix(root).unwrap().to_string_lossy();
                out.push((rel.replace('\\', "/"), fs::read_to_string(&path).unwrap()));
            }
        }
    }
    let root = dir.join("_site");
    let mut out = Vec::new();
    walk(&root, &root, &mut out);
    out.sort();
    out
}

fn pages(expected: &[(&str, &str)]) -> Vec<(String, String)> {
    expected
        .iter()
        .map(|(p, t)| (p.to_string(), t.to_string()))
        .collect()
}

/// 11ty 3.1.8 (brrrty/corpus `probes/review-1224-virtual-layout`): a virtual template in the
/// includes folder is a layout like any file there, and writes no page of its own.
#[test]
fn a_virtual_layout_is_used_and_not_written() {
    if !has_node() {
        return;
    }
    let files = [
        (
            "node_modules/css-plugin/index.js",
            r#"module.exports = (c) => {
  c.addTemplate('_includes/l.njk', '<b>{{ content | safe }}</b>', {});
  c.addTemplate('v.md', 'virtual', { layout: 'l.njk' });
};
"#,
        ),
        (
            ".eleventy.js",
            r#"module.exports = function (c) {
  c.addPlugin(require("css-plugin"), {});
  return { templateFormats: ["md", "njk"], dir: { input: "src" } };
};
"#,
        ),
        ("src/a.md", "md\n"),
        ("src/b.njk", "n\n"),
    ];
    for (how, t, out) in build_plain_and_ported(&files) {
        assert_eq!(
            site_files(t.path()),
            pages(&[
                ("a/index.html", "<p>md</p>\n"),
                ("b/index.html", "n\n"),
                ("v/index.html", "<b><p>virtual</p>\n</b>"),
            ]),
            "{how}: {out}"
        );
    }
}

/// 11ty 3.1.8 (brrrty/corpus `probes/1227-layouts-dir`): with a separate `dir.layouts`, the
/// virtual layout is found there, and neither folder's virtual templates are written.
#[test]
fn a_virtual_layout_in_a_separate_layouts_folder_is_used_and_not_written() {
    if !has_node() {
        return;
    }
    let files = [
        (
            ".eleventy.js",
            r#"module.exports = function (c) {
  c.addTemplate('_layouts/l.njk', '<b>{{ content | safe }}</b>', {});
  c.addTemplate('_includes/i.njk', '<i>{{ content | safe }}</i>', {});
  c.addTemplate('v.md', 'virtual', { layout: 'l.njk' });
  return { templateFormats: ["md", "njk"], dir: { input: "src", layouts: "_layouts" } };
};
"#,
        ),
        ("src/a.md", "md\n"),
    ];
    for (how, t, out) in build_plain_and_ported(&files) {
        assert_eq!(
            site_files(t.path()),
            pages(&[
                ("a/index.html", "<p>md</p>\n"),
                ("v/index.html", "<b><p>virtual</p>\n</b>"),
            ]),
            "{how}: {out}"
        );
    }
}

/// 11ty 3.1.8 (brrrty/corpus `probes/1227-lookup` and `probes/1227-order`): a virtual layout is
/// looked up as a file is (aliases, bare names, chains, front matter under its data).
#[test]
fn virtual_layouts_are_looked_up_like_files() {
    if !has_node() {
        return;
    }
    let mut files = vec![(
        ".eleventy.js",
        r#"module.exports = function (c) {
  c.addTemplate('_includes/bare.njk', '<bare>{{ content | safe }}{{ t }}</bare>', { t: 'data' });
  c.addTemplate('_includes/fm.njk', '---\nf: front\nlayout: disk.njk\n---\n<fm>{{ content | safe }}{{ f }}</fm>', {});
  c.addTemplate('_includes/top.njk', '<top>{{ content | safe }}</top>', {});
  c.addTemplate('_includes/sub/deep.liquid', '<deep>{{ content }}</deep>', {});
  c.addTemplate('_includes/md.md', '# h\n\n{{ content }}', {});
  c.addTemplate('./_includes/y.md', 'virtual-y:{{ content }}', {});
  c.addTemplate('_includes/both.njk', '---\na: front\nb: front\n---\n{{ a }} {{ b }} {{ content | safe }}', { b: 'object' });
  c.addLayoutAlias('al', 'top.njk');
  return { templateFormats: ["md", "njk"], dir: { input: "src" } };
};
"#
        .to_string(),
    )];
    files.push((
        "src/_includes/disk.njk",
        "<disk>{{ content | safe }}</disk>\n".into(),
    ));
    files.push((
        "src/_includes/under.njk",
        "---\nlayout: top.njk\n---\n<under>{{ content | safe }}</under>\n".into(),
    ));
    files.push((
        "src/_includes/y.njk",
        "disk-y:{{ content | safe }}\n".into(),
    ));
    let layouts = [
        ("p1", "bare"),
        ("p2", "bare.njk"),
        ("p3", "fm.njk"),
        ("p4", "under.njk"),
        ("p5", "al"),
        ("p7", "sub/deep.liquid"),
        ("p8", "md.md"),
        ("y", "y"),
        ("z", "both.njk"),
    ];
    let sources: Vec<(String, String)> = layouts
        .iter()
        .map(|(p, l)| {
            (
                format!("src/{p}.md"),
                format!("---\nlayout: {l}\n---\npage {p}\n"),
            )
        })
        .collect();
    let all: Vec<(&str, &str)> = files
        .iter()
        .map(|(p, t)| (*p, t.as_str()))
        .chain(sources.iter().map(|(p, t)| (p.as_str(), t.as_str())))
        .collect();
    for (how, t, out) in build_plain_and_ported(&all) {
        assert_eq!(
            site_files(t.path()),
            pages(&[
                ("p1/index.html", "<bare><p>page p1</p>\ndata</bare>"),
                ("p2/index.html", "<bare><p>page p2</p>\ndata</bare>"),
                (
                    "p3/index.html",
                    "<disk><fm><p>page p3</p>\nfront</fm></disk>\n"
                ),
                (
                    "p4/index.html",
                    "<top><under><p>page p4</p>\n</under>\n</top>"
                ),
                ("p5/index.html", "<top><p>page p5</p>\n</top>"),
                ("p7/index.html", "<deep><p>page p7</p>\n</deep>"),
                ("p8/index.html", "<h1>h</h1>\n<p>page p8</p>\n"),
                ("y/index.html", "<p>virtual-y:<p>page y</p></p>\n"),
                ("z/index.html", "front object <p>page z</p>\n"),
            ]),
            "{how}: {out}"
        );
    }
}

/// 11ty 3.1.8 (brrrty/corpus `probes/1227-same-path` and `probes/1227-unlisted`): a virtual
/// layout wins over a file at its path, in a listed format or not, with nothing to warn about.
#[test]
fn a_virtual_layout_wins_over_the_file_at_its_path() {
    if !has_node() {
        return;
    }
    for formats in [r#"["md", "njk"]"#, r#"["md"]"#] {
        let config = format!(
            r#"module.exports = function (c) {{
  c.addTemplate('_includes/l.njk', '<virtual>{{{{ content | safe }}}}</virtual>', {{}});
  c.addTemplate('_includes/inc.njk', 'virtual', {{}});
  return {{ templateFormats: {formats}, dir: {{ input: "src" }} }};
}};
"#
        );
        let files = [
            (".eleventy.js", config.as_str()),
            ("src/_includes/l.njk", "<disk>{{ content | safe }}</disk>\n"),
            ("src/_includes/inc.njk", "disk\n"),
            ("src/a.md", "---\nlayout: l.njk\n---\nmd\n"),
        ];
        for (how, t, out) in build_plain_and_ported(&files) {
            assert_eq!(
                site_files(t.path()),
                pages(&[("a/index.html", "<virtual><p>md</p>\n</virtual>")]),
                "{how} {formats}: {out}"
            );
            assert!(!out.contains("addTemplate"), "{how} {formats}: {out}");
        }
    }
}

/// 11ty 3.1.8 (brrrty/corpus `probes/review-1339b-both-js` and `probes/review-1339b-jsfm`): a
/// virtual layout's `---js` front matter is its own, never that of the file it replaces, whose
/// code doesn't run.
#[test]
fn a_virtual_layout_has_its_own_js_front_matter() {
    if !has_node() {
        return;
    }
    let files = [
        (
            ".eleventy.js",
            r#"module.exports = function (c) {
  c.addTemplate('_includes/l.njk', '---js\n{ z: "VIRT" }\n---\n<v>{{ content | safe }}{{ z }}</v>', {});
  c.addTemplate('_includes/m.njk', '---js\n{ z: 1 }\n---\n<m>{{ content | safe }}{{ z }}</m>', {});
  c.addTemplate('_includes/n.njk', '<n>{{ content | safe }}{{ z }}</n>', {});
  return { templateFormats: ["md", "njk"], dir: { input: "src" } };
};
"#,
        ),
        (
            "src/_includes/l.njk",
            "---js\n{ z: \"DISK\", ran: console.log(\"DISK RAN\") }\n---\n<d>",
        ),
        (
            "src/_includes/n.njk",
            "---js\n{ z: \"DISK\", layout: \"nope\" }\n---\n<d>",
        ),
        ("src/a.md", "---\nlayout: l.njk\n---\nx\n"),
        ("src/b.md", "---\nlayout: m.njk\n---\nx\n"),
        ("src/c.md", "---\nlayout: n.njk\n---\nx\n"),
    ];
    for (how, t, out) in build_plain_and_ported(&files) {
        assert_eq!(
            site_files(t.path()),
            pages(&[
                ("a/index.html", "<v><p>x</p>\nVIRT</v>"),
                ("b/index.html", "<m><p>x</p>\n1</m>"),
                ("c/index.html", "<n><p>x</p>\n</n>"),
            ]),
            "{how}: {out}"
        );
        assert!(!out.contains("DISK RAN"), "{how}: {out}");
    }
}

/// 11ty 3.1.8 (brrrty/corpus `probes/review-1339c-yaml-same` and `probes/review-1339c-yaml-alone`):
/// the config's own YAML parser reads the virtual layout's text, with or without a file there.
#[test]
fn a_virtual_layout_is_read_by_the_configs_yaml_parser() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (c) {
  c.setFrontMatterParsingOptions({ engines: { yaml: (s) => ({ z: "P:" + s.trim() }) } });
  c.addTemplate('_includes/l.njk', '---\nz: VIRT\n---\n<v>{{ content | safe }}{{ z }}</v>', {});
  return { templateFormats: ["md", "njk"], dir: { input: "src" } };
};
"#;
    let alone = [
        (".eleventy.js", config),
        (
            "src/src.11tydata.js",
            "module.exports = { layout: \"l.njk\" };\n",
        ),
        ("src/a.md", "x\n"),
    ];
    let mut same = alone.to_vec();
    same.push(("src/_includes/l.njk", "---\nz: DISK\n---\n<d>"));
    for files in [&same[..], &alone[..]] {
        for (how, t, out) in build_plain_and_ported(files) {
            assert_eq!(
                site_files(t.path()),
                pages(&[("a/index.html", "<v><p>x</p>\nP:z: VIRT</v>")]),
                "{how}: {out}"
            );
        }
    }
}

/// Builds one page of `body` in a site with `config` and three posts, and gives what the build said
/// and the page, if it was written.
fn build_with_posts(
    config: &str,
    page: &str,
    body: &str,
) -> (std::process::Output, Option<String>) {
    let t = site(&[
        ("brrrty.config.rhai", "config.set_js_config(\"node\");"),
        ("eleventy.config.js", config),
        (page, body),
        (
            "p/one.md",
            "---\ntitle: one\nrank: 2\ntags: post\ndate: 2020-01-01\n---\n",
        ),
        (
            "p/two.md",
            "---\ntitle: two\nrank: 3\ntags: post\ndate: 2020-01-02\n---\n",
        ),
        (
            "p/three.md",
            "---\ntitle: three\nrank: 1\ntags: post\ndate: 2020-01-03\n---\n",
        ),
    ]);
    let o = run(t.path(), "build", &[]);
    let html = fs::read_to_string(t.path().join("_site/page/index.html")).ok();
    (o, html)
}

/// What keeps values between its calls, and what changes them.
const KEEPS: &str = r#"
const reg = [];
const plain = { v: "p1" };
class Box { constructor() { this.v = "c1"; } }
const box = new Box();
const marks = [{ t: "a" }];
const frozen = Object.freeze({ items: ["a"] });
const inList = [Object.freeze({ items: ["a"] })];
let n = 1;
const getter = { get v() { return n; } };
const deepGetter = { get v() { return { n }; } };
const map = new Map([["a", 1]]);
const date = new Date(0);
const m = {};
const memo = {};
module.exports = (c) => {
  c.addFilter("reg", (t) => { reg.push({ name: t }); return reg; });
  c.addFilter("plain", (t) => { if (t === "set") plain.v = "new"; return plain; });
  c.addFilter("box", (t) => { if (t === "set") box.v = "new"; return box; });
  c.addFilter("marks", () => marks);
  c.addShortcode("mark", () => { marks[0].s = "!"; return ""; });
  c.addAsyncFilter("later", async (t) => { await new Promise((r) => setTimeout(r, 5)); if (t === "set") plain.v = "new"; return plain; });
  c.addFilter("frozen", () => frozen);
  c.addShortcode("pushFrozen", () => { frozen.items.push("b"); return ""; });
  c.addFilter("inList", () => inList);
  c.addShortcode("pushInList", () => { inList[0].items.push("b"); return ""; });
  c.addFilter("getter", () => getter);
  c.addFilter("deepGetter", () => deepGetter);
  c.addShortcode("bump", () => { n++; return ""; });
  c.addFilter("map", () => map);
  c.addShortcode("setMap", () => { map.set("a", 2); return ""; });
  c.addFilter("date", () => date);
  c.addShortcode("setDate", () => { date.setTime(86400000); return ""; });
  c.addFilter("fresh", (i) => { memo.last = i; return { i }; });
  c.addFilter("many", (i) => { memo.last = i; return Array.from({ length: 1000 }, (_, k) => ({ k, i })); });
  c.addFilter("tagged", (l, k) => (m[k] ??= l.filter((p) => p.data.rank > 0)));
  c.addFilter("byRank", (l) => l.sort((a, b) => b.data.rank - a.data.rank));
  c.addFilter("sortMemo", (how) => { m.x.sort((a, b) => b.data.rank - a.data.rank); return how; });
  c.addFilter("withText", (l, s) => l.map((p) => p.data.title).join() + "/" + s);
  c.addFilter("titles", (l) => l.map((p) => p.data.title).join());
  c.addShortcode("sortit", () => { m.x.sort((a, b) => (a.data.title < b.data.title ? -1 : 1)); return ""; });
  c.addFilter("cards", (l, k) => (m[k] ??= l.map((p) => ({ t: p.data.title, r: p.data.rank, in: [1, 2] }))));
  c.addFilter("cr", (l) => l.sort((a, b) => b.r - a.r));
  c.addFilter("showc", (l) => l.map((x) => x.t + (x.s ?? "") + x.in.join("")).join());
  c.addShortcode("markall", (s) => { m.x.forEach((x) => { x.s = s; }); return ""; });
  c.addShortcode("turnall", () => { m.x.forEach((x) => { x.in.reverse(); }); return ""; });
};
"#;

/// A function changes a list or object it keeps after the template was given it: 11ty's template
/// holds the same object and shows the change, which Brrrty's copy can't (#1174).
#[test]
fn a_change_to_a_kept_value_a_page_already_has_is_refused() {
    if !has_node() {
        return;
    }
    for (name, page, body) in [
        (
            "reg",
            "page.njk",
            "{% set l = 'a' | reg %}{{ l.length }}{% set m = 'b' | reg %}{{ m.length }}{{ m[1].name }}|{{ l.length }}",
        ),
        (
            "ztouchplain",
            "page.njk",
            "{% set a = 'get' | plain %}{{ a.v }}{% set b = 'set' | plain %}{{ a.v }}",
        ),
        (
            "touch",
            "page.njk",
            "{% set a = 'get' | box %}{{ a.v }}{% set b = 'set' | box %}{{ a.v }}",
        ),
        (
            "shortcode",
            "page.njk",
            "{% set a = 1 | marks %}{% mark %}{{ a[0].s }}",
        ),
        (
            "liquid",
            "page.liquid",
            "{% assign a = 'get' | plain %}{{ a.v }}{% assign b = 'set' | plain %}{{ a.v }}",
        ),
        (
            "liquid shortcode",
            "page.liquid",
            "{% assign a = 1 | marks %}{% mark %}{{ a[0].s }}",
        ),
        (
            "async",
            "page.njk",
            "{% set a = 'get' | later %}{{ a.v }}{% set b = 'set' | later %}{{ a.v }}",
        ),
        (
            "async liquid",
            "page.liquid",
            "{% assign a = 'get' | later %}{{ a.v }}{% assign b = 'set' | later %}{{ a.v }}",
        ),
        (
            "frozen",
            "page.njk",
            "{% set a = 1 | frozen %}{% pushFrozen %}{{ a.items.length }}",
        ),
        (
            "frozen in a kept list",
            "page.njk",
            "{% set a = 1 | inList %}{% pushInList %}{{ a[0].items.length }}",
        ),
        (
            "getter",
            "page.njk",
            "{% set a = 1 | getter %}{{ a.v }}{% bump %}{{ a.v }}",
        ),
        (
            "getter that makes an object",
            "page.njk",
            "{% set a = 1 | deepGetter %}{{ a.v.n }}{% bump %}{{ a.v.n }}",
        ),
        (
            "map",
            "page.njk",
            "{% set a = 1 | map %}{% setMap %}{{ a | dump }}",
        ),
        (
            "date",
            "page.njk",
            "{% set a = 1 | date %}{% setDate %}{{ a }}",
        ),
        (
            "before many others",
            "page.njk",
            "{% set a = 'get' | plain %}{% for i in range(400) %}{% set x = i | fresh %}{% endfor %}{% set b = 'set' | plain %}{{ a.v }}",
        ),
        (
            "before more than is held",
            "page.njk",
            "{% set a = 'get' | plain %}{% for i in range(250) %}{% set x = i | many %}{% endfor %}{% set b = 'set' | plain %}{{ a.v }}",
        ),
        (
            "loop, then a filter in an argument",
            "page.njk",
            "{% for p in collections.post | tagged('x') %}{{ p.data.title }},{% endfor %};{{ collections.post | tagged('x') | withText('rank' | sortMemo) }}",
        ),
        (
            "a shortcode sorts",
            "page.njk",
            "{% set x = collections.post | tagged('x') | byRank %}{% sortit %}{{ x | titles }}",
        ),
        (
            "a shortcode sets a field",
            "page.njk",
            "{% set x = collections.post | cards('x') | cr %}{% markall 'b' %}{{ x | showc }}",
        ),
        (
            "a shortcode turns nested lists",
            "page.njk",
            "{% set x = collections.post | cards('x') | cr %}{% turnall %}{{ x | showc }}",
        ),
    ] {
        let (o, html) = build_with_posts(KEEPS, page, body);
        let out = text(&o);
        assert_eq!(o.status.code(), Some(1), "{name}: {out}{html:?}");
        assert!(out.contains("was given before"), "{name}: {out}");
        assert_eq!(html, None, "{name}");
    }
}

/// What a call costs doesn't grow with what its page was given before, and a change is still found
/// where it isn't looked for after every call (#1174).
#[test]
fn a_call_compares_no_more_when_its_page_was_given_much() {
    if !has_node() {
        return;
    }
    const CONFIG: &str = r#"
const kept = Array.from({ length: 30000 }, (_, k) => ({ k }));
let n = 0;
module.exports = (c) => {
  c.addFilter("kept", () => kept);
  c.addShortcode("id", () => { n++; return ""; });
  c.addShortcode("change", () => { kept[7].k = "new"; return ""; });
};
"#;
    let body = |last: &str| {
        format!(
            "{{% set l = 1 | kept %}}{{% for i in range(300) %}}{{% id %}}{{% endfor %}}{last}{{{{ l[7].k }}}}"
        )
    };
    let build = |body: String| {
        let t = site(&[
            ("brrrty.config.rhai", "config.set_js_config(\"node\");"),
            ("eleventy.config.js", CONFIG),
            ("page.njk", &body),
        ]);
        let o = std::process::Command::new(env!("CARGO_BIN_EXE_brrrty"))
            .arg("build")
            .current_dir(t.path())
            .env("BRRRTY_JS_TRACE", "1")
            .output()
            .unwrap();
        let html = fs::read_to_string(t.path().join("_site/page/index.html")).ok();
        (o, html)
    };
    let (o, html) = build(body(""));
    let out = text(&o);
    assert_eq!(html.as_deref(), Some("7"), "{out}");
    let compared: u64 = out
        .lines()
        .find_map(|l| {
            l.split_once("what pages were given was compared: ")?
                .1
                .split(' ')
                .next()?
                .parse()
                .ok()
        })
        .unwrap_or_else(|| panic!("{out}"));
    // After every call it would be 300 times the 90,000 values there are.
    assert!(compared < 400_000, "{compared}");
    let (o, html) = build(body("{% change %}"));
    let out = text(&o);
    assert_eq!(o.status.code(), Some(1), "{out}");
    assert!(out.contains("was given before"), "{out}");
    assert_eq!(html, None);
}

/// Another page's call changes a list this page has, which 11ty does when this page is done. Where
/// Brrrty can't tell whose call it was, the build runs again and looks after each (#1174).
#[test]
fn another_pages_change_to_a_large_kept_list_is_no_reason_to_refuse() {
    if !has_node() {
        return;
    }
    const CONFIG: &str = r#"
const kept = Array.from({ length: 30000 }, (_, k) => k);
let n = 0;
module.exports = (c) => {
  c.addFilter("up", () => kept.sort((a, b) => a - b));
  c.addFilter("down", () => kept.sort((a, b) => b - a));
  c.addAsyncShortcode("wait", async () => { n++; await new Promise((r) => setTimeout(r, 20)); return ""; });
};
"#;
    let page = |how: &str| {
        format!("{{% set l = 1 | {how} %}}{{% wait %}}{{% wait %}}{{% wait %}}{{{{ l[0] }}}}")
    };
    let (up, down) = (page("up"), page("down"));
    let t = site(&[
        ("brrrty.config.rhai", "config.set_js_config(\"node\");"),
        ("eleventy.config.js", CONFIG),
        ("a.njk", &up),
        ("b.njk", &down),
        ("c.njk", &up),
        ("d.njk", &down),
    ]);
    let o = run(t.path(), "build", &[]);
    assert!(o.status.success(), "{}", text(&o));
    for (p, first) in [("a", "0"), ("b", "29999"), ("c", "0"), ("d", "29999")] {
        assert_eq!(
            fs::read_to_string(t.path().join(format!("_site/{p}/index.html"))).unwrap(),
            first,
            "{p}"
        );
    }
}

/// The same where the change is the waiting call's own, before it waits or after (#1174).
#[test]
fn a_waiting_calls_own_change_is_refused_while_other_pages_calls_run() {
    if !has_node() {
        return;
    }
    const CONFIG: &str = r#"
const kept = Array.from({ length: 30000 }, (_, k) => k);
const mine = [{ v: "old" }];
const wait = () => new Promise((r) => setTimeout(r, 20));
module.exports = (c) => {
  c.addFilter("up", () => kept.sort((a, b) => a - b));
  c.addFilter("down", () => kept.sort((a, b) => b - a));
  c.addFilter("mine", () => mine);
  c.addAsyncShortcode("wait", async () => { await wait(); return ""; });
  c.addAsyncShortcode("first", async () => { mine[0].v = "new"; await wait(); return ""; });
  c.addAsyncShortcode("last", async () => { await wait(); mine[0].v = "new"; return ""; });
};
"#;
    let other =
        |how: &str| format!("{{% set l = 1 | {how} %}}{{% wait %}}{{% wait %}}{{{{ l[0] }}}}");
    let (up, down) = (other("up"), other("down"));
    for change in ["first", "last"] {
        let page = format!(
            "{{% set l = 1 | up %}}{{% set m = 1 | mine %}}{{% {change} %}}{{{{ m[0].v }}}}"
        );
        let t = site(&[
            ("brrrty.config.rhai", "config.set_js_config(\"node\");"),
            ("eleventy.config.js", CONFIG),
            ("a.njk", &page),
            ("b.njk", &down),
            ("c.njk", &up),
            ("d.njk", &down),
        ]);
        let o = run(t.path(), "build", &[]);
        let out = text(&o);
        assert_eq!(o.status.code(), Some(1), "{change}: {out}");
        assert!(
            !t.path().join("_site/a/index.html").exists(),
            "{change}: {out}"
        );
    }
}

/// A kept list that nothing changes while a page has it still builds, as does one that grows from
/// page to page: each page has it only as it was for that page.
#[test]
fn a_kept_value_that_no_later_call_of_the_page_changes_builds() {
    if !has_node() {
        return;
    }
    const CONFIG: &str = r#"
const kept = [{ name: "k" }];
const memo = {};
module.exports = (c) => {
  c.addFilter("kept", () => kept);
  c.addFilter("memo", (k) => (memo[k] ??= { k, list: [k] }));
};
"#;
    let page = "{% set l = 1 | kept %}{{ l.length }}{% set m = 'x' | memo %}{% set n = 'y' | memo %}{% set o = 'x' | memo %}{{ m.list[0] }}{{ n.list[0] }}{{ o.k }}{{ (2 | kept)[0].name }}";
    let t = site(&[
        ("brrrty.config.rhai", "config.set_js_config(\"node\");"),
        ("eleventy.config.js", CONFIG),
        ("a.njk", page),
        ("b.njk", page),
    ]);
    let o = run(t.path(), "build", &[]);
    assert!(o.status.success(), "{}", text(&o));
    for p in ["a", "b"] {
        assert_eq!(
            fs::read_to_string(t.path().join(format!("_site/{p}/index.html"))).unwrap(),
            "1xyxk"
        );
    }
}

/// 11ty's `renderTransforms` without a base URL, or with one that isn't a full URL, runs the
/// site's transforms, and the HTML `<base>` step as on a written page: with the plugin's own base,
/// if there is one (#1353). Every line is real 11ty 3.1.8's.
#[test]
fn render_transforms_without_a_base_url_uses_the_html_base_plugins_own() {
    if !has_node() {
        return;
    }
    let plugin = |options: &str| {
        format!("  c.addPlugin(c.resolvePlugin(\"@11ty/eleventy/html-base-plugin\"){options});\n")
    };
    // The plugin, what the config returns, and the first link with: no base, `""`, `/`, `/x/`.
    let cases = [
        (String::new(), "", ["/a//b/", "/a//b/", "/a//b/", "/a//b/"]),
        (plugin(""), "", ["/a//b/", "/a//b/", "/a/b/", "/x/a/b/"]),
        (
            plugin(""),
            "pathPrefix: \"/blog/\", ",
            ["/blog/a/b/", "/blog/a/b/", "/a/b/", "/x/a/b/"],
        ),
        (
            plugin(", { baseHref: \"\" }"),
            "",
            ["/a/b/", "/a/b/", "/a/b/", "/x/a/b/"],
        ),
    ];
    for (plugin, returned, links) in cases {
        let config = format!(
            "module.exports = (c) => {{\n{plugin}  c.addTransform(\"where\", function (content) {{\n    return `${{content}}|${{this.page.url}}|${{typeof this.baseHref}} ${{this.baseHref}}`;\n  }});\n  return {{ {returned}dir: {{ input: \"src\" }} }};\n}};\n"
        );
        let (t, o) = build_with(
            &[
                ("eleventy.config.js", &config),
                (
                    "src/post.html",
                    "---\ntags: post\n---\n<a href=\"/a//b/\">a</a>",
                ),
                (
                    "src/feed.njk",
                    "---\npermalink: /feed.xml\neleventyExcludeFromCollections: true\n---\n{% for post in collections.post %}{% set page2 = post.data.page %}{{ post.content | renderTransforms(page2) | safe }}\n{{ post.content | renderTransforms(page2, \"\") | safe }}\n{{ post.content | renderTransforms(page2, \"/\") | safe }}\n{{ post.content | renderTransforms(page2, \"/x/\") | safe }}\n{% endfor %}",
                ),
            ],
            &[],
        );
        let s = text(&o);
        assert!(o.status.success(), "{plugin}{returned}: {s}");
        let feed = fs::read_to_string(t.path().join("_site/feed.xml")).unwrap();
        let bases = ["undefined undefined", "string ", "string /", "string /x/"];
        let mut want: Vec<String> = links
            .iter()
            .zip(bases)
            .map(|(link, base)| format!("<a href=\"{link}\">a</a>|/post/|{base}"))
            .collect();
        // The feed's own page goes through the transform too.
        want.push("|/feed.xml|undefined undefined".to_string());
        assert_eq!(feed, want.join("\n"), "{plugin}{returned}");
    }
}

/// 11ty hands the transforms what the filter was given as it is, `undefined` too. Brrrty's take
/// text, so anything else is refused, not turned into the word "undefined".
#[test]
fn render_transforms_on_what_is_not_text_is_refused_by_name() {
    if !has_node() {
        return;
    }
    for (given, named) in [
        ("undefined", "undefined"),
        ("null", "null"),
        ("5", "a number"),
    ] {
        let page = format!(
            "module.exports = class {{\n  data() {{ return {{ permalink: \"/x.html\" }}; }}\n  async render() {{ return \"r:\" + (await this.renderTransforms({given})); }}\n}};\n"
        );
        let (t, o) = build_with(
            &[
                (
                    "eleventy.config.js",
                    "module.exports = (c) => {\n  c.addTransform(\"t\", (content) => `[${typeof content}]`);\n};\n",
                ),
                ("x.11ty.js", &page),
            ],
            &[],
        );
        let s = text(&o);
        assert!(!o.status.success(), "{given}: {s}");
        assert!(
            s.contains("renderTransforms") && s.contains(&format!("given {named}")),
            "{given}: {s}"
        );
        assert!(!t.path().join("_site/x.html").exists(), "{given}");
    }
}

/// A site whose shortcode makes a folder in the output folder without `recursive`, built from a
/// clean output folder. What it throws is the page's text.
fn makes_a_folder(passthrough: &str, folder: &str) -> tempfile::TempDir {
    let config = format!(
        r#"const fs = require('fs');
module.exports = function (c) {{
  {passthrough}
  c.on('eleventy.before', () => fs.writeFileSync('before.txt', String(fs.existsSync('_site'))));
  c.addShortcode('makes', () => {{
    try {{ fs.mkdirSync('{folder}'); return 'made'; }} catch (e) {{ return e.code; }}
  }});
}};
"#
    );
    site(&[
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        ("eleventy.config.js", &config),
        ("index.njk", "{% makes %}"),
        ("public/a.txt", "a"),
    ])
}

#[test]
fn a_passthrough_target_has_its_parent_folder_before_pages_render() {
    if !has_node() {
        return;
    }
    // 11ty 3.1.8 makes these before any template renders (corpus probes `mkdir*-1280-*`).
    for (passthrough, folder) in [
        ("c.addPassthroughCopy('public');", "_site/made"),
        (
            "c.addPassthroughCopy({ 'public/a.txt': 'img/a.txt' });",
            "_site/img/made",
        ),
        (
            "c.addPassthroughCopy({ public: 'one/two' });",
            "_site/one/made",
        ),
    ] {
        let t = makes_a_folder(passthrough, folder);
        let o = run(t.path(), "build", &["--no-order-check"]);
        assert!(o.status.success(), "{passthrough}: {}", text(&o));
        let page = fs::read_to_string(t.path().join("_site/index.html")).unwrap();
        assert_eq!(page, "made", "{passthrough}");
        // 11ty makes none of them before its `eleventy.before` handlers.
        let before = fs::read_to_string(t.path().join("before.txt")).unwrap();
        assert_eq!(before, "false", "{passthrough}");
    }
}

#[test]
fn no_folder_is_made_where_11ty_has_none_when_pages_render() {
    if !has_node() {
        return;
    }
    for passthrough in [
        "",
        "c.addPassthroughCopy({ public: '/' });",
        "c.addPassthroughCopy('public/*.txt');",
        "c.addPassthroughCopy('nothere');",
    ] {
        let t = makes_a_folder(passthrough, "_site/made");
        let o = run(t.path(), "build", &["--no-order-check"]);
        assert!(o.status.success(), "{passthrough}: {}", text(&o));
        let page = fs::read_to_string(t.path().join("_site/index.html")).unwrap();
        assert_eq!(page, "ENOENT", "{passthrough}");
    }
}

#[test]
fn doctor_makes_no_folder_for_passthrough_targets() {
    if !has_node() {
        return;
    }
    let t = makes_a_folder("c.addPassthroughCopy('public');", "_site/made");
    let o = run(t.path(), "doctor", &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert!(!t.path().join("_site").exists());
}

/// 11ty keeps the last `addFilter` of a name: a plugin's that comes after HtmlBasePlugin or the
/// I18n plugin replaces theirs, in Nunjucks, Liquid and on a JavaScript template's `this`.
#[test]
fn a_later_plugins_filter_replaces_a_built_in_plugins() {
    if !has_node() {
        return;
    }
    let pkg = r#"function eleventyHtmlBasePlugin(c){ c.addFilter("addPathPrefixToFullUrl", (u) => u); c.htmlTransformer.addUrlTransform(); }
eleventyHtmlBasePlugin.eleventyPackage = "@11ty/eleventy/html-base-plugin";
function eleventyI18nPlugin(c){ c.addFilter("locale_url", () => ""); /* __locale_page_resolved */ }
eleventyI18nPlugin.eleventyPackage = "@11ty/eleventy/i18n-plugin";
module.exports = { HtmlBasePlugin: eleventyHtmlBasePlugin, EleventyI18nPlugin: eleventyI18nPlugin };"#;
    let both = "{{ \"/a/\" | htmlBaseUrl }} {{ \"/a/\" | locale_url }}";
    let t = site(&[
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        ("package.json", r#"{"name":"x"}"#),
        (
            "node_modules/@11ty/eleventy/package.json",
            r#"{"name":"@11ty/eleventy","version":"3.1.8","main":"index.js"}"#,
        ),
        ("node_modules/@11ty/eleventy/index.js", pkg),
        (
            "eleventy.config.js",
            "const { HtmlBasePlugin, EleventyI18nPlugin } = require('@11ty/eleventy');\nmodule.exports = (c) => {\n  c.addPlugin(HtmlBasePlugin);\n  c.addPlugin(EleventyI18nPlugin, { defaultLanguage: 'en' });\n  c.addPlugin((c) => { c.addFilter('htmlBaseUrl', (s) => `later:${s}`); c.addFilter('locale_url', (s) => `later:${s}`); });\n  return { dir: { input: 'src' } };\n};\n",
        ),
        ("src/en/l.liquid", both),
        ("src/en/n.njk", both),
        (
            "src/en/j.11ty.js",
            "module.exports = function () { return `${this.htmlBaseUrl('/a/')} ${this.locale_url('/a/')}`; };\n",
        ),
    ]);
    let o = run(t.path(), "build", &[]);
    assert!(o.status.success(), "{}", text(&o));
    for page in ["l", "n", "j"] {
        let out = fs::read_to_string(t.path().join(format!("_site/en/{page}/index.html"))).unwrap();
        assert_eq!(out, "later:/a/ later:/a/", "{page}");
    }
}

/// The same for the RSS plugin's filters, in the engines the later one is added to: an
/// `addNunjucksFilter` leaves Liquid and JavaScript with the plugin's.
#[test]
fn a_later_plugins_filter_replaces_the_rss_plugins() {
    if !has_node() {
        return;
    }
    let mut files = rss_stub(
        "3.1.0",
        "export default () => { throw new Error('the package ran as JS'); };\n",
    );
    files.push((
        "eleventy.config.mjs".into(),
        "import rss from \"@11ty/eleventy-plugin-rss\";\nexport default (c) => {\n  c.addPlugin(rss);\n  c.addPlugin((c) => {\n    c.addNunjucksFilter(\"dateToRfc822\", () => \"MINE\");\n    c.addNunjucksFilter(\"htmlBaseUrl\", (s) => `njk:${s}`);\n    c.addFilter(\"eleventyFeedHead\", () => \"HEAD\");\n  });\n};\n".into(),
    ));
    files.push((
        "n.njk".into(),
        "{{ page.date | dateToRfc822 }} {{ \"/a/\" | htmlBaseUrl }} {{ 1 | eleventyFeedHead }}"
            .into(),
    ));
    files.push((
        "l.liquid".into(),
        "{{ \"/a/\" | htmlBaseUrl }} {{ 1 | eleventyFeedHead }}".into(),
    ));
    files.push((
        "j.11ty.js".into(),
        "export default function () { return `${this.htmlBaseUrl('/a/')} ${this.eleventyFeedHead(1)}`; }\n".into(),
    ));
    files.push(("package.json".into(), r#"{"type":"module"}"#.into()));
    let (t, o) = build_in_zone(&files, "UTC");
    assert!(o.status.success(), "{}", text(&o));
    for (page, want) in [
        ("n", "MINE njk:/a/ HEAD"),
        ("l", "/a/ HEAD"),
        ("j", "/a/ HEAD"),
    ] {
        let out = fs::read_to_string(t.path().join(format!("_site/{page}/index.html"))).unwrap();
        assert_eq!(out, want, "{page}");
    }
}

/// The collections of the getter fixtures (brrrty#967): `d1` returns `first`, `d2` sorts the
/// list `g` by title, last first, and `d1.l` and `d2` are printed.
fn built_over_a_getter(first: &str) -> (tempfile::TempDir, Output) {
    let config = format!(
        r#"module.exports = (c) => {{
  let g, n = 0;
  c.addCollection("d1", (col) => {{ g = col.getFilteredByGlob("src/p/*.md"); return {first}; }});
  c.addCollection("d2", () => {{ n = 5; g.sort((x, y) => (x.data.title < y.data.title ? 1 : -1)); return g.slice(0, 1); }});
  c.addFilter("t", (l) => l.map((p) => p.data.title).join(""));
  return {{ dir: {{ input: "src" }} }};
}};
"#
    );
    build_with(
        &[
            ("eleventy.config.js", &config),
            ("src/p/A.md", &dated("A", "2024-01-01")),
            ("src/p/B.md", &dated("B", "2024-01-02")),
            ("src/p/C.md", &dated("C", "2024-01-03")),
            ("src/p/D.md", &dated("D", "2024-01-04")),
            (
                "src/getter.njk",
                "---\npermalink: /getter.txt\n---\nd1={{ collections.d1.l | t }} d2={{ collections.d2 | t }}",
            ),
            (
                "src/first.njk",
                "---\npermalink: /first.txt\n---\n{{ collections.d1.l | t }} {{ collections.d1.first }}",
            ),
        ],
        &[],
    )
}

/// Expected from 11ty 3.1.8 (probe `coll-sort-shared-edges`): a list behind a getter in a
/// collection's result is the same list, so a later sort in place shows through it.
#[test]
fn js_collection_in_place_sort_shows_through_a_getter() {
    if !has_node() {
        return;
    }
    for first in [
        "{ get l() { return g; } }",
        "{ get l() { return g; }, x: 1 }",
        "({ get l() { return ({ get l() { return g; } }).l; } })",
    ] {
        let (t, o) = built_over_a_getter(first);
        assert!(o.status.success(), "{first}: {}", text(&o));
        assert_eq!(
            fs::read_to_string(t.path().join("_site/getter.txt")).unwrap(),
            "d1=DCBA d2=D",
            "{first}"
        );
    }
}

/// 11ty runs a getter when a page reads it, after every callback, so it shows what a later one
/// changed. Expected from 11ty 3.1.8 (probe `coll-getter-later-callback`).
#[test]
fn js_collection_getter_changed_by_a_later_callback_shows_the_new_value() {
    if !has_node() {
        return;
    }
    for (first, want) in [
        (
            "{ l: g, get first() { return g[0].data.title; } }",
            "DCBA D",
        ),
        ("{ get l() { return g.slice(); } }", "DCBA "),
        ("{ get l() { return g.filter(() => true); } }", "DCBA "),
        (
            "{ l: [], get first() { return new Date(g[0].date).toISOString().slice(0, 10); } }",
            " 2024-01-04",
        ),
        ("{ l: [], get first() { return n; } }", " 5"),
    ] {
        let (t, o) = built_over_a_getter(first);
        assert!(o.status.success(), "{first}: {}", text(&o));
        assert_eq!(
            fs::read_to_string(t.path().join("_site/first.txt")).unwrap(),
            want,
            "{first}"
        );
    }
}

/// A list a getter gives only after a later callback is watched from then on: a third callback
/// that sorts it changes what the page shows too.
#[test]
fn js_collection_list_a_getter_gives_later_is_followed() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = (c) => {
  let g = [];
  c.addCollection("d1", () => ({ get l() { return g; } }));
  c.addCollection("d2", (col) => { g = col.getFilteredByGlob("src/p/*.md"); return []; });
  c.addCollection("d3", () => { g.reverse(); return []; });
  c.addCollection("d4", () => []);
  c.addFilter("t", (l) => l.map((p) => p.data.title).join(""));
  return { dir: { input: "src" } };
};
"#;
    let (t, o) = build_with(
        &[
            ("eleventy.config.js", config),
            ("src/p/A.md", &dated("A", "2024-01-01")),
            ("src/p/B.md", &dated("B", "2024-01-02")),
            (
                "src/getter.njk",
                "---\npermalink: /getter.txt\n---\n{{ collections.d1.l | t }}",
            ),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/getter.txt")).unwrap(),
        "BA"
    );
}

/// Time that passes is no change by a callback: a getter that reads the clock is compared at one
/// time, so it costs no page (11ty 3.1.8 writes `ABCD`), and what else changes under it is seen.
#[test]
fn js_collection_getter_that_reads_the_clock_is_compared_at_one_time() {
    if !has_node() {
        return;
    }
    for (first, want) in [
        (
            "{ l: g.slice(), get now() { return Date.now(); } }",
            "ABCD ",
        ),
        // It takes a few milliseconds, so two reads one after the other are at other times.
        (
            "{ l: g.slice(), get now() { const at = Date.now(); for (let i = 0; i < 2e7; i++); return at; } }",
            "ABCD ",
        ),
        (
            "{ l: [], get first() { return new Date().getFullYear() > 2000 ? n : -1; } }",
            " 5",
        ),
        (
            "{ get l() { return g.filter((p) => p.date < Date.now()); } }",
            "DCBA ",
        ),
    ] {
        let config = format!(
            r#"module.exports = (c) => {{
  let g, n = 0;
  c.addCollection("d1", (col) => {{ g = col.getFilteredByGlob("src/p/*.md"); return {first}; }});
  c.addCollection("d2", () => {{
    n = 5;
    g.reverse();
    for (const end = Date.now() + 5; Date.now() < end; );
    return [];
  }});
  c.addFilter("t", (l) => l.map((p) => p.data.title).join(""));
  return {{ dir: {{ input: "src" }} }};
}};
"#
        );
        let (t, o) = build_with(
            &[
                ("eleventy.config.js", &config),
                ("src/p/A.md", &dated("A", "2024-01-01")),
                ("src/p/B.md", &dated("B", "2024-01-02")),
                ("src/p/C.md", &dated("C", "2024-01-03")),
                ("src/p/D.md", &dated("D", "2024-01-04")),
                (
                    "src/first.njk",
                    "---\npermalink: /first.txt\n---\n{{ collections.d1.l | t }} {{ collections.d1.first }}",
                ),
            ],
            &[],
        );
        assert!(o.status.success(), "{first}: {}", text(&o));
        assert_eq!(
            fs::read_to_string(t.path().join("_site/first.txt")).unwrap(),
            want,
            "{first}"
        );
    }
}

/// A callback Brrrty tries in several orders (`getAll()` beside a `.11ty.js` page) can't carry what
/// it changed under a getter, so it is refused rather than leave the old value on the page. One
/// that changes nothing builds, after a callback that did too.
#[test]
fn js_collection_getter_changed_by_a_callback_tried_in_orders_is_refused() {
    if !has_node() {
        return;
    }
    let build = |d3: &str| {
        let config = format!(
            r#"module.exports = (c) => {{
  let n = 0;
  c.addCollection("d1", () => ({{ get first() {{ return n; }} }}));
  c.addCollection("d2", () => {{ n = 5; return []; }});
  c.addCollection("d3", (col) => {{ {d3} return col.getAll().filter((p) => p.data.title).sort((x, y) => x.date - y.date); }});
  return {{ dir: {{ input: "src" }} }};
}};
"#
        );
        build_with(
            &[
                ("eleventy.config.js", &config),
                ("src/p/A.md", &dated("A", "2024-01-01")),
                ("src/p/B.md", &dated("B", "2024-01-02")),
                (
                    "src/x.11ty.js",
                    "module.exports = { data: { permalink: '/x.txt' }, render: () => 'x' };\n",
                ),
                (
                    "src/first.njk",
                    "---\npermalink: /first.txt\n---\n{{ collections.d1.first }} {{ collections.d3 | length }}",
                ),
            ],
            &[],
        )
    };
    let (t, o) = build("");
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/first.txt")).unwrap(),
        "5 2"
    );
    let (t, o) = build("n = 6;");
    let out = text(&o);
    assert!(!o.status.success(), "{out}");
    assert!(out.contains("a getter in collection `d1`"), "{out}");
    assert!(!t.path().join("_site/first.txt").exists(), "{out}");
}

/// A getter that gives the same after the later callback, as a new value each time it is read
/// too, builds.
#[test]
fn js_collection_getter_a_later_callback_leaves_alone_builds() {
    if !has_node() {
        return;
    }
    for first in [
        "{ get l() { return [...g].sort((x, y) => (x.data.title < y.data.title ? 1 : -1)); } }",
        "{ l: g, get n() { return { at: new Date(0), size: g.length, items: [g.length] }; } }",
    ] {
        let (t, o) = built_over_a_getter(first);
        assert!(o.status.success(), "{first}: {}", text(&o));
        assert_eq!(
            fs::read_to_string(t.path().join("_site/getter.txt")).unwrap(),
            "d1=DCBA d2=D",
            "{first}"
        );
    }
}

/// Builds `src/p/A.md` to `D.md` and one page `/out.txt` that prints `body`, with the collections
/// that `calls` adds.
fn built_with_getters(calls: &str, body: &str) -> (Option<String>, String) {
    built_with_getters_in("src/out.njk", calls, body)
}

fn built_with_getters_in(template: &str, calls: &str, body: &str) -> (Option<String>, String) {
    let config = format!(
        r#"module.exports = (c) => {{
  let g, n = 0;
  const desc = (l) => l.sort((x, y) => (x.data.title < y.data.title ? 1 : -1));
  {calls}
  c.addFilter("t", (l) => l.map((p) => p.data.title).join(""));
  return {{ dir: {{ input: "src" }} }};
}};
"#
    );
    let page = format!("---\npermalink: /out.txt\n---\n{body}");
    let (t, o) = build_with(
        &[
            ("eleventy.config.js", &config),
            ("src/p/A.md", &dated("A", "2024-01-01")),
            ("src/p/B.md", &dated("B", "2024-01-02")),
            ("src/p/C.md", &dated("C", "2024-01-03")),
            ("src/p/D.md", &dated("D", "2024-01-04")),
            (template, &page),
        ],
        &[],
    );
    (
        fs::read_to_string(t.path().join("_site/out.txt")).ok(),
        text(&o),
    )
}

/// What Brrrty reads of a getter must not show on a page: one that reorders its list each time it
/// is read leaves the list as 11ty has it, for the collection itself and for later ones. Expected
/// from 11ty 3.1.8 (probe `coll-getter-reads`).
#[test]
fn js_collection_getter_that_reorders_its_list_leaves_no_trace_of_brrrtys_reads() {
    if !has_node() {
        return;
    }
    let posts = r#"c.addCollection("d1", (col) => { g = col.getFilteredByGlob("src/p/*.md"); return { posts: g, get newest() { return g.reverse(); } }; });
  c.addCollection("d2", () => g.slice(0, 1));"#;
    let only = r#"c.addCollection("d1", (col) => { g = col.getFilteredByGlob("src/p/*.md"); return { get newest() { return g.reverse(); } }; });
  c.addCollection("d2", () => []);
  c.addCollection("d3", () => g.slice());"#;
    for (calls, body, want) in [
        (posts, "{{ collections.d1.posts | t }}", "ABCD"),
        (
            posts,
            "{{ collections.d1.posts | t }}{{ collections.d1.newest | t }}{{ collections.d1.posts | t }}",
            "ABCDABCDABCD",
        ),
        (only, "{{ collections.d3 | t }}", "ABCD"),
    ] {
        let (page, out) = built_with_getters(calls, body);
        assert_eq!(page.as_deref(), Some(want), "{body}: {out}");
    }
}

/// Nunjucks reads a getter twice, so a list it reverses is back; Liquid reads it once and shows it
/// reversed, which Brrrty's one value of it can't: the page is refused. Expected from 11ty 3.1.8
/// (probe `coll-getter-traces`).
#[test]
fn js_collection_getter_that_reverses_its_list_is_refused_in_liquid() {
    if !has_node() {
        return;
    }
    let calls = r#"c.addCollection("d1", (col) => { g = col.getFilteredByGlob("src/p/*.md"); return { posts: g, get newest() { return g.reverse(); } }; });"#;
    let newest = "{% for p in collections.d1.newest %}{{ p.data.title }}{% endfor %}";
    let posts = "{% for p in collections.d1.posts %}{{ p.data.title }}{% endfor %}";
    let (page, out) = built_with_getters(calls, &format!("{newest}{posts}"));
    assert_eq!(page.as_deref(), Some("ABCDABCD"), "{out}");
    let (page, out) = built_with_getters_in("src/out.liquid", calls, &format!("{newest}{posts}"));
    assert_eq!(page, None, "{out}");
    assert!(out.contains("collection `d1`"), "{out}");
    // Nunjucks reads it twice however it gets there.
    let (page, out) = built_with_getters(
        calls,
        "{% set d = collections.d1 %}{{ d.newest | t }}{{ collections['d1']['newest'] | t }}",
    );
    assert_eq!(page.as_deref(), Some("ABCDABCD"), "{out}");
    // A page that only reads the list itself is as it was.
    let (page, out) = built_with_getters_in("src/out.liquid", calls, posts);
    assert_eq!(page.as_deref(), Some("ABCD"), "{out}");
}

/// One that moves its list on at each read gives each page something else, by how often pages read
/// it. The collection is refused, and a later one that has the list gets it as 11ty does.
#[test]
fn js_collection_getter_that_moves_its_list_on_is_refused() {
    if !has_node() {
        return;
    }
    let calls = r#"c.addCollection("d1", (col) => { g = col.getFilteredByGlob("src/p/*.md"); return { posts: g, get next() { g.push(g.shift()); return g; } }; });
  c.addCollection("d2", () => []);
  c.addCollection("d3", () => g.slice());"#;
    let (page, out) = built_with_getters(calls, "{{ collections.d3 | t }}");
    assert_eq!(page.as_deref(), Some("ABCD"), "{out}");
    let (page, out) = built_with_getters(calls, "{{ collections.d1.posts | t }}");
    assert_eq!(page, None, "{out}");
    assert!(
        out.contains("collection `d1`") && out.contains("reorders a list"),
        "{out}"
    );
}

/// A getter that starts to move a list on after a later callback is refused then, and the
/// collections after that are made as ever.
#[test]
fn js_collection_getter_that_starts_to_move_a_list_is_refused_then() {
    if !has_node() {
        return;
    }
    let calls = r#"c.addCollection("d1", (col) => { g = col.getFilteredByGlob("src/p/*.md"); return { posts: g, get next() { if (n) g.push(g.shift()); return g; } }; });
  c.addCollection("d2", () => { n = 5; return []; });
  c.addCollection("d3", () => g.slice());"#;
    let (page, out) = built_with_getters(calls, "{{ collections.d3 | t }}");
    assert_eq!(page.as_deref(), Some("ABCD"), "{out}");
    let (page, out) = built_with_getters(calls, "{{ collections.d1.posts | t }}");
    assert_eq!(page, None, "{out}");
    assert!(out.contains("collection `d1`"), "{out}");
}

/// What a getter gives is sent again whatever kind of value it is: there is none the encoder takes
/// and the watcher can't compare. Expected from 11ty 3.1.8 (probe `coll-getter-reads`).
#[test]
fn js_collection_getter_that_gives_a_map_shows_a_later_sort() {
    if !has_node() {
        return;
    }
    for (first, body) in [
        (
            "{ get m() { return new Map(g.map((p) => [p.data.title, 1])); } }",
            "{% for k, v in collections.d1.m %}{{ k }}{% endfor %}",
        ),
        (
            "{ in: { get m() { return [new Map(g.map((p) => [p.data.title, 1]))]; } } }",
            "{% for k, v in collections.d1.in.m[0] %}{{ k }}{% endfor %}",
        ),
        (
            "{ get s() { return { toString: undefined, all: g.map((p) => p.data.title).join('') }; } }",
            "{{ collections.d1.s.all }}",
        ),
    ] {
        let calls = format!(
            r#"c.addCollection("d1", (col) => {{ g = col.getFilteredByGlob("src/p/*.md"); return {first}; }});
  c.addCollection("d2", () => {{ desc(g); return []; }});"#
        );
        let (page, out) = built_with_getters(&calls, body);
        assert_eq!(page.as_deref(), Some("DCBA"), "{first}: {out}");
    }
}

/// The same for a callback that then fails, which has no result to send a `Map` again with.
#[test]
fn js_collection_map_a_getter_gives_is_not_shown_as_it_was_after_a_failure() {
    if !has_node() {
        return;
    }
    let calls = r#"c.addCollection("d1", (col) => { g = col.getFilteredByGlob("src/p/*.md"); return { get m() { return new Map([[n, 1]]); } }; });
  c.addCollection("d2", () => { n = 5; throw new Error("no"); });"#;
    let (page, out) = built_with_getters(
        calls,
        "{% for k, v in collections.d1.m %}{{ k }}{% endfor %}",
    );
    assert_eq!(page, None, "{out}");
    assert!(out.contains("collection `d1`"), "{out}");
}

/// A collection Brrrty can't take for what its getter gives costs no later collection, though its
/// result would be sent again with theirs.
#[test]
fn js_collection_getter_that_is_refused_costs_no_later_collection() {
    if !has_node() {
        return;
    }
    for first in [
        "{ get v() { return new Set([n]); } }",
        "{ get v() { return Math.random(); } }",
        "{ get v() { return null.x; } }",
        "{ get v() { return g.reverse(); } }",
    ] {
        let calls = format!(
            r#"c.addCollection("d1", (col) => {{ g = col.getFilteredByGlob("src/p/*.md"); return {first}; }});
  c.addCollection("d2", () => {{ n = 5; return []; }});
  c.addCollection("d3", () => g.slice());"#
        );
        let (page, out) = built_with_getters(&calls, "{{ collections.d3 | t }}");
        assert_eq!(page.as_deref(), Some("ABCD"), "{first}: {out}");
        assert!(out.contains("collection `d1` failed"), "{first}: {out}");
        assert!(!out.contains("collection `d2`"), "{first}: {out}");
        assert!(!out.contains("collection `d3`"), "{first}: {out}");
    }
}

/// One that Brrrty takes at first and can't after a later callback isn't shown as it was, and the
/// collections after that are made as ever.
#[test]
fn js_collection_getter_that_is_refused_later_is_not_shown_as_it_was() {
    if !has_node() {
        return;
    }
    for first in [
        "{ get v() { return n ? new Set([n]) : 1; } }",
        "{ get v() { return n ? null.x : 1; } }",
    ] {
        let calls = format!(
            r#"c.addCollection("d1", (col) => {{ g = col.getFilteredByGlob("src/p/*.md"); return {first}; }});
  c.addCollection("d2", () => {{ n = 5; return []; }});
  c.addCollection("d3", () => g.slice());"#
        );
        let (page, out) = built_with_getters(&calls, "{{ collections.d3 | t }}");
        assert_eq!(page.as_deref(), Some("ABCD"), "{first}: {out}");
        let (page, out) = built_with_getters(&calls, "{{ collections.d1.v }}");
        assert_eq!(page, None, "{first}: {out}");
        assert!(out.contains("collection `d1`"), "{first}: {out}");
    }
}

/// Brrrty tries a callback that lists pages with `getAll()` in several orders and compares the
/// results: reading a getter for that leaves no trace either.
#[test]
fn js_collection_getter_that_reorders_its_list_is_compared_with_no_trace() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = (c) => {
  c.addCollection("d1", (col) => {
    const g = col.getAll().filter((p) => p.data.title).sort((x, y) => x.date - y.date);
    return { posts: g, get newest() { return g.reverse(); } };
  });
  c.addFilter("t", (l) => l.map((p) => p.data.title).join(""));
  return { dir: { input: "src" } };
};
"#;
    let (t, o) = build_with(
        &[
            ("eleventy.config.js", config),
            ("src/p/A.md", &dated("A", "2024-01-01")),
            ("src/p/B.md", &dated("B", "2024-01-02")),
            (
                "src/x.11ty.js",
                "module.exports = { data: { permalink: '/x.txt' }, render: () => 'x' };\n",
            ),
            (
                "src/out.njk",
                "---\npermalink: /out.txt\n---\n{{ collections.d1.posts | t }}",
            ),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/out.txt")).unwrap(),
        "AB"
    );
}

#[test]
fn a_falsy_language_override_of_locale_url_is_no_override() {
    if !has_node() {
        return;
    }
    // `map` passes the index as the override, so the first link gets 0.
    let about = r#"exports.render = function () { return ["/about/"].map(this.locale_url).join(); };
"#;
    let pkg = r#"function eleventyI18nPlugin(c, o){ c.addFilter("locale_url", () => ""); /* __locale_page_resolved */ } eleventyI18nPlugin.eleventyPackage = "@11ty/eleventy/i18n-plugin"; module.exports={EleventyI18nPlugin:eleventyI18nPlugin};"#;
    let t = site(&[
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        ("package.json", r#"{"name":"x"}"#),
        (
            "node_modules/@11ty/eleventy/package.json",
            r#"{"name":"@11ty/eleventy","version":"3.1.8","main":"index.js"}"#,
        ),
        ("node_modules/@11ty/eleventy/index.js", pkg),
        (
            "eleventy.config.js",
            "const { EleventyI18nPlugin } = require('@11ty/eleventy');\nmodule.exports = (c) => { c.addPlugin(EleventyI18nPlugin, { defaultLanguage: 'en' }); return { dir: { input: 'src' } }; };\n",
        ),
        ("src/en/about.11ty.js", about),
        ("src/fr/about.11ty.js", about),
    ]);
    let o = run(t.path(), "build", &[]);
    assert!(o.status.success(), "{}", text(&o));
    for lang in ["en", "fr"] {
        assert_eq!(
            fs::read_to_string(t.path().join(format!("_site/{lang}/about/index.html"))).unwrap(),
            format!("/{lang}/about/")
        );
    }
}

/// 11ty 3 reads `setTemplateFormats` once the config function returns, before it runs the
/// plugins: a queued plugin's call changes nothing (brrrty/corpus `probes/formats-1196-set*`).
/// 11ty 2 reads it after them.
#[test]
fn a_plugins_set_template_formats_counts_only_before_11ty_3() {
    if !has_node() {
        return;
    }
    let plugin = r#"module.exports = (c) => {
  c.setTemplateFormats(["css", "html"]);
  c.addExtension("css", { outputFileExtension: "css", compile: async (text) => async () => text.toUpperCase() });
};"#;
    let config = r#"module.exports = function (c) { c.addPlugin(require("css-plugin"), {}); return { dir: { input: "src" } }; };"#;
    let mut files = vec![
        (".eleventy.js", config),
        ("node_modules/css-plugin/index.js", plugin),
        ("src/a.md", "a"),
        ("src/b.njk", "b"),
        ("src/c.html", "c"),
        ("src/x.css", "x"),
    ];
    let built = |t: &tempfile::TempDir| -> Vec<&str> {
        ["a/index.html", "b/index.html", "c/index.html", "x.css"]
            .into_iter()
            .filter(|p| t.path().join("_site").join(p).exists())
            .collect()
    };
    let (t, o) = build_with(&files, &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(built(&t), ["a/index.html", "b/index.html", "c/index.html"]);

    files.push(("node_modules/@11ty/eleventy/index.js", ""));
    files.push((
        "node_modules/@11ty/eleventy/package.json",
        r#"{ "name": "@11ty/eleventy", "version": "2.0.1" }"#,
    ));
    let (t, o) = build_with(&files, &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(built(&t), ["c/index.html", "x.css"]);
}

/// An `immediate` plugin runs inside the config function, so its call counts
/// (brrrty/corpus `probes/formats-1222-immediate`).
#[test]
fn an_immediate_plugins_set_template_formats_counts() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            (
                ".eleventy.js",
                r#"module.exports = function (c) { c.addPlugin((p) => p.setTemplateFormats(["html"]), { immediate: true }); return { templateFormats: ["md"] }; };"#,
            ),
            ("a.md", "a"),
            ("c.html", "c"),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert!(t.path().join("_site/c/index.html").exists());
    assert!(!t.path().join("_site/a/index.html").exists());
}

/// A call `brrrty init` leaves for Node beats the returned list it ported, as the call does in
/// 11ty (brrrty/corpus `probes/formats-1222-computed`).
#[test]
fn a_set_call_left_for_node_beats_the_ported_returned_list() {
    if !has_node() {
        return;
    }
    let t = site(&[
        (
            ".eleventy.js",
            r#"module.exports = function (c) {
  c.setTemplateFormats(["htm"].concat("l").join(""));
  return { templateFormats: ["md", "njk"], dir: { input: "src" } };
};
"#,
        ),
        ("src/a.md", "a"),
        ("src/b.njk", "b"),
        ("src/c.html", "c"),
    ]);
    let o = run(t.path(), "init", &["-y"]);
    assert!(o.status.success(), "{}", text(&o));
    let o = run(t.path(), "build", &[]);
    assert!(o.status.success(), "{}", text(&o));
    let out = t.path().join("_site");
    assert!(out.join("c/index.html").exists(), "{}", text(&o));
    assert!(!out.join("a/index.html").exists() && !out.join("b/index.html").exists());
}

/// 11ty 3 takes an empty string for no call, so the returned list is used
/// (brrrty/corpus `probes/formats-1222-empty`).
#[test]
fn an_empty_set_template_formats_call_leaves_the_returned_list() {
    if !has_node() {
        return;
    }
    let (t, o) = build_with(
        &[
            (
                ".eleventy.js",
                r#"module.exports = function (c) { c.setTemplateFormats(""); return { templateFormats: ["md"] }; };"#,
            ),
            ("a.md", "a"),
            ("c.html", "c"),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert!(t.path().join("_site/a/index.html").exists(), "{}", text(&o));
    assert!(!t.path().join("_site/c/index.html").exists());
}

/// `brrrty init` reads a plugin of the site's own as the installed 11ty runs it.
#[test]
fn init_ports_a_plugins_set_template_formats_only_before_11ty_3() {
    let config = "module.exports = function (c) {\n  c.addPlugin(function (p) { p.setTemplateFormats([\"html\"]); });\n  return { templateFormats: [\"md\"] };\n};\n";
    for (range, ported) in [("^3.1.8", false), ("^2.0.1", true)] {
        let package = format!("{{ \"devDependencies\": {{ \"@11ty/eleventy\": \"{range}\" }} }}");
        let t = site(&[
            (".eleventy.js", config),
            ("package.json", &package),
            ("a.md", "a"),
        ]);
        let o = run(t.path(), "init", &["-y"]);
        assert!(o.status.success(), "{}", text(&o));
        let rhai = fs::read_to_string(t.path().join("brrrty.config.rhai")).unwrap();
        assert_eq!(
            rhai.contains("set_template_formats"),
            ported,
            "{range}: {rhai}"
        );
    }
}

/// A site with one `addExtension` entry per `(key, tag)`, each writing its tag and the file's
/// text, over `files` and a Markdown page.
fn case_of_keys_site(formats: &str, keys: &[(&str, &str)], files: &[&str]) -> tempfile::TempDir {
    let entries: String = keys
        .iter()
        .map(|(key, tag)| {
            format!("  c.addExtension(\"{key}\", {{ compile: (s) => () => \"{tag} \" + s }});\n")
        })
        .collect();
    let cfg = format!(
        "export default function (c) {{\n  c.addTemplateFormats({formats});\n{entries}  return {{ templateFormats: [\"md\"] }};\n}}\n"
    );
    let bodies: Vec<String> = files.iter().map(|f| format!("body {f}\n")).collect();
    let mut all = vec![
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        ("eleventy.config.mjs", cfg.as_str()),
        ("z.md", "md\n"),
    ];
    all.extend(files.iter().zip(&bodies).map(|(f, b)| (*f, b.as_str())));
    site(&all)
}

/// 11ty 3.1.8 lowercases template format names and file names but not `addExtension` keys, so
/// no file is a template through a key with an uppercase letter: its listed format is copied.
#[test]
fn an_uppercase_add_extension_key_makes_no_file_a_template() {
    if !has_node() {
        return;
    }
    let t = case_of_keys_site(
        "[\"TXT\", \"Foo\"]",
        &[("TXT", "txt"), ("Foo", "foo"), ("MD", "md"), ("Baz", "baz")],
        &["a.TXT", "b.txt", "c.Foo", "d.foo", "e.FOO", "f.Baz"],
    );
    let o = run(t.path(), "build", &[]);
    assert!(o.status.success(), "{}", text(&o));
    let out = t.path().join("_site");
    for name in ["a.TXT", "b.txt", "c.Foo", "d.foo", "e.FOO"] {
        assert_eq!(
            fs::read_to_string(out.join(name)).unwrap(),
            format!("body {name}\n")
        );
    }
    assert_eq!(
        fs::read_to_string(out.join("z/index.html")).unwrap(),
        "<p>md</p>\n"
    );
    for page in ["a", "b", "c", "d", "e", "f", "f.Baz"] {
        assert!(!out.join(page).join("index.html").exists(), "{page}");
    }
    // `Baz` is in no format list, so 11ty neither renders nor copies it.
    assert!(!out.join("f.Baz").exists());
}

/// With the lowercase key added first, 11ty runs its `compile`, whatever comes after.
#[test]
fn a_lowercase_add_extension_key_first_wins_over_an_uppercase_one() {
    if !has_node() {
        return;
    }
    let t = case_of_keys_site(
        "\"txt\"",
        &[("txt", "lower"), ("TXT", "upper")],
        &["a.TXT", "b.txt"],
    );
    let o = run(t.path(), "build", &[]);
    assert!(o.status.success(), "{}", text(&o));
    for (page, name) in [("a", "a.TXT"), ("b", "b.txt")] {
        assert_eq!(
            fs::read_to_string(t.path().join(format!("_site/{page}/index.html"))).unwrap(),
            format!("lower body {name}\n")
        );
    }
}

/// With the uppercase key added first, 11ty takes the files through the lowercase key but runs
/// the uppercase one's `compile`, with the other's options. Brrrty doesn't, and says so.
#[test]
fn an_uppercase_add_extension_key_before_its_lowercase_twin_is_refused() {
    if !has_node() {
        return;
    }
    let t = case_of_keys_site("\"txt\"", &[("TXT", "upper"), ("txt", "lower")], &["a.txt"]);
    let o = run(t.path(), "build", &[]);
    assert!(!o.status.success(), "{}", text(&o));
    assert!(text(&o).contains("differs only in case"), "{}", text(&o));
    assert!(!t.path().join("_site/a/index.html").exists());
}

/// A site whose `addExtension` calls are `calls`, returning `returned` beside its formats, with
/// 11ty `version` installed.
fn key_option_site(calls: &str, returned: &str, version: &str) -> tempfile::TempDir {
    let cfg = format!(
        "module.exports = function (c) {{\n  const compile = (s) => () => \"custom \" + s;\n  c.addTemplateFormats(\"txt\");\n  {calls}\n  return {{ {returned} templateFormats: [\"md\"] }};\n}};\n"
    );
    let package = format!("{{\"name\":\"@11ty/eleventy\",\"version\":\"{version}\"}}");
    site(&[
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        (".eleventy.js", cfg.as_str()),
        (ELEVENTY_PACKAGE, package.as_str()),
        ("z.md", "md\n"),
        ("a.TXT", "upper\n"),
        ("b.txt", "lower\n"),
    ])
}

/// An uppercase extension with a `key` of its own still does something in 11ty: 2.0.1 renders
/// every `.md` page with the first one's `compile`, and 3.1.8 fails on the second.
#[test]
fn an_uppercase_extension_with_another_key_is_refused() {
    if !has_node() {
        return;
    }
    for (calls, version) in [
        (
            "c.addExtension(\"FOO\", { key: \"md\", compile });",
            "2.0.1",
        ),
        (
            "c.addExtension(\"TXT\", { key: \"txt\", compile });",
            "3.1.8",
        ),
        (
            "c.addExtension(\"FOO\", { key: \"11ty.js\", compile });",
            "3.1.8",
        ),
    ] {
        let t = key_option_site(calls, "", version);
        let o = run(t.path(), "build", &[]);
        assert!(!o.status.success(), "{calls}: {}", text(&o));
        assert!(
            text(&o).contains("addExtension (an alias, option `key`)"),
            "{calls}: {}",
            text(&o)
        );
        assert!(!t.path().join("_site/z/index.html").exists(), "{calls}");
    }
    // Nothing is compiled through it here, so 11ty builds the site as if it weren't there.
    let t = key_option_site(
        "c.addExtension(\"FOO\", { key: \"11ty.js\" });",
        "",
        "3.1.8",
    );
    let o = run(t.path(), "build", &[]);
    assert!(o.status.success(), "{}", text(&o));
}

/// 11ty 2.x looks `markdownTemplateEngine` up as written, so an uppercase key's `compile` runs.
/// 3.x lowercases it, finds no engine and crashes: the refusal says the letters are why.
#[test]
fn an_uppercase_key_as_the_markdown_engine_runs_only_before_11ty_3() {
    if !has_node() {
        return;
    }
    let calls = "c.addExtension(\"TXT\", { compile });";
    let t = key_option_site(calls, "markdownTemplateEngine: \"TXT\",", "2.0.1");
    let o = run(t.path(), "build", &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/z/index.html")).unwrap(),
        "<p>custom md</p>\n"
    );
    let t = key_option_site(calls, "markdownTemplateEngine: \"TXT\",", "3.1.8");
    let o = run(t.path(), "build", &[]);
    assert!(!o.status.success(), "{}", text(&o));
    assert!(text(&o).contains("uppercase letters"), "{}", text(&o));
}

/// Keys from one call share their options, so there is nothing for 11ty to mix.
#[test]
fn keys_that_differ_only_in_case_in_one_call_build() {
    if !has_node() {
        return;
    }
    let t = key_option_site(
        "c.addExtension([\"TXT\", \"txt\"], { compile });",
        "",
        "3.1.8",
    );
    let o = run(t.path(), "build", &[]);
    assert!(o.status.success(), "{}", text(&o));
    for (page, body) in [("a", "upper"), ("b", "lower")] {
        assert_eq!(
            fs::read_to_string(t.path().join(format!("_site/{page}/index.html"))).unwrap(),
            format!("custom {body}\n")
        );
    }
}

/// Stands in for Prism's loader: YAML loads lazily and stays loaded, and Markdown's front matter
/// keeps the YAML grammar there was when Markdown was loaded.
const PRISM_LOADER: &str = r#"const Prism = require("../prism.js");
module.exports = function load(names) {
  for (const name of [names].flat()) {
    delete Prism.languages[name];
    if (name === "yaml") {
      Prism.languages.yaml = {};
      if (Prism.languages.markdown) load(["markdown"]);
    } else if (name === "markdown") {
      Prism.languages.markdown = { "front-matter-block": { inside: { "front-matter": { inside: Prism.languages.yaml } } } };
      // Like Prism's, each load adds its hooks.
      (Prism.hooks.all["after-tokenize"] ??= []).push(() => "code-block");
    } else if (name === "php") {
      Prism.languages.php = {};
      (Prism.hooks.all["before-tokenize"] ??= []).push(() => "php");
    }
  }
};
"#;

/// What a front matter test adds to the site.
#[derive(Clone, Copy, Default)]
struct Extra {
    /// At the end of the stand-in for Prism.
    prism: &'static str,
    /// In the config file, before its function.
    config_file: &'static str,
    /// In the config's function.
    config_function: &'static str,
}

/// Builds `pages` with a stand-in for the syntax highlighting plugin, whose highlighter writes what
/// Markdown's front matter is, in a markdown-it that the `md` filter shares. The `hl` filter uses
/// Prism without the plugin.
fn build_front_matter(
    extra: Extra,
    pages: &[(&str, &str)],
    args: &[&str],
) -> (tempfile::TempDir, Output) {
    let plugin = r#"const Prism = require("prismjs");
const load = require("prismjs/components/");
module.exports = (c) => {
  c.addLiquidTag("highlight", () => ({}));
  c.addMarkdownHighlighter((code, language) => {
    const name = language === "md" ? "markdown" : language;
    Prism.first?.();
    if (!Prism.languages[name]) load([name]);
    if (name === "php") return `<pre>php hooks: ${(Prism.hooks.all["before-tokenize"] ?? []).length}</pre>`;
    if (name !== "markdown") return `<pre>${name}</pre>`;
    const yaml = Prism.languages.markdown["front-matter-block"].inside["front-matter"].inside;
    // A code block in a language, in Markdown: each of its hooks adds the class.
    const classes = Prism.hooks.all["after-tokenize"].map(() => " language-sh").join("");
    const block = code.includes("```sh") ? `<span class="token code-block${classes}">x</span>` : "";
    const front = code.startsWith("---") ? `<span class="token front-matter">${yaml ? "yaml" : "text"}</span>` : "";
    return `<pre>${front}${block}</pre>`;
  });
};
"#;
    let config = r#"const highlight = require("@11ty/eleventy-plugin-syntaxhighlight");
const Prism = require("prismjs");
const load = require("prismjs/components/");
CONFIG_FILE
module.exports = function (c) {
  CONFIG_FUNCTION
  c.addPlugin(highlight);
  c.addFilter("hl", () => {
    if (!Prism.languages.yaml) load(["yaml"]);
    return "hl";
  });
  const md = {
    set(options) { this.highlight = options.highlight; },
    render(source) {
      return source.replace(/^(`{3,})([\w-]+)\n([\s\S]*?)^\1$/gm, (_, _fence, language, code) => this.highlight(code, language));
    },
  };
  c.setLibrary("md", md);
  c.addFilter("md", (source) => md.render(source));
  return { dir: { input: "src" } };
};
"#;
    let config = config
        .replace("CONFIG_FILE", extra.config_file)
        .replace("CONFIG_FUNCTION", extra.config_function);
    let prism = format!(
        "exports.languages = {{}};\nexports.hooks = {{ all: {{}} }};\n{}",
        extra.prism
    );
    let mut files = vec![
        ("eleventy.config.js", config.as_str()),
        (
            "node_modules/@11ty/eleventy-plugin-syntaxhighlight/package.json",
            r#"{ "name": "@11ty/eleventy-plugin-syntaxhighlight", "version": "5.0.2", "main": ".eleventy.js" }"#,
        ),
        (
            "node_modules/@11ty/eleventy-plugin-syntaxhighlight/.eleventy.js",
            plugin,
        ),
        (
            PRISM_PACKAGE,
            r#"{ "name": "prismjs", "version": "1.30.0", "main": "prism.js" }"#,
        ),
        ("node_modules/prismjs/prism.js", &prism),
        (
            "node_modules/prismjs/components/index.js",
            if extra.prism == HOOKS {
                COMPONENTS_LOADER
            } else {
                PRISM_LOADER
            },
        ),
        (
            "node_modules/prismjs/components/prism-yaml.js",
            "Prism.languages.yaml = {};",
        ),
    ];
    if extra.prism == HOOKS {
        files.push(("node_modules/prismjs/components.json", COMPONENTS));
    }
    files.extend_from_slice(pages);
    build_with(&files, args)
}

const FRONT: &str = "```markdown\n---\na: 1\n---\n```\n";
const YAML: &str = "```yaml\na: 1\n```\n";
const FRONT_IN_FILTER: &str =
    "{% capture c %}\n```markdown\n---\na: 1\n---\n```\n{% endcapture %}{{ c | md }}\n";
const YAML_IN_FILTER: &str = "{% capture c %}\n```yaml\na: 1\n```\n{% endcapture %}{{ c | md }}\n";

/// What each front matter in the page `page` is: `yaml` or `text`.
fn fronts(t: &tempfile::TempDir, page: &str) -> Vec<String> {
    let html = fs::read_to_string(t.path().join(format!("_site/{page}/index.html"))).unwrap();
    html.split("front-matter\">")
        .skip(1)
        .map(|rest| rest[..4].to_string())
        .collect()
}

/// Like Prism, the stand-in here adds Markdown's hooks each time it is loaded, which it is again
/// after a language it depends on, and a code block then has its language class once for each.
const HOOKS: &str = r#"exports.hooks = { all: { "after-tokenize": [] } };
exports.languages = new Proxy({ markup: {}, clike: {}, javascript: {} }, {
  set(target, key, value) {
    if (key === "markdown") exports.hooks.all["after-tokenize"].push(() => "code-block");
    target[key] = value;
    return true;
  },
});"#;

/// The part of Prism's own list that is about the languages the tests load.
const COMPONENTS: &str = r#"{ "languages": {
  "meta": {},
  "markup": {},
  "clike": {},
  "javascript": { "require": "clike", "modify": "markup", "optional": "regex" },
  "markdown": { "require": "markup", "optional": "yaml", "alias": "md" },
  "yaml": { "alias": "yml" },
  "regex": {},
  "bash": {},
  "java": { "require": "clike" },
  "javadoclike": { "modify": ["java", "javascript"] },
  "jsdoc": { "require": ["javascript", "javadoclike"], "modify": "javascript" },
  "js-extras": { "require": "javascript", "modify": "javascript" }
} }"#;

/// Its loader, which loads those that depend on what it loads again.
const COMPONENTS_LOADER: &str = r#"const Prism = require("../prism.js");
const again = ["yaml", "regex", "jsdoc", "js-extras"];
const load = (names) => {
  for (const name of [names].flat()) {
    delete Prism.languages[name];
    if (name === "markdown") {
      Prism.languages.markdown = { "front-matter-block": { inside: { "front-matter": { inside: Prism.languages.yaml } } } };
    } else if (name !== "js-extras") Prism.languages[name] = {};
    if (again.includes(name) && Prism.languages.markdown) load(["markdown"]);
  }
};
module.exports = load;
"#;

fn build_code_blocks(
    config_function: &'static str,
    pages: &[(&str, &str)],
    args: &[&str],
) -> (tempfile::TempDir, Output) {
    let extra = Extra {
        prism: HOOKS,
        config_function,
        ..Extra::default()
    };
    build_front_matter(extra, pages, args)
}

/// 11ty writes the class twice once a page has loaded YAML after Markdown: such pages are refused,
/// and the others have it once, whichever page Node highlighted first.
#[test]
fn a_code_block_in_the_library_s_markdown_fence_is_refused_when_11ty_writes_its_class_twice() {
    if !has_node() {
        return;
    }
    let same = format!("{CODE}\n{YAML}\n{CODE}");
    let cases: [(&str, &[(&str, &str)]); 3] = [
        (
            "",
            &[("src/a.md", CODE), ("src/b.md", YAML), ("src/c.md", CODE)],
        ),
        ("", &[("src/c.md", &same)]),
        // Markdown loaded by the config.
        (
            r#"load(["markdown"]);"#,
            &[("src/a.md", YAML), ("src/c.md", CODE)],
        ),
    ];
    for (config, pages) in cases {
        for args in [&[][..], &["--no-order-check"]] {
            let (_t, o) = build_code_blocks(config, pages, args);
            assert!(!o.status.success(), "{pages:?}: {}", text(&o));
            assert!(text(&o).contains("src/c.md"), "{}", text(&o));
            assert!(text(&o).contains("language class twice"), "{}", text(&o));
        }
    }
}

#[test]
fn a_code_block_in_the_library_s_markdown_fence_has_its_class_once_as_in_11ty() {
    if !has_node() {
        return;
    }
    let after = format!("{YAML}\n{CODE}");
    let cases: [&[(&str, &str)]; 4] = [
        // No YAML at all.
        &[("src/a.md", CODE), ("src/b.md", CODE)],
        // YAML before any Markdown, whatever Node renders first.
        &[("src/a.md", YAML), ("src/b.md", CODE), ("src/c.md", CODE)],
        &[("src/a.md", &after), ("src/b.md", CODE)],
        // YAML only after the last code block.
        &[("src/a.md", CODE), ("src/b.md", CODE), ("src/c.md", YAML)],
    ];
    for pages in cases {
        for args in [&[][..], &["--no-order-check"]] {
            let (t, o) = build_code_blocks("", pages, args);
            assert!(o.status.success(), "{pages:?}: {}", text(&o));
            for (path, source) in pages {
                if source.contains(CODE) {
                    let name = path.trim_start_matches("src/").trim_end_matches(".md");
                    assert!(
                        classes(&t, name).iter().all(|&n| n == 1),
                        "{pages:?} {name}"
                    );
                }
            }
        }
    }
}

/// YAML isn't the only language that Prism loads Markdown again for.
#[test]
fn any_language_that_loads_markdown_again_counts_for_the_class_of_a_code_block() {
    if !has_node() {
        return;
    }
    for language in ["regex", "jsdoc", "js-extras"] {
        let other = format!("```{language}\na\n```\n");
        let same = format!("{CODE}\n{other}\n{CODE}");
        let apart = [
            ("src/a.md", CODE),
            ("src/b.md", &*other),
            ("src/c.md", CODE),
        ];
        for pages in [&apart[..], &[("src/c.md", &*same)]] {
            for args in [&[][..], &["--no-order-check"]] {
                let (_t, o) = build_code_blocks("", pages, args);
                assert!(!o.status.success(), "{pages:?}: {}", text(&o));
                assert!(text(&o).contains("src/c.md"), "{}", text(&o));
                assert!(!text(&o).contains("src/a.md"), "{}", text(&o));
                assert!(text(&o).contains("language class twice"), "{}", text(&o));
            }
        }
    }
    // Loaded before Markdown, it is there already: but `js-extras` is loaded at each block.
    let regex = "```regex\na\n```\n";
    let extras = "```js-extras\na\n```\n";
    for (first, fine) in [(regex, true), (extras, false)] {
        let pages = [
            ("src/a.md", first),
            ("src/b.md", CODE),
            ("src/c.md", first),
            ("src/d.md", CODE),
        ];
        let (t, o) = build_code_blocks("", &pages, &[]);
        assert_eq!(o.status.success(), fine, "{first}: {}", text(&o));
        if fine {
            assert_eq!((classes(&t, "b"), classes(&t, "d")), (vec![1], vec![1]));
        }
    }
    // Languages that Markdown doesn't depend on, unless one that changes them is there too.
    let pages = [
        ("src/a.md", CODE),
        ("src/b.md", "```java\na\n```\n```bash\na\n```\n"),
        ("src/c.md", CODE),
    ];
    let (t, o) = build_code_blocks("", &pages, &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!((classes(&t, "a"), classes(&t, "c")), (vec![1], vec![1]));
}

/// What the config loaded before any page is there for every page.
#[test]
fn markdown_that_the_config_loaded_again_gives_every_code_block_its_class_twice() {
    if !has_node() {
        return;
    }
    let pages = [("src/a.md", CODE), ("src/b.md", CODE)];
    for (config, times) in [
        (r#"load(["markdown"]); load(["regex"]);"#, 2),
        (r#"load(["markdown"]); load(["regex"]); load(["yaml"]);"#, 3),
        (r#"load(["regex"]); load(["markdown"]);"#, 1),
    ] {
        for args in [&[][..], &["--no-order-check"]] {
            let (t, o) = build_code_blocks(config, &pages, args);
            assert!(o.status.success(), "{config}: {}", text(&o));
            assert_eq!(
                (classes(&t, "a"), classes(&t, "b")),
                (vec![times], vec![times]),
                "{config}"
            );
        }
    }
    // A page that loads it again after that.
    let pages = [("src/a.md", CODE), ("src/b.md", YAML), ("src/c.md", CODE)];
    let config = r#"load(["markdown"]); load(["regex"]);"#;
    let (_t, o) = build_code_blocks(config, &pages, &[]);
    assert!(
        !o.status.success() && text(&o).contains("src/c.md"),
        "{}",
        text(&o)
    );
}

/// A filter that loads a language itself, without the plugin.
#[test]
fn a_filter_that_loads_markdown_again_counts_for_the_class_of_a_code_block() {
    if !has_node() {
        return;
    }
    let pages = [
        ("src/a.md", CODE),
        ("src/b.md", "{{ 1 | own }}\n"),
        ("src/c.md", CODE),
    ];
    for body in [
        r#"load(["regex"]);"#,
        r#"if (!Prism.languages.regex) load(["regex"]);"#,
        r#"load(["markdown"]);"#,
    ] {
        let config: &'static str = Box::leak(
            format!(r#"c.addFilter("own", () => {{ {body} return "own"; }});"#).into_boxed_str(),
        );
        let (_t, o) = build_code_blocks(config, &pages, &[]);
        assert!(!o.status.success(), "{body}: {}", text(&o));
        assert!(text(&o).contains("src/c.md"), "{body}: {}", text(&o));
    }
}

/// The front matter of a Markdown fence in the site's own markdown-it is YAML only when a page
/// 11ty renders earlier loaded it, whichever page Node highlighted first.
#[test]
fn front_matter_in_the_library_s_markdown_fence_follows_11ty_s_page_order() {
    if !has_node() {
        return;
    }
    // With and without YAML that Node highlighted for a later page already: it is there from the
    // first render on, and was told with that page.
    let later_first = r#"const { languages } = exports;
exports.first = () => { languages.yaml ??= {}; };"#;
    for prism in ["", later_first] {
        let extra = Extra {
            prism,
            ..Extra::default()
        };
        let pages = [("src/a.md", FRONT), ("src/b.md", YAML), ("src/c.md", FRONT)];
        let (t, o) = build_front_matter(extra, &pages, &[]);
        assert!(o.status.success(), "{}", text(&o));
        assert_eq!(fronts(&t, "a"), ["text"]);
        assert_eq!(fronts(&t, "c"), ["yaml"]);
    }
}

/// Markdown with front matter and a code block in a language.
const FRONT_AND_CODE: &str = "````markdown\n---\na: 1\n---\n```sh\nls\n```\n````\n";
const CODE: &str = "````markdown\n```sh\nls\n```\n````\n";

/// How often each code block in Markdown in the page `page` has its language class.
fn classes(t: &tempfile::TempDir, page: &str) -> Vec<usize> {
    let html = fs::read_to_string(t.path().join(format!("_site/{page}/index.html"))).unwrap();
    html.split("token code-block")
        .skip(1)
        .map(|rest| rest.split('"').next().unwrap().matches("language-").count())
        .collect()
}

/// Prism loads Markdown again once a page loads YAML, and then writes the class of a code block
/// in Markdown twice. Pages before that one have it once, though Node renders those with front
/// matter again after it, and the pages that show them (#1779, anistark/blog).
#[test]
fn a_code_block_before_yaml_keeps_one_class_when_its_page_is_rendered_again() {
    if !has_node() {
        return;
    }
    let reader = format!(
        "---\ntags: reader\n---\n{{% for p in collections.post %}}{{{{ p.content }}}}{{% endfor %}}\n\n{CODE}"
    );
    let post = format!("---\ntags: post\n---\n{FRONT_AND_CODE}");
    let pages = [
        ("src/a.md", post.as_str()),
        ("src/b.md", reader.as_str()),
        ("src/c.md", YAML),
    ];
    // Markdown that the config loaded is loaded again whichever page Node renders first.
    let loaded = Extra {
        config_function: r#"load(["markdown"]);"#,
        ..Extra::default()
    };
    for extra in [loaded, Extra::default()] {
        for args in [&[][..], &["--no-order-check"]] {
            let (t, o) = build_front_matter(extra, &pages, args);
            assert!(o.status.success(), "{}", text(&o));
            assert_eq!(fronts(&t, "a"), ["text"]);
            assert_eq!(classes(&t, "a"), [1], "{args:?}");
            assert_eq!(classes(&t, "b"), [1, 1], "{args:?}");
        }
    }
    // After the page's own YAML 11ty writes it twice.
    let own = format!("{FRONT_AND_CODE}\n{YAML}\n{FRONT_AND_CODE}");
    let (_t, o) = build_front_matter(Extra::default(), &[("src/a.md", &own)], &[]);
    assert!(!o.status.success(), "{}", text(&o));
    assert!(text(&o).contains("language class twice"), "{}", text(&o));
}

/// Markdown is there from the config on, and a page that starts with `WAIT` goes on only after the
/// `load` filter of another page has loaded its languages, so Node always highlights it after that.
/// Where Node renders the pages one by one (the order check), it goes on by itself.
const LOAD_FIRST: Extra = Extra {
    prism: "",
    config_file: "",
    config_function: r#"load(["markdown"]);
  let done;
  const loaded = new Promise((resolve) => { done = resolve; });
  c.addAsyncFilter("wait", async () => {
    await Promise.race([loaded, new Promise((resolve) => setTimeout(resolve, 3000))]);
    return "";
  });
  c.addFilter("load", (names) => {
    for (const name of names.split(" ")) if (!Prism.languages[name]) load([name]);
    done();
    return names;
  });"#,
};
const WAIT: &str = "{{ 1 | wait }}\n\n";

/// YAML that a filter loads in Prism itself makes it load Markdown again too.
#[test]
fn a_code_block_before_yaml_from_a_filter_keeps_one_class_when_rendered_again() {
    if !has_node() {
        return;
    }
    let first = format!("{WAIT}{FRONT_AND_CODE}");
    let pages = [
        ("src/a.md", first.as_str()),
        ("src/b.md", "{{ 'yaml' | load }}\n"),
    ];
    let (t, o) = build_front_matter(LOAD_FIRST, &pages, &["--no-order-check"]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(fronts(&t, "a"), ["text"]);
    assert_eq!(classes(&t, "a"), [1]);
}

/// A page without front matter is rendered once, after the YAML of a later page here.
#[test]
fn a_code_block_without_front_matter_before_yaml_has_its_class_once() {
    if !has_node() {
        return;
    }
    let first = format!("{WAIT}{CODE}");
    let pages = [
        ("src/a.md", first.as_str()),
        ("src/b.md", "{{ 'yaml' | load }}\n"),
    ];
    for args in [&[][..], &["--no-order-check"]] {
        let (t, o) = build_front_matter(LOAD_FIRST, &pages, args);
        assert!(o.status.success(), "{}", text(&o));
        assert_eq!(classes(&t, "a"), [1], "{args:?}");
    }
}

/// YAML comes first, so Markdown is loaded once, though Node highlights Markdown before it here.
#[test]
fn a_code_block_after_yaml_has_its_class_once_when_node_loads_markdown_first() {
    if !has_node() {
        return;
    }
    let late = Extra {
        config_function: r#"let done;
  const loaded = new Promise((resolve) => { done = resolve; });
  c.addAsyncFilter("wait", async () => {
    await Promise.race([loaded, new Promise((resolve) => setTimeout(resolve, 3000))]);
    return "";
  });
  c.addFilter("go", () => { setTimeout(done, 200); return ""; });
  c.addAsyncFilter("pause", async () => {
    await loaded;
    await new Promise((resolve) => setTimeout(resolve, 400));
    return "";
  });"#,
        ..Extra::default()
    };
    let first = format!("{WAIT}{YAML}");
    let second = format!("{{{{ 1 | go }}}}\n\n{CODE}");
    let third = format!("{{{{ 1 | pause }}}}\n\n{CODE}");
    let pages = [
        ("src/a.md", first.as_str()),
        ("src/b.md", second.as_str()),
        ("src/c.md", third.as_str()),
    ];
    for args in [&[][..], &["--no-order-check"]] {
        let (t, o) = build_front_matter(late, &pages, args);
        assert!(o.status.success(), "{}", text(&o));
        assert_eq!(classes(&t, "b"), [1], "{args:?}");
        assert_eq!(classes(&t, "c"), [1], "{args:?}");
    }
}

/// 11ty renders layouts after every page's content, so a code block there has the class twice once
/// any page has loaded YAML after Markdown.
#[test]
fn a_code_block_in_a_markdown_layout_has_its_class_as_after_every_page() {
    if !has_node() {
        return;
    }
    let layout = format!("{{{{ content }}}}\n\n{CODE}");
    let page = "---\nlayout: l.md\n---\nhello\n";
    let loaded = Extra {
        config_function: r#"load(["markdown"]);"#,
        ..Extra::default()
    };
    for (other, times) in [("hello\n", 1), (YAML, 2)] {
        let pages = [
            ("src/_includes/l.md", layout.as_str()),
            ("src/a.md", page),
            ("src/b.md", other),
        ];
        let (t, o) = build_front_matter(loaded, &pages, &[]);
        assert!(o.status.success(), "{}", text(&o));
        assert_eq!(classes(&t, "a"), [times]);
    }
}

/// A language that a filter loads after YAML keeps its own hooks on a page that is rendered again:
/// only what loading Markdown again added is left out.
#[test]
fn a_language_loaded_after_yaml_keeps_its_hooks_when_a_page_before_it_is_rendered_again() {
    if !has_node() {
        return;
    }
    let first = format!("{WAIT}{FRONT_AND_CODE}\n```php\n<?php\n```\n");
    let pages = [
        ("src/a.md", first.as_str()),
        ("src/b.md", "{{ 'yaml php' | load }}\n"),
    ];
    for args in [&[][..], &["--no-order-check"]] {
        let (t, o) = build_front_matter(LOAD_FIRST, &pages, args);
        assert!(o.status.success(), "{}", text(&o));
        assert_eq!(fronts(&t, "a"), ["text"], "{args:?}");
        assert_eq!(classes(&t, "a"), [1], "{args:?}");
        let html = fs::read_to_string(t.path().join("_site/a/index.html")).unwrap();
        assert!(html.contains("php hooks: 1"), "{args:?}: {html}");
    }
}

/// YAML between two Markdown fences of a page is there for the second one only.
#[test]
fn front_matter_in_the_library_s_markdown_is_settled_fence_by_fence() {
    if !has_node() {
        return;
    }
    let page = format!("{FRONT}\n{YAML}\n{FRONT}");
    let (t, o) = build_front_matter(Extra::default(), &[("src/a.md", &page)], &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(fronts(&t, "a"), ["text", "yaml"]);
}

/// YAML that a filter highlights with the same library counts as loaded by the page that uses it.
#[test]
fn yaml_a_filter_highlights_is_loaded_for_the_library_s_front_matter() {
    if !has_node() {
        return;
    }
    let page = format!("{YAML_IN_FILTER}\n{FRONT}");
    let one = [("src/a.md", page.as_str())];
    let later = [("src/a.md", page.as_str()), ("src/b.md", YAML)];
    let earlier = [("src/a.md", YAML_IN_FILTER), ("src/b.md", FRONT)];
    for (pages, page) in [(&one[..], "a"), (&later[..], "a"), (&earlier[..], "b")] {
        let (t, o) = build_front_matter(Extra::default(), pages, &[]);
        assert!(o.status.success(), "{}", text(&o));
        assert_eq!(fronts(&t, page), ["yaml"], "{pages:?}");
    }
    // Before the page that loads it, it is text.
    let (t, o) = build_front_matter(
        Extra::default(),
        &[("src/a.md", FRONT), ("src/b.md", YAML_IN_FILTER)],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(fronts(&t, "a"), ["text"]);
}

/// Front matter that a filter highlights follows the order Node renders in: where a page loads
/// YAML, it is refused.
#[test]
fn front_matter_a_filter_highlights_is_refused_when_a_page_loads_yaml() {
    if !has_node() {
        return;
    }
    let both = format!("{FRONT_IN_FILTER}\n{FRONT}");
    for pages in [
        [
            ("src/a.md", FRONT),
            ("src/b.md", YAML),
            ("src/c.md", FRONT_IN_FILTER),
        ],
        [
            ("src/a.md", YAML),
            ("src/b.md", FRONT),
            ("src/c.md", both.as_str()),
        ],
    ] {
        // The order check refuses it too, when Node happened to have YAML.
        let (_t, o) = build_front_matter(Extra::default(), &pages, &[]);
        assert!(!o.status.success(), "{}", text(&o));
        let (_t, o) = build_front_matter(Extra::default(), &pages, &["--no-order-check"]);
        assert!(!o.status.success(), "{}", text(&o));
        assert!(
            text(&o).contains("outside the page's own Markdown"),
            "{}",
            text(&o)
        );
    }
    // Nothing loads YAML: it is text in any order.
    let (t, o) = build_front_matter(
        Extra::default(),
        &[("src/a.md", FRONT_IN_FILTER), ("src/b.md", FRONT)],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(fronts(&t, "a"), ["text"]);
    assert_eq!(fronts(&t, "b"), ["text"]);
}

/// YAML counts as loaded by a page with Markdown that Brrrty's own renderer refuses.
#[test]
fn yaml_beside_markdown_brrrty_refuses_is_loaded_for_later_pages() {
    if !has_node() {
        return;
    }
    let first = format!("[docs]: C:\\path\\\n\n{YAML}");
    let (t, o) = build_front_matter(
        Extra::default(),
        &[("src/a.md", &first), ("src/b.md", FRONT)],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(fronts(&t, "b"), ["yaml"]);
}

/// YAML that the config itself loads in Prism is there before any page, in the library's Markdown
/// and in a filter.
#[test]
fn yaml_the_config_loads_in_prism_is_there_for_every_page() {
    if !has_node() {
        return;
    }
    let file = Extra {
        config_file: r#"load(["yaml"]);"#,
        ..Extra::default()
    };
    let function = Extra {
        config_function: r#"load(["yaml"]);"#,
        ..Extra::default()
    };
    let one = [("src/a.md", FRONT)];
    let later = [("src/a.md", FRONT), ("src/b.md", YAML)];
    let filter = [("src/a.md", FRONT_IN_FILTER), ("src/b.md", YAML)];
    for extra in [file, function] {
        for pages in [&one[..], &later, &filter] {
            for args in [&[][..], &["--no-order-check"]] {
                let (t, o) = build_front_matter(extra, pages, args);
                assert!(o.status.success(), "{}", text(&o));
                assert_eq!(fronts(&t, "a"), ["yaml"], "{pages:?}");
            }
        }
    }
}

/// YAML that a filter loads in Prism without the plugin counts for the page that uses it.
#[test]
fn yaml_a_filter_loads_in_prism_itself_is_loaded_for_the_library_s_front_matter() {
    if !has_node() {
        return;
    }
    const OWN: &str = "{{ 'a: 1' | hl }}\n";
    let page = format!("{OWN}\n{FRONT}");
    let same = [("src/a.md", page.as_str())];
    let earlier = [("src/a.md", OWN), ("src/b.md", FRONT)];
    for (pages, page) in [(&same[..], "a"), (&earlier[..], "b")] {
        let (t, o) = build_front_matter(Extra::default(), pages, &["--no-order-check"]);
        assert!(o.status.success(), "{}", text(&o));
        assert_eq!(fronts(&t, page), ["yaml"], "{pages:?}");
    }
    let (t, o) = build_front_matter(
        Extra::default(),
        &[("src/a.md", FRONT), ("src/b.md", OWN)],
        &["--no-order-check"],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(fronts(&t, "a"), ["text"]);
}

/// A filter that finds YAML in Prism may be the first to load it in 11ty's order: front matter
/// after it is refused, never text.
#[test]
fn front_matter_after_a_filter_that_found_yaml_in_prism_is_refused() {
    if !has_node() {
        return;
    }
    // `before` stands for YAML that Node highlighted for another page already.
    let extra = Extra {
        prism: r#"const { languages } = exports;
exports.before = () => { languages.yaml ??= {}; };"#,
        config_function: r#"c.addFilter("found", () => {
    Prism.before();
    return Prism.languages.yaml ? "found" : "none";
  });"#,
        ..Extra::default()
    };
    let (_t, o) = build_front_matter(
        extra,
        &[("src/a.md", "{{ 'a' | found }}\n"), ("src/b.md", FRONT)],
        &["--no-order-check"],
    );
    assert!(!o.status.success(), "{}", text(&o));
    assert!(text(&o).contains("uses Prism's YAML"), "{}", text(&o));
}

/// `this.page` of a filter or shortcode is the page's own `page` in 11ty, so what one writes to it
/// shows on that page and in the collections. Brrrty can't carry that, so it refuses (#1633).
#[test]
fn a_write_to_this_page_is_refused_not_lost() {
    let config = r#"
module.exports = (c) => {
  c.addShortcode("mark", function () { this.page.extra = "E"; return "m"; });
  c.addPairedShortcode("pair", function (s) { this.page.extra = "E"; return s; });
  c.addFilter("fm", function () { this.page.extra = "E"; return "m"; });
  return { dir: { input: "src" } };
};
"#;
    let later = "---\ndate: 2021-03-05\n---\n{% for p in collections.all %}{{ p.page.extra }};{% endfor %}\n";
    let computed = |call: &str| {
        format!(
            "---\ndate: 2021-03-04\neleventyComputed:\n  x: \"{call}\"\n---\n{{{{ x }}}}{{{{ page.extra }}}}\n"
        )
    };
    for ext in ["njk", "liquid"] {
        let pages = [
            "---\ndate: 2021-03-04\n---\n{% mark %}{{ page.extra }}\n".to_string(),
            "---\ndate: 2021-03-04\n---\n{% pair %}y{% endpair %}{{ page.extra }}\n".to_string(),
            "---\ndate: 2021-03-04\n---\n{{ 1 | fm }}{{ page.extra }}\n".to_string(),
            computed("{% mark %}"),
            computed("{{ 1 | fm }}"),
            "---\ndate: 2021-03-04\npermalink: \"/p/{% mark %}/\"\n---\n{{ page.extra }}\n"
                .to_string(),
        ];
        for page in pages {
            let (t, o) = build_with(
                &[
                    (
                        "brrrty.config.rhai",
                        "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
                    ),
                    ("eleventy.config.js", config),
                    (&format!("src/a.{ext}"), &page),
                    ("src/b.njk", later),
                ],
                &[],
            );
            assert!(!o.status.success(), "{ext} {page}: {}", text(&o));
            assert!(
                text(&o).contains("changes the data it is given"),
                "{ext} {page}: {}",
                text(&o)
            );
            assert!(
                !t.path().join("_site/a/index.html").exists(),
                "{ext} {page}"
            );
            assert!(
                !t.path().join("_site/p/m/index.html").exists(),
                "{ext} {page}"
            );
            // The page that shows the value isn't written without it either.
            assert!(
                !t.path().join("_site/b/index.html").exists(),
                "{ext} {page}"
            );
        }
    }
}

/// `this.page` is the same object as the template's `page` and a collection item's (#1117).
#[test]
fn this_page_is_the_same_object_as_page() {
    let config = r#"
module.exports = (c) => {
  c.addFilter("f", function (page) { return [page === this.page, page.url === this.page.url].join(); });
  c.addFilter("at", function (items) { return items.findIndex((i) => i.page === this.page); });
  c.addShortcode("s", function (page) { return [page === this.page, page.url === this.page.url].join(); });
  return { dir: { input: "src" } };
};
"#;
    let body = "{{ page | f }} {{ collections.t | at }} {% s page %}\n";
    let n = format!("---\ndate: 2021-03-04\npermalink: /n.txt\ntags: t\n---\n{body}");
    let l = format!("---\ndate: 2021-03-05\npermalink: /l.txt\ntags: t\n---\n{body}");
    let (t, o) = build_with(
        &[
            (
                "brrrty.config.rhai",
                "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
            ),
            ("eleventy.config.js", config),
            ("src/n.njk", &n),
            ("src/l.liquid", &l),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    let read = |f: &str| fs::read_to_string(t.path().join("_site").join(f)).unwrap();
    assert_eq!(read("n.txt").trim_end(), "true,true 0 true,true");
    assert_eq!(read("l.txt").trim_end(), "true,true 1 true,true");
}

/// A page's functions may keep something on `this.page` for each other, as 11ty has one `page` for
/// all of a page's calls: footnotes, a counter, a cache. Nothing else looks at it, so the pages are
/// right and aren't refused (#1745). Expected output: real 11ty 3.1.8.
#[test]
fn what_functions_keep_on_this_page_for_each_other_is_followed() {
    let config = r#"
module.exports = (c) => {
  c.addPairedShortcode("fn", function (s) { (this.page.notes ||= []).push(s); return "[" + this.page.notes.length + "]"; });
  c.addShortcode("notes", function () { return (this.page.notes || []).join(); });
  c.addFilter("count", function (s) { this.page.n = (this.page.n || 0) + 1; return s + this.page.n; });
  c.addFilter("cache", function (s) { this.page._c ??= { by: s }; return this.page._c.by; });
  return { dir: { input: "src" } };
};
"#;
    let body = "{% fn %}a{% endfn %}{% fn %}b{% endfn %}{% notes %} {{ 'x' | count }}{{ 'x' | count }} {{ 'p' | cache }}{{ 'q' | cache }}\n";
    let paged = format!(
        "---\npagination:\n  data: l\n  size: 1\nl: [1, 2]\npermalink: \"/p-EXT/{{{{ pagination.pageNumber }}}}/\"\n---\n{body}"
    );
    let in_layout = "---\nlayout: l.njk\n---\n{% fn %}a{% endfn %}{% fn %}b{% endfn %}\n";
    let (t, o) = build_with(
        &[
            ("eleventy.config.js", config),
            ("src/_includes/l.njk", "{{ content | safe }}{% notes %}"),
            ("src/a.njk", body),
            ("src/b.liquid", body),
            ("src/c.njk", &paged.replace("EXT", "njk")),
            ("src/d.liquid", &paged.replace("EXT", "liquid")),
            ("src/e.njk", in_layout),
            ("src/f.liquid", in_layout),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    let read = |f: &str| fs::read_to_string(t.path().join("_site").join(f)).unwrap();
    for page in ["a", "b", "p-njk/0", "p-njk/1", "p-liquid/0", "p-liquid/1"] {
        let html = read(&format!("{page}/index.html"));
        assert_eq!(html, "[1][2]a,b x1x2 pp\n", "{page}");
    }
    for page in ["e", "f"] {
        let html = read(&format!("{page}/index.html"));
        assert_eq!(html, "[1][2]\na,b", "{page}");
    }
}

/// On a paginated page, 11ty's `this.page` isn't the object a collection item has (#1745).
#[test]
fn this_page_of_a_paginated_page_is_no_collection_items_page() {
    let config = r#"
module.exports = (c) => {
  c.addFilter("at", function (items) { return items.findIndex((i) => i.page === this.page); });
  return { dir: { input: "src" } };
};
"#;
    for all in ["true", "false"] {
        let page = |ext: &str| {
            format!(
                "---\ntags: t\npagination:\n  data: l\n  size: 1\n  addAllPagesToCollections: {all}\nl: [1, 2]\npermalink: \"/{ext}{{{{ pagination.pageNumber }}}}.txt\"\n---\n{{{{ collections.t | at }}}}\n"
            )
        };
        let (t, o) = build_with(
            &[
                ("eleventy.config.js", config),
                ("src/a.njk", &page("n")),
                ("src/b.liquid", &page("l")),
            ],
            &[],
        );
        assert!(o.status.success(), "{}", text(&o));
        for f in ["n0", "n1", "l0", "l1"] {
            let out = fs::read_to_string(t.path().join(format!("_site/{f}.txt"))).unwrap();
            assert_eq!(out, "-1\n", "{f}, all: {all}");
        }
    }
}

const KEEPS_ON_PAGE: &str = r#"
module.exports = (c) => {
  c.addFilter("n", function (s) { (this.page.notes ||= []).push(s); return s + this.page.notes.length; });
  c.addFilter("list", function () { return (this.page.notes || []).join(); });
  c.addFilter("theirs", (l) => l.map((i) => String((i.page.notes || []).length)).join());
  c.addFilter("keys", (l) => l.map((i) => String("notes" in i.page)).join());
  c.addTransform("t", function (s) { return s + (this.page.notes || []).join(); });
  c.addFilter("v8", function () { const v8 = require("v8"); return v8.deserialize(v8.serialize(this.page)).url; });
  return { dir: { input: "src" } };
};
"#;

/// 11ty has one `page` from the page's computed text and `permalink` to its transforms, so what is
/// kept on it goes along, on a paginated page too. Expected output: real 11ty 3.1.8.
#[test]
fn what_is_kept_on_this_page_goes_from_the_data_to_the_transforms() {
    let computed = "---\neleventyComputed:\n  x: \"{{ 'x' | n }}\"\n---\n{{ x }} {{ 'b' | n }}\n";
    let link = "---\npermalink: \"/EXT/{{ 'p' | n }}/\"\n---\n{{ 'b' | n }} {{ 1 | v8 }}\n";
    let (t, o) = build_with(
        &[
            ("eleventy.config.js", KEEPS_ON_PAGE),
            ("src/a.njk", computed),
            ("src/b.liquid", computed),
            ("src/c.njk", &link.replace("EXT", "njk")),
            ("src/d.liquid", &link.replace("EXT", "liquid")),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    let read = |f: &str| fs::read_to_string(t.path().join("_site").join(f)).unwrap();
    assert_eq!(read("a/index.html"), "x1 b2\nx,b");
    assert_eq!(read("b/index.html"), "x1 b2\nx,b");
    assert_eq!(read("njk/p1/index.html"), "b2 /njk/p1/\np,b");
    assert_eq!(read("liquid/p1/index.html"), "b2 /liquid/p1/\np,b");
}

/// Where anything but the page's own functions looks for what they keep, the pages are refused, and
/// the one that shows it isn't written without it (#1633).
#[test]
fn what_is_kept_on_this_page_and_read_elsewhere_is_refused() {
    let page = "---\ntags: t\n---\n{{ 'u' | n }}\n";
    for (name, reader) in [
        ("z.njk", "{{ collections.t | theirs }}"),
        ("z.liquid", "{{ collections.t | keys }}"),
        (
            "z.njk",
            "{% for i in collections.t %}{{ i.page.notes }}{% endfor %}",
        ),
        (
            "z.liquid",
            "{% for i in collections.t %}{{ i.page.notes }}{% endfor %}",
        ),
        ("z.njk", "{{ 'u' | n }}{{ page | dump }}"),
        ("z.liquid", "{{ 'u' | n }}{{ page | json }}"),
        (
            "z.njk",
            "{{ 'u' | n }}{% for k, v in page %}{{ k }}{% endfor %}",
        ),
    ] {
        // Of one language, so that 11ty renders it first.
        let before = name.replace("z.", "src/a.");
        let (t, o) = build_with(
            &[
                ("eleventy.config.js", KEEPS_ON_PAGE),
                (&before, page),
                (&format!("src/{name}"), reader),
            ],
            &[],
        );
        assert!(!o.status.success(), "{name} {reader}: {}", text(&o));
        assert!(
            text(&o).contains("changes the data it is given"),
            "{name} {reader}: {}",
            text(&o)
        );
        assert!(
            !t.path().join("_site/z/index.html").exists(),
            "{name} {reader}"
        );
    }
}

/// 11ty takes the last `setTemplateFormats` call, so a literal one `brrrty init` could port must
/// not win over a later one that Node runs (the `null` case: brrrty/corpus
/// `probes/formats-1708-null-after`).
#[test]
fn a_set_call_left_for_node_beats_an_earlier_literal_one() {
    if !has_node() {
        return;
    }
    // The later calls, and the page 11ty then builds.
    for (later, built) in [
        (
            r#"c.setTemplateFormats(["htm"].concat("l").join(""));"#,
            "c",
        ),
        (
            r#"if (process.cwd()) { c.setTemplateFormats(["html"]); } c.setTemplateFormats(["html"].join());"#,
            "c",
        ),
        (
            r#"if (process.cwd()) { c.setTemplateFormats(["html"]); }"#,
            "c",
        ),
        (r#"c.setTemplateFormats(null);"#, "b"),
    ] {
        let config = format!(
            "module.exports = function (c) {{\n  c.setTemplateFormats([\"md\"]);\n  {later}\n  return {{ templateFormats: [\"njk\"], dir: {{ input: \"src\" }} }};\n}};\n"
        );
        let t = site(&[
            (".eleventy.js", config.as_str()),
            ("src/a.md", "a"),
            ("src/b.njk", "b"),
            ("src/c.html", "c"),
        ]);
        let o = run(t.path(), "init", &["-y"]);
        assert!(o.status.success(), "{later}: {}", text(&o));
        let o = run(t.path(), "build", &[]);
        assert!(o.status.success(), "{later}: {}", text(&o));
        for page in ["a", "b", "c"] {
            assert_eq!(
                t.path().join(format!("_site/{page}/index.html")).exists(),
                page == built,
                "{later}: {page}: {}",
                text(&o)
            );
        }
    }
}

/// An empty list is a list: 11ty then writes no pages. Which values mean no call depends on the
/// 11ty version (brrrty/corpus `probes/formats-1708-*`). Each config is built as written and
/// after `brrrty init`.
#[test]
fn an_empty_template_formats_list_builds_no_pages() {
    if !has_node() {
        return;
    }
    const RETURNED: &str = r#"templateFormats: ["md", "njk"], "#;
    const ALL: &[&str] = &["a", "b", "c"];
    const LIST: &[&str] = &["a", "b"];
    // The calls, the returned list, and the pages 11ty 3, 2 and 1 build.
    type Pages = &'static [&'static str];
    let cases: &[(&str, &str, [Pages; 3])] = &[
        ("c.setTemplateFormats([]);", RETURNED, [&[], &[], &[]]),
        ("c.setTemplateFormats([]);", "", [&[], &[], &[]]),
        ("c.setTemplateFormats([].concat([]));", "", [&[], &[], &[]]),
        // 1.x builds its defaults, not the returned list.
        ("c.setTemplateFormats(null);", RETURNED, [LIST, LIST, ALL]),
        ("c.setTemplateFormats(false);", RETURNED, [LIST, &[], ALL]),
        ("c.setTemplateFormats(0);", RETURNED, [LIST, &[], ALL]),
        (
            "c.setTemplateFormats(undefined);",
            RETURNED,
            [LIST, LIST, LIST],
        ),
        (r#"c.setTemplateFormats("");"#, RETURNED, [LIST, &[], &[]]),
        (
            r#"c.setTemplateFormats(["html"]); c.setTemplateFormats(null);"#,
            RETURNED,
            [LIST, LIST, ALL],
        ),
        (
            r#"c.setTemplateFormats(["html"]); c.setTemplateFormats();"#,
            RETURNED,
            [LIST, LIST, LIST],
        ),
        ("c.setTemplateFormats(null);", "", [ALL, ALL, ALL]),
        (
            r#"c.setTemplateFormats(["html"]); c.addPlugin((p) => p.setTemplateFormats(null));"#,
            RETURNED,
            [&["c"], LIST, ALL],
        ),
        ("", "templateFormats: [], ", [&[], &[], &[]]),
        // Brrrty refuses a name with a dot, but not in a list that a call replaces.
        (
            r#"c.setTemplateFormats(["html"]);"#,
            r#"templateFormats: [".jpg"], "#,
            [&["c"], &["c"], &["c"]],
        ),
    ];
    let check = |column: usize, version: &str, init: bool| {
        for (calls, returned, built) in cases {
            let built = built[column];
            // The filter keeps the config on Node after `init`.
            let config = format!(
                "module.exports = function (c) {{\n  c.addFilter(\"sh\", (s) => s + process.cwd());\n  {calls}\n  return {{ {returned}dir: {{ input: \"src\" }} }};\n}};\n"
            );
            let eleventy = format!(r#"{{ "name": "@11ty/eleventy", "version": "{version}" }}"#);
            let package =
                format!(r#"{{ "devDependencies": {{ "@11ty/eleventy": "{version}" }} }}"#);
            let files = [
                (".eleventy.js", config.as_str()),
                ("package.json", package.as_str()),
                ("node_modules/@11ty/eleventy/index.js", ""),
                (
                    "node_modules/@11ty/eleventy/package.json",
                    eleventy.as_str(),
                ),
                ("src/a.md", "a"),
                ("src/b.njk", "b"),
                ("src/c.html", "c"),
            ];
            let case = format!("{version}, init {init}: {calls} {returned}");
            let (t, o) = if init {
                let t = site(&files);
                let o = run(t.path(), "init", &["-y"]);
                assert!(o.status.success(), "{case}: {}", text(&o));
                let o = run(t.path(), "build", &[]);
                (t, o)
            } else {
                build_with(&files, &[])
            };
            assert!(o.status.success(), "{case}: {}", text(&o));
            let pages: Vec<&str> = ALL
                .iter()
                .copied()
                .filter(|p| t.path().join(format!("_site/{p}/index.html")).exists())
                .collect();
            assert_eq!(pages, built, "{case}: {}", text(&o));
        }
    };
    std::thread::scope(|s| {
        for (column, version) in ["3.1.8", "2.0.1", "1.0.2"].into_iter().enumerate() {
            for init in [false, true] {
                let check = &check;
                s.spawn(move || check(column, version, init));
            }
        }
    });
}

/// 11ty hands a template the object `addGlobalData` gave. A class instance or a Set can't cross
/// to Brrrty, so a page that reads one is refused by name, not written with empty text (#1578).
#[test]
fn global_data_that_cannot_cross_is_refused_by_the_pages_that_read_it() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        (
            "eleventy.config.js",
            r#"module.exports = function (c) {
  class Store { constructor() { this.u = 1; } }
  c.addGlobalData("store", () => new Store());
  c.addGlobalData("bag", new Set([1]));
  c.addGlobalData("nest.deep", () => ({ plain: "p", held: new Store() }));
  return { dir: { input: "src" } };
};
"#,
        ),
        ("src/a.njk", "[{{ store.u }}|{{ store }}]"),
        ("src/b.liquid", "[{{ store.u }}]"),
        ("src/c.njk", "[{{ bag.size }}]"),
        (
            "src/d.11ty.js",
            "module.exports = class { render(data) { return `[${data.store.u}]`; } };",
        ),
        ("src/e.njk", "[{{ nest.deep.held.u }}]"),
        ("src/ok.njk", "[{{ nest.deep.plain }}]"),
    ]);
    let o = run(t.path(), "build", &[]);
    let said = text(&o);
    assert!(!o.status.success(), "{said}");
    let out = t.path().join("_site");
    for page in ["a", "b", "c", "d", "e"] {
        assert!(
            !out.join(page).join("index.html").exists(),
            "{page} was written\n{said}"
        );
    }
    for name in ["store", "bag", "nest.deep.held"] {
        assert!(said.contains(&format!("{name} (from ")), "{name}\n{said}");
    }
    assert_eq!(
        fs::read_to_string(out.join("ok/index.html")).unwrap(),
        "[p]",
        "{said}"
    );
}

/// A key that changes how pages are built can't be left to the pages that read it.
#[test]
fn global_data_that_cannot_cross_under_a_build_key_refuses_every_page() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        (
            "eleventy.config.js",
            r#"module.exports = function (c) {
  c.addGlobalData("tags", () => new Set(["x"]));
  return { dir: { input: "src" } };
};
"#,
        ),
        ("src/a.njk", "plain"),
    ]);
    let o = run(t.path(), "build", &[]);
    let said = text(&o);
    assert!(!o.status.success(), "{said}");
    assert!(said.contains("`tags`"), "{said}");
    assert!(!t.path().join("_site/a/index.html").exists(), "{said}");
}

/// A site whose config gives `globals` and then runs `more`, with a template `src/a.njk` of
/// `{{ z }}` and the other `files`.
fn site_with_globals(globals: &str, more: &str, files: &[(&str, &str)]) -> tempfile::TempDir {
    let config = format!(
        "class Store {{ constructor() {{ this.u = 1; }} }}\nmodule.exports = function (c) {{\n  {globals}\n  {more}\n  return {{ dir: {{ input: \"src\" }} }};\n}};\n"
    );
    let mut all = vec![
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        ("eleventy.config.js", config.as_str()),
    ];
    all.extend_from_slice(files);
    site(&all)
}

/// Values of `addGlobalData` that can't cross, at the top and inside a plain object.
const CANNOT_CROSS: &[&str] = &[
    r#"c.addGlobalData("store", () => new Store());"#,
    r#"c.addGlobalData("store", new Set(["x"]));"#,
    r#"c.addGlobalData("store", process.env);"#,
    r#"c.addGlobalData("store", () => new (class List extends Array {})());"#,
    r#"c.addGlobalData("store", { u: new Set(["x"]), list: [new Store()] });"#,
    r#"c.addGlobalData("store", new Map([["a", new Set([1, 2])]]));"#,
    r#"c.addGlobalData("store", 10n);"#,
];

/// Expected from 11ty 3.1.8: handing a `_data` function the config's global data reads none of it
/// (#1578).
#[test]
fn a_data_function_that_does_not_read_what_cannot_cross_loads() {
    if !has_node() {
        return;
    }
    for globals in CANNOT_CROSS {
        for z in [
            "() => 'z'",
            "async (c) => 'z'",
            "({ store, ...rest }) => 'z'",
        ] {
            // Taking a BigInt out by name is a read of it: nothing can stand for one.
            if globals.contains("10n") && z.contains("store") {
                continue;
            }
            let t = site_with_globals(
                globals,
                "",
                &[
                    ("src/_data/z.js", &format!("module.exports = {z};")),
                    ("src/a.njk", "[{{ z }}]"),
                ],
            );
            let o = run(t.path(), "build", &[]);
            assert!(o.status.success(), "{globals} {z}\n{}", text(&o));
            let page = fs::read_to_string(t.path().join("_site/a/index.html")).unwrap();
            assert_eq!(page, "[z]", "{globals} {z}");
        }
    }
}

#[test]
fn a_data_function_that_reads_what_cannot_cross_is_refused_by_name() {
    if !has_node() {
        return;
    }
    for (globals, z) in [
        (CANNOT_CROSS[0], "(c) => c.store.u"),
        (CANNOT_CROSS[0], "(c) => `${c.store}`"),
        (CANNOT_CROSS[0], "(c) => Object.keys(c.store).length"),
        (CANNOT_CROSS[0], "(c) => c.store instanceof Set"),
        (CANNOT_CROSS[1], "(c) => c.store.size"),
        (CANNOT_CROSS[4], "(c) => c.store.u.size"),
        (CANNOT_CROSS[5], "(c) => c.store.size"),
        // The value itself handed on: the page that reads it is refused.
        (CANNOT_CROSS[0], "(c) => c.store"),
        (CANNOT_CROSS[0], "(c) => ({ held: c.store })"),
    ] {
        let t = site_with_globals(
            globals,
            "",
            &[
                ("src/_data/z.js", &format!("module.exports = {z};")),
                ("src/a.njk", "[{{ z }}{{ z.held }}]"),
                ("src/ok.njk", "ok"),
            ],
        );
        let o = run(t.path(), "build", &[]);
        let said = text(&o);
        assert!(!o.status.success(), "{globals} {z}\n{said}");
        assert!(said.contains("data.store"), "{globals} {z}\n{said}");
        let out = t.path().join("_site");
        assert!(!out.join("a/index.html").exists(), "{globals} {z}\n{said}");
        assert!(out.join("ok/index.html").exists(), "{globals} {z}\n{said}");
    }
}

/// Expected from 11ty 3.1.8: a preprocessor that only reads `data.draft` runs on every page,
/// whatever else the page's data holds; the page after it still can't read that (#1578).
#[test]
fn a_preprocessor_that_does_not_read_what_cannot_cross_runs() {
    if !has_node() {
        return;
    }
    for globals in CANNOT_CROSS {
        let t = site_with_globals(
            globals,
            r#"c.addPreprocessor("drafts", "*", (data) => { data.seen = "s"; if (data.draft) return false; });"#,
            &[
                ("src/a.njk", "[{{ seen }}]"),
                ("src/b.md", "# hi"),
                ("src/draft.njk", "---\ndraft: true\n---\nno"),
                ("src/j.11ty.js", "module.exports = (d) => `<${d.seen}>`;"),
            ],
        );
        let o = run(t.path(), "build", &[]);
        assert!(o.status.success(), "{globals}\n{}", text(&o));
        let out = t.path().join("_site");
        let read = |p: &str| fs::read_to_string(out.join(p)).unwrap();
        assert_eq!(read("a/index.html"), "[s]", "{globals}");
        assert_eq!(read("b/index.html"), "<h1>hi</h1>\n", "{globals}");
        assert_eq!(read("j/index.html"), "<s>", "{globals}");
        assert!(!out.join("draft").exists(), "{globals}");
    }
}

#[test]
fn what_cannot_cross_is_refused_by_name_in_and_after_a_preprocessor() {
    if !has_node() {
        return;
    }
    for (preprocessor, page) in [
        ("(data) => { data.n = data.store.u; }", "[{{ n }}]"),
        ("(data) => {}", "[{{ store.u }}]"),
        ("(data) => { data.other = data.store; }", "[{{ other.u }}]"),
    ] {
        let t = site_with_globals(
            CANNOT_CROSS[0],
            &format!("c.addPreprocessor(\"p\", \"*\", {preprocessor});"),
            &[("src/a.njk", page)],
        );
        let o = run(t.path(), "build", &[]);
        let said = text(&o);
        assert!(!o.status.success(), "{preprocessor}\n{said}");
        assert!(said.contains("store"), "{preprocessor}\n{said}");
        assert!(!t.path().join("_site/a/index.html").exists(), "{said}");
    }
    // One that replaces it gives the page a value it can read.
    let t = site_with_globals(
        CANNOT_CROSS[0],
        r#"c.addPreprocessor("p", "*", (data) => { data.store = { u: 2 }; });"#,
        &[("src/a.njk", "[{{ store.u }}]")],
    );
    let o = run(t.path(), "build", &[]);
    assert!(o.status.success(), "{}", text(&o));
    let page = fs::read_to_string(t.path().join("_site/a/index.html")).unwrap();
    assert_eq!(page, "[2]");
}

/// Expected from 11ty 3.1.8: `...rest` copies each value and looks in none (#1578).
#[test]
fn a_copy_of_a_pages_data_does_not_read_what_cannot_cross() {
    if !has_node() {
        return;
    }
    for globals in CANNOT_CROSS.iter().filter(|g| !g.contains("10n")) {
        let t = site_with_globals(
            globals,
            "",
            &[
                (
                    "src/a.11ty.js",
                    "module.exports = ({ title, ...rest }) => `x${rest.page.url}${typeof rest.store}${rest.store ? 1 : 0}${Array.isArray(rest.store)}`;",
                ),
                (
                    "src/c.njk",
                    "---js\n{ eleventyComputed: { t: (d) => { const { store } = d; return d.page.url + (store ? 1 : 0); } } }\n---\n{{ t }}",
                ),
            ],
        );
        let o = run(t.path(), "build", &[]);
        assert!(o.status.success(), "{globals}\n{}", text(&o));
        let read = |p: &str| fs::read_to_string(t.path().join("_site").join(p)).unwrap();
        let list = globals.contains("Array");
        assert_eq!(
            read("a/index.html"),
            format!("x/a/object1{list}"),
            "{globals}"
        );
        assert_eq!(read("c/index.html"), "/c/1", "{globals}");
    }
}

#[test]
fn a_copy_of_what_cannot_cross_is_refused_by_name_when_it_is_read() {
    if !has_node() {
        return;
    }
    for globals in CANNOT_CROSS {
        let t = site_with_globals(
            globals,
            "",
            &[(
                "src/a.11ty.js",
                "module.exports = ({ title, ...rest }) => `${Object.keys(rest.store.u ?? rest.store)}`;",
            )],
        );
        let o = run(t.path(), "build", &[]);
        let said = text(&o);
        assert!(!o.status.success(), "{globals}\n{said}");
        assert!(said.contains("data.store"), "{globals}\n{said}");
        assert!(!t.path().join("_site/a/index.html").exists(), "{said}");
    }
}

/// A Map with a part that can't cross stops only the pages that read the Map (#1578).
#[test]
fn a_map_that_cannot_cross_is_refused_by_the_pages_that_read_it() {
    if !has_node() {
        return;
    }
    let t = site_with_globals(
        r#"c.addGlobalData("byTag", () => new Map([["a", new Set([1, 2])]]));"#,
        "",
        &[
            ("src/plain.njk", "plain"),
            ("src/b.md", "# hi"),
            ("src/a.njk", "[{{ byTag.size }}]"),
            ("src/c.liquid", "[{{ byTag.size }}]"),
            (
                "src/d.11ty.js",
                "module.exports = (d) => `${d.byTag.size}`;",
            ),
        ],
    );
    let o = run(t.path(), "build", &[]);
    let said = text(&o);
    let out = t.path().join("_site");
    assert!(!o.status.success(), "{said}");
    for page in ["plain", "b"] {
        assert!(out.join(page).join("index.html").exists(), "{page}\n{said}");
    }
    for page in ["a", "c", "d"] {
        assert!(
            !out.join(page).join("index.html").exists(),
            "{page}\n{said}"
        );
    }
    assert!(said.contains("byTag.get(\"a\")"), "{said}");
    assert!(!said.contains("every page"), "{said}");
}

/// Expected from 11ty 3.1.8: a collection, a filter, computed data, a data function and a
/// preprocessor can each return a copy of data that holds what can't cross (#1578). A page that
/// doesn't read it is 11ty's; one that does is refused by name.
#[test]
fn a_returned_copy_of_what_cannot_cross_is_refused_only_when_it_is_read() {
    if !has_node() {
        return;
    }
    let config = r#"
  c.addCollection("m", (api) => api.getFilteredByTag("post").map(i => ({ ...i.data, url: i.url })));
  c.addFilter("cards", (l) => l.map(i => ({ ...i.data, url: i.url })));
  c.addPreprocessor("p", "*", (data) => { data.other = data.store; data.in = { held: data.store }; });"#;
    // A page's extension, its text with `READ` where it may read the value, how it reads it, and
    // 11ty's text when it doesn't.
    let cases: &[(&str, &str, &str, &str)] = &[
        (
            "njk",
            "{% for i in collections.m %}{{ i.title }}{{ i.url }};READ{% endfor %}",
            "{{ i.store.u }}",
            "A/p1/;B/p2/;",
        ),
        (
            "liquid",
            "{% for i in collections.m %}{{ i.title }};READ{% endfor %}",
            "{{ i.store.u }}",
            "A;B;",
        ),
        (
            "11ty.js",
            "module.exports = (d) => d.collections.m.map((i) => `${i.title};READ`).join('');",
            "${i.store.u}",
            "A;B;",
        ),
        (
            "njk",
            "---\npagination:\n  data: collections.m\n  size: 2\n  alias: l\n---\n{% for i in l %}{{ i.title }};READ{% endfor %}",
            "{{ i.store.u }}",
            "A;B;",
        ),
        (
            "njk",
            "{% for i in collections.post | cards %}{{ i.title }}{{ i.url }};READ{% endfor %}",
            "{{ i.store.u }}",
            "A/p1/;B/p2/;",
        ),
        (
            "liquid",
            "{% assign l = collections.post | cards %}{% for i in l %}{{ i.title }};READ{% endfor %}",
            "{{ i.store.u }}",
            "A;B;",
        ),
        (
            "njk",
            "---js\n{ title: 'T', eleventyComputed: { meta: (d) => ({ ...d, page: undefined, collections: undefined }) } }\n---\n{{ title }}{{ meta.title }}READ",
            "{{ meta.store.u }}",
            "TT",
        ),
        ("njk", "{{ z.mine }}READ", "{{ z.store.u }}", "1"),
        ("njk", "{{ copied.mine }}READ", "{{ copied.store.u }}", "2"),
        (
            "njk",
            "---\ntitle: T\n---\n{{ title }}READ",
            "{{ other.u }}",
            "T",
        ),
        (
            "njk",
            "---\ntitle: T\n---\n{{ title }}READ",
            "{{ in.held.u }}",
            "T",
        ),
    ];
    // Each case as two pages of one site: `plain-N` doesn't read the value, `reads-N` does.
    let pages: Vec<(String, String)> = cases
        .iter()
        .enumerate()
        .flat_map(|(n, (ext, page, read, _))| {
            [("plain", ""), ("reads", *read)]
                .map(|(name, read)| (format!("src/{name}-{n}.{ext}"), page.replace("READ", read)))
        })
        .collect();
    let mut files = vec![
        (
            "src/p1.md",
            "---\ntitle: A\ntags: post\ndate: 2020-01-01\n---\nx",
        ),
        (
            "src/p2.md",
            "---\ntitle: B\ntags: post\ndate: 2020-01-02\n---\nx",
        ),
        (
            "src/_data/z.js",
            "module.exports = (c) => ({ ...c, mine: 1 });",
        ),
        (
            "src/src.11tydata.js",
            "module.exports = (c) => ({ copied: { ...c, mine: 2 } });",
        ),
    ];
    files.extend(pages.iter().map(|(f, p)| (f.as_str(), p.as_str())));
    let files = &files;
    std::thread::scope(|s| {
        for globals in CANNOT_CROSS.iter().filter(|g| !g.contains("10n")) {
            s.spawn(move || {
                let t = site_with_globals(globals, config, files);
                let o = run(t.path(), "build", &[]);
                let said = text(&o);
                assert!(!o.status.success(), "{globals}\n{said}");
                let written = |page: String| {
                    fs::read_to_string(t.path().join("_site").join(page).join("index.html")).ok()
                };
                // What a page that is refused is told, whatever the line breaks.
                let flat = said.split_whitespace().collect::<Vec<_>>().join(" ");
                for (n, (ext, page, _, expected)) in cases.iter().enumerate() {
                    let at = format!("{globals}\n{n} {page}\n{said}");
                    assert_eq!(
                        written(format!("plain-{n}")).as_deref(),
                        Some(*expected),
                        "{at}"
                    );
                    assert_eq!(written(format!("reads-{n}")), None, "{at}");
                    let own = flat
                        .split("× ")
                        .find(|p| p.contains(&format!("src/reads-{n}.{ext}")));
                    assert!(own.is_some_and(|p| p.contains("data.store")), "{at}");
                }
            });
        }
    });
}

/// What is used straight away is refused by name: a printed result, a permalink, a key that
/// changes how a page is built.
#[test]
fn a_returned_value_that_cannot_cross_is_refused_where_it_is_used_at_once() {
    if !has_node() {
        return;
    }
    let same = r#"c.addFilter("same", (v, d) => d ?? v);"#;
    let cases: &[(&str, &str, &str)] = &[
        (same, "src/a.njk", "{{ store | same }}"),
        (same, "src/a.liquid", "{{ store | same }}"),
        (
            r#"c.addShortcode("give", function () { return this.ctx.store; });"#,
            "src/a.njk",
            "{% give %}",
        ),
        (
            "",
            "src/a.njk",
            "---js\n{ permalink: (d) => d.store }\n---\nx",
        ),
        (
            "",
            "src/a.njk",
            "---js\n{ eleventyComputed: { permalink: (d) => d.store } }\n---\nx",
        ),
        (
            "",
            "src/a.njk",
            "---js\n{ eleventyComputed: { tags: (d) => d.store } }\n---\nx",
        ),
        (
            "",
            "src/a.njk",
            "---js\n{ eleventyComputed: { eleventyExcludeFromCollections: (d) => d.store } }\n---\nx",
        ),
        (
            "",
            "src/a.njk",
            "---js\n{ eleventyComputed: { tags: (d) => [d.store] } }\n---\nx",
        ),
        (
            r#"c.addCollection("m", (api) => api.getAll()[0].data.store);"#,
            "src/a.njk",
            "{% for i in collections.m %}x{% endfor %}",
        ),
        (
            r#"c.addCollection("m", (api) => api.getAll()[0].data.store);"#,
            "src/a.njk",
            "---\npagination:\n  data: collections.m\n  size: 1\npermalink: a/index.html\n---\nx",
        ),
        (
            "",
            "src/a.11ty.js",
            "module.exports = function (d) { return this.slug(d.store); };",
        ),
        (
            r#"c.addFilter("bag", (v) => new Map([["k", v]]));"#,
            "src/a.njk",
            "{{ (store | bag).get('k') }}",
        ),
        (
            r#"c.addPreprocessor("p", "njk", (data) => { data.tags = data.store; });"#,
            "src/a.njk",
            "x",
        ),
        (
            r#"c.addPreprocessor("p", "njk", (data) => { data.layout = data.store; });"#,
            "src/a.njk",
            "x",
        ),
        (
            r#"c.addPreprocessor("p", "njk", (data) => { data.tags = [data.store]; });"#,
            "src/a.njk",
            "x",
        ),
        (
            r#"c.addPreprocessor("p", "njk", (data) => { data.permalink = data.store; });"#,
            "src/a.njk",
            "x",
        ),
        (
            r#"c.addPreprocessor("p", "njk", (data) => { data.date = data.store; });"#,
            "src/a.njk",
            "x",
        ),
        (
            r#"c.addPreprocessor("p", "njk", (data) => data.store);"#,
            "src/a.njk",
            "x",
        ),
        (
            r#"c.addTransform("t", function (content) { return content; }); c.addCollection("m", () => [1]);"#,
            "src/a.11ty.js",
            "module.exports = { data: {}, render: (d) => d.store };",
        ),
    ];
    std::thread::scope(|s| {
        for globals in [CANNOT_CROSS[0], CANNOT_CROSS[1], CANNOT_CROSS[5]] {
            s.spawn(move || {
                for (config, file, page) in cases {
                    let t = site_with_globals(globals, config, &[(file, page), ("src/p.md", "p")]);
                    let o = run(t.path(), "build", &[]);
                    let said = text(&o);
                    let at = format!("{globals}\n{config}\n{file} {page}\n{said}");
                    assert!(!o.status.success(), "{at}");
                    assert!(said.contains("data.store"), "{at}");
                    assert!(!t.path().join("_site/a/index.html").exists(), "{at}");
                }
            });
        }
    });
}

/// A `_data` file that gives a build key what can't cross stops every page, by name.
#[test]
fn a_data_function_that_returns_what_cannot_cross_for_a_build_key_is_refused() {
    if !has_node() {
        return;
    }
    for (file, z) in [
        ("src/_data/tags.js", "(c) => c.store"),
        ("src/_data/layout.js", "(c) => c.store"),
        (
            "src/_data/eleventyComputed.js",
            "(c) => ({ tags: c.store })",
        ),
        ("src/src.11tydata.js", "(c) => ({ tags: c.store })"),
        ("src/src.11tydata.js", "(c) => ({ layout: c.store })"),
    ] {
        let t = site_with_globals(
            CANNOT_CROSS[0],
            "",
            &[
                (file, &format!("module.exports = {z};")),
                ("src/a.njk", "x"),
            ],
        );
        let o = run(t.path(), "build", &[]);
        let said = text(&o);
        assert!(!o.status.success(), "{file} {z}\n{said}");
        assert!(said.contains("data.store"), "{file} {z}\n{said}");
        assert!(!t.path().join("_site/a/index.html").exists(), "{said}");
    }
}

/// 11ty adds virtual templates after the files, in the order `addTemplate` was called, so that
/// is the order they render in, not their path order.
#[test]
fn virtual_templates_render_in_the_order_they_were_added() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (c) {
  let r = 0;
  c.addShortcode("n", () => String(++r));
  c.addTemplate("m.md", "m {% n %}", {});
  c.addTemplate("c.md", "c {% n %}", {});
  return { templateFormats: ["md", "njk"], dir: { input: "src" } };
};
"#;
    let t = site(&[
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        (".eleventy.js", config),
        ("src/a.md", "md\n"),
    ]);
    let o = run(t.path(), "build", &[]);
    assert!(o.status.success(), "{}", text(&o));
    let page = |p: &str| fs::read_to_string(t.path().join("_site").join(p)).unwrap();
    assert_eq!(page("m/index.html"), "<p>m 1</p>\n");
    assert_eq!(page("c/index.html"), "<p>c 2</p>\n");
}

/// The same for virtual templates an `addExtension` extension compiles.
#[test]
fn virtual_templates_of_an_extension_render_in_the_order_they_were_added() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (c) {
  let r = 0;
  c.addTemplateFormats("x");
  c.addExtension("x", { compile: (content) => () => content + " " + ++r });
  c.addTemplate("m.x", "m", {});
  c.addTemplate("c.x", "c", {});
  return { templateFormats: ["md"], dir: { input: "src" } };
};
"#;
    let t = site(&[
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        (".eleventy.js", config),
        ("src/a.md", "md\n"),
    ]);
    let o = run(t.path(), "build", &[]);
    assert!(o.status.success(), "{}", text(&o));
    let page = |p: &str| fs::read_to_string(t.path().join("_site").join(p)).unwrap();
    assert_eq!(page("m/index.html"), "m 1");
    assert_eq!(page("c/index.html"), "c 2");
}

/// A site with only `brrrty.config.rhai`, and the files that say what is installed.
fn build_rhai_highlight(options: &str, files: &[(&str, &str)]) -> (tempfile::TempDir, Output) {
    let config = format!(
        "config.add_plugin(\"syntaxhighlight\", #{{ {options} }});\n#{{ dir: #{{ input: \"src\" }} }}\n"
    );
    let mut all = vec![("brrrty.config.rhai", config.as_str())];
    all.extend_from_slice(files);
    let t = site(&all);
    let o = run(t.path(), "build", &[]);
    (t, o)
}

const HL_MANIFEST: &str = "node_modules/@11ty/eleventy-plugin-syntaxhighlight/package.json";

/// Plugin 4.2.0 never reads `errorOnInvalidLanguage`: it always throws.
#[test]
fn a_ported_highlighter_ignores_error_on_invalid_language_as_4_2_does() {
    let (_t, o) = build_rhai_highlight(
        "error_on_invalid_language: false",
        &[
            (HL_MANIFEST, r#"{ "version": "4.2.0" }"#),
            ("src/md.md", "```nolang-xyz\nx\n```\n"),
        ],
    );
    assert!(!o.status.success(), "{}", text(&o));
    assert!(
        text(&o).contains("\"nolang-xyz\" is not a valid Prism.js language"),
        "{}",
        text(&o)
    );
}

/// Plugin 4.2.0 never reads `languages`, so YAML isn't loaded for a Markdown fence.
#[test]
fn a_ported_highlighter_ignores_languages_as_4_2_does() {
    let (t, o) = build_rhai_highlight(
        "languages: [\"yaml\"]",
        &[
            (HL_MANIFEST, r#"{ "version": "4.2.0" }"#),
            (
                "src/md.md",
                "```markdown\n---\ntitle: a\nn: 1\n---\n\n# Hi\n```\n",
            ),
        ],
    );
    assert!(o.status.success(), "{}", text(&o));
    let html = fs::read_to_string(t.path().join("_site/md/index.html")).unwrap();
    assert!(
        html.contains(
            "<span class=\"token front-matter yaml language-yaml\">title: a<br>n: 1</span>"
        ),
        "{html}"
    );
}

/// Plugin 2.0.3 reads only `templateFormats`.
#[test]
fn a_ported_highlighter_ignores_what_2_0_doesnt_read() {
    let (t, o) = build_rhai_highlight(
        "line_separator: \"|\", pre_attributes: object(#{ tabindex: 0 })",
        &[
            (HL_MANIFEST, r#"{ "version": "2.0.3" }"#),
            ("src/md.md", "```js\na\nb\n```\n"),
        ],
    );
    assert!(o.status.success(), "{}", text(&o));
    let html = fs::read_to_string(t.path().join("_site/md/index.html")).unwrap();
    assert!(html.contains("<br>"), "{html}");
    assert!(!html.contains('|') && !html.contains("tabindex"), "{html}");
}

/// Brrrty's grammars aren't those of Prism 1.27.
#[test]
fn a_ported_highlighter_refuses_a_prism_it_doesnt_have() {
    let lock = r#"{ "packages": {
  "node_modules/@11ty/eleventy-plugin-syntaxhighlight": { "version": "3.2.2" },
  "node_modules/prismjs": { "version": "1.27.0" } } }"#;
    let (_t, o) = build_rhai_highlight(
        "",
        &[
            ("package-lock.json", lock),
            ("src/md.md", "```js\na\n```\n"),
        ],
    );
    assert!(!o.status.success(), "{}", text(&o));
    assert!(text(&o).contains("Prism 1.27.0"), "{}", text(&o));
}

/// With only package.json, a range installs the newest release it takes.
#[test]
fn a_ported_highlighter_reads_a_range_as_npm_does() {
    for range in [">=3 <5", "<5", "^3 || ^4", "4", "~4", "4.2", "3 - 4"] {
        let package = format!(
            r#"{{ "devDependencies": {{ "@11ty/eleventy-plugin-syntaxhighlight": "{range}" }} }}"#
        );
        let (t, o) = build_rhai_highlight(
            "",
            &[
                ("package.json", package.as_str()),
                ("src/md.md", "```js\na\nb\n```\n"),
            ],
        );
        assert!(o.status.success(), "{range}: {}", text(&o));
        let html = fs::read_to_string(t.path().join("_site/md/index.html")).unwrap();
        // 5.x would join the lines with a newline.
        assert!(html.contains("<br>"), "{range}: {html}");
    }
}

const HL_NESTED_PRISM: &str =
    "node_modules/@11ty/eleventy-plugin-syntaxhighlight/node_modules/prismjs/package.json";

/// Builds a page with a ported config: whether it worked, and what Brrrty said.
fn builds_ported_highlight(files: &[(&str, &str)]) -> (bool, String) {
    let mut all = vec![("src/md.md", "```js\na\n```\n")];
    all.extend_from_slice(files);
    let (_t, o) = build_rhai_highlight("", &all);
    (o.status.success(), text(&o))
}

/// The Prism that counts is the one the plugin loads: a copy nested under it comes before the
/// site's own, in every file that says what is installed.
#[test]
fn a_ported_highlighter_checks_the_prism_nested_under_the_plugin() {
    let lock = |top: &str, nested: &str| {
        format!(
            r#"{{ "packages": {{
  "node_modules/@11ty/eleventy-plugin-syntaxhighlight": {{ "version": "3.2.2" }},
  "node_modules/@11ty/eleventy-plugin-syntaxhighlight/node_modules/prismjs": {{ "version": "{nested}" }},
  "node_modules/prismjs": {{ "version": "{top}" }} }} }}"#
        )
    };
    // Before npm 7.
    let old_lock = |top: &str, nested: &str| {
        format!(
            r#"{{ "dependencies": {{
  "@11ty/eleventy-plugin-syntaxhighlight": {{ "version": "3.2.2", "requires": {{ "prismjs": "^1.26.0" }},
    "dependencies": {{ "prismjs": {{ "version": "{nested}" }} }} }},
  "prismjs": {{ "version": "{top}" }} }} }}"#
        )
    };
    for (top, nested, builds) in [("1.25.0", "1.30.0", true), ("1.30.0", "1.27.0", false)] {
        let (new, old) = (lock(top, nested), old_lock(top, nested));
        let package = |v: &str| format!(r#"{{ "name": "prismjs", "version": "{v}" }}"#);
        let (top, nested) = (package(top), package(nested));
        for (from, files) in [
            ("lockfile", vec![("package-lock.json", new.as_str())]),
            ("old lockfile", vec![("package-lock.json", old.as_str())]),
            (
                "node_modules",
                vec![
                    (HL_MANIFEST, r#"{ "version": "3.2.2" }"#),
                    (PRISM_PACKAGE, top.as_str()),
                    (HL_NESTED_PRISM, nested.as_str()),
                ],
            ),
        ] {
            let (built, said) = builds_ported_highlight(&files);
            assert_eq!(built, builds, "{from}: {said}");
            assert!(built || said.contains("Prism 1.27.0"), "{from}: {said}");
        }
    }
}

/// With only package.json, the plugin shares the site's Prism when its own range takes it.
/// Otherwise npm nests the newest one under the plugin.
#[test]
fn a_ported_highlighter_shares_the_prism_in_package_json_only_when_it_can() {
    for (plugin, prism, refused) in [
        ("3.2.2", "1.25.0", None),
        ("^3.2.2", "~1.25.0", None),
        ("3.2.2", "^1.25.0", None),
        ("3.2.2", "1.27.0", Some("Prism 1.27.0")),
        ("3.2.2", "~1.27.0", Some("Prism 1.27.0")),
        ("2.0.3", "1.14.0", None),
        ("2.0.3", "1.25.0", Some("Prism 1.25.0")),
    ] {
        let package = format!(
            r#"{{ "dependencies": {{ "prismjs": "{prism}", "@11ty/eleventy-plugin-syntaxhighlight": "{plugin}" }} }}"#
        );
        let (built, said) = builds_ported_highlight(&[("package.json", &package)]);
        assert_eq!(built, refused.is_none(), "{plugin}, {prism}: {said}");
        assert!(said.contains(refused.unwrap_or("")), "{plugin}: {said}");
    }
}

/// Neither plugin 2.0.3 nor 3.2.2 runs with a Prism Brrrty has no grammars of.
#[test]
fn a_ported_highlighter_refuses_prism_1_25_in_node_modules() {
    for plugin in ["2.0.3", "3.2.2"] {
        let manifest = format!(r#"{{ "version": "{plugin}" }}"#);
        let (built, said) = builds_ported_highlight(&[
            (HL_MANIFEST, &manifest),
            (PRISM_PACKAGE, r#"{ "version": "1.25.0" }"#),
        ]);
        assert!(!built && said.contains("Prism 1.25.0"), "{plugin}: {said}");
    }
}

/// Prism 1.23.0 nested under the plugin: the page is real 11ty 0.8.3's.
#[test]
fn a_ported_highlighter_highlights_with_a_nested_prism_1_23() {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/syntaxhighlight-2-prism-123");
    let read = |file: &str| fs::read_to_string(data.join(file)).unwrap();
    let md = read("md.md");
    let (t, o) = build_rhai_highlight(
        "",
        &[
            (HL_MANIFEST, r#"{ "version": "2.0.3" }"#),
            (HL_NESTED_PRISM, PRISM_1_23),
            ("src/md.md", &md),
        ],
    );
    let got = fs::read_to_string(t.path().join("_site/md/index.html")).unwrap_or_else(|_| text(&o));
    assert_eq!(got, read("md.html"));
}

/// pnpm links the plugin into `node_modules` and puts its Prism beside the plugin's real folder.
#[cfg(unix)]
#[test]
fn a_ported_highlighter_finds_the_prism_pnpm_installs() {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/syntaxhighlight-2-prism-123");
    let read = |file: &str| fs::read_to_string(data.join(file)).unwrap();
    let md = read("md.md");
    let store = "node_modules/.pnpm/plugin@2.0.3/node_modules";
    let (plugin, prism) = (
        format!("{store}/@11ty/eleventy-plugin-syntaxhighlight/package.json"),
        format!("{store}/prismjs/package.json"),
    );
    let t = site(&[
        (
            "brrrty.config.rhai",
            "config.add_plugin(\"syntaxhighlight\");\n#{ dir: #{ input: \"src\" } }\n",
        ),
        (&plugin, r#"{ "version": "2.0.3" }"#),
        (&prism, PRISM_1_23),
        ("src/md.md", &md),
    ]);
    fs::create_dir_all(t.path().join("node_modules/@11ty")).unwrap();
    std::os::unix::fs::symlink(
        t.path().join(&plugin).parent().unwrap(),
        t.path()
            .join("node_modules/@11ty/eleventy-plugin-syntaxhighlight"),
    )
    .unwrap();
    let o = run(t.path(), "build", &[]);
    let got = fs::read_to_string(t.path().join("_site/md/index.html")).unwrap_or_else(|_| text(&o));
    assert_eq!(got, read("md.html"));
}

/// A 5.x newer than Brrrty knows is taken to be like the newest it has, locked or as a range.
#[test]
fn a_ported_highlighter_takes_a_newer_5_x_as_a_range_too() {
    for (range, builds) in [
        ("5.1.0", true),
        ("^5.1.0", true),
        ("~5.3", true),
        (">=5.1 <6", true),
        ("^4.9 || ^5.1", true),
        ("^6", false),
        ("^4.9", false),
        ("next", false),
    ] {
        let package = format!(
            r#"{{ "devDependencies": {{ "@11ty/eleventy-plugin-syntaxhighlight": "{range}" }} }}"#
        );
        let (built, said) = builds_ported_highlight(&[("package.json", &package)]);
        assert_eq!(built, builds, "{range}: {said}");
    }
}

/// 11ty 3.1.8 (brrrty/corpus `probes/1348-js-page`): a virtual page's `---js` front matter runs.
#[test]
fn a_virtual_page_has_its_js_front_matter() {
    if !has_node() {
        return;
    }
    let files = [
        (
            ".eleventy.js",
            r#"module.exports = c => {
  c.addTemplate('v.njk', '---js\n{ z: "VIRT" }\n---\n<v>{{ z }}</v>', {});
  return { templateFormats: ['md', 'njk'], dir: { input: 'src' } };
};
"#,
        ),
        ("src/a.md", "md\n"),
    ];
    for (how, t, out) in build_plain_and_ported(&files) {
        assert_eq!(
            site_files(t.path()),
            pages(&[
                ("a/index.html", "<p>md</p>\n"),
                ("v/index.html", "<v>VIRT</v>"),
            ]),
            "{how}: {out}"
        );
    }
}

/// 11ty 3.1.8 (brrrty/corpus `probes/1348-js-edges`): what the front matter gives reaches the
/// layout, the permalink, the collections and a JavaScript layout, under the `addTemplate` data.
#[test]
fn a_virtual_pages_js_front_matter_is_its_data() {
    if !has_node() {
        return;
    }
    let files = [
        (
            ".eleventy.js",
            r##"module.exports = c => {
  c.addTemplate('_includes/l.njk', '---js\n{ lz: "L" }\n---\n<l>{{ lz }}|{{ content | safe }}</l>', {});
  c.addTemplate('v.njk', '---js\n{ layout: "l.njk", permalink: "p/vee.html", tags: "t", z: "VIRT", w: "front", f: () => "F" }\n---\n{{ z }}|{{ w }}|{{ f() }}', { w: 'object' });
  c.addTemplate('m.md', '---js\n{ layout: "j.11ty.js", title: "T" }\n---\n# {{ title }}', {});
  return { templateFormats: ['md', 'njk', '11ty.js'], dir: { input: 'src' } };
};
"##,
        ),
        (
            "src/_includes/j.11ty.js",
            "module.exports = d => `<j>${d.title}|${d.content}</j>`;\n",
        ),
        (
            "src/a.njk",
            "{% for p in collections.t %}{{ p.data.z }} {{ p.url }};{% endfor %}\n",
        ),
    ];
    let (t, o) = build_with(&files, &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        site_files(t.path()),
        pages(&[
            ("a/index.html", "VIRT /p/vee.html;\n"),
            ("m/index.html", "<j>T|<h1>T</h1>\n</j>"),
            ("p/vee.html", "<l>L|VIRT|object|F</l>"),
        ]),
        "{}",
        text(&o)
    );
}

/// 11ty 3.1.8 (brrrty/corpus `probes/1348-js-order`): `---js` runs for the files, then the virtual
/// pages, then the layouts, once each.
#[test]
fn virtual_page_js_front_matter_runs_once_after_the_files() {
    if !has_node() {
        return;
    }
    let count = "(process.n = (process.n || 0) + 1)";
    let config = format!(
        r#"module.exports = c => {{
  c.addTemplate('_includes/l.njk', '---js\n{{ nl: {count} }}\n---\n<l>{{{{ nl }}}} {{{{ content | safe }}}}</l>', {{}});
  c.addTemplate('b.njk', '---js\n{{ nv: {count}, layout: "l.njk" }}\n---\nvirt {{{{ nv }}}}', {{}});
  return {{ templateFormats: ['njk'], dir: {{ input: 'src' }} }};
}};
"#
    );
    let a = format!("---js\n{{ n: {count} }}\n---\na {{{{ n }}}}\n");
    let c = format!("---js\n{{ n: {count} }}\n---\nc {{{{ n }}}}\n");
    let (t, o) = build_with(
        &[
            (".eleventy.js", &config),
            ("src/a.njk", &a),
            ("src/c.njk", &c),
        ],
        &[],
    );
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        site_files(t.path()),
        pages(&[
            ("a/index.html", "a 1\n"),
            ("b/index.html", "<l>4 virt 3</l>"),
            ("c/index.html", "c 2\n"),
        ]),
        "{}",
        text(&o)
    );
}

/// 11ty 3.1.8 (brrrty/corpus `probes/1348-yaml-page` and `probes/1348-yaml-object`): the config's
/// own YAML parser reads a virtual page's front matter, and the `addTemplate` data is over it.
#[test]
fn a_virtual_page_is_read_by_the_configs_yaml_parser() {
    if !has_node() {
        return;
    }
    for (data, expected) in [("{}", "<v>P:z: VIRT</v>"), ("{ z: 'OBJ' }", "<v>OBJ</v>")] {
        let config = format!(
            r#"module.exports = c => {{
  c.setFrontMatterParsingOptions({{ engines: {{ yaml: (s) => ({{ z: "P:" + s.trim() }}) }} }});
  c.addTemplate('v.njk', '---\nz: VIRT\n---\n<v>{{{{ z }}}}</v>', {data});
  return {{ templateFormats: ['md', 'njk'], dir: {{ input: 'src' }} }};
}};
"#
        );
        let files = [(".eleventy.js", config.as_str()), ("src/a.md", "md\n")];
        for (how, t, out) in build_plain_and_ported(&files) {
            assert_eq!(
                site_files(t.path()),
                pages(&[("a/index.html", "<p>md</p>\n"), ("v/index.html", expected)]),
                "{how} {data}: {out}"
            );
        }
    }
}

/// 11ty 3.1.8 and 4.0.0-alpha.10 date a handful of undated virtual templates in the same
/// millisecond, so collections list them by path, not in the order they were added.
#[test]
fn undated_virtual_templates_are_listed_by_path_in_every_build() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        (
            ".eleventy.js",
            r#"module.exports = function (c) {
  for (const n of ["h8", "g7", "f6", "e5", "d4", "c3", "b2", "a1"]) c.addTemplate(n + ".md", n, {});
  return { dir: { input: "src" } };
};
"#,
        ),
        (
            "src/list.njk",
            "---\neleventyExcludeFromCollections: true\n---\n{% for p in collections.all %}{{ p.url }}{% endfor %}",
        ),
    ]);
    for build in 0..10 {
        let o = run(t.path(), "build", &[]);
        assert!(o.status.success(), "{}", text(&o));
        assert_eq!(
            fs::read_to_string(t.path().join("_site/list/index.html")).unwrap(),
            "/a1//b2//c3//d4//e5//f6//g7//h8/",
            "build {build}"
        );
    }
}
