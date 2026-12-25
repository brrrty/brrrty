//! The worker keeps Node's compile cache in the user's cache folder, so a later build doesn't
//! compile the config and its dependencies again: compiling is most of what loading them costs.

use std::fs;
use std::path::Path;
use std::process::Command;

/// `module.enableCompileCache` came with Node 22.1.
fn has_node() -> bool {
    let has = Command::new("node")
        .args([
            "-p",
            "typeof require('node:module').enableCompileCache === 'function'",
        ])
        .output()
        .is_ok_and(|o| o.stdout.starts_with(b"true"));
    if !has {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node 22.1");
        eprintln!("skipped: no Node with a compile cache on PATH");
    }
    has
}

const CONFIG: &str = r#"const lib = require("./lib.js");
module.exports = (c) => {
  c.addFilter("lib", lib);
  c.addFilter("cacheEnv", () => Object.keys(process.env).filter((k) => k.includes("COMPILE_CACHE")).join());
};
"#;

fn site() -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    for (rel, body) in [
        ("eleventy.config.js", CONFIG),
        ("lib.js", "module.exports = (s) => s.toUpperCase();\n"),
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        ("index.njk", "{{ 'a' | lib }}[{{ '' | cacheEnv }}]\n"),
    ] {
        fs::write(t.path().join(rel), body).unwrap();
    }
    t
}

/// Build the site with `cache` as the user's cache folder; the page written.
fn build(dir: &Path, cache: &Path, env: &[(&str, &Path)]) -> String {
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(dir)
        .arg("build")
        .env("XDG_CACHE_HOME", cache)
        .env_remove("NODE_COMPILE_CACHE")
        .env_remove("NODE_DISABLE_COMPILE_CACHE")
        .env_remove("BRRRTY_NODE")
        .envs(env.iter().copied())
        .output()
        .expect("run brrrty");
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    fs::read_to_string(dir.join("_site/index.html")).unwrap()
}

fn files(dir: &Path) -> usize {
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    entries
        .map(|e| e.unwrap().path())
        .map(|p| if p.is_dir() { files(&p) } else { 1 })
        .sum()
}

#[test]
fn the_configs_compiled_code_is_kept_for_the_next_build() {
    if !has_node() {
        return;
    }
    let (t, cache) = (site(), tempfile::tempdir().unwrap());
    // The site's code sees no variable 11ty's wouldn't.
    assert_eq!(build(t.path(), cache.path(), &[]), "A[]\n");
    let kept = cache.path().join("brrrty/node-compile-cache");
    assert!(files(&kept) > 0, "nothing kept in {}", kept.display());
    assert_eq!(build(t.path(), cache.path(), &[]), "A[]\n");
}

#[test]
fn nodes_own_compile_cache_variables_are_followed() {
    if !has_node() {
        return;
    }
    let (t, cache, own) = (
        site(),
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
    );
    build(
        t.path(),
        cache.path(),
        &[("NODE_DISABLE_COMPILE_CACHE", Path::new("1"))],
    );
    assert_eq!(files(cache.path()), 0);
    build(
        t.path(),
        cache.path(),
        &[("NODE_COMPILE_CACHE", own.path())],
    );
    assert_eq!(files(cache.path()), 0);
    assert!(files(own.path()) > 0);
}
