//! `addExtension` in the JS config: a custom template format runs its
//! `compile` in Node and writes what the render function returns.

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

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
    let rhai = "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n";
    let mut all = vec![("brrrty.config.rhai", rhai)];
    all.extend_from_slice(files);
    for (rel, body) in all {
        let p = t.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }
    t
}

fn build(dir: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(dir)
        .args(["build", "--input", "src"])
        .env_remove("BRRRTY_NODE")
        .env_remove("SOURCE_DATE_EPOCH")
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

const SASSLIKE: &str = r#"const path = require("node:path");
module.exports = function (eleventyConfig) {
  eleventyConfig.addTemplateFormats("scss");
  eleventyConfig.addExtension("scss", {
    outputFileExtension: "css",
    compile(content, inputPath) {
      if (path.basename(inputPath).startsWith("_")) return;
      return (data) => `/* ${path.basename(inputPath)} ${data.tone ?? "plain"} */\n${content.toUpperCase()}`;
    },
  });
};
"#;

#[test]
fn compile_makes_a_render_function_and_the_output_extension_is_used() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("eleventy.config.js", SASSLIKE),
        ("src/style.scss", "a { b: c }\n"),
        ("src/theme/dark.scss", "---\ntone: dark\n---\nd { e: f }\n"),
    ]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    let out = t.path().join("_site");
    assert_eq!(
        fs::read_to_string(out.join("style.css")).unwrap(),
        "/* style.scss plain */\nA { B: C }\n"
    );
    assert_eq!(
        fs::read_to_string(out.join("theme/dark.css")).unwrap(),
        "/* dark.scss dark */\nD { E: F }\n"
    );
}

#[test]
fn compile_returning_undefined_skips_the_file() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("eleventy.config.js", SASSLIKE),
        ("src/style.scss", "a { b: c }\n"),
        ("src/_partial.scss", "p { q: r }\n"),
        ("src/index.njk", "home"),
    ]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    let out = t.path().join("_site");
    assert!(out.join("style.css").exists(), "{}", text(&o));
    assert!(!out.join("_partial.css").exists());
    assert!(!out.join("_partial/index.html").exists());
    assert_eq!(fs::read_to_string(out.join("index.html")).unwrap(), "home");
}

#[test]
fn an_async_compile_and_a_layout_build_and_the_default_output_is_html() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (eleventyConfig) {
  eleventyConfig.addTemplateFormats("txt2");
  eleventyConfig.addExtension("txt2", {
    async compile(content) {
      return async (data) => `<p>${content.trim()} / ${data.title}</p>`;
    },
  });
};
"#;
    let t = site(&[
        ("eleventy.config.js", config),
        ("src/_includes/base.njk", "[{{ content | safe }}]"),
        (
            "src/note.txt2",
            "---\ntitle: T\nlayout: base.njk\n---\nhello\n",
        ),
    ]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/note/index.html")).unwrap(),
        "[<p>hello / T</p>]"
    );
}

#[test]
fn an_option_brrrty_does_not_model_is_refused_not_ignored() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (eleventyConfig) {
  eleventyConfig.addTemplateFormats("txt2");
  eleventyConfig.addExtension("txt2", { compile: () => () => "x", read: false });
};
"#;
    let t = site(&[("eleventy.config.js", config), ("src/a.txt2", "a")]);
    let o = build(t.path());
    assert!(text(&o).contains("read"), "{}", text(&o));
}

fn txt2(compile: &str, extra: &str) -> String {
    format!(
        "{extra}module.exports = function (eleventyConfig) {{\n  eleventyConfig.addTemplateFormats(\"txt2\");\n  eleventyConfig.addExtension(\"txt2\", {compile});\n}};\n"
    )
}

#[test]
fn a_compile_that_returns_no_function_stops_the_build_as_in_11ty() {
    if !has_node() {
        return;
    }
    let config = txt2("{ compile: () => \"not a fn\" }", "");
    let t = site(&[("eleventy.config.js", &config), ("src/a.txt2", "a")]);
    let o = build(t.path());
    assert!(
        text(&o).contains("did not return a function"),
        "{}",
        text(&o)
    );
    assert!(!t.path().join("_site/a/index.html").exists());
}

#[test]
fn init_runs_once_per_extension_not_once_per_file() {
    if !has_node() {
        return;
    }
    let config = txt2(
        "{ init() { n++; }, compile: () => () => \"init=\" + n }",
        "let n = 0;\n",
    );
    let t = site(&[
        ("eleventy.config.js", &config),
        ("src/a.txt2", "a"),
        ("src/b.txt2", "b"),
        ("src/c.txt2", "c"),
    ]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    for f in ["a", "b", "c"] {
        let got = fs::read_to_string(t.path().join(format!("_site/{f}/index.html"))).unwrap();
        assert_eq!(got, "init=1", "{f}: {}", text(&o));
    }
}

#[test]
fn reading_a_config_value_brrrty_does_not_model_is_refused_not_undefined() {
    if !has_node() {
        return;
    }
    let config = txt2(
        "{ compile() { return () => String(this.config.templateFormats); } }",
        "",
    );
    let t = site(&[("eleventy.config.js", &config), ("src/a.txt2", "a")]);
    let o = build(t.path());
    assert!(text(&o).contains("templateFormats"), "{}", text(&o));
    assert!(!t.path().join("_site/a/index.html").exists());
}

#[test]
fn an_uppercase_extension_is_found_and_a_skipped_file_does_not_warn() {
    if !has_node() {
        return;
    }
    let config = txt2(
        "{ compile: (s, p) => p.includes(\"_\") ? undefined : () => s }",
        "",
    );
    let t = site(&[
        ("eleventy.config.js", &config),
        ("src/a.TXT2", "a"),
        ("src/_b.txt2", "b"),
    ]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/a.TXT2/index.html")).unwrap(),
        "a"
    );
    assert!(!text(&o).contains("render"), "{}", text(&o));
}

#[test]
fn this_config_dir_and_path_prefix_are_the_resolved_values() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (eleventyConfig) {
  eleventyConfig.addTemplateFormats("txt2");
  eleventyConfig.addExtension("txt2", {
    compile() {
      const out = this.config.dir.includes + "|" + this.config.dir.output + "|" + this.config.pathPrefix;
      return () => out;
    },
  });
  return { dir: { input: "src", includes: "inc" }, pathPrefix: "/" };
};
"#;
    let t = site(&[("eleventy.config.js", config), ("src/a.txt2", "a")]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/a/index.html")).unwrap(),
        "inc|_site|/"
    );
}

#[test]
fn page_output_file_extension_follows_the_extensions_output_file_extension() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (c) {
  c.addTemplateFormats("css");
  c.addExtension("css", { outputFileExtension: "css", compile: async (src) => async () => src });
};
"#;
    let t = site(&[
        ("eleventy.config.js", config),
        ("src/main.css", "a { color: red }\n"),
        (
            "src/list.njk",
            "{% for item in collections.all %}{{ item.page.url }} {{ item.page.outputFileExtension }}\n{% endfor %}",
        ),
    ]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    let list = fs::read_to_string(t.path().join("_site/list/index.html")).unwrap();
    assert!(list.contains("/main.css css\n"), "{list}");
    assert!(list.contains("/list/ html\n"), "{list}");
}

const GETDATA_CONFIG: &str = r#"const parse = (s) => Object.fromEntries(s.trim().split("\n").map((l) => l.split(": ")));
module.exports = (eleventyConfig) => {
  eleventyConfig.addTemplateFormats("yaml");
  eleventyConfig.addExtension("yaml", {
    key: "yaml",
    compile: async (inputContent) => { const d = parse(inputContent); return async () => d.bio || ""; },
    getData: async (inputPath) => parse(await require("fs/promises").readFile(inputPath, "utf-8")),
  });
  return { dir: { input: "src", output: "_site" } };
};
"#;

#[test]
fn a_getdata_function_gives_the_file_its_data_before_the_permalink() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("eleventy.config.js", GETDATA_CONFIG),
        (
            "src/a.yaml",
            "github: some-user\nbio: hello\npermalink: people/some-user/index.html\n",
        ),
        (
            "src/b.yaml",
            "github: other-one\nbio: bye\npermalink: people/other-one/index.html\n",
        ),
    ]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    let out = t.path().join("_site");
    assert_eq!(
        fs::read_to_string(out.join("people/some-user/index.html")).unwrap(),
        "hello"
    );
    assert_eq!(
        fs::read_to_string(out.join("people/other-one/index.html")).unwrap(),
        "bye"
    );
}

#[test]
fn getdata_true_reads_the_data_of_the_instance_the_entry_makes() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = (eleventyConfig) => {
  eleventyConfig.addTemplateFormats("txt2");
  eleventyConfig.addExtension("txt2", {
    getData: true,
    getInstanceFromInputPath: async (inputPath) => ({ data: async () => ({ title: "from " + require("path").basename(inputPath), permalink: "out/x.html" }) }),
    compile: () => (data) => `<${data.title}>`,
  });
};
"#;
    let t = site(&[("eleventy.config.js", config), ("src/p.txt2", "ignored")]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/out/x.html")).unwrap(),
        "<from p.txt2>"
    );
}

#[test]
fn a_computed_permalink_and_value_render_through_the_extensions_compile() {
    if !has_node() {
        return;
    }
    // 11ty renders an `eleventyComputed` string with the page's own engine: the extension's
    // `compile(string, inputPath)`, then the function it makes with the page's data.
    let config = r#"module.exports = (c) => {
  c.addTemplateFormats("yml2");
  c.addExtension("yml2", {
    compile: (s) => async (data) => (s === "x" ? "t=" + data.t : "/out/b.html"),
    getData: async () => ({ github: "Some-One" }),
  });
  return { dir: { input: "src", output: "_site" } };
};
"#;
    let dir = r#"{"eleventyComputed":{"permalink":"/people/{{ github | slugify }}/index.html","t":"{{ github }}"}}"#;
    let t = site(&[
        ("eleventy.config.js", config),
        ("src/u/u.json", dir),
        ("src/u/a.yml2", "x"),
    ]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/out/b.html")).unwrap(),
        "t=/out/b.html"
    );
    assert!(!t.path().join("_site/people").exists());
}

#[test]
fn getdata_overrides_a_front_matter_key() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = (c) => {
  c.addTemplateFormats("yml2");
  c.addExtension("yml2", {
    compile: () => (data) => `${data.title}/${data.other}`,
    getData: async () => ({ title: "from getData" }),
  });
};
"#;
    let t = site(&[
        ("eleventy.config.js", config),
        (
            "src/p.yml2",
            "---\ntitle: from front matter\nother: kept\npermalink: out.html\n---\nx",
        ),
    ]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/out.html")).unwrap(),
        "from getData/kept"
    );
}

#[test]
fn getdata_as_a_list_of_keys_merges_those_keys_of_the_instance() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = (c) => {
  c.addTemplateFormats("yml2");
  c.addExtension("yml2", {
    getData: ["meta", "data"],
    getInstanceFromInputPath: async () => ({ meta: { a: 1 }, data: async () => ({ b: 2 }), ignored: { c: 3 } }),
    compile: () => (data) => `${data.a}${data.b}${data.c}`,
  });
};
"#;
    let t = site(&[
        ("eleventy.config.js", config),
        ("src/p.yml2", "---\npermalink: out.html\n---\nx"),
    ]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/out.html")).unwrap(),
        "12undefined"
    );
}

#[test]
fn computed_strings_of_an_extension_page_run_in_the_order_its_compile_reads() {
    if !has_node() {
        return;
    }
    // 11ty finds what a computed string reads by running the extension's `compile` on marker data,
    // so `a` waits for `b` even though neither string is a template.
    let config = r#"module.exports = (c) => {
  c.addTemplateFormats("yml2");
  c.addExtension("yml2", { compile: (s) => async (d) => s === "A" ? "a<" + d.b + ">" : s === "B" ? "b!" : "body:" + d.a });
  return { dir: { input: "src", output: "_site" } };
};
"#;
    let t = site(&[
        ("eleventy.config.js", config),
        ("src/u/u.json", r#"{"eleventyComputed":{"a":"A","b":"B"}}"#),
        ("src/u/a.yml2", "x"),
    ]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/u/a/index.html")).unwrap(),
        "body:a<b!>"
    );
}

fn computed_site(compile_a: &str, u_json: &str) -> tempfile::TempDir {
    let config = format!(
        r#"module.exports = (c) => {{
  c.addTemplateFormats("yml2");
  c.addExtension("yml2", {{ compile: (s) => async (d) => {compile_a} }});
  return {{ dir: {{ input: "src", output: "_site" }} }};
}};
"#
    );
    site(&[
        ("eleventy.config.js", &config),
        ("src/u/u.json", u_json),
        ("src/u/a.yml2", "x"),
    ])
}

#[test]
fn the_marker_pass_of_an_extension_reads_page_url_as_a_marker() {
    if !has_node() {
        return;
    }
    // 11ty 3.1.8: `page.url` is a marker on the data, so `a` still waits for `b`.
    let t = computed_site(
        r#"s === "A" ? "a<" + (d.page.url ? "" : "") + d.b + ">" : s === "B" ? "b!" : "body:" + d.a"#,
        r#"{"eleventyComputed":{"a":"A","b":"B"}}"#,
    );
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/u/a/index.html")).unwrap(),
        "body:a<b!>"
    );
}

#[test]
fn the_marker_pass_of_an_extension_has_none_of_the_pages_own_data() {
    if !has_node() {
        return;
    }
    // 11ty 3.1.8: `d.t` is undefined on the marker data, the run throws, and no read is found.
    let t = computed_site(
        r#"s === "A" ? d.t.x + "<" + d.b + ">" : s === "B" ? "b!" : "body:" + d.a"#,
        r#"{"eleventyComputed":{"a":"A","b":"B"},"t":{"x":"T"}}"#,
    );
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/u/a/index.html")).unwrap(),
        "body:T<undefined>"
    );
}

#[test]
fn a_list_in_eleventy_computed_of_an_extension_page_is_refused_naming_the_key() {
    if !has_node() {
        return;
    }
    let t = computed_site(
        r#""body:" + JSON.stringify(d.a)"#,
        r#"{"eleventyComputed":{"a":["A"]}}"#,
    );
    let o = build(t.path());
    assert!(!o.status.success());
    assert!(
        text(&o).contains("`eleventyComputed` key `a` is a list"),
        "{}",
        text(&o)
    );
}

const KEY_ALIAS_CONFIG: &str = r#"module.exports = function (c) {
  c.addTemplateFormats("x.mjs");
  c.addExtension("x.mjs", {
    key: "11ty.js",
    compile: function () {
      return async function (data) {
        const content = await this.defaultRenderer(data);
        return "<p>" + content + "</p>";
      };
    },
  });
};
"#;

#[test]
fn a_key_alias_of_11ty_js_runs_the_file_as_a_js_template_and_wraps_it() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("eleventy.config.js", KEY_ALIAS_CONFIG),
        (
            "src/a.x.mjs",
            "export default function () { return \"plain\"; }\n",
        ),
        (
            "src/_includes/post.x.mjs",
            "export default function (data) { return \"L:\" + data.content; }\n",
        ),
        (
            "src/index.x.mjs",
            "export const data = { layout: \"post.x.mjs\", t: \"T\" };\nexport function render(data) { return \"hello \" + data.t; }\n",
        ),
    ]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    let out = t.path().join("_site");
    assert_eq!(
        fs::read_to_string(out.join("a/index.html")).unwrap(),
        "<p>plain</p>"
    );
    assert_eq!(
        fs::read_to_string(out.join("index.html")).unwrap(),
        "<p>L:<p>hello T</p></p>"
    );
}

