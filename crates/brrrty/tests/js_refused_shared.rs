//! A function's change to shared data is refused, but 11ty keeps it: no page that could show it
//! may be written with the old value.

use std::fs;
use std::path::Path;
use std::process::Command;

/// Whether the machine has Node; CI must.
fn has_node() -> bool {
    let ok = Command::new("node").arg("--version").output().is_ok();
    if !ok {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node");
        eprintln!("skipped: no node on PATH");
    }
    ok
}

/// Build a site with `files`, and return what it wrote to each of `pages` and the errors.
fn build(files: &[(&str, &str)], pages: &[&str]) -> (Vec<Option<String>>, String) {
    let t = tempfile::tempdir().unwrap();
    let write = |name: &str, text: &str| {
        let path = t.path().join(name);
        fs::create_dir_all(path.parent().unwrap_or(Path::new(""))).unwrap();
        fs::write(path, text).unwrap();
    };
    write("brrrty.config.rhai", "config.set_js_config(\"node\");\n");
    for (name, text) in files {
        write(name, text);
    }
    let out = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .arg("build")
        .env_remove("BRRRTY_NODE")
        .output()
        .expect("run brrrty");
    assert!(!out.status.success());
    let written = pages
        .iter()
        .map(|p| fs::read_to_string(t.path().join(format!("_site/{p}/index.html"))).ok())
        .map(|html| html.map(|h| h.trim().to_string()))
        .collect();
    (written, String::from_utf8_lossy(&out.stderr).into_owned())
}

/// Each page is refused (`None`) or written as 11ty writes it.
#[track_caller]
fn refused_or(written: &[Option<String>], eleventy: &[&str], err: &str) {
    for (got, want) in written.iter().zip(eleventy) {
        if let Some(got) = got {
            assert_eq!(got, want, "{err}");
        }
    }
}

const UP: &str = r#"let kept;
module.exports = function (c) {
  c.addFilter("up", (l) => l.sort().join());
  c.addFilter("titles", (l) => l.map((p) => p.data.title).join());
  c.addFilter("sortPosts", (l) => { l.sort((a, b) => (a.data.title < b.data.title ? 1 : -1)); return ""; });
  c.addFilter("keep", (l) => { kept = l; return ""; });
  c.addFilter("kept", () => kept.map((p) => p.data.title).join());
  c.addFilter("ctxReverse", function () { this.ctx.collections.post.reverse(); return ""; });
  c.addFilter("ctxNums", function () { return this.ctx.nums.list.join(); });
  c.addFilter("firstRow", (l) => l[0].sort().join());
  return { dir: { input: "src" } };
};
"#;

fn post(title: &str, day: u32) -> String {
    format!("---\ntitle: {title}\ndate: 2020-01-0{day}\ntags: post\npermalink: false\n---\n")
}

/// Build the posts `two`, `one`, `three` with `extra` files.
fn posts(extra: &[(&str, &str)], pages: &[&str]) -> (Vec<Option<String>>, String) {
    let [a, b, c] = [("two", 1), ("one", 2), ("three", 3)].map(|(t, d)| post(t, d));
    let mut files = vec![
        ("eleventy.config.js", UP),
        ("src/p/1.md", a.as_str()),
        ("src/p/2.md", b.as_str()),
        ("src/p/3.md", c.as_str()),
    ];
    files.extend_from_slice(extra);
    build(&files, pages)
}

const NUMS: (&str, &str) = ("src/_data/nums.json", r#"{"list":[3,1,2]}"#);

#[test]
fn a_data_files_list() {
    if !has_node() {
        return;
    }
    let (w, err) = posts(
        &[
            NUMS,
            ("src/a.njk", "{{ nums.list | up }} {{ nums.list }}"),
            ("src/b.njk", "{{ nums.list }}"),
            ("src/c.njk", "{{ '' | ctxNums }}"),
        ],
        &["b", "c"],
    );
    refused_or(&w, &["1,2,3", "1,2,3"], &err);
}

#[test]
fn a_list_in_a_list() {
    if !has_node() {
        return;
    }
    let (w, err) = posts(
        &[
            ("src/_data/m.json", r#"{"rows":[[3,1,2]]}"#),
            ("src/a.njk", "{{ m.rows | firstRow }}"),
            ("src/b.njk", "{{ m.rows[0] }}"),
        ],
        &["b"],
    );
    refused_or(&w, &["1,2,3"], &err);
}

#[test]
fn a_computed_value_that_is_a_collection() {
    if !has_node() {
        return;
    }
    let computed =
        "module.exports = { eleventyComputed: { rel: (d) => d.collections.post } };\n";
    let (w, err) = posts(
        &[
            ("src/a.njk", "{{ collections.post | up }}"),
            ("src/b.njk", "{{ rel | titles }}"),
            ("src/b.11tydata.js", computed),
            // Before `a`: its layout renders after every page's content.
            ("src/A.njk", "---\nlayout: l.njk\n---\n"),
            ("src/A.11tydata.js", computed),
            ("src/_includes/l.njk", "{{ rel | titles }}"),
        ],
        &["b", "A"],
    );
    refused_or(&w, &["two,one,three", "two,one,three"], &err);
}

#[test]
fn a_list_a_function_kept() {
    if !has_node() {
        return;
    }
    let (w, err) = posts(
        &[
            ("src/a.njk", "{{ collections.post | sortPosts }}"),
            ("src/b.njk", "{{ collections.post | keep }}"),
            ("src/c.njk", "{{ '' | kept }}"),
        ],
        &["c"],
    );
    refused_or(&w, &["two,three,one"], &err);
}

#[test]
fn a_change_through_this_ctx_or_a_method_in_the_template() {
    if !has_node() {
        return;
    }
    for change in [
        "{{ '' | ctxReverse }}",
        "{{ collections.post.reverse() | titles }}",
    ] {
        let (w, err) = posts(
            &[("src/a.njk", change), ("src/b.njk", "{{ collections.post | titles }}")],
            &["b"],
        );
        refused_or(&w, &["three,one,two"], &err);
    }
}
