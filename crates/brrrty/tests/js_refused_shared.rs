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
  c.addFilter("push9", (l) => { l.push(9); return ""; });
  c.addFilter("setK", (o) => { o.k = "x"; return ""; });
  c.addFilter("quote", (l) => `${l.length} mentioned this`);
  c.addShortcode("ctxTitle", function () { return this.ctx.title; });
  c.addShortcode("ctxKeys", function () { return Object.keys(this.ctx).length > 0; });
  c.addShortcode("ctxMine", function () { return this.ctx.mine.join(); });
  c.addFilter("setYear", (d) => { d.setUTCFullYear(1999); return ""; });
  c.addFilter("inSetYear", (o) => { o.when.setUTCFullYear(1999); return ""; });
  c.addFilter("year", (d) => d.getUTCFullYear());
  c.addFilter("years", (l) => l.map((p) => p.date.getUTCFullYear()).join());
  c.addFilter("whenYear", (l) => l[0].data.site.when.getUTCFullYear());
  c.addShortcode("ctxPage", function () { return this.ctx.page.date.getUTCFullYear(); });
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

/// Build a site where a page changes shared data, and check each page `want` names: written as given,
/// or (`None`) refused.
#[track_caller]
fn check(files: &[(&str, &str)], want: &[(&str, Option<&str>)]) {
    let mut all = vec![("eleventy.config.js", UP)];
    all.extend_from_slice(files);
    let pages: Vec<&str> = want.iter().map(|(p, _)| *p).collect();
    let (w, err) = build(&all, &pages);
    for (got, (page, want)) in w.iter().zip(want) {
        assert_eq!(got.as_deref(), *want, "{page}: {err}");
    }
}

const NUMS_UP: (&str, &str) = ("src/a.njk", "{{ nums.list | up }}{{ nums.list }}");

/// Which pages show the change is told by what their templates, layouts and includes read.
#[test]
fn a_layout_or_an_include_that_does_not_read_the_data() {
    if !has_node() {
        return;
    }
    check(
        &[
            NUMS,
            NUMS_UP,
            (
                "src/_includes/p.njk",
                "<p>{{ title }}</p>{{ content | safe }}",
            ),
            ("src/_includes/foot.njk", "<a href=\"/nums/\">nums</a>"),
            (
                "src/_includes/l.njk",
                "{% include 'foot.njk' %}{{ content | safe }}",
            ),
            (
                "src/_includes/s.njk",
                "{{ nums.list }}|{{ content | safe }}",
            ),
            ("src/_includes/in.njk", "{% include './deep.njk' %}"),
            ("src/_includes/deep.njk", "{{ nums.list }}"),
            (
                "src/_includes/top.liquid",
                "{% include 'foot.njk' %}{{ content }}",
            ),
            ("src/A.njk", "---\ntitle: A\nlayout: p.njk\n---\nA"),
            ("src/B.njk", "---\nlayout: s.njk\n---\nB"),
            ("src/b.njk", "---\ntitle: b\nlayout: p.njk\n---\nb"),
            ("src/c.njk", "---\nlayout: l.njk\n---\nc"),
            ("src/d.njk", "---\nlayout: s.njk\n---\nd"),
            ("src/e.njk", "{% include 'foot.njk' %}e"),
            ("src/f.njk", "{% include 'in.njk' %}"),
            ("src/g.njk", "{% set n = 'foot' %}{% include n + '.njk' %}"),
            ("src/h.liquid", "---\nlayout: top.liquid\n---\nh"),
            // 11ty renders Liquid pages before `a`, and their layouts after it.
            ("src/_includes/deep.liquid", "{% include 'deep.njk' %}"),
            ("src/i.liquid", "---\nlayout: deep.liquid\n---\n"),
            ("src/j.liquid", "{% include 'deep.njk' %}"),
        ],
        &[
            ("A", Some("<p>A</p>A")),
            ("B", None),
            ("b", Some("<p>b</p>b")),
            ("c", Some("<a href=\"/nums/\">nums</a>c")),
            ("d", None),
            ("e", Some("<a href=\"/nums/\">nums</a>e")),
            ("f", None),
            // Which file it includes isn't told by the text.
            ("g", None),
            ("h", Some("<a href=\"/nums/\">nums</a>h")),
            ("i", None),
            ("j", Some("312")),
        ],
    );
}

/// A template with an imported macro or a rendered partial shows only what it hands them.
#[test]
fn a_partial_that_does_not_see_the_pages_data() {
    if !has_node() {
        return;
    }
    let shows = "[{{ nums.list }}]";
    check(
        &[
            NUMS,
            NUMS_UP,
            (
                "src/_includes/m.njk",
                "{% macro m() %}[{{ nums.list }}]{% endmacro %}",
            ),
            ("src/_includes/r.liquid", shows),
            ("src/b.njk", "{% import 'm.njk' as x %}{{ x.m() }}"),
            ("src/_includes/c.liquid", "{% render 'r' %}"),
            ("src/c.liquid", "---\nlayout: c.liquid\n---\n"),
            (
                "src/d.njk",
                "{% import 'm.njk' as x with context %}{{ x.m() }}",
            ),
            (
                "src/f.njk",
                "{% macro m(nums) %}[{{ nums.list }}]{% endmacro %}{{ m() }}{{ m('x') }}",
            ),
            ("src/_includes/e.liquid", "{% render 'r', nums: nums %}"),
            ("src/e.liquid", "---\nlayout: e.liquid\n---\n"),
        ],
        &[
            ("b", Some("[]")),
            ("c", Some("[]")),
            ("f", Some("[][]")),
            ("d", None),
            ("e", None),
        ],
    );
}