/// Several aliased pages with module code that reads the clock, and a shared aliased layout:
/// the replay check loads them in another order and must see the same data.
#[test]
fn aliased_pages_and_layouts_pass_the_replay_check() {
    if !has_node() {
        return;
    }
    let mut files: Vec<(String, String)> = vec![
        ("eleventy.config.js".into(), KEY_ALIAS_CONFIG.into()),
        (
            "src/_includes/post.x.mjs".into(),
            "const t = Date.now();\nexport const data = { shared: t > 0 };\nexport default function (data) { return \"L:\" + data.content; }\n".into(),
        ),
    ];
    for n in ["a", "b", "c", "d"] {
        files.push((
            format!("src/{n}.x.mjs"),
            format!("const t = Date.now();\nexport const data = {{ n: \"{n}\", ok: t > 0 }};\nexport function render(d) {{ return \"{n}\" + d.n; }}\n"),
        ));
        files.push((
            format!("src/m{n}.md"),
            "---\nlayout: post.x.mjs\n---\nhi\n".into(),
        ));
    }
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let t = site(&refs);
    let o = build(t.path());
    let out = text(&o);
    assert!(
        o.status.success() && !out.contains("js-data-impure"),
        "{out}"
    );
    assert_eq!(
        fs::read_to_string(t.path().join("_site/a/index.html")).unwrap(),
        "<p>aa</p>"
    );
}

#[test]
fn an_aliased_layout_reading_this_page_is_refused_like_a_js_layout() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("eleventy.config.js", KEY_ALIAS_CONFIG),
        (
            "src/_includes/post.x.mjs",
            "export default function (data) { return this.page.url + data.content; }\n",
        ),
        ("src/a.md", "---\nlayout: post.x.mjs\n---\nA\n"),
        ("src/b.md", "---\nlayout: post.x.mjs\n---\nB\n"),
    ]);
    let o = build(t.path());
    let out = text(&o);
    assert!(!o.status.success(), "{out}");
    assert!(
        out.contains("reads `this.page` in a JavaScript layout"),
        "{out}"
    );
}

/// The config registers a module loader (as `import "tsx/esm"` does) that the aliased files
/// need: the replay check's worker loads the config before it runs any template's module code.
#[test]
fn aliased_files_that_need_a_loader_the_config_registers_pass_the_replay_check() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("package.json", "{\"type\":\"module\"}"),
        (
            "reg.mjs",
            "import { register } from \"node:module\";\nregister(\"./hooks.mjs\", import.meta.url);\n",
        ),
        (
            "hooks.mjs",
            "export async function load(url, context, next) {\n  if (url.split(\"?\")[0].endsWith(\".jsx\")) {\n    const r = await next(url, { ...context, format: \"module\" });\n    return { ...r, format: \"module\" };\n  }\n  return next(url, context);\n}\n",
        ),
        (
            "eleventy.config.js",
            "import \"./reg.mjs\";\nexport default function (c) {\n  c.addTemplateFormats(\"11ty.jsx\");\n  c.addExtension(\"11ty.jsx\", { key: \"11ty.js\", compile() { return async function (d) { return \"<p>\" + await this.defaultRenderer(d) + \"</p>\"; }; } });\n  return { dir: { input: \"src\", includes: \"_includes\" } };\n}\n",
        ),
        (
            "src/_includes/layout.11ty.jsx",
            "export default function (d) { return \"L:\" + d.content; }\n",
        ),
        (
            "src/a.11ty.jsx",
            "export const data = { layout: \"layout.11ty.jsx\" };\nexport default function () { return \"a\"; }\n",
        ),
        (
            "src/b.11ty.jsx",
            "export const data = { layout: \"layout.11ty.jsx\" };\nexport default function () { return \"b\"; }\n",
        ),
    ]);
    let o = build(t.path());
    let out = text(&o);
    assert!(
        o.status.success() && !out.contains("js-data-impure"),
        "{out}"
    );
    assert_eq!(
        fs::read_to_string(t.path().join("_site/a/index.html")).unwrap(),
        "<p>L:<p>a</p></p>"
    );
}

// brrrty#543: a template language a plugin supplies (Pug and the like) that changes a shared
// collection in place got the generic js-data-impure text, not the "sort a copy" one. (Only a new
// order is followed: brrrty#1167.)
#[test]
fn an_extension_render_that_changes_a_collection_in_place_names_the_cause() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = (c) => {
  c.addTemplateFormats("yml2");
  c.addExtension("yml2", { compile: () => async (d) => String(d.collections.posts.push(1)) });
  return { dir: { input: "src", output: "_site" } };
};
"#;
    let t = site(&[
        ("eleventy.config.js", config),
        ("src/posts/a.md", "---\ntags: posts\ntitle: A\n---\na"),
        ("src/posts/b.md", "---\ntags: posts\ntitle: B\n---\nb"),
        ("src/one.yml2", "x"),
        ("src/two.yml2", "x"),
    ]);
    let o = build(t.path());
    let out = text(&o);
    assert!(!o.status.success(), "{out}");
    assert!(out.contains("changes the data it is given"), "{out}");
    assert!(out.contains("[...list].sort()"), "{out}");
}

fn layout_site(option: &str) -> tempfile::TempDir {
    let config = format!(
        "module.exports = function (c) {{\n  c.addTemplateFormats(\"scss\");\n  c.addExtension(\"scss\", {{ outputFileExtension: \"css\", {option} compile: (s) => () => s.toUpperCase() }});\n}};\n"
    );
    site(&[
        ("eleventy.config.js", &config),
        ("src/a.scss", "---\nlayout: l.njk\n---\nabc"),
        ("src/_includes/l.njk", "<b>{{ content }}</b>"),
    ])
}

#[test]
fn use_layouts_false_writes_the_compiled_content_with_no_layout() {
    if !has_node() {
        return;
    }
    let t = layout_site("useLayouts: false,");
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/a.css")).unwrap(),
        "ABC"
    );
}

#[test]
fn use_layouts_true_or_absent_still_wraps_in_the_layout() {
    if !has_node() {
        return;
    }
    for option in ["useLayouts: true,", ""] {
        let t = layout_site(option);
        let o = build(t.path());
        assert!(o.status.success(), "{}", text(&o));
        assert_eq!(
            fs::read_to_string(t.path().join("_site/a.css")).unwrap(),
            "<b>ABC</b>",
            "{option}"
        );
    }
}

fn layout_data_site(option: &str, layout: &str, layout_file: &str) -> tempfile::TempDir {
    let config = format!(
        "module.exports = function (c) {{\n  c.addTemplateFormats(\"scss\");\n  c.addExtension(\"scss\", {{ outputFileExtension: \"css\", {option} compile: (s) => (data) => s.toUpperCase() + \"|\" + (data.title || \"none\") }});\n}};\n"
    );
    site(&[
        ("eleventy.config.js", &config),
        ("src/a.scss", &format!("---\nlayout: {layout}\n---\nabc")),
        ("src/_includes/l.njk", layout_file),
    ])
}

#[test]
fn use_layouts_false_does_not_merge_layout_front_matter() {
    if !has_node() {
        return;
    }
    let t = layout_data_site(
        "useLayouts: false,",
        "l.njk",
        "---\ntitle: fromlayout\n---\n<b>{{ content }}</b>",
    );
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/a.css")).unwrap(),
        "ABC|none"
    );
}

#[test]
fn use_layouts_false_builds_a_page_whose_layout_does_not_exist() {
    if !has_node() {
        return;
    }
    let t = layout_data_site("useLayouts: false,", "nope.njk", "x");
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/a.css")).unwrap(),
        "ABC|none"
    );
}

#[test]
fn use_layouts_follows_javascript_truthiness_like_11ty() {
    if !has_node() {
        return;
    }
    for (option, wrapped) in [
        ("useLayouts: 0,", false),
        ("useLayouts: \"\",", false),
        ("useLayouts: null,", true),
    ] {
        let t = layout_site(option);
        let o = build(t.path());
        assert!(o.status.success(), "{}", text(&o));
        let want = if wrapped { "<b>ABC</b>" } else { "ABC" };
        assert_eq!(
            fs::read_to_string(t.path().join("_site/a.css")).unwrap(),
            want,
            "{option}"
        );
    }
}

fn computed_layout_site(layout: &str, layout_file: &str) -> tempfile::TempDir {
    let config = "module.exports = function (c) {\n  c.addTemplateFormats(\"scss\");\n  c.addExtension(\"scss\", { outputFileExtension: \"css\", useLayouts: false, compile: (s) => () => s.toUpperCase() });\n};\n";
    let data =
        format!("module.exports = {{ eleventyComputed: {{ layout: () => \"{layout}\" }} }};\n");
    site(&[
        ("eleventy.config.js", config),
        ("src/a.scss", "abc"),
        ("src/src.11tydata.js", &data),
        ("src/_includes/l.njk", layout_file),
    ])
}

#[test]
fn use_layouts_false_ignores_a_computed_layout() {
    if !has_node() {
        return;
    }
    let t = computed_layout_site("l.njk", "<b>{{ content }}</b>");
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/a.css")).unwrap(),
        "ABC"
    );
}

#[test]
fn use_layouts_false_builds_a_page_whose_computed_layout_does_not_exist() {
    if !has_node() {
        return;
    }
    let t = computed_layout_site("nope.njk", "x");
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/a.css")).unwrap(),
        "ABC"
    );
}

/// `renderFile` of a file whose extension the config registered with `addExtension` renders it
/// with that extension's `compile`, as 11ty's RenderPlugin does.
fn render_file_site(index: &str) -> tempfile::TempDir {
    site(&[
        (
            "eleventy.config.js",
            r#"const { EleventyRenderPlugin } = require("@11ty/eleventy");
module.exports = function (eleventyConfig) {
  eleventyConfig.addPlugin(EleventyRenderPlugin);
  eleventyConfig.addTemplateFormats("css2");
  eleventyConfig.addExtension("css2", {
    outputFileExtension: "css",
    useLayouts: false,
    compile: function (inputContent) {
      if (!inputContent.trim()) return;
      return async (data) => inputContent.toUpperCase() + (data.tone ? "/" + data.tone : "");
    },
  });
  return { dir: { input: "src", output: "_site" } };
};
"#,
        ),
        ("src/style.css2", "body { color: red }"),
        ("src/empty.css2", ""),
        ("src/index.njk", index),
        (
            "node_modules/@11ty/eleventy/package.json",
            r#"{"name":"@11ty/eleventy","version":"3.1.2","main":"index.js"}"#,
        ),
        (
            "node_modules/@11ty/eleventy/index.js",
            "module.exports = { EleventyRenderPlugin: function EleventyRenderPlugin() {} };\n",
        ),
    ])
}

#[test]
fn render_file_renders_a_custom_extension_file_through_its_compile() {
    if !has_node() {
        return;
    }
    let t = render_file_site(
        r#"<style>{% renderFile "src/style.css2" %}</style>{% renderFile "src/style.css2", { tone: "dark" } %}"#,
    );
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "<style>BODY { COLOR: RED }</style>BODY { COLOR: RED }/dark"
    );
}

/// A layout often prints the same compiled CSS on every page: the text crosses from Node once or
/// twice, not once per page. One that differs on some pages is still each page's own.
#[test]
fn a_large_text_render_file_gives_again_crosses_once_not_once_per_page() {
    if !has_node() {
        return;
    }
    const PAGES: usize = 24;
    let t = render_file_site("---\npermalink: /home/\n---\n");
    let css = "a { color: red }\n".repeat(3000);
    fs::write(t.path().join("src/style.css2"), &css).unwrap();
    for i in 0..PAGES {
        let tone = if i % 8 == 5 {
            format!("t{i}")
        } else {
            String::new()
        };
        let page = format!(
            "---\npermalink: /p{i}.html\n---\n{{% renderFile \"src/style.css2\", {{ tone: \"{tone}\" }} %}}"
        );
        fs::write(t.path().join(format!("src/p{i}.njk")), page).unwrap();
    }
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .args(["build", "--input", "src", "--order-check"])
        .env_remove("BRRRTY_NODE")
        .env("BRRRTY_JS_TRACE", "1")
        .output()
        .expect("run brrrty");
    let log = text(&o);
    assert!(o.status.success(), "{log}");
    for i in 0..PAGES {
        let mut expected = css.to_uppercase();
        if i % 8 == 5 {
            expected += &format!("/t{i}");
        }
        let got = fs::read_to_string(t.path().join(format!("_site/p{i}.html"))).unwrap();
        assert!(got == expected, "p{i}: {} bytes", got.len());
    }
    let line = log
        .lines()
        .rfind(|l| l.starts_with("note:   renderString: "))
        .unwrap_or_else(|| panic!("no line about renderString: {log}"));
    let replies: f64 = line
        .strip_suffix(" MB of replies")
        .and_then(|l| l.rsplit(' ').next())
        .unwrap_or_else(|| panic!("{line}"))
        .parse()
        .unwrap();
    // One text is 51 kB, so 1.2 MB for every page. It crosses again after each that differs.
    assert!(replies < 0.7, "{line}");
}

/// Builds 64 pages that print one file with `renderFile`, through a `compile` with this body.
/// Gives how many times the log has `compiled` and `minified`.
fn compile_counts(body: &str) -> (usize, usize) {
    let t = render_file_site("---\npermalink: /home/\n---\n");
    let config = fs::read_to_string(t.path().join("eleventy.config.js")).unwrap();
    let (before, rest) = config
        .split_once("compile: function (inputContent) {")
        .unwrap();
    let (_, after) = rest.split_once("    },\n  });").unwrap();
    fs::write(
        t.path().join("eleventy.config.js"),
        format!("const kept = {{}};\n{before}compile: function (inputContent, inputPath) {{\n      console.error(\"compiled\");\n{body}\n    }},\n  }});{after}"),
    )
    .unwrap();
    // Not a page of its own, whose render would keep the result before any `renderFile`.
    fs::remove_file(t.path().join("src/empty.css2")).unwrap();
    fs::create_dir(t.path().join("parts")).unwrap();
    fs::rename(
        t.path().join("src/style.css2"),
        t.path().join("parts/style.css2"),
    )
    .unwrap();
    for i in 0..64 {
        let page =
            format!("---\npermalink: /p{i}.html\n---\n{{% renderFile \"parts/style.css2\" %}}");
        fs::write(t.path().join(format!("src/p{i}.njk")), page).unwrap();
    }
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .args(["build", "--input", "src", "--no-order-check"])
        .env_remove("BRRRTY_NODE")
        .output()
        .expect("run brrrty");
    let log = text(&o);
    assert!(o.status.success(), "{log}");
    for i in 0..64 {
        assert_eq!(
            fs::read_to_string(t.path().join(format!("_site/p{i}.html"))).unwrap(),
            "BODY { COLOR: RED }"
        );
    }
    let count = |what: &str| log.lines().filter(|l| *l == what).count();
    (count("compiled"), count("minified"))
}

