//! A layout's function that reads another page's `templateContent` is called once, as 11ty calls it
//! (brrrty#1454). The expected page is real 11ty 3.1.8's (probe `1444r3-layout-only`:
//! https://github.com/brrrty/corpus/actions/runs/52620403943).

use std::fs;
use std::process::Command;

/// Builds `b`, whose layout gives `other`'s one page to `countread`, and gives what `b` shows.
/// `None` without Node.
fn build(read: &str) -> Option<String> {
    if Command::new("node").arg("--version").output().is_err() {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node");
        eprintln!("skipped: no node on PATH");
        return None;
    }
    let t = tempfile::tempdir().unwrap();
    let config = format!(
        "module.exports = function (c) {{
  let n = 0;
  c.addFilter(\"countread\", (p) => {{ const m = ++n; return {read} + m; }});
  return {{ dir: {{ input: \"src\" }} }};
}};
"
    );
    let files = [
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        ("package.json", "{\"type\":\"commonjs\"}"),
        ("eleventy.config.js", &config),
        (
            "src/_includes/l.njk",
            "<{{ collections.other[0] | countread }}>{{ content | safe }}",
        ),
        ("src/b.njk", "---\nlayout: l.njk\n---\nb"),
        ("src/o.njk", "---\ntags: other\n---\no"),
    ];
    for (rel, body) in files {
        let p = t.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }
    let out = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .arg("build")
        .env_remove("BRRRTY_NODE")
        .output()
        .expect("run brrrty");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let page = fs::read_to_string(t.path().join("_site/b/index.html")).unwrap();
    Some(page.trim().to_string())
}

#[test]
fn a_layout_function_that_reads_another_page_is_called_once() {
    for read in ["p.templateContent", "p.content"] {
        for _ in 0..5 {
            let Some(page) = build(read) else { return };
            assert_eq!(page, "<o1>b", "{read}");
        }
    }
}