/// A function has all the page's data in `this.ctx`: only what it reads there counts.
#[test]
fn a_function_that_is_handed_the_pages_data() {
    if !has_node() {
        return;
    }
    check(
        &[
            NUMS,
            NUMS_UP,
            ("src/_data/other.json", r#"{"list":[1]}"#),
            ("src/_includes/q.njk", "{{ other.list | quote }}"),
            ("src/_includes/n.njk", "{{ '' | ctxNums }}"),
            // Its source has the word `this`, so Brrrty hands it the data.
            ("src/b.njk", "{{ other.list | quote }}"),
            ("src/c.njk", "---\nlayout: q.njk\n---\n"),
            ("src/d.njk", "---\ntitle: d\n---\n{% ctxTitle %}"),
            ("src/e.njk", "{{ '' | ctxNums }}"),
            ("src/f.njk", "---\nlayout: n.njk\n---\n"),
            ("src/g.njk", "{% ctxKeys %}"),
        ],
        &[
            ("b", Some("1 mentioned this")),
            ("c", Some("1 mentioned this")),
            ("d", Some("d")),
            ("e", None),
            ("f", None),
            ("g", None),
        ],
    );
}

/// Another value of the same data file isn't the changed one.
#[test]
fn what_else_a_changed_data_file_holds() {
    if !has_node() {
        return;
    }
    let site = "{ title: 'T', list: [3, 1, 2], rows: [{ t: 1 }] }";
    let site = format!("module.exports = {site};\n");
    let page = |body: &str| format!("---\nlayout: p.njk\n---\n{body}");
    let (b, c) = (page("{{ site.rows[0].t }}"), page("{{ site['title'] }}"));
    let pages = [
        (
            "src/_includes/p.njk",
            "{{ site.title }}{{ content | safe }}",
        ),
        ("src/_data/site.js", site.as_str()),
        ("src/b.njk", b.as_str()),
        ("src/c.njk", c.as_str()),
        ("src/d.njk", "{% set k = 'list' %}{{ site[k] }}"),
        ("src/_includes/e.liquid", "{{ site.list.first }}"),
        ("src/e.liquid", "---\nlayout: e.liquid\n---\n"),
        ("src/_includes/f.liquid", "{{ site['title'] }}"),
        ("src/f.liquid", "---\nlayout: f.liquid\n---\n"),
        ("src/g.njk", "{% set s = site %}{{ s.list }}"),
    ];
    let mut files = pages.to_vec();
    files.push(("src/a.njk", "{{ site.list | up }}{{ site.list }}"));
    check(
        &files,
        &[
            ("b", Some("T1")),
            ("c", Some("TT")),
            ("d", None),
            ("e", None),
            ("f", Some("T")),
            ("g", None),
        ],
    );
    // An object in a list, which 11ty shares too.
    let mut files = pages.to_vec();
    files.push(("src/a.njk", "{{ site.rows[0] | setK }}"));
    files.push(("src/h.njk", "{% for r in site.rows %}{{ r.k }}{% endfor %}"));
    files.push(("src/i.njk", "{{ site.list }}"));
    check(
        &files,
        &[
            ("b", None),
            ("c", Some("TT")),
            ("h", None),
            ("i", Some("3,1,2")),
        ],
    );
}

/// A folder's JavaScript data file, and a layout's front matter, give all their pages one list.
#[test]
fn a_list_the_pages_of_a_folder_or_a_layout_share() {
    if !has_node() {
        return;
    }
    let dir = (
        "src/d/d.11tydata.js",
        "module.exports = { mine: [3, 1, 2], tags: 'own' };\n",
    );
    let others = [
        dir,
        ("src/_includes/s.njk", "{{ mine }}{{ content | safe }}"),
        ("src/_includes/p.njk", "{{ title }}{{ content | safe }}"),
        ("src/d/A.njk", "---\nlayout: s.njk\n---\nA"),
        ("src/d/b.njk", "{{ mine }}"),
        ("src/d/c.njk", "---\ntitle: t\nlayout: p.njk\n---\nc"),
        ("src/d/e/f.njk", "{{ mine }}"),
        ("src/d/g.njk", "{% ctxMine %}"),
        ("src/z.njk", "{{ mine }}z"),
    ];
    for a in [
        "{{ mine | up }}{{ mine }}",
        "{{ mine.reverse() }}",
        "{{ mine | push9 }}",
        "{{ collections.own | sortMine }}",
    ] {
        let mut files = others.to_vec();
        files.push(("src/d/a.njk", a));
        check(
            &files,
            &[
                ("d/A", None),
                ("d/b", None),
                ("d/c", Some("tc")),
                ("d/e/f", None),
                ("d/g", None),
                ("z", Some("z")),
            ],
        );
    }
    let up = "{{ mine | up }}{{ mine }}";
    let layout = "---\nmine: [3, 1, 2]\n---\n{{ content | safe }}";
    let a = format!("---\nlayout: l.njk\n---\n{up}");
    check(
        &[
            ("src/_includes/l.njk", layout),
            ("src/a.njk", &a),
            ("src/b.njk", "---\nlayout: l.njk\n---\n{{ mine }}"),
            ("src/c.njk", "---\nlayout: l.njk\n---\nc"),
        ],
        &[("b", None), ("c", Some("c"))],
    );
    // One file that exports a list twice, which the pages have under both names.
    let two = "const l = [3, 1, 2];\nmodule.exports = { mine: l, two: l };\n";
    check(
        &[
            ("src/d/d.11tydata.js", two),
            ("src/d/a.njk", up),
            ("src/d/b.njk", "{{ two }}"),
        ],
        &[("d/b", None)],
    );
}

/// 11ty reads a JSON file, and calls a function, for each template.
#[test]
fn a_list_each_page_of_a_folder_has_its_own_of() {
    if !has_node() {
        return;
    }
    let up = "{{ mine | up }}{{ mine }}";
    for (file, text, written) in [
        ("src/d/d.json", r#"{"mine":[3,1,2]}"#, true),
        (
            "src/d/d.11tydata.js",
            "module.exports = () => ({ mine: [3, 1, 2] });\n",
            true,
        ),
        (
            "src/d/d.11tydata.js",
            "const l = [3, 1, 2];\nmodule.exports = () => ({ mine: l });\n",
            false,
        ),
    ] {
        check(
            &[
                (file, text),
                ("src/d/a.njk", up),
                ("src/d/b.njk", "{{ mine }}"),
            ],
            &[("d/b", written.then_some("3,1,2"))],
        );
    }
}

/// The pages one template makes have its data in common, whatever file it is from.
#[test]
fn a_list_the_pages_of_a_pagination_share() {
    if !has_node() {
        return;
    }
    let a = "---\npagination: { data: xs, size: 1 }\nxs: [1, 2]\npermalink: \"a{{ pagination.pageNumber }}/\"\n---\n{% if pagination.pageNumber == 0 %}{{ mine | up }}{% endif %}{{ mine }}";
    check(
        &[
            ("src/a.11tydata.json", r#"{"mine":[3,1,2]}"#),
            ("src/a.njk", a),
        ],
        &[("a1", None)],
    );
}

/// A page that shows the content of one that shows the change.
#[test]
fn the_content_of_a_page_that_shows_the_change() {
    if !has_node() {
        return;
    }
    let content = "{{ collections.own[0].templateContent | safe }}";
    check(
        &[
            NUMS,
            NUMS_UP,
            (
                "src/b.njk",
                "---\ntags: own\npermalink: false\n---\n{{ nums.list }}",
            ),
            ("src/c.njk", content),
            ("src/_includes/l.njk", content),
            ("src/A.njk", "---\nlayout: l.njk\n---\nA"),
            ("src/e.njk", "{{ collections.own[0].data.nums.list }}"),
            ("src/f.njk", "{{ collections.own[0].url }}f"),
        ],
        &[("c", None), ("A", None), ("e", None), ("f", Some("falsef"))],
    );
}

/// 11ty copies the object a date is in for each page, but not the date.
#[test]
fn a_date_the_pages_share() {
    if !has_node() {
        return;
    }
    let site = "module.exports = { when: new Date(\"2020-06-01T00:00:00Z\"), x: \"old\", list: [1, 2] };\n";
    for a in ["{{ site.when | setYear }}", "{{ site | inSetYear }}"] {
        let (w, err) = posts(
            &[
                ("src/_data/site.js", site),
                (
                    "src/_data/day.js",
                    "module.exports = new Date(\"2020-06-02T00:00:00Z\");\n",
                ),
                ("src/a.njk", a),
                ("src/b.njk", "{{ site.when | year }}"),
                ("src/c.njk", "{{ collections.post | whenYear }}"),
                ("src/d.njk", "{{ site.x }} {{ site.list }}"),
                ("src/e.njk", "{{ day | year }}"),
            ],
            &["b", "c", "d", "e"],
        );
        refused_or(&w[..2], &["1999", "1999"], &err);
        let written = [Some("old 1,2".to_string()), Some("2020".to_string())];
        assert_eq!(w[2..], written, "{a}: {err}");
    }
    let (w, err) = posts(
        &[
            (
                "src/_data/day.js",
                "module.exports = new Date(\"2020-06-02T00:00:00Z\");\n",
            ),
            ("src/a.njk", "{{ day | setYear }}"),
            ("src/b.njk", "{{ day | year }}"),
        ],
        &["b"],
    );
    refused_or(&w, &["1999"], &err);
}

/// A date on its own doesn't say which page it is of.
#[test]
fn the_date_of_a_collection_item() {
    if !has_node() {
        return;
    }
    let (w, err) = posts(
        &[
            NUMS,
            ("src/a.njk", "{{ collections.post[0].date | setYear }}"),
            ("src/b.njk", "{{ collections.post | years }}"),
            ("src/c.njk", "{{ nums.list }}"),
            // Its own date, at the same time as the one that changed.
            (
                "src/d.njk",
                "---\ndate: 2020-01-01\n---\n{{ page.date | year }}",
            ),
        ],
        &["b", "c", "d"],
    );
    refused_or(&w[..1], &["1999,2020,2020"], &err);
    let written = [Some("3,1,2".to_string()), Some("2020".to_string())];
    assert_eq!(w[1..], written, "{err}");
}

/// Nunjucks looks a name up in the page's data when the argument is `undefined`; a positional one
/// it doesn't.
#[test]
fn a_macros_keyword_argument_that_is_undefined() {
    if !has_node() {
        return;
    }
    let (w, err) = posts(
        &[
            NUMS,
            NUMS_UP,
            (
                "src/b.njk",
                "{% macro m(nums=zz) %}{{ nums.list }}{% endmacro %}[{{ m() }}]",
            ),
            (
                "src/c.njk",
                "{% macro m(nums) %}{{ nums.list }}{% endmacro %}[{{ m() }}]",
            ),
        ],
        &["b", "c"],
    );
    refused_or(&w[..1], &["[1,2,3]"], &err);
    assert_eq!(w[1].as_deref(), Some("[]"), "{err}");
}

/// The date of a collection item is its page's `page.date`, which its layouts render with after
/// every page's content.
#[test]
fn the_date_of_an_item_in_its_own_pages_layout() {
    if !has_node() {
        return;
    }
    let own = |day: u32| format!("---\ntags: own\ndate: 2020-01-0{day}\nlayout: l.njk\n---\nx");
    let (z1, z2) = (own(1), own(2));
    for a in [
        "{{ collections.own[0].date | setYear }}",
        "{{ collections.own[0].page.date | setYear }}",
        "{{ collections.own[0].date.setUTCFullYear(1999) }}",
        "{% for p in collections.own %}{% if loop.first %}{{ p.date | setYear }}{% endif %}{% endfor %}",
        "---\npagination: { data: collections.own, size: 1, alias: p }\npermalink: \"a{{ pagination.pageNumber }}/\"\n---\n{% if pagination.pageNumber == 0 %}{{ p.date | setYear }}{% endif %}",
        "---\nlayout: la.njk\n---\n",
        "---js\n{ eleventyComputed: { when: (d) => d.collections.own[0]?.date } }\n---\n{{ when | setYear }}",
    ] {
        for l in [
            "{{ page.date | year }}|{{ content | safe }}",
            "{% ctxPage %}|{{ content | safe }}",
        ] {
            let (w, err) = posts(
                &[
                    ("src/_includes/l.njk", l),
                    (
                        "src/_includes/la.njk",
                        "{{ collections.own[0].date | setYear }}",
                    ),
                    ("src/a.njk", a),
                    ("src/z1.njk", &z1),
                    ("src/z2.njk", &z2),
                    // The same time, but `a` can't have it from any list it reads.
                    ("src/d.njk", "---\ndate: 2020-01-01\nlayout: l.njk\n---\nx"),
                ],
                &["z1", "z2", "d"],
            );
            // The layouts of `a` render after those of `z1`.
            let z1 = if a.contains("la.njk") {
                "2020|x"
            } else {
                "1999|x"
            };
            refused_or(&w[..1], &[z1], &format!("{a} {l}: {err}"));
            // A function that reads `this.ctx` in a layout may have read any collection, and what the
            // layout of a refused page read isn't known, nor which item a computed date is from.
            if l.contains("ctxPage") || a.contains("la.njk") || a.contains("eleventyComputed") {
                refused_or(&w[1..], &["2020|x", "2020|x"], &err);
            } else {
                let written = Some("2020|x".to_string());
                assert_eq!(w[1..], [written.clone(), written], "{a} {l}: {err}");
            }
        }
    }
}

/// A template can change a date itself, with its own methods.
#[test]
fn a_date_a_template_sets() {
    if !has_node() {
        return;
    }
    let site = "module.exports = { when: new Date(\"2020-06-01T00:00:00Z\"), x: \"old\" };\n";
    let (w, err) = posts(
        &[
            ("src/_data/site.js", site),
            ("src/a.njk", "{{ site.when.setUTCFullYear(1999) }}"),
            ("src/b.njk", "{{ site.when | year }}"),
            ("src/c.njk", "{{ site.x }}"),
        ],
        &["b", "c"],
    );
    refused_or(&w[..1], &["1999"], &err);
    assert_eq!(w[1].as_deref(), Some("old"), "{err}");
}

/// A macro sees none of the arguments of the macro it is in.
#[test]
fn a_macro_in_a_macro() {
    if !has_node() {
        return;
    }
    let (w, err) = posts(
        &[
            NUMS,
            NUMS_UP,
            (
                "src/b.njk",
                "{% macro m(nums) %}{% macro n(nums=zz) %}{{ nums.list }}{% endmacro %}{{ n() }}{% endmacro %}[{{ m() }}]",
            ),
            (
                "src/c.njk",
                "{% macro m(nums) %}{% macro n() %}{{ nums.list }}{% endmacro %}{{ n() }}{% endmacro %}[{{ m() }}]",
            ),
            (
                "src/d.njk",
                "{% macro m(nums) %}{% macro n(x=nums) %}{{ x.list }}{% endmacro %}{{ n() }}{% endmacro %}[{{ m() }}]",
            ),
            (
                "src/e.njk",
                "{% macro m(nums) %}{% macro n(nums) %}{{ nums.list }}{% endmacro %}{{ n() }}{% endmacro %}[{{ m() }}]",
            ),
        ],
        &["b", "c", "d", "e"],
    );
    refused_or(&w[..3], &["[1,2,3]", "[1,2,3]", "[1,2,3]"], &err);
    assert_eq!(w[3].as_deref(), Some("[]"), "{err}");
}

/// Two items of the same time, each changed by another page of one template.
#[test]
fn the_dates_of_two_items_of_one_time() {
    if !has_node() {
        return;
    }
    let z = |tag: &str| format!("---\ntags: {tag}\ndate: 2020-01-01\nlayout: l.njk\n---\nx");
    let a = "---\npagination: { data: xs, size: 1 }\nxs: [1, 2]\npermalink: \"a{{ pagination.pageNumber }}/\"\n---\n{% if pagination.pageNumber == 0 %}{{ collections.t1[0].date | setYear }}{% else %}{{ collections.t2[0].date | setYear }}{% endif %}";
    check(
        &[
            ("src/_includes/l.njk", "{{ page.date | year }}"),
            ("src/a.njk", a),
            ("src/z1.njk", &z("t1")),
            ("src/z2.njk", &z("t2")),
            ("src/z3.njk", &z("t3")),
        ],
        &[("z1", None), ("z2", None), ("z3", Some("2020"))],
    );
}

/// Build `files` with the config of the other tests, with `more` in it.
fn build_with(more: &str, files: &[(&str, &str)], pages: &[&str]) -> (Vec<Option<String>>, String) {
    let config = UP.replacen("  return {", &format!("{more}\n  return {{"), 1);
    let mut all = vec![("eleventy.config.js", config.as_str())];
    all.extend_from_slice(files);
    build(&all, pages)
}

/// The date of an item that a collection holds deeper than in its list, beside a page of the same
/// time in a collection that the change can't be to.
#[test]
fn the_date_of_an_item_in_a_grouped_collection() {
    if !has_node() {
        return;
    }
    let groups = r#"
  c.addCollection("groups", (api) => [{ year: 2020, posts: api.getFilteredByTag("own") }]);
  c.addCollection("byYear", (api) => ({ y2020: api.getFilteredByTag("own") }));"#;
    let z = |tag: &str, day: u32| {
        format!("---\ntags: {tag}\ndate: 2020-01-0{day}\nlayout: l.njk\n---\nx")
    };
    let (z1, z2, z3) = (z("own", 1), z("other", 1), z("third", 2));
    for (a, reads_other) in [
        (
            "{{ collections.other.length }}{{ collections.groups[0].posts[0].date | setYear }}",
            false,
        ),
        (
            "{{ collections.other.length }}{{ collections.byYear.y2020[0].date | setYear }}",
            false,
        ),
        (
            "{% for p in collections.other %}{{ p.url }}{% endfor %}{% for g in collections.groups %}{% for p in g.posts %}{{ p.date.setUTCFullYear(1999) }}{% endfor %}{% endfor %}",
            true,
        ),
    ] {
        let (w, err) = build_with(
            groups,
            &[
                (
                    "src/_includes/l.njk",
                    "{{ page.date | year }}|{{ content | safe }}",
                ),
                ("src/a.njk", a),
                ("src/b.njk", "{{ collections.groups[0].posts | years }}"),
                ("src/c.njk", "{{ collections.byYear.y2020 | years }}"),
                ("src/z1.njk", &z1),
                ("src/z2.njk", &z2),
                ("src/z3.njk", &z3),
            ],
            &["z1", "z2", "z3", "b", "c"],
        );
        refused_or(&w[..1], &["1999|x"], &format!("{a}: {err}"));
        refused_or(&w[3..], &["1999", "1999"], &format!("{a}: {err}"));
        // Where `a` may have had the date from `other`, nothing says that it didn't.
        if reads_other {
            refused_or(&w[1..2], &["2020|x"], &err);
        } else {
            assert_eq!(w[1].as_deref(), Some("2020|x"), "{a}: {err}");
        }
        assert_eq!(w[2].as_deref(), Some("2020|x"), "{a}: {err}");
    }
}

/// A function reads the page as `this.page` too.
#[test]
fn a_layout_whose_function_shows_this_page() {
    if !has_node() {
        return;
    }
    let more = r#"
  c.addShortcode("thisPage", function () { return this.page.date.getUTCFullYear(); });
  c.addShortcode("inThisPage", function () { const { page: { date } } = this; return date.getUTCFullYear(); });
  c.addShortcode("spread", function () { return { ...{ ...this }.page }.date.getUTCFullYear(); });
  c.addFilter("ofThisPage", function () { return this.page.date.getUTCFullYear(); });
  c.addShortcode("thisUrl", function () { return this.page.url; });"#;
    let z = |tag: &str, l: &str| format!("---\ntags: {tag}\ndate: 2020-01-01\nlayout: {l}\n---\nx");
    for (name, layout) in [
        ("l.njk", "{% thisPage %}|{{ content | safe }}"),
        ("l.njk", "{% inThisPage %}|{{ content | safe }}"),
        ("l.njk", "{% spread %}|{{ content | safe }}"),
        ("l.njk", "{{ '' | ofThisPage }}|{{ content | safe }}"),
        ("l.liquid", "{% thisPage %}|{{ content }}"),
        ("l.liquid", "{{ '' | ofThisPage }}|{{ content }}"),
    ] {
        let (z1, z2) = (z("own", name), z("other", name));
        let (w, err) = build_with(
            more,
            &[
                (&format!("src/_includes/{name}"), layout),
                ("src/_includes/u.njk", "{% thisUrl %}|{{ content | safe }}"),
                ("src/a.njk", "{{ collections.own[0].date | setYear }}"),
                ("src/z1.njk", &z1),
                ("src/z2.njk", &z2),
                (
                    "src/z3.njk",
                    "---\ntags: own\ndate: 2020-01-02\nlayout: u.njk\n---\nx",
                ),
            ],
            &["z1", "z2", "z3"],
        );
        refused_or(&w[..1], &["1999|x"], &format!("{layout}: {err}"));
        if layout.contains("inThisPage") || layout.contains("spread") {
            // It has all of its `this`, so it may have read any collection.
            refused_or(&w[1..2], &["2020|x"], &err);
        } else {
            assert_eq!(w[1].as_deref(), Some("2020|x"), "{layout}: {err}");
        }
        assert_eq!(w[2].as_deref(), Some("/z3/|x"), "{layout}: {err}");
    }
    // The page the date is of doesn't show it.
    let (w, err) = build_with(
        more,
        &[
            ("src/_includes/u.njk", "{% thisUrl %}|{{ content | safe }}"),
            ("src/a.njk", "{{ collections.own[0].date | setYear }}"),
            ("src/z1.njk", &z("own", "u.njk")),
        ],
        &["z1"],
    );
    assert_eq!(w[0].as_deref(), Some("/z1/|x"), "{err}");
}

/// The render function an extension's `compile` gives is handed the page's data whole.
#[test]
fn a_change_by_an_extensions_render() {
    if !has_node() {
        return;
    }
    for (body, shows, eleventy) in [
        (
            "t + d.collections.all.reverse()[0].url",
            "first",
            ["/r/", "/r/", "/r/"],
        ),
        (
            "{ const i = d.collections.all[0]; (i.data.seen ||= []).push(d.page.inputPath); return t + i.data.seen.length; }",
            "seen",
            ["./src/a.foo", "./src/a.foo", "./src/a.foo"],
        ),
    ] {
        let config = format!(
            r#"module.exports = (c) => {{
  c.addFilter("names", (x) => Object.keys(x).join(","));
  c.addFilter("first", (x) => x[0].url);
  c.addFilter("seen", (x) => (x[0].data.seen || []).join());
  c.addTemplateFormats("foo");
  c.addExtension("foo", {{ outputFileExtension: "css", getData: async (p) => ({{ eleventyComputed: {{ eleventyExcludeFromCollections: true }} }}), compileOptions: {{ permalink: () => (d) => `${{d.page.filePathStem}}.css` }}, compile: (t) => (d) => {body} }});
  return {{ dir: {{ input: "src" }} }};
}};
"#
        );
        let page = |day: u32, tag: &str| {
            format!(
                "---\ndate: 2020-01-0{day}\ntags: [{tag}]\n---\n{{{{ collections.all | {shows} }}}}\n"
            )
        };
        let (p, q, r) = (page(1, "one"), page(2, "two"), page(4, "two"));
        let foo = "---\ndate: 2020-01-01\n---\nx{}";
        let (w, err) = build(
            &[
                ("eleventy.config.js", &config),
                ("src/a.foo", foo),
                (
                    "src/index.njk",
                    "---\ndate: 2020-01-03\n---\n{{ collections | names }}",
                ),
                ("src/p.md", &p),
                ("src/q.md", &q),
                ("src/r.njk", &r),
            ],
            &["p", "q", "r"],
        );
        let strip =
            |s: &Option<String>| s.as_ref().map(|s| s.replace("<p>", "").replace("</p>", ""));
        let w: Vec<_> = w.iter().map(strip).collect();
        refused_or(&w, &eleventy, &err);
    }
}

/// Posts in the folders `a` and `b`, and a computed function `a` with this body, which has `slug`,
/// `on(slug)` (the data of a page) and `data`. `known`: whether 11ty's order of the pages is, which
/// two folders with a JavaScript data file each make it not.
fn computed(
    known: bool,
    body: &str,
    posts: &[(&str, &str)],
    pages: &[&str],
) -> (Vec<Option<String>>, String) {
    let config = format!(
        r#"module.exports = (c) => {{
  c.addFilter("up", (l) => l.sort().join());
  c.addFilter("marks", (l) => l.map((p) => p.data.mark || "").join());
  c.addShortcode("ctxMark", function () {{ return this.ctx.mark; }});
  c.addGlobalData("eleventyComputed.a", () => async function (data) {{
    const all = data.collections.all;
    if (!all.length) return 0;
    const slug = data.page.fileSlug;
    const on = (s) => all.find((p) => p.fileSlug === s).data;
    {body}
    return 1;
  }});
  return {{ dir: {{ input: "src" }} }};
}};
"#
    );
    let tags = "module.exports = { tags: \"post\" };\n";
    let mut files: Vec<(&str, &str)> = vec![("eleventy.config.js", &config)];
    if known {
        files.push(("src/src.11tydata.js", tags));
    } else {
        files.extend([("src/a/a.11tydata.js", tags), ("src/b/b.11tydata.js", tags)]);
    }
    files.extend_from_slice(posts);
    let (written, err) = build(&files, pages);
    let text = |w: Option<String>| w.map(|w| w.replace("<p>", "").replace("</p>", ""));
    (written.into_iter().map(text).collect(), err)
}

