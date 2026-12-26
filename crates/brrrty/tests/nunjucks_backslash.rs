//! Nunjucks began escaping a backslash (`&#92;`) in 3.2.4, so which bytes `escape` and
//! autoescape give depends on the `nunjucks` 11ty resolves in the site (#1105).

use std::path::Path;
use std::process::Command;

const SOURCE: &str = "---\nv: 'a\\*b'\n---\n{{ v }}|{{ v | escape }}|{{ v | forceescape }}";
const KEPT: &str = "a\\*b|a\\*b|a\\*b";
const ESCAPED: &str = "a&#92;*b|a&#92;*b|a&#92;*b";

fn write(root: &Path, files: &[(&str, &str)]) {
    for (rel, body) in files {
        let p = root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, body).unwrap();
    }
}

/// Builds `files` and returns the written `output`.
fn build(files: &[(&str, &str)], output: &str) -> String {
    let t = tempfile::tempdir().unwrap();
    write(t.path(), files);
    let out = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .arg("build")
        .current_dir(t.path())
        .output()
        .unwrap();
    std::fs::read_to_string(t.path().join("_site").join(output)).unwrap_or_else(|e| {
        panic!(
            "{e}\n{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )
    })
}

fn version(v: &str) -> String {
    format!("{{\"version\":\"{v}\"}}")
}

const ELEVENTY: &str = "node_modules/@11ty/eleventy/package.json";
const NUNJUCKS: &str = "node_modules/nunjucks/package.json";

/// `a.njk` on 11ty 0.11.0 with `nunjucks` installed at `package.json` path `at`.
fn page(installed: &[(&str, &str)]) -> String {
    let eleventy = version("0.11.0");
    let packages: Vec<(&str, String)> = installed.iter().map(|(p, v)| (*p, version(v))).collect();
    let mut files = vec![("a.njk", SOURCE), (ELEVENTY, eleventy.as_str())];
    files.extend(packages.iter().map(|(p, v)| (*p, v.as_str())));
    build(&files, "a/index.html")
}

#[test]
fn a_backslash_is_kept_before_nunjucks_3_2_4() {
    for v in ["3.0.1", "3.2.1", "3.2.3"] {
        assert_eq!(page(&[(NUNJUCKS, v)]), KEPT, "{v}");
    }
}

#[test]
fn a_backslash_is_escaped_from_nunjucks_3_2_4() {
    for v in ["3.2.4", "3.3.0", "4.0.0"] {
        assert_eq!(page(&[(NUNJUCKS, v)]), ESCAPED, "{v}");
    }
    assert_eq!(page(&[]), ESCAPED, "none installed");
}

/// Node takes the `nunjucks` nearest to 11ty, not the site's own dependency.
#[test]
fn the_nunjucks_nested_in_11ty_wins() {
    let nested = "node_modules/@11ty/eleventy/node_modules/nunjucks/package.json";
    assert_eq!(page(&[(NUNJUCKS, "3.2.4"), (nested, "3.2.3")]), KEPT);
    assert_eq!(page(&[(NUNJUCKS, "3.2.3"), (nested, "3.2.4")]), ESCAPED);
}

/// The RSS plugin's feed is a Nunjucks template too.
#[test]
fn a_feed_escapes_as_the_installed_nunjucks_does() {
    let config = r#"config.add_plugin("rss", #{
    type: "atom",
    output_path: "/feed.xml",
    collection: #{ name: "posts" },
    metadata: #{ title: "a\\b", base: "https://example.com/" },
});"#;
    for (v, title) in [("3.2.3", "a\\b"), ("3.2.4", "a&#92;b")] {
        let nunjucks = version(v);
        let eleventy = version("3.0.0");
        let feed = build(
            &[
                ("brrrty.config.rhai", config),
                (
                    "post.md",
                    "---\ntags: posts\ndate: 2020-01-01\n---\nc\\\\d\n",
                ),
                (ELEVENTY, &eleventy),
                (NUNJUCKS, &nunjucks),
            ],
            "feed.xml",
        );
        assert!(
            feed.contains(&format!("<title>{title}</title>")),
            "{v}: {feed}"
        );
        let content = if v == "3.2.3" { "c\\d" } else { "c&#92;d" };
        assert!(feed.contains(content), "{v}: {feed}");
    }
}
