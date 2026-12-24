//! A config filter that is a short pure function is called once per distinct input, not once per
//! use: a layout that runs `url` on every link of every page made one Node round trip each. A
//! filter that keeps state is still called every time, in order.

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

fn site(config: &str, pages: &[(String, String)]) -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    let mut files = vec![
        ("eleventy.config.js".to_string(), config.to_string()),
        (
            "package.json".to_string(),
            r#"{"type":"module"}"#.to_string(),
        ),
        (
            "brrrty.config.rhai".to_string(),
            "config.set_js_config(\"node\");\n".to_string(),
        ),
    ];
    files.extend_from_slice(pages);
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
        .args(["build"])
        .env("BRRRTY_JS_TRACE", "1")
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

/// The calls the trace counts for function `#n`.
fn calls_of(out: &str, n: u32) -> u64 {
    let head = format!("function #{n}: ");
    out.lines()
        .filter_map(|l| l.split(&head).nth(1))
        .filter_map(|rest| rest.split(" calls").next()?.parse().ok())
        .max()
        .unwrap_or_else(|| panic!("no calls of function #{n} in the trace:\n{out}"))
}

const URL: &str = r#"export default function (eleventyConfig) {
  eleventyConfig.addFilter("lnk", (u) => (!u ? "/" : typeof u !== "string" ? u : /^(https?:)?\/\//.test(u) ? u : u.startsWith("/") ? u : "/" + u));
  return { dir: { input: "src" } };
}
"#;

fn many_pages(pages: usize, body: &str) -> Vec<(String, String)> {
    (0..pages)
        .map(|i| (format!("src/p{i}.njk"), body.replace("{i}", &i.to_string())))
        .collect()
}

#[test]
fn a_pure_filter_is_called_once_per_distinct_input() {
    if !has_node() {
        return;
    }
    let body =
        "{{ \"a\" | lnk }}{{ \"/b/\" | lnk }}{{ \"https://x.test/\" | lnk }}{{ \"a\" | lnk }}p{i}";
    let t = site(URL, &many_pages(120, body));
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    let page = fs::read_to_string(t.path().join("_site/p7/index.html")).unwrap();
    assert_eq!(page.trim(), "/a/b/https://x.test//ap7");
    // 120 pages x 4 uses = 480 calls of 3 inputs.
    let calls = calls_of(&text(&o), 0);
    assert!(calls < 40, "{calls} calls of a pure filter\n{}", text(&o));
}

const COUNTER: &str = r#"let count = 0;
export default function (eleventyConfig) {
  eleventyConfig.addFilter("tick", (u) => { count++; return u; });
  eleventyConfig.addFilter("total", (u) => u + count);
  return { dir: { input: "src" } };
}
"#;

#[test]
fn a_filter_that_keeps_state_runs_once_per_call() {
    if !has_node() {
        return;
    }
    let mut pages = many_pages(6, "{{ \"a\" | tick }}{{ \"a\" | tick }}");
    pages.push(("src/zz.njk".into(), "n={{ \"\" | total }}".into()));
    let t = site(COUNTER, &pages);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    let zz = fs::read_to_string(t.path().join("_site/zz/index.html")).unwrap();
    assert_eq!(zz.trim(), "n=12", "{}", text(&o));
    assert_eq!(calls_of(&text(&o), 0), 12, "{}", text(&o));
}

const TAGS: &str = r#"let count = 0;
export default function (eleventyConfig) {
  eleventyConfig.addFilter("displayTags", (tags) => { if (!Array.isArray(tags)) return []; return [...new Set(tags)].filter((t) => t !== "post"); });
  eleventyConfig.addFilter("tickTags", (tags) => { count++; return tags.map((t) => t + count); });
  return { dir: { input: "src" } };
}
"#;

#[test]
fn a_pure_filter_given_an_array_is_called_once_per_distinct_input() {
    if !has_node() {
        return;
    }
    let body = "{% for n in range(0, 5) %}{{ [\"post\", \"a\", \"a\"] | displayTags | join(\",\") }};{% endfor %}p{i}";
    let t = site(TAGS, &many_pages(60, body));
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    let page = fs::read_to_string(t.path().join("_site/p7/index.html")).unwrap();
    assert_eq!(page.trim(), "a;a;a;a;a;p7");
    let calls = calls_of(&text(&o), 0);
    assert!(calls < 10, "{calls} calls of a pure filter\n{}", text(&o));
}

#[test]
fn a_filter_that_keeps_state_given_an_array_runs_once_per_call() {
    if !has_node() {
        return;
    }
    let body = "{{ [\"a\"] | tickTags | join(\",\") }}";
    let t = site(TAGS, &many_pages(6, body));
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    let page = fs::read_to_string(t.path().join("_site/p5/index.html")).unwrap();
    assert_eq!(page.trim(), "a6", "{}", text(&o));
    assert_eq!(calls_of(&text(&o), 1), 6, "{}", text(&o));
}

/// A filter that counts on its own name keeps state: each use is a call (#988).
#[test]
fn a_filter_that_keeps_state_on_itself_runs_once_per_call() {
    if !has_node() {
        return;
    }
    let config = r#"export default function (eleventyConfig) {
  eleventyConfig.addFilter("n", function count(v) { count.n = (count.n || 0) + 1; return v + count.n; });
  return { dir: { input: "src" } };
}
"#;
    let pages: Vec<(String, String)> = ["a", "b", "c"]
        .iter()
        .map(|p| (format!("src/{p}.njk"), format!("{p}{{{{ \"k\" | n }}}}")))
        .collect();
    let t = site(config, &pages);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    for (page, want) in [("a", "ak1"), ("b", "bk2"), ("c", "ck3")] {
        let got = fs::read_to_string(t.path().join(format!("_site/{page}/index.html"))).unwrap();
        assert_eq!(got.trim(), want, "{}", text(&o));
    }
}
