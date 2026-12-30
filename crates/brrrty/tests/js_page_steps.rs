//! Node answers the steps of a page with computed data in the turn it reads them, as it does a
//! filter's call: a site has several of them per page, and each one that waits costs a chain of
//! promises (#1186).

use std::fs;
use std::process::Command;

fn has_node() -> bool {
    let has = Command::new("node")
        .args([
            "-p",
            "typeof require('node:module').registerHooks === 'function'",
        ])
        .output()
        .is_ok_and(|o| o.stdout.starts_with(b"true"));
    if !has {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node 22.15");
        eprintln!("skipped: no Node with module hooks on PATH");
    }
    has
}

/// Build twelve pages whose folder has `computed` as its `eleventyComputed`, check what they say,
/// and give the trace.
fn build(computed: &str) -> String {
    let t = tempfile::tempdir().unwrap();
    let write = |rel: &str, body: &str| {
        let path = t.path().join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, body).unwrap();
    };
    write("eleventy.config.js", "module.exports = () => {};\n");
    write("brrrty.config.rhai", "config.set_js_config(\"node\");\n");
    write(
        "posts/posts.11tydata.js",
        &format!("module.exports = {{ eleventyComputed: {computed} }};\n"),
    );
    for n in 0..12 {
        write(
            &format!("posts/p{n}.md"),
            &format!("---\nsummary: page {n}\n---\n{{{{ label }}}} / {{{{ loud }}}}\n"),
        );
    }
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .args(["build", "--js-data", "node"])
        .env("XDG_CACHE_HOME", t.path().join(".cache-home"))
        .env("BRRRTY_JS_TRACE", "1")
        .env_remove("BRRRTY_NODE")
        .output()
        .expect("run brrrty");
    let err = String::from_utf8_lossy(&o.stderr).into_owned();
    assert!(o.status.success(), "{err}");
    for n in 0..12 {
        let page = fs::read_to_string(t.path().join(format!("_site/posts/p{n}/index.html")));
        assert_eq!(page.unwrap(), format!("<p>page {n}! / PAGE {n}!</p>\n"));
    }
    err
}

/// The counts of the trace's line: answered at once, and waited.
fn steps(err: &str) -> (usize, usize) {
    let line = err
        .lines()
        .find(|l| l.contains("steps of pages with computed data"))
        .unwrap_or_else(|| panic!("no count of page steps in:\n{err}"));
    let mut n = line.split_whitespace().filter_map(|w| w.parse().ok());
    (n.next().unwrap(), n.next().unwrap())
}

#[test]
fn page_steps_are_answered_at_once() {
    if !has_node() {
        return;
    }
    let err = build("{ label: (d) => `${d.summary}!`, loud: (d) => d.label.toUpperCase() }");
    let (at_once, waited) = steps(&err);
    assert_eq!(waited, 0, "{err}");
    assert!(at_once >= 36, "{err}");
}

#[test]
fn a_function_that_returns_a_promise_is_still_waited_for() {
    if !has_node() {
        return;
    }
    build(
        "{ label: async (d) => { await null; return `${d.summary}!`; }, \
           loud: (d) => d.label.toUpperCase() }",
    );
}

/// Build `pages` under a folder with `data` as its `posts.11tydata.js`: what each page says, and
/// the trace.
fn build_pages(data: &str, pages: &[&str]) -> (Vec<String>, String) {
    build_pages_with(data, pages, &[])
}

fn build_pages_with(data: &str, pages: &[&str], flags: &[&str]) -> (Vec<String>, String) {
    let t = tempfile::tempdir().unwrap();
    let write = |rel: &str, body: &str| {
        let path = t.path().join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, body).unwrap();
    };
    write("eleventy.config.js", "module.exports = () => {};\n");
    write("brrrty.config.rhai", "config.set_js_config(\"node\");\n");
    write("posts/posts.11tydata.js", data);
    for (n, page) in pages.iter().enumerate() {
        write(&format!("posts/p{n}.md"), page);
    }
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .args(["build", "--js-data", "node"])
        .args(flags)
        .env("XDG_CACHE_HOME", t.path().join(".cache-home"))
        .env("BRRRTY_JS_TRACE", "1")
        .env_remove("BRRRTY_NODE")
        .output()
        .expect("run brrrty");
    let err = String::from_utf8_lossy(&o.stderr).into_owned();
    assert!(o.status.success(), "{err}");
    let said = |n: usize| {
        fs::read_to_string(t.path().join(format!("_site/posts/p{n}/index.html"))).unwrap()
    };
    ((0..pages.len()).map(said).collect(), err)
}

