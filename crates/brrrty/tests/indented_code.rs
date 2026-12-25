//! Markdown indented by four or more spaces is a code block until 11ty
//! 2.0.0-canary.12, which began calling `disable("code")` on its library (#1008).
//! Expected bytes are real 11ty 0.11.0, 1.0.2 and 2.0.1's.

use std::process::Command;

const SOURCE: &str = "Text\n\n    let a = 1;\n\nEnd\n";
const CODE: &str = "<p>Text</p>\n<pre><code>let a = 1;\n</code></pre>\n<p>End</p>\n";
const PARAGRAPH: &str = "<p>Text</p>\n<p>let a = 1;</p>\n<p>End</p>\n";

/// Builds `files` as a site on 11ty `version` and returns `_site/a/index.html`.
fn page(version: &str, files: &[(&str, &str)]) -> String {
    let t = tempfile::tempdir().unwrap();
    let package = format!("{{\"version\":\"{version}\"}}");
    let base = [
        ("a.md", SOURCE),
        ("node_modules/@11ty/eleventy/package.json", package.as_str()),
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
    std::fs::read_to_string(t.path().join("_site/a/index.html")).unwrap_or_else(|e| {
        panic!(
            "{version}: {e}\n{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )
    })
}

#[test]
fn indented_text_is_a_code_block_before_11ty_2() {
    for version in ["0.11.0", "1.0.2", "2.0.0-canary.11"] {
        assert_eq!(page(version, &[]), CODE, "{version}");
    }
}

#[test]
fn indented_text_is_a_paragraph_from_11ty_2() {
    for version in ["2.0.0-canary.12", "2.0.1", "3.1.8"] {
        assert_eq!(page(version, &[]), PARAGRAPH, "{version}");
    }
}

/// The library a config gives with `setLibrary` is disabled the same way, so
/// before 2.0 its `disable` isn't called.
#[test]
fn a_configs_own_library_keeps_indented_code_before_11ty_2() {
    if !Command::new("node")
        .arg("-v")
        .output()
        .is_ok_and(|o| o.status.success())
    {
        return;
    }
    let config = r#"module.exports = (c) => {
  const off = [];
  c.setLibrary("md", {
    disable: (rule) => off.push(rule),
    render: () => `<p>${off.join()}</p>\n`,
  });
};
"#;
    for (version, expected) in [("1.0.2", "<p></p>\n"), ("2.0.1", "<p>code</p>\n")] {
        assert_eq!(
            page(
                version,
                &[
                    ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
                    (".eleventy.js", config),
                ]
            ),
            expected,
            "{version}"
        );
    }
}
