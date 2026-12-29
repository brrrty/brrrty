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
    write(
        "brrrty.config.rhai",
        "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
    );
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

const UP: &str = r#"module.exports = function (c) {
  c.addFilter("up", (l) => l.sort().join());
  c.addFilter("titles", (l) => l.map((p) => p.data.title).join());
  c.addFilter("sortPosts", (l) => { l.sort((a, b) => (a.data.title < b.data.title ? 1 : -1)); return ""; });
  c.addFilter("ctxReverse", function () { this.ctx.collections.post.reverse(); return ""; });
  c.addFilter("ctxNumsSort", function () { this.ctx.nums.list.sort(); return ""; });
  c.addFilter("ctxNums", function () { return this.ctx.nums.list.join(); });
  c.addFilter("firstRow", (l) => l[0].sort().join());
  c.addFilter("pushWith", (l, posts) => { l.push(9); return posts.length; });
  c.addFilter("objSort", (o) => o.list.sort().join());
  c.addFilter("showMine", (l) => l[0].data.mine.join());
  c.addFilter("sortMine", (l) => l[0].data.mine.sort().join());
  c.addFilter("sortThenRefuse", (l, posts) => { l.sort(); return posts[0].template.inputContent; });
  c.addFilter("itemNums", (l) => l[0].data.nums.list.join());
  c.addFilter("retitle", (l) => { l[0].data.title = "x"; return ""; });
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
    let computed = "module.exports = { eleventyComputed: { rel: (d) => d.collections.post } };\n";
    let (w, err) = posts(
        &[
            ("src/a.njk", "{{ collections.post | sortPosts }}"),
            ("src/b.njk", "{{ rel | titles }}"),
            ("src/b.11tydata.js", computed),
            // Before `a`: its layout renders after every page's content.
            ("src/A.njk", "---\nlayout: l.njk\n---\n"),
            ("src/A.11tydata.js", computed),
            ("src/_includes/l.njk", "{{ rel | titles }}"),
        ],
        &["b", "A"],
    );
    refused_or(&w, &["two,three,one", "two,three,one"], &err);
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
            &[
                ("src/a.njk", change),
                ("src/b.njk", "{{ collections.post | titles }}"),
            ],
            &["b"],
        );
        refused_or(&w, &["three,one,two"], &err);
    }
}

/// What a call was handed says nothing of what it changed: another list, one inside an object, or
/// one reached through `this.ctx`.
#[test]
fn a_change_to_something_else_than_the_call_was_handed() {
    if !has_node() {
        return;
    }
    for (a, b, eleventy) in [
        (
            "{{ nums.list | pushWith(collections.post) }}",
            "{{ nums.list }}",
            "3,1,2,9",
        ),
        (
            "{{ [1] | ctxReverse }}",
            "{{ collections.post | titles }}",
            "three,one,two",
        ),
        ("{{ page | ctxNumsSort }}", "{{ nums.list }}", "1,2,3"),
        (
            "{{ collections.post | ctxNumsSort }}",
            "{{ nums.list }}",
            "1,2,3",
        ),
        ("{{ nums | objSort }}", "{{ nums.list }}", "1,2,3"),
        // The same pages, in another collection.
        (
            "{{ collections.post | retitle }}",
            "{{ collections.all | titles }}",
            "x,one,three,,",
        ),
        // Refused for what it reads, after it sorted a list.
        (
            "{{ nums.list | sortThenRefuse(collections.post) }}",
            "{{ nums.list }}",
            "1,2,3",
        ),
        // The page's own list, which its collection item has too.
        (
            "---\nmine: [3, 1, 2]\ntags: own\n---\n{{ mine | up }}",
            "{{ collections.own | showMine }}",
            "1,2,3",
        ),
    ] {
        let (w, err) = posts(&[NUMS, ("src/a.njk", a), ("src/b.njk", b)], &["b"]);
        assert!(!err.is_empty(), "{a}");
        refused_or(&w, &[eleventy], &err);
    }
}

#[test]
fn a_list_from_a_javascript_data_file() {
    if !has_node() {
        return;
    }
    for (a, eleventy) in [
        ("{{ site.list | up }}", "1,2,3"),
        ("{{ site.list.reverse() }}", "2,1,3"),
    ] {
        let (w, err) = posts(
            &[
                (
                    "src/_data/site.js",
                    "module.exports = { list: [3, 1, 2] };\n",
                ),
                ("src/a.njk", a),
                ("src/b.njk", "{{ site.list }}"),
            ],
            &["b"],
        );
        refused_or(&w, &[eleventy], &err);
    }
}