/// 11ty awaits each computed function, so what one leaves queued has run before the next.
#[test]
fn what_a_function_leaves_queued_runs_before_the_next_one() {
    if !has_node() {
        return;
    }
    let data = "let n = 0;\nmodule.exports = { eleventyComputed: {\n\
        label: (d) => { Promise.resolve().then(() => null).then(() => n++); return d.summary; },\n\
        loud: (d) => `${d.label} ${n}`,\n} };\n";
    let page = |n| format!("---\nsummary: page {n}\n---\n{{{{ label }}}} / {{{{ loud }}}}\n");
    let pages = [page(0), page(1), page(2)];
    let (said, _) = build_pages(data, &pages.each_ref().map(String::as_str));
    // Each function runs twice for a page: once to find what it reads.
    let want = [2, 4, 6].map(|n| format!("<p>page {0} / page {0} {n}</p>\n", n / 2 - 1));
    assert_eq!(said, want);
}

/// Functions that only pick and join the page's own plain values need no Node.
#[test]
fn plain_functions_take_no_step_in_node() {
    if !has_node() {
        return;
    }
    let data = "module.exports = { eleventyComputed: {\n\
        eleventyExcludeFromCollections: (data) => data.deleted || data.draft,\n\
        label: (data) => data.short ? 'short' : data.summary,\n\
        kind: (item) => item && item['in-reply-to'] ? 'reply' : (item && item.photo ? 'photo' : 'note'),\n\
        loud: function (d) { const c = d['watch-of']; if (!c) return ''; if (c.content?.html) return c.content.html; return `${d.label}: ${c.url} ${c.year}`; },\n\
        permalink: (data) => { if (data.draft) return false\n return (data.link || data.page.filePathStem.replace('/posts/', '/posts/')) + '/' },\n\
        } };\n";
    let body = "{{ label }} / {{ kind }} / {{ loud }}\n";
    let front = [
        "summary: one",
        "summary: two\nin-reply-to: x\nwatch-of:\n  url: u\n  year: 1999",
        "summary: three\nphoto: [a]\nwatch-of:\n  content:\n    html: H",
        "summary: four\nshort: true\nwatch-of:\n  url: u",
        "summary: five\nwatch-of:\n  url: u\n  content: some text",
    ];
    let pages = front.map(|f| format!("---\n{f}\n---\n{body}"));
    let (said, err) = build_pages(data, &pages.each_ref().map(String::as_str));
    let want = [
        "one / note / ",
        "two / reply / two: u 1999",
        "three / photo / H",
        "short / note / short: u undefined",
        "five / note / five: u undefined",
    ];
    let trimmed = |s: &String| s.trim().replace("<p>", "").replace("</p>", "");
    let said: Vec<String> = said.iter().map(trimmed).collect();
    assert_eq!(said, want.map(|w| w.trim().to_string()));
    assert!(!err.contains("steps of pages with computed data"), "{err}");
}

/// Nor do those that read an item of a list by its place: with a site's data under it, one trip
/// would take all of that along (#1313).
#[test]
fn a_function_that_reads_an_item_of_a_list_takes_no_step_in_node() {
    if !has_node() {
        return;
    }
    let data = "module.exports = { eleventyComputed: {\n\
        label: (data) => data.stories?.[0]?.summary || '',\n\
        second: (data) => data.stories?.[1] ? data.stories[1].tags[0] : 'none',\n\
        } };\n";
    let page = |stories: &str| format!("---\n{stories}\n---\n[{{{{ label }}}}] {{{{ second }}}}\n");
    let pages = [
        page("stories: [{ summary: one }]"),
        page("stories: [{ title: no summary }, { tags: [t] }]"),
        page("other: 1"),
    ];
    let (said, err) = build_pages(data, &pages.each_ref().map(String::as_str));
    let want = ["<p>[one] none</p>\n", "<p>[] t</p>\n", "<p>[] none</p>\n"];
    assert_eq!(said, want);
    assert!(!err.contains("steps of pages with computed data"), "{err}");
}

/// A list a function returned stays the site's own in Node, as an object does.
#[test]
fn a_small_function_sees_what_changed_in_a_list_another_returned() {
    if !has_node() {
        return;
    }
    let data = "const l = [1];\nmodule.exports = { eleventyComputed: {\n\
        a: (d) => l,\n\
        z: (d) => { l[0]++; return 'z' + d.a[0]; },\n\
        b: (d) => d.z ? d.a[0] : 'none',\n} };\n";
    let page = "{{ z }} {{ b }}\n";
    let (said, _) = build_pages(data, &[page, page]);
    assert_eq!(said, ["<p>z3 3</p>\n", "<p>z5 5</p>\n"]);
}

