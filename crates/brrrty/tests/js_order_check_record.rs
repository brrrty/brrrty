//! The order check is skipped when only content changed since it last passed (#1271). That is
//! kept in the user's cache folder.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Whether what the site loads can be told: it needs the module load hooks.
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

const SKIPPED: &str = "only content changed since the order check last passed";

/// A site with something of every kind that ends a record, and content beside it.
const SITE: &[(&str, &str)] = &[
    (
        "proj/brrrty.config.rhai",
        "config.set_js_config(\"node\");\n",
    ),
    (
        "proj/eleventy.config.js",
        "const shout = require('./lib/shout.js');\nconst names = require('./lib/names.json');\nconst linked = require('../shared/linked.js');\nconst pkg = require('pkg');\nmodule.exports = (c) => {\n  c.addFilter('shout', (s) => shout(s) + names.mark + linked + pkg);\n  c.addPassthroughCopy('src/assets');\n  return { dir: { input: 'src' } };\n};\n",
    ),
    (
        "proj/lib/shout.js",
        "module.exports = (s) => s.toUpperCase();\n",
    ),
    ("proj/lib/names.json", "{ \"mark\": \"!\" }\n"),
    ("shared/linked.js", "module.exports = '';\n"),
    (
        "proj/node_modules/pkg/package.json",
        "{ \"name\": \"pkg\", \"version\": \"1.0.0\" }\n",
    ),
    ("proj/node_modules/pkg/index.js", "module.exports = '';\n"),
    ("proj/package.json", "{ \"name\": \"site\" }\n"),
    ("proj/package-lock.json", "{}\n"),
    ("proj/.env", "A=1\n"),
    ("proj/src/_data/site.json", "{ \"title\": \"one\" }\n"),
    (
        "proj/src/_data/calc.js",
        "module.exports = { twice: (n) => n * 2 };\n",
    ),
    (
        "proj/src/_includes/base.njk",
        "<main>{{ content | safe }}</main>{% include 'foot.njk' %}\n",
    ),
    ("proj/src/_includes/foot.njk", "foot\n"),
    ("proj/src/_includes/note.md", "note\n"),
    ("proj/src/assets/app.css", "a{}\n"),
    (
        "proj/src/index.njk",
        "---\nlayout: base.njk\n---\n{{ site.title | shout }} {{ calc.twice(2) }}\n",
    ),
    (
        "proj/src/feed.11ty.js",
        "module.exports = class { data() { return { permalink: '/feed.txt' }; } render() { return 'feed'; } };\n",
    ),
    (
        "proj/src/post.md",
        "---\nlayout: base.njk\n---\n{{ 'post' | shout }}\n",
    ),
];

struct Site {
    dir: tempfile::TempDir,
}

fn write(dir: &Path, rel: &str, body: &str) {
    let p = dir.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, body).unwrap();
}

impl Site {
    fn new(files: &[(&str, &str)]) -> Site {
        let dir = tempfile::tempdir().unwrap();
        for (rel, body) in files {
            write(dir.path(), rel, body);
        }
        Site { dir }
    }

    fn write(&self, rel: &str, body: &str) {
        write(self.dir.path(), rel, body);
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_brrrty"));
        c.current_dir(self.dir.path().join("proj"))
            .args(args)
            .env("XDG_CACHE_HOME", self.dir.path().join("cache"))
            .env_remove("BRRRTY_NODE")
            .env_remove("NODE_ENV")
            .env_remove("NODE_OPTIONS");
        c
    }

    /// Run it: whether it passed, and what it printed.
    fn run(&self, c: &mut Command) -> (bool, String) {
        let o = c.output().expect("run brrrty");
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        );
        (o.status.success(), text)
    }

    /// A build that passes; whether it skipped the check.
    fn skips(&self, args: &[&str]) -> bool {
        let mut all = vec!["build"];
        all.extend(args);
        let (ok, text) = self.run(&mut self.command(&all));
        assert!(ok, "{text}");
        text.contains(SKIPPED)
    }

    fn records(&self) -> Vec<PathBuf> {
        fs::read_dir(self.dir.path().join("cache/brrrty/order-check"))
            .into_iter()
            .flatten()
            .map(|e| e.unwrap().path())
            .collect()
    }

    /// Every file of the output folder.
    fn pages(&self) -> Vec<(PathBuf, Vec<u8>)> {
        let mut out = Vec::new();
        let mut left = vec![self.dir.path().join("proj/_site")];
        while let Some(d) = left.pop() {
            for e in fs::read_dir(d).into_iter().flatten() {
                let p = e.unwrap().path();
                if p.is_dir() {
                    left.push(p);
                } else {
                    let bytes = fs::read(&p).unwrap();
                    out.push((p, bytes));
                }
            }
        }
        out.sort();
        out
    }
}

