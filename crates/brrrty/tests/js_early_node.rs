//! Node takes tens of milliseconds to start, so it starts while Brrrty still reads its own config,
//! when that looks like one that runs the 11ty config (brrrty#1337).

use std::fs;
use std::process::{Command, Output};

fn has_node() -> bool {
    let ok = Command::new("node").arg("--version").output().is_ok();
    if !ok {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node");
        eprintln!("skipped: no node on PATH");
    }
    ok
}

/// A build of a site with `rhai` as Brrrty's config, whose 11ty config leaves a file as it runs.
fn build(rhai: &str, args: &[&str]) -> (tempfile::TempDir, Output, String) {
    let t = tempfile::tempdir().unwrap();
    for (rel, body) in [
        ("brrrty.config.rhai", rhai),
        (
            "eleventy.config.js",
            "require(\"node:fs\").writeFileSync(\"ran.txt\", \"yes\");\nmodule.exports = (c) => { c.addFilter(\"up\", (s) => s.toUpperCase()); };\n",
        ),
        ("package.json", "{\"type\":\"commonjs\"}"),
        ("a.md", "{{ \"x\" | upcase }}\n"),
    ] {
        fs::write(t.path().join(rel), body).unwrap();
    }
    let out = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .arg("build")
        .args(args)
        .env_remove("BRRRTY_NODE")
        .env("BRRRTY_JS_TRACE", "1")
        .output()
        .expect("run brrrty");
    let err = String::from_utf8_lossy(&out.stderr).into_owned();
    (t, out, err)
}

const STARTING: &str = "phase: Node being started";

#[test]
fn node_starts_while_brrrtys_config_is_read() {
    if !has_node() {
        return;
    }
    let (t, out, err) = build("config.set_js_config(\"node\");\n", &[]);
    assert!(out.status.success(), "{err}");
    let read = err.find("phase: Brrrty's config read").expect("the phase");
    let starting = err.find(STARTING).expect("the phase");
    assert!(starting < read, "{err}");
    assert_eq!(err.matches(STARTING).count(), 1, "{err}");
    assert!(t.path().join("ran.txt").exists());
}

/// Its text only looks as if it did: none of the site's code runs.
#[test]
fn a_node_started_for_nothing_runs_none_of_the_sites_code() {
    if !has_node() {
        return;
    }
    let (t, out, err) = build("// config.set_js_config(\"node\");\n", &[]);
    assert!(out.status.success(), "{err}");
    assert!(err.contains(STARTING), "{err}");
    assert!(!t.path().join("ran.txt").exists());
    let page = fs::read_to_string(t.path().join("_site/a/index.html")).unwrap();
    assert_eq!(page, "<p>X</p>\n");

    let (t, out, err) = build("config.set_js_config(\"node\");\nnonsense(;\n", &[]);
    assert!(!out.status.success(), "{err}");
    assert!(!t.path().join("ran.txt").exists());
}

/// A flag wins over what the config says.
#[test]
fn a_flag_against_it_starts_no_node() {
    if !has_node() {
        return;
    }
    let (t, _, err) = build("config.set_js_config(\"node\");\n", &["--js-config=off"]);
    assert!(!err.contains(STARTING), "{err}");
    assert!(!t.path().join("ran.txt").exists());
}
