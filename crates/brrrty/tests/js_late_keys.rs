//! A computed function that reads the collections, and in them what the same kind of function gives
//! other pages. 11ty starts every page's at once: until a page's own is done, its key is `""`, for a
//! page before it and for one after it alike.
//!
//! The expected text is 11ty's: 3.1.8, 3.1.2, 3.0.0 and 2.0.1, the `late-1462-*` probes
//! (https://github.com/brrrty/corpus/actions/runs/52842733518 and the three after it).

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

/// Pages `a`, `b` and `c`, all notes, that show `graph`, with `computed` as the site's
/// `eleventyComputed.js` and `more` over that.
fn site(computed: &str, more: &[(&str, &str)]) -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    let put = |rel: &str, body: &str| {
        let p = t.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    };
    put("brrrty.config.rhai", "config.set_js_data(\"node\");\n");
    if !computed.is_empty() {
        put("src/_data/eleventyComputed.js", computed);
    }
    for p in ["a", "b", "c"] {
        let page = format!("---\ntags: note\ntitle: {p}\n---\n{{{{ graph | safe }}}}\n");
        put(&format!("src/{p}.njk"), &page);
    }
    for (rel, body) in more {
        put(rel, body);
    }
    t
}

fn build(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(root)
        .args(["build", "--input", "src"])
        .args(args)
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

fn written(t: &tempfile::TempDir, page: &str) -> Option<String> {
    let file = t.path().join("_site").join(page).join("index.html");
    fs::read_to_string(file).ok()
}

/// The pages are refused, for reading `key` of another page.
fn refused(t: &tempfile::TempDir, args: &[&str], key: &str, pages: &[&str]) {
    let o = build(t.path(), args);
    assert_eq!(o.status.code(), Some(1), "{}", text(&o));
    let want = format!("reads `{key}` of another page's `data`");
    assert!(text(&o).contains(&want), "{}", text(&o));
    for page in pages {
        assert_eq!(written(t, page), None, "{page}: {}", text(&o));
    }
}

fn version(v: &str) -> (&'static str, String) {
    (
        "node_modules/@11ty/eleventy/package.json",
        format!("{{\"name\":\"@11ty/eleventy\",\"version\":\"{v}\"}}"),
    )
}

/// Reads the other pages' key before anything waits.
const START: &str = "module.exports = {
  early: (data) => data.title + '!',
  graph: (data) => JSON.stringify((data.collections.note || []).map((v) => [v.url, typeof v.data.graph, v.data.graph, Object.keys(v.data).slice(-6), Object.entries({ ...v.data }).filter(([k]) => k === 'graph' || k === 'late').map(([, x]) => x)])),
  late: (data) => (data.collections.note || []).length,
};
";

fn start_shows() -> String {
    let of = |p: &str| {
        format!(
            r#"["/{p}/","string","",["title","page","collections","early","graph","late"],["",""]]"#
        )
    };
    format!("[{},{},{}]\n", of("a"), of("b"), of("c"))
}

#[test]
fn a_page_finds_the_key_of_one_before_it_and_one_after_it_empty() {
    if !has_node() {
        return;
    }
    for v in ["2.0.1", "3.1.2", "3.1.8"] {
        let (at, package) = version(v);
        let t = site(START, &[(at, &package)]);
        // No order can change it, so it needs no check.
        for args in [&[][..], &["--no-order-check"]] {
            let o = build(t.path(), args);
            assert_eq!(o.status.code(), Some(0), "{v}: {}", text(&o));
            for page in ["a", "b", "c"] {
                assert_eq!(written(&t, page), Some(start_shows()), "{v}: {page}");
            }
        }
    }
}

/// 3.0.0 waits for one page's functions before it starts the next one's, so a later page finds the
/// values of those before it.
#[test]
fn where_11ty_runs_one_page_after_another_the_key_is_refused() {
    if !has_node() {
        return;
    }
    let (at, package) = version("3.0.0");
    let t = site(START, &[(at, &package)]);
    refused(&t, &[], "graph", &["b", "c"]);
}

