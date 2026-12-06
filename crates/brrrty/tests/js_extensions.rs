//! `addExtension` in the JS config: a custom template format runs its
//! `compile` in Node and writes what the render function returns.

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
  eleventyConfig.addExtension("txt2", { compile: () => () => "x", useLayouts: false });
};
"#;
    let t = site(&[("eleventy.config.js", config), ("src/a.txt2", "a")]);
    let o = build(t.path());
    assert!(text(&o).contains("useLayouts"), "{}", text(&o));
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
    )
    .replace("\"txt2\"", "\"TXT2\"");
    let t = site(&[
        ("eleventy.config.js", &config),
        ("src/a.txt2", "a"),
        ("src/_b.txt2", "b"),
    ]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/a/index.html")).unwrap(),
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
    compileOptions: { permalink: "raw" },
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
    compileOptions: { permalink: "raw" },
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
fn getdata_overrides_a_front_matter_key() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = (eleventyConfig) => {
  eleventyConfig.addTemplateFormats("txt2");
  eleventyConfig.addExtension("txt2", {
    getData: async () => ({ title: "from getData" }),
    compile: () => (data) => `<${data.title}|${data.other}>`,
  });
};
"#;
    let t = site(&[
        ("eleventy.config.js", config),
        (
            "src/p.txt2",
            "---\ntitle: from front matter\nother: kept\n---\nbody",
        ),
    ]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/p/index.html")).unwrap(),
        "<from getData|kept>"
    );
}

#[test]
fn getdata_as_a_key_list_reads_those_keys_of_the_instance() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = (eleventyConfig) => {
  eleventyConfig.addTemplateFormats("txt2");
  eleventyConfig.addExtension("txt2", {
    compileOptions: { permalink: "raw" },
    getData: ["meta", "data"],
    getInstanceFromInputPath: async () => ({
      meta: async () => ({ a: "meta-a", permalink: "out/y.html" }),
      data: { b: "data-b" },
      skipped: { c: "never" },
    }),
    compile: () => (data) => `<${data.a}|${data.b}|${data.c}>`,
  });
};
"#;
    let t = site(&[("eleventy.config.js", config), ("src/p.txt2", "ignored")]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/out/y.html")).unwrap(),
        "<meta-a|data-b|undefined>"
    );
}

#[test]
fn a_computed_permalink_and_value_render_through_the_extensions_compile() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = (c) => {
  c.addTemplateFormats("yml2");
  c.addExtension("yml2", { compile: (s) => async () => "BODY.html", getData: async () => ({ github: "Some-One" }) });
  return { dir: { input: "src", output: "_site" } };
};
"#;
    let t = site(&[
        ("eleventy.config.js", config),
        (
            "src/u/u.json",
            r#"{"eleventyComputed":{"permalink":"/people/{{ github | slugify }}/index.html","t":"{{ github }}"}}"#,
        ),
        ("src/u/a.yml2", "x"),
        (
            "src/show.njk",
            "{% for i in collections.all %}{{ i.data.t }};{% endfor %}",
        ),
    ]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    let out = t.path().join("_site");
    // `compile` gives `BODY.html` for every string, so the permalink is `BODY.html`.
    assert_eq!(
        fs::read_to_string(out.join("BODY.html")).unwrap(),
        "BODY.html"
    );
    assert!(!out.join("people").exists());
    let shown = fs::read_to_string(out.join("show/index.html")).unwrap();
    assert!(shown.contains("BODY.html;"), "{shown}");
}

#[test]
fn a_computed_permalink_that_compiles_to_nothing_gives_the_default_permalink() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = (c) => {
  c.addTemplateFormats("yml2");
  c.addExtension("yml2", { compile: (s) => async () => s.startsWith("/people") ? "" : "page " + s, getData: async () => ({ github: "Some-One" }) });
  return { dir: { input: "src", output: "_site" } };
};
"#;
    let t = site(&[
        ("eleventy.config.js", config),
        (
            "src/u/u.json",
            r#"{"eleventyComputed":{"permalink":"/people/{{ github | slugify }}/index.html"}}"#,
        ),
        ("src/u/a.yml2", "one"),
        ("src/u/b.yml2", "two"),
    ]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    let out = t.path().join("_site");
    assert_eq!(
        fs::read_to_string(out.join("u/a/index.html")).unwrap(),
        "page one"
    );
    assert_eq!(
        fs::read_to_string(out.join("u/b/index.html")).unwrap(),
        "page two"
    );
}
