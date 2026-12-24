//! A config's event handler may be what shows that the JavaScript worker has to run the site's
//! files as they were written: the build then runs again that way, handler included, and
//! passes as 11ty's does.

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

/// A CommonJS file with no "use strict" whose function reads `this` in a plain call: the global
/// object as written, an error where the file runs as strict.
const SLOPPY: &str = "function self() { return typeof this.setTimeout; }\nmodule.exports = function () { try { return self(); } catch (e) { return 'strict'; } };\n";

/// Node with module load hooks (22.15 and later): without them no file runs as strict.
fn node_strictifies() -> bool {
    let ok = Command::new("node")
        .args([
            "-e",
            "process.exit(typeof require('module').registerHooks === 'function' ? 0 : 1)",
        ])
        .status()
        .is_ok_and(|s| s.success());
    if !ok {
        eprintln!("skipped: no node with module load hooks on PATH");
    }
    ok
}

fn site(body: &str, files: &[(&str, &str)]) -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    let config = format!(
        "const fs = require('fs');\nconst self = require('./sloppy.js');\nmodule.exports = function (c) {{\n{body}\n  return {{ dir: {{ input: 'src' }} }};\n}};\n"
    );
    let base = [
        ("eleventy.config.js", config.as_str()),
        ("sloppy.js", SLOPPY),
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        ("src/index.njk", "index"),
    ];
    for (rel, text) in base.iter().chain(files) {
        let p = t.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
    t
}

fn brrrty(dir: &Path, command: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(dir)
        .arg(command)
        .env("BRRRTY_JS_TRACE", "1")
        .env_remove("BRRRTY_NODE")
        .output()
        .expect("run brrrty")
}

fn text(o: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

#[test]
fn a_before_handler_that_needs_files_as_written_runs_the_build_again() {
    if !node_strictifies() {
        return;
    }
    let t = site(
        "  c.on('eleventy.before', async () => { fs.writeFileSync('src/made.njk', self()); });",
        &[],
    );
    let doctor = brrrty(t.path(), "doctor");
    assert!(doctor.status.success(), "{}", text(&doctor));
    let o = brrrty(t.path(), "build");
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    assert!(out.contains("sent back"), "{out}");
    let made = fs::read_to_string(t.path().join("_site/made/index.html")).unwrap();
    assert_eq!(made, "function", "{out}");
}

#[test]
fn an_after_handler_that_needs_files_as_written_runs_the_build_again() {
    if !node_strictifies() {
        return;
    }
    let t = site(
        "  c.on('eleventy.after', () => { fs.writeFileSync('after.txt', self()); });",
        &[],
    );
    let o = brrrty(t.path(), "build");
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    let after = fs::read_to_string(t.path().join("after.txt")).unwrap();
    assert_eq!(after, "function", "{out}");
}

/// What the handler left running may be what shows it: the next request, whichever it is, is
/// answered with it.
#[test]
fn work_a_before_handler_doesnt_wait_for_runs_the_build_again() {
    if !node_strictifies() {
        return;
    }
    let t = site(
        "  c.on('eleventy.before', () => { setImmediate(() => fs.writeFileSync('late.txt', self())); });",
        &[(
            "src/_data/slow.js",
            "'use strict';\nmodule.exports = () => new Promise((r) => setTimeout(() => r('ok'), 50));\n",
        )],
    );
    let o = brrrty(t.path(), "build");
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    let late = fs::read_to_string(t.path().join("late.txt")).unwrap();
    assert_eq!(late, "function", "{out}");
}

/// A handler runs again over what its first run left, as in a second build. What it appends
/// would be there twice, so the build is sent back before the first append.
#[test]
fn what_a_before_handler_appends_is_there_once() {
    if !node_strictifies() {
        return;
    }
    for append in [
        "fs.appendFileSync('src/log.njk', 'x');",
        "await fs.promises.appendFile('src/log.njk', 'x');",
        "await new Promise((r) => fs.appendFile('src/log.njk', 'x', r));",
        "fs.writeFileSync('src/log.njk', 'x', { flag: 'a' });",
        "await require('fs/promises').writeFile('src/log.njk', 'x', { flag: 'a' });",
        "const fd = fs.openSync('src/log.njk', 'a'); fs.writeSync(fd, 'x'); fs.closeSync(fd);",
        "const h = await fs.promises.open('src/log.njk', 'a'); await h.write('x'); await h.close();",
        "await new Promise((r) => fs.createWriteStream('src/log.njk', { flags: 'a' }).end('x', r));",
    ] {
        let t = site(
            &format!("  c.on('eleventy.before', async () => {{ {append} self(); }});"),
            &[],
        );
        let o = brrrty(t.path(), "build");
        let out = text(&o);
        assert!(o.status.success(), "{append}: {out}");
        let log = fs::read_to_string(t.path().join("_site/log/index.html")).unwrap();
        assert_eq!(log, "x", "{append}: {out}");
    }
}