const DAYS: [&str; 6] = [
    "---\ndate: 2020-01-01\n---\nx",
    "---\ndate: 2020-01-02\n---\nx",
    "---\ndate: 2020-01-03\n---\nx",
    "---\ndate: 2020-01-04\n---\nx",
    "---\ndate: 2020-01-05\n---\nx",
    "---\ndate: 2020-01-06\n---\nx",
];

/// What computed functions wrote onto pages' data before a later page's is refused stays in 11ty.
#[test]
fn what_computed_functions_wrote_before_a_later_one_is_refused() {
    if !has_node() {
        return;
    }
    let [_, a2, b1, _, b3, b4] = DAYS;
    for known in [true, false] {
        let (w, err) = computed(
            known,
            "if (slug === 'b4') { on('a2').s = new Set(['x']); return 0; } if (slug[0] !== 'l') data.mine = slug;",
            &[
                ("src/a/a1.md", "---\ndate: 2020-01-01\n---\nplain"),
                ("src/a/a2.md", a2),
                ("src/b/b1.md", b1),
                (
                    "src/b/b2.md",
                    "---\ndate: 2020-01-04\nmine: old\n---\n[{{ mine }}]",
                ),
                ("src/b/b3.md", b3),
                ("src/b/b4.md", b4),
            ],
            &["b/b2", "a/a1"],
        );
        refused_or(&w[..1], &["[b2]"], &format!("{known}: {err}"));
        assert_eq!(w[1].as_deref(), Some("plain"), "{known}: {err}");

        let (w, err) = computed(
            known,
            "if (slug[0] === 'b') (on('a1').seen ??= []).push(slug); if (slug === 'b4') on('a2').s = new Set(['x']);",
            &[
                (
                    "src/a/a1.md",
                    "---\ndate: 2020-01-01\n---\n[{{ seen | join: '+' }}]",
                ),
                ("src/a/a2.md", a2),
                ("src/b/b1.md", b1),
                ("src/b/b2.md", DAYS[3]),
                ("src/b/b3.md", b3),
                ("src/b/b4.md", b4),
            ],
            &["a/a1"],
        );
        refused_or(&w, &["[b1+b2+b3+b4]"], &format!("{known}: {err}"));
    }
}

