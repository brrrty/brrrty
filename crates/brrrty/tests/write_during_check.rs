//! A build whose order check takes a while writes the output meanwhile, in a folder outside the
//! project, and moves it into place once the check has passed.
#![cfg(target_os = "linux")]

use std::fs;
use std::path::Path;
use std::process::Command;

#[path = "support/watch.rs"]
mod watch;

fn has_node() -> bool {
    watch::started();
    let ok = Command::new("node").arg("--version").output().is_ok();
    if !ok {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node");
        eprintln!("skipped: no node on PATH");
    }
    ok
}

/// A project, and a folder for what Brrrty keeps outside it.
struct Site {
    dir: tempfile::TempDir,
    state: tempfile::TempDir,
}

/// Three pages whose layout calls `shout`, and a folder that is copied.
fn site(shout: &str) -> Site {
    let dir = tempfile::tempdir().unwrap();
    let config = format!(
        "const fs = require(\"fs\");\n{shout}\nmodule.exports = (c) => {{ c.addFilter(\"shout\", shout); c.addPassthroughCopy(\"src/assets\"); }};\n"
    );
    let page = "---\nlayout: l.njk\n---\npage";
    for (rel, body) in [
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        ("eleventy.config.js", config.as_str()),
        (
            "src/_includes/l.njk",
            "{{ page.url | shout }}|{{ content | safe }}",
        ),
        ("src/a.njk", page),
        ("src/b.njk", page),
        ("src/c.njk", page),
        ("src/assets/deep/s.css", "css"),
        ("src/assets/t.txt", "text"),
    ] {
        let p = dir.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }
    Site {
        dir,
        state: tempfile::tempdir().unwrap(),
    }
}

/// Keeps state, so the order check has calls to run again.
const MEMO: &str = "const memo = {};\nconst shout = (u) => (memo[u] ??= u + \"!\");";

const STAGED: &str = "note: the output was written while the order check ran";

impl Site {
    /// What `BRRRTY_JS_TRACE` says of a build that must work.
    fn traced(&self) -> String {
        let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
            .current_dir(self.dir.path())
            .args(["build", "--input", "src"])
            .env_remove("BRRRTY_NODE")
            .env("BRRRTY_JS_TRACE", "1")
            .env("XDG_STATE_HOME", self.state.path())
            .output()
            .expect("run brrrty");
        let out = format!(
            "{}{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        );
        assert!(o.status.success(), "{out}");
        // Nothing is left behind.
        assert_eq!(files(self.state.path()), [""; 0], "{out}");
        out
    }

    fn read(&self, rel: &str) -> String {
        fs::read_to_string(self.dir.path().join("_site").join(rel))
            .unwrap_or_else(|e| panic!("{rel}: {e}"))
    }
}

/// Every file in `dir`, by its path in it.
fn files(dir: &Path) -> Vec<String> {
    fn walk(base: &Path, dir: &Path, found: &mut Vec<String>) {
        for e in fs::read_dir(dir).unwrap().flatten() {
            if e.path().is_dir() {
                walk(base, &e.path(), found);
            } else {
                found.push(e.path().strip_prefix(base).unwrap().display().to_string());
            }
        }
    }
    let mut found = Vec::new();
    walk(dir, dir, &mut found);
    found.sort();
    found
}

const ALL: [&str; 5] = [
    "a/index.html",
    "assets/deep/s.css",
    "assets/t.txt",
    "b/index.html",
    "c/index.html",
];

#[test]
fn the_output_is_written_while_the_order_check_runs() {
    if !has_node() {
        return;
    }
    let s = site(MEMO);
    let out = s.traced();
    assert!(out.contains(STAGED), "{out}");
    assert!(out.contains("Wrote 3 files, copied 2 files"), "{out}");
    assert_eq!(files(&s.dir.path().join("_site")), ALL);
    assert_eq!(s.read("b/index.html"), "/b/!|page");
    assert_eq!(s.read("assets/deep/s.css"), "css");
    let time = |rel: &str| {
        fs::metadata(s.dir.path().join(rel))
            .unwrap()
            .modified()
            .unwrap()
    };
    assert_eq!(time("src/assets/t.txt"), time("_site/assets/t.txt"));
}

/// What is in the output folder already stays, so nothing can take the folder's place.
#[test]
fn an_output_folder_that_is_there_is_written_to_after_the_check() {
    if !has_node() {
        return;
    }
    let s = site(MEMO);
    fs::create_dir(s.dir.path().join("_site")).unwrap();
    fs::write(s.dir.path().join("_site/mine.txt"), "mine").unwrap();
    let out = s.traced();
    assert!(!out.contains(STAGED), "{out}");
    assert_eq!(s.read("mine.txt"), "mine");
    assert_eq!(s.read("c/index.html"), "/c/!|page");
    assert_eq!(s.read("assets/t.txt"), "text");
}

/// Pages the check doesn't pass are never in the output folder.
#[test]
fn what_was_written_goes_when_the_check_fails() {
    if !has_node() {
        return;
    }
    let s = site("let n = 0;\nconst shout = (u) => `${++n}`;");
    let out = s.traced();
    assert!(out.contains("the build is made again"), "{out}");
    assert_eq!(files(&s.dir.path().join("_site")), ALL);
    // One page after another, as 11ty renders them.
    let pages = ["a", "b", "c"].map(|p| s.read(&format!("{p}/index.html")));
    assert_eq!(pages, ["1|page", "2|page", "3|page"], "{out}");
}

/// The check runs the site's functions again, and one may write a file that is copied: a copy
/// made meanwhile could be half of it.
#[test]
fn a_copy_of_a_file_the_check_writes_again_is_not_used() {
    if !has_node() {
        return;
    }
    let s = site(
        "const seen = [];\nconst shout = (u) => { seen.push(u); Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 150); fs.writeFileSync(\"src/assets/t.txt\", \"made\"); return u; };",
    );
    let out = s.traced();
    assert!(!out.contains(STAGED), "{out}");
    assert_eq!(files(&s.dir.path().join("_site")), ALL);
    assert_eq!(s.read("assets/t.txt"), "made");
}

/// A folder made in one that hands its group on belongs to that group; one moved there doesn't.
#[test]
fn the_output_is_written_in_place_where_folders_inherit_their_group() {
    use std::os::unix::fs::PermissionsExt;
    if !has_node() {
        return;
    }
    let s = site(MEMO);
    fs::set_permissions(s.dir.path(), fs::Permissions::from_mode(0o2755)).unwrap();
    let out = s.traced();
    assert!(!out.contains(STAGED), "{out}");
    let mode = fs::metadata(s.dir.path().join("_site"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o2000, 0o2000);
    assert_eq!(files(&s.dir.path().join("_site")), ALL);
}
