//! A config's event handler may be what shows that the JavaScript worker has to run the site's
//! files as they were written. A `before` handler runs once whatever it does, as in 11ty: which
//! way the worker runs the files is settled before the first one starts.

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
        .env("BRRRTY_JS_EXPORTS", "freeze")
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

/// The ways a config comes to have a `before` handler: in its own text or from a file it loads,
/// as CommonJS or as an ES module, with a sloppy file loaded or none.
#[derive(Debug, Clone, Copy)]
struct Shape {
    esm: bool,
    elsewhere: bool,
    sloppy: bool,
}

fn shapes() -> Vec<Shape> {
    let mut all = Vec::new();
    for esm in [false, true] {
        for elsewhere in [false, true] {
            for sloppy in [false, true] {
                all.push(Shape {
                    esm,
                    elsewhere,
                    sloppy,
                });
            }
        }
    }
    all
}

/// A site whose `eleventy.before` handler is `handler`; it calls `self()` last where the shape
/// has the sloppy file.
fn shaped(shape: Shape, handler: &str) -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    let call = if shape.sloppy {
        "fs.writeFileSync('self.txt', self());"
    } else {
        ""
    };
    let on = format!("c.on('eleventy.before', async () => {{ {handler} {call} }});");
    let (ext, load_fs, load_self, load_events, export) = if shape.esm {
        (
            "mjs",
            "import fs from 'node:fs';\n",
            "import self from './sloppy.cjs';\n",
            "import events from './events.mjs';\n",
            "export default",
        )
    } else {
        (
            "cjs",
            "const fs = require('fs');\n",
            "const self = require('./sloppy.cjs');\n",
            "const events = require('./events.cjs');\n",
            "module.exports =",
        )
    };
    let load_self = if shape.sloppy { load_self } else { "" };
    let registers = format!("{load_fs}{load_self}{export} function (c) {{ {on} ");
    let config = if shape.elsewhere {
        // A CommonJS file with no "use strict" would be one more sloppy file.
        let strict = if shape.esm { "" } else { "'use strict';\n" };
        fs::write(
            t.path().join(format!("events.{ext}")),
            format!("{strict}{registers}}}\n"),
        )
        .unwrap();
        format!(
            "{load_events}{export} function (c) {{ events(c); return {{ dir: {{ input: 'src' }} }}; }}\n"
        )
    } else {
        format!("{registers} return {{ dir: {{ input: 'src' }} }}; }}\n")
    };
    fs::write(t.path().join(format!("eleventy.config.{ext}")), config).unwrap();
    fs::write(t.path().join("sloppy.cjs"), SLOPPY).unwrap();
    fs::write(
        t.path().join("brrrty.config.rhai"),
        "config.set_js_config(\"node\");\n",
    )
    .unwrap();
    fs::create_dir(t.path().join("src")).unwrap();
    fs::write(t.path().join("src/index.njk"), "index").unwrap();
    t
}

/// Run `handler` in every shape: the build passes, the sloppy file ran as written, and `made`
/// holds `expected`.
fn once(handler: &str, files: &[(&str, &str)], made: &str, expected: &str) {
    for shape in shapes() {
        let t = shaped(shape, handler);
        for (rel, text) in files {
            fs::write(t.path().join(rel), text).unwrap();
        }
        let o = brrrty(t.path(), "build");
        let out = text(&o);
        assert!(o.status.success(), "{shape:?} {handler}: {out}");
        let got = fs::read_to_string(t.path().join(made)).unwrap();
        assert_eq!(got, expected, "{shape:?} {handler}: {out}");
        if shape.sloppy {
            let this = fs::read_to_string(t.path().join("self.txt")).unwrap();
            assert_eq!(this, "function", "{shape:?} {handler}: {out}");
        }
    }
}

const COUNT: &str = "const n = fs.existsSync('n.txt') ? Number(fs.readFileSync('n.txt', 'utf8')) : 0; fs.writeFileSync('n.txt', String(n + 1));";

#[test]
fn a_before_handler_that_counts_its_runs_runs_once() {
    if !node_strictifies() {
        return;
    }
    once(COUNT, &[], "n.txt", "1");
}

#[test]
fn a_before_handler_that_counts_and_then_appends_runs_once() {
    if !node_strictifies() {
        return;
    }
    once(
        &format!("{COUNT} fs.appendFileSync('log.txt', 'x');"),
        &[],
        "n.txt",
        "1",
    );
}

#[test]
fn a_before_handler_that_makes_a_folder_runs_once() {
    if !node_strictifies() {
        return;
    }
    once(
        "fs.mkdirSync('logs'); fs.appendFileSync('logs/a', 'x');",
        &[],
        "logs/a",
        "x",
    );
}

#[test]
fn a_before_handler_that_moves_a_file_runs_once() {
    if !node_strictifies() {
        return;
    }
    once(
        "fs.renameSync('a.txt', 'b.txt'); fs.appendFileSync('b.txt', 'x');",
        &[("a.txt", "a")],
        "b.txt",
        "ax",
    );
}

/// The site's own `catch` sees no error of Brrrty's.
#[test]
fn a_before_handler_that_catches_a_failed_append_runs_once() {
    if !node_strictifies() {
        return;
    }
    once(
        "try { fs.appendFileSync('log.txt', 'x'); } catch { fs.writeFileSync('log.txt', 'x'); }",
        &[],
        "log.txt",
        "x",
    );
}