/// The refused call's own writes stay too, whether or not it had waited, and however a page reads
/// them. Pages that don't are written.
#[test]
fn what_a_refused_computed_function_wrote_itself() {
    if !has_node() {
        return;
    }
    let [_, _, b1, b2, ..] = DAYS;
    for known in [true, false] {
        for write in [
            "on('a1').mark = slug;",
            "on('a1').s = new Set(); on('a1').mark = slug;",
            "Object.assign(on('a1'), { mark: slug });",
            "Object.defineProperty(on('a1'), 'mark', { value: slug, enumerable: true });",
        ] {
            // Where the order isn't known, a plain write is followed after a wait too.
            if !known && !write.contains("new Set") && !write.contains("defineProperty") {
                continue;
            }
            let (w, err) = computed(
                known,
                &format!("await null; if (slug === 'b1') {{ {write} }}"),
                &[
                    (
                        "src/a/a1.md",
                        "---\ndate: 2020-01-01\n---\n{{ a }} [{{ mark }}]",
                    ),
                    ("src/a/a2.md", "---\ndate: 2020-01-02\n---\nplain"),
                    ("src/b/b1.md", b1),
                    ("src/b/b2.md", b2),
                    (
                        "src/c.njk",
                        "---\ndate: 2020-01-07\ntags: []\n---\n{{ collections.post | marks }}",
                    ),
                ],
                &["a/a1", "c", "a/a2"],
            );
            let what = format!("{known} {write}: {err}");
            let c = if known { "b1,,,," } else { "b1,,," };
            refused_or(&w[..2], &["1 [b1]", c], &what);
            assert_eq!(w[2].as_deref(), Some("plain"), "{what}");
        }
        // Through the variables of a shortcode, and a list that was there before.
        let (w, err) = computed(
            known,
            "await null; if (slug === 'b1') { on('a1').mark = slug; on('a1').list.push(slug); }",
            &[
                (
                    "src/a/a1.njk",
                    "---\ndate: 2020-01-01\nlist: [x]\n---\n{% ctxMark %}",
                ),
                (
                    "src/a/a2.njk",
                    "---\ndate: 2020-01-02\n---\n{{ collections.post[0].data.list }}",
                ),
                ("src/b/b1.md", b1),
                ("src/b/b2.md", b2),
            ],
            &["a/a1", "a/a2"],
        );
        refused_or(&w, &["b1", "x,b1"], &format!("{known}: {err}"));
    }
}