/// 11ty compiles the file anew for each `renderFile`, so a `compile` that keeps its result gives
/// a function that only hands it back. The first function, which makes it, must not run for every page.
#[test]
fn a_compile_that_keeps_its_result_makes_it_a_few_times_not_once_per_page() {
    if !has_node() {
        return;
    }
    let body = r#"
      if (kept[inputPath]) return async () => kept[inputPath];
      return async () => {
        console.error("minified");
        return (kept[inputPath] = inputContent.toUpperCase());
      };"#;
    let (_, minified) = compile_counts(body);
    assert!(minified <= 16, "minified {minified} times for 64 pages");
}

/// A `compile` that does its work each time gives the same function each time: Brrrty runs it now
/// and then to see whether that is still so, not for every page.
#[test]
fn a_compile_that_keeps_nothing_runs_a_few_times_not_once_per_page() {
    if !has_node() {
        return;
    }
    let body = "      const css = inputContent.toUpperCase();\n      return async () => css;";
    let (compiled, _) = compile_counts(body);
    assert!(
        (2..=9).contains(&compiled),
        "compiled {compiled} times for 64 pages"
    );
}

/// Six pages that print one file with `renderFile`, through a `compile` whose function has the same
/// code each time, but shows how often `compile` ran.
fn counting_site() -> tempfile::TempDir {
    let t = render_file_site("---\npermalink: /home/\n---\n");
    let config = fs::read_to_string(t.path().join("eleventy.config.js")).unwrap();
    let config = config
        .replace(
            "module.exports = function",
            "let calls = 0;\nmodule.exports = function",
        )
        .replace(
            "return async (data) => inputContent.toUpperCase() + (data.tone ? \"/\" + data.tone : \"\");",
            "const call = ++calls;\n      return async () => `call ${call}`;",
        );
    fs::write(t.path().join("eleventy.config.js"), config).unwrap();
    fs::create_dir(t.path().join("parts")).unwrap();
    fs::rename(
        t.path().join("src/style.css2"),
        t.path().join("parts/style.css2"),
    )
    .unwrap();
    for i in 1..=6 {
        let page =
            format!("---\npermalink: /p{i}.html\n---\n{{% renderFile \"parts/style.css2\" %}}");
        fs::write(t.path().join(format!("src/p{i}.njk")), page).unwrap();
    }
    t
}

/// Asserts that the pages of [`counting_site`] show `call 1` to `call 6`, as 11ty's do.
fn assert_counted(t: &Path, o: &Output) {
    assert!(o.status.success(), "{}", text(o));
    let pages: Vec<String> = (1..=6)
        .map(|i| fs::read_to_string(t.join(format!("_site/p{i}.html"))).unwrap())
        .collect();
    let expected: Vec<String> = (1..=6).map(|i| format!("call {i}")).collect();
    assert_eq!(pages, expected, "{}", text(o));
}

/// The order check finds that the pages follow the order, and the build that renders them one at a
/// time runs `compile` for every `renderFile`, as 11ty does.
#[test]
fn a_compile_that_counts_its_calls_counts_every_render_file() {
    if !has_node() {
        return;
    }
    let t = counting_site();
    assert_counted(t.path(), &build(t.path()));
}

/// A build after a content edit skips the order check, and knows from the last one's record that a
/// function keeps state. It reads that while Node starts: with this many files in the project, Node
/// has started before it is known.
#[test]
fn a_compile_that_counts_its_calls_does_so_when_the_order_check_is_skipped() {
    if !has_node() {
        return;
    }
    let t = counting_site();
    let cache = tempfile::tempdir().unwrap();
    fs::write(t.path().join("src/note.md"), "one\n").unwrap();
    fs::create_dir(t.path().join("other")).unwrap();
    for i in 0..6000 {
        fs::write(t.path().join(format!("other/{i}.txt")), "text").unwrap();
    }
    // A file written just before a build starts may be one written while it ran.
    let settle = || std::thread::sleep(std::time::Duration::from_millis(40));
    let build = || {
        settle();
        Command::new(env!("CARGO_BIN_EXE_brrrty"))
            .current_dir(t.path())
            .args(["build", "--input", "src"])
            .env("XDG_CACHE_HOME", cache.path())
            .env_remove("BRRRTY_NODE")
            .env_remove("SOURCE_DATE_EPOCH")
            .output()
            .expect("run brrrty")
    };
    assert_counted(t.path(), &build());
    fs::write(t.path().join("src/note.md"), "two\n").unwrap();
    let o = build();
    assert!(
        text(&o).contains("only content changed since the order check last passed"),
        "{}",
        text(&o)
    );
    assert_counted(t.path(), &o);
}

#[test]
fn render_file_of_an_empty_custom_extension_file_prints_undefined_in_nunjucks() {
    if !has_node() {
        return;
    }
    // Real 11ty (corpus probe render-empty-ext, 3.1.5): Nunjucks wraps a shortcode's result in
    // a `SafeString`, so `undefined` prints as the text "undefined".
    let t = render_file_site(r#"<style>{% renderFile "src/empty.css2" %}</style>"#);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "<style>undefined</style>"
    );
}

#[test]
fn render_file_of_an_empty_custom_extension_file_fills_a_bundle_with_undefined() {
    if !has_node() {
        return;
    }
    let t = render_file_site(
        r#"<link href="{% getBundleFileUrl 'css', 'a' %}">{% css "a" %}{% renderFile "src/empty.css2" %}{% endcss %}"#,
    );
    let cfg = t.path().join("eleventy.config.js");
    let c = fs::read_to_string(&cfg).unwrap().replace(
        "eleventyConfig.addPlugin(EleventyRenderPlugin);",
        "eleventyConfig.addPlugin(EleventyRenderPlugin);\n  eleventyConfig.addBundle(\"css\", { toFileDirectory: \"bundle\" });",
    );
    fs::write(&cfg, c).unwrap();
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    // sha256("undefined"), as in the 11ty probe.
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        r#"<link href="/bundle/6wRdeNJzEH.css">"#
    );
    assert_eq!(
        fs::read_to_string(t.path().join("_site/bundle/6wRdeNJzEH.css")).unwrap(),
        "undefined"
    );
}

#[test]
fn this_config_javascript_functions_holds_the_filters_by_name() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (eleventyConfig) {
  eleventyConfig.addFilter("shout", (s) => String(s).toUpperCase());
  eleventyConfig.addTemplateFormats("hello");
  eleventyConfig.addExtension("hello", {
    outputFileExtension: "html",
    compile(str, inputPath) {
      const self = this;
      return (data) => str.trim() + " shout=" + Object.keys(self.config.javascriptFunctions).includes("shout");
    },
  });
};
"#;
    let t = site(&[("eleventy.config.js", config), ("src/index.hello", "hi")]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "hi shout=true"
    );
}

/// eleventy-plugin-webc hands a render's CSS to the bundle with
/// `this.config.javascriptFunctions.css(code, bucket, url)`; 11ty's bundle plugin makes `css`,
/// `js` and `html` paired shortcodes, so they are in `javascriptFunctions` too.
#[test]
fn this_config_javascript_functions_adds_code_to_a_bundle() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (eleventyConfig) {
  eleventyConfig.addBundle("css");
  eleventyConfig.addTemplateFormats("hello");
  eleventyConfig.addExtension("hello", {
    outputFileExtension: "html",
    compile(str, inputPath) {
      const fns = this.config.javascriptFunctions;
      return (data) => {
        fns.css("a{b:c}", "default", data.page.url);
        return str.trim() + " " + fns.getBundle("css");
      };
    },
  });
};
"#;
    let t = site(&[("eleventy.config.js", config), ("src/index.hello", "hi")]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "hi a{b:c}"
    );
}

#[test]
fn passthrough_file_stays_when_compile_returns_nothing_for_it() {
    if !has_node() {
        return;
    }
    let t = site(&[
        (
            "eleventy.config.js",
            r#"module.exports = function (c) {
  c.addPassthroughCopy("src/pt");
  c.addTemplateFormats("css");
  c.addExtension("css", {
    outputFileExtension: "css",
    compile: async (content, path) => {
      if (!path.endsWith("keep.css")) return;
      return async () => content.toUpperCase();
    },
  });
};
"#,
        ),
        ("src/pt/keep.css", "a{b:c}"),
        ("src/pt/skip.css", "d{e:f}"),
        ("src/index.md", "hi"),
    ]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    assert!(!text(&o).contains("skip.css is not copied"), "{}", text(&o));
    let out = t.path().join("_site");
    assert_eq!(
        fs::read_to_string(out.join("pt/skip.css")).unwrap(),
        "d{e:f}"
    );
    assert_eq!(
        fs::read_to_string(out.join("pt/keep.css")).unwrap(),
        "A{B:C}"
    );
}

/// A custom-extension template (here `.js` files compiled by the config) is not a `.11ty.js`
/// template, and 11ty reads it like any other file, so it leaves the order of the templates
/// known: a `getAll()` collection whose sort ties (`node-js` and `nodejs` compare equal with
/// `ignorePunctuation`) builds in that order.
#[test]
fn get_all_sorted_collection_builds_beside_a_custom_extension_template() {
    if !has_node() {
        return;
    }
    let t = site(&[
        (
            "eleventy.config.js",
            r#"module.exports = function (c) {
  c.addTemplateFormats("js");
  c.addExtension("js", {
    outputFileExtension: "js",
    compile: (content) => () => content,
  });
  c.addCollection("tags", (collection) => {
    const m = new Map();
    for (const item of collection.getAll()) {
      if ("tags" in item.data) for (const tag of item.data.tags) m.set(tag, (m.get(tag) ?? 0) + 1);
    }
    const out = [];
    m.forEach((number, tag) => out.push({ tag, number }));
    out.sort((a, b) => a.tag.localeCompare(b.tag, "en", { ignorePunctuation: true }));
    return out;
  });
  return { templateFormats: ["md", "njk"], dir: { input: "src" } };
};
"#,
        ),
        ("src/assets/app.js", "console.log(1);\n"),
        ("src/a.md", "---\ntags: [node-js]\n---\nA\n"),
        ("src/b.md", "---\ntags: [nodejs]\n---\nB\n"),
        (
            "src/index.njk",
            "{% for t in collections.tags %}{{ t.tag }}={{ t.number }};{% endfor %}",
        ),
    ]);
    let o = build(t.path());
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    assert!(!out.contains("(.11ty.js)"), "{out}");
    let index = fs::read_to_string(t.path().join("_site/index.html")).unwrap();
    assert_eq!(index, "node-js=1;nodejs=1;", "{out}");
}

/// `addTemplate(path, content, data)`: a virtual template, rendered from its path's extension,
/// with the data object as front matter.
#[test]
fn add_template_builds_a_virtual_template() {
    if !has_node() {
        return;
    }
    let config = r##"module.exports = function (c) {
  c.addTemplate("virt/hello.md", "# Hello {{ n }}", { permalink: "/hello/", n: 1 });
};
"##;
    let t = site(&[("eleventy.config.js", config), ("src/index.md", "hi\n")]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    assert!(!text(&o).contains("addTemplate"), "{}", text(&o));
    let out = t.path().join("_site");
    assert_eq!(
        fs::read_to_string(out.join("hello/index.html")).unwrap(),
        "<h1>Hello 1</h1>\n"
    );
    assert_eq!(
        fs::read_to_string(out.join("index.html")).unwrap(),
        "<p>hi</p>\n"
    );
}

/// A virtual template of an `addExtension` extension is compiled by it, as a file is (11ty 3.1.8,
/// brrrty/corpus `probes/1343-custom`): front matter in its content is data, the virtual data
/// wins over that and over `getData`, and a `templateEngineOverride` skips `compile`.
#[test]
fn a_virtual_template_is_compiled_by_its_extension() {
    if !has_node() {
        return;
    }
    let config = r##"module.exports = function (c) {
  c.addTemplateFormats("txt,gd");
  c.addExtension("txt", {
    compile: (s, inputPath) => function (d) { return "RAW[" + s + "]|" + inputPath + "|" + d.a + "|" + d.b + "|" + d.page.templateSyntax; },
  });
  c.addExtension("gd", {
    outputFileExtension: "css",
    getData: function (inputPath) { return { a: "getData", g: inputPath }; },
    compile: (s) => (d) => s + "|" + d.a + "|" + d.g + "|" + d.b,
  });
  c.addTemplate("c.txt", "{{ page.url }}", {});
  c.addTemplate("fm.txt", "---\na: front\nb: front\nlayout: l.njk\n---\nbody {{ a }}", { b: "virtual" });
  c.addTemplate("perm.txt", "p", { permalink: "/x/{{ a }}.html", a: "A" });
  c.addTemplate("over.txt", "{{ a }}", { templateEngineOverride: "njk", a: "over" });
  c.addTemplate("g.gd", "---\na: front\n---\ng", { a: "virtual", b: "vb" });
  c.addTemplate("empty.txt", "", {});
  return { templateFormats: ["md", "njk"], dir: { input: "src" } };
};
"##;
    let t = site(&[
        ("eleventy.config.js", config),
        ("src/a.md", "md\n"),
        ("src/_includes/l.njk", "<l>{{ content | safe }}</l>\n"),
    ]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    let out = t.path().join("_site");
    for (path, expected) in [
        (
            "c/index.html",
            "RAW[{{ page.url }}]|./src/c.txt|undefined|undefined|txt",
        ),
        (
            "fm/index.html",
            "<l>RAW[body {{ a }}]|./src/fm.txt|front|virtual|txt</l>\n",
        ),
        ("x/{{ a }}.html", "RAW[p]|./src/perm.txt|A|undefined|txt"),
        ("over/index.html", "over"),
        ("g.css", "g|virtual|./src/g.gd|vb"),
        (
            "empty/index.html",
            "RAW[]|./src/empty.txt|undefined|undefined|txt",
        ),
    ] {
        assert_eq!(
            fs::read_to_string(out.join(path)).unwrap(),
            expected,
            "{path}"
        );
    }
}

/// A virtual `.md` or `.html` goes through a custom `markdownTemplateEngine` or
/// `htmlTemplateEngine` first, as a file does (`probes/1343-md`).
#[test]
fn a_virtual_page_goes_through_a_custom_template_engine() {
    if !has_node() {
        return;
    }
    let config = r##"module.exports = function (c) {
  c.addExtension("pre", { compile: (s, inputPath) => function (d) { return "*pre* " + s + " " + d.page.url + " " + inputPath; } });
  c.addTemplateFormats("pre");
  c.addTemplate("v.md", "---\ntitle: t\n---\nvirtual {{ title }}", {});
  c.addTemplate("h.html", "virtual {{ title }}", {});
  return { templateFormats: ["md", "html"], markdownTemplateEngine: "pre", htmlTemplateEngine: "pre", dir: { input: "src" } };
};
"##;
    let t = site(&[("eleventy.config.js", config), ("src/a.md", "disk\n")]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    let out = t.path().join("_site");
    assert_eq!(
        fs::read_to_string(out.join("v/index.html")).unwrap(),
        "<p><em>pre</em> virtual {{ title }} /v/ ./src/v.md</p>\n"
    );
    assert_eq!(
        fs::read_to_string(out.join("h/index.html")).unwrap(),
        "*pre* virtual {{ title }} /h/ ./src/h.html"
    );
}

