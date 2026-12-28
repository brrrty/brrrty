//! A computed function that keeps something in a variable of its own across a wait (brrrty#1246).
//! 11ty starts every page's function at once, so all of them have run up to the wait before any
//! goes on. The expected pages are real 11ty 3.1.8's (probes `1246-two`, `1246-one`, `1246-mixed`:
//! https://github.com/brrrty/corpus/actions/runs/52400736551). Brrrty may refuse the build, but
//! never writes anything else.

use std::fs;
use std::process::Command;

const POSTS: [&str; 4] = ["a/a1", "a/a2", "b/b1", "b/b2"];
const DATA: &str = "module.exports = { tags: \"post\" };";
/// A data file in each folder, so the order 11ty adds the pages in changes from build to build.
const TWO: &[&str] = &["src/a/a.11tydata.js", "src/b/b.11tydata.js"];
/// One data file for all the pages, so the order is known.
const ONE: &[&str] = &["src/src.11tydata.js"];

/// Builds the posts, each showing the `a` that `body` computes, and gives what each shows in the
/// order of [`POSTS`], or what the build printed when it failed. `None` without Node.
fn build(data_files: &[&str], body: &str) -> Option<Result<[String; 4], String>> {
    build_after(data_files, "", body)
}

/// [`build`] with `before` in the config, ahead of the function.
fn build_after(
    data_files: &[&str],
    before: &str,
    body: &str,
) -> Option<Result<[String; 4], String>> {
    if Command::new("node").arg("--version").output().is_err() {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node");
        eprintln!("skipped: no node on PATH");
        return None;
    }
    let t = tempfile::tempdir().unwrap();
    let config = format!(
        "module.exports = (c) => {{
  let last;
  {before}
  c.addGlobalData(\"eleventyComputed.a\", () => async (data) => {{
    if (!data.collections.all.length) return \"\";
    {body}
  }});
  return {{ dir: {{ input: \"src\" }} }};
}};
"
    );
    let mut files = vec![
        (
            "brrrty.config.rhai".to_string(),
            "config.set_js_config(\"node\");\n".to_string(),
        ),
        ("eleventy.config.js".to_string(), config),
        (
            "package.json".to_string(),
            "{\"type\":\"commonjs\"}".to_string(),
        ),
    ];
    files.extend(data_files.iter().map(|f| (f.to_string(), DATA.to_string())));
    files.extend(POSTS.iter().zip(1..).map(|(p, day)| {
        (
            format!("src/{p}.md"),
            format!("---\ndate: 2020-01-0{day}\n---\n{{{{ a }}}}\n"),
        )
    }));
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
    if !out.status.success() {
        return Some(Err(String::from_utf8_lossy(&out.stderr)
            .split_whitespace()
            .filter(|w| *w != "│")
            .collect::<Vec<_>>()
            .join(" ")));
    }
    Some(Ok(POSTS.map(|p| {
        let page = fs::read_to_string(t.path().join(format!("_site/{p}/index.html"))).unwrap();
        page.trim()
            .trim_start_matches("<p>")
            .trim_end_matches("</p>")
            .to_string()
    })))
}

/// The build writes `eleventy`'s pages, or is refused for the order of the calls.
#[track_caller]
fn as_11ty_or_refused(data_files: &[&str], body: &str, eleventy: [&str; 4]) {
    match build(data_files, body) {
        Some(Ok(pages)) => assert_eq!(pages, eleventy),
        Some(Err(err)) => assert!(err.contains("run in another order"), "{err}"),
        None => {}
    }
}

const KEEPS: &str = "last = data.page.fileSlug;
    await null;
    return last;";

#[test]
fn a_variable_kept_across_a_wait_with_two_data_files() {
    as_11ty_or_refused(TWO, KEEPS, ["b2"; 4]);
}

#[test]
fn a_variable_kept_across_a_wait_with_one_data_file() {
    as_11ty_or_refused(ONE, KEEPS, ["b2"; 4]);
}

/// Only one page waits, and reads what the others left.
#[test]
fn a_variable_read_after_a_timer_by_one_page() {
    let body = "const s = data.page.fileSlug;
    if (s === \"a1\") { await new Promise((r) => setTimeout(r, 5)); return last; }
    last = s;
    return s;";
    for data_files in [TWO, ONE] {
        as_11ty_or_refused(data_files, body, ["b2", "a2", "b1", "b2"]);
    }
}

/// What waits and keeps nothing is built.
#[test]
fn a_function_that_waits_and_keeps_nothing_is_built() {
    let body = "const s = data.page.fileSlug;
    await new Promise((r) => setTimeout(r, 1));
    return s;";
    for data_files in [TWO, ONE] {
        if let Some(built) = build(data_files, body) {
            assert_eq!(built, Ok(["a1", "a2", "b1", "b2"].map(String::from)));
        }
    }
}

/// The build that runs the pages one at a time, after the first found the difference, has to try
/// every order too: whichever folder's page is named, it comes last in one of them only.
#[test]
fn a_difference_that_only_one_order_shows_is_refused() {
    for last in ["a2", "b2"] {
        let body = format!(
            "const s = data.page.fileSlug;
    last = s;
    await null;
    return last === \"{last}\" && s !== last ? \"x\" : s;"
        );
        if let Some(built) = build(TWO, &body) {
            let err = built.expect_err("the build is refused");
            assert!(err.contains("run in another order"), "{last}: {err}");
        }
    }
}

/// A page's later key reads its earlier one: 11ty starts the pages at once, not a page's keys.
#[test]
fn a_later_key_that_reads_an_earlier_one_across_a_wait_is_built() {
    let before = "c.addGlobalData(\"eleventyComputed.first\", () => async (data) => {
    if (!data.collections.all.length) return \"\";
    await null;
    return data.page.fileSlug;
  });";
    let body = "await null;
    return data.first + \"!\";";
    for data_files in [TWO, ONE] {
        if let Some(built) = build_after(data_files, before, body) {
            assert_eq!(built, Ok(["a1!", "a2!", "b1!", "b2!"].map(String::from)));
        }
    }
}