/// The same where a function or a JavaScript template reads the key, and for what a config
/// collection's callback wrote before it failed.
#[test]
fn a_lost_write_that_javascript_reads() {
    if !has_node() {
        return;
    }
    let computed = r#"c.addGlobalData("eleventyComputed.a", () => async function (data) {
    const all = data.collections.all;
    if (!all.length) return 0;
    const on = (s) => all.find((p) => p.fileSlug === s).data;
    if (data.page.fileSlug === "z") for (const s of "bcdef") { on(s).s = new Set(["x"]); on(s).mark = "new"; }
    return 1;
  });"#;
    let callback = r#"c.addCollection("mine", (api) => {
    const all = api.getAll();
    for (const p of all) if (p.fileSlug !== "z") { p.data.mark = "new"; p.data.s = new Set(["x"]); }
    return all;
  });"#;
    for lost in [computed, callback] {
        let more = format!(
            r#"{lost}
  c.addShortcode("ctxMark", function () {{ return this.ctx.mark; }});
  c.addShortcode("ctxAll", function () {{ return {{ ...this.ctx }}.mark; }});
  c.addShortcode("ctxOther", function () {{ return this.ctx.other; }});"#
        );
        let (w, err) = build_with(
            &more,
            &[
                ("src/b.njk", "---\nother: o\n---\n{% ctxMark %}"),
                ("src/c.njk", "---\nother: o\n---\n{% ctxAll %}"),
                (
                    "src/d.11ty.js",
                    "module.exports = (data) => String(data.mark);\n",
                ),
                ("src/_includes/l.njk", "{% ctxMark %}"),
                ("src/e.njk", "---\nlayout: l.njk\n---\n"),
                ("src/f.njk", "---\nother: o\n---\n{% ctxOther %}"),
                ("src/z.njk", "z"),
            ],
            &["b", "c", "d", "e", "f"],
        );
        refused_or(
            &w[..4],
            &["new", "new", "new", "new"],
            &format!("{lost}: {err}"),
        );
        assert_eq!(w[4].as_deref(), Some("o"), "{lost}: {err}");
    }
}

