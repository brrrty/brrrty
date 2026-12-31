//! A computed function that keeps something in a variable of its own across a wait (brrrty#1246),
//! or for a page's next key (brrrty#1363). 11ty starts every page's function at once, so all of
//! them have run up to the wait, or through their first key, before any goes on. The expected pages are real 11ty 3.1.8's (probes `1246-two`, `1246-one`, `1246-mixed`:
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
    let config = format!(
        "{before}
  c.addGlobalData(\"eleventyComputed.a\", () => async (data) => {{
    if (!data.collections.all.length) return \"\";
    {body}
  }});"
    );
    build_config(data_files, &config, "{{ a }}")
}

/// [`build`] with `keys` in the config, where `last` is a variable of its own, and `post` as what
/// each post has in it.
fn build_config(
    data_files: &[&str],
    keys: &str,
    post: &str,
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
  {keys}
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
            format!("---\ndate: 2020-01-0{day}\n---\n{post}\n"),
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

/// With three folders, two orders end with two of them: the third has to be tried as well, which
/// costs no more loads of the data (brrrty#1371; 11ty 3.1.8 does start the middle folder last,
/// probe `1350b-three-any`: https://github.com/brrrty/corpus/actions/runs/52426144440).
#[test]
fn a_difference_that_only_the_third_folder_shows_is_refused() {
    for last in ["p00-0", "p01-0", "p02-0"] {
        let body = format!(
            "const s = data.page.fileSlug;
    globalThis.last = s;
    await null;
    return globalThis.last === \"{last}\" && s !== globalThis.last ? \"x\" : s;"
        );
        if let Some((written, err, loads)) = build_folders(3, 1, true, &body) {
            assert_eq!(written, [], "{last}: {err}");
            assert!(err.contains("run in another order"), "{last}: {err}");
            // What is found so is looked at once more with the data loaded afresh.
            assert!(loads <= 8, "{last}: loaded {loads} times");
        }
    }
}

/// With more folders the pages share out the further orders, and each folder still comes last in
/// one.
#[test]
fn a_difference_that_only_one_of_five_folders_shows_is_refused() {
    for last in 0..5 {
        let body = format!(
            "const s = data.page.fileSlug;
    globalThis.last = s;
    await null;
    return globalThis.last === \"p{last:02}-0\" && s !== globalThis.last ? \"x\" : s;"
        );
        if let Some((written, err, _)) = build_folders(5, 1, true, &body) {
            assert_eq!(written, [], "{last}: {err}");
            assert!(err.contains("run in another order"), "{last}: {err}");
        }
    }
}

/// The build and its two replays call the function once for each page. However many folders there
/// are, the further orders together add no more than once more for each, and one for each order: a
/// call may take long.
#[test]
fn further_orders_call_the_function_about_once_more_for_each_page() {
    let logs = tempfile::tempdir().unwrap();
    let log = logs.path().join("calls");
    let body = format!(
        "const s = data.page.fileSlug;
    require(\"fs\").appendFileSync({:?}, \"x\");
    await null;
    return s;",
        log.to_str().unwrap()
    );
    if let Some((written, err, _)) = build_folders(20, 4, true, &body) {
        assert_eq!(written.len(), 80, "{err}");
        let calls = fs::read_to_string(&log).unwrap().len();
        assert!(calls > 3 * 80, "no further order: {calls} calls");
        assert!(calls <= 4 * 80 + 20, "{calls} calls");
    }
}

/// A function that changes what it is given each time it is called gives another result the next
/// time in the same Node: a fresh one, as 11ty's is, has to say so before the build is refused.
#[test]
fn a_function_that_waits_and_changes_its_own_data_is_built() {
    let body = "data.seen = (data.seen || \"\") + \"!\";
    const s = data.page.fileSlug + data.seen;
    await null;
    return s;";
    if let Some((written, err, _)) = build_folders(3, 1, true, body) {
        let shown: Vec<&str> = written.iter().map(|(_, shown)| &**shown).collect();
        assert_eq!(shown, ["p00-0!", "p01-0!", "p02-0!"], "{err}");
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

/// The posts written with what they show, what the build printed, and how often the data loaded.
type Folders = (Vec<(String, String)>, String, usize);

/// Builds a site with one global data file, which notes each time it is loaded, and `folders`
/// folders with a data file and `pages` posts each, showing the `a` that `body` computes. Gives the
/// posts written with what they show, what the build printed, and how often the data was loaded.
fn build_folders(folders: usize, pages: usize, own_data: bool, body: &str) -> Option<Folders> {
    build_folders_with(&[], folders, pages, own_data, body, "{{ a }}")
}

/// [`build_folders`] with `env` set, and `post` as what each post has in it.
fn build_folders_with(
    env: &[(&str, &str)],
    folders: usize,
    pages: usize,
    own_data: bool,
    body: &str,
    post_body: &str,
) -> Option<Folders> {
    if Command::new("node").arg("--version").output().is_err() {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node");
        eprintln!("skipped: no node on PATH");
        return None;
    }
    let t = tempfile::tempdir().unwrap();
    let logs = tempfile::tempdir().unwrap();
    let log = logs.path().join("loads");
    let write = |rel: &str, text: &str| {
        let p = t.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    };
    write("brrrty.config.rhai", "config.set_js_config(\"node\");\n");
    write("package.json", "{\"type\":\"commonjs\"}");
    write(
        "eleventy.config.js",
        &format!(
            "module.exports = (c) => {{
  c.addGlobalData(\"eleventyComputed.a\", () => async (data) => {{
    if (!data.collections.all.length) return \"\";
    {body}
  }});
  return {{ dir: {{ input: \"src\" }} }};
}};
"
        ),
    );
    write(
        "src/_data/site.js",
        &format!(
            "require(\"fs\").appendFileSync({:?}, \"x\"); module.exports = {{}};",
            log.to_str().unwrap()
        ),
    );
    if !own_data {
        write("src/src.11tydata.js", DATA);
    }
    let mut posts = Vec::new();
    for f in 0..folders {
        if own_data {
            write(&format!("src/f{f:02}/f{f:02}.11tydata.js"), DATA);
        }
        for p in 0..pages {
            let post = format!("f{f:02}/p{f:02}-{p}");
            let day = f * pages + p + 1;
            write(
                &format!("src/{post}.md"),
                &format!(
                    "---\ndate: 2020-{:02}-{:02}\n---\n{post_body}\n",
                    day / 28 + 1,
                    day % 28 + 1
                ),
            );
            posts.push(post);
        }
    }
    let out = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .arg("build")
        .env_remove("BRRRTY_NODE")
        .envs(env.iter().copied())
        .output()
        .expect("run brrrty");
    let written = posts.into_iter().filter_map(|p| {
        let html = fs::read_to_string(t.path().join(format!("_site/{p}/index.html"))).ok()?;
        let shown = html.trim().trim_start_matches("<p>");
        Some((p, shown.trim_end_matches("</p>").to_string()))
    });
    let err = String::from_utf8_lossy(&out.stderr)
        .split_whitespace()
        .filter(|w| *w != "│")
        .collect::<Vec<_>>()
        .join(" ");
    let loads = fs::read_to_string(&log).map_or(0, |l| l.len());
    Some((written.collect(), err, loads))
}

/// A page that writes onto another after its wait is refused by itself: the check has nothing to
/// say about a call the build refused, and the other pages are written.
#[test]
fn one_page_that_writes_after_a_wait_is_refused_alone() {
    let body = "const s = data.page.fileSlug; await null;
    if (s === \"p01-0\") {
      const o = data.collections.post.find((p) => p.fileSlug === \"p00-0\");
      o.data.mark = s;
    }
    return s;";
    if let Some((written, err, _)) = build_folders(2, 2, false, body) {
        let names: Vec<&str> = written.iter().map(|(_, shown)| &**shown).collect();
        assert_eq!(names, ["p00-0", "p00-1", "p01-1"], "{err}");
        assert!(err.contains("can't be followed: a computed"), "{err}");
        assert!(!err.contains("js-data-impure"), "{err}");
    }
}

/// Every page writes after its wait: each is refused for that, with no other error.
#[test]
fn pages_that_all_write_after_a_wait_get_no_other_error() {
    let body = "const s = data.page.fileSlug; await null;
    data.collections.post[0].data.mark = s;
    return s;";
    if let Some((written, err, _)) = build_folders(2, 2, false, body) {
        assert_eq!(written, [], "{err}");
        assert!(err.contains("can't be followed: a computed"), "{err}");
        assert!(!err.contains("a different result"), "{err}");
    }
}

/// With more folders than there are orders to try, what only waits is still built (11ty 3.1.8 gives
/// the same: https://github.com/brrrty/corpus/actions/runs/52417318813, `1350-dirs18`).
#[test]
fn a_function_that_waits_is_built_with_many_data_files() {
    let body = "const s = data.page.fileSlug; await null;
    return s + \" \" + data.collections.post.length;";
    if let Some((written, err, _)) = build_folders(18, 1, true, body) {
        assert_eq!(written.len(), 18, "{err}");
        for (i, (_, shown)) in written.iter().enumerate() {
            assert_eq!(*shown, format!("p{i:02}-0 18"));
        }
    }
}

/// The site's data is loaded by the build and its two replays, however many orders 11ty has.
#[test]
fn a_function_that_waits_costs_no_more_loads_of_the_data() {
    let body = "const s = data.page.fileSlug; await null; return s;";
    if let Some((written, err, loads)) = build_folders(4, 1, true, body) {
        assert_eq!(written.len(), 4, "{err}");
        assert!((1..=3).contains(&loads), "loaded {loads} times");
    }
}

/// What a function leaves running can't matter where none writes onto other pages.
#[test]
fn a_function_that_waits_and_leaves_a_socket_open_is_built() {
    let body = "const s = data.page.fileSlug; await null;
    require(\"net\").createServer().listen(0, \"127.0.0.1\");
    return s;";
    if let Some((written, err, _)) = build_folders(2, 1, false, body) {
        assert_eq!(written.len(), 2, "{err}");
    }
}

/// The calls start at once, but no message holds all their results, which for a site's list of its
/// posts on every page may be more than fits in memory (jocile/digitalgarden). Each of the 20 pages
/// here gives 20 kB of its own.
#[test]
fn results_of_calls_made_at_once_come_one_by_one() {
    let body = "const s = data.page.fileSlug; await null;
    return { s, text: s.padEnd(20000, s) };";
    let env = [("BRRRTY_JS_TRACE", "1")];
    for own_data in [true, false] {
        let Some((written, err, _)) = build_folders_with(&env, 5, 4, own_data, body, "{{ a.s }}")
        else {
            return;
        };
        assert_eq!(written.len(), 20, "{err}");
        for (post, shown) in written {
            assert!(post.ends_with(&shown), "{post}: {shown}");
        }
        let largest: Vec<usize> = err
            .split("the largest reply of a replay has ")
            .skip(1)
            .filter_map(|rest| rest.split(' ').next()?.parse().ok())
            .collect();
        assert_eq!(largest.len(), 2, "the check's two replays: {err}");
        for bytes in largest {
            assert!((20_000..40_000).contains(&bytes), "{bytes} bytes");
        }
    }
}

/// Two computed keys, `a` and `b`, neither of which waits.
fn two_keys(a: &str, b: &str) -> String {
    [("a", a), ("b", b)]
        .map(|(key, body)| {
            format!(
                "c.addGlobalData(\"eleventyComputed.{key}\", () => (data) => {{
    if (!data.collections.all.length) return \"\";
    {body}
  }});"
            )
        })
        .join("\n")
}

/// 11ty runs every page's first key before any page's second, so the second finds what the last
/// page's first left (brrrty#1363; probes `1350-twokeys-sync-one` and `-two`:
/// https://github.com/brrrty/corpus/actions/runs/52416762291).
fn a_variable_two_keys_share(data_files: &[&str]) {
    let keys = two_keys("last = data.page.fileSlug; return last;", "return last;");
    match build_config(data_files, &keys, "{{ a }}|{{ b }}") {
        Some(Ok(pages)) => assert_eq!(pages, ["a1|b2", "a2|b2", "b1|b2", "b2|b2"]),
        Some(Err(err)) => assert!(err.contains("run in another order"), "{err}"),
        None => {}
    }
}

#[test]
fn a_variable_two_keys_share_with_two_data_files() {
    a_variable_two_keys_share(TWO);
}

#[test]
fn a_variable_two_keys_share_with_one_data_file() {
    a_variable_two_keys_share(ONE);
}

#[test]
fn two_keys_that_share_nothing_are_built() {
    let keys = two_keys(
        "return data.page.fileSlug;",
        "return data.a + \"!\" + data.collections.post.length;",
    );
    for data_files in [TWO, ONE] {
        if let Some(built) = build_config(data_files, &keys, "{{ a }}|{{ b }}") {
            let want = ["a1|a1!4", "a2|a2!4", "b1|b1!4", "b2|b2!4"];
            assert_eq!(built, Ok(want.map(String::from)));
        }
    }
}

/// One page asks whether any page's function ran before its own, and keeps nothing across a wait.
fn first_of(folder: &str) -> String {
    format!(
        "c.addGlobalData(\"eleventyComputed.a\", () => (data) => {{
    if (!data.collections.all.length) return \"\";
    const slug = data.page.fileSlug;
    if (slug === \"{folder}1\") return last ? \"had\" : \"none\";
    last = true;
    return slug;
  }});"
    )
}

/// Which folder 11ty adds first changes from build to build, so what the first page of one finds
/// does too: real 11ty 3.1.8 writes `none` or `had` (brrrty#1367; probe `1241s-first-var`:
/// https://github.com/brrrty/corpus/actions/runs/52057782406).
#[test]
fn a_variable_only_the_first_page_of_a_folder_looks_at_is_refused() {
    for folder in ["a", "b"] {
        if let Some(built) = build_config(TWO, &first_of(folder), "{{ a }}") {
            let err = built.expect_err(folder);
            assert!(err.contains("run in another order"), "{err}");
        }
    }
}

#[test]
fn a_function_that_keeps_nothing_is_built_with_two_data_files() {
    let keys = "c.addGlobalData(\"eleventyComputed.a\", () => (data) => {
    if (!data.collections.all.length) return \"\";
    return data.page.fileSlug + data.collections.post.length;
  });";
    if let Some(built) = build_config(TWO, keys, "{{ a }}") {
        let want = ["a14", "a24", "b14", "b24"];
        assert_eq!(built, Ok(want.map(String::from)));
    }
}