/// 11ty writes the content of a virtual template of a `11ty.js` alias as it is: a front matter
/// block is part of it and no data, and permalinks and computed strings aren't rendered
/// (11ty 3.1.8, brrrty/corpus `probes/1343-alias` and `probes/1725-raw`).
#[test]
fn a_virtual_template_of_a_javascript_alias_is_written_as_it_is() {
    if !has_node() {
        return;
    }
    let config = r##"module.exports = function (c) {
  c.addTemplateFormats("x");
  c.addExtension("x", { key: "11ty.js" });
  c.addTemplate("v.x", "module.exports = () => '{{ page.url }}';", {});
  c.addTemplate("fm.x", "---\ntitle: t\nlayout: l.njk\npermalink: /no/\n---\nplain {{ title }} {% if %}", {});
  c.addTemplate("perm.x", "plain", { permalink: "/p/{{ title }}.html", title: "T" });
  c.addTemplate("comp.x", "{{ a }}", { a: "A", layout: "l.njk", eleventyComputed: { b: "{{ a }}" } });
  c.addTemplate("over.x", "---\ntitle: t\n---\n{{ a }}", { templateEngineOverride: "njk", a: "over", layout: "s.njk" });
  c.addTemplate("syn.x", "s", { layout: "s.njk" });
  c.addTemplate("empty.x", "", {});
  return { templateFormats: ["md", "njk"], dir: { input: "src" } };
};
"##;
    let t = site(&[
        ("eleventy.config.js", config),
        ("src/a.md", "md\n"),
        (
            "src/_includes/l.njk",
            "<l>{{ content | safe }}|{{ title }}|{{ b }}</l>\n",
        ),
        (
            "src/_includes/s.njk",
            "{{ page.templateSyntax }}|{{ content | safe }}\n",
        ),
    ]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    let out = t.path().join("_site");
    for (path, expected) in [
        ("v/index.html", "module.exports = () => '{{ page.url }}';"),
        (
            "fm/index.html",
            "---\ntitle: t\nlayout: l.njk\npermalink: /no/\n---\nplain {{ title }} {% if %}",
        ),
        ("p/{{ title }}.html", "plain"),
        ("comp/index.html", "<l>{{ a }}||{{ a }}</l>\n"),
        ("over/index.html", "njk|---\ntitle: t\n---\nover\n"),
        ("syn/index.html", "x|s\n"),
        ("empty/index.html", ""),
    ] {
        assert_eq!(
            fs::read_to_string(out.join(path)).unwrap_or_else(|e| panic!("{path}: {e}")),
            expected,
            "{path}"
        );
    }
}

/// A `templateEngineOverride` on a virtual template of a `11ty.js` alias renders its permalink
/// too, wherever both come from, and `page.templateSyntax` is the extension's name when the
/// override names no engine (11ty 3.1.8, brrrty/corpus `probes/1768b-*` and `probes/1725b-*`).
#[test]
fn an_overridden_virtual_alias_template_renders_its_permalink() {
    if !has_node() {
        return;
    }
    let config = r##"module.exports = function (c) {
  c.addTemplateFormats("x");
  c.addExtension("x", { key: "11ty.js" });
  const overrides = { njk: "njk", liquid: "liquid", md: "md", njkmd: "njk,md", liquidmd: "liquid,md",
    html: "html", js: "11ty.js", jsmd: "11ty.js,md", no: false, nul: null, empty: "" };
  for (const [name, templateEngineOverride] of Object.entries(overrides)) {
    c.addTemplate(name + ".x", "plain", { title: "D", templateEngineOverride, layout: "s.njk", permalink: "/" + name + "/{{ title }}.html" });
  }
  c.addTemplate("d/op.x", "plain", { title: "D" });
  c.addTemplate("pg.x", "plain", { templateEngineOverride: "njk", list: [1, 2], pagination: { data: "list", size: 1, alias: "i" }, permalink: "/pg/{{ i }}.html" });
  c.addTemplate("comment.x", "plain", { templateEngineOverride: "njk", permalink: "/comment/{# c #}x.html" });
  c.addTemplate("none.x", "plain", { templateEngineOverride: "11ty.js", permalink: "" });
  c.addTemplate("fn.x", "plain", { templateEngineOverride: "njk", permalink: () => "/fn/{{ title }}.html" });
  return { templateFormats: ["md", "njk"], dir: { input: "src" } };
};
"##;
    let t = site(&[
        ("eleventy.config.js", config),
        ("src/a.md", "md\n"),
        (
            "src/d/d.json",
            r#"{"permalink":"/dir/{{ title }}.html","templateEngineOverride":"njk"}"#,
        ),
        (
            "src/_includes/s.njk",
            "{{ page.templateSyntax }}|{{ content | safe }}",
        ),
    ]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    let out = t.path().join("_site");
    let wrong: Vec<String> = [
        ("njk/D.html", "njk|plain"),
        ("liquid/D.html", "liquid|plain"),
        ("md/D.html", "md|<p>plain</p>\n"),
        ("njkmd/D.html", "njk,md|<p>plain</p>\n"),
        ("liquidmd/D.html", "liquid,md|<p>plain</p>\n"),
        ("html/{{ title }}.html", "|plain"),
        ("js/{{ title }}.html", "11ty.js|plain"),
        ("jsmd/D.html", "11ty.js,md|<p>plain</p>\n"),
        ("no/{{ title }}.html", "x|plain"),
        ("nul/{{ title }}.html", "x|plain"),
        ("empty/{{ title }}.html", "x|plain"),
        ("dir/D.html", "plain"),
        ("comment/x.html", "plain"),
        ("none/index.html", "plain"),
        ("pg/1.html", "plain"),
        ("pg/2.html", "plain"),
        ("fn/{{ title }}.html", "plain"),
    ]
    .into_iter()
    .filter_map(|(path, expected)| {
        let got = fs::read_to_string(out.join(path)).ok();
        (got.as_deref() != Some(expected)).then(|| format!("{path}: {got:?}, not {expected:?}"))
    })
    .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// With a `templateEngineOverride`, the first string 11ty renders decides the engine of the
/// rest, so a computed string is refused, as on a file.
#[test]
fn a_computed_string_of_an_overridden_virtual_alias_template_is_refused() {
    if !has_node() {
        return;
    }
    let config = r##"module.exports = function (c) {
  c.addTemplateFormats("x");
  c.addExtension("x", { key: "11ty.js" });
  c.addTemplate("v.x", "p", { templateEngineOverride: "njk", eleventyComputed: { b: "{{ 1 }}" } });
  return { templateFormats: ["md"], dir: { input: "src" } };
};
"##;
    let t = site(&[("eleventy.config.js", config), ("src/a.md", "md\n")]);
    let o = build(t.path());
    assert!(!o.status.success(), "{}", text(&o));
    assert!(text(&o).contains("v.x"), "{}", text(&o));
    assert!(!t.path().join("_site/v/index.html").exists());
}

/// 11ty takes an extension off a name only when its case matches the format's, so a virtual
/// `UP.MD` is Markdown written to `/UP.MD/`.
#[test]
fn an_uppercase_extension_stays_in_a_virtual_templates_name() {
    if !has_node() {
        return;
    }
    let config = r##"module.exports = function (c) {
  c.addTemplate("UP.MD", "upper", {});
  return { templateFormats: ["md"], dir: { input: "src" } };
};
"##;
    let t = site(&[("eleventy.config.js", config), ("src/a.md", "md\n")]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    let out = t.path().join("_site");
    assert_eq!(
        fs::read_to_string(out.join("UP.MD/index.html")).unwrap(),
        "<p>upper</p>\n"
    );
    assert!(!out.join("UP/index.html").exists(), "{}", text(&o));
}

/// The same for a file on disk: its URL, `page.fileSlug`, `page.filePathStem` and the names of
/// its data files all keep the extension.
#[test]
fn an_uppercase_extension_stays_in_a_files_name() {
    let page = "{{ page.url }} {{ page.fileSlug }} {{ page.filePathStem }} {{ a }} {{ b }}\n";
    let t = tempfile::tempdir().unwrap();
    for (path, content) in [
        ("src/UP.MD", page),
        ("src/UP.MD.11tydata.json", r#"{"a": "own"}"#),
        ("src/UP.MD.json", r#"{"b": "json"}"#),
        ("src/dir/index.Njk", page),
    ] {
        let path = t.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .args(["--input", "src"])
        .current_dir(t.path())
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", text(&o));
    let out = t.path().join("_site");
    assert_eq!(
        fs::read_to_string(out.join("UP.MD/index.html")).unwrap(),
        "<p>/UP.MD/ UP.MD /UP.MD own json</p>\n"
    );
    assert_eq!(
        fs::read_to_string(out.join("dir/index.Njk/index.html")).unwrap(),
        "/dir/index.Njk/ index.Njk /dir/index.Njk  \n"
    );
}

/// A file or folder name that isn't valid UTF-8 (Latin-1 `é`) still names its page: it is never
/// taken for an empty name, which would write the page over the home page. Its data file is
/// found by its real name. Linux only: macOS can't hold such a name.
#[cfg(target_os = "linux")]
#[test]
fn a_name_that_is_not_utf8_is_not_the_home_page() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let page = "{{ page.url }} [{{ page.fileSlug }}] {{ page.filePathStem }} {{ a }}\n";
    let t = tempfile::tempdir().unwrap();
    for (path, content) in [
        (&b"src/index.md"[..], "home\n"),
        (b"src/caf\xe9.md", page),
        (b"src/caf\xe9.11tydata.json", r#"{"a": "own"}"#),
        (b"src/sub/na\xefve.njk", page),
        (b"src/d\xe9j\xe0/index.njk", page),
    ] {
        let path = t.path().join(OsStr::from_bytes(path));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .args(["--input", "src"])
        .current_dir(t.path())
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", text(&o));
    let read = |p: &str| fs::read_to_string(t.path().join("_site").join(p)).unwrap();
    assert_eq!(read("index.html"), "<p>home</p>\n");
    let cafe = read("caf\u{FFFD}/index.html");
    assert!(cafe.contains("[caf\u{FFFD}] /caf\u{FFFD} own"), "{cafe}");
    let naive = read("sub/na\u{FFFD}ve/index.html");
    assert!(
        naive.contains("[na\u{FFFD}ve] /sub/na\u{FFFD}ve"),
        "{naive}"
    );
    let folder = read("d\u{FFFD}j\u{FFFD}/index.html");
    assert!(folder.contains("[d\u{FFFD}j\u{FFFD}]"), "{folder}");
}

/// A virtual `.njk` template takes a `layout` from its data, and can be made in a loop.
#[test]
fn add_template_takes_a_layout_from_its_data() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (c) {
  for (const n of ["a", "b"]) {
    c.addTemplate(`pages/${n}.njk`, "<p>{{ title }}</p>", { layout: "base.njk", title: n, permalink: `/${n}/` });
  }
};
"#;
    let t = site(&[
        ("eleventy.config.js", config),
        (
            "src/_includes/base.njk",
            "<main>{{ content | safe }}</main>",
        ),
        ("src/index.md", "hi\n"),
    ]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    let out = t.path().join("_site");
    assert_eq!(
        fs::read_to_string(out.join("a/index.html")).unwrap(),
        "<main><p>a</p></main>"
    );
    assert_eq!(
        fs::read_to_string(out.join("b/index.html")).unwrap(),
        "<main><p>b</p></main>"
    );
}

/// Where 11ty puts a page a plain `compile` extension handles (measured with
/// `tools/order-calibration ext`): its engine loads after Liquid's and HTML's and before
/// Markdown's, so `getAll()` lists it between them.
#[test]
fn get_all_puts_a_custom_extension_page_where_11ty_adds_it() {
    if !has_node() {
        return;
    }
    let t = site(&[
        (
            "eleventy.config.js",
            r#"module.exports = function (c) {
  c.addTemplateFormats("txt2");
  c.addExtension("txt2", { outputFileExtension: "txt", compile: (content) => () => content });
  c.addCollection("inputs", (api) => api.getAll().map((p) => p.inputPath));
  return { dir: { input: "src" } };
};
"#,
        ),
        ("src/a.md", "---\ndate: 2020-01-01\n---\nA\n"),
        ("src/b.liquid", "---\ndate: 2020-01-01\n---\nB\n"),
        ("src/c.html", "---\ndate: 2020-01-01\n---\nC\n"),
        ("src/x.txt2", "---\ndate: 2020-01-01\n---\nX\n"),
        (
            "src/list.liquid",
            "---\ndate: 2020-01-01\npermalink: list.txt\neleventyExcludeFromCollections: true\n---\n{% for p in collections.inputs %}{{ p }};{% endfor %}",
        ),
    ]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    let list = fs::read_to_string(t.path().join("_site/list.txt")).unwrap();
    assert_eq!(list, "./src/b.liquid;./src/c.html;./src/x.txt2;./src/a.md;");
}

/// Only a plain `compile` extension was measured. One that reads its data with
/// `getData` keeps the order unknown, and the refusal names it rather than a `.11ty.js` the
/// site doesn't have.
#[test]
fn get_all_order_is_refused_beside_an_unmeasured_extension_and_names_it() {
    if !has_node() {
        return;
    }
    for (entry, source) in [
        (
            r#"getData: true, getInstanceFromInputPath: async () => ({ data: {} }), compile: (content) => () => content"#,
            "X\n",
        ),
        (
            r#"getData: () => ({}), compile: (content) => () => content"#,
            "X\n",
        ),
    ] {
        let config = format!(
            r#"module.exports = function (c) {{
  c.addTemplateFormats("txt2");
  c.addExtension("txt2", {{ outputFileExtension: "txt", {entry} }});
  c.addCollection("inputs", (api) => api.getAll().map((p) => p.inputPath));
  return {{ dir: {{ input: "src" }} }};
}};
"#
        );
        let t = site(&[
            ("eleventy.config.js", &config),
            ("src/a.md", "A\n"),
            ("src/x.txt2", source),
            (
                "src/list.liquid",
                "{% for p in collections.inputs %}{{ p }};{% endfor %}",
            ),
        ]);
        let o = build(t.path());
        let out = text(&o);
        assert!(!o.status.success(), "{entry}: {out}");
        assert!(
            out.contains("a page a config extension compiles (`.txt2`)"),
            "{entry}: {out}"
        );
        assert!(!out.contains(".11ty.js"), "{entry}: {out}");
    }
}

/// Builds `files` with `extensions` (config lines) and returns `getAll()`'s input paths, or
/// the build's output when it fails. Every page is given a date, so none reads the disk for it.
fn added_order(extensions: &str, files: &[(&str, &str)]) -> Result<String, String> {
    let config = format!(
        r#"module.exports = function (c) {{
{extensions}
  c.addCollection("inputs", (api) => api.getAll().map((p) => p.inputPath));
  return {{ dir: {{ input: "src" }} }};
}};
"#
    );
    let mut all = vec![
        ("eleventy.config.js", config.as_str()),
        (
            "src/list.liquid",
            "---\ndate: 2020-01-01\npermalink: list.txt\neleventyExcludeFromCollections: true\n---\n{% for p in collections.inputs %}{{ p }};{% endfor %}",
        ),
    ];
    all.extend_from_slice(files);
    let t = site(&all);
    let o = build(t.path());
    if !o.status.success() {
        return Err(text(&o));
    }
    Ok(fs::read_to_string(t.path().join("_site/list.txt")).unwrap())
}

