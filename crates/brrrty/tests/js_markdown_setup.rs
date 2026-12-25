//! A filter that renders with the markdown-it the config gave to `setLibrary` sees that library as
//! 11ty set it up: with the `code` rule off from 11ty 2.0, on every page, whatever ran before (#1135).
//! 11ty makes its Markdown engine, which changes the library, as it reads the first `.md` template
//! or layout some page uses, before any page renders. Expected bytes are real 11ty 1.0.2, 2.0.1
//! and 3.1.8's (`probes/markdown-setup-*` in brrrty/corpus).

use std::path::Path;
use std::process::Command;

fn has_node() -> bool {
    Command::new("node")
        .arg("-v")
        .output()
        .is_ok_and(|o| o.status.success())
}

/// A stand-in for markdown-it: `disable("code")` and `set({ highlight })` are all 11ty calls.
const CONFIG: &str = r#"class Library {
  constructor() { this.code = true; this.amended = 0; }
  set() { return this; }
  disable(rule) { if (rule === "code") this.code = false; return this; }
  render(text) {
    const tag = this.code && /^ {4}/.test(text) ? "pre" : "p";
    return `<${tag}>${text.trim()} ${this.amended}</${tag}>\n`;
  }
}
const library = new Library();
module.exports = (c) => {
  c.setLibrary("md", library);
  // 11ty 1.x has no amendLibrary.
  if (process.env.ELEVENTY_VERSION[0] !== "1") c.amendLibrary("md", (md) => { md.amended++; });
  c.addFilter("markdown", (text) => library.render(text));
};
"#;

const FILTERED: &str = "{{ \"    indented\" | markdown | safe }}";

/// Builds `files` as a site on 11ty `version`; gives the folder and what the build said.
fn build(version: &str, files: &[(&str, &str)]) -> (tempfile::TempDir, String) {
    let t = tempfile::tempdir().unwrap();
    let package = format!("{{\"version\":\"{version}\"}}");
    let base = [
        ("node_modules/@11ty/eleventy/package.json", package.as_str()),
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        (".eleventy.js", CONFIG),
    ];
    for (rel, body) in base.iter().chain(files) {
        let p = t.path().join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, body).unwrap();
    }
    let out = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .arg("build")
        .current_dir(t.path())
        .output()
        .unwrap();
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    (t, said)
}

fn read(root: &Path, page: &str, said: &str) -> String {
    std::fs::read_to_string(root.join("_site").join(page).join("index.html"))
        .unwrap_or_else(|e| panic!("{page}: {e}\n{said}"))
}

/// What the filter gives for indented text once 11ty `version` has set the library up.
fn set_up(version: &str) -> &'static str {
    if version.starts_with('1') {
        "<pre>indented 0</pre>\n"
    } else {
        "<p>indented 1</p>\n"
    }
}

/// The filter runs in the Markdown pages' layout, so after a Markdown render: the order check
/// refused this one.
#[test]
fn a_filter_in_a_markdown_pages_layout_builds() {
    if !has_node() {
        return;
    }
    for version in ["1.0.2", "2.0.1", "3.1.8"] {
        let (t, said) = build(
            version,
            &[
                ("_includes/l.njk", FILTERED),
                ("a.md", "---\nlayout: l.njk\n---\ntext\n"),
                ("b.md", "---\nlayout: l.njk\n---\ntext\n"),
            ],
        );
        for page in ["a", "b"] {
            assert_eq!(read(t.path(), page, &said), set_up(version), "{version}");
        }
    }
}

/// The filter runs on Nunjucks pages, which may render before any Markdown page does: this one
/// was written wrong with no error.
#[test]
fn a_filter_on_other_pages_sees_the_library_set_up() {
    if !has_node() {
        return;
    }
    for version in ["1.0.2", "2.0.1", "3.1.8"] {
        let (t, said) = build(
            version,
            &[("a.njk", FILTERED), ("b.njk", FILTERED), ("c.md", "text\n")],
        );
        for page in ["a", "b"] {
            assert_eq!(read(t.path(), page, &said), set_up(version), "{version}");
        }
    }
}

/// A `.md` layout sets the library up too, wherever it is in the chain of a layout some page uses.
#[test]
fn a_markdown_layout_sets_the_library_up() {
    if !has_node() {
        return;
    }
    let md = ("_includes/l.md", "{{ content }}\n");
    let top = (
        "_includes/top.njk",
        "---\nlayout: l.md\n---\n{{ content | safe }}\n",
    );
    let sites: [&[(&str, &str)]; 4] = [
        &[md, ("m.njk", "---\nlayout: l.md\n---\ntext\n")],
        &[md, top, ("m.njk", "---\nlayout: top.njk\n---\ntext\n")],
        // The page's data file names the layout.
        &[
            md,
            ("m.njk", "text\n"),
            ("m.json", "{\"layout\": \"l.md\"}"),
        ],
        // A JavaScript template's own data does.
        &[
            md,
            (
                "m.11ty.js",
                "exports.data = { layout: \"l.md\" };\nexports.render = () => \"text\";\n",
            ),
        ],
    ];
    for version in ["1.0.2", "2.0.1", "3.1.8"] {
        for site in sites {
            let mut files = vec![("a.njk", FILTERED), ("z.njk", FILTERED)];
            files.extend_from_slice(site);
            let (t, said) = build(version, &files);
            for page in ["a", "z"] {
                assert_eq!(
                    read(t.path(), page, &said),
                    set_up(version),
                    "{version} {site:?}"
                );
            }
        }
    }
}

/// 11ty never reads a layout no page uses.
#[test]
fn an_unused_markdown_layout_leaves_the_library_alone() {
    if !has_node() {
        return;
    }
    for version in ["1.0.2", "2.0.1", "3.1.8"] {
        let (t, said) = build(
            version,
            &[("a.njk", FILTERED), ("_includes/l.md", "{{ content }}\n")],
        );
        assert_eq!(
            read(t.path(), "a", &said),
            "<pre>indented 0</pre>\n",
            "{version}"
        );
    }
}

/// With no `.md` template nothing sets the library up, in any version.
#[test]
fn a_site_without_markdown_templates_keeps_the_library_as_the_config_made_it() {
    if !has_node() {
        return;
    }
    for version in ["1.0.2", "2.0.1", "3.1.8"] {
        let (t, said) = build(version, &[("a.njk", FILTERED)]);
        assert_eq!(
            read(t.path(), "a", &said),
            "<pre>indented 0</pre>\n",
            "{version}"
        );
    }
}
