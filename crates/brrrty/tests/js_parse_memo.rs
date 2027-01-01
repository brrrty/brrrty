//! What parsing the config's files found is kept in the user's cache folder, so the next build
//! doesn't parse the ones that haven't changed (#1086).

use std::fs;
use std::path::Path;
use std::process::Command;

/// Whether the worker freezes at all: it needs the module load hooks.
fn has_node() -> bool {
    let has = Command::new("node")
        .args([
            "-p",
            "typeof require('node:module').registerHooks === 'function'",
        ])
        .output()
        .is_ok_and(|o| o.stdout.starts_with(b"true"));
    if !has {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node 22.15");
        eprintln!("skipped: no Node with module hooks on PATH");
    }
    has
}

/// Not in strict mode, and with a `this` that needs a check.
const LIB: &str = r#"const tail = require("./tail.js");
module.exports = function (s) {
  const box = { me() { return this; } };
  return s.toUpperCase() + tail + (box.me() === box ? "?" : "");
};
"#;

fn site() -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    for (rel, body) in [
        (
            "eleventy.config.js",
            "const shout = require('./lib/shout.js');\nmodule.exports = (c) => { c.addFilter('shout', shout); };\n",
        ),
        ("lib/shout.js", LIB),
        ("lib/tail.js", "module.exports = '!';\n"),
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        ("index.njk", "{{ 'a' | shout }}\n"),
    ] {
        let file = t.path().join(rel);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, body).unwrap();
    }
    t
}

/// Build the site; how many files were parsed to look ahead of the config, and the page.
fn build(dir: &Path, cache: &Path) -> (usize, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(dir)
        .args(["build", "--no-order-check"])
        .env("XDG_CACHE_HOME", cache)
        .env("BRRRTY_JS_TRACE", "1")
        .env("BRRRTY_JS_EXPORTS", "freeze")
        .env_remove("BRRRTY_NODE")
        .output()
        .expect("run brrrty");
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(o.status.success(), "{err}");
    let line = err
        .lines()
        .find(|l| l.contains("looked ahead of the config"))
        .unwrap_or_else(|| panic!("{err}"));
    let parses = line
        .split_once(" ms, ")
        .and_then(|(_, rest)| rest.split_once(" parses"))
        .and_then(|(n, _)| n.parse().ok())
        .unwrap_or_else(|| panic!("{line}"));
    (
        parses,
        fs::read_to_string(dir.join("_site/index.html")).unwrap(),
    )
}

#[test]
fn a_later_build_parses_only_the_files_that_changed() {
    if !has_node() {
        return;
    }
    let (t, cache) = (site(), tempfile::tempdir().unwrap());
    let (first, page) = build(t.path(), cache.path());
    assert!(first > 0);
    let (second, again) = build(t.path(), cache.path());
    assert_eq!(second, 0, "the second build");
    assert_eq!(again, page);
    let changed = LIB.replace("toUpperCase", "toLowerCase");
    fs::write(t.path().join("lib/shout.js"), changed).unwrap();
    let (third, page) = build(t.path(), cache.path());
    assert!(third > 0 && third < first, "{third} of {first}");
    assert_eq!(page, "a!?\n");
}

#[test]
fn a_kept_result_that_doesnt_fit_the_file_is_left_alone() {
    if !has_node() {
        return;
    }
    let (t, cache) = (site(), tempfile::tempdir().unwrap());
    let (first, page) = build(t.path(), cache.path());
    let folder = cache.path().join("brrrty/parse-memo");
    let kept: Vec<_> = fs::read_dir(&folder)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    let [kept] = &kept[..] else {
        panic!("{kept:?}")
    };
    for text in ["{", "null", "{\"stamp\":1}"] {
        fs::write(kept, text).unwrap();
        assert_eq!(
            build(t.path(), cache.path()),
            (first, page.clone()),
            "{text}"
        );
    }
    // Places that aren't where the file has `this`.
    let text = fs::read_to_string(kept).unwrap();
    assert!(text.contains("\"e\":["), "{text}");
    fs::write(kept, text.replace("\"e\":[", "\"e\":[1,")).unwrap();
    let (parses, again) = build(t.path(), cache.path());
    assert!(parses > 0);
    assert_eq!(again, page);
}