/// The same values whether Brrrty works a function out or Node runs it: `Math` isn't in what
/// Brrrty follows, so each `slow` twin goes to Node.
#[test]
fn a_function_gives_the_same_with_and_without_node() {
    if !has_node() {
        return;
    }
    let bodies = [
        "d.missing",
        "d.none ?? 'none'",
        "d.zero || 'zero'",
        "d.zero && 'zero'",
        "!d.list",
        "d.half + 'x'",
        "`${d.half} ${d.none} ${d.missing} ${d.yes}`",
        "d.deep.er?.name.x",
        "d.name === 'a$b' ? d.deep.name : d.name",
        "d.none == undefined",
        "d.zero !== false",
        "d.name.replace('$', '-')",
        "d.name.startsWith('a')",
        "Boolean(d.empty)",
        "d.day ? 'day' : 'no day'",
        "d.day",
        "d.list",
        "d.deep",
        "d.page.fileSlug",
        "d.second",
        "d.name.length",
        "d.name.html",
        "d.half.html ?? 'none'",
        "d.yes.html?.deeper",
        "d.list[0]",
        "d.list[2]",
        "d.list[2] ?? 'none'",
        "d.list['1']",
        "d.stories?.[0]?.title || 'none'",
        "d.stories[1].title",
        "d.stories?.[1]?.tags[1]",
        "d.stories?.[7]?.title",
        "d.missing?.[0]?.title || 'none'",
        "d.deep?.[0]",
        "d.name[0]",
        "d.zero?.[0]",
    ];
    let keys: Vec<String> = bodies
        .iter()
        .enumerate()
        .flat_map(|(n, b)| {
            [
                format!("fast{n}: (d) => {b}"),
                format!("slow{n}: (d) => {{ Math.abs(1); return {b}; }}"),
            ]
        })
        .collect();
    // One that needs another, which comes after it.
    let data = format!(
        "module.exports = {{ eleventyComputed: {{ first: (d) => d.second + '!', {}, second: (d) => d.name }} }};\n",
        keys.join(", ")
    );
    let show: String = (0..bodies.len())
        .map(|n| format!("{n} [{{{{ fast{n} | json }}}}] = [{{{{ slow{n} | json }}}}]\n"))
        .collect();
    let front = "name: a$b\nnone: null\nzero: 0\nhalf: 0.5\nyes: true\nempty: ''\nlist: [1, 2]\n\
        day: 2024-01-02\ndeep:\n  name: deep name\n\
        stories:\n  - title: first\n  - title: second\n    tags: [x, y]";
    let (said, _) = build_pages(
        &data,
        &[&format!("---\n{front}\n---\n{{{{ first }}}}\n{show}")],
    );
    assert!(said[0].contains("a$b!"), "{}", said[0]);
    let mut seen = 0;
    for line in said[0].lines().filter(|l| l.contains(" = ")) {
        let line = line.trim_start_matches("<p>").trim_end_matches("</p>");
        let (n, both) = line.split_once(' ').unwrap();
        let (fast, slow) = both.split_once(" = ").unwrap();
        assert_eq!(fast, slow, "{n}: {}", said[0]);
        seen += 1;
    }
    assert_eq!(seen, bodies.len(), "{}", said[0]);
}

/// An object a function returned stays the site's own in Node: what changes in it later is seen by
/// the functions after it, small ones too.
#[test]
fn a_small_function_sees_what_changed_in_an_object_another_returned() {
    if !has_node() {
        return;
    }
    let data = "const o = { n: 1 };\nmodule.exports = { eleventyComputed: {\n\
        a: (d) => o,\n\
        z: (d) => { o.n++; return 'z' + d.a.n; },\n\
        b: (d) => d.z ? d.a.n : 'none',\n} };\n";
    let page = "{{ z }} {{ b }}\n";
    let (said, _) = build_pages(data, &[page, page]);
    assert_eq!(said, ["<p>z3 3</p>\n", "<p>z5 5</p>\n"]);
}

/// The same for an object under a key of the page's own, read through a name.
#[test]
fn a_small_function_sees_what_changed_in_a_nested_object() {
    if !has_node() {
        return;
    }
    let data = "const o = { n: 1 };\nmodule.exports = { eleventyComputed: {\n\
        own: { a: (d) => o },\n\
        z: (d) => { o.n++; return 'z' + d.own.a.n; },\n\
        b: (d) => { const { own } = d; return d.z ? own.a.n : 'none'; },\n\
        c: (d) => { const own = d.own; const a = own.a; return d.z ? `${own.kept} ${a.n}` : 'none'; },\n} };\n";
    let page = "---\nown:\n  kept: k\n---\n{{ z }} {{ b }} {{ c }}\n";
    let (said, _) = build_pages(data, &[page, page]);
    assert_eq!(said, ["<p>z3 3 k 3</p>\n", "<p>z5 5 k 5</p>\n"]);
}