const DATED: &str = "---\ndate: 2020-01-01\n---\nT\n";

/// A layout in a config extension waits for the engine the extension's pages already loaded.
/// Expected order from 11ty 3.1.8 on Node 24.
#[test]
fn a_layout_shares_the_engine_of_its_custom_extension() {
    if !has_node() {
        return;
    }
    let order = added_order(
        r#"  c.addTemplateFormats("txt2");
  c.addExtension("txt2", { outputFileExtension: "html", compile: (s) => (data) => s.replace("CONTENT", data.content) });"#,
        &[
            ("src/_includes/ext.txt2", "<x>CONTENT</x>"),
            ("src/_includes/liq.liquid", "<l>{{ content }}</l>"),
            ("src/x.txt2", DATED),
            ("src/d.md", DATED),
            (
                "src/a.liquid",
                "---\ndate: 2020-01-01\nlayout: ext.txt2\n---\nT\n",
            ),
            (
                "src/c.md",
                "---\ndate: 2020-01-01\nlayout: liq.liquid\n---\nT\n",
            ),
        ],
    );
    assert_eq!(
        order.as_deref(),
        Ok("./src/x.txt2;./src/d.md;./src/a.liquid;./src/c.md;")
    );
}

/// `mod.css` and `css` are two extensions with an engine each, and a file uses the first one
/// added that ends its name. Expected orders from 11ty 3.1.8 on Node 24.
#[test]
fn extensions_that_end_alike_have_an_engine_each() {
    if !has_node() {
        return;
    }
    let add = |names: [&str; 2]| {
        let mut s = "  c.addTemplateFormats(\"mod.css,css\");\n".to_string();
        for n in names {
            s += &format!(
                "  c.addExtension(\"{n}\", {{ outputFileExtension: \"css\", compile: (s) => () => s }});\n"
            );
        }
        s
    };
    let files = [
        ("src/a.mod.css", DATED),
        ("src/b.css", DATED),
        ("src/c.mod.css", DATED),
        ("src/d.css", DATED),
    ];
    assert_eq!(
        added_order(&add(["mod.css", "css"]), &files).as_deref(),
        Ok("./src/a.mod.css;./src/c.mod.css;./src/b.css;./src/d.css;")
    );
    assert_eq!(
        added_order(&add(["css", "mod.css"]), &files).as_deref(),
        Ok("./src/a.mod.css;./src/b.css;./src/c.mod.css;./src/d.css;")
    );
}

/// All config extensions share one engine class, so an extension only a layout uses loads
/// faster when another's pages loaded the class first. Expected order from 11ty 3.1.8 on
/// Node 24.
#[test]
fn a_second_custom_extension_reuses_the_loaded_engine_class() {
    if !has_node() {
        return;
    }
    let order = added_order(
        r#"  c.addTemplateFormats("txt2,css");
  c.addExtension("txt2", { outputFileExtension: "txt", compile: (s) => () => s });
  c.addExtension("css", { outputFileExtension: "css", compile: (s) => (data) => s.replace("CONTENT", data.content) });"#,
        &[
            ("src/_includes/e.css", "<x>CONTENT</x>"),
            ("src/_includes/h.html", "<l>{{ content }}</l>"),
            ("src/a.txt2", DATED),
            (
                "src/b.liquid",
                "---\ndate: 2020-01-01\nlayout: h.html\n---\nT\n",
            ),
            (
                "src/c.liquid",
                "---\ndate: 2020-01-01\nlayout: e.css\n---\nT\n",
            ),
        ],
    );
    assert_eq!(
        order.as_deref(),
        Ok("./src/a.txt2;./src/c.liquid;./src/b.liquid;")
    );
}

/// The WebC plugin adds `.webc` with `addExtension`, so its pages load the custom engine: after
/// HTML and before Markdown. Expected order from 11ty 3.1.8 with eleventy-plugin-webc 0.11.2 on
/// Node 24.
#[test]
fn webc_pages_take_a_custom_extension_place() {
    if !has_node() {
        return;
    }
    let order = added_order(
        r#"  c.addTemplateFormats("webc");"#,
        &[
            ("src/a.md", DATED),
            ("src/b.webc", DATED),
            ("src/c.html", DATED),
            ("src/d.liquid", DATED),
        ],
    );
    assert_eq!(
        order.as_deref(),
        Ok("./src/d.liquid;./src/c.html;./src/b.webc;./src/a.md;")
    );
}

/// A layout of an extension Brrrty has no measurement for leaves the order unknown, as a page
/// of one does; the refusal names the layout's extension.
#[test]
fn get_all_order_is_refused_behind_a_layout_of_an_unmeasured_extension() {
    if !has_node() {
        return;
    }
    let out = added_order(
        r#"  c.addTemplateFormats("txt2");
  c.addExtension("txt2", { outputFileExtension: "html", getData: () => ({}), compile: (s) => (data) => s.replace("CONTENT", data.content) });"#,
        &[
            ("src/_includes/ext.txt2", "<x>CONTENT</x>"),
            ("src/a.md", DATED),
            (
                "src/b.md",
                "---\ndate: 2020-01-01\nlayout: ext.txt2\n---\nT\n",
            ),
        ],
    )
    .expect_err("the order is unknown");
    assert!(
        out.contains("a page whose layout a config extension compiles (`.txt2`)"),
        "{out}"
    );
    assert!(!out.contains(".11ty.js"), "{out}");
}

/// An alias of `11ty.js` loads its pages with `import()`, so their place stays unknown.
#[test]
fn get_all_order_is_refused_beside_an_alias_of_11ty_js() {
    if !has_node() {
        return;
    }
    let out = added_order(
        r#"  c.addTemplateFormats("x.mjs");
  c.addExtension("x.mjs", { key: "11ty.js" });"#,
        &[
            ("src/a.md", DATED),
            ("src/p.x.mjs", "export default () => \"X\";\n"),
        ],
    )
    .expect_err("the order is unknown");
    assert!(
        out.contains("a page a config extension compiles (`.x.mjs`)"),
        "{out}"
    );
}

/// 11ty finds a template's data file by the name without its whole extension
/// (`removeTemplateExtension`): `a.mod.css` has `a.json`, and `a.mod.json` only when the
/// config added `css` first.
#[test]
fn a_dotted_extension_page_reads_its_own_data_file() {
    if !has_node() {
        return;
    }
    let page = |first: &str, second: &str| {
        let config = format!(
            r#"module.exports = function (c) {{
  c.addTemplateFormats("mod.css,css");
  const compile = () => (data) => data.from ?? "none";
  c.addExtension("{first}", {{ outputFileExtension: "css", compile }});
  c.addExtension("{second}", {{ outputFileExtension: "css", compile }});
  return {{ dir: {{ input: "src" }} }};
}};
"#
        );
        let t = site(&[
            ("eleventy.config.js", &config),
            ("src/a.mod.css", "---\npermalink: out.txt\n---\nX\n"),
            ("src/a.json", r#"{"from": "a.json"}"#),
            ("src/a.mod.json", r#"{"from": "a.mod.json"}"#),
        ]);
        let o = build(t.path());
        assert!(o.status.success(), "{}", text(&o));
        fs::read_to_string(t.path().join("_site/out.txt")).unwrap()
    };
    assert_eq!(page("mod.css", "css"), "a.json");
    assert_eq!(page("css", "mod.css"), "a.mod.json");
}

const ENTRIES: &str = r#"function eleventyHtmlBasePlugin(c) {
  c.addFilter("addPathPrefixToFullUrl", (u) => u);
  c.htmlTransformer.addUrlTransform(["html"], (u) => u, { priority: -2 });
}
eleventyHtmlBasePlugin.eleventyPackage = "@11ty/eleventy/html-base-plugin";
module.exports = function (c) {
  c.addPlugin(eleventyHtmlBasePlugin);
  c.addTransform("mark", async function (content) {
    await new Promise((r) => setTimeout(r, 5));
    return content + `<!--t ${this.page.url} ${this.page.outputPath}-->`;
  });
  c.addTemplateFormats("eng");
  c.addExtension("eng", {
    outputFileExtension: "xml",
    compile(content) {
      return async (data) => {
        const f = c.getFilters().renderTransforms;
        const post = data.collections.post[0].data.page;
        const a = await f.call({ page: data.page }, content.trim(), post, "https://example.com/");
        const b = await f.call({ page: data.page }, content.trim(), undefined, "https://example.com/");
        return `${a}\n${b}\n`;
      };
    },
  });
  return { dir: { input: "src" } };
};
"#;

const BOTH: &str = r#"module.exports = class {
  data() {
    return { permalink: "js.xml" };
  }
  async render(data) {
    const post = data.collections.post[0].data.page;
    const both = await Promise.all([
      this.renderTransforms('<a href="/y/">y</a>', post, "https://example.com/"),
      this.renderTransforms('<a href="/z/">z</a>', undefined, "https://example.com/"),
    ]);
    return both.join("\n");
  }
};
"#;

/// The transforms run in Node while the template that asked for them waits there.
#[test]
fn render_transforms_is_callable_from_a_custom_engine_and_a_javascript_template() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("eleventy.config.js", ENTRIES),
        ("src/post.html", "---\ntags: post\n---\n<p>post</p>\n"),
        ("src/feed.eng", "<a href=\"/x/\">x</a>\n"),
        ("src/js.11ty.js", BOTH),
    ]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    let out = t.path().join("_site");
    // Real 11ty 3.1.8 (corpus probe `render-transforms-from-js`). The `<base>` step goes by
    // the passed page's output extension, and the page is the caller's when none is passed.
    assert_eq!(
        fs::read_to_string(out.join("feed.xml")).unwrap(),
        "<a href=\"https://example.com/x/\">x</a><!--t /post/ ./_site/post/index.html-->\n<a href=\"/x/\">x</a><!--t /feed.xml ./_site/feed.xml-->\n<!--t /feed.xml ./_site/feed.xml-->"
    );
    assert_eq!(
        fs::read_to_string(out.join("js.xml")).unwrap(),
        "<a href=\"https://example.com/y/\">y</a><!--t /post/ ./_site/post/index.html-->\n<a href=\"/z/\">z</a><!--t /js.xml ./_site/js.xml--><!--t /js.xml ./_site/js.xml-->"
    );
}

/// With an override 11ty renders an extension's computed and permalink strings with either engine,
/// depending on which ran first, and wraps a page in layouts its extension turned off.
#[test]
fn an_engine_override_brrrty_cannot_follow_on_an_extension_is_refused() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = (c) => {
  c.addTemplateFormats(["cust", "bare", "hook", "tpl.js"]);
  const compile = (s) => async () => s;
  c.addExtension("cust", { compile });
  c.addExtension("bare", { compile, useLayouts: false });
  c.addExtension("hook", { compile, compileOptions: { permalink: (l) => `/x${l}` } });
  c.addExtension("tpl.js", { key: "11ty.js" });
};
"#;
    let cases = [
        (
            "a.cust",
            "---\ntemplateEngineOverride: md\neleventyComputed:\n  x: \"{{ page.url }}\"\n---\nb",
            "a computed string",
        ),
        (
            "a.bare",
            "---\ntemplateEngineOverride: md\nlayout: l.njk\n---\nb",
            "`useLayouts: false`",
        ),
        (
            "a.hook",
            "---\ntemplateEngineOverride: md\npermalink: /a/\n---\nb",
            "`compileOptions.permalink`",
        ),
        (
            "a.tpl.js",
            "module.exports = { data: { templateEngineOverride: 'md' }, render: () => 'x' };",
            "an alias of `11ty.js`",
        ),
    ];
    std::thread::scope(|s| {
        for (name, source, why) in cases {
            s.spawn(move || {
                let page = format!("src/{name}");
                let t = site(&[
                    ("eleventy.config.js", config),
                    ("src/_includes/l.njk", "[{{ content | safe }}]"),
                    (&page, source),
                ]);
                let o = build(t.path());
                let out = text(&o);
                assert_eq!(o.status.code(), Some(1), "{name}: {out}");
                assert!(out.contains(why) && out.contains(name), "{name}: {out}");
            });
        }
    });
}

/// The method 11ty runs a `compileOptions.permalink` function through, as much of it as the
/// fixtures below replace.
const TEMPLATE_CONTENT: &str = r#"class TemplateContent {
  async _renderFunction(fn, ...args) {
    return fn.call(Object.assign({}, this.config.javascriptFunctions), ...args);
  }
}
module.exports = TemplateContent;
"#;

fn replaced_render_site(permalink: &str, source: &str) -> tempfile::TempDir {
    let config = format!(
        r#"const TemplateContent = require("@11ty/eleventy/src/TemplateContent");
module.exports = (c) => {{
  TemplateContent.prototype._renderFunction = async function (fn, ...args) {{
    const mixins = Object.assign({{}}, this.config.javascriptFunctions);
    if (fn.name !== "revved") return fn.call(mixins, ...args);
    return fn(...args, this);
  }};
  c.addTemplateFormats("foo");
  c.addExtension("foo", {{
    outputFileExtension: "css",
    compileOptions: {{ permalink: {permalink} }},
    compile: (text) => () => text,
  }});
}};
"#
    );
    site(&[
        ("eleventy.config.js", &config),
        (
            "node_modules/@11ty/eleventy/package.json",
            r#"{"name":"@11ty/eleventy","version":"2.0.1","main":"src/TemplateContent.js"}"#,
        ),
        (
            "node_modules/@11ty/eleventy/src/TemplateContent.js",
            TEMPLATE_CONTENT,
        ),
        ("src/a.foo", source),
    ])
}

/// eleventy-sass with revision hashes: the replaced `_renderFunction` hands the permalink
/// function the template, whose `inputContent` is the whole file.
#[test]
fn a_replaced_render_function_runs_the_extensions_permalink() {
    if !has_node() {
        return;
    }
    let t = replaced_render_site(
        r#"async function revved(link, inputPath, template) {
      template.config.uses.addDependency(inputPath, []);
      const text = await template.inputContent;
      return (data) => `${data.page.filePathStem}-${text.trim().length}.css`;
    }"#,
        "---\ntone: dark\n---\na{}\n",
    );
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/a-22.css")).unwrap(),
        "a{}\n"
    );
}

#[test]
fn a_replaced_render_function_reading_more_of_the_template_is_refused_by_name() {
    if !has_node() {
        return;
    }
    let t = replaced_render_site(
        r#"async function revved(link, inputPath, template) {
      return `/${template.outputFormat}.css`;
    }"#,
        "a{}\n",
    );
    let o = build(t.path());
    assert!(!o.status.success(), "{}", text(&o));
    assert!(text(&o).contains("`outputFormat`"), "{}", text(&o));
}