/// Pages that can't show the change are written.
#[test]
fn pages_that_do_not_show_the_change_are_written() {
    if !has_node() {
        return;
    }
    let sort = "{{ collections.post | sortPosts }}";
    let own = "---\nmine: [3, 1, 2]\n---\n";
    let with_own = |a: &str| format!("{own}{a}");
    let computed =
        |f: &str| format!("module.exports = {{ eleventyComputed: {{ rel: (d) => {f} }} }};\n");
    let both = "{{ nums.list }} {{ collections.post | titles }}";
    for (a, b, rel, eleventy) in [
        // A computed value made from a collection isn't the collection's list.
        (
            sort.to_string(),
            "{{ rel }}",
            "d.collections.post.length",
            "3",
        ),
        (
            sort.to_string(),
            "{{ rel }}",
            "d.collections.post.map((p) => p.data.title).join()",
            "two,one,three",
        ),
        (
            sort.to_string(),
            "{{ rel | titles }}",
            "d.collections.post.filter(() => true)",
            "two,one,three",
        ),
        // A list in an item's data, which only a page that reads it there shows.
        (
            "---\nmine: [3, 1, 2]\ntags: own\n---\n{{ collections.own | sortMine }}".to_string(),
            "{{ collections.all | titles }}",
            "0",
            "two,one,three,,",
        ),
        // A list of the page's own, whatever else the call is handed.
        (
            with_own("{{ mine | up }}"),
            both,
            "0",
            "3,1,2 two,one,three",
        ),
        (
            with_own("{{ mine | pushWith(collections.post) }}"),
            both,
            "0",
            "3,1,2 two,one,three",
        ),
        (
            "{% set l = [3, 1, 2] %}{{ l | pushWith(collections.post) }}{{ l }}".to_string(),
            both,
            "0",
            "3,1,2 two,one,three",
        ),
    ] {
        let (w, err) = posts(
            &[
                NUMS,
                ("src/a.njk", a.as_str()),
                ("src/b.njk", b),
                ("src/b.11tydata.js", computed(rel).as_str()),
            ],
            &["b"],
        );
        assert_eq!(w, [Some(eleventy.to_string())], "{a}: {err}");
    }
}

/// The second change is to the list as the first left it, which isn't the one the data file made.
#[test]
fn a_change_to_a_list_that_an_earlier_page_reordered() {
    if !has_node() {
        return;
    }
    let (w, err) = posts(
        &[
            NUMS,
            ("src/a.njk", "{{ nums.list | up }}"),
            ("src/b.njk", "{{ nums.list | pushWith(collections.post) }}"),
            ("src/c.njk", "{{ nums.list }}"),
        ],
        &["a", "c"],
    );
    refused_or(&w, &["1,2,3", "1,2,3,9"], &err);
}

/// Global data shows only on a page that can reach its key.
#[test]
fn pages_that_cannot_reach_the_changed_data_file_are_written() {
    if !has_node() {
        return;
    }
    let site = (
        "src/_data/site.js",
        "module.exports = { list: [3, 1, 2] };\n",
    );
    let part = ("src/_includes/part.njk", "{{ nums.list }}{{ site.list }}");
    let computed = "module.exports = { eleventyComputed: { rel: (d) => d.nums.list } };\n";
    for (a, b, data, want) in [
        (
            "{{ nums.list | up }}{{ nums.list }}",
            "{{ site.list }}",
            "",
            Some("3,1,2"),
        ),
        ("{{ site.list | up }}", "{{ nums.list }}", "", Some("3,1,2")),
        (
            "{{ site.list | up }}",
            "{{ collections.post | titles }}",
            "",
            Some("two,one,three"),
        ),
        // Each of these shows it.
        (
            "{{ nums.list | up }}{{ nums.list }}",
            "{{ nums.list }}",
            "",
            None,
        ),
        (
            "{{ nums.list | up }}{{ nums.list }}",
            "{% include 'part.njk' %}",
            "",
            None,
        ),
        (
            "{{ nums.list | up }}{{ nums.list }}",
            "{{ '' | ctxNums }}",
            "",
            None,
        ),
        (
            "{{ nums.list | up }}{{ nums.list }}",
            "{{ rel }}",
            computed,
            None,
        ),
        (
            "{{ nums.list | up }}{{ nums.list }}",
            "{{ collections.post | itemNums }}",
            "",
            None,
        ),
    ] {
        let (w, err) = posts(
            &[
                NUMS,
                site,
                part,
                ("src/a.njk", a),
                ("src/b.njk", b),
                (
                    "src/b.11tydata.js",
                    if data.is_empty() {
                        "module.exports = {};\n"
                    } else {
                        data
                    },
                ),
            ],
            &["b"],
        );
        assert_eq!(w, [want.map(str::to_string)], "{a} {b}: {err}");
    }
}
