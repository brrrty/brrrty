//! Node's young heap starts large enough for a build, so that loading the site doesn't collect it
//! over and over (brrrty#1337). The site's code, and what it forks, don't see how.
#![cfg(target_os = "linux")]

use std::fs;
use std::process::Command;

fn has_node() -> bool {
    let ok = Command::new("node").arg("--version").output().is_ok();
    if !ok {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node");
        eprintln!("skipped: no node on PATH");
    }
    ok
}

/// Whether Node was started with a size for its young heap, and what the 11ty config and a script
/// it forks see of that.
fn build(node_options: &str) -> (bool, String) {
    let t = tempfile::tempdir().unwrap();
    for (rel, body) in [
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        (
            "eleventy.config.js",
            r#"const fs = require("node:fs");
module.exports = async () => {
  fs.writeFileSync("cmdline.txt", fs.readFileSync("/proc/self/cmdline"));
  const { fork } = require("node:child_process");
  const forked = await new Promise((done) => fork("./forked.js").on("message", done));
  fs.writeFileSync("seen.txt", JSON.stringify([process.execArgv, forked]));
};
"#,
        ),
        ("forked.js", "process.send(process.execArgv);\n"),
        ("package.json", "{\"type\":\"commonjs\"}"),
        ("a.md", "hi\n"),
    ] {
        fs::write(t.path().join(rel), body).unwrap();
    }
    let out = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .args(["build", "--no-order-check"])
        .env_remove("BRRRTY_NODE")
        .env("NODE_OPTIONS", node_options)
        .output()
        .expect("run brrrty");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{err}");
    let cmdline = fs::read_to_string(t.path().join("cmdline.txt")).unwrap();
    let seen = fs::read_to_string(t.path().join("seen.txt")).unwrap();
    (cmdline.contains("semi-space-size"), seen)
}

#[test]
fn the_young_heap_starts_large_and_the_site_doesnt_see_it() {
    if !has_node() {
        return;
    }
    assert_eq!(build(""), (true, "[[],[]]".into()));
}

/// Someone who set its size keeps it.
#[test]
fn the_users_own_size_is_kept() {
    if !has_node() {
        return;
    }
    let own = "--max-semi-space-size=4";
    assert_eq!(build(own), (false, "[[],[]]".into()));
}