/// The same with 11ty 3, whose `TemplateContent.js` is an ES module.
#[test]
fn a_replaced_render_function_of_an_es_module_11ty_runs_too() {
    if !has_node() {
        return;
    }
    let t = site(&[
        (
            "eleventy.config.mjs",
            r#"import TemplateContent from "./node_modules/@11ty/eleventy/src/TemplateContent.js";
export default (c) => {
  TemplateContent.prototype._renderFunction = async function (fn, ...args) {
    return fn(...args, this);
  };
  c.addTemplateFormats("foo");
  c.addExtension("foo", {
    outputFileExtension: "css",
    compileOptions: {
      permalink: async (link, inputPath, template) => `/${(await template.inputContent).length}.css`,
    },
    compile: (text) => () => text,
  });
};
"#,
        ),
        (
            "node_modules/@11ty/eleventy/package.json",
            r#"{"name":"@11ty/eleventy","version":"3.1.2","type":"module","main":"src/TemplateContent.js"}"#,
        ),
        (
            "node_modules/@11ty/eleventy/src/TemplateContent.js",
            "export default class TemplateContent {\n  async _renderFunction(fn, ...args) {\n    return fn(...args);\n  }\n}\n",
        ),
        ("src/a.foo", "a{}\n"),
    ]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/4.css")).unwrap(),
        "a{}\n"
    );
}

/// The stand-in for 11ty's Template says `in` for what it has, on it and on its `config`. As
/// 11ty 2.0.1, whose config has no `directories`.
#[test]
fn the_template_of_a_replaced_render_function_has_the_keys_brrrty_knows() {
    if !has_node() {
        return;
    }
    let t = replaced_render_site(
        r#"async function revved(link, inputPath, t) {
      const c = t.config;
      const all = ["inputContent" in t, "inputPath" in t, "config" in t, "javascriptFunctions" in c,
        "dir" in c, "pathPrefix" in c, "ignores" in c, "uses" in c, "addDependency" in c.uses];
      return `/${all.every((x) => x === true)}-${"directories" in c}-${c.directories}.css`;
    }"#,
        "a{}\n",
    );
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    assert!(
        t.path().join("_site/true-false-undefined.css").exists(),
        "{}",
        text(&o)
    );
}

/// Whatever else is asked of the Template, its `config` or `config.uses` refuses the page, even
/// when the plugin catches the error: 11ty has an answer Brrrty doesn't.
#[test]
fn anything_else_asked_of_the_template_is_refused_by_name() {
    if !has_node() {
        return;
    }
    for (ask, named) in [
        ("\"outputFormat\" in t", "outputFormat`"),
        ("Object.keys(t).length", "keys of 11ty's Template"),
        ("JSON.stringify({ ...t })", "keys of 11ty's Template"),
        ("Object.hasOwn(t, \"extraKey\")", "extraKey`"),
        ("(t.rev = 1)", "rev`"),
        ("delete t.inputContent", "inputContent`"),
        ("Object.getPrototypeOf(t) === Object.prototype", "prototype"),
        ("t.config.templateFormats", "templateFormats`"),
        ("\"templateFormats\" in t.config", "templateFormats`"),
        ("Object.keys(t.config).length", "keys of 11ty's `config`"),
        ("(t.config.rev = 1)", "rev`"),
        ("t.config.uses.map", "map`"),
        ("\"map\" in t.config.uses", "map`"),
        (
            "Object.keys(t.config.uses).length",
            "keys of 11ty's `config.uses`",
        ),
    ] {
        let t = replaced_render_site(
            &format!(
                r#"async function revved(link, inputPath, t) {{
      let got = "caught";
      try {{ got = String({ask}).length; }} catch {{}}
      return `/${{got}}.css`;
    }}"#
            ),
            "a{}\n",
        );
        let o = build(t.path());
        assert!(!o.status.success(), "{ask}: {}", text(&o));
        assert!(text(&o).contains(named), "{ask}: {}", text(&o));
    }
}

/// `this.config` of an `addExtension` function is the same stand-in.
#[test]
fn this_config_answers_in_for_what_it_has_and_refuses_the_rest() {
    if !has_node() {
        return;
    }
    let build_with = |ask: &str| {
        let config = txt2(
            &format!("{{ compile() {{ const c = this.config; return () => String({ask}); }} }}"),
            "",
        );
        let t = site(&[("eleventy.config.js", &config), ("src/a.txt2", "a")]);
        let o = build(t.path());
        (fs::read_to_string(t.path().join("_site/a/index.html")), o)
    };
    let (page, o) = build_with(
        "[\"dir\", \"directories\", \"ignores\", \"pathPrefix\", \"javascriptFunctions\"].every((k) => k in c)",
    );
    assert_eq!(page.ok().as_deref(), Some("true"), "{}", text(&o));
    for (ask, named) in [
        ("\"templateFormats\" in c", "templateFormats`"),
        ("Object.keys(c).length", "keys of 11ty's `config`"),
        ("(c.rev = 1)", "rev`"),
    ] {
        let (page, o) = build_with(ask);
        assert!(page.is_err(), "{ask}: {}", text(&o));
        assert!(text(&o).contains(named), "{ask}: {}", text(&o));
    }
}

/// A virtual template (`addTemplate`) has no file: its `inputContent` is the content it was given.
#[test]
fn a_replaced_render_function_reads_a_virtual_templates_content() {
    if !has_node() {
        return;
    }
    for path in ["v.foo", "sub/v.foo"] {
        let t = replaced_render_site(
            r#"async function revved(link, inputPath, template) {
      const text = await template.inputContent;
      return (data) => `${data.page.filePathStem}-${text.trim().length}.css`;
    }"#,
            "aa{}\n",
        );
        let config = t.path().join("eleventy.config.js");
        let with = fs::read_to_string(&config).unwrap().replace(
            "  c.addTemplateFormats",
            &format!("  c.addTemplate(\"{path}\", \"b{{}}\");\n  c.addTemplateFormats"),
        );
        fs::write(&config, with).unwrap();
        let o = build(t.path());
        assert!(o.status.success(), "{path}: {}", text(&o));
        let out = format!("_site/{}-3.css", path.trim_end_matches(".foo"));
        assert_eq!(fs::read_to_string(t.path().join(out)).unwrap(), "b{}");
        assert!(t.path().join("_site/a-4.css").exists());
    }
}

/// Every way a config can load the installed 11ty finds the same class: `require()` or `import`,
/// of a CommonJS 11ty (2) or an ES module one (3), with the method replaced on the class that has
/// it or on `Template`, which 11ty makes and which inherits it.
#[test]
fn a_replaced_render_function_is_found_however_the_config_loads_11ty() {
    if !has_node() {
        return;
    }
    for (version, esm) in [("2.0.1", false), ("3.1.8", true)] {
        for config_esm in [false, true] {
            // `require` of an ES module, which an older Node refuses, as 11ty finds there too.
            if esm
                && !config_esm
                && node_version::older_than(22, 12, "no `require` of an ES module")
            {
                continue;
            }
            for class in ["TemplateContent", "Template"] {
                let load = match (config_esm, esm) {
                    (true, _) => {
                        format!("import T from \"./node_modules/@11ty/eleventy/src/{class}.js\";")
                    }
                    (false, true) => {
                        format!("const T = require(\"@11ty/eleventy/src/{class}.js\").default;")
                    }
                    (false, false) => {
                        format!("const T = require(\"@11ty/eleventy/src/{class}.js\");")
                    }
                };
                let export = if config_esm {
                    "export default"
                } else {
                    "module.exports ="
                };
                let config = format!(
                    r#"{load}
{export} (c) => {{
  const orig = T.prototype._renderFunction;
  T.prototype._renderFunction = async function (fn, ...args) {{
    const r = await orig.call(this, fn, ...args);
    return typeof r === "string" ? r.replace(".css", "-x.css") : r;
  }};
  c.addTemplateFormats("foo");
  c.addExtension("foo", {{
    outputFileExtension: "css",
    compileOptions: {{ permalink: () => "/u.css" }},
    compile: (text) => () => text,
  }});
}};
"#
                );
                let kind = if esm { "module" } else { "commonjs" };
                let package = format!(
                    r#"{{"name":"@11ty/eleventy","version":"{version}","type":"{kind}","main":"src/Template.js"}}"#
                );
                let (content, template) = if esm {
                    (
                        TEMPLATE_CONTENT.replace("module.exports =", "export default"),
                        "import TemplateContent from \"./TemplateContent.js\";\nexport default class Template extends TemplateContent {}\n",
                    )
                } else {
                    (
                        TEMPLATE_CONTENT.to_string(),
                        "const TemplateContent = require(\"./TemplateContent.js\");\nmodule.exports = class Template extends TemplateContent {};\n",
                    )
                };
                let t = site(&[
                    (
                        if config_esm {
                            "eleventy.config.mjs"
                        } else {
                            "eleventy.config.js"
                        },
                        &config,
                    ),
                    ("node_modules/@11ty/eleventy/package.json", &package),
                    (
                        "node_modules/@11ty/eleventy/src/TemplateContent.js",
                        &content,
                    ),
                    ("node_modules/@11ty/eleventy/src/Template.js", template),
                    ("src/a.foo", "a{}"),
                ]);
                let case = format!("11ty {version}, ES module config: {config_esm}, {class}");
                let o = build(t.path());
                assert!(o.status.success(), "{case}: {}", text(&o));
                assert_eq!(
                    fs::read_to_string(t.path().join("_site/u-x.css"))
                        .ok()
                        .as_deref(),
                    Some("a{}"),
                    "{case}: {}",
                    text(&o)
                );
                assert!(!t.path().join("_site/u.css").exists(), "{case}");
            }
        }
    }
}

/// The replay check defines an item whose data holds a class instance when a call first needs it.
/// Its content was sent before that and lost, so the feed was refused there.
#[test]
fn a_feed_reads_the_content_of_items_whose_data_holds_a_class_instance() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = (c) => {
  c.addTemplateFormats("tt");
  c.addExtension("tt", { compile: () => (d) => d.collections.post.map((p) => p.content.trim()).join() });
  return { dir: { input: "src" } };
};
"#;
    let data = r#"class Stamp { constructor(t) { this.t = t; } toString() { return "at " + this.t; } }
module.exports = { eleventyComputed: { stamp: (d) => new Stamp(d.page.date.getTime()) } };
"#;
    let t = site(&[
        ("eleventy.config.js", config),
        ("src/p/p.11tydata.js", data),
        ("src/p/a.md", "---\ntags: post\ndate: 2024-01-01\n---\na"),
        ("src/p/b.md", "---\ntags: post\ndate: 2024-01-02\n---\nb"),
        ("src/feed.tt", "x"),
    ]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    let feed = fs::read_to_string(t.path().join("_site/feed/index.html")).unwrap();
    assert_eq!(feed, "<p>a</p>,<p>b</p>");
}

/// A site whose `.foo` pages have a `getData` function, so Brrrty can't tell when 11ty adds them,
/// and whose `index.njk` lists the names in `collections`. `get` is what `getData` returns.
fn names_site(version: Option<&str>, get: &str, front: &str) -> tempfile::TempDir {
    let config = format!(
        r#"module.exports = (c) => {{
  c.addFilter("names", (collections) => Object.keys(collections).join(","));
  c.addTemplateFormats("foo");
  c.addExtension("foo", {{
    outputFileExtension: "css",
    getData: async () => ({get}),
    compileOptions: {{ permalink: () => (data) => `${{data.page.filePathStem}}.css` }},
    compile: (text) => () => text,
  }});
  return {{ dir: {{ input: "src" }} }};
}};
"#
    );
    let package = version.map(|v| format!(r#"{{"name":"@11ty/eleventy","version":"{v}"}}"#));
    let source = format!("{front}a{{}}");
    let mut files = vec![
        ("eleventy.config.js", config.as_str()),
        ("src/_includes/l.njk", "{{ content | safe }}"),
        ("src/a.foo", source.as_str()),
        ("src/p.md", "---\ntags: [one]\n---\np\n"),
        ("src/q.md", "---\ntags: [two]\n---\nq\n"),
        ("src/index.njk", "{{ collections | names }}"),
    ];
    if let Some(package) = &package {
        files.push(("node_modules/@11ty/eleventy/package.json", package));
    }
    site(&files)
}

/// Such a page, out of every collection, with no tags and no layout, moves no name wherever 11ty
/// adds it (eleventy-sass). The names are what real 11ty 2.0.1 and 3.1.8 write.
#[test]
fn a_getdata_page_left_out_of_collections_does_not_hide_the_order_of_their_names() {
    if !has_node() {
        return;
    }
    for get in [
        "{ eleventyComputed: { eleventyExcludeFromCollections: true } }",
        "{ eleventyComputed: { layout: false, eleventyExcludeFromCollections: true } }",
        "{ eleventyExcludeFromCollections: true }",
    ] {
        for (version, names) in [(None, "one,two,all"), (Some("2.0.1"), "all,one,two")] {
            let t = names_site(version, get, "");
            let o = build(t.path());
            assert!(o.status.success(), "{get} {version:?}: {}", text(&o));
            let index = fs::read_to_string(t.path().join("_site/index.html")).unwrap();
            assert_eq!(index, names, "{get} {version:?}");
            let css = fs::read_to_string(t.path().join("_site/a.css")).unwrap();
            assert_eq!(css, "a{}");
        }
    }
}

/// One that is in `collections.all`, has a tag, imports a collection or has a layout can move the
/// names, or other pages: the list is still refused.
#[test]
fn a_getdata_page_that_can_move_the_names_still_refuses_their_list() {
    if !has_node() {
        return;
    }
    let out = "eleventyComputed: { eleventyExcludeFromCollections: true }";
    for (get, front) in [
        ("{}".to_string(), ""),
        (format!("{{ {out} }}"), "---\ntags: [zed]\n---\n"),
        (format!("{{ {out}, tags: ['zed'] }}"), ""),
        (
            format!("{{ {out}, eleventyImport: {{ collections: ['two'] }} }}"),
            "",
        ),
        (format!("{{ {out} }}"), "---\nlayout: l.njk\n---\n"),
    ] {
        let t = names_site(None, &get, front);
        let o = build(t.path());
        let said = text(&o);
        assert!(!o.status.success(), "{get} {front:?}: {said}");
        assert!(
            said.contains("lists the names in `collections`"),
            "{get} {front:?}: {said}"
        );
    }
}

/// Three `.foo` pages left out of the collections, two dated pages with tags, a page that lists the
/// names in `collections`, and `computed`, every page's `n`. `dated`: the `.foo` pages have a date;
/// otherwise their `getData` takes 200, 100 and 0 ms.
fn pages_order_site(computed: &str, dated: bool) -> tempfile::TempDir {
    let wait = "await new Promise((r) => setTimeout(r, p.includes('a.foo') ? 200 : p.includes('m.foo') ? 100 : 0));";
    let wait = if dated { "" } else { wait };
    let config = format!(
        r#"module.exports = (c) => {{
  c.addFilter("names", (collections) => Object.keys(collections).join(","));
  let k = 0;
  c.addGlobalData("eleventyComputed.n", () => {computed});
  c.addTemplateFormats("foo");
  c.addExtension("foo", {{
    outputFileExtension: "css",
    getData: async (p) => {{ {wait} return {{ eleventyComputed: {{ eleventyExcludeFromCollections: true }} }}; }},
    compileOptions: {{ permalink: () => (data) => `${{data.page.filePathStem}}.css` }},
    compile: (text) => (data) => text + data.n,
  }});
  return {{ dir: {{ input: "src" }} }};
}};
"#
    );
    let front = if dated {
        "---\ndate: 2020-01-01\n---\n"
    } else {
        ""
    };
    let [a, m, z] = ["a", "m", "z"].map(|n| format!("{front}{n}{{}}"));
    site(&[
        ("eleventy.config.js", config.as_str()),
        ("src/a.foo", a.as_str()),
        ("src/m.foo", m.as_str()),
        ("src/sub/z.foo", z.as_str()),
        (
            "src/p.md",
            "---\nkeep: true\ndate: 2020-01-01\ntags: [one]\n---\np {{ n }}\n",
        ),
        (
            "src/q.md",
            "---\ndate: 2020-01-02\ntags: [two]\n---\nq {{ n }}\n",
        ),
        ("src/index.njk", "{{ collections | names }}"),
        (
            "src/list.njk",
            "---\npermalink: list.html\n---\n{% for x in collections.all %}{% if x.data.seen %}{{ x.data.seen | join(',') }}{% endif %}{% endfor %}",
        ),
    ])
}