/// One promise for all the pages, that reads every page's source first.
const SHARED: &str = "const made = new WeakMap();
async function make(notes) {
  const texts = [];
  for (const v of notes) texts.push((await v.template.read()).content.trim().length);
  return JSON.stringify(notes.map((v, i) => [v.url, texts[i], Object.fromEntries(Object.entries(v.data).filter(([k]) => ['title', 'graph', 'count'].includes(k)))]));
}
module.exports = {
  graph: async (data) => {
    const notes = data.collections.note;
    if (!notes) return make([]);
    if (!made.has(notes)) made.set(notes, make(notes));
    return await made.get(notes);
  },
  count: (data) => (data.collections.note || []).length,
};
";

#[test]
fn a_function_that_waited_for_the_sources_finds_the_key_empty_too() {
    if !has_node() {
        return;
    }
    let t = site(SHARED, &[]);
    let of = |p: &str| format!(r#"["/{p}/",18,{{"title":"{p}","graph":"","count":""}}]"#);
    let want = format!("[{},{},{}]\n", of("a"), of("b"), of("c"));
    let o = build(t.path(), &[]);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    for page in ["a", "b", "c"] {
        assert_eq!(written(&t, page).as_ref(), Some(&want), "{page}");
    }
    // Only the order check tells that no other page's function was done by then.
    let t = site(SHARED, &[]);
    refused(&t, &["--no-order-check"], "graph", &["a"]);
}

/// A build after a change of content leaves the order check out, but not where such a read needs it.
#[test]
fn a_changed_page_has_the_check_made_again() {
    if !has_node() {
        return;
    }
    let done_late = "module.exports = {
  graph: async (data) => {
    const notes = data.collections.note || [];
    for (let i = 0; i < (data.waits || 1); i++) await null;
    return data.title + JSON.stringify(notes.map((v) => String(v.data.graph).length));
  },
};
";
    let page = |waits: usize| {
        format!("---\ntags: note\ntitle: b\nwaits: {waits}\n---\n{{{{ graph | safe }}}}\n")
    };
    let t = site(done_late, &[("src/b.njk", &page(1))]);
    let o = build(t.path(), &[]);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    assert_eq!(written(&t, "b").as_deref(), Some("b[0,0,0]\n"));
    fs::write(t.path().join("src/b.njk"), page(20)).unwrap();
    let o = build(t.path(), &[]);
    assert_eq!(o.status.code(), Some(1), "{}", text(&o));
    assert!(
        text(&o).contains("reads `graph` of another page's `data`"),
        "{}",
        text(&o)
    );
}

/// `b` waits, and by then the others are done: 11ty shows `b[8,0,8]`. The pages that find nothing
/// but empty keys are still written.
#[test]
fn a_key_that_is_done_by_then_is_refused_by_name() {
    if !has_node() {
        return;
    }
    for wait in [
        "for (let i = 0; i < 20; i++) await null;",
        "await new Promise((r) => setTimeout(r, 20));",
        "await new Promise((r) => setImmediate(r));",
        "await require('node:fs/promises').readFile(__filename);",
        // 11ty sets those of the others in this very step: `a`'s before it, `c`'s after it.
        "await null;",
    ] {
        let computed = format!(
            "module.exports = {{
  graph: async (data) => {{
    const notes = data.collections.note || [];
    if (data.title === 'b') {{ {wait} }}
    return data.title + JSON.stringify(notes.map((v) => String(v.data.graph).length));
  }},
}};
"
        );
        let t = site(&computed, &[]);
        let o = build(t.path(), &[]);
        assert_eq!(written(&t, "b"), None, "{wait}: {}", text(&o));
        assert!(
            text(&o).contains("reads `graph` of another page's `data`"),
            "{wait}: {}",
            text(&o)
        );
        assert_eq!(written(&t, "a").as_deref(), Some("a[0,0,0]\n"), "{wait}");
        assert_eq!(written(&t, "c").as_deref(), Some("c[0,0,0]\n"), "{wait}");
    }
}

