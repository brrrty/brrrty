//! Computed functions that write onto the data of other pages they find in `collections`
//! (brrrty#1166). What is followed is in the fixture `js-computed-writes`, built with real 11ty
//! 3.1.8; these are the cases around it.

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

const LIST: &str = "{% for p in collections.post %}{% if p.data.seen %}{{ p.data.seen | join(' ') }}{% endif %};{% endfor %}";

/// Two posts and a page that lists their `seen`, with `computed` as the site's global computed
/// values. Returns that page, or what the build printed when it failed.
fn build(computed: &str) -> Result<String, String> {
    let t = tempfile::tempdir().unwrap();
    let config = format!(
        "module.exports = (c) => {{\n{computed}\n  return {{ dir: {{ input: \"src\" }} }};\n}};\n"
    );
    let post = |n: usize| format!("---\ntags: post\ndate: 2020-01-0{n}\n---\nx\n");
    let (one, two) = (post(1), post(2));
    for (rel, body) in [
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        ("eleventy.config.js", config.as_str()),
        ("package.json", "{\"type\":\"commonjs\"}"),
        ("src/p/one.md", one.as_str()),
        ("src/p/two.md", two.as_str()),
        ("src/a.njk", LIST),
    ] {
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
        return Err(String::from_utf8_lossy(&out.stderr)
            .split_whitespace()
            .filter(|w| *w != "│")
            .collect::<Vec<_>>()
            .join(" "));
    }
    Ok(fs::read_to_string(t.path().join("_site/a/index.html")).unwrap())
}

fn one_value(body: &str) -> String {
    format!(
        "  c.addGlobalData(\"eleventyComputed.a\", () => (data) => {{\n    for (const p of data.collections.post ?? []) {{\n      {body}\n    }}\n    return 1;\n  }});"
    )
}

#[track_caller]
fn refused(computed: &str, why: &str) {
    let err = build(computed).expect_err("the build is refused");
    assert!(err.contains(why), "{err}");
}

#[test]
fn a_page_reads_what_others_wrote_onto_its_own_data() {
    if !has_node() {
        return;
    }
    // By the last page, `seen` of each post is on the data its function is given.
    let out = build(&one_value(
        "(p.data.seen ??= []).push(data.page.fileSlug + (data.seen ?? []).length);",
    ));
    assert_eq!(out.unwrap(), "one0 two1 a0;one1 two1 a0;");
}

#[test]
fn a_page_with_two_such_values_is_refused() {
    if !has_node() {
        return;
    }
    let second = "\n  c.addGlobalData(\"eleventyComputed.b\", () => (data) => data.collections.post.length);";
    refused(
        &(one_value("p.data.seen ??= [data.page.url];") + second),
        "changes the data it is given",
    );
}

#[test]
fn a_computed_string_that_reads_the_collections_is_refused() {
    if !has_node() {
        return;
    }
    let second =
        "\n  c.addGlobalData(\"eleventyComputed.b\", \"{{ collections.post | length }}\");";
    refused(
        &(one_value("p.data.seen ??= [data.page.url];") + second),
        "changes the data it is given",
    );
}

/// Where writes can't be followed, only the pages that write are refused: a page that only reads
/// the collections is still written.
#[test]
fn only_the_pages_that_write_are_refused_where_writes_cant_be_followed() {
    if !has_node() {
        return;
    }
    // Two values that read `collections`, so writes aren't followed; only page `one`'s writes.
    refused(
        "  c.addGlobalData(\"eleventyComputed.a\", () => (data) => {\n    const posts = data.collections.post ?? [];\n    if (data.page.fileSlug === \"one\" && posts[0]) posts[0].data.seen = [1];\n    return posts.length;\n  });\n  c.addGlobalData(\"eleventyComputed.b\", () => (data) => data.collections.post.length);",
        "1 error,",
    );
}

#[test]
fn a_return_of_what_was_written_is_refused() {
    if !has_node() {
        return;
    }
    refused(
        "  c.addGlobalData(\"eleventyComputed.a\", () => (data) => {\n    const p = data.collections.post?.[0];\n    if (!p) return [];\n    p.data.seen ??= [];\n    p.data.seen.push(data.page.url);\n    return p.data.seen;\n  });",
        "return a copy instead",
    );
}

#[test]
fn a_write_of_a_list_other_data_holds_is_refused() {
    if !has_node() {
        return;
    }
    refused(
        &one_value("p.data.seen = data.tags ?? p.data.tags;"),
        "changes the data it is given",
    );
}

#[test]
fn a_write_to_a_key_11ty_reads_again_is_refused() {
    if !has_node() {
        return;
    }
    refused(
        &one_value("p.data.tags = [\"other\"];"),
        "changes the data it is given",
    );
}