/// 11ty reads a page's `layout` when it renders, so one that a refused function wrote counts.
#[test]
fn a_layout_a_refused_function_wrote() {
    if !has_node() {
        return;
    }
    let [_, a2, b1, b2, b3, _] = DAYS;
    let files = |own: &'static str| {
        [
            ("src/_includes/one.njk", "one {{ content | safe }}"),
            ("src/_includes/two.njk", "two {{ content | safe }}"),
            ("src/a/a1.md", own),
            ("src/a/a2.md", a2),
            ("src/b/b1.md", b1),
            ("src/b/b2.md", b2),
            ("src/b/b3.md", b3),
            (
                "src/c.njk",
                "---\ndate: 2020-01-07\ntags: []\n---\n{{ collections.post[0].content | safe }}",
            ),
        ]
    };
    for known in [true, false] {
        for own in [
            "---\ndate: 2020-01-01\nlayout: one.njk\n---\nx",
            "---\ndate: 2020-01-01\n---\nx",
        ] {
            let (w, err) = computed(
                known,
                "if (slug === 'b1') on('a1').layout = 'two.njk'; if (slug === 'b2') on('a2').s = new Set(['x']);",
                &files(own),
                &["a/a1", "b/b3", "c"],
            );
            let what = format!("{known} {own}: {err}");
            refused_or(&w[..1], &["two x"], &what);
            assert_eq!(w[1].as_deref(), Some("x"), "{what}");
            assert_eq!(w[2].as_deref(), Some("x"), "{what}");
        }
    }
    // And one that a config collection's callback wrote before it failed.
    let (w, err) = build_with(
        r#"c.addCollection("mine", (api) => {
    const all = api.getAll();
    for (const p of all) if (p.fileSlug === "b") { p.data.layout = "two.njk"; p.data.s = new Set(["x"]); }
    return all;
  });"#,
        &[
            ("src/_includes/two.njk", "two {{ content | safe }}"),
            ("src/b.njk", "x"),
            ("src/d.njk", "x"),
        ],
        &["b", "d"],
    );
    refused_or(&w[..1], &["two x"], &err);
    assert_eq!(w[1].as_deref(), Some("x"), "{err}");
}

/// A computed value that is a template's text calls filters, which may write onto pages too.
#[test]
fn what_a_filter_in_a_computed_text_wrote() {
    if !has_node() {
        return;
    }
    let list = "---\ndate: 2020-01-06\ntags: []\n---\n{{ collections.post | marks }}";
    for known in [true, false] {
        for (filter, text) in [
            (
                "(l) => { l[0].data.mark = 'new'; return 'k'; }",
                "{{ collections.post | markAll }}",
            ),
            (
                "(d) => { d.mark = 'new'; return 'k'; }",
                "{{ collections.post[0].data | markAll }}",
            ),
        ] {
            let more = format!(
                r#"c.addFilter("markAll", {filter});
  c.addFilter("marks", (l) => l.map((p) => p.data.mark || "").join());"#
            );
            let b1 = format!(
                "---\ndate: 2020-01-03\neleventyComputed:\n  k: \"{text}\"\n---\n{{{{ k }}}}"
            );
            let tags = "module.exports = { tags: \"post\" };\n";
            let mut files = vec![
                ("src/a/a1.njk", "---\ndate: 2020-01-01\n---\n[{{ mark }}]"),
                ("src/a/a2.njk", "---\ndate: 2020-01-02\n---\n[{{ mark }}]"),
                ("src/b/b1.njk", b1.as_str()),
                ("src/c.njk", list),
            ];
            if known {
                files.push(("src/src.11tydata.js", tags));
            } else {
                files.extend([("src/a/a.11tydata.js", tags), ("src/b/b.11tydata.js", tags)]);
            }
            let (w, err) = build_with(&more, &files, &["a/a1", "c", "a/a2"]);
            let what = format!("{known} {text}: {err}");
            let c = if known { "new,,," } else { "new,," };
            refused_or(&w[..2], &["[new]", c], &what);
            assert_eq!(w[2].as_deref(), Some("[]"), "{what}");
        }
    }
}

/// A computed function that runs after a refused one finds what that wrote.
#[test]
fn a_computed_function_that_reads_what_a_refused_one_wrote() {
    if !has_node() {
        return;
    }
    let [_, a2, b1, _, _, _] = DAYS;
    let shows = "---\ndate: 2020-01-04\n---\n[{{ a }}]";
    let shows3 = "---\ndate: 2020-01-05\n---\n[{{ a }}]";
    for known in [true, false] {
        for old in ["", "mark: old\n"] {
            let a1 = format!("---\ndate: 2020-01-01\n{old}---\nx");
            let (w, err) = computed(
                known,
                "if (slug === 'b1') { on('a1').s = new Set(['x']); on('a1').mark = slug; }
    if (slug === 'b2') return on('a1').mark;
    if (slug === 'b3') return String(on('a2').mark);",
                &[
                    ("src/a/a1.md", &a1),
                    ("src/a/a2.md", a2),
                    ("src/b/b1.md", b1),
                    ("src/b/b2.md", shows),
                    ("src/b/b3.md", shows3),
                ],
                &["b/b2", "b/b3"],
            );
            let what = format!("{known} {old}: {err}");
            refused_or(&w[..1], &["[b1]"], &what);
            // It reads another page's.
            assert_eq!(w[1].as_deref(), Some("[undefined]"), "{what}");
        }
    }
}

/// A write that Brrrty refuses doesn't end the function in 11ty, so what it writes next counts.
#[test]
fn what_a_function_wrote_after_the_write_it_is_refused_for() {
    if !has_node() {
        return;
    }
    let [a1, _, b1, _, b3, _] = DAYS;
    for known in [true, false] {
        let (w, err) = computed(
            known,
            "if (slug === 'b1') { on('a1').a = 'w'; on('a2').mark = 'm'; on('b2').mark = 'm'; }",
            &[
                ("src/a/a1.md", a1),
                ("src/a/a2.md", "---\ndate: 2020-01-02\n---\n[{{ mark }}]"),
                ("src/b/b1.md", b1),
                ("src/b/b2.md", "---\ndate: 2020-01-04\n---\n[{{ mark }}]"),
                ("src/b/b3.md", b3),
            ],
            &["a/a2", "b/b2", "b/b3"],
        );
        let what = format!("{known}: {err}");
        refused_or(&w[..2], &["[m]", "[m]"], &what);
        // Where the order is known, the last page has the problem.
        if !known {
            assert_eq!(w[2].as_deref(), Some("x"), "{what}");
        }
    }
}

/// The computed value of a refused page isn't known, also where its function wrote onto its data.
#[test]
fn the_computed_value_of_a_refused_page_on_its_item() {
    if !has_node() {
        return;
    }
    let [a1, a2, b1, b2, _, _] = DAYS;
    for known in [true, false] {
        let (w, err) = computed(
            known,
            "if (slug === 'b1') { data.mark = 'm'; data.s = new Set(['x']); return 5; }",
            &[
                ("src/a/a1.md", a1),
                ("src/a/a2.md", a2),
                ("src/b/b1.md", b1),
                ("src/b/b2.md", b2),
                (
                    "src/c.njk",
                    "---\ndate: 2020-01-07\ntags: []\n---\n{% for p in collections.post %}{{ p.data.a }},{% endfor %}",
                ),
            ],
            &["c", "b/b2"],
        );
        let what = format!("{known}: {err}");
        let c = if known { "1,1,5,1,1," } else { "1,1,5,1," };
        refused_or(&w[..1], &[c], &what);
        assert_eq!(w[1].as_deref(), Some("x"), "{what}");
    }
}

const TWO_LISTS: (&str, &str) = (
    "src/_data/nums.json",
    r#"{"list":[3,1,2],"rows":[7,5,6],"free":[9,8]}"#,
);