/// A page's second function finds the first value of the pages before it, and not of those after.
#[test]
fn a_later_function_of_a_page_is_refused_by_name() {
    if !has_node() {
        return;
    }
    let t = site(
        "module.exports = {
  first: (data) => (data.collections.note || []).length,
  graph: (data) => data.first + JSON.stringify((data.collections.note || []).map((v) => [v.url, v.data.first])),
};
",
        &[],
    );
    refused(&t, &[], "first", &["a", "b", "c"]);
}

const SEEN: &str = "const seen = (data) => JSON.stringify((data.collections.note || []).map((v) => [v.url, typeof v.data.graph, v.data.graph ?? null]));
module.exports = { eleventyComputed: { graph: seen } };
";

/// A page with nothing computed has no such key, and one that had a value keeps it until its
/// function runs. Where only a template string sets the key, 11ty puts no `""` there first.
#[test]
fn only_a_key_that_11ty_made_empty_is_given_as_empty() {
    if !has_node() {
        return;
    }
    let plain = ("src/c.njk", "---\ntags: note\n---\nc\n");
    let string = "---\ntags: note\neleventyComputed:\n  graph: \"{{ collections.note.length }}\"\n---\n{{ graph }}\n";
    let none = "---\ntags: note\n---\nb\n";
    let had = "---\ntags: note\ngraph: mine\n---\n{{ graph | safe }}\n";
    let t = site(
        "",
        &[("src/a.11tydata.js", SEEN), ("src/b.njk", none), plain],
    );
    let o = build(t.path(), &[]);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    assert_eq!(
        written(&t, "a").as_deref(),
        Some(
            "[[\"/a/\",\"string\",\"\"],[\"/b/\",\"undefined\",null],[\"/c/\",\"undefined\",null]]\n"
        )
    );
    for (b, data) in [(string, ""), (had, SEEN)] {
        let mut files = vec![("src/a.11tydata.js", SEEN), ("src/b.njk", b), plain];
        if !data.is_empty() {
            files.push(("src/b.11tydata.js", data));
        }
        refused(&site("", &files), &[], "graph", &["a"]);
    }
}

/// A page's second function goes over the other pages' data and leaves its own key out by name.
/// 11ty has the value of the pages before it by then, and `""` for those after it; what the function
/// gives is the same. The text is 11ty's (3.1.8, probe `late-1462-dropped`,
/// https://github.com/brrrty/corpus/actions/runs/52848242670).
const DROPPED: &str = "const others = (data) => (data.collections.note || []).map((v) => [v.url, Object.entries(v.data).filter(([k]) => k === 'title')]);
module.exports = {
  first: async (data) => (data.collections.note || []).length,
  graph: (data) => data.first + JSON.stringify(others(data)),
};
";

const DROPPED_SHOWS: &str = "3[[\"/a/\",[[\"title\",\"a\"]]],[\"/b/\",[[\"title\",\"b\"]]],[\"/c/\",[[\"title\",\"c\"]]]]\n";

#[test]
fn a_later_function_may_read_a_key_whose_value_it_drops() {
    if !has_node() {
        return;
    }
    for v in ["2.0.1", "3.1.2", "3.1.8"] {
        let (at, package) = version(v);
        let t = site(DROPPED, &[(at, &package)]);
        let o = build(t.path(), &[]);
        assert_eq!(o.status.code(), Some(0), "{v}: {}", text(&o));
        for page in ["a", "b", "c"] {
            assert_eq!(
                written(&t, page).as_deref(),
                Some(DROPPED_SHOWS),
                "{v}: {page}"
            );
        }
    }
    // Only the order check tells that the value doesn't matter.
    let t = site(DROPPED, &[]);
    refused(&t, &["--no-order-check"], "first", &["a", "b", "c"]);
    // One page after another: a later page finds values, and which ones isn't looked at.
    let (at, package) = version("3.0.0");
    let t = site(DROPPED, &[(at, &package)]);
    refused(&t, &[], "first", &["b", "c"]);
}

