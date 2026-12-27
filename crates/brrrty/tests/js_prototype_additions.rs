//! A function that adds to a built-in prototype while pages render (dart-sass
//! does on its first compile): allowed where no template can tell.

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

/// A site whose `scss` render function calls a package that runs `patch` the
/// first time, with a page that calls a filter on a data file's value.
fn site(patch: &str, files: &[(&str, &str)]) -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    let package = format!(
        r#"let done = false;
module.exports = () => {{
  if (done) return;
  done = true;
  {patch}
}};
"#
    );
    let config = r#"const compiler = require("compiler");
module.exports = function (eleventyConfig) {
  eleventyConfig.addFilter("up", (s) => String(s).toUpperCase());
  eleventyConfig.addFilter("last", require("./last.js"));
  eleventyConfig.addTemplateFormats("scss");
  eleventyConfig.addExtension("scss", {
    outputFileExtension: "css",
    compile(content) {
      return () => {
        compiler();
        return content.toUpperCase();
      };
    },
  });
};
"#;
    let rhai = "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n";
    let mut all = vec![
        ("brrrty.config.rhai", rhai),
        ("eleventy.config.js", config),
        ("last.js", "module.exports = (a) => a[a.length - 1];\n"),
        ("node_modules/compiler/index.js", package.as_str()),
        ("src/_data/word.js", "module.exports = { a: \"hi\" };\n"),
        ("src/style.scss", "a { b: c }\n"),
    ];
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

/// What dart-sass does: a member nothing enumerates, set again later, and
/// (compiled by dart2js) a `Function.prototype.call$0` it assigns.
const HIDDEN: &str = r#"Function.prototype.call$0 = function () { return this(); };
          Object.defineProperty(Object.prototype, "___dispatch_record", { value: 1, enumerable: false, writable: true, configurable: true });
          Object.prototype.___dispatch_record = 2;
          Object.defineProperty(Array.prototype, "lastItem", { value: function () { return this[this.length - 1]; }, enumerable: false, writable: true, configurable: true });"#;

const PAGE: &str = "---\n---\n{{ word.a | up }}";

