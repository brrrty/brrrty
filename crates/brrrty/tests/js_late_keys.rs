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