/// A build after a change of content runs the check again, as what the changed page finds isn't known.
#[test]
fn a_later_function_is_checked_again_after_a_change() {
    if !has_node() {
        return;
    }
    let computed = "module.exports = {
  first: (data) => (data.collections.note || []).length,
  graph: (data) => data.title + (data.collections.note || []).filter((v) => String(v.data.first) === data.want).length,
};
";
    let page = |want: &str| {
        format!("---\ntags: note\ntitle: c\nwant: \"{want}\"\n---\n{{{{ graph | safe }}}}\n")
    };
    let t = site(computed, &[("src/c.njk", &page("no"))]);
    let o = build(t.path(), &[]);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    assert_eq!(written(&t, "c").as_deref(), Some("c0\n"));
    fs::write(t.path().join("src/c.njk"), page("3")).unwrap();
    let o = build(t.path(), &[]);
    assert_eq!(o.status.code(), Some(1), "{}", text(&o));
    assert!(
        text(&o).contains("reads `first` of another page's `data`"),
        "{}",
        text(&o)
    );
}

/// What a later function finds follows how many promise steps the functions before it took, to the
/// step. Only `b` looks, and tells `""` from a value.
#[test]
fn a_later_function_finds_a_key_in_the_step_11ty_sets_it() {
    if !has_node() {
        return;
    }
    // By how the others' `first` ends, and after how many steps `b` looks: whether 11ty has the
    // value of a page after `b` by then.
    for (gives, looks, done) in [
        // Any value takes one step, a promise that is done too.
        ("1", 1, false),
        ("1", 2, true),
        ("({ n: 1 })", 1, false),
        ("({ n: 1 })", 2, true),
        ("Promise.resolve(1)", 1, false),
        ("Promise.resolve(1)", 2, true),
        // One an async function returns takes three more.
        ("(async () => Promise.resolve(1))()", 3, false),
        ("(async () => Promise.resolve(1))()", 5, true),
        ("wait(4)", 4, false),
        ("wait(4)", 6, true),
    ] {
        let computed = format!(
            "async function wait(n) {{ for (let i = 0; i < n; i++) await null; return n; }}
module.exports = {{
  first: (data) => {{
    const notes = data.collections.note || [];
    return data.title === 'b' ? (notes.length, wait({looks} - 1)) : (notes.length, {gives});
  }},
  graph: (data) => data.title + data.first + (data.title === 'b' ? (data.collections.note || []).map((v) => v.url === '/c/' && v.data.first !== '') : ''),
}};
"
        );
        let t = site(&computed, &[]);
        let o = build(t.path(), &[]);
        let shown = written(&t, "b");
        if done {
            assert_eq!(shown, None, "{gives}, {looks}: {}", text(&o));
            assert!(
                text(&o).contains("reads `first` of another page's `data`"),
                "{gives}, {looks}: {}",
                text(&o)
            );
        } else {
            let want = format!("b{}false,false,false\n", looks - 1);
            assert_eq!(shown, Some(want), "{gives}, {looks}: {}", text(&o));
        }
    }
}

/// After a wait for a timer nothing tells what the others have.
#[test]
fn a_later_function_after_a_timer_is_refused_by_name() {
    if !has_node() {
        return;
    }
    let t = site(
        "module.exports = {
  first: async (data) => { const n = (data.collections.note || []).length; await new Promise((r) => setTimeout(r, 5)); return n; },
  graph: (data) => data.title + (data.collections.note || []).map((v) => typeof v.data.first),
};
",
        &[],
    );
    refused(&t, &[], "first", &["a", "b", "c"]);
}

