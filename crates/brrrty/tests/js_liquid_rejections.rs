//! A Liquid filter whose promise rejects. In LiquidJS 9.42.0 to 10.9.0 the reason becomes the
//! filter's value (`toPromise` catches it on a generator's last step), so the page prints it; in
//! older and newer versions it fails the build (#1354). Expected output is real 11ty's: 1.0.2 with
//! 9.32.0, 9.41.0, 9.42.0 and 9.43.0, and 2.0.1 with 10.8.3, 10.9.0 and 10.9.1.

use std::fs;
use std::path::Path;
use std::process::Command;

const ELEVENTY: &str = "node_modules/@11ty/eleventy/package.json";
const LIQUIDJS: &str = "node_modules/liquidjs/package.json";
const NESTED: &str = "node_modules/@11ty/eleventy/node_modules/liquidjs/package.json";

const CONFIG: &str = r#"
class Odd extends Error { constructor(m) { super(m); this.name = "Odd"; this.code = 7; } }
const why = {
  error: () => new Error("a <b> & c"),
  type: () => { try { return missing; } catch (e) { return e; } },
  odd: () => new Odd("odd one"),
  empty: () => new Error(""),
  text: () => "just text",
  zero: () => 0,
  no: () => false,
  nothing: () => undefined,
  object: () => ({ a: 1, message: "m" }),
  list: () => [1, [2, 3], "x"],
};
module.exports = function (c) {
  c.addFilter("rejects", async (v) => { throw why[v](); });
  c.addFilter("returns", (v) => Promise.reject(why[v]()));
  c.addLiquidFilter("late", (v) => new Promise((_, no) => setTimeout(() => no(why[v]()), 5)));
  c.addFilter("ok", async (v) => v + "!");
  c.addFilter("throws", (v) => { throw why[v](); });
  c.addShortcode("code", async (v) => { throw why[v](); });
};
"#;

fn has_node() -> bool {
    let ok = Command::new("node").arg("--version").output().is_ok();
    if !ok {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node");
        eprintln!("skipped: no node on PATH");
    }
    ok
}