/// Errors the handler catches itself cost the worker's watcher time: past a limit it sends a
/// build back, which must not happen here.
#[test]
fn a_before_handler_that_throws_many_errors_runs_once() {
    if !node_strictifies() {
        return;
    }
    once(
        &format!("{COUNT} for (let i = 0; i < 20000; i++) {{ try {{ null.x; }} catch {{}} }}"),
        &[],
        "n.txt",
        "1",
    );
}

#[test]
fn doctor_agrees_and_the_page_a_before_handler_writes_is_built() {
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
    let made = fs::read_to_string(t.path().join("_site/made/index.html")).unwrap();
    assert_eq!(made, "function", "{out}");
}

/// A config that names the event in its own text loads once: Node starts the right way at once.
#[test]
fn a_config_with_its_own_before_handler_loads_once() {
    if !node_strictifies() {
        return;
    }
    let t = site(
        "  fs.appendFileSync('loads.txt', 'x');\n  c.on('eleventy.before', () => { self(); });",
        &[],
    );
    let o = brrrty(t.path(), "build");
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    let loads = fs::read_to_string(t.path().join("loads.txt")).unwrap();
    assert_eq!(loads, "x", "{out}");
}

/// So does one that takes the handler from a file of the site's. Where a package registers it,
/// the config loads again, before the handler runs.
#[test]
fn a_before_handler_from_another_file_runs_once() {
    if !node_strictifies() {
        return;
    }
    for (from, file, expected) in [
        ("./lib/events", "lib/events.js", "x"),
        ("events-plugin", "node_modules/events-plugin/index.js", "xx"),
    ] {
        let t = site(
            &format!("  fs.appendFileSync('loads.txt', 'x');\n  require('{from}')(c, self);"),
            &[
                (
                    file,
                    "'use strict';\nconst fs = require('fs');\nmodule.exports = (c, self) => c.on('eleventy.before', () => { fs.mkdirSync('made'); self(); });\n",
                ),
                // There before the build, so what the first load adds to it stays.
                ("loads.txt", ""),
            ],
        );
        let o = brrrty(t.path(), "build");
        let out = text(&o);
        assert!(o.status.success(), "{from}: {out}");
        let loads = fs::read_to_string(t.path().join("loads.txt")).unwrap();
        assert_eq!(loads, expected, "{from}: {out}");
    }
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

const SLOW_DATA: (&str, &str) = (
    "src/_data/slow.js",
    "'use strict';\nmodule.exports = () => new Promise((r) => setTimeout(() => r('ok'), 50));\n",
);

/// What a `before` handler leaves running happens once too.
#[test]
fn work_a_before_handler_doesnt_wait_for_happens_once() {
    if !node_strictifies() {
        return;
    }
    let t = site(
        "  c.on('eleventy.before', () => { setTimeout(() => { fs.appendFileSync('late.txt', 'x'); fs.writeFileSync('self.txt', self()); }, 1); });",
        &[SLOW_DATA],
    );
    let o = brrrty(t.path(), "build");
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    let late = fs::read_to_string(t.path().join("late.txt")).unwrap();
    assert_eq!(late, "x", "{out}");
    let this = fs::read_to_string(t.path().join("self.txt")).unwrap();
    assert_eq!(this, "function", "{out}");
}

/// With no `before` handler, what the config leaves running may be what shows it: the next
/// request, whichever it is, is answered with it.
#[test]
fn work_the_config_doesnt_wait_for_runs_the_build_again() {
    if !node_strictifies() {
        return;
    }
    let t = site(
        "  setTimeout(() => fs.writeFileSync('late.txt', self()), 20);",
        &[SLOW_DATA],
    );
    let o = brrrty(t.path(), "build");
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    let late = fs::read_to_string(t.path().join("late.txt")).unwrap();
    assert_eq!(late, "function", "{out}");
}

/// `@11ty/eleventy-img` 6 adds its `before` handler from the first call that makes an image.
/// 11ty has emitted the event by then and never runs it, so it has no work to protect.
#[test]
fn a_before_handler_added_by_a_page_call_doesnt_build_twice() {
    if !node_strictifies() {
        return;
    }
    for on in ["on", "once"] {
        for event in ["eleventy.before", "beforeBuild"] {
            let late = format!(
                "let done = false;\nmodule.exports = (c) => (v) => {{\n  if (!done) {{ done = true; c.{on}('{event}', () => {{ require('fs').writeFileSync('ran.txt', 'x'); }}); }}\n  return v;\n}};\n"
            );
            let t = site(
                "  c.addFilter('f', require('late')(c));",
                &[
                    ("node_modules/late/index.js", &late),
                    ("src/a.njk", "{{ \"a\" | f }}"),
                ],
            );
            let o = brrrty(t.path(), "build");
            let out = text(&o);
            assert!(o.status.success(), "{on} {event}: {out}");
            assert!(!out.contains("sent back"), "{on} {event}: {out}");
            let page = fs::read_to_string(t.path().join("_site/a/index.html")).unwrap();
            assert_eq!(page, "a", "{on} {event}: {out}");
            assert!(!t.path().join("ran.txt").exists(), "{on} {event}: {out}");
        }
    }
}
