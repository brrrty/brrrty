//! Where 11ty adds the pages of a JavaScript layout to its template map. It loads one with
//! `import()`, which takes a number of microtasks and doesn't wait for the disk, so the place is
//! the same in every build. Expected orders from 11ty 3.1.8 on Node 22 and 24, 12 builds each
//! (brrrty#1019).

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

fn front(layout: &str) -> String {
    match layout {
        "" => "---\ndate: 2020-01-01\n---\nx\n".to_string(),
        l => format!("---\ndate: 2020-01-01\nlayout: {l}\n---\nx\n"),
    }
}

/// `getAll()`'s input paths, or the build's output when it fails. `pages` are paths and layouts.
fn added(layouts: &[(&str, &str)], pages: &[(&str, &str)]) -> Result<String, String> {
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
        write(rel, &front(layout));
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