/// 11ty doesn't stop a page at the call Brrrty refuses, so what the page changes after it counts.
#[test]
fn what_a_page_changes_after_its_first_refused_call() {
    if !has_node() {
        return;
    }
    let up = "{{ nums.list | push9 }}";
    let more = r#"c.addFilter("aMap", () => new Map([[1, 2]]));
  c.addShortcode("sorts", (l) => { l.push(9); return ""; });
  c.addPairedShortcode("around", (text) => text);"#;
    for (ext, body) in [
        ("njk", format!("{up}{{{{ nums.rows | push9 }}}}")),
        ("liquid", format!("{up}{{{{ nums.rows | push9 }}}}")),
        // A shortcode, and one in a loop, a condition or an include.
        ("njk", format!("{up}{{% sorts nums.rows %}}")),
        ("liquid", format!("{up}{{% sorts nums.rows %}}")),
        (
            "njk",
            format!(
                "{{% for x in [1] %}}{{% if x %}}{up}{{% endif %}}{{% endfor %}}{{{{ nums.rows | push9 }}}}"
            ),
        ),
        (
            "njk",
            format!(
                "{{% for x in [1, 2] %}}{{% if x == 1 %}}{up}{{% else %}}{{{{ nums.rows | push9 }}}}{{% endif %}}{{% endfor %}}"
            ),
        ),
        (
            "liquid",
            format!(
                "{{% for x in (1..2) %}}{{% if x == 1 %}}{up}{{% else %}}{{{{ nums.rows | push9 }}}}{{% endif %}}{{% endfor %}}"
            ),
        ),
        ("njk", format!("{up}{{% include \"i.njk\" %}}")),
        (
            "njk",
            format!("{{% block b %}}{up}{{{{ nums.rows | push9 }}}}{{% endblock %}}"),
        ),
        // The first is in a loop's list, or a method.
        (
            "njk",
            "{% for x in nums.list | push9 %}{{ x }}{% endfor %}{{ nums.rows | push9 }}"
                .to_string(),
        ),
        (
            "njk",
            "{{ nums.list.reverse() }}{{ nums.rows | push9 }}".to_string(),
        ),
        // The first is one Brrrty follows until the page shows the list again.
        (
            "njk",
            "{{ nums.list | up }}{{ nums.list }}{{ nums.rows | push9 }}".to_string(),
        ),
        // It is refused for something else.
        ("njk", "{{ 1 | aMap }}{{ nums.rows | push9 }}".to_string()),
        (
            "liquid",
            "{{ 1 | aMap }}{{ nums.rows | push9 }}".to_string(),
        ),
    ] {
        let page = format!("src/a.{ext}");
        let (w, err) = build_with(
            more,
            &[
                TWO_LISTS,
                (&page, &body),
                ("src/_includes/i.njk", "{{ nums.rows | push9 }}"),
                ("src/b.njk", "{{ nums.rows }}"),
                ("src/d.njk", "{{ nums.free }}"),
            ],
            &["a", "b", "d"],
        );
        let what = format!("{ext} {body}: {err}");
        assert_eq!(w[0], None, "{what}");
        refused_or(&w[1..2], &["7,5,6,9"], &what);
        assert_eq!(w[2].as_deref(), Some("9,8"), "{what}");
    }
}

/// A value that isn't there because its call was refused is given to no later one.
#[test]
fn a_refused_calls_value_is_given_to_no_other() {
    if !has_node() {
        return;
    }
    let more = r#"let kept = "";
  c.addFilter("keep", (x) => { kept += `<${x}>`; return ""; });
  c.addFilter("kept", () => kept);
  c.addPairedShortcode("keeps", (x) => { kept += `<${x}>`; return ""; });"#;
    for (ext, body) in [
        ("njk", "{% set x = nums.list | push9 %}{{ x | keep }}"),
        (
            "njk",
            "{% set x %}{{ nums.list | push9 }}{% endset %}{{ x | keep }}",
        ),
        ("njk", "{% keeps %}{{ nums.list | push9 }}{% endkeeps %}"),
        ("njk", "{{ nums.list | push9 | keep }}"),
        (
            "njk",
            "{% macro m() %}{{ nums.list | push9 }}{% endmacro %}{{ m() | keep }}",
        ),
        ("liquid", "{% assign x = nums.list | push9 %}{{ x | keep }}"),
        (
            "liquid",
            "{% capture x %}{{ nums.list | push9 }}{% endcapture %}{{ x | keep }}",
        ),
        ("liquid", "{% keeps %}{{ nums.list | push9 }}{% endkeeps %}"),
    ] {
        let page = format!("src/a.{ext}");
        let (w, err) = build_with(
            more,
            &[
                TWO_LISTS,
                (&page, body),
                ("src/b.njk", "[{{ 1 | kept | safe }}]"),
            ],
            &["a", "b"],
        );
        let what = format!("{ext} {body}: {err}");
        assert_eq!(w[0], None, "{what}");
        assert!(!err.contains("undefined"), "{what}");
        // No later call ran: what one kept would show here.
        assert_eq!(w[1].as_deref(), Some("[]"), "{what}");
    }
}

/// Filters that keep what they were given, for the page `s`.
const SEES: &str = r#"let kept = "", seen = "good", count = 0;
  c.addFilter("push9l", (l) => { l.push(9); return l; });
  c.addFilter("push9t", (l) => { l.push(9); return "t"; });
  c.addFilter("cut", function (l) { count = 1; try { this.env.x; } catch (e) { throw e; } count = 2; return ""; });
  c.addFilter("counted", () => count);
  c.addFilter("keep", (x) => { kept += `<${x}>`; return ""; });
  c.addFilter("kept", () => kept);
  c.addFilter("check", (x) => { if (x === undefined || x === "") seen = "bad"; return ""; });
  c.addFilter("long", (l) => { if (l.length !== 4) seen = "bad"; return ""; });
  c.addFilter("listLong", (o) => { if (o.list.length !== 4) seen = "bad"; return ""; });
  c.addFilter("four", (n) => { if (n !== 4) seen = "bad"; return ""; });
  c.addFilter("two", (n) => { if (n !== 2) seen = "bad"; return ""; });
  c.addFilter("ctxLong", function () { if (this.ctx.nums.list.length !== 4) seen = "bad"; return ""; });
  c.addFilter("mark", (l) => { l[0].data.mark = "new"; return ""; });
  c.addFilter("marked", (l) => { if (l[0].data.mark !== "new") seen = "bad"; return ""; });
  c.addFilter("seen", () => seen);
  c.addPairedShortcode("around", (text) => text);"#;