/// Builds a site where the orders 11ty may load the folders in are too many to tell: 8 folders with
/// a data file, a layout of their own and one page each, and `z` with a data file and a page in each
/// of those layouts. Gives what the pages of the first folder and of `z` show, or what the build
/// printed when it failed. `None` without Node.
fn build_many_layouts(function: &str) -> Option<Result<Vec<String>, String>> {
    if Command::new("node").arg("--version").output().is_err() {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node");
        eprintln!("skipped: no node on PATH");
        return None;
    }
    let t = tempfile::tempdir().unwrap();
    let write = |rel: &str, text: &str| {
        let p = t.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    };
    write("brrrty.config.rhai", "config.set_js_config(\"node\");\n");
    write("package.json", "{\"type\":\"commonjs\"}");
    write(
        "eleventy.config.js",
        &format!(
            "module.exports = (c) => {{
  let n = 0;
  c.addGlobalData(\"eleventyComputed.a\", () => {function});
  return {{ dir: {{ input: \"src\" }} }};
}};
"
        ),
    );
    write("src/z/z.11tydata.js", DATA);
    let mut posts = vec!["f0/p0".to_string()];
    for i in 0..8 {
        write(&format!("src/_includes/l{i}.njk"), "{{ content | safe }}");
        write(&format!("src/f{i}/f{i}.11tydata.js"), DATA);
        for (post, day) in [(format!("f{i}/p{i}"), i + 1), (format!("z/z{i}"), i + 11)] {
            write(
                &format!("src/{post}.md"),
                &format!("---\ndate: 2020-01-{day:02}\nlayout: l{i}.njk\n---\n{{{{ a }}}}\n"),
            );
        }
        posts.push(format!("z/z{i}"));
    }
    let out = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .arg("build")
        .env_remove("BRRRTY_NODE")
        .output()
        .expect("run brrrty");
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let words = err.split_whitespace().filter(|w| *w != "│");
        return Some(Err(words.collect::<Vec<_>>().join(" ")));
    }
    Some(Ok(posts
        .iter()
        .map(|p| {
            let page = fs::read_to_string(t.path().join(format!("_site/{p}/index.html"))).unwrap();
            let shown = page.trim().trim_start_matches("<p>");
            shown.trim_end_matches("</p>").to_string()
        })
        .collect()))
}

/// Real 11ty 3.1.8 gives `n0` and `n8`, or `n8` and `n0` (probes `1522-many-layouts-z-last` and
/// `-first`: https://github.com/brrrty/corpus/actions/runs/52753560912).
#[test]
fn a_counter_is_refused_where_the_load_orders_cant_be_told() {
    let function = "(data) => {
    if (!data.collections.all.length) return \"\";
    return \"n\" + n++;
  }";
    if let Some(built) = build_many_layouts(function) {
        let err = built.expect_err("the build is refused");
        assert!(err.contains("run in another order"), "{err}");
    }
}

#[test]
fn a_counter_before_a_wait_is_refused_where_the_load_orders_cant_be_told() {
    let function = "async (data) => {
    if (!data.collections.all.length) return \"\";
    const mine = \"n\" + n++;
    await null;
    return mine;
  }";
    if let Some(built) = build_many_layouts(function) {
        let err = built.expect_err("the build is refused");
        assert!(err.contains("run in another order"), "{err}");
    }
}

