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
    build_posts(&["a/a1", "a/a2", "b/b1", "b/b2"], before, body, args)
}

/// [`build_with`] with these posts, a day apart.
fn build_posts(posts: &[&str], before: &str, body: &str, args: &[&str]) -> Result<String, String> {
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
    let posts: Vec<(String, String)> = posts
        .iter()
        .zip(1..)
        .map(|(post, day)| {
            (
                format!("src/{post}.md"),
                format!("---\ndate: 2020-01-0{day}\n---\nx\n"),
            )
        })
        .collect();
    let data = "module.exports = { tags: \"post\" };";
    let list = "---\neleventyExcludeFromCollections: true\n---\n{% for p in collections.post %}{{ p.data.seen | join(' ') if p.data.seen }};{% endfor %}";
    for (rel, body) in [
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        ("eleventy.config.js", config.as_str()),
        ("package.json", "{\"type\":\"commonjs\"}"),
        ("src/a/a.11tydata.js", data),
        ("src/b/b.11tydata.js", data),
        ("src/c/c.11tydata.js", data),
        ("src/list.njk", list),
    ]
    .into_iter()
    .chain(posts.iter().map(|(p, b)| (p.as_str(), b.as_str())))
    {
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

/// With `b1` to `b4` in the second folder: `b2` has pages of its own folder before and after it,
/// whichever way round they run.
#[track_caller]
fn refused_in_the_middle(before: &str, body: &str) {
    if has_node() {
        let posts = ["a/a1", "a/a2", "b/b1", "b/b2", "b/b3", "b/b4"];
        let err = build_posts(&posts, before, body, &[]).expect_err("the build is refused");
        assert!(err.contains(CHANGES), "{err}");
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
        "computed functions add to this page's `seen` from",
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

/// The probe `1241r-hub`: in 11ty `b2` looks before any page has added, and finds nothing.
#[test]
fn a_page_that_reads_what_others_add_later_is_refused() {
    refused_in_the_middle(
        "",
        "if (slug === 'b2') { on('a1').seen = [data.seen ? 'had' : 'none']; return 0; }
    if (slug[0] !== 'b') return 0;
    await all.find((p) => p.fileSlug === slug).template.read();
    (on('b2').seen ??= []).push(slug);",
    );
}

/// The same through what the function returns, and a step in (`1241r-read-late`).
#[test]
fn a_page_that_returns_what_others_add_later_is_refused() {
    refused_in_the_middle(
        "",
        "if (slug === 'b2') { await null; return data.seen ? 'had' : 'none'; }
    await null; await null;
    if (slug[0] === 'b') (on('b2').seen ??= []).push(slug);",
    );
}

/// The probe `1241r-closure`: 11ty gives `b4 b4 b4 b4`.
#[test]
fn a_variable_other_pages_change_during_a_wait_is_refused() {
    refused_in_the_middle(
        "let last;",
        "if (slug[0] === 'b') { last = slug; await null; (on('a1').seen ??= []).push(last); }",
    );
}

/// The probe `1241s-first-own`: 11ty gives `none` when the second folder's data file loads first, for
/// `b1` is the first page of all then, and `had` otherwise.
#[test]
fn a_page_that_is_first_when_its_folder_loads_first_is_refused() {
    refused_in_the_middle(
        "",
        "if (slug === 'b1') return all.some((p) => p.data.seen) ? 'had' : 'none';
    if (slug !== 'list') on(slug).seen = [slug];",
    );
}

/// The same with a count (`1241s-first-count`).
#[test]
fn a_page_that_counts_what_the_other_folder_adds_is_refused() {
    refused_in_the_middle(
        "",
        "if (slug === 'b1') return all.filter((p) => p.data.seen).length > 0;
    if (slug !== 'list') on(slug).seen = [slug];",
    );
}

/// The same through a variable (`1241s-first-var`). The list's own page always comes before the
/// folders', so each folder's first page is second in one order only.
#[test]
fn a_count_that_only_one_order_changes_is_refused() {
    if has_node() {
        let posts = ["a/a1", "a/a2", "b/b1", "b/b2", "c/c1", "c/c2"];
        for first in ["a1", "b1", "c1"] {
            let body = format!("n++; if (slug === '{first}') on('a2').seen = [n === 2];");
            let err = build_posts(&posts, "let n = 0;", &body, &[]).expect_err("refused");
            assert!(err.contains(CHANGES), "{first}: {err}");
        }
    }
}

/// The probe `1241s-made-late`: 11ty lists `b1` on `a1`. The call has returned by then.
#[test]
fn a_list_added_to_after_the_call_returned_is_refused() {
    let late = |wait: &str| {
        format!(
            "if (slug === 'b1') {{ const l = on('a1').seen = []; (async () => {{ {wait}; l.push(slug); }})(); }}"
        )
    };
    refused_in_the_middle("", &late("for (let i = 0; i < 20; i++) await null"));
    refused_in_the_middle("", &late("await wait(20)"));
    refused_in_the_middle(
        "",
        &late("await require('fs').promises.readFile(__filename)"),
    );
}

/// The worker holds replies back for 50 ms at most, by a timer of its own. One that ran out during the
/// calls was taken for the site's, whose late write nothing waited for then.
#[test]
fn a_late_write_after_a_call_that_took_long_is_refused() {
    refused_in_the_middle(
        "",
        "if (slug === 'b1') {
      const l = on('a1').seen = [];
      for (const end = performance.now() + 120; performance.now() < end; );
      (async () => { await wait(300); l.push(slug); })();
    }",
    );
}

/// With three folders there are more orders than the check's two workers take: the others try the rest.
#[test]
fn a_function_that_gives_the_same_in_every_order_is_followed_with_three_folders() {
    if has_node() {
        let posts = ["a/a1", "b/b1", "b/b2", "c/c1"];
        let body = format!("if (slug[0] === 'b') {{ await null; {ADD} }}");
        assert_eq!(
            build_posts(&posts, "", &body, &[]).as_deref(),
            Ok("b1 b2;;;;")
        );
    }
}

/// A function that a call returns has the replay check go one request at a time.
#[test]
fn it_is_checked_too_where_a_call_makes_a_function() {
    if !has_node() {
        return;
    }
    let made =
        "let last; c.addGlobalData(\"eleventyComputed.f\", () => (data) => () => data.page.url);";
    let adds = format!("if (slug[0] === 'b') {{ await null; {ADD} }}");
    assert_eq!(build_with(made, &adds, &[]).as_deref(), Ok("b1 b2;;;;"));
    refused_in_the_middle(
        made,
        "if (slug[0] === 'b') { last = slug; await null; (on('a1').seen ??= []).push(last); }",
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

/// The check that makes the calls at once gets the same word on a returned list the key already
/// held (brrrty#1202).
#[test]
fn a_function_that_gives_back_the_list_its_key_holds_is_followed() {
    if has_node() {
        let list = build_with(
            "c.addGlobalData(\"a\", [\"z\"]);",
            "if (slug === 'b2') on('a2').seen = [slug, 'x']; return data.a;",
            &[],
        );
        assert_eq!(list.as_deref(), Ok(";b2 x;;;"));
    }
}

/// Each order the check starts the functions in costs a Node of its own that loads the site's data and
/// makes every call again. With pages that wait for different things the orders are made up, and most
/// show only what others do (brrrty#1268: 17 of them made a build take 2.5 times as long as 11ty's).
#[test]
fn made_up_orders_that_show_nothing_new_are_not_tried() {
    if !has_node() {
        return;
    }
    let t = tempfile::tempdir().unwrap();
    let write = |rel: &str, body: &str| {
        let p = t.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    };
    write("brrrty.config.rhai", "config.set_js_config(\"node\");\n");
    write("package.json", "{\"type\":\"commonjs\"}");
    write(
        "eleventy.config.js",
        "module.exports = (c) => {
  c.addGlobalData(\"eleventyComputed.a\", () => async (data) => {
    const all = data.collections.all;
    if (!all.length || !data.page.fileSlug.startsWith(\"b\")) return 0;
    await null;
    (all.find((p) => p.fileSlug === \"a0\").data.seen ??= []).push(data.page.fileSlug);
    return 1;
  });
  return { dir: { input: \"src\" } };
};
",
    );
    for layout in ["home", "page", "post"] {
        let body = "---\nlayout: base.njk\n---\n{{ content | safe }}{{ seen | join(' ') if seen }}";
        write(&format!("src/_includes/{layout}.njk"), body);
    }
    write("src/_includes/base.njk", "{{ content | safe }}");
    write(
        "src/src.11tydata.js",
        "module.exports = { layout: \"home.njk\" };",
    );
    for folder in ["archive", "blog"] {
        let data = "module.exports = { layout: \"post.njk\" };";
        write(&format!("src/{folder}/{folder}.11tydata.js"), data);
    }
    let dated = "---\ndate: 2020-01-01\n---\nx\n";
    for i in 0..3 {
        write(&format!("src/archive/a{i}.md"), dated);
        write(&format!("src/blog/b{i}.md"), dated);
        write(&format!("src/k{i}.md"), dated);
        write(&format!("src/m{i}.md"), "x\n");
        write(&format!("src/n{i}.njk"), "x\n");
    }
    let page = "---\ndate: 2020-01-01\nlayout: page.njk\n---\nx\n";
    write("src/p.md", page);
    let out = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .arg("build")
        .env_remove("BRRRTY_NODE")
        .env("BRRRTY_JS_TRACE", "1")
        .output()
        .expect("run brrrty");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{err}");
    let orders = "note: the order check starts the computed functions in ";
    let orders = err
        .lines()
        .filter_map(|l| l.strip_prefix(orders))
        .next_back();
    assert_eq!(orders, Some("9 orders"), "{err}");
    let a0 = fs::read_to_string(t.path().join("_site/archive/a0/index.html")).unwrap();
    assert_eq!(a0, "<p>x</p>\nb0 b1 b2");
}
