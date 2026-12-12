//! A JS config filter whose results follow the order of its calls: 11ty calls it page by page
//! in input path order, so Brrrty gives 11ty's pages when it renders in that order too.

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

fn build(dir: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(dir)
        .args(["build", "--input", "src"])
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

const RC: &str = "config.set_js_config(\"node\");\n";
const PKG: &str = "{\"type\":\"module\"}";

const MEMO: &str = r#"const cache = new Map();
export default function (eleventyConfig) {
  eleventyConfig.addFilter("memoTags", (tags = []) => {
    const key = [...tags].sort().join("|");
    if (cache.has(key)) return cache.get(key);
    const out = tags.filter((t) => t !== "x");
    cache.set(key, out);
    return out;
  });
  return { dir: { input: "src" } };
}
"#;

#[test]
fn a_memoizing_filter_gives_the_first_callers_order_to_every_page() {
    if !has_node() {
        return;
    }
    // 11ty renders `one` before `two`: the cached array keeps `one`'s order.
    for _ in 0..5 {
        let t = site(&[
            ("brrrty.config.rhai", RC),
            ("package.json", PKG),
            ("eleventy.config.js", MEMO),
            (
                "src/one.njk",
                "---\ntags: [b, a, x]\n---\n{{ tags | memoTags | join(\",\") }}",
            ),
            (
                "src/two.njk",
                "---\ntags: [a, x, b]\n---\n{{ tags | memoTags | join(\",\") }}",
            ),
        ]);
        let o = build(t.path());
        assert_eq!(o.status.code(), Some(0), "{}", text(&o));
        let two = fs::read_to_string(t.path().join("_site/two/index.html")).unwrap();
        assert_eq!(two.trim(), "b,a");
    }
}

#[test]
fn a_counter_called_in_a_page_and_its_layout_still_refuses() {
    if !has_node() {
        return;
    }
    let config = r#"let n = 0;
export default function (eleventyConfig) {
  eleventyConfig.addFilter("next", () => ++n);
  return { dir: { input: "src" } };
}
"#;
    let mut files = vec![
        ("brrrty.config.rhai", RC.to_string()),
        ("package.json", PKG.to_string()),
        ("eleventy.config.js", config.to_string()),
        (
            "src/_includes/l.njk",
            "{{ 'x' | next }}|{{ content | safe }}".to_string(),
        ),
    ];
    for i in 0..30 {
        files.push((
            format!("src/p{i:02}.njk").leak(),
            "---\nlayout: l.njk\n---\n{{ 'x' | next }}".to_string(),
        ));
    }
    let refs: Vec<(&str, &str)> = files.iter().map(|(a, b)| (*a, b.as_str())).collect();
    let t = site(&refs);
    let o = build(t.path());
    assert_eq!(o.status.code(), Some(1), "{}", text(&o));
    assert!(text(&o).contains("js-data-impure"), "{}", text(&o));
}