#[test]
fn a_content_edit_skips_the_check() {
    if !has_node() {
        return;
    }
    let s = Site::new(SITE);
    assert!(!s.skips(&[]), "the first build checks");
    assert!(s.skips(&[]), "nothing changed");
    for (rel, body) in [
        (
            "proj/src/post.md",
            "---\nlayout: base.njk\n---\n{{ 'edited' | shout }}\n",
        ),
        ("proj/src/added.md", "added\n"),
        ("proj/src/_data/site.json", "{ \"title\": \"two\" }\n"),
        ("proj/src/_data/more.yaml", "a: 1\n"),
        ("proj/src/assets/app.css", "b{}\n"),
        ("proj/src/assets/new/logo.svg", "<svg/>\n"),
    ] {
        s.write(rel, body);
        assert!(s.skips(&[]), "{rel}");
    }
    fs::remove_file(s.dir.path().join("proj/src/added.md")).unwrap();
    assert!(s.skips(&[]), "a page removed");
    let page = fs::read_to_string(s.dir.path().join("proj/_site/post/index.html")).unwrap();
    assert!(page.contains("EDITED!"), "{page}");
    // Nothing of it is in the project.
    assert_eq!(s.records().len(), 1);
    let (_, quiet) = s.run(&mut s.command(&["build", "--quiet"]));
    assert_eq!(quiet, "");
}

/// Each change that isn't content ends the record: the next build checks, and the one after it
/// goes by what that one found.
#[test]
fn any_other_change_runs_the_check() {
    if !has_node() {
        return;
    }
    let s = Site::new(SITE);
    assert!(!s.skips(&[]));
    for (rel, body) in [
        (
            "proj/lib/shout.js",
            "module.exports = (s) => s.toLowerCase();\n",
        ),
        ("proj/lib/names.json", "{ \"mark\": \"?\" }\n"),
        ("shared/linked.js", "module.exports = '.';\n"),
        (
            "proj/node_modules/pkg/package.json",
            "{ \"name\": \"pkg\", \"version\": \"1.0.1\" }\n",
        ),
        ("proj/package.json", "{ \"name\": \"other\" }\n"),
        ("proj/package-lock.json", "{ \"a\": 1 }\n"),
        ("proj/.env", "A=2\n"),
        (
            "proj/src/_data/calc.js",
            "module.exports = { twice: (n) => n + n };\n",
        ),
        ("proj/src/_data/new.js", "module.exports = 1;\n"),
        (
            "proj/src/_includes/base.njk",
            "<b>{{ content | safe }}</b>\n",
        ),
        ("proj/src/_includes/foot.njk", "feet\n"),
        ("proj/src/_includes/note.md", "notes\n"),
        ("proj/src/index.njk", "{{ site.title | shout }}\n"),
        ("proj/src/feed.11ty.js", "module.exports = () => 'fed';\n"),
        ("proj/src/scripted.md", "---js\n{ n: 1 }\n---\nx\n"),
        (
            "proj/src/assets/assets.11tydata.js",
            "module.exports = {};\n",
        ),
        (
            "proj/eleventy.config.js",
            "module.exports = (c) => {\n  c.addFilter('shout', (s) => s);\n  return { dir: { input: 'src' } };\n};\n",
        ),
        (
            "proj/brrrty.config.rhai",
            "// new\nconfig.set_js_config(\"node\");\n",
        ),
    ] {
        assert!(s.skips(&[]), "before {rel}");
        s.write(rel, body);
        assert!(!s.skips(&[]), "{rel}");
    }
    assert!(s.skips(&[]));
    fs::remove_file(s.dir.path().join("proj/src/_data/new.js")).unwrap();
    assert!(!s.skips(&[]), "a data file removed");
}

/// The contents count, not the times.
#[test]
fn a_file_written_again_as_it_was_ends_nothing() {
    if !has_node() {
        return;
    }
    let s = Site::new(SITE);
    assert!(!s.skips(&[]));
    for (rel, body) in SITE {
        s.write(rel, body);
    }
    assert!(s.skips(&[]));
}

