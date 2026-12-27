//! Computed functions that write onto the data of other pages where the order 11ty adds the pages
//! in isn't known (brrrty#1166). What is followed is in the fixture `js-computed-writes-unordered`,
//! built with real 11ty 3.1.8; these are the cases around it.

use std::fs;
use std::process::Command;

fn has_node() -> bool {
    let ok = Command::new("node").arg("--version").output().is_ok();
    if !ok {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node");
        eprintln!("skipped: no node on PATH");
    }
    ok
}

/// Posts `a1` and `a2` in one folder and `b1` and `b2` in another, each folder with its own
/// JavaScript data file, so which come first changes from build to build. `body` is what the
/// computed function does with the page's `slug` and `on(slug)`, the data of a page. Gives the page
/// that lists each post's `seen`, or what the build printed when it failed.
fn build_with(before: &str, body: &str, args: &[&str]) -> Result<String, String> {
    let t = tempfile::tempdir().unwrap();
    let config = format!(
        "module.exports = (c) => {{
  const wait = (ms) => new Promise((r) => setTimeout(r, ms));
  {before}
  c.addGlobalData(\"eleventyComputed.a\", () => async (data) => {{
    const all = data.collections.all;
    if (!all.length) return 0;
    const slug = data.page.fileSlug;
    const on = (s) => all.find((p) => p.fileSlug === s).data;
    {body}
    return 1;
  }});
  return {{ dir: {{ input: \"src\" }} }};
}};
"
    );
    let post = |n: usize| format!("---\ndate: 2020-01-0{n}\n---\nx\n");
    let data = "module.exports = { tags: \"post\" };";
    let list = "---\neleventyExcludeFromCollections: true\n---\n{% for p in collections.post %}{{ p.data.seen | join(' ') if p.data.seen }};{% endfor %}";
    for (rel, body) in [
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        ("eleventy.config.js", config.as_str()),
        ("package.json", "{\"type\":\"commonjs\"}"),
        ("src/a/a.11tydata.js", data),
        ("src/b/b.11tydata.js", data),
        ("src/a/a1.md", &post(1)),
        ("src/a/a2.md", &post(2)),
        ("src/b/b1.md", &post(3)),
        ("src/b/b2.md", &post(4)),
        ("src/list.njk", list),
    ] {
        let p = t.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }
    let out = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .arg("build")
        .args(args)
        .env_remove("BRRRTY_NODE")
        .output()
        .expect("run brrrty");
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr)
            .split_whitespace()
            .filter(|w| *w != "│")
            .collect::<Vec<_>>()
            .join(" "));
    }
    Ok(fs::read_to_string(t.path().join("_site/list/index.html")).unwrap())
}

#[track_caller]
fn built(body: &str, list: &str) {
    if has_node() {
        assert_eq!(build_with("", body, &[]).as_deref(), Ok(list));
    }
}

#[track_caller]
fn refused(before: &str, body: &str, why: &str) {
    if has_node() {
        let err = build_with(before, body, &[]).expect_err("the build is refused");
        assert!(err.contains(why), "{err}");
    }
}

const ADD: &str = "(on('a1').seen ??= []).push(slug);";
const CHANGES: &str = "changes the data it is given";

#[test]
fn pages_of_one_folder_add_in_their_own_order() {
    built(&format!("if (slug[0] === 'b') {ADD}"), "b1 b2;;;;");
}

/// The one that waits longer adds after the other, whichever 11ty starts first.
#[test]
fn a_page_that_adds_after_more_steps_comes_later() {
    built(
        &format!("if (slug === 'a1') {{ await null; await null; {ADD} }} if (slug === 'b1') {ADD}"),
        "b1 a1;;;;",
    );
}

/// The probes `1166u-clash-slow-archive` and `1166u-clash-slow-blog`: 11ty's list follows which data
/// file loads first.
#[test]
fn two_folders_that_add_at_the_same_step_are_refused() {
    let body = format!("await null; if (slug[1] === '1') {ADD}");
    refused(
        "",
        &body,
        "a/a1.md: computed functions add to this page's `seen` from",
    );
    // The page that lists it isn't written either.
    refused(
        "",
        &body,
        "in an order 11ty changes from build to build on this site",
    );
}

/// It adds to the list it made itself, with no write Brrrty can see, after the other page did.
#[test]
fn a_page_that_adds_to_its_own_list_after_a_wait_is_refused() {
    refused(
        "",
        "if (slug === 'b1') { const l = on('a1').seen = []; await null; await null; l.push(slug); } if (slug === 'b2') { await null; (on('a1').seen ??= []).push(slug); }",
        CHANGES,
    );
}

#[test]
fn a_timer_is_fine_where_one_page_adds() {
    built(
        &format!("if (slug === 'b1') {{ await wait(5); {ADD} }}"),
        "b1;;;;",
    );
}

#[test]
fn a_timer_before_one_of_two_pages_add_is_refused() {
    refused(
        "",
        &format!("if (slug === 'b1') {{ await wait(5); {ADD} }} if (slug === 'b2') {ADD}"),
        "computed functions add to this page's `seen` from",
    );
}

#[test]
fn a_value_one_page_sets_is_followed() {
    built(
        "if (slug === 'b2') on('a2').seen = [slug, 'x'];",
        ";b2 x;;;",
    );
}

#[test]
fn a_value_two_pages_set_is_refused() {
    refused("", "if (slug[0] === 'b') on('a2').seen = [slug];", CHANGES);
}

/// What it adds follows what others added before.
#[test]
fn a_page_that_adds_what_it_finds_is_refused() {
    refused(
        "",
        "const l = (on('a1').seen ??= []); l.push(slug + l.length);",
        CHANGES,
    );
}

#[test]
fn a_count_kept_between_the_calls_is_refused() {
    refused(
        "let n = 0;",
        "n++; if (slug === 'b2') on('a1').seen = [n];",
        CHANGES,
    );
}

/// 11ty runs both pages up to the wait first, so the second write is all that stays.
#[test]
fn a_list_read_before_a_wait_and_written_after_is_refused() {
    refused(
        "",
        "if (slug[0] === 'b') { const l = on('a1').seen ?? []; await null; on('a1').seen = [...l, slug]; }",
        CHANGES,
    );
}

/// The other page adds between its two reads, which find the same here.
#[test]
fn a_page_others_come_in_the_middle_of_is_refused() {
    refused(
        "",
        "if (slug === 'a1') { const n = () => on('a2').seen?.length ?? 0; (on('a2').seen ??= []); const m = n(); await null; await null; on('a1').seen = [n() - m]; } if (slug === 'b1') { await null; (on('a2').seen ??= []).push(slug); }",
        CHANGES,
    );
}

/// The list it keeps changes with no write Brrrty can see.
#[test]
fn a_list_a_function_keeps_and_adds_to_later_is_refused() {
    refused(
        "const kept = [];",
        "if (slug === 'a1') on('a1').seen = kept; kept.push('x');",
        CHANGES,
    );
}

/// Only the order check tells whether a call depends on the ones before it.
#[test]
fn without_the_order_check_nothing_is_followed() {
    if !has_node() {
        return;
    }
    let one = format!("if (slug === 'b1') {ADD}");
    assert_eq!(build_with("", &one, &[]).as_deref(), Ok("b1;;;;"));
    let err = build_with("", &one, &["--no-order-check"]).expect_err("the build is refused");
    assert!(err.contains(CHANGES), "{err}");
}