/// What the refused statement would have set or changed, had it run to its end, is given to no
/// later call as it was before: the render ends there. `s` shows what the calls were given.
#[test]
fn a_statement_that_could_set_something_ends_the_render() {
    if !has_node() {
        return;
    }
    let mut wrong = Vec::new();
    for (ext, body) in [
        // The body that sets it never ran.
        (
            "njk",
            r#"{% if nums.list | push9 %}{% else %}{% set x = "ok" %}{% endif %}{{ x | check }}{{ x | keep }}"#,
        ),
        (
            "njk",
            r#"{% if nums.none %}{% elif nums.list | push9t %}{% set x = "ok" %}{% endif %}{{ x | check }}{{ x | keep }}"#,
        ),
        (
            "njk",
            r#"{% switch nums.list | push9t %}{% case "t" %}{% set x = "ok" %}{% endswitch %}{{ x | check }}{{ x | keep }}"#,
        ),
        (
            "njk",
            r#"{% set x = "start" %}{% for y in nums.list | push9l %}{% set x = y %}{% endfor %}{{ x | keep }}"#,
        ),
        (
            "njk",
            "{% set l = nums.free %}{% if nums.list | push9t %}{% set l = nums.rows %}{% endif %}{{ l | push9 }}",
        ),
        (
            "liquid",
            r#"{% assign t = 1 %}{% for i in (1..1) %}{% assign u = nums.list | push9t %}{% endfor %}{{ u | check }}{{ u | keep }}"#,
        ),
        (
            "liquid",
            r#"{% include "i{{ nums.list | push9 }}" %}{{ x | check }}{{ x | keep }}"#,
        ),
        // A method of the template's own list, or a filter, never ran.
        (
            "njk",
            "{% set l = [] %}{{ l.push(nums.list | push9t) }}{{ l.length | keep }}{{ l[0] | check }}",
        ),
        (
            "njk",
            "{% set l = [] %}{{ (nums.list | push9) ~ l.push(1) }}{{ l[0] | check }}",
        ),
        (
            "njk",
            "{% around %}{{ nums.list | push9 }}{% set x = 1 %}{% endaround %}{{ x | check }}",
        ),
        // The function itself stopped halfway.
        ("njk", "{{ nums.list | cut }}{{ 1 | counted | two }}"),
    ] {
        let page = format!("src/a.{ext}");
        wrong.extend(seen_wrong(&page, body));
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// What the refused call did change isn't there for Brrrty's later calls.
#[test]
fn a_call_that_would_be_given_what_changed_ends_the_render() {
    if !has_node() {
        return;
    }
    let up = "{{ nums.list | push9 }}";
    let mut wrong = Vec::new();
    for ext in ["njk", "liquid"] {
        for later in [
            "{{ nums.list | long }}",
            "{{ nums | listLong }}",
            "{{ 1 | ctxLong }}",
            "{{ nums.list.length | four }}",
            "{{ nums.list | join: \",\" | size | four }}",
            "{% if nums.list[3] %}{% else %}{{ \"\" | check }}{% endif %}",
        ] {
            if later.contains("join:") && ext == "njk" || later.contains("ctx") && ext == "liquid" {
                continue;
            }
            let page = format!("src/a.{ext}");
            wrong.extend(seen_wrong(&page, &format!("{up}{later}")));
        }
        let page = format!("src/a.{ext}");
        let of_a_page = "{{ collections.all | mark }}{{ collections.all | marked }}";
        wrong.extend(seen_wrong(&page, of_a_page));
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// What is wrong in the pages after `page`, whose text is `body`.
fn seen_wrong(page: &str, body: &str) -> Option<String> {
    let (w, err) = build_with(
        SEES,
        &[
            TWO_LISTS,
            (page, body),
            ("src/_includes/i.liquid", "{% assign x = 3 %}"),
            ("src/d.njk", "{{ nums.free }}"),
            ("src/k.njk", "[{{ 1 | kept | safe }}]"),
            ("src/s.njk", "[{{ 1 | seen }}]"),
        ],
        &["a", "d", "k", "s"],
    );
    let want = [None, Some("9,8"), Some("[]"), Some("[good]")];
    let got: Vec<_> = w.iter().map(Option::as_deref).collect();
    (got != want).then(|| format!("{page} {body}: {got:?}\n{err}"))
}

/// Posts in the folders `a` and `b`; `b1`'s computed `k` is this text.
fn computed_text(
    known: bool,
    more: &str,
    text: &str,
    a1: &str,
    pages: &[&str],
) -> (Vec<Option<String>>, String) {
    let b1 = format!("---\ndate: 2020-01-03\neleventyComputed:\n  k: \"{text}\"\n---\n{{{{ k }}}}");
    let tags = "module.exports = { tags: \"post\" };\n";
    let more = format!(
        r#"{more}
  c.addFilter("marks", (l) => l.map((p) => p.data.mark || "").join());"#
    );
    let mut files = vec![
        ("src/a/a1.njk", a1),
        ("src/a/a2.njk", "---\ndate: 2020-01-02\n---\n[{{ mark }}]"),
        ("src/b/b1.njk", b1.as_str()),
        ("src/b/b2.njk", "---\ndate: 2020-01-04\n---\n[{{ mark }}]"),
        ("src/b/b3.njk", "---\ndate: 2020-01-05\n---\nx"),
        (
            "src/c.njk",
            "---\ndate: 2020-01-06\ntags: []\n---\n{{ collections.post | marks }}",
        ),
        (
            "src/d.njk",
            "---\ndate: 2020-01-07\ntags: []\n---\n{{ collections.post[0].url }}",
        ),
    ];
    if known {
        files.push(("src/src.11tydata.js", tags));
    } else {
        files.extend([("src/a/a.11tydata.js", tags), ("src/b/b.11tydata.js", tags)]);
    }
    build_with(&more, &files, pages)
}

const PLAIN_A1: &str = "---\ndate: 2020-01-01\n---\n[{{ mark }}]";

/// The same in a computed text, where the second call is given nothing that the first changed.
#[test]
fn what_a_computed_text_changes_after_its_first_refused_call() {
    if !has_node() {
        return;
    }
    let z = "---\neleventyComputed:\n  k: \"{{ nums.list | push9 }}{{ nums.rows | push9 }}\"\n---\n{{ k }}";
    let (w, err) = posts(
        &[
            TWO_LISTS,
            ("src/a.njk", "{{ nums.list }}"),
            ("src/b.njk", "{{ nums.rows }}"),
            ("src/d.njk", "{{ nums.free }}"),
            ("src/z.njk", z),
        ],
        &["a", "b", "d"],
    );
    refused_or(&w[..2], &["3,1,2,9", "7,5,6,9"], &err);
    assert_eq!(w[2].as_deref(), Some("9,8"), "{err}");
}

/// A filter in a computed text that is handed a list from a page's data, not the page.
#[test]
fn what_a_filter_in_a_computed_text_wrote_to_a_list_of_a_page() {
    if !has_node() {
        return;
    }
    for known in [true, false] {
        let (w, err) = computed_text(
            known,
            r#"c.addFilter("m", (l) => { l.push("new"); return "k"; });"#,
            "{{ collections.post[0].data.mark | m }}",
            "---\ndate: 2020-01-01\nmark: [old]\n---\n[{{ mark }}]",
            &["a/a1", "c", "b/b3"],
        );
        let what = format!("{known}: {err}");
        let c = if known { "old,new,,,," } else { "old,new,,," };
        refused_or(&w[..1], &["[old,new]"], &what);
        assert!(w[1].as_deref().is_none_or(|w| w.starts_with(c)), "{what}");
        assert_eq!(w[2].as_deref(), Some("x"), "{what}");
    }
}

/// A filter in a computed text that reorders a collection.
#[test]
fn a_collection_a_computed_text_reorders() {
    if !has_node() {
        return;
    }
    for known in [true, false] {
        let (w, err) = computed_text(
            known,
            r#"c.addFilter("m", (l) => { l.reverse(); return "k"; });"#,
            "{{ collections.post | m }}",
            PLAIN_A1,
            &["d", "b/b3"],
        );
        let what = format!("{known}: {err}");
        let first = if known { "/d/" } else { "/b/b3/" };
        refused_or(&w[..1], &[first], &what);
        assert_eq!(w[1].as_deref(), Some("x"), "{what}");
    }
}

/// A filter in a computed text that changes a data file's list. 11ty computes every page's data
/// before any renders.
#[test]
fn a_data_files_list_a_computed_text_changes() {
    if !has_node() {
        return;
    }
    for text in [
        "{{ nums.list | push9 }}",
        "{{ nums.list | push9 }}{{ collections.all.length }}",
        "{{ nums.free | push9 }}{{ nums.list | push9 }}",
    ] {
        let z = format!("---\neleventyComputed:\n  k: \"{text}\"\n---\n{{{{ k }}}}");
        let (w, err) = posts(
            &[
                TWO_LISTS,
                ("src/a.njk", "{{ nums.list }}"),
                ("src/b.njk", "{{ nums.rows }}"),
                ("src/z.njk", &z),
            ],
            &["a", "b"],
        );
        let what = format!("{text}: {err}");
        refused_or(&w[..1], &["3,1,2,9"], &what);
        assert_eq!(w[1].as_deref(), Some("7,5,6"), "{what}");
    }
}

/// What later calls of a refused page answer is on no page, so one that follows the order of the
/// calls is no reason to refuse the others.
#[test]
fn a_later_call_that_follows_the_order_refuses_no_other_page() {
    if !has_node() {
        return;
    }
    let (w, err) = build_with(
        r#"let n = 0;
  c.addFilter("pushCounted", (l) => { n++; l.push(9); return ""; });
  c.addFilter("counted", () => n);"#,
        &[
            TWO_LISTS,
            (
                "src/a.njk",
                "{{ nums.list | pushCounted }}{{ 1 | counted }}",
            ),
            ("src/b.njk", "{{ nums.rows }}"),
        ],
        &["a", "b"],
    );
    assert_eq!(w[0], None, "{err}");
    assert_eq!(w[1].as_deref(), Some("7,5,6"), "{err}");
}