#[test]
fn the_environment_and_the_flags_end_it() {
    if !has_node() {
        return;
    }
    let s = Site::new(SITE);
    assert!(!s.skips(&[]));
    let with = |name: &str, value: &str| {
        let (ok, text) = s.run(s.command(&["build"]).env(name, value));
        assert!(ok, "{text}");
        text.contains(SKIPPED)
    };
    for (name, value) in [
        ("NODE_ENV", "production"),
        ("ELEVENTY_PRODUCTION", "1"),
        ("NODE_OPTIONS", "--no-warnings"),
    ] {
        assert!(!with(name, value), "{name}");
        assert!(with(name, value), "{name} again");
        assert!(!s.skips(&[]), "without {name}");
    }
    assert!(!s.skips(&["--output", "out"]));
    // Another program that runs Node.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert!(!s.skips(&[]));
        let node = s.dir.path().join("mynode");
        fs::write(&node, "#!/bin/sh\nexec node \"$@\"\n").unwrap();
        fs::set_permissions(&node, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(!with("BRRRTY_NODE", node.to_str().unwrap()));
    }
}

#[test]
fn the_flags_and_the_config_say_whether_it_runs() {
    if !has_node() {
        return;
    }
    let s = Site::new(SITE);
    // A build without the check says nothing about it.
    s.skips(&["--no-order-check"]);
    assert!(!s.skips(&[]));
    assert!(s.skips(&[]));
    assert!(!s.skips(&["--order-check"]));
    s.write(
        "proj/brrrty.config.rhai",
        "config.set_js_config(\"node\");\nconfig.set_order_check(true);\n",
    );
    assert!(!s.skips(&[]));
    assert!(!s.skips(&[]), "the config asks for it");
}

#[test]
fn a_damaged_record_runs_the_check() {
    if !has_node() {
        return;
    }
    let s = Site::new(SITE);
    assert!(!s.skips(&[]));
    let [file] = &s.records()[..] else {
        panic!("{:?}", s.records());
    };
    let whole = fs::read(file).unwrap();
    let mut flipped = whole.clone();
    let mid = flipped.len() / 2;
    flipped[mid] ^= 1;
    for bad in [&whole[..mid], &flipped[..], b""] {
        fs::write(file, bad).unwrap();
        assert!(!s.skips(&[]));
        assert!(s.skips(&[]), "it is written anew");
    }
}

/// Two pages share a counter that runs from the last page to the first in a replay, and the
/// second is refused even in 11ty's order.
#[test]
fn a_failed_check_leaves_no_record() {
    if !has_node() {
        return;
    }
    let config = "let last = '';\nmodule.exports = (c) => {\n  c.addFilter('after', (s) => { const was = last; last = s; return was; });\n};\n";
    let s = Site::new(&[
        (
            "proj/brrrty.config.rhai",
            "config.set_js_config(\"node\");\n",
        ),
        (
            "proj/eleventy.config.js",
            "module.exports = (c) => { c.addFilter('after', (s) => s); };\n",
        ),
        ("proj/a.md", "{{ 'a' | after }}\n"),
        ("proj/b.md", "{{ 'b' | after }}\n"),
    ]);
    assert!(!s.skips(&[]));
    assert_eq!(s.records().len(), 1);
    // A build with an error, whatever it is, ends what was there.
    s.write(
        "proj/eleventy.config.js",
        "module.exports = (c) => { c.addFilter('after', (s) => { throw new Error('no'); }); };\n",
    );
    let (ok, text) = s.run(&mut s.command(&["build"]));
    assert!(!ok, "{text}");
    assert_eq!(s.records().len(), 0);
    // Pages that depend on the order are built one at a time, and so they are without the check.
    s.write("proj/eleventy.config.js", config);
    s.skips(&["--order-check"]);
    let checked = s.pages();
    assert!(s.skips(&[]));
    assert_eq!(s.pages(), checked);
}

