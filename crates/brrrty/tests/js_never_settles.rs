//! A promise that nothing can settle any more ends the build with an error, not a wait for ever.
//! 11ty's Node exits there; Brrrty's stays up for the next request.

use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn has_node() -> bool {
    let has = Command::new("node")
        .arg("-v")
        .output()
        .is_ok_and(|o| o.status.success());
    if !has {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node");
        eprintln!("skipped: no Node on PATH");
    }
    has
}

/// Build a site, and give up on one that hasn't ended in 90 s. Its success, and what it said.
fn build(config: &str, files: &[(&str, &str)]) -> (tempfile::TempDir, bool, String) {
    let t = tempfile::tempdir().unwrap();
    for (rel, body) in [
        ("package.json", "{\"type\":\"module\"}\n"),
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        ("eleventy.config.js", config),
    ]
    .iter()
    .chain(files)
    {
        fs::write(t.path().join(rel), body).unwrap();
    }
    let said = t.path().join("said.log");
    let out = fs::File::create(&said).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .arg("build")
        .env_remove("BRRRTY_NODE")
        .stdout(Stdio::from(out.try_clone().unwrap()))
        .stderr(Stdio::from(out))
        .spawn()
        .unwrap();
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if start.elapsed() > Duration::from_secs(90) {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("the build never ended:\n{}", read(&said));
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let said = read(&said);
    (t, status.success(), said)
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_default()
}

const NEVER: &str = "a function returned a promise that never settles";

#[test]
fn a_filter_whose_promise_never_settles_is_refused() {
    if !has_node() {
        return;
    }
    let (t, ok, said) = build(
        "export default (c) => c.addAsyncFilter('never', () => new Promise(() => {}));\n",
        &[
            ("a.njk", "{{ 'a' | never }}\n"),
            ("b.njk", "{{ 'b' | never }}\n"),
            ("fine.njk", "fine\n"),
        ],
    );
    assert!(!ok, "{said}");
    assert!(said.contains(NEVER), "{said}");
    assert!(said.contains("a.njk") && said.contains("b.njk"), "{said}");
    assert_eq!(read(&t.path().join("_site/fine/index.html")), "fine\n");
}

#[test]
fn a_custom_extension_render_that_never_settles_is_refused() {
    if !has_node() {
        return;
    }
    let (_t, ok, said) = build(
        "export default (c) => {\n\
         \x20 c.addTemplateFormats('page');\n\
         \x20 c.addExtension('page', { compile: (src) => () => new Promise(() => {}) });\n\
         };\n",
        &[("a.page", "a\n"), ("b.page", "b\n")],
    );
    assert!(!ok, "{said}");
    assert!(said.contains(NEVER), "{said}");
}

/// Finding out that a promise never settles takes seconds: once, not for every page, nor again in
/// the order check.
#[test]
fn many_pages_whose_filter_never_settles_are_refused_as_fast_as_one() {
    if !has_node() {
        return;
    }
    let pages: Vec<(String, String)> = (0..40)
        .map(|i| (format!("p{i}.njk"), format!("{{{{ 'p{i}' | never }}}}\n")))
        .collect();
    let files: Vec<(&str, &str)> = pages.iter().map(|(p, b)| (&**p, &**b)).collect();
    let (_t, ok, said) = build(
        "export default (c) => c.addAsyncFilter('never', () => new Promise(() => {}));\n",
        &files,
    );
    assert!(!ok, "{said}");
    assert!(said.contains(NEVER), "{said}");
}

/// A timer the site let go of still settles its promise: Brrrty's worker stays up for it. The order
/// check, which runs the calls one after another, gives each of them as long.
#[test]
fn a_promise_an_unreferenced_timer_settles_is_waited_for() {
    if !has_node() {
        return;
    }
    let (t, ok, said) = build(
        "export default (c) => c.addAsyncFilter('late', (v) =>\n\
         \x20 new Promise((done) => setTimeout(() => done(v), 12_000).unref()));\n",
        &[
            ("a.njk", "{{ 'late' | late }}\n"),
            ("b.njk", "{{ 'later' | late }}\n"),
        ],
    );
    assert!(ok, "{said}");
    assert_eq!(read(&t.path().join("_site/a/index.html")), "late\n");
    assert_eq!(read(&t.path().join("_site/b/index.html")), "later\n");
}

/// The order check makes the computed functions that 11ty starts at once in one request, where each
/// has a reply of its own: one the first run gave up on has one too.
#[test]
fn a_computed_function_that_never_settles_among_others_is_the_only_error() {
    if !has_node() {
        return;
    }
    let post = "---\ntags: post\n---\n{{ a }}\n";
    let (t, ok, said) = build(
        "export default (c) => c.addGlobalData('eleventyComputed.a', () => async (data) => {\n\
         \x20 if (!data.collections.all.length) return '';\n\
         \x20 const s = data.page.fileSlug;\n\
         \x20 if (s === 'stuck') await new Promise(() => {});\n\
         \x20 await null;\n\
         \x20 return s;\n\
         });\n",
        &[("a.md", post), ("b.md", post), ("stuck.md", post)],
    );
    assert!(!ok, "{said}");
    assert!(said.contains(NEVER), "{said}");
    assert!(said.contains("1 error, 0 warnings"), "{said}");
    assert_eq!(
        read(&t.path().join("_site/a/index.html")),
        "<p>a</p>\n",
        "{said}"
    );
}