/// Builds `pages` with the LiquidJS `installed` (`package.json` path and version). The site, whose
/// pages are in `_site`, whether the build passed, and what it said.
fn build(installed: &[(&str, &str)], pages: &[(&str, &str)]) -> (tempfile::TempDir, bool, String) {
    let t = tempfile::tempdir().unwrap();
    let write = |rel: &str, body: &str| {
        let p = t.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    };
    write(
        "brrrty.config.rhai",
        "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
    );
    write("eleventy.config.js", CONFIG);
    write(ELEVENTY, r#"{"version":"2.0.1"}"#);
    for (at, version) in installed {
        write(at, &format!("{{\"version\":\"{version}\"}}"));
    }
    for (rel, body) in pages {
        write(&format!("src/{rel}"), body);
    }
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .args(["build", "--input", "src"])
        .env_remove("BRRRTY_NODE")
        .env_remove("SOURCE_DATE_EPOCH")
        .output()
        .expect("run brrrty");
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    (t, o.status.success(), said)
}

fn read(root: &Path, page: &str, said: &str) -> String {
    fs::read_to_string(root.join("_site").join(page)).unwrap_or_else(|e| panic!("{e}\n{said}"))
}

#[test]
fn liquidjs_9_42_0_to_10_9_0_prints_why_the_filter_rejected() {
    if !has_node() {
        return;
    }
    let cases = [
        ("error", "Error: a <b> & c"),
        ("type", "ReferenceError: missing is not defined"),
        ("odd", "Odd: odd one"),
        ("empty", "Error"),
        ("text", "just text"),
        ("zero", "0"),
        ("no", "false"),
        ("nothing", ""),
        ("object", "[object Object]"),
        ("list", "123x"),
    ];
    let mut page = String::new();
    let mut expected = String::new();
    for (name, shown) in cases {
        page += &format!(
            "{{% assign v = \"{name}\" | rejects %}}[{{{{ v }}}}] [{{{{ \"{name}\" | returns }}}}] [{{{{ \"{name}\" | late }}}}]{{% if v %}}y{{% else %}}n{{% endif %}}\n"
        );
        let truthy = if ["no", "nothing"].contains(&name) {
            "n"
        } else {
            "y"
        };
        expected += &format!("[{shown}] [{shown}] [{shown}]{truthy}\n");
    }
    for version in ["9.42.0", "9.43.0", "10.8.3", "10.9.0"] {
        let (t, ok, said) = build(
            &[(LIQUIDJS, version)],
            &[
                ("a.liquid", page.as_str()),
                ("b.md", "_{{ \"type\" | rejects }} helped_\n"),
                ("c.liquid", "{{ \"text\" | rejects | upcase | ok }}"),
            ],
        );
        assert!(ok, "{version}: {said}");
        assert_eq!(read(t.path(), "a/index.html", &said), expected, "{version}");
        assert_eq!(
            read(t.path(), "b/index.html", &said),
            "<p><em>ReferenceError: missing is not defined helped</em></p>\n",
            "{version}"
        );
        assert_eq!(read(t.path(), "c/index.html", &said), "JUST TEXT!");
    }
}

#[test]
fn a_rejected_filter_fails_the_build_in_any_other_liquidjs() {
    if !has_node() {
        return;
    }
    let pages = [("a.liquid", "{{ \"type\" | rejects }}")];
    for installed in [
        &[(LIQUIDJS, "9.32.0")][..],
        &[(LIQUIDJS, "9.41.0")],
        &[(LIQUIDJS, "10.9.1")],
        &[(LIQUIDJS, "10.31.2")],
        &[],
    ] {
        let (t, ok, said) = build(installed, &pages);
        assert!(!ok, "{installed:?}: {said}");
        assert!(said.contains("missing is not defined"), "{said}");
        assert!(!t.path().join("_site/a/index.html").exists(), "{said}");
    }
}

/// Node takes the `liquidjs` nearest to 11ty, not the site's own dependency.
#[test]
fn the_liquidjs_nested_in_11ty_wins() {
    if !has_node() {
        return;
    }
    let pages = [("a.liquid", "{{ \"type\" | rejects }}")];
    let (_t, ok, said) = build(&[(LIQUIDJS, "10.31.2"), (NESTED, "10.8.3")], &pages);
    assert!(ok, "{said}");
    let (_t, ok, said) = build(&[(LIQUIDJS, "10.8.3"), (NESTED, "10.31.2")], &pages);
    assert!(!ok, "{said}");
}

/// Those versions of LiquidJS only catch a filter's rejection: not what a filter throws before it returns, nor
/// a shortcode's. Nunjucks fails on the same filter's, whichever page runs it first.
#[test]
fn a_liquidjs_that_prints_rejections_fails_on_any_other_error() {
    if !has_node() {
        return;
    }
    for (page, body) in [
        ("z.liquid", "{{ \"type\" | throws }}"),
        ("z.liquid", "{% code \"type\" %}"),
        ("z.njk", "{{ \"type\" | rejects }}"),
    ] {
        let (t, ok, said) = build(
            &[(LIQUIDJS, "10.8.3")],
            &[("a.liquid", "{{ \"type\" | rejects }}"), (page, body)],
        );
        assert!(!ok, "{body}: {said}");
        assert!(said.contains("missing is not defined"), "{body}: {said}");
        assert!(!t.path().join("_site/z/index.html").exists(), "{said}");
    }
}

/// What Brrrty can't read of the error is refused, never written wrong.
#[test]
fn reading_a_part_of_the_error_is_refused() {
    if !has_node() {
        return;
    }
    let (t, ok, said) = build(
        &[(LIQUIDJS, "10.8.3")],
        &[(
            "a.liquid",
            "{% assign v = \"type\" | rejects %}{{ v.message }}",
        )],
    );
    assert!(!ok, "{said}");
    assert!(!t.path().join("_site/a/index.html").exists(), "{said}");
}