/// Pages of three sets of data files, whose order in a list 11ty changes from build to build
/// (#1070): a page that doesn't show the order is written, one that does is refused, with and
/// without a record.
#[test]
fn pages_tried_in_several_orders_are_the_same_both_ways() {
    if !has_node() {
        return;
    }
    let mut files = vec![
        ("proj/brrrty.config.rhai".to_string(), "config.set_js_config(\"node\");\n".to_string()),
        (
            "proj/eleventy.config.js".to_string(),
            "module.exports = (c) => {\n  c.addCollection('listed', (api) => api.getAll().filter((p) => p.data.kind));\n  c.addFilter('sorted', (l) => l.map((p) => p.url).sort().join(' '));\n  c.addFilter('plain', (l) => l.map((p) => p.url).join(' '));\n};\n".to_string(),
        ),
        ("proj/sorted.njk".to_string(), "{{ collections.listed | sorted }}\n".to_string()),
    ];
    for set in ["a", "b", "c"] {
        files.push((
            format!("proj/{set}/{set}.11tydata.js"),
            format!("module.exports = {{ kind: '{set}' }};\n"),
        ));
        files.push((format!("proj/{set}/1.md"), "one\n".to_string()));
        files.push((format!("proj/{set}/2.md"), "two\n".to_string()));
    }
    let files: Vec<(&str, &str)> = files.iter().map(|(a, b)| (&**a, &**b)).collect();
    let s = Site::new(&files);
    assert!(!s.skips(&[]));
    let checked = s.pages();
    assert!(
        checked
            .iter()
            .any(|(p, _)| p.ends_with("sorted/index.html"))
    );
    fs::remove_dir_all(s.dir.path().join("proj/_site")).unwrap();
    assert!(s.skips(&[]));
    assert_eq!(s.pages(), checked);
    // A new page that shows the order is refused in a build that skips the check too.
    s.write("proj/shows.md", "{{ collections.listed | plain }}\n");
    let (ok, skipping) = s.run(&mut s.command(&["build"]));
    assert!(!ok && skipping.contains("shows.md"), "{skipping}");
    let (ok, checking) = s.run(&mut s.command(&["build", "--order-check"]));
    assert!(!ok && checking.contains("shows.md"), "{checking}");
}

/// Layouts of an engine of the site's own that sort one list: whether each gives the same from
/// the order the other left is what the check finds out, so the check runs for them.
#[test]
fn what_only_the_check_decides_is_the_same_both_ways() {
    if !has_node() {
        return;
    }
    let s = Site::new(&[
        (
            "proj/brrrty.config.rhai",
            "config.set_js_config(\"node\");\n",
        ),
        (
            "proj/eleventy.config.js",
            "module.exports = (c) => {\n  c.addTemplateFormats('tt');\n  c.addExtension('tt', { compile: (text) => (data) => { const l = data.collections.p.sort((a, b) => (a.url < b.url ? -1 : 1)); return text.replace('LIST', l.map((p) => p.url).join(' ')).replace('CONTENT', data.content); } });\n};\n",
        ),
        (
            "proj/_includes/inner.tt",
            "---\nlayout: outer.tt\n---\n<i>LIST</i>CONTENT\n",
        ),
        ("proj/_includes/outer.tt", "<o>LIST</o>CONTENT\n"),
        ("proj/page.md", "---\nlayout: inner.tt\n---\npage\n"),
        ("proj/p/1.md", "---\ntags: p\ndate: 2024-01-02\n---\none\n"),
        ("proj/p/2.md", "---\ntags: p\ndate: 2024-01-01\n---\ntwo\n"),
    ]);
    let (ok, first) = s.run(&mut s.command(&["build"]));
    let pages = s.pages();
    let (ok2, second) = s.run(&mut s.command(&["build"]));
    assert_eq!(ok, ok2, "{first}\n{second}");
    assert_eq!(s.pages(), pages);
}

/// `brrrty doctor` always checks, and what it refuses isn't written by the next build.
#[test]
fn doctor_checks_whatever_is_kept() {
    if !has_node() {
        return;
    }
    let s = Site::new(SITE);
    assert!(!s.skips(&[]));
    let (ok, text) = s.run(&mut s.command(&["doctor"]));
    assert!(ok && !text.contains(SKIPPED), "{text}");
    assert!(s.skips(&[]));
}

/// Builds that run at once each leave a whole record or none.
#[test]
fn builds_at_once_leave_a_whole_record() {
    if !has_node() {
        return;
    }
    let s = Site::new(SITE);
    let children: Vec<_> = (0..3)
        .map(|i| {
            let out = format!("out{i}");
            s.command(&["build", "--quiet", "--order-check", "--output", &out])
                .spawn()
                .unwrap()
        })
        .collect();
    for mut c in children {
        assert!(c.wait().unwrap().success());
    }
    assert_eq!(s.records().len(), 1, "no part of one is left");
    s.skips(&["--order-check"]);
    assert!(s.skips(&[]));
}