/// Not all of an object a function returned crosses to Brrrty.
#[test]
fn a_small_function_sees_a_hidden_member_of_an_object_another_returned() {
    if !has_node() {
        return;
    }
    let data = "module.exports = { eleventyComputed: {\n\
        a: (d) => Object.defineProperty({}, 'y', { value: 'hidden' }),\n\
        b: (d) => d.a.y ?? 'none',\n} };\n";
    let (said, _) = build_pages(data, &["{{ b }}\n"]);
    assert_eq!(said, ["<p>hidden</p>\n"]);
}

/// A page's functions that run one after another run together in Node: no other page's come in
/// between, also where Brrrty could work some of them out.
#[test]
fn no_other_page_runs_between_a_pages_functions() {
    if !has_node() {
        return;
    }
    let data = "const o = { n: 1 };\nmodule.exports = { eleventyComputed: {\n\
        a: (d) => o,\n\
        z: (d) => { o.n++; return `${d.a.n}`; },\n\
        small: (d) => d.summary + '!',\n\
        b: (d) => d.z ? d.a.n : 'none',\n\
        last: (d) => { Math.abs(1); return d.b && d.small && d.a.n; },\n} };\n";
    let pages: Vec<String> = (0..200)
        .map(|n| {
            format!(
                "---\nsummary: s{n}\n---\n{{{{ z }}}} {{{{ b }}}} {{{{ last }}}} {{{{ small }}}}\n"
            )
        })
        .collect();
    let pages: Vec<&str> = pages.iter().map(String::as_str).collect();
    let (said, _) = build_pages_with(data, &pages, &["--no-order-check"]);
    for (n, page) in said.iter().enumerate() {
        let z = page.trim_start_matches("<p>").split(' ').next().unwrap();
        assert_eq!(*page, format!("<p>{z} {z} {z} s{n}!</p>\n"));
    }
}

/// Loading Node's parser and its first use take milliseconds. A computed function that only looks
/// something up by a name it has to read first (`data.languages[data.lang].dir`) runs in Node
/// whatever the parser finds in it, and so does one that starts with a name from around it, as
/// `EleventyI18nPlugin`'s does (brrrty#1337).
#[test]
fn a_function_that_runs_in_node_anyway_needs_no_parser() {
    if !has_node() {
        return;
    }
    let parses = |label: &str| {
        let t = tempfile::tempdir().unwrap();
        let data = format!(
            "const small = (d) => d.sizes.s.of[0];\nconst none = undefined;\nexport default {{ sizes: {{ s: {{ of: [\"small\"] }} }}, size: \"s\", eleventyComputed: {{ label: {label} }} }};\n"
        );
        for (rel, body) in [
            ("package.json", "{\"type\":\"module\"}"),
            ("eleventy.config.js", "export default () => {};\n"),
            ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
            ("posts/posts.11tydata.js", data.as_str()),
            ("posts/a.md", "{{ label }}\n"),
        ] {
            let path = t.path().join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, body).unwrap();
        }
        let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
            .current_dir(t.path())
            .args(["build", "--js-data", "node", "--no-order-check"])
            .env("XDG_CACHE_HOME", t.path().join(".cache-home"))
            .env("BRRRTY_JS_TRACE", "1")
            .env_remove("BRRRTY_NODE")
            .output()
            .expect("run brrrty");
        let err = String::from_utf8_lossy(&o.stderr).into_owned();
        assert!(o.status.success(), "{err}");
        let page = fs::read_to_string(t.path().join("_site/posts/a/index.html")).unwrap();
        assert_eq!(page, "<p>small</p>\n", "{label}");
        err.contains("note: the parser was loaded")
    };
    for label in [
        "(data) => data.sizes[data.size].of[0]",
        "d => d.sizes[d.size].of[0]",
        "(data) => data[\"sizes\"][data.size].of[0]",
        "(data) => {\n  return data.sizes[data.size].of[0];\n}",
        "(data) => small(data)",
        "(data) => {\n  return small(data) || data.size;\n}",
        "(data) => none ?? data.sizes.s.of[0]",
    ] {
        assert!(!parses(label), "{label}");
    }
    for label in [
        "(data) => data.sizes.s.of[0]",
        "(data) => data.none || data.sizes[data.size].of[0]",
        "(data) => data.size ? data.sizes.s.of[0] : data.sizes[data.size]",
        "(data) => Boolean(data.none) || data.sizes.s.of[0]",
        "(data) => undefined || data.sizes.s.of[0]",
        "(data) => null || data.sizes.s.of[0]",
        "(small) => small.sizes.s.of[0]",
    ] {
        assert!(parses(label), "{label}");
    }
}
