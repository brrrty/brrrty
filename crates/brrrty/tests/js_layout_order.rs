//! Where 11ty adds the pages of a JavaScript layout to its template map. It loads one with
//! `import()`, which takes a number of microtasks and doesn't wait for the disk, so the place is
//! the same in every build. Expected orders from 11ty 3.1.8 on Node 22 and 24, 12 builds each
//! (brrrty#1019).

use std::path::Path;
use std::process::Command;

#[path = "support/node_version.rs"]
mod node_version;

fn has_node() -> bool {
    let ok = Command::new("node").arg("--version").output().is_ok();
    if !ok {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node");
        eprintln!("skipped: no node on PATH");
    }
    ok
}

fn front(layout: &str, dated: bool) -> String {
    let date = if dated { "date: 2020-01-01\n" } else { "" };
    match layout {
        "" => format!("---\n{date}---\nx\n"),
        l => format!("---\n{date}layout: {l}\n---\nx\n"),
    }
}

/// `getAll()`'s input paths, or the build's output when it fails. `pages` are paths and layouts.
fn added(layouts: &[(&str, &str)], pages: &[(&str, &str)]) -> Result<String, String> {
    added_undated(layouts, pages, &[])
}

/// [`added`], where the pages in `undated` have no date: 11ty 3 reads it from the disk.
fn added_undated(
    layouts: &[(&str, &str)],
    pages: &[(&str, &str)],
    undated: &[&str],
) -> Result<String, String> {
    let t = tempfile::tempdir().unwrap();
    let write = |rel: &str, text: &str| {
        let path = t.path().join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    write(
        "eleventy.config.js",
        "module.exports = (c) => {\n  c.addCollection(\"inputs\", (api) => api.getAll().map((p) => p.inputPath));\n};\n",
    );
    write(
        "brrrty.config.rhai",
        "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
    );
    write(
        "list.liquid",
        "---\ndate: 2020-01-01\npermalink: list.txt\neleventyExcludeFromCollections: true\n---\n{% for p in collections.inputs %}{{ p }};{% endfor %}",
    );
    write("_includes/l.md", "<l>{{ content }}</l>\n");
    write("_includes/k.html", "<l>{{ content }}</l>\n");
    write(
        "_includes/m.liquid",
        "---\nlayout: k.html\n---\n<l>{{ content }}</l>\n",
    );
    for (rel, text) in layouts {
        write(&format!("_includes/{rel}"), text);
    }
    for (rel, layout) in pages {
        write(rel, &front(layout, !undated.contains(rel)));
    }
    build(t.path())
}

fn build(site: &Path) -> Result<String, String> {
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(site)
        .output()
        .unwrap();
    if !o.status.success() {
        return Err(format!(
            "{}{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        ));
    }
    Ok(std::fs::read_to_string(site.join("_site/list.txt")).unwrap())
}

const J: &str = "module.exports = (data) => \"<j>\" + data.content + \"</j>\";\n";

#[test]
fn a_page_with_a_javascript_layout_is_added_when_its_import_is_done() {
    if !has_node() {
        return;
    }
    let order = added(
        &[("j.11ty.js", J)],
        &[
            ("a.liquid", "j.11ty.js"),
            ("b.liquid", "l.md"),
            ("c.liquid", "m.liquid"),
            ("d.md", ""),
        ],
    );
    assert_eq!(
        order.as_deref(),
        Ok("./d.md;./b.liquid;./c.liquid;./a.liquid;")
    );
}

#[test]
fn several_javascript_layouts_each_have_their_place() {
    if !has_node() {
        return;
    }
    let child =
        "exports.data = { layout: \"j.11ty.js\" };\nexports.render = (data) => data.content;\n";
    let order = added(
        &[("j.11ty.js", J), ("i.11ty.js", child)],
        &[
            ("a.liquid", "i.11ty.js"),
            ("a2.liquid", "j.11ty.js"),
            ("a3.md", "i.11ty.js"),
            ("b.liquid", "l.md"),
            ("c.liquid", "m.liquid"),
            ("d.md", ""),
        ],
    );
    assert_eq!(
        order.as_deref(),
        Ok("./d.md;./b.liquid;./c.liquid;./a2.liquid;./a.liquid;./a3.md;")
    );
}

const IMPORTS: &str =
    "import h from \"../lib/h.mjs\";\nexport default (data) => h + data.content;\n";
const H: (&str, &str) = ("../lib/h.mjs", "export default \"h\";\n");

/// A module the layout imports makes its load longer, by an amount that isn't known: its pages
/// are last here however long that is.
#[test]
fn a_layout_that_imports_a_module_is_followed_where_its_time_changes_nothing() {
    if !has_node() {
        return;
    }
    let order = added(
        &[("j.11ty.mjs", IMPORTS), H],
        &[
            ("a.liquid", "j.11ty.mjs"),
            ("b.liquid", "l.md"),
            ("c.liquid", "m.liquid"),
            ("d.md", ""),
        ],
    );
    assert_eq!(
        order.as_deref(),
        Ok("./d.md;./b.liquid;./c.liquid;./a.liquid;")
    );
}

/// Beside a page that 11ty adds later than the layout's own file takes, the time of what it
/// imports decides which of the two is first.
#[test]
fn a_layout_that_imports_a_module_is_refused_where_its_time_changes_the_order() {
    if !has_node() {
        return;
    }
    let layouts = |j: (&'static str, &'static str)| {
        [
            j,
            H,
            ("n.liquid", "---\nlayout: m.liquid\n---\n{{ content }}"),
        ]
    };
    let pages = |j: &'static str| [("a.liquid", j), ("e.liquid", "n.liquid"), ("d.md", "")];
    let out = added(&layouts(("j.11ty.mjs", IMPORTS)), &pages("j.11ty.mjs")).expect_err("refused");
    assert!(
        out.contains("a page whose JavaScript layout waits for something as it loads"),
        "{out}"
    );
    // Without the import the place is known.
    let order = added(&layouts(("j.11ty.js", J)), &pages("j.11ty.js"));
    assert_eq!(order.as_deref(), Ok("./d.md;./a.liquid;./e.liquid;"));
}

/// 11ty keeps a layout's import by the millisecond: `j` and `j.11ty.js` nearly always share one,
/// but not in every build.
#[test]
fn a_javascript_layout_with_two_names_is_refused_where_a_second_import_changes_the_order() {
    if !has_node() {
        return;
    }
    let layouts = [("j.11ty.js", J), ("i.11ty.js", J)];
    let out = added(
        &layouts,
        &[
            ("a.liquid", "j.11ty.js"),
            ("b.liquid", "i.11ty.js"),
            ("c.liquid", "j"),
        ],
    )
    .expect_err("refused");
    assert!(
        out.contains("a page whose JavaScript layout is named in two ways"),
        "{out}"
    );
    let order = added(
        &layouts,
        &[("a.liquid", "j.11ty.js"), ("c.liquid", "j"), ("d.md", "")],
    );
    assert_eq!(order.as_deref(), Ok("./d.md;./a.liquid;./c.liquid;"));
}

const UNDATED: [&str; 3] = ["b.liquid", "c.liquid", "d.md"];

/// `a.liquid` with the layout `j`, beside pages without a date.
fn beside_undated(layouts: &[(&str, &str)], j: &str) -> Result<String, String> {
    let pages = [
        ("a.liquid", j),
        ("b.liquid", "l.md"),
        ("c.liquid", "m.liquid"),
        ("d.md", ""),
    ];
    added_undated(layouts, &pages, &UNDATED)
}

/// A timer, a file or the network can take longer than the disk does to give the other pages
/// their dates: 11ty 3.1.8 adds `a.liquid` last in all of these (8 builds each).
#[test]
fn a_layout_that_waits_for_something_outside_is_refused_beside_undated_pages() {
    if !has_node() {
        return;
    }
    const TIMER: &str =
        "await new Promise((r) => setTimeout(r, 200));\nexport default (data) => data.content;\n";
    const FILE: &str = "import fs from \"node:fs/promises\";\nawait fs.readFile(new URL(import.meta.url));\nexport default (data) => data.content;\n";
    const DATA: &str = "module.exports = { data: async () => { await new Promise((r) => setTimeout(r, 200)); return { k: 1 }; }, render: (d) => d.content };\n";
    const CHILD: (&str, &str) = ("n.liquid", "---\nlayout: j.11ty.mjs\n---\n{{ content }}");
    let slow = (
        "../lib/h.mjs",
        "await new Promise((r) => setTimeout(r, 200));\nexport default \"h\";\n",
    );
    // Its `await (...)` is also a call in a script.
    let bare = (
        "../lib/h.mjs",
        "await (new Promise((r) => setTimeout(r, 200)));\n",
    );
    let deep = ("../lib/g.mjs", "export { default } from \"./h.mjs\";\n");
    let through = "import h from \"../lib/g.mjs\";\nexport default (data) => h + data.content;\n";
    let effect = "import \"../lib/h.mjs\";\nexport default (data) => data.content;\n";
    let m = "j.11ty.mjs";
    type Files<'a> = &'a [(&'a str, &'a str)];
    let cases: [(&str, Files<'_>, &str); 8] = [
        ("a timer", &[(m, TIMER)], m),
        ("a file", &[(m, FILE)], m),
        ("data", &[("j.11ty.js", DATA)], "j.11ty.js"),
        ("a parent", &[(m, TIMER), CHILD], "n.liquid"),
        ("an import", &[(m, IMPORTS), slow], m),
        ("an import's import", &[(m, through), deep, slow], m),
        ("an import without exports", &[(m, effect), bare], m),
        (
            "a parent's import",
            &[(m, IMPORTS), slow, CHILD],
            "n.liquid",
        ),
    ];
    for (what, layouts, j) in cases {
        let out = beside_undated(layouts, j).expect_err(what);
        assert!(
            out.contains("a page whose JavaScript layout waits for something as it loads"),
            "{what}: {out}"
        );
    }
    // The layout's own undated page comes after its dated one, but where among the rest?
    let out = added_undated(
        &[(m, TIMER)],
        &[("a.liquid", m), ("a2.liquid", m), ("d.md", "")],
        &["a.liquid", "d.md"],
    )
    .expect_err("refused");
    assert!(
        out.contains("a page whose JavaScript layout waits"),
        "{out}"
    );
    // With every date known its pages are last, however long it waits.
    let order = added(&[(m, TIMER)], &[("a.liquid", m), ("d.md", "")]);
    assert_eq!(order.as_deref(), Ok("./d.md;./a.liquid;"));
}

/// Importing takes microtasks only, whatever is imported, so undated pages still come last.
#[test]
fn a_layout_that_only_imports_is_followed_beside_undated_pages() {
    if !has_node() {
        return;
    }
    if node_version::older_than(
        22,
        15,
        "what an ES module imports is only seen by a module load hook",
    ) {
        return;
    }
    let all = "import h from \"../lib/h.mjs\";\nimport c from \"../lib/c.cjs\";\nimport { sep } from \"node:path\";\nimport p from \"some-package\";\nexport default (data) => h + c + sep + p + data.content;\n";
    let order = beside_undated(
        &[
            ("j.11ty.mjs", all),
            (
                "../lib/h.mjs",
                "import \"./i.mjs\";\nexport default \"h\";\n",
            ),
            // Awaits in a function, which importing doesn't run.
            (
                "../lib/i.mjs",
                "import \"./h.mjs\";\nexport const f = async () => { await 1; };\n",
            ),
            ("../lib/c.cjs", "module.exports = \"c\";\n"),
            (
                "../node_modules/some-package/package.json",
                "{ \"name\": \"some-package\", \"exports\": { \"import\": \"./i.mjs\", \"require\": \"./r.cjs\" } }",
            ),
            (
                "../node_modules/some-package/i.mjs",
                "export default \"p\";\n",
            ),
            (
                "../node_modules/some-package/r.cjs",
                "module.exports = 1;\n",
            ),
        ],
        "j.11ty.mjs",
    );
    assert_eq!(
        order.as_deref(),
        Ok("./a.liquid;./d.md;./b.liquid;./c.liquid;")
    );
}

/// A JavaScript data file may wait for something too, and then its pages race with the layout's.
/// One that doesn't changes nothing for a layout that doesn't either (11ty 3.1.8, 8 builds).
#[test]
fn a_layout_that_waits_is_refused_beside_a_javascript_data_file() {
    if !has_node() {
        return;
    }
    let wait =
        "await new Promise((r) => setTimeout(r, 200));\nexport default (data) => data.content;\n";
    let data = ("../e.11tydata.js", "module.exports = { k: 1 };\n");
    let pages = |j| [("a.liquid", j), ("d.md", ""), ("e.md", "")];
    let out = added(&[("j.11ty.mjs", wait), data], &pages("j.11ty.mjs")).expect_err("refused");
    assert!(
        out.contains("a page whose JavaScript layout waits"),
        "{out}"
    );
    let order = added(&[("j.11ty.js", J), data], &pages("j.11ty.js"));
    assert_eq!(order.as_deref(), Ok("./d.md;./e.md;./a.liquid;"));
}

/// `e.11tydata.mjs`, which applies to `e.md` alone, beside a page with a layout and one without.
fn added_with_data(extra: &[(&str, &str)]) -> Result<String, String> {
    added(extra, &[("b.liquid", "l.md"), ("d.md", ""), ("e.md", "")])
}

const DATA: &str = "../e.11tydata.mjs";
const TIMER: &str = "await new Promise((r) => setTimeout(r, 200));\n";

/// 11ty adds the pages of a data file that waits as it loads after all the others (`d b e`),
/// so the order a file that doesn't wait gives would be wrong (brrrty#1498).
#[test]
fn a_data_file_that_waits_as_it_loads_is_not_given_a_place() {
    if !has_node() {
        return;
    }
    let top = format!("{TIMER}export default {{ k: 1 }};\n");
    let imported = "import h from \"./lib/h.mjs\";\nexport default { k: h };\n";
    let h = format!("{TIMER}export default 1;\n");
    let function = format!("export default async () => {{ {TIMER}return {{ k: 1 }}; }};\n");
    for files in [
        vec![(DATA, top.as_str())],
        vec![(DATA, imported), ("../lib/h.mjs", h.as_str())],
        vec![(DATA, function.as_str())],
    ] {
        match added_with_data(&files) {
            Ok(order) => assert_eq!(order, "./d.md;./b.liquid;./e.md;", "{files:?}"),
            Err(said) => assert!(said.contains("that waits"), "{files:?}: {said}"),
        }
    }
}

#[test]
fn a_data_file_that_does_not_wait_keeps_its_place() {
    if !has_node() {
        return;
    }
    let plain = "export default { k: 1 };\n";
    let imports = "import h from \"./lib/h.mjs\";\nexport default { k: h };\n";
    let inside = "export default async () => ({ k: await Promise.resolve(1) });\n";
    for files in [
        vec![(DATA, plain)],
        vec![(DATA, imports), H],
        vec![(DATA, inside)],
        vec![("../e.11tydata.cjs", "module.exports = { k: 1 };\n")],
        vec![("../e.11tydata.js", "module.exports = { k: 1 };\n")],
        // Packages: one that only `import` finds, one with a file for each way, one with neither.
        vec![
            (
                DATA,
                "import a from \"only\";\nimport b from \"@s/both/sub\";\nimport c from \"old\";\nexport default { k: a + b + c };\n",
            ),
            (
                "../node_modules/only/package.json",
                r#"{ "name": "only", "type": "module", "exports": { "import": "./o.js" } }"#,
            ),
            ("../node_modules/only/o.js", "export default 1;\n"),
            (
                "../node_modules/@s/both/package.json",
                r#"{ "name": "@s/both", "exports": { "./sub": { "require": "./s.cjs", "import": { "node": "./s.mjs" } } } }"#,
            ),
            ("../node_modules/@s/both/s.cjs", "module.exports = 1;\n"),
            ("../node_modules/@s/both/s.mjs", "export default 1;\n"),
            ("../node_modules/old/index.js", "module.exports = 1;\n"),
        ],
    ] {
        assert_eq!(
            added_with_data(&files).as_deref(),
            Ok("./d.md;./e.md;./b.liquid;"),
            "{files:?}"
        );
    }
}

#[test]
fn a_data_file_that_waits_is_built_where_nothing_shows_the_order() {
    if !has_node() {
        return;
    }
    let top = format!("{TIMER}export default {{ k: 7 }};\n");
    let list = "---\ndate: 2020-01-01\npermalink: list.txt\neleventyExcludeFromCollections: true\n---\n{{ collections.all.size }}";
    let config = ("../eleventy.config.js", "module.exports = () => {};\n");
    assert_eq!(
        added_with_data(&[(DATA, top.as_str()), ("../list.liquid", list), config]).as_deref(),
        Ok("3")
    );
}

/// The same pages in `src`, with data files of that folder.
fn added_in_src(data: &[(&str, &str)]) -> Result<String, String> {
    let list = "---\ndate: 2020-01-01\npermalink: list.txt\neleventyExcludeFromCollections: true\n---\n{% for p in collections.inputs %}{{ p }};{% endfor %}";
    let mut files = vec![
        (
            "../eleventy.config.js",
            "module.exports = (c) => {\n  c.addCollection(\"inputs\", (api) => api.getAll().map((p) => p.inputPath));\n  return { dir: { input: \"src\" } };\n};\n",
        ),
        ("../src/_includes/l.md", "<l>{{ content }}</l>\n"),
        ("../src/list.liquid", list),
    ];
    files.extend(data);
    added(
        &files,
        &[("src/b.liquid", "l.md"), ("src/d.md", ""), ("src/e.md", "")],
    )
}

/// A file is imported once, so a top-level `await` holds all its pages up together: where that is
/// every page, the order is the one a file that doesn't wait gives (8 of 8 builds on 11ty 3.1.8,
/// Node 18 to 24).
#[test]
fn a_data_file_that_waits_as_it_loads_and_covers_every_page_moves_none() {
    if !has_node() {
        return;
    }
    let top = format!("{TIMER}export default {{ k: 1 }};\n");
    let all = ("../src/src.11tydata.mjs", top.as_str());
    let own = ("../src/e.11tydata.mjs", "export default { j: 1 };\n");
    for files in [vec![all], vec![all, own]] {
        assert_eq!(
            added_in_src(&files).as_deref(),
            Ok("./src/d.md;./src/e.md;./src/b.liquid;"),
            "{files:?}"
        );
    }
}

/// A function is called for each page, and 11ty adds each when its own call is done.
#[test]
fn a_data_file_whose_function_waits_is_refused_even_if_it_covers_every_page() {
    if !has_node() {
        return;
    }
    let function = format!("export default async () => {{ {TIMER}return {{ k: 1 }}; }};\n");
    let both = format!("{TIMER}{function}");
    for data in [function, both] {
        let said = added_in_src(&[("../src/src.11tydata.mjs", data.as_str())]).unwrap_err();
        assert!(said.contains("that waits"), "{data}: {said}");
    }
}

/// A config that adds `.foo` data files, with `parser` and its other options.
fn adds_foo(parser: &str) -> String {
    format!(
        "module.exports = (c) => {{\n  c.addDataExtension(\"foo\", {{ parser: {parser} }});\n  c.addCollection(\"inputs\", (api) => api.getAll().map((p) => p.inputPath));\n  return {{ dir: {{ input: \"src\" }} }};\n}};\n"
    )
}

const SLEEP: &str = "await new Promise((r) => setTimeout(r, 200));";

/// 11ty calls an added format's parser for each template and adds each when its own call is done
/// (brrrty#1739): `d b e` on 11ty 3.1.8, Node 18 to 24.
#[test]
fn a_data_file_whose_parser_waits_is_not_given_a_place() {
    if !has_node() {
        return;
    }
    let timer = format!("async () => {{ {SLEEP} return {{ k: 1 }}; }}");
    let reads = "async (path) => ({ k: await require(\"node:fs\").promises.readFile(path, \"utf8\") }), read: false";
    let returns = "() => new Promise((r) => setTimeout(() => r({ k: 1 }), 200))";
    for parser in [timer.as_str(), reads, returns] {
        let config = adds_foo(parser);
        // One file for one page, and one that covers every page.
        for file in ["../src/e.11tydata.foo", "../src/src.11tydata.foo"] {
            match added_in_src(&[("../eleventy.config.js", config.as_str()), (file, "1\n")]) {
                Ok(order) => assert_eq!(
                    order, "./src/d.md;./src/b.liquid;./src/e.md;",
                    "{parser} {file}"
                ),
                Err(said) => assert!(said.contains("that waits"), "{parser} {file}: {said}"),
            }
        }
    }
}

#[test]
fn a_data_file_whose_parser_does_not_wait_keeps_its_place() {
    if !has_node() {
        return;
    }
    for parser in [
        "async () => ({ k: 1 })",
        "() => ({ k: 1 })",
        "async () => ({ k: await Promise.resolve(1) })",
        "async () => ({ k: 1 }), read: false",
    ] {
        let config = adds_foo(parser);
        let config = ("../eleventy.config.js", config.as_str());
        // The second pair of files covers different pages, which is no clash where neither waits.
        for files in [
            vec![config, ("../src/e.11tydata.foo", "1\n")],
            vec![
                config,
                ("../src/d.11tydata.foo", "1\n"),
                ("../src/e.11tydata.foo", "1\n"),
            ],
        ] {
            assert_eq!(
                added_in_src(&files).as_deref(),
                Ok("./src/d.md;./src/e.md;./src/b.liquid;"),
                "{parser} {files:?}"
            );
        }
    }
}