/// The names keep their order beside those pages, but the pages' own order still isn't known: 11ty
/// 3.1.8 numbers them by when each `getData` is done.
#[test]
fn a_computed_counter_beside_getdata_pages_left_out_of_collections_is_refused() {
    if !has_node() {
        return;
    }
    for dated in [true, false] {
        let count = "(d) => { d.collections.all.length; return ++k; }";
        let t = pages_order_site(count, dated);
        let o = build(t.path());
        let said = text(&o);
        assert!(!o.status.success(), "dated {dated}: {said}");
        assert!(said.contains("js-data-impure"), "dated {dated}: {said}");
    }
}

/// The same for what they write onto another page's data: the page that shows it is refused.
#[test]
fn writes_from_getdata_pages_left_out_of_collections_have_no_known_order() {
    if !has_node() {
        return;
    }
    for dated in [true, false] {
        let push = "(d) => { const l = d.collections.all.find((x) => x.data.keep); if (!l) return 0; (l.data.seen ||= []).push(d.page.inputPath); return 1; }";
        let t = pages_order_site(push, dated);
        let o = build(t.path());
        let said = text(&o);
        assert!(!o.status.success(), "dated {dated}: {said}");
        assert!(
            said.contains("computed functions add to this page's `seen`"),
            "dated {dated}: {said}"
        );
        assert!(
            !said.contains("lists the names in `collections`"),
            "dated {dated}: {said}"
        );
        assert!(!t.path().join("_site/list.html").exists());
    }
}

/// Where the names have a reason of their own (two JavaScript data files that load in either
/// order), a page that lists them is still tried in every order beside such a page: one that shows
/// only their length is written, one that shows the order is refused for that reason.
#[test]
fn names_in_an_unknown_order_beside_a_getdata_page_left_out_of_collections_may_be_counted() {
    if !has_node() {
        return;
    }
    let t = names_site(None, "{ eleventyExcludeFromCollections: true }", "");
    for (rel, body) in [
        ("x/x.11tydata.js", "module.exports = { v: 1 };"),
        ("y/y.11tydata.js", "module.exports = { v: 2 };"),
        ("x/one.md", "---\ntags: [three]\n---\nx\n"),
        ("y/two.md", "---\ntags: [four]\n---\ny\n"),
        ("length.njk", "{{ (collections | names).length }}"),
    ] {
        let p = t.path().join("src").join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }
    let o = build(t.path());
    let said = text(&o);
    assert!(!o.status.success(), "{said}");
    assert!(said.contains("two JavaScript data files"), "{said}");
    assert!(!t.path().join("_site/index.html").exists(), "{said}");
    let length = fs::read_to_string(t.path().join("_site/length/index.html"));
    assert_eq!(
        length.expect(&said),
        "all,four,one,three,two".len().to_string()
    );
}

/// 11ty gives a custom engine's render none of the filters, so one named `render` is a filter like
/// any other.
#[test]
fn a_filter_named_render_leaves_an_extensions_render_alone() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = function (eleventyConfig) {
  eleventyConfig.addTemplateFormats("up");
  eleventyConfig.addFilter("render", () => "the filter's");
  eleventyConfig.addExtension("up", {
    compile: (text) => function () { return `${text.trim().toUpperCase()} ${Object.keys(this).join()}`; },
  });
};
"#;
    let t = site(&[
        ("eleventy.config.js", config),
        ("src/a.up", "hello\n"),
        ("src/b.njk", "{{ 1 | render }}"),
    ]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    let page = |name: &str| {
        fs::read_to_string(t.path().join("_site").join(name).join("index.html")).unwrap()
    };
    assert_eq!(page("a"), "HELLO defaultRenderer");
    assert_eq!(page("b"), "the filter&#39;s");
}

/// A name that ends in two known extensions takes the first in 11ty's table: the built-in
/// formats, then the config's in the order it added them. So `a.amp.html` is an `html` file,
/// which never reaches `amp.html`'s `compile`, and only `.html` comes off its name. Expected
/// from 11ty 3.1.8.
#[test]
fn a_built_in_extension_comes_before_a_config_one_that_ends_in_it() {
    if !has_node() {
        return;
    }
    let t = site(&[
        (
            "eleventy.config.js",
            r#"module.exports = function (c) {
  c.addTemplateFormats("amp.html");
  c.addExtension("amp.html", { outputFileExtension: "html", compile: (s) => (data) => "CUSTOM " + (data.from ?? "none") });
};
"#,
        ),
        (
            "src/a.amp.html",
            "---\npermalink: out.txt\n---\nBUILTIN {{ from }}",
        ),
        ("src/a.json", r#"{"from":"a.json"}"#),
        ("src/a.amp.json", r#"{"from":"a.amp.json"}"#),
        (
            "src/p.amp.html",
            "{{ page.fileSlug }} {{ page.filePathStem }} {{ page.url }}",
        ),
    ]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    let out = t.path().join("_site");
    assert_eq!(
        fs::read_to_string(out.join("out.txt")).unwrap(),
        "BUILTIN a.amp.json"
    );
    assert_eq!(
        fs::read_to_string(out.join("p.amp/index.html")).unwrap(),
        "p.amp /p.amp /p.amp/"
    );
}

/// An extension that isn't a template format still comes first in the table: `mod.css` makes
/// `a.mod.css` a template, and `css`, added before it, compiles it. Expected from 11ty 3.1.8.
#[test]
fn an_extension_outside_the_formats_still_compiles_a_longer_one_that_is_listed() {
    if !has_node() {
        return;
    }
    let t = site(&[
        (
            "eleventy.config.js",
            r#"module.exports = function (c) {
  c.addTemplateFormats("mod.css");
  c.addExtension("css", { outputFileExtension: "css", compile: (s) => () => "CSS" });
  c.addExtension("mod.css", { outputFileExtension: "css", compile: (s) => (data) => "MOD " + (data.from ?? "none") });
};
"#,
        ),
        ("src/a.mod.css", "---\npermalink: out.txt\n---\nX\n"),
    ]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/out.txt")).unwrap(),
        "CSS"
    );
}

/// `page.md` ends in `md`, which comes first: its `compile` is never called. The name loses
/// an extension only in that extension's own case. Expected from 11ty 3.1.8.
#[test]
fn markdown_comes_before_a_config_extension_that_ends_in_it() {
    if !has_node() {
        return;
    }
    let t = site(&[
        (
            "eleventy.config.js",
            r#"module.exports = function (c) {
  c.addTemplateFormats("page.md");
  c.addExtension("page.md", { compile: (s) => () => "PAGE " + s });
};
"#,
        ),
        ("src/a.Page.md", "x\n"),
        ("src/b.page.md", "y\n"),
        ("src/c.page.MD", "z\n"),
    ]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    for (out, body) in [
        ("a.Page", "<p>x</p>\n"),
        ("b.page", "<p>y</p>\n"),
        ("c.page.MD", "<p>z</p>\n"),
    ] {
        let file = t.path().join("_site").join(out).join("index.html");
        assert_eq!(fs::read_to_string(file).unwrap(), body, "{out}");
    }
}

/// With only `amp.html` listed, `p.amp.html` is a template, of the `html` engine all the same,
/// and `q.html` is none. Expected from 11ty 3.1.8.
#[test]
fn a_listed_config_extension_makes_a_template_of_the_built_in_engine() {
    if !has_node() {
        return;
    }
    let t = site(&[
        (
            "eleventy.config.js",
            r#"module.exports = function (c) {
  c.setTemplateFormats("amp.html,liquid");
  c.addExtension("amp.html", { outputFileExtension: "xml", compile: () => () => "AMP" });
};
"#,
        ),
        ("src/p.amp.html", "{{ page.url }}"),
        ("src/q.html", "Q"),
    ]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    let out = t.path().join("_site");
    assert_eq!(
        fs::read_to_string(out.join("p.amp/index.html")).unwrap(),
        "/p.amp/"
    );
    assert!(!out.join("q").exists());
}

/// A `.11ty.js` file is a JavaScript template even when the config adds `js`, as in 11ty, so the
/// order check runs its module code again and sees the state the templates share.
#[test]
fn an_added_js_extension_does_not_hide_a_js_template_from_the_order_check() {
    if !has_node() {
        return;
    }
    const PAGE: &str = "globalThis.n = (globalThis.n || 0) + 1;\nconst mine = globalThis.n;\nmodule.exports = class { data() { return { v: \"a\" }; } render(d) { return d.v + mine + d.page.url; } };\n";
    for ext in ["zz", "js", "11ty.js"] {
        let config = format!(
            "module.exports = function (c) {{\n  c.addTemplateFormats(\"{ext}\");\n  c.addExtension(\"{ext}\", {{ outputFileExtension: \"js\", compile: () => () => \"JS\" }});\n  return {{ dir: {{ input: \"src\" }} }};\n}};\n"
        );
        let t = site(&[
            ("eleventy.config.js", &config),
            ("src/a.11ty.js", PAGE),
            ("src/b.11ty.js", PAGE),
            ("src/c.11ty.js", PAGE),
        ]);
        let o = build(t.path());
        let out = text(&o);
        assert!(
            !o.status.success() && out.contains("js-data-impure"),
            "{ext}: {out}"
        );
    }
}

/// Two pages of a `.foo` file whose `compileOptions.permalink` function is `hook`. Each writes
/// its `page.url` and `pagination.links`.
fn hook_pages(hook: &str, front: &str) -> tempfile::TempDir {
    let config = format!(
        r#"module.exports = (c) => {{
  c.addTemplateFormats("foo");
  c.addExtension("foo", {{
    outputFileExtension: "css",
    compileOptions: {{ permalink: () => {hook} }},
    compile: () => (d) => `${{d.page.url}} ${{d.pagination.links.join(",")}}`,
  }});
  return {{ dir: {{ input: "src" }} }};
}};
"#
    );
    let page = format!("---\npagination: {{ data: xs, size: 1 }}\nxs: [1, 2]\n{front}---\na{{}}\n");
    site(&[("eleventy.config.js", &config), ("src/a.foo", &page)])
}

#[test]
fn a_name_from_the_extensions_permalink_goes_in_the_page_number_folder() {
    if !has_node() {
        return;
    }
    let numbered = "(d) => `/n-${d.pagination.pageNumber}.css`";
    // `pagination.links` is "/" and the name as spelled, so one from the root starts with two.
    type Pages<'a> = [(&'a str, &'a str); 2];
    let cases: [(&str, &str, Pages); 6] = [
        (
            numbered,
            "",
            [
                ("n-0.css", "/n-0.css //n-0.css,//1/n-1.css"),
                ("1/n-1.css", "/1/n-1.css //n-0.css,//1/n-1.css"),
            ],
        ),
        (
            "() => \"/same.css\"",
            "",
            [
                ("same.css", "/same.css //same.css,//1/same.css"),
                ("1/same.css", "/1/same.css //same.css,//1/same.css"),
            ],
        ),
        (
            "() => undefined",
            "",
            [
                ("a.css", "/a.css /a.css,/1/a.css"),
                ("1/a.css", "/1/a.css /a.css,/1/a.css"),
            ],
        ),
        (
            numbered,
            "permalink: x.css\n",
            [
                ("n-0.css", "/n-0.css //n-0.css,//n-1.css"),
                ("n-1.css", "/n-1.css //n-0.css,//n-1.css"),
            ],
        ),
        // 11ty adds `index.html` to a folder name first, so the number goes inside it.
        (
            "() => \"/dir/\"",
            "",
            [
                (
                    "dir/index.html",
                    "/dir/ //dir/index.html,//dir/1/index.html",
                ),
                (
                    "dir/1/index.html",
                    "/dir/1/ //dir/index.html,//dir/1/index.html",
                ),
            ],
        ),
        (
            "() => ({ build: \"/m/o.css\" })",
            "",
            [
                ("m/o.css", "/m/o.css //m/o.css,//m/1/o.css"),
                ("m/1/o.css", "/m/1/o.css //m/o.css,//m/1/o.css"),
            ],
        ),
    ];
    for (hook, front, pages) in cases {
        let t = hook_pages(hook, front);
        let o = build(t.path());
        assert!(o.status.success(), "{hook}: {}", text(&o));
        for (path, want) in pages {
            let got = fs::read_to_string(t.path().join("_site").join(path))
                .unwrap_or_else(|e| panic!("{hook}: {path}: {e}"));
            assert_eq!(got, want, "{hook}: {path}");
        }
    }
}

/// A site of one `.foo` page on 11ty `version`, whose extension has `options` besides a
/// `compile` that changes the first `one` to `two`.
fn string_permalink_site(version: &str, options: &str, source: &str) -> tempfile::TempDir {
    let config = format!(
        r#"module.exports = (c) => {{
  c.addTemplateFormats("foo");
  c.addExtension("foo", {{ {options} compile: (input) => () => input.trim().replace("one", "two") }});
}};
"#
    );
    let package = format!(r#"{{"name":"@11ty/eleventy","version":"{version}"}}"#);
    site(&[
        ("eleventy.config.js", &config),
        ("node_modules/@11ty/eleventy/package.json", &package),
        ("src/a.foo", source),
    ])
}

