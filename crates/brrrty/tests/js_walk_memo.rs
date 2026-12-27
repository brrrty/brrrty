//! That a folder's builds walk the data files' values is kept in the user's cache folder, so
//! the next build doesn't look through the config's files to find it out again (#1185).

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

/// `node:vm` rules out freezing.
const CONFIG: &str = r#"const vm = require("node:vm");
module.exports = (c) => {
  c.addFilter("shout", (s) => s.toUpperCase());
};
"#;

fn site() -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    for (rel, body) in [
        ("eleventy.config.js", CONFIG),
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        ("index.njk", "{{ 'a' | shout }}\n"),
    ] {
        fs::write(t.path().join(rel), body).unwrap();
    }
    t
}

/// Build the site; whether the worker looked ahead of the config.
fn looks_ahead(dir: &Path, cache: &Path, env: &[(&str, &str)]) -> bool {
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(dir)
        .arg("build")
        .env("XDG_CACHE_HOME", cache)
        .env("BRRRTY_JS_TRACE", "1")
        .env_remove("BRRRTY_NODE")
        .env_remove("BRRRTY_JS_EXPORTS")
        .envs(env.iter().copied())
        .output()
        .expect("run brrrty");
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(o.status.success(), "{err}");
    assert_eq!(
        fs::read_to_string(dir.join("_site/index.html")).unwrap(),
        "A\n"
    );
    err.contains("looked ahead of the config")
}

#[test]
fn a_later_build_of_a_walking_site_doesnt_look_ahead() {
    if !has_node() {
        return;
    }
    let (t, cache) = (site(), tempfile::tempdir().unwrap());
    let looks = || looks_ahead(t.path(), cache.path(), &[]);
    assert!(looks(), "the first build");
    assert!(!looks(), "the second build");
    // Now and then it looks again, then walks for twice as long.
    assert!(looks(), "the third build");
    assert!(!looks(), "the fourth build");
    assert!(!looks(), "the fifth build");
    assert!(looks(), "the sixth build");
}

#[test]
fn a_changed_config_or_lockfile_makes_it_look_again() {
    if !has_node() {
        return;
    }
    let (t, cache) = (site(), tempfile::tempdir().unwrap());
    let looks = || looks_ahead(t.path(), cache.path(), &[]);
    assert!(looks());
    fs::write(
        t.path().join("eleventy.config.js"),
        format!("{CONFIG}// changed\n"),
    )
    .unwrap();
    assert!(looks(), "after the config changed");
    assert!(!looks());
    fs::write(t.path().join("package-lock.json"), "{}\n").unwrap();
    assert!(looks(), "after a lockfile appeared");
    assert!(!looks());
    fs::write(t.path().join("package-lock.json"), "{ }\n").unwrap();
    assert!(looks(), "after the lockfile changed");
}

/// Asking for the walk says nothing about the site.
#[test]
fn a_walk_the_user_asked_for_isnt_kept() {
    if !has_node() {
        return;
    }
    let (t, cache) = (site(), tempfile::tempdir().unwrap());
    looks_ahead(t.path(), cache.path(), &[("BRRRTY_JS_EXPORTS", "walk")]);
    assert!(looks_ahead(t.path(), cache.path(), &[]));
}

/// A build writes only its output in the project.
#[test]
fn nothing_is_kept_in_the_project() {
    if !has_node() {
        return;
    }
    let t = site();
    let inside = t.path().join(".cache");
    assert!(looks_ahead(t.path(), &inside, &[]));
    assert!(!inside.exists());
}
