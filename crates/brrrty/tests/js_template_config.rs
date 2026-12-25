//! What `eleventy.config` and `eleventy.extensionmap` handlers get, when they hand it to 11ty's
//! own classes: `RenderPlugin.File(path, { templateConfig, extensionMap })` in a shortcode, as
//! eleventy-plugin-og-image does (the `js-config-og-image` fixture builds with that plugin).

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

/// The shortcode `own` renders a file with 11ty's own render plugin.
const PLUGIN: &str = r#"import { RenderPlugin } from "@11ty/eleventy";
export default (c) => {
  let templateConfig, extensionMap;
  c.on("eleventy.config", (x) => { templateConfig = x; });
  c.on("eleventy.extensionmap", (x) => { extensionMap = x; });
  c.addAsyncShortcode("own", async function (file) {
    const render = await RenderPlugin.File(file, { templateConfig, extensionMap });
    return render({ page: this.page, title: "T" });
  });
  c.addFilter("member", (k) => String(templateConfig[k]));
  c.ignores.add("**/*.part.*");
};
"#;

fn has_node() -> bool {
    let ok = Command::new("node").arg("--version").output().is_ok();
    if !ok {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node");
        eprintln!("skipped: no node on PATH");
    }
    ok
}

/// A site whose config is `PLUGIN`, then `config` (its body, with `c`).
fn site(config: &str, files: &[(&str, &str)]) -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    let config = format!(
        "import plugin from \"./plugin.mjs\";\nexport default (c) => {{\n  c.addPlugin(plugin);\n  {config}\n  return {{ dir: {{ input: \"src\" }}, markdownTemplateEngine: \"njk\" }};\n}};\n"
    );
    let own = [
        ("package.json", r#"{"type":"module"}"#),
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        ("plugin.mjs", PLUGIN),
        ("eleventy.config.js", &config),
    ];
    for (name, text) in own.iter().chain(files) {
        let p = t.path().join(name);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
    t
}

/// The same with the fixture's 11ty 3.1.8, or nothing where it isn't installed.
fn site_with_11ty(config: &str, files: &[(&str, &str)]) -> Option<tempfile::TempDir> {
    if !has_node() {
        return None;
    }
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/js-config-og-image/site");
    if !fixture.join("node_modules").is_dir() {
        let installed = Command::new("npm")
            .args(["ci", "--ignore-scripts", "--no-audit", "--no-fund"])
            .current_dir(&fixture)
            .status()
            .is_ok_and(|s| s.success());
        if !installed {
            assert!(std::env::var_os("CI").is_none(), "npm ci failed");
            eprintln!("skipped: npm ci failed in the js-config-og-image fixture");
            return None;
        }
    }
    let t = site(config, files);
    std::os::unix::fs::symlink(fixture.join("node_modules"), t.path().join("node_modules"))
        .unwrap();
    Some(t)
}

fn build(t: &tempfile::TempDir) -> (Output, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .arg("build")
        .current_dir(t.path())
        .output()
        .unwrap();
    // Messages wrap at the width of the terminal.
    let said = String::from_utf8_lossy(&o.stderr).into_owned();
    let words = said.replace('│', " ");
    let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
    (o, words)
}

fn page(t: &tempfile::TempDir, name: &str) -> String {
    fs::read_to_string(t.path().join("_site").join(name)).unwrap()
}

#[test]
fn a_template_11ty_renders_has_what_the_config_and_its_plugins_added() {
    let Some(t) = site_with_11ty(
        r#"c.addFilter("up", (s) => s.toUpperCase());
  c.addPlugin((d) => { d.addPlugin((e) => e.addShortcode("inner", () => "nested")); });
  c.addNunjucksGlobal("brand", "B");"#,
        &[
            ("src/index.njk", r#"{% own "src/a.part.njk" %}"#),
            (
                "src/a.part.njk",
                "{{ title | up }} {% inner %} {{ brand }} {{ page.url }} {{ '/x/' | url }}",
            ),
        ],
    ) else {
        return;
    };
    let (o, said) = build(&t);
    assert!(o.status.success(), "{said}");
    assert_eq!(page(&t, "index.html"), "T nested B / /x/");
}

/// The site's own markdown-it is one object for its pages and for what 11ty renders: the
/// amendments are made on it once.
#[test]
fn an_amended_markdown_library_is_amended_once() {
    let amend = r#"c.amendLibrary("md", (l) => {
    const was = l.renderer.rules.heading_open ?? ((t, i, o, e, s) => s.renderToken(t, i, o));
    l.renderer.rules.heading_open = (...a) => "+" + was(...a);
  });"#;
    let set = r#"c.setLibrary("md", (await import("markdown-it")).default());"#;
    for library in ["", set] {
        let files = [
            ("src/index.njk", r#"{% own "src/b.part.md" %}"#),
            ("src/b.part.md", "# {{ title }}\n"),
            ("src/p.md", "# page\n"),
        ];
        let Some(t) = site_with_11ty(&format!("{library}\n  {amend}"), &files) else {
            return;
        };
        let config = t.path().join("eleventy.config.js");
        let text = fs::read_to_string(&config).unwrap();
        fs::write(&config, text.replace("default (c)", "default async (c)")).unwrap();
        let (o, said) = build(&t);
        assert!(o.status.success(), "{said}");
        assert_eq!(page(&t, "index.html").trim(), "+<h1>T</h1>", "{library}");
        assert_eq!(page(&t, "p/index.html").trim(), "+<h1>page</h1>");
    }
}

/// A bundle and the content map belong to the pages Brrrty builds. 11ty's own would be empty, so
/// a template 11ty renders is refused rather than lose the code or print a wrong address.
#[test]
fn a_template_11ty_renders_is_refused_a_bundle_and_the_content_map() {
    for (template, names) in [
        ("[{% css %}a{}{% endcss %}]", "the bundle `css`"),
        ("{% getBundle 'css' %}", "the shortcode `getBundle`"),
        (
            "{{ '/index.njk' | inputPathToUrl }}",
            "the filter `inputPathToUrl`",
        ),
    ] {
        let files = [
            ("src/index.njk", r#"{% own "src/a.part.njk" %}"#),
            ("src/a.part.njk", template),
        ];
        let Some(t) = site_with_11ty(r#"c.addBundle("css");"#, &files) else {
            return;
        };
        let (o, said) = build(&t);
        assert!(!o.status.success(), "{template}: {said}");
        assert!(
            said.contains(&format!("that uses {names}, which Brrrty can't give it")),
            "{template}: {said}"
        );
    }
}

/// What Brrrty answers itself, and what 11ty's object doesn't have.
#[test]
fn the_real_config_object_still_names_what_it_lacks() {
    let Some(t) = site_with_11ty("", &[("src/index.njk", "{{ 'inputDir' | member }}")]) else {
        return;
    };
    let (o, said) = build(&t);
    assert!(o.status.success(), "{said}");
    assert_eq!(page(&t, "index.html"), "./src/");
    fs::write(
        t.path().join("src/index.njk"),
        "{{ 'neverModelled' | member }}",
    )
    .unwrap();
    let (o, said) = build(&t);
    assert!(!o.status.success(), "{said}");
    assert!(
        said.contains("`neverModelled` is not supported by Brrrty yet"),
        "{said}"
    );
}

/// Where Brrrty can't make one, the error says why, not only that 11ty wanted another object.
#[test]
fn a_site_brrrty_makes_no_real_config_object_for_says_why() {
    if !has_node() {
        return;
    }
    // As much of 11ty 2 as looks at the object.
    let eleventy = r#"exports.RenderPlugin = { async File(_path, { templateConfig }) {
  if (templateConfig.constructor.name !== "TemplateConfig") throw new Error("not one");
} };
"#;
    let t = site(
        "",
        &[
            ("src/index.njk", r#"{% own "src/a.part.njk" %}"#),
            ("src/a.part.njk", "a"),
            (
                "node_modules/@11ty/eleventy/package.json",
                r#"{"name":"@11ty/eleventy","version":"2.0.1","main":"index.js"}"#,
            ),
            ("node_modules/@11ty/eleventy/index.js", eleventy),
        ],
    );
    let (o, said) = build(&t);
    assert!(!o.status.success(), "{said}");
    assert!(
        said.contains("only for 11ty 3, and this site has 2.0.1"),
        "{said}"
    );
    let Some(t) = site_with_11ty(
        r#"c.setLibrary("njk", new (await import("nunjucks")).default.Environment());"#,
        &[
            (
                "src/index.11ty.js",
                "export function render() { return this.own('src/a.part.njk'); }",
            ),
            ("src/a.part.njk", "a"),
        ],
    ) else {
        return;
    };
    let config = t.path().join("eleventy.config.js");
    let text = fs::read_to_string(&config).unwrap();
    fs::write(&config, text.replace("default (c)", "default async (c)")).unwrap();
    let (o, said) = build(&t);
    assert!(!o.status.success(), "{said}");
    assert!(
        said.contains("the config sets its own Nunjucks environment"),
        "{said}"
    );
}

/// The plugin makes its folder in an `eleventy.before` handler, and doctor runs none (they may
/// write into the site): doctor makes the folder, in its own scratch output.
#[test]
fn doctor_makes_the_folder_the_og_image_plugin_writes_to() {
    let Some(t) = site_with_11ty(
        r#"c.addPlugin(ogImage, { outputDir: "cards/og", satoriOptions: { width: 60, height: 30, fonts: [{ name: "S", weight: 400, style: "normal", data: fs.readFileSync("node_modules/@fontsource/silkscreen/files/silkscreen-latin-400-normal.woff") }] } });"#,
        &[
            ("src/index.njk", r#"{% ogImage "a.og.njk" %}"#),
            ("src/a.og.njk", "<div>x</div>"),
        ],
    ) else {
        return;
    };
    let config = t.path().join("eleventy.config.js");
    let text = fs::read_to_string(&config).unwrap();
    let imports =
        "import fs from \"node:fs\";\nimport ogImage from \"eleventy-plugin-og-image\";\n";
    fs::write(&config, format!("{imports}{text}")).unwrap();
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .arg("doctor")
        .current_dir(t.path())
        .output()
        .unwrap();
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    assert!(o.status.success(), "{said}");
    assert!(!said.contains("failed"), "{said}");
    assert!(!t.path().join("_site").exists(), "{said}");
}