/// The files `string_permalink_site` writes, relative to `_site`.
fn string_permalink_output(version: &str, options: &str, source: &str) -> Vec<String> {
    let t = string_permalink_site(version, options, source);
    let o = build(t.path());
    assert!(o.status.success(), "{version} {options}: {}", text(&o));
    let out = t.path().join("_site");
    let mut found = Vec::new();
    let mut dirs = vec![out.clone()];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                dirs.push(path);
            } else {
                let rel = path.strip_prefix(&out).unwrap();
                found.push(rel.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    found.sort();
    found
}

/// Before 11ty 3.0.0-alpha.13 a custom extension's `compile` renders its pages' `permalink`
/// strings too, unless `compileOptions.permalink` says otherwise (brrrty#1463).
#[test]
fn before_11ty_3_compile_renders_the_permalink_string() {
    if !has_node() {
        return;
    }
    let page = "---\npermalink: /one/index.html\n---\none one\n";
    let raw = r#"compileOptions: { permalink: "raw" },"#;
    for (version, options, written) in [
        ("1.0.2", "", "two/index.html"),
        ("2.0.1", "", "two/index.html"),
        ("3.0.0-alpha.12", "", "two/index.html"),
        ("3.0.0-alpha.13", "", "one/index.html"),
        ("3.0.0", "", "one/index.html"),
        ("2.0.1", raw, "one/index.html"),
        ("2.0.1", "compileOptions: {},", "two/index.html"),
    ] {
        assert_eq!(
            string_permalink_output(version, options, page),
            [written],
            "{version} {options}"
        );
    }
    // `""` is falsy, so 11ty renders nothing and uses the default.
    assert_eq!(
        string_permalink_output("2.0.1", "", "---\npermalink: \"\"\n---\none\n"),
        ["a/index.html"]
    );
}

/// A `compile` that returns no render function for a permalink leaves the page at its default
/// path, as 11ty's `_render` does.
#[test]
fn before_11ty_3_a_permalink_compile_returning_nothing_gives_the_default_path() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = (c) => {
  c.addTemplateFormats("foo");
  c.addExtension("foo", { compile: (input) => input.startsWith("/") ? undefined : () => input });
};
"#;
    let t = site(&[
        ("eleventy.config.js", config),
        (
            "node_modules/@11ty/eleventy/package.json",
            r#"{"name":"@11ty/eleventy","version":"2.0.1"}"#,
        ),
        ("src/a.foo", "---\npermalink: /one/index.html\n---\nbody"),
    ]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/a/index.html")).unwrap(),
        "body"
    );
}

/// An alias of `11ty.js` hands a permalink string back as it is on 11ty 2.x, also through
/// `defaultRenderer`, so its own `compile` must not be given the page.
#[test]
fn before_11ty_3_an_11ty_js_alias_uses_the_permalink_as_written() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = (c) => {
  c.addTemplateFormats("tpl.js");
  c.addExtension("tpl.js", { key: "11ty.js", compile: function () {
    return async function (data) { return await this.defaultRenderer(data); };
  } });
};
"#;
    let t = site(&[
        ("eleventy.config.js", config),
        (
            "node_modules/@11ty/eleventy/package.json",
            r#"{"name":"@11ty/eleventy","version":"2.0.1"}"#,
        ),
        (
            "src/a.tpl.js",
            "module.exports = { data: { permalink: '/one/index.html' }, render: () => 'x' };",
        ),
    ]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/one/index.html")).unwrap(),
        "x"
    );
}

/// Only a page's own extension may give no render function for a permalink. 11ty's Markdown and
/// HTML engines call what the `markdownTemplateEngine` or `htmlTemplateEngine` returned, so
/// there the build stops, on every version (probed for Markdown on 2.0.1 and 3.1.8).
#[test]
fn a_template_engine_returning_nothing_for_a_permalink_stops_the_build() {
    if !has_node() {
        return;
    }
    for (engine, page) in [
        ("markdownTemplateEngine", "src/a.md"),
        ("htmlTemplateEngine", "src/a.html"),
    ] {
        let config = format!(
            r#"module.exports = (c) => {{
  c.addTemplateFormats("foo");
  c.addExtension("foo", {{ compile: (input) => input.startsWith("/") ? undefined : () => input }});
  return {{ dir: {{ input: "src" }}, {engine}: "foo" }};
}};
"#
        );
        for version in ["2.0.1", "3.1.8"] {
            let package = format!(r#"{{"name":"@11ty/eleventy","version":"{version}"}}"#);
            for permalink in ["/one/index.html", "{ build: /one/index.html }"] {
                let source = format!("---\npermalink: {permalink}\n---\nbody\n");
                let t = site(&[
                    ("eleventy.config.js", &config),
                    ("node_modules/@11ty/eleventy/package.json", &package),
                    (page, &source),
                ]);
                let o = build(t.path());
                let case = format!("{version} {page} {permalink}: {}", text(&o));
                assert!(!o.status.success(), "{case}");
                assert!(
                    text(&o).contains("the custom template engine's permalink rendered undefined"),
                    "{case}"
                );
                assert!(!t.path().join("_site/a/index.html").exists(), "{case}");
            }
        }
    }
}

/// 11ty's `ignores` starts with two entries (one on 1.x), and so does its `watchIgnores` from
/// 2.0 on. Read by the config and by an `addExtension` function.
#[test]
fn ignores_starts_with_11tys_default_entries() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = (c) => {
  const atConfig = [...c.ignores];
  const watched = [...c.watchIgnores];
  c.addTemplateFormats("foo");
  c.addExtension("foo", { compile() { const o = JSON.stringify([atConfig, [...this.config.ignores], watched]); return () => o; } });
  return { dir: { input: "src" } };
};
"#;
    let two = r#"["**/node_modules/**",".git/**"]"#;
    for (version, expected) in [
        (
            "1.0.2",
            r#"[["node_modules/**"],["node_modules/**"],[]]"#.to_string(),
        ),
        ("2.0.1", format!("[{two},{two},{two}]")),
        ("3.1.8", format!("[{two},{two},{two}]")),
    ] {
        let package = format!(r#"{{"name":"@11ty/eleventy","version":"{version}"}}"#);
        let t = site(&[
            ("eleventy.config.js", config),
            ("node_modules/@11ty/eleventy/package.json", &package),
            // What the version is found through.
            ("node_modules/@11ty/eleventy/index.js", ""),
            ("src/a.foo", "a\n"),
        ]);
        let o = build(t.path());
        assert!(o.status.success(), "{version}: {}", text(&o));
        assert_eq!(
            fs::read_to_string(t.path().join("_site/a/index.html")).unwrap(),
            expected,
            "{version}"
        );
    }
}

/// A config that deletes the `node_modules` entry has 11ty read templates in `node_modules`
/// folders, except where an ignore file covers them. The `.git/**` entry likewise.
#[test]
fn deleting_a_default_ignore_reads_what_it_ignored() {
    if !has_node() {
        return;
    }
    for (delete, node_modules, git) in [
        ("", false, false),
        (r#"c.ignores.delete("**/node_modules/**");"#, true, false),
        (r#"c.ignores.delete(".git/**");"#, false, true),
        ("c.ignores.clear();", true, true),
        (
            r#"c.ignores.delete("**/node_modules/**"); c.ignores.add("**/node_modules/**");"#,
            false,
            false,
        ),
    ] {
        let config = format!("module.exports = (c) => {{ {delete} }};\n");
        let t = site(&[
            ("eleventy.config.js", &config),
            (".gitignore", "node_modules\n"),
            ("a.md", "a\n"),
            ("sub/node_modules/b.md", "b\n"),
            ("node_modules/pkg/c.md", "c\n"),
            (".git/d.md", "d\n"),
        ]);
        let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
            .current_dir(t.path())
            .arg("build")
            .env_remove("BRRRTY_NODE")
            .env_remove("SOURCE_DATE_EPOCH")
            .output()
            .expect("run brrrty");
        assert!(o.status.success(), "{delete}: {}", text(&o));
        let out = t.path().join("_site");
        assert!(out.join("a/index.html").exists(), "{delete}");
        assert_eq!(
            out.join("sub/node_modules/b/index.html").exists(),
            node_modules,
            "{delete}: {}",
            text(&o)
        );
        assert_eq!(
            out.join(".git/d/index.html").exists(),
            git,
            "{delete}: {}",
            text(&o)
        );
        // The root `.gitignore` still covers the root's own folder.
        assert!(
            !out.join("node_modules/pkg/c/index.html").exists(),
            "{delete}"
        );
    }
}

/// brrrty#1163: a `templateEngineOverride` that names an `addExtension` format runs its
/// `compile` on the page's text. Expected files are what 11ty 3.1.8 writes.
const OVERRIDE_CUST: &str = r#"module.exports = (c) => {
  c.addTemplateFormats(["cust"]);
  c.addExtension("cust", { compile: (s, inputPath) => async (data) => `CUSTOM ${inputPath} ${data.title} ${data.page.templateSyntax} ${s}` });
  return { dir: { input: "src" } };
};
"#;

#[test]
fn a_template_engine_override_may_name_a_custom_extension() {
    if !has_node() {
        return;
    }
    let page = |engines: &str| {
        format!(
            "---\nlayout: base.njk\ntitle: C\ntemplateEngineOverride: {engines}\n---\n*{{{{ title }}}}*\n"
        )
    };
    let names = ["md", "cust", "html", "njk", "liquid"];
    let mut files = vec![
        ("eleventy.config.js".to_string(), OVERRIDE_CUST.to_string()),
        (
            "src/_includes/base.njk".to_string(),
            "[{{ content | safe }}] {{ page.templateSyntax }} {{ page.outputFileExtension }}\n"
                .to_string(),
        ),
        ("src/up.md".to_string(), page("\"CUST, html\"")),
    ];
    for ext in names {
        files.push((format!("src/one-{ext}.{ext}"), page("cust")));
        files.push((format!("src/two-{ext}.{ext}"), page("\"cust,md\"")));
    }
    let files: Vec<(&str, &str)> = files
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let t = site(&files);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    let read =
        |name: &str| fs::read_to_string(t.path().join(format!("_site/{name}/index.html"))).unwrap();
    for ext in names {
        assert_eq!(
            read(&format!("one-{ext}")),
            format!("[CUSTOM ./src/one-{ext}.{ext} C cust *{{{{ title }}}}*\n] cust html\n")
        );
        assert_eq!(
            read(&format!("two-{ext}")),
            format!(
                "[<p>CUSTOM ./src/two-{ext}.{ext} C cust,md <em>{{{{ title }}}}</em></p>\n] cust,md html\n"
            )
        );
    }
    assert_eq!(
        read("up"),
        "[CUSTOM ./src/up.md C cust *{{ title }}*\n] cust html\n"
    );
}

/// brrrty#1163: what Brrrty doesn't follow of such an override is refused by a message that
/// says the extension is known.
#[test]
fn an_override_naming_a_custom_extension_says_what_it_does_not_follow() {
    if !has_node() {
        return;
    }
    let page = |more: &str| format!("---\ntemplateEngineOverride: cust\n{more}---\nx\n");
    let (link, computed, plain) = (
        page("permalink: \"/x-{{ title }}.html\"\n"),
        page("eleventyComputed:\n  a: \"{{ 1 }}\"\n"),
        "x\n",
    );
    let t = site(&[
        ("eleventy.config.js", OVERRIDE_CUST),
        ("src/link.md", &link),
        ("src/computed.md", &computed),
        ("src/dir/dir.json", r#"{"templateEngineOverride":"cust"}"#),
        ("src/dir/data.md", plain),
    ]);
    let o = build(t.path());
    let out = text(&o);
    assert!(!o.status.success(), "{out}");
    assert!(!out.contains("unknown template language"), "{out}");
    for why in [
        "has a `permalink` string",
        "has a computed string (`eleventyComputed",
        "not in the page's own front matter",
    ] {
        assert!(out.contains(why), "{why}: {out}");
    }
}

/// Builds `src/d/a.<ext>` with `templateEngineOverride: <engines>` and the directory data
/// `computed` as its `eleventyComputed`. The extension's `compile` upper-cases what it is given.
fn build_overridden(
    ext: &str,
    engines: &str,
    front: &str,
    computed: &str,
) -> (tempfile::TempDir, Output) {
    let page = format!(
        "---\nlayout: base.njk\ntitle: T\ntemplateEngineOverride: \"{engines}\"\n{front}---\nx\n"
    );
    let t = site(&[
        (
            "eleventy.config.js",
            r#"module.exports = (c) => {
  c.addTemplateFormats(["cust"]);
  c.addExtension("cust", { compile: (s) => async () => s.toUpperCase() });
  return { dir: { input: "src" } };
};
"#,
        ),
        (
            "src/_includes/base.njk",
            "{{ content | safe }}{{ title }} {{ page.url }}\n",
        ),
        (&format!("src/d/a.{ext}"), &page),
        (
            "src/d/d.11tydata.js",
            &format!("module.exports = {{ eleventyComputed: {{ {computed} }} }};\n"),
        ),
    ]);
    let o = build(t.path());
    (t, o)
}

/// brrrty#1163: on a Markdown or HTML page 11ty runs the string a computed `permalink` function
/// returns through the override's `compile` for `page.url` (`/CP/A.HTML` here), and writes the page
/// at the string itself. Brrrty refuses that.
#[test]
fn a_computed_permalink_an_override_s_extension_compiles_is_refused() {
    if !has_node() {
        return;
    }
    let link = r#"permalink: (data) => "/cp/" + data.page.fileSlug + ".html""#;
    let map = r#"permalink: (data) => ({ build: "/cp/" + data.page.fileSlug + ".html" })"#;
    let paged = "items: [x]\npagination:\n  data: items\n  size: 1\n";
    for ext in ["md", "html"] {
        for (front, computed) in [("", link), ("", map), (paged, link)] {
            let (t, o) = build_overridden(ext, "cust", front, computed);
            let case = format!("{ext} {front} {computed}: {}", text(&o));
            assert!(!o.status.success(), "{case}");
            assert!(
                text(&o).contains(
                    "`templateEngineOverride` names the `.cust` extension, but the page has a computed `permalink` that gives a string"
                ),
                "{case}"
            );
            assert!(!t.path().join("_site/cp/a.html").exists(), "{case}");
        }
    }
}

/// brrrty#1163: 11ty uses a computed `permalink` as written on the other formats and with
/// `cust,md`, and compiles nothing when it gives no string.
#[test]
fn a_computed_permalink_an_override_s_extension_does_not_compile_still_builds() {
    if !has_node() {
        return;
    }
    let link = r#"permalink: (data) => "/cp/" + data.page.fileSlug + ".html""#;
    for ext in ["md", "html", "njk", "liquid", "cust"] {
        for (engines, content) in [("cust", "X\n"), ("cust,md", "<p>X</p>\n")] {
            if engines == "cust" && ["md", "html"].contains(&ext) {
                continue;
            }
            let (t, o) = build_overridden(ext, engines, "", link);
            assert!(o.status.success(), "{ext} {engines}: {}", text(&o));
            assert_eq!(
                fs::read_to_string(t.path().join("_site/cp/a.html")).unwrap(),
                format!("{content}T /cp/a.html\n"),
                "{ext} {engines}"
            );
        }
    }
    for ext in ["md", "html"] {
        for (computed, title) in [
            ("permalink: (data) => undefined", "T"),
            (r#"permalink: (data) => """#, "T"),
            (r#"title: (data) => "N " + data.page.fileSlug"#, "N a"),
        ] {
            let (t, o) = build_overridden(ext, "cust", "", computed);
            assert!(o.status.success(), "{ext} {computed}: {}", text(&o));
            assert_eq!(
                fs::read_to_string(t.path().join("_site/d/a/index.html")).unwrap(),
                format!("X\n{title} /d/a/\n"),
                "{ext} {computed}"
            );
        }
        let (t, o) = build_overridden(ext, "cust", "dynamicPermalink: false\n", link);
        assert!(o.status.success(), "{ext} dynamicPermalink: {}", text(&o));
        assert_eq!(
            fs::read_to_string(t.path().join("_site/cp/a.html")).unwrap(),
            "X\nT /cp/a.html\n",
            "{ext} dynamicPermalink"
        );
        let (t, o) = build_overridden(ext, "cust", "", "permalink: (data) => false");
        assert!(o.status.success(), "{ext} false: {}", text(&o));
        assert!(!t.path().join("_site/d").exists(), "{ext} false");
    }
}