#[test]
fn a_function_that_keeps_nothing_is_built_where_the_load_orders_cant_be_told() {
    for wait in ["", "await null;"] {
        let function = format!(
            "{} (data) => {{
    if (!data.collections.all.length) return \"\";
    {wait}
    return data.page.fileSlug + data.collections.post.length;
  }}",
            if wait.is_empty() { "" } else { "async" }
        );
        if let Some(built) = build_many_layouts(&function) {
            let want = ["p0", "z0", "z1", "z2", "z3", "z4", "z5", "z6", "z7"];
            assert_eq!(built, Ok(want.map(|s| format!("{s}16")).to_vec()));
        }
    }
}

/// What the stability page tells a function that needs all the pages to do: sort a copy of the
/// collection by something fixed, and keep nothing.
#[test]
fn a_function_that_sorts_a_copy_of_the_collection_is_built() {
    let body = "const sorted = [...data.collections.all]
      .sort((x, y) => x.date - y.date || x.inputPath.localeCompare(y.inputPath));
    await null;
    return String(1 + sorted.findIndex((p) => p.inputPath === data.page.inputPath));";
    for data_files in [TWO, ONE] {
        if let Some(built) = build(data_files, body) {
            assert_eq!(built, Ok(["1", "2", "3", "4"].map(String::from)));
        }
    }
}