#[test]
fn an_addition_no_template_names_is_allowed() {
    if !has_node() {
        return;
    }
    let t = site(HIDDEN, &[("src/index.njk", PAGE)]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    let out = t.path().join("_site");
    assert_eq!(fs::read_to_string(out.join("index.html")).unwrap(), "HI");
    assert_eq!(
        fs::read_to_string(out.join("style.css")).unwrap(),
        "A { B: C }\n"
    );
}

fn refused(patch: &str, files: &[(&str, &str)], expected: &[&str]) {
    let t = site(patch, files);
    let o = build(t.path());
    let all = text(&o).replace("\n  │ ", " ");
    assert!(!o.status.success(), "{all}");
    let joined = all.split_whitespace().collect::<Vec<_>>().join(" ");
    for part in expected {
        assert!(joined.contains(part), "no {part:?} in: {joined}");
    }
}

#[test]
fn an_addition_a_template_names_is_refused() {
    if !has_node() {
        return;
    }
    refused(
        HIDDEN,
        &[
            ("src/index.njk", PAGE),
            ("src/last.njk", "---\n---\n{{ [1, 2].lastItem() }}"),
        ],
        &["Array.prototype.lastItem", "last.njk"],
    );
}

/// Refused because `file` uses the name the package adds.
fn refused_for(file: &str, files: &[(&str, &str)]) {
    refused(HIDDEN, files, &["Array.prototype.lastItem", file]);
}

#[test]
fn an_addition_an_included_script_names_is_refused() {
    if !has_node() {
        return;
    }
    refused_for(
        "inline.js",
        &[
            (
                "src/index.njk",
                "---\n---\n{{ word.a | up }}{% include \"inline.js\" %}",
            ),
            (
                "src/_includes/inline.js",
                "var n = {{ [1, 2].lastItem() if [].lastItem else 0 }};",
            ),
        ],
    );
}

#[test]
fn an_addition_an_include_in_a_dot_folder_names_is_refused() {
    if !has_node() {
        return;
    }
    let rhai = "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n#{ dir: #{ includes: \".parts\" } }\n";
    for (page, part) in [("src/index.njk", "n.njk"), ("src/index.liquid", "n.liquid")] {
        refused_for(
            part,
            &[
                ("brrrty.config.rhai", rhai),
                (
                    page,
                    &format!("---\n---\n{{{{ word.a | up }}}}{{% include \"{part}\" %}}"),
                ),
                (&format!("src/.parts/{part}"), "n{{ word.list.lastItem }}"),
            ],
        );
    }
}

#[cfg(unix)]
#[test]
fn an_addition_an_include_in_a_linked_folder_names_is_refused() {
    if !has_node() {
        return;
    }
    let t = site(
        HIDDEN,
        &[
            (
                "src/index.njk",
                "---\n---\n{{ word.a | up }}{% include \"n.njk\" %}",
            ),
            (".shared/n.njk", "n{{ 1 if [].lastItem else 0 }}"),
        ],
    );
    std::os::unix::fs::symlink("../.shared", t.path().join("src/_includes")).unwrap();
    let o = build(t.path());
    let all = text(&o);
    assert!(!o.status.success(), "{all}");
    assert!(all.contains("Array.prototype.lastItem"), "{all}");
}

#[test]
fn an_addition_another_filter_names_is_refused() {
    if !has_node() {
        return;
    }
    refused_for(
        "last.js",
        &[
            (
                "src/index.njk",
                "---\n---\n{{ word.a | up }}{{ [1, 2] | last }}",
            ),
            (
                "last.js",
                "module.exports = (a) => (a.lastItem ? a.lastItem() : \"none\");\n",
            ),
        ],
    );
}

#[test]
fn an_addition_a_computed_string_of_a_data_file_names_is_refused() {
    if !has_node() {
        return;
    }
    refused_for(
        "eleventyComputed.n",
        &[
            ("src/index.njk", "---\n---\n{{ word.a | up }}{{ n }}"),
            (
                "src/index.11tydata.js",
                "module.exports = { eleventyComputed: { n: \"{{ 1 if [].lastItem else 0 }}\" } };\n",
            ),
        ],
    );
}

#[test]
fn an_addition_javascript_front_matter_names_is_refused() {
    if !has_node() {
        return;
    }
    refused_for(
        "the front matter of",
        &[(
            "src/index.njk",
            "---js\n{ n: [].lastItem ? 1 : 0 }\n---\n{{ word.a | up }}{{ n }}",
        )],
    );
}

/// A config whose `foo` extension runs a file's first line as code, and whose
/// `up` filter calls the package the first time.
const RUNS_CONTENT: &str = r#"const compiler = require("compiler");
module.exports = function (eleventyConfig) {
  eleventyConfig.addFilter("up", (s) => {
    compiler();
    return String(s).toUpperCase();
  });
  eleventyConfig.addTemplateFormats("foo");
  eleventyConfig.addExtension("foo", {
    compile: (content) => (data) => String(new Function("data", "return " + content.trim().split("\n")[0])(data)),
  });
};
"#;

#[test]
fn an_addition_a_page_of_a_custom_extension_names_is_refused() {
    if !has_node() {
        return;
    }
    refused_for(
        "a.foo",
        &[
            ("eleventy.config.js", RUNS_CONTENT),
            ("src/a.foo", "---\ntags: t\n---\ntypeof [1].lastItem\n"),
            (
                "src/m.njk",
                "---\n---\n{% for p in collections.t %}{{ p.content | up }}{% endfor %}",
            ),
        ],
    );
}

#[test]
fn an_addition_a_layout_of_a_custom_extension_names_is_refused() {
    if !has_node() {
        return;
    }
    refused_for(
        "l.foo",
        &[
            ("eleventy.config.js", RUNS_CONTENT),
            (
                "src/_includes/l.foo",
                "data.content + typeof [1].lastItem\n",
            ),
            ("src/index.njk", PAGE),
            ("src/z.njk", "---\nlayout: l.foo\n---\nz"),
        ],
    );
}

#[test]
fn an_addition_only_an_unused_file_names_is_allowed() {
    if !has_node() {
        return;
    }
    let t = site(
        HIDDEN,
        &[
            ("src/index.njk", PAGE),
            ("notes.txt", "lastItem"),
            ("src/_includes/unused.njk", "{{ [1].lastItem() }}"),
        ],
    );
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
}

#[test]
fn an_addition_a_virtual_template_names_is_refused() {
    if !has_node() {
        return;
    }
    let t = site(HIDDEN, &[("src/index.njk", PAGE)]);
    let config = t.path().join("eleventy.config.js");
    let text = fs::read_to_string(&config).unwrap().replace(
        "eleventyConfig.addTemplateFormats",
        "eleventyConfig.addTemplate(\"v.njk\", \"{{ [1].lastItem() }}\");\n  eleventyConfig.addTemplateFormats",
    );
    fs::write(config, text).unwrap();
    let o = build(t.path());
    let all = self::text(&o);
    assert!(!o.status.success(), "{all}");
    assert!(all.contains("virtual"), "{all}");
}

#[test]
fn an_enumerable_addition_is_refused() {
    if !has_node() {
        return;
    }
    refused(
        "Array.prototype.extra = 1;",
        &[("src/index.njk", PAGE)],
        &["built-in prototypes", "Array.prototype.extra"],
    );
}

#[test]
fn a_replaced_built_in_is_refused() {
    if !has_node() {
        return;
    }
    refused(
        "const map = Array.prototype.map; Object.defineProperty(Array.prototype, \"map\", { value: function (f) { return map.call(this, f); } });",
        &[("src/index.njk", PAGE)],
        &["built-in prototypes", "Array.prototype.map"],
    );
}
