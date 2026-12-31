//! A collection callback that reorders in place a list an earlier collection returned, and then
//! fails (brrrty#1361). 11ty has one list, so what reads the earlier collection shows the new
//! order; Brrrty must write that or refuse the page, never write the old order.

use std::fs;
use std::process::Command;

fn has_node() -> bool {
    let found = Command::new("node").arg("--version").output().is_ok();
    assert!(found || std::env::var_os("CI").is_none(), "CI needs Node");
    found
}

/// Builds two posts, with collection `a` returning `list` and collection `b` running `body` on it
/// (as `kept`). Gives what `r.njk`, which reads `a`, and `y.njk`, which doesn't, say, and what the
/// build printed.
fn built(list: &str, body: &str, own: &str) -> (Option<String>, Option<String>, String) {
    built_beside(list, body, own, &[])
}

/// The same, with `files` as further templates.
fn built_beside(
    list: &str,
    body: &str,
    own: &str,
    files: &[(&str, &str)],
) -> (Option<String>, Option<String>, String) {
    let t = tempfile::tempdir().unwrap();
    let write = |path: &str, text: &str| {
        let path = t.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    };
    write("package.json", "{\"type\":\"commonjs\"}");
    write("brrrty.config.rhai", "config.set_js_config(\"node\");\n");
    write(
        "eleventy.config.js",
        &format!(
            "module.exports = (c) => {{
  let kept;
  c.addCollection(\"a\", (api) => (kept = {list}));
  c.addCollection(\"b\", (api) => {{ {body} }});
  return {{ dir: {{ input: \"src\" }} }};
}};\n"
        ),
    );
    for name in ["one", "two"] {
        write(
            &format!("src/p/{name}.md"),
            &format!("---\ntags: post\ndate: 2020-01-01\n{own}---\n{name}\n"),
        );
    }
    write(
        "src/r.njk",
        "{% for p in collections.a %}({{ p.url }}){% endfor %}",
    );
    write(
        "src/y.njk",
        "{% for p in collections.post %}({{ p.url }}){% endfor %}",
    );
    for (path, text) in files {
        write(&format!("src/{path}"), text);
    }
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .arg("build")
        .current_dir(t.path())
        .output()
        .unwrap();
    assert!(!o.status.success(), "the callback fails");
    let out = format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    let read =
        |page: &str| fs::read_to_string(t.path().join("_site").join(page).join("index.html")).ok();
    (read("r"), read("y"), out)
}

const GLOB: &str = "api.getFilteredByGlob(\"**/p/*.md\")";
const TAG: &str = "api.getFilteredByTag(\"post\")";
const OLD: &str = "(/p/one/)(/p/two/)";
const NEW: &str = "(/p/two/)(/p/one/)";

#[test]
fn a_list_reordered_by_a_callback_that_then_fails_is_not_shown_in_the_old_order() {
    if !has_node() {
        return;
    }
    for (list, body) in [
        // What it returns can't be taken.
        (GLOB, "kept.reverse(); return [Symbol(\"s\")];"),
        // It throws.
        (GLOB, "kept.reverse(); throw new Error(\"no\");"),
        // After a wait.
        (
            GLOB,
            "return Promise.resolve().then(() => { kept.reverse(); throw new Error(\"no\"); });",
        ),
        // The reorder is why it fails: only a glob list's is followed.
        (TAG, "kept.reverse(); return [];"),
    ] {
        let (r, y, out) = built(list, body, "");
        assert!(
            r.is_none() || r.as_deref() == Some(NEW),
            "{body}: {r:?} {out}"
        );
        assert!(out.contains("collection `b`"), "{body}: {out}");
        assert_eq!(y.as_deref(), Some(OLD), "{body}: {out}");
    }
}

/// A getter is read when a page reads it, so what a callback that then fails changes under one
/// is changed for that page too (brrrty#967).
#[test]
fn a_getter_changed_by_a_callback_that_then_fails_is_not_shown_as_it_was() {
    if !has_node() {
        return;
    }
    let list = "(() => { let u = \"/p/one/\"; globalThis.move = () => { u = \"/p/two/\"; }; \
                return [{ get url() { return u; } }]; })()";
    let (r, y, out) = built(list, "move(); throw new Error(\"no\");", "");
    assert!(
        r.is_none() || r.as_deref() == Some("(/p/two/)"),
        "{r:?} {out}"
    );
    assert!(out.contains("collection `b`"), "{out}");
    assert_eq!(y.as_deref(), Some(OLD), "{out}");
}

/// A callback that fails and leaves the earlier list as it was costs no page.
#[test]
fn a_list_a_failed_callback_left_alone_is_shown() {
    if !has_node() {
        return;
    }
    for body in [
        "[...kept].reverse(); throw new Error(\"no\");",
        "kept.reverse(); kept.reverse(); throw new Error(\"no\");",
    ] {
        let (r, _, out) = built(GLOB, body, "");
        assert_eq!(r.as_deref(), Some(OLD), "{body}: {out}");
    }
}

/// The callback returns, and Brrrty refuses what it wrote: the order it left is still 11ty's.
#[test]
fn a_list_reordered_by_a_callback_whose_writes_are_refused_is_not_shown_in_the_old_order() {
    if !has_node() {
        return;
    }
    let (r, y, out) = built(
        GLOB,
        "for (const p of kept) p.data.k = 1; kept.reverse(); return [];",
        "eleventyComputed:\n  k: \"{{ collections.post.length }}\"\n",
    );
    assert!(r.is_none() || r.as_deref() == Some(NEW), "{r:?} {out}");
    assert!(out.contains("collection `b`"), "{out}");
    assert_eq!(y.as_deref(), Some(OLD), "{out}");
}

/// Brrrty stops the callback where it asks for a list it can't give, before its reorder. 11ty runs
/// it all.
#[test]
fn a_list_a_stopped_callback_would_have_reordered_is_not_shown_in_the_old_order() {
    if !has_node() {
        return;
    }
    let (r, y, out) = built_beside(
        GLOB,
        "api.getSortedByDate(); kept.reverse(); return [];",
        "",
        &[(
            "js.11ty.js",
            "module.exports = class { data() { return { permalink: \"/js/\" }; } render() { return \"js\"; } };\n",
        )],
    );
    assert!(r.is_none() || r.as_deref() == Some(NEW), "{r:?} {out}");
    assert!(out.contains("collection `b`"), "{out}");
    assert_eq!(y.as_deref(), Some(OLD), "{out}");
}
