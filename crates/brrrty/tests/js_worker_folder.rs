//! A build leaves no `brrrty-worker-*` folder in the system temp folder, however it ends.
#![cfg(unix)]

use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn has_node() -> bool {
    let has = Command::new("node")
        .arg("-v")
        .output()
        .is_ok_and(|o| o.status.success());
    if !has {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node");
        eprintln!("skipped: no Node on PATH");
    }
    has
}

fn site(data: &str) -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    fs::create_dir(t.path().join("_data")).unwrap();
    for (rel, body) in [
        ("_data/d.js", data),
        ("brrrty.config.rhai", "config.set_js_data(\"node\");\n"),
        ("index.njk", "{{ d }}\n"),
    ] {
        fs::write(t.path().join(rel), body).unwrap();
    }
    t
}

fn brrrty(dir: &Path, temp: &Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_brrrty"));
    c.current_dir(dir)
        .arg("build")
        .env("TMPDIR", temp)
        .env_remove("BRRRTY_NODE")
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    c
}

/// The `brrrty-worker-*` folders in `temp`.
fn left(temp: &Path) -> Vec<String> {
    fs::read_dir(temp)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("brrrty-worker-"))
        .collect()
}

#[test]
fn a_build_that_succeeds_leaves_no_folder() {
    if !has_node() {
        return;
    }
    let (t, temp) = (
        site("module.exports = 'a';\n"),
        tempfile::tempdir().unwrap(),
    );
    for _ in 0..3 {
        assert!(brrrty(t.path(), temp.path()).status().unwrap().success());
        assert_eq!(left(temp.path()), Vec::<String>::new());
    }
}

#[test]
fn a_build_that_fails_leaves_no_folder() {
    if !has_node() {
        return;
    }
    let (t, temp) = (
        site("throw new Error('no');\n"),
        tempfile::tempdir().unwrap(),
    );
    for _ in 0..3 {
        assert!(!brrrty(t.path(), temp.path()).status().unwrap().success());
        assert_eq!(left(temp.path()), Vec::<String>::new());
    }
}

/// Start a build whose data file never finishes, and end it with `signal` once it runs.
fn interrupted(signal: &str) {
    if !has_node() {
        return;
    }
    let data = "require('fs').writeFileSync('started', '');\n\
        module.exports = () => new Promise(() => setInterval(() => {}, 1000));\n";
    let (t, temp) = (site(data), tempfile::tempdir().unwrap());
    let mut child = brrrty(t.path(), temp.path()).spawn().unwrap();
    let start = Instant::now();
    while !t.path().join("started").exists() {
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "the data file never ran"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    let sent = Command::new("kill")
        .args([signal, &child.id().to_string()])
        .status()
        .unwrap();
    assert!(sent.success());
    assert!(!child.wait().unwrap().success());
    assert_eq!(left(temp.path()), Vec::<String>::new(), "after {signal}");
}

#[test]
fn a_build_stopped_by_ctrl_c_leaves_no_folder() {
    interrupted("-INT");
}

#[test]
fn a_build_that_is_killed_leaves_no_folder() {
    interrupted("-KILL");
}