/// One keeps what it found for a third, which shows it: `graph` itself gives the same either way.
#[test]
fn a_value_a_later_function_keeps_for_another_is_not_shown() {
    if !has_node() {
        return;
    }
    let t = site(
        "let kept = '';
module.exports = {
  first: (data) => (data.collections.note || []).length,
  second: (data) => { kept = (data.first, data.collections.note || []).map((v) => v.data.first).join('-'); return 'same'; },
  graph: (data) => data.title + data.second + kept,
};
",
        &[],
    );
    let o = build(t.path(), &[]);
    assert_eq!(o.status.code(), Some(1), "{}", text(&o));
    for page in ["a", "b", "c"] {
        assert_eq!(written(&t, page), None, "{page}: {}", text(&o));
    }
}

/// `a`'s first gives what Brrrty can't carry, so its page is refused. 11ty has the value, and `b`
/// shows it.
#[test]
fn a_refused_page_has_no_empty_key_for_a_later_function() {
    if !has_node() {
        return;
    }
    let t = site(
        "class Odd { #x = 1; get x() { return this.#x; } }
module.exports = {
  first: (data) => ((data.collections.note || []).length, data.title === 'a' ? new Odd() : 1),
  graph: (data) => data.title + data.first + (data.collections.note || []).map((v) => v.url === '/a/' && v.data.first !== ''),
};
",
        &[],
    );
    refused(&t, &[], "first", &["a", "b", "c"]);
}

/// What the check hands over is the other page's own value, which 11ty then shows changed.
#[test]
fn a_later_function_that_changes_what_it_finds_is_refused() {
    if !has_node() {
        return;
    }
    let show = "---\ntags: note\ntitle: a\n---\n{{ graph }}{{ first.list | length }}\n";
    let t = site(
        "module.exports = {
  first: (data) => ({ list: [(data.collections.note || []).length] }),
  graph: (data) => { for (const v of (data.first, data.collections.note || [])) if (v.url !== data.page.url && v.data.first) v.data.first.list.push(1); return data.title; },
};
",
        &[("src/a.njk", show)],
    );
    let o = build(t.path(), &[]);
    assert_eq!(o.status.code(), Some(1), "{}", text(&o));
    assert_eq!(written(&t, "a"), None, "{}", text(&o));
}

/// Where the order 11ty has the pages in isn't known (two folders with a data file each), more than
/// two orders are tried. `c` finds the value of whichever pages come before it.
#[test]
fn a_later_function_is_tried_in_every_order_of_the_pages() {
    if !has_node() {
        return;
    }
    let page = |p: &str| format!("---\ntags: note\ntitle: {p}\n---\n{{{{ graph | safe }}}}\n");
    let pages = ["p", "q", "r", "s"].map(|p| (format!("src/{p}/{p}.njk"), page(p)));
    let data = ["p", "q", "r", "s"].map(|p| {
        (
            format!("src/{p}/{p}.11tydata.js"),
            "module.exports = async () => ({ own: 1 });\n".to_string(),
        )
    });
    let more: Vec<(&str, &str)> = (pages.iter().chain(&data))
        .map(|(at, body)| (at.as_str(), body.as_str()))
        .collect();
    let t = site(DROPPED, &more);
    let o = build(t.path(), &[]);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    for [reader, other] in [
        ["p", "q"],
        ["q", "p"],
        ["r", "s"],
        ["s", "p"],
        ["p", "s"],
        ["q", "r"],
    ] {
        let computed = format!(
            "module.exports = {{
  first: (data) => (data.collections.note || []).length,
  graph: (data) => data.title + data.first + (data.title === '{reader}' ? (data.collections.note || []).map((v) => v.data.title === '{other}' && v.data.first !== '') : ''),
}};
"
        );
        let t = site(&computed, &more);
        refused(&t, &[], "first", &[reader]);
    }
}
