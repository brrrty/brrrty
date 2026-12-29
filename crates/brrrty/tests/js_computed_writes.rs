//! Computed functions that write onto the data of other pages they find in `collections`
//! (brrrty#1166). What is followed is in the fixture `js-computed-writes`, built with real 11ty
//! 3.1.8; these are the cases around it.

use std::fs;
use std::path::Path;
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
/// values.
fn site(computed: &str) -> tempfile::TempDir {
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
    t
}

fn command(dir: &Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_brrrty"));
    c.current_dir(dir).arg("build").env_remove("BRRRTY_NODE");
    c
}

/// Builds [`site`]. Returns its list, or what the build printed when it failed.
fn build(computed: &str) -> Result<String, String> {
    let t = site(computed);
    let out = command(t.path()).output().expect("run brrrty");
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

/// Where writes can't be followed, only the pages that write, and those that show what they wrote, are
/// refused: a page that only reads the collections is still written.
#[test]
fn only_the_pages_that_write_are_refused_where_writes_cant_be_followed() {
    if !has_node() {
        return;
    }
    // Two values that read `collections`, so writes aren't followed; only page `one`'s writes.
    let t = site(
        "  c.addGlobalData(\"eleventyComputed.a\", () => (data) => {\n    const posts = data.collections.post ?? [];\n    if (data.page.fileSlug === \"one\" && posts[0]) posts[0].data.seen = [1];\n    return posts.length;\n  });\n  c.addGlobalData(\"eleventyComputed.b\", () => (data) => data.collections.post.length);",
    );
    let out = command(t.path()).output().expect("run brrrty");
    let err = String::from_utf8_lossy(&out.stderr);
    let written = |page: &str| t.path().join(format!("_site/{page}/index.html")).exists();
    let pages = [written("p/one"), written("a"), written("p/two")];
    // `a` lists each post's `seen`.
    assert_eq!(pages, [false, false, true], "{err}");
    assert!(err.contains("2 errors,"), "{err}");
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

/// 11ty starts every page's computed functions without waiting for the one before, so what the
/// others see and in which order they write depends on where each one waits (the probes
/// `1166-review-async-timer`, `1166-review-async-read` and `1166-review-r2-async-readafter`).
const WAITS: &str = "waits for something";

#[test]
fn a_page_that_waits_before_it_writes_is_refused() {
    if !has_node() {
        return;
    }
    // 11ty lists `one` last.
    refused(
        "  c.addGlobalData(\"eleventyComputed.a\", () => async (data) => {\n    if (data.page.fileSlug === \"one\") await new Promise((r) => setTimeout(r, 20));\n    for (const p of data.collections.post ?? []) (p.data.seen ??= []).push(data.page.fileSlug);\n    return 1;\n  });",
        WAITS,
    );
}

#[test]
fn a_function_that_reads_waits_and_writes_is_refused() {
    if !has_node() {
        return;
    }
    refused(
        "  c.addGlobalData(\"eleventyComputed.a\", () => async (data) => {\n    const before = (data.seen ?? []).length;\n    await null;\n    for (const p of data.collections.post ?? []) (p.data.seen ??= []).push(data.page.fileSlug + before + (data.seen ?? []).length);\n    return 1;\n  });",
        WAITS,
    );
}

#[test]
fn a_function_that_writes_waits_and_reads_is_refused() {
    if !has_node() {
        return;
    }
    refused(
        "  c.addGlobalData(\"eleventyComputed.a\", () => async (data) => {\n    for (const p of data.collections.post ?? []) (p.data.seen ??= []).push(data.page.fileSlug);\n    await null;\n    return (data.seen ?? []).join(\"+\");\n  });",
        WAITS,
    );
}

/// The first page only reads, after a wait; the ones after it write, which it would see in 11ty.
#[test]
fn a_write_after_a_page_that_waited_is_refused() {
    if !has_node() {
        return;
    }
    refused(
        "  c.addGlobalData(\"eleventyComputed.a\", () => async (data) => {\n    if (data.page.fileSlug === \"one\") {\n      const posts = data.collections.post.length;\n      await null;\n      return posts + (data.seen ?? []).length;\n    }\n    for (const p of data.collections.post ?? []) (p.data.seen ??= []).push(data.page.fileSlug);\n    return 1;\n  });",
        WAITS,
    );
}

/// The other way round: the page that waits comes after one that wrote.
#[test]
fn a_page_that_waits_after_a_write_is_refused() {
    if !has_node() {
        return;
    }
    refused(
        "  c.addGlobalData(\"eleventyComputed.a\", () => async (data) => {\n    if (data.page.fileSlug === \"two\") {\n      const posts = data.collections.post.length;\n      await null;\n      return posts + (data.seen ?? []).length;\n    }\n    for (const p of data.collections.post ?? []) (p.data.seen ??= []).push(data.page.fileSlug);\n    return 1;\n  });",
        WAITS,
    );
}

/// Waiting is fine on a site whose functions write nothing.
#[test]
fn a_function_that_waits_and_writes_nothing_is_built() {
    if !has_node() {
        return;
    }
    let out = build(
        "  c.addGlobalData(\"eleventyComputed.a\", () => async (data) => {\n    await null;\n    return (data.collections.post ?? []).length;\n  });",
    );
    assert_eq!(out.unwrap(), ";;");
}

/// A list the function also holds itself is changed with no write Brrrty can see.
#[test]
fn a_list_a_function_keeps_is_followed_when_it_changes_later() {
    if !has_node() {
        return;
    }
    let out = build(&format!(
        "  const kept = [];\n{}",
        one_value("p.data.seen ??= kept; if (p.data.title !== 1) kept.push(data.page.fileSlug);")
    ));
    let all = "one one two two a a";
    assert_eq!(out.unwrap(), format!("{all};{all};"));
}

/// In 11ty the value is the list itself, so it shows what is added after it was returned.
#[test]
fn a_list_returned_first_and_written_later_is_refused() {
    if !has_node() {
        return;
    }
    refused(
        "  const kept = [];\n  c.addGlobalData(\"eleventyComputed.a\", () => (data) => {\n    const p = data.collections.post?.[0];\n    if (!p) return [];\n    kept.push(data.page.fileSlug);\n    if (data.page.fileSlug === \"a\") {\n      p.data.seen = kept;\n      return [];\n    }\n    return kept;\n  });",
        "changes the data it is given",
    );
}

/// To name a function in a message, its place is asked of Node's inspector, which first goes over all
/// the code that is loaded: a second and more where the config loads much. So not for a call that is fine.
#[test]
fn no_function_is_looked_up_for_a_message_that_isnt_given() {
    if !has_node() {
        return;
    }
    let trace = |body: &str| {
        let t = site(&one_value(body));
        let out = command(t.path())
            .env("BRRRTY_JS_TRACE", "1")
            .output()
            .expect("run brrrty");
        (
            out.status.success(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    };
    const LOOKED_UP: &str = "note: the inspector was asked where a function is";
    let (built, out) = trace("(p.data.seen ??= []).push(data.page.fileSlug);");
    assert!(built, "{out}");
    assert!(!out.contains(LOOKED_UP), "{out}");
    let (built, out) = trace("p.data.title = 'mine';p.data.page.url = 'x';");
    assert!(!built, "{out}");
    assert!(out.contains(LOOKED_UP), "{out}");
}
