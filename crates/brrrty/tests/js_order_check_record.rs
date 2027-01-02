//! The order check is skipped when only content changed since it last passed (#1271). That is
//! kept in the user's cache folder.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[path = "support/node_version.rs"]
mod node_version;

/// Whether this Node can say what the site's code loaded: with its module load hooks, or before
/// 22.15 with the inspector.
fn has_node() -> bool {
    let has = Command::new("node")
        .args([
            "-p",
            "typeof require('node:module').registerHooks === 'function' || typeof require('node:inspector').Session === 'function'",
        ])
        .output()
        .is_ok_and(|o| o.stdout.starts_with(b"true"));
    if !has {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node");
        eprintln!("skipped: no Node with module hooks or an inspector on PATH");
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

/// A file written just before a build starts may be one written while it ran.
fn settle() {
    std::thread::sleep(std::time::Duration::from_millis(40));
}

impl Site {
    fn new(files: &[(&str, &str)]) -> Site {
        let dir = tempfile::tempdir().unwrap();
        for (rel, body) in files {
            write(dir.path(), rel, body);
        }
        settle();
        Site { dir }
    }

    fn write(&self, rel: &str, body: &str) {
        write(self.dir.path(), rel, body);
        settle();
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
        self.built(args).contains(SKIPPED)
    }

    /// What a build that passes prints.
    fn built(&self, args: &[&str]) -> String {
        let mut all = vec!["build"];
        all.extend(args);
        let (ok, text) = self.run(&mut self.command(&all));
        assert!(ok, "{text}");
        text
    }

    /// The `NODE_OPTIONS` that make Node one without module load hooks, as before 22.15.
    fn no_load_hooks(&self) -> String {
        self.write(
            "no-hooks.cjs",
            "delete require('node:module').registerHooks;\n",
        );
        let preload = self.dir.path().join("no-hooks.cjs");
        format!(
            "--require \"{}\"",
            preload.display().to_string().replace('\\', "/")
        )
    }

    /// A folder for temporary files of this site's own, with nothing in it.
    fn empty_temp(&self) -> PathBuf {
        let tmp = self.dir.path().join("tmp");
        if tmp.exists() {
            fs::remove_dir_all(&tmp).unwrap();
        }
        fs::create_dir(&tmp).unwrap();
        tmp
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

/// Run with `tmp` as the folder for temporary files.
fn in_temp<'a>(c: &'a mut Command, tmp: &Path) -> &'a mut Command {
    c.env("TMPDIR", tmp).env("TMP", tmp).env("TEMP", tmp)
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

/// A custom engine whose first page reverses a list that the 40 after it read. They keep the list
/// for good where the data says so.
fn list_site() -> Site {
    let s = Site::new(&[
        (
            "proj/brrrty.config.rhai",
            "config.set_js_config(\"node\");\n",
        ),
        (
            "proj/eleventy.config.js",
            "let kept;\nmodule.exports = (c) => {\n  c.addTemplateFormats('tt');\n  c.addExtension('tt', { compile: (text) => (d) => {\n    if (text.startsWith('rev')) return String(d.collections.post.reverse().length);\n    if (d.site.keep) kept = d.collections.post;\n    return String(d.collections.post.length);\n  } });\n  return { dir: { input: 'src' } };\n};\n",
        ),
        ("proj/package.json", "{ \"name\": \"site\" }\n"),
        ("proj/src/_data/site.json", "{ \"keep\": false }\n"),
        ("proj/src/a.tt", "rev"),
        ("proj/src/p1.md", "---\ntags: post\n---\none\n"),
        ("proj/src/p2.md", "---\ntags: post\n---\ntwo\n"),
    ]);
    for i in 0..40 {
        write(s.dir.path(), &format!("proj/src/n{i:02}.tt"), "reads");
    }
    settle();
    s
}

/// How many garbage collections the last Node that says so ran to look for lists an engine kept.
fn looks(out: &str) -> u64 {
    let (before, _) = out
        .rsplit_once(" garbage collections to look for lists")
        .unwrap_or_else(|| panic!("no count: {out}"));
    before.rsplit(' ').next().unwrap().parse().unwrap()
}

/// Each look for lists that a custom engine keeps is a whole garbage collection, after which V8
/// compiles much of the site's code again: pages that compile Pug took a third longer (#1766). The
/// check passed with the same code, so a build after an edit looks once, at the end.
#[test]
fn a_build_after_an_edit_looks_for_kept_lists_once() {
    if !has_node() {
        return;
    }
    let s = list_site();
    let traced = || s.run(s.command(&["build"]).env("BRRRTY_JS_TRACE", "1"));
    let (ok, first) = traced();
    assert!(ok && !first.contains(SKIPPED), "{first}");
    assert!(looks(&first) > 1, "{first}");
    s.write("proj/src/p1.md", "---\ntags: post\n---\nedited\n");
    let (ok, edit) = traced();
    assert!(ok && edit.contains(SKIPPED), "{edit}");
    assert_eq!(looks(&edit), 1, "{edit}");
}

/// That one look finds a list that is kept since the edit: the page that reverses it is refused, as
/// it is where the first build finds one.
#[test]
fn a_build_after_an_edit_finds_a_list_an_engine_keeps() {
    if !has_node() {
        return;
    }
    let s = list_site();
    assert!(!s.skips(&[]), "the first build checks");
    s.write("proj/src/_data/site.json", "{ \"keep\": true }\n");
    let (ok, edit) = s.run(&mut s.command(&["build"]));
    assert!(
        !ok && edit.contains("changes the data it is given"),
        "{edit}"
    );
}

/// The npm launcher names its own process to Brrrty, another one in every build (#1663).
#[test]
fn the_npm_launchers_process_id_ends_nothing() {
    if !has_node() {
        return;
    }
    let s = Site::new(SITE);
    assert!(!s.skips(&[]), "the first build checks");
    // This test's own id: Brrrty stops once the process named there isn't its parent.
    let id = std::process::id().to_string();
    let (ok, text) = s.run(s.command(&["build"]).env("BRRRTY_LAUNCHER_PID", id));
    assert!(ok && text.contains(SKIPPED), "{text}");
}

/// Through the npm package's launcher, as most sites build: `npx brrrty` and an npm script, which
/// give it other variables. The check is skipped between one and the other (#1663).
#[cfg(unix)]
#[test]
fn the_npm_launcher_skips_the_check_under_npx_and_npm_run() {
    if !has_node() {
        return;
    }
    let s = Site::new(SITE);
    s.write(
        "proj/package.json",
        "{ \"private\": true, \"scripts\": { \"build\": \"brrrty build\" } }\n",
    );
    install_from_npm(&s.dir.path().join("proj"));
    let skips = |program: &str, args: &[&str]| {
        let like = s.command(&[]);
        let mut c = Command::new(program);
        c.args(args).current_dir(like.get_current_dir().unwrap());
        for (name, value) in like.get_envs() {
            match value {
                Some(v) => c.env(name, v),
                None => c.env_remove(name),
            };
        }
        c.env("npm_config_cache", s.dir.path().join("npm-cache"))
            .env("npm_config_update_notifier", "false");
        let (ok, text) = s.run(&mut c);
        assert!(ok, "{text}");
        text.contains(SKIPPED)
    };
    let npx = || skips("npx", &["--no-install", "brrrty", "build"]);
    let npm_run = || skips("npm", &["run", "build"]);
    assert!(!npx(), "the first build checks");
    s.write("proj/src/post.md", "---\nlayout: base.njk\n---\nedited\n");
    assert!(npm_run(), "npm run after npx");
    s.write("proj/src/post.md", "---\nlayout: base.njk\n---\nagain\n");
    assert!(npx(), "npx after npm run");
}

/// The npm package's launcher and this build's binary in `project`'s `node_modules`, laid out as
/// npm installs them.
#[cfg(unix)]
fn install_from_npm(project: &Path) {
    let package = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../npm/brrrty");
    let modules = project.join("node_modules");
    fs::create_dir_all(modules.join("brrrty/bin")).unwrap();
    fs::create_dir_all(modules.join(".bin")).unwrap();
    for file in ["package.json", "bin/brrrty"] {
        fs::copy(package.join(file), modules.join("brrrty").join(file)).unwrap();
    }
    for name in [
        "darwin-arm64",
        "darwin-x64",
        "linux-arm64-musl",
        "linux-x64-musl",
    ] {
        let platform = modules.join("@brrrty").join(name);
        fs::create_dir_all(platform.join("bin")).unwrap();
        fs::write(platform.join("package.json"), "{}\n").unwrap();
        std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_brrrty"), platform.join("bin/brrrty"))
            .unwrap();
    }
    std::os::unix::fs::symlink("../brrrty/bin/brrrty", modules.join(".bin/brrrty")).unwrap();
}

/// A CI job clones into the same folder again and installs Brrrty and Node again, so every file
/// has another time, and restores the cache folder (#1663).
#[cfg(unix)]
#[test]
fn a_fresh_clone_and_a_new_install_skip_the_check() {
    use std::os::unix::fs::PermissionsExt;
    if !has_node() {
        return;
    }
    let s = Site::new(SITE);
    let brrrty = s.dir.path().join("installed/brrrty");
    let node = s.dir.path().join("installed/node");
    let install = |age: u64| {
        let _ = fs::remove_dir_all(s.dir.path().join("installed"));
        fs::create_dir(s.dir.path().join("installed")).unwrap();
        fs::copy(env!("CARGO_BIN_EXE_brrrty"), &brrrty).unwrap();
        fs::write(&node, "#!/bin/sh\nexec node \"$@\"\n").unwrap();
        fs::set_permissions(&node, fs::Permissions::from_mode(0o755)).unwrap();
        let then = std::time::SystemTime::now() - std::time::Duration::from_secs(age);
        for f in [&brrrty, &node] {
            let f = fs::File::options().append(true).open(f).unwrap();
            f.set_modified(then).unwrap();
        }
        settle();
    };
    let skips = || {
        let mut c = Command::new(&brrrty);
        let like = s.command(&["build"]);
        c.current_dir(like.get_current_dir().unwrap())
            .args(like.get_args());
        for (name, value) in like.get_envs() {
            match value {
                Some(v) => c.env(name, v),
                None => c.env_remove(name),
            };
        }
        let (ok, text) = s.run(c.env("BRRRTY_NODE", &node));
        assert!(ok, "{text}");
        text.contains(SKIPPED)
    };
    install(3000);
    assert!(!skips(), "the first build checks");
    let _ = fs::remove_dir_all(s.dir.path().join("proj"));
    for (rel, body) in SITE {
        s.write(rel, body);
    }
    s.write("proj/src/post.md", "---\nlayout: base.njk\n---\nedited\n");
    install(1000);
    assert!(skips());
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

/// A lockfile, `package.json` or `.env` that is copied too is no more content than one that isn't.
#[test]
fn a_copied_lockfile_package_json_or_env_runs_the_check() {
    if !has_node() {
        return;
    }
    let mut files = SITE.to_vec();
    for (rel, body) in &mut files {
        if *rel == "proj/eleventy.config.js" {
            *body = "module.exports = (c) => {\n  c.addFilter('shout', (s) => s);\n  c.addPassthroughCopy('.env*');\n  c.addPassthroughCopy('**/*.json');\n  c.addPassthroughCopy('yarn.lock');\n  return { dir: { input: 'src' } };\n};\n";
        }
    }
    files.extend([("proj/.env.local", "B=1\n"), ("proj/yarn.lock", "# 1\n")]);
    let s = Site::new(&files);
    assert!(!s.skips(&[]), "the first build checks");
    for (rel, body) in [
        ("proj/.env", "A=2\n"),
        ("proj/.env.local", "B=2\n"),
        ("proj/package.json", "{ \"name\": \"other\" }\n"),
        ("proj/package-lock.json", "{ \"a\": 1 }\n"),
        ("proj/yarn.lock", "# 2\n"),
    ] {
        assert!(s.skips(&[]), "before {rel}");
        s.write(rel, body);
        assert!(!s.skips(&[]), "{rel}");
    }
}

/// A site whose config is an ES module that loads from everywhere a file can come from.
const MODULES: &[(&str, &str)] = &[
    (
        "proj/brrrty.config.rhai",
        "config.set_js_config(\"node\");\n",
    ),
    (
        "proj/eleventy.config.mjs",
        "import { createRequire } from 'node:module';\nimport linked from '../shared/linked.mjs';\nimport names from './lib/names.json' with { type: 'json' };\nimport pkg from 'pkg';\nconst require = createRequire(import.meta.url);\nconst common = require('../shared/common.cjs');\nconst dropped = require('./lib/dropped.json');\ndelete require.cache[require.resolve('./lib/dropped.json')];\nconst late = await import('../shared/late.mjs?v=1');\nawait import('../shared/throws.mjs').catch(() => {});\nexport default (c) => {\n  c.addFilter('shout', (s) => s + names.mark + dropped.mark + linked + common + pkg + late.default);\n  return { dir: { input: 'src' } };\n};\n",
    ),
    ("proj/lib/names.json", "{ \"mark\": \"!\" }\n"),
    ("proj/lib/dropped.json", "{ \"mark\": \"!\" }\n"),
    ("shared/linked.mjs", "export default 'a';\n"),
    ("shared/common.cjs", "module.exports = 'b';\n"),
    ("shared/late.mjs", "export default 'c';\n"),
    ("shared/throws.mjs", "throw new Error('no');\n"),
    (
        "proj/node_modules/pkg/package.json",
        "{ \"name\": \"pkg\", \"version\": \"1.0.0\", \"type\": \"module\", \"exports\": \"./index.js\" }\n",
    ),
    ("proj/node_modules/pkg/index.js", "export default 'd';\n"),
    ("proj/src/_data/site.json", "{ \"title\": \"one\" }\n"),
    ("proj/src/post.md", "{{ site.title | shout }}\n"),
];

/// Before 22.15 Node has no hooks to see each file load with. What it loaded is known all the same.
#[test]
fn a_node_without_load_hooks_keeps_a_record_too() {
    if !has_node() {
        return;
    }
    let s = Site::new(MODULES);
    let options = s.no_load_hooks();
    // A folder for temporary files that no other build has put anything in.
    let tmp = s.empty_temp();
    let skips = || {
        let mut c = s.command(&["build"]);
        let (ok, text) = s.run(in_temp(&mut c, &tmp).env("NODE_OPTIONS", &options));
        assert!(ok, "{text}");
        text.contains(SKIPPED)
    };
    assert!(!skips(), "the first build checks");
    assert!(skips(), "nothing changed");
    for (rel, body) in [
        ("proj/src/post.md", "{{ 'edited' | shout }}\n"),
        ("proj/src/added.md", "added\n"),
        ("proj/src/_data/site.json", "{ \"title\": \"two\" }\n"),
    ] {
        s.write(rel, body);
        assert!(skips(), "{rel}");
    }
    for (rel, body) in [
        ("proj/lib/names.json", "{ \"mark\": \"?\" }\n"),
        ("proj/lib/dropped.json", "{ \"mark\": \"?\" }\n"),
        ("shared/linked.mjs", "export default 'e';\n"),
        ("shared/common.cjs", "module.exports = 'f';\n"),
        ("shared/late.mjs", "export default 'g';\n"),
        ("shared/throws.mjs", "export default 'h';\n"),
        (
            "proj/node_modules/pkg/package.json",
            "{ \"name\": \"pkg\", \"version\": \"1.0.1\", \"type\": \"module\", \"exports\": \"./index.js\" }\n",
        ),
    ] {
        s.write(rel, body);
        assert!(!skips(), "{rel}");
        assert!(skips(), "after {rel}");
    }
}

/// Brrrty's own files in the folder for temporary files are not the site's: a CI runner that keeps
/// only the cache folder, or a restart, empties it between builds.
#[test]
fn an_emptied_temp_folder_ends_no_record() {
    if !has_node() {
        return;
    }
    for hooks in [true, false] {
        let s = Site::new(MODULES);
        let options = if hooks {
            String::new()
        } else {
            s.no_load_hooks()
        };
        let tmp = s.empty_temp();
        let skips = || {
            let mut c = s.command(&["build"]);
            let (ok, text) = s.run(in_temp(&mut c, &tmp).env("NODE_OPTIONS", &options));
            assert!(ok, "{text}");
            text.contains(SKIPPED)
        };
        assert!(!skips(), "the first build checks, load hooks: {hooks}");
        assert!(skips(), "nothing changed, load hooks: {hooks}");
        assert!(
            fs::read_dir(&tmp).unwrap().next().is_some(),
            "the worker's script is in this folder"
        );
        s.empty_temp();
        assert!(skips(), "after emptying it, load hooks: {hooks}");
    }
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

/// Writes `body` to `rel`, which brings `s` to something only the check can tell: the build checks,
/// gives what a checked build gives, and nothing is kept of it. `page` then has `text`.
#[track_caller]
fn comes_to_need_the_check(s: &Site, rel: &str, body: &str, page: &str, text: &str) {
    assert!(!s.skips(&[]));
    assert!(s.skips(&[]));
    s.write(rel, body);
    assert!(!s.skips(&[]));
    let page = fs::read_to_string(s.dir.path().join("proj/_site").join(page)).unwrap();
    assert!(page.contains(text), "{page}");
    let pages = s.pages();
    assert!(!s.skips(&[]), "no build after it skips the check");
    assert_eq!(s.pages(), pages);
    assert!(!s.skips(&["--order-check"]));
    assert_eq!(s.pages(), pages);
}

/// Whether what one page's function writes onto another follows the order (#1166).
#[test]
fn a_write_onto_another_page_needs_the_check() {
    if !has_node() {
        return;
    }
    let config = "module.exports = (c) => {
  c.addGlobalData('eleventyComputed.a', () => async (data) => {
    const all = data.collections.all;
    if (!all.length || !data.adds) return 0;
    (all.find((p) => p.fileSlug === 'a1').data.seen ??= []).push(data.page.fileSlug);
    return 1;
  });
};
";
    let data = "module.exports = { tags: 'post' };\n";
    let list = "---\neleventyExcludeFromCollections: true\n---\n{% for p in collections.post %}{{ p.data.seen | join(' ') if p.data.seen }};{% endfor %}\n";
    let s = Site::new(&[
        (
            "proj/brrrty.config.rhai",
            "config.set_js_config(\"node\");\n",
        ),
        ("proj/eleventy.config.js", config),
        ("proj/a/a.11tydata.js", data),
        ("proj/b/b.11tydata.js", data),
        ("proj/a/a1.md", "x\n"),
        ("proj/b/b1.md", "x\n"),
        ("proj/list.njk", list),
    ]);
    let adds = "---\nadds: true\n---\nx\n";
    comes_to_need_the_check(&s, "proj/b/b1.md", adds, "list/index.html", "b1;");
}

/// The check leaves out a function that keeps what it reads from files, while the build writes none
/// of them (#1644). An edit that has it read one that is written brings the check back.
#[test]
fn an_edit_that_keeps_a_file_the_build_writes_needs_the_check() {
    if !has_node() {
        return;
    }
    let config = r#"const { readFileSync, writeFileSync } = require("node:fs");
const cache = new Map();
module.exports = (c) => {
  c.addShortcode("mark", (name) => {
    if (!cache.has(name)) cache.set(name, readFileSync(`parts/${name}.txt`, "utf8"));
    return cache.get(name);
  });
  c.addShortcode("write", (text) => { writeFileSync("parts/made.txt", text); return ""; });
};
"#;
    let s = Site::new(&[
        (
            "proj/brrrty.config.rhai",
            "config.set_js_config(\"node\");\n",
        ),
        ("proj/eleventy.config.js", config),
        ("proj/parts/dot.txt", "dot"),
        ("proj/parts/made.txt", "new"),
        ("proj/a.njk", "{% write \"new\" %}a"),
        ("proj/b.md", "{% mark \"dot\" %}{% mark \"dot\" %}"),
    ]);
    let build = || {
        let (ok, text) = s.run(s.command(&["build"]).env("BRRRTY_JS_PROOF_MS", "0"));
        assert!(ok, "{text}");
        text
    };
    assert!(!build().contains(SKIPPED));
    s.write("proj/b.md", "{% mark \"dot\" %} edited");
    let text = build();
    assert!(text.contains(SKIPPED), "{text}");
    s.write("proj/b.md", "{% mark \"made\" %}");
    let text = build();
    assert!(!text.contains(SKIPPED), "{text}");
    let page = fs::read_to_string(s.dir.path().join("proj/_site/b/index.html")).unwrap();
    assert_eq!(page.trim(), "<p>new</p>");
}

/// Whether the outer layout shows the same from a list the inner one sorted (#1167).
#[test]
fn layouts_that_sort_one_list_need_the_check() {
    if !has_node() {
        return;
    }
    let config = "module.exports = (c) => {
  const titles = (l) => l.map((p) => p.fileSlug).join(',');
  const rank = (a, b) => b.data.rank - a.data.rank;
  c.addTemplateFormats('tt');
  c.addExtension('tt', { compile: () => (d) => titles(d.collections.post.sort(rank)) });
};
";
    let s = Site::new(&[
        ("proj/package.json", "{\"type\":\"commonjs\"}"),
        (
            "proj/brrrty.config.rhai",
            "config.set_js_config(\"node\");\n",
        ),
        ("proj/eleventy.config.js", config),
        ("proj/_includes/sorts.tt", "sorts"),
        (
            "proj/_includes/inner.tt",
            "---\nlayout: sorts.tt\n---\nsorts",
        ),
        (
            "proj/p/one.md",
            "---\nrank: 1\ntags: post\ndate: 2024-01-01\n---\nx\n",
        ),
        (
            "proj/p/two.md",
            "---\nrank: 2\ntags: post\ndate: 2024-01-01\n---\nx\n",
        ),
        ("proj/page.md", "page\n"),
    ]);
    let laid_out = "---\nlayout: inner.tt\n---\npage\n";
    comes_to_need_the_check(&s, "proj/page.md", laid_out, "page/index.html", "two,one");
}

/// A build that fails without the check is made again with it, whatever made it fail. Where that
/// passes, the next builds check from the start rather than fail first.
#[test]
fn a_build_that_fails_without_the_check_is_made_again_with_it() {
    if !has_node() {
        return;
    }
    // Fails where `ready` isn't there yet, as code does that counts on a folder another page makes.
    let config = "const { existsSync, writeFileSync } = require('fs');
module.exports = (c) => {
  c.addShortcode('album', () => {
    if (existsSync(process.env.READY)) return 'album';
    writeFileSync(process.env.READY, '');
    throw new Error('not ready');
  });
};
";
    let s = Site::new(&[
        ("proj/package.json", "{\"type\":\"commonjs\"}"),
        (
            "proj/brrrty.config.rhai",
            "config.set_js_config(\"node\");\n",
        ),
        ("proj/eleventy.config.js", config),
        ("proj/a.md", "{% album %}\n"),
    ]);
    let ready = tempfile::tempdir().unwrap();
    let ready = ready.path().join("ready");
    fs::write(&ready, "").unwrap();
    let build = || {
        let (ok, text) = s.run(s.command(&["build"]).env("READY", &ready));
        assert!(ok, "{text}");
        text.contains(SKIPPED)
    };
    assert!(!build());
    assert!(build());
    fs::remove_file(&ready).unwrap();
    s.write("proj/a.md", "{% album %} one\n");
    assert!(!build());
    s.write("proj/a.md", "{% album %} two\n");
    assert!(!build(), "it would fail without the check again");
    s.write("proj/a.md", "{% album %} three\n");
    assert!(!build(), "that holds for more than one build");
    // Other code may not need it.
    s.write("proj/eleventy.config.js", &format!("{config}// changed\n"));
    assert!(!build());
    assert!(build());
}

/// A version manager's program is the same file whichever Node it runs.
#[cfg(unix)]
#[test]
fn another_node_behind_the_same_program_ends_it() {
    use std::os::unix::fs::PermissionsExt;
    if !has_node() {
        return;
    }
    let s = Site::new(SITE);
    let node = s.dir.path().join("shim");
    let other = s.dir.path().join("other");
    let script = format!(
        "#!/bin/sh\nif [ \"$1\" = -e ] && [ -f '{}' ]; then\n  exec node -e \"Object.defineProperty(process, 'version', {{ value: 'v99.0.0' }}); $2\"\nfi\nexec node \"$@\"\n",
        other.display()
    );
    fs::write(&node, script).unwrap();
    fs::set_permissions(&node, fs::Permissions::from_mode(0o755)).unwrap();
    let skips = || {
        let (ok, text) = s.run(s.command(&["build"]).env("BRRRTY_NODE", &node));
        assert!(ok, "{text}");
        text.contains(SKIPPED)
    };
    assert!(!skips());
    assert!(skips());
    fs::write(&other, "").unwrap();
    assert!(!skips());
    assert!(skips());
}

/// A file the site's code writes again in each build is no change. One that comes out different is
/// none either, unless the code read it first.
#[test]
fn files_the_build_writes_are_compared_with_the_last_ones() {
    if !has_node() {
        return;
    }
    let s = Site::new(SITE);
    let config = |text: &str| {
        format!(
            "require('fs').writeFileSync('made.txt', {text});\nmodule.exports = (c) => {{\n  c.addFilter('shout', (s) => s);\n  return {{ dir: {{ input: 'src' }} }};\n}};\n"
        )
    };
    s.write("proj/eleventy.config.js", &config("'same'"));
    assert!(!s.skips(&[]));
    settle();
    // The first one can't tell it from an edit.
    assert!(!s.skips(&[]));
    settle();
    assert!(s.skips(&[]));
    // One that was there when the build started, and is the same at its end, is known at once.
    fs::remove_dir_all(s.dir.path().join("cache")).unwrap();
    settle();
    assert!(!s.skips(&[]));
    settle();
    assert!(s.skips(&[]));
    s.write("proj/eleventy.config.js", &config("String(Math.random())"));
    assert!(!s.skips(&[]));
    settle();
    assert!(s.skips(&[]));
    s.write(
        "proj/eleventy.config.js",
        &config("require('fs').readFileSync('made.txt', 'utf8').length + String(Math.random())"),
    );
    for _ in 0..3 {
        assert!(!s.skips(&[]));
        settle();
    }
}

/// A config whose own output folder is `dist`, where it writes a file of its own as `code` says.
fn writes_in_dist(input: &str, code: &str) -> String {
    format!(
        "const fs = require('fs');\nfs.mkdirSync('dist', {{ recursive: true }});\n{code}\nmodule.exports = (c) => {{\n  c.addFilter('shout', (s) => s);\n  return {{ dir: {{ input: '{input}', output: 'dist' }} }};\n}};\n"
    )
}

/// With `--output`, the folder the config names is still where the site's plugins put what they
/// make. That is no part of the site's code, as it isn't without the flag.
#[test]
fn what_is_made_in_the_configs_own_output_folder_ends_nothing() {
    if !has_node() {
        return;
    }
    let s = Site::new(SITE);
    s.write(
        "proj/eleventy.config.js",
        &writes_in_dist(
            "src",
            "fs.writeFileSync('dist/icon.png', String(Math.random()));",
        ),
    );
    for args in [&[][..], &["--output", "../out"]] {
        assert!(!s.skips(args), "the first build checks: {args:?}");
        settle();
        assert!(s.skips(args), "{args:?}");
        settle();
        s.write("proj/src/post.md", &format!("edited {}\n", args.len()));
        assert!(s.skips(args), "after an edit: {args:?}");
    }
}

/// So it is where that folder is in the input, as with the project itself as the input, and where
/// the config names none, so that it is `_site` (#1765).
#[test]
fn what_is_made_in_an_own_output_folder_in_the_input_or_unnamed_ends_nothing() {
    if !has_node() {
        return;
    }
    let args = &["--output", "../out"];
    let code = "fs.writeFileSync('dist/icon.png', String(Math.random()));";
    let root = writes_in_dist(".", code);
    let unnamed = |input: &str| {
        let named = writes_in_dist(input, code);
        let unnamed = named
            .replace(", output: 'dist'", "")
            .replace("dist", "_site");
        assert!(!unnamed.contains("output"));
        unnamed
    };
    for (what, page, config) in [
        ("in the input", "proj/post.md", root),
        ("unnamed", "proj/src/post.md", unnamed("src")),
        ("both", "proj/post.md", unnamed(".")),
    ] {
        let s = Site::new(&[SITE[0], (page, "{{ 'post' | shout }}\n")]);
        s.write("proj/eleventy.config.js", &config);
        assert!(!s.skips(args), "the first build checks: {what}");
        settle();
        s.write(page, "{{ 'edited' | shout }}\n");
        assert!(s.skips(args), "after an edit: {what}");
    }
}

/// The same where the config's output folder is in the input folder, as it is for every site whose
/// input is `.`: a service worker made for the pages there is no source (#1766). Code, data and
/// templates there still count.
#[test]
fn what_is_made_in_an_output_folder_in_the_input_ends_nothing() {
    if !has_node() {
        return;
    }
    let args = &["--output", "../out"];
    let s = Site::new(&[
        SITE[0],
        ("proj/index.njk", "{{ 'home' | shout }}\n"),
        ("proj/dist/sw.js", "// 0\n"),
        ("proj/dist/feed.json", "{}\n"),
        ("proj/dist/_data/a.json", "{}\n"),
    ]);
    let make = |file: &str| {
        writes_in_dist(
            ".",
            &format!("fs.writeFileSync('dist/{file}', `// ${{Math.random()}}`);"),
        )
    };
    s.write("proj/eleventy.config.js", &make("sw.js"));
    assert!(!s.skips(args), "the first build checks");
    settle();
    assert!(s.skips(args));
    settle();
    s.write("proj/index.njk", "---\nt: 1\n---\n{{ 'home' | shout }}\n");
    assert!(!s.skips(args), "a template changed");
    settle();
    s.write("proj/post.md", "{{ 'post' | shout }}\n");
    assert!(s.skips(args), "a page is content");
    s.write("proj/dist/old.11ty.js", "module.exports = () => 'old';\n");
    assert!(!s.skips(args), "a template there was added");
    s.write("proj/dist/old.11tydata.js", "module.exports = {};\n");
    assert!(!s.skips(args), "a data file there was added");
    s.write("proj/dist/package.json", "{}\n");
    assert!(!s.skips(args), "a package.json there was added");
}

/// A file in the project's `.cache` that the site's code makes in each build, and a filter reads:
/// one that holds the same when the build ends as when it began is no change, on the first build
/// too.
#[test]
fn a_cache_file_written_again_as_it_was_ends_nothing() {
    if !has_node() {
        return;
    }
    let s = Site::new(SITE);
    // What the site reads in the folder for temporary files doesn't count, and the site is in it.
    let tmp = s.empty_temp();
    let skips = || {
        let mut c = s.command(&["build"]);
        let (ok, text) = s.run(in_temp(&mut c, &tmp));
        assert!(ok, "{text}");
        text.contains(SKIPPED)
    };
    let config = |write: &str| {
        format!(
            "const fs = require('fs');\n{write}\nmodule.exports = (c) => {{\n  c.addFilter('shout', (s) => s + fs.readFileSync('.cache/icon.svg'));\n  return {{ dir: {{ input: 'src' }} }};\n}};\n"
        )
    };
    // Put in place whole: the order check's own Nodes load the config too, and `writeFileSync` empties
    // the file first, so a filter that runs just then would find nothing in it.
    let make = |what: &str| {
        config(&format!(
            "const made = `${{require('os').tmpdir()}}/icon-${{process.pid}}`;\nfs.writeFileSync(made, {what});\nfs.renameSync(made, '.cache/icon.svg');"
        ))
    };
    s.write("proj/.cache/icon.svg", "<svg/>");
    s.write("proj/eleventy.config.js", &make("'<svg/>'"));
    assert!(!skips(), "the first build checks");
    settle();
    assert!(skips());
    // One that comes out different each time is a change.
    s.write("proj/eleventy.config.js", &make("String(Math.random())"));
    for _ in 0..3 {
        assert!(!skips());
        settle();
    }
    // So is an edit of it.
    s.write("proj/eleventy.config.js", &config(""));
    assert!(!skips());
    assert!(skips());
    s.write("proj/.cache/icon.svg", "<svg></svg>");
    assert!(!skips(), "the file changed");
}

/// What the site's code loads from that folder counts, and so does a template there that is one of
/// the site's pages.
#[test]
fn code_and_pages_in_the_configs_own_output_folder_count() {
    if !has_node() {
        return;
    }
    let args = &["--output", "../out"];
    let s = Site::new(SITE);
    s.write("proj/dist/made.js", "module.exports = 1;\n");
    s.write(
        "proj/eleventy.config.js",
        &writes_in_dist("src", "require('./dist/made.js');"),
    );
    assert!(!s.skips(args));
    assert!(s.skips(args));
    s.write("proj/dist/made.js", "module.exports = 2;\n");
    assert!(!s.skips(args), "a loaded file changed");

    let s = Site::new(&[
        SITE[0],
        ("proj/index.njk", "{{ 'home' | shout }}\n"),
        ("proj/dist/old.njk", "{{ 'old' | shout }}\n"),
    ]);
    s.write("proj/eleventy.config.js", &writes_in_dist(".", ""));
    assert!(!s.skips(args));
    assert!(s.skips(args));
    s.write("proj/dist/old.njk", "{{ 'new' | shout }}\n");
    assert!(!s.skips(args), "a page's template changed");

    // The same in the folder that is the output's where the config names none.
    let s = Site::new(&[
        SITE[0],
        ("proj/index.njk", "{{ 'home' | shout }}\n"),
        ("proj/_site/old.njk", "{{ 'old' | shout }}\n"),
        ("proj/_site/made.js", "module.exports = 1;\n"),
        (
            "proj/eleventy.config.js",
            "require('./_site/made.js');\nmodule.exports = (c) => { c.addFilter('shout', (s) => s); };\n",
        ),
    ]);
    assert!(!s.skips(args));
    assert!(s.skips(args));
    s.write("proj/_site/old.njk", "{{ 'new' | shout }}\n");
    assert!(!s.skips(args), "a page's template changed in _site");
    assert!(s.skips(args));
    s.write("proj/_site/made.js", "module.exports = 2;\n");
    assert!(!s.skips(args), "a loaded file changed in _site");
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
    // The folders they wrote are the project's files to the next one.
    settle();
    s.skips(&["--order-check"]);
    assert!(s.skips(&[]));
}

/// Pages `q00.md` on that hold `pages`, on a site whose `tagged` filter keeps its result between
/// pages (#1204).
fn keeps_a_list(pages: &[&str]) -> Site {
    let config = "const memo = {};
const wait = () => new Promise((r) => setTimeout(r, 5));
const rank = (a, b) => b.data.rank - a.data.rank;
const title = (a, b) => (a.data.title < b.data.title ? -1 : 1);
module.exports = (c) => {
  c.addFilter('tagged', (l, k) => (memo[k] ??= l.filter((p) => p.data.rank > 0)));
  c.addFilter('keep', (l, k) => (memo[k] ??= l));
  c.addFilter('fresh', (l) => l.filter((p) => p.data.rank > 0));
  c.addFilter('byRank', (l) => l.sort(rank));
  c.addFilter('byTitle', (l) => l.sort(title));
  c.addFilter('freshByRank', function (l) { return this.byRank(this.fresh(l)); });
  c.addFilter('boxed', (o) => o.items.sort(rank));
  c.addFilter('withTag', (l) => Object.assign(Promise.resolve(l.length), { tag: 'T' }));
  c.addFilter('cached', (l) => (memo.promise ??= Promise.resolve(l.length)));
  c.addFilter('later', async (l) => l.length);
  c.addFilter('asyncTagged', async (l, k) => (memo[k] ??= l.filter((p) => p.data.rank > 0)));
  c.addFilter('slowTagged', async (l, k) => { await wait(); return (memo[k] ??= l.filter((p) => p.data.rank > 0)); });
  c.addFilter('fails', async () => { throw new Error('nobody waits'); });
  c.addFilter('slowFails', async () => { await wait(); throw new Error('nobody waits'); });
  c.addFilter('plainLater', (l) => Promise.resolve(l.length));
  c.addFilter('slowRank', async (l) => { l.sort(rank); await wait(); return l; });
  c.addFilter('slowTitle', async (l) => { l.sort(title); await wait(); return l; });
  c.addFilter('titles', (l) => l.map((p) => p.data.title).join());
  c.addFilter('otherRealm', async (l, k) => (memo[k] ??= require('vm').runInNewContext('(l) => Array.from(l)')(l.filter((p) => p.data.rank > 0))));
  c.addFilter('sortKey', (k) => { memo[k]?.sort(rank); return 'sorted'; });
  c.addShortcode('sortKept', () => { memo.x.sort(rank); return 'sorted'; });
  return { dir: { input: 'src' }, markdownTemplateEngine: 'njk' };
};
";
    let s = Site::new(&[
        ("proj/package.json", "{\"type\":\"commonjs\"}"),
        (
            "proj/brrrty.config.rhai",
            "config.set_js_config(\"node\");\n",
        ),
        ("proj/eleventy.config.js", config),
    ]);
    for (title, rank) in [("one", 2), ("two", 3), ("three", 1)] {
        let post =
            format!("---\ntitle: {title}\nrank: {rank}\ndate: 2024-01-01\ntags: post\n---\nx\n");
        s.write(&format!("proj/src/p/{title}.md"), &post);
    }
    for (i, page) in pages.iter().enumerate() {
        s.write(&format!("proj/src/q{i:02}.md"), page);
    }
    s
}

/// The build passes and the pages of [`keeps_a_list`] show `want`. What it printed.
#[track_caller]
fn shows_pages(s: &Site, want: &[&str]) -> String {
    let text = s.built(&[]);
    let shown: Vec<String> = (0..want.len())
        .map(|i| {
            let page = format!("proj/_site/q{i:02}/index.html");
            let html = fs::read_to_string(s.dir.path().join(page)).unwrap();
            html.trim()
                .trim_start_matches("<p>")
                .trim_end_matches("</p>")
                .to_string()
        })
        .collect();
    assert_eq!(shown, want, "{text}");
    text
}

/// As [`shows_pages`], and the build checked.
#[track_caller]
fn checks_and_shows(s: &Site, want: &[&str]) {
    let skipped = shows_pages(s, want).contains(SKIPPED);
    assert!(!skipped, "a list that is kept and changes needs the check");
}

const KEPT: &str = "{{ collections.post | tagged('x') | titles }}\n";
const BY_RANK: &str = "two,one,three";
const BY_TITLE: &str = "one,three,two";

/// One page is edited to sort a list the config keeps: the pages after it show that order too,
/// though nobody edited them. Real 11ty 3.1.8: corpus probe `1204u-edited`.
#[test]
fn an_edit_that_sorts_a_kept_list_needs_the_check() {
    if !has_node() {
        return;
    }
    let s = keeps_a_list(&[KEPT; 6]);
    assert!(!s.skips(&[]));
    assert!(s.skips(&[]), "a kept list that never changes needs none");
    s.write(
        "proj/src/q02.md",
        "{{ collections.post | tagged('x') | byRank | titles }}\n",
    );
    let want = [BY_TITLE, BY_TITLE, BY_RANK, BY_RANK, BY_RANK, BY_RANK];
    checks_and_shows(&s, &want);
    checks_and_shows(&s, &want);
    // Without the sort nothing needs the check any more.
    s.write("proj/src/q02.md", KEPT);
    checks_and_shows(&s, &[BY_TITLE; 6]);
    assert!(s.skips(&[]));
}

/// A list a filter makes anew for each page may be sorted by the next one: nothing is shared.
#[test]
fn an_edit_that_sorts_a_new_list_skips_the_check() {
    if !has_node() {
        return;
    }
    let sorted = "{{ collections.post | fresh | byRank | titles }}\n";
    let s = keeps_a_list(&[KEPT, sorted, KEPT, sorted]);
    assert!(!s.skips(&[]));
    assert!(s.skips(&[]));
    s.write("proj/src/q02.md", sorted);
    assert!(s.skips(&[]));
    let page = fs::read_to_string(s.dir.path().join("proj/_site/q02/index.html")).unwrap();
    assert!(page.contains(BY_RANK), "{page}");
}

/// The same, sorted by a call that is given no list, on a page that has none.
#[test]
fn an_edit_that_sorts_a_kept_list_from_a_shortcode_needs_the_check() {
    if !has_node() {
        return;
    }
    let s = keeps_a_list(&[KEPT; 6]);
    assert!(!s.skips(&[]));
    assert!(s.skips(&[]));
    // Last, so that no page may be given the list after it.
    for (edited, want) in [
        (
            "proj/src/q05.md",
            [BY_TITLE, BY_TITLE, BY_TITLE, BY_TITLE, BY_TITLE, "sorted"],
        ),
        (
            "proj/src/q02.md",
            [BY_TITLE, BY_TITLE, "sorted", BY_RANK, BY_RANK, "sorted"],
        ),
    ] {
        s.write(edited, "{% sortKept %}\n");
        checks_and_shows(&s, &want);
    }
}

/// Filters that sort a kept list and then wait, so that other pages' sorts come in between. Real
/// 11ty 3.1.8: corpus probe `1204u-async`.
#[test]
fn an_edit_of_pages_that_sort_a_kept_list_and_wait_needs_the_check() {
    if !has_node() {
        return;
    }
    let slow = |how: &str| format!("{{{{ collections.post | tagged('x') | {how} | titles }}}}\n");
    let rank = slow("slowRank");
    let s = keeps_a_list(&[rank.as_str(); 12]);
    s.skips(&[]);
    for i in (1..12).step_by(2) {
        s.write(&format!("proj/src/q{i:02}.md"), &slow("slowTitle"));
    }
    checks_and_shows(&s, &[BY_RANK, BY_TITLE].repeat(6));
}

const LOOP: &str = "{% for p in collections.post | tagged('x') %}{{ p.data.title }},{% endfor %}\n";

/// As [`an_edit_that_sorts_a_kept_list_from_a_shortcode_needs_the_check`], where the kept list is
/// shown by loops, so no call of those pages takes it in a filter chain (#1295). Real 11ty 3.1.8:
/// corpus probes `1204w5-loop-short` and `1204w5-mixed-short`.
#[test]
fn an_edit_that_sorts_a_list_kept_for_loops_needs_the_check() {
    if !has_node() {
        return;
    }
    for chains in [false, true] {
        let pages: Vec<&str> = (0..8)
            .map(|i| if chains && i % 2 == 1 { KEPT } else { LOOP })
            .collect();
        let s = keeps_a_list(&pages);
        assert!(!s.skips(&[]));
        assert!(s.skips(&[]), "a kept list that never changes needs none");
        s.write("proj/src/q02.md", "{% sortKept %}\n");
        let want: Vec<String> = pages
            .iter()
            .enumerate()
            .map(|(i, &page)| {
                let titles = if i < 2 { BY_TITLE } else { BY_RANK };
                match i {
                    2 => "sorted".to_string(),
                    _ if page == LOOP => format!("{titles},"),
                    _ => titles.to_string(),
                }
            })
            .collect();
        let want: Vec<&str> = want.iter().map(String::as_str).collect();
        checks_and_shows(&s, &want);
        checks_and_shows(&s, &want);
    }
}

/// A `.11ty.js` page that writes `code`, where `l` is the posts.
fn js_page(code: &str) -> String {
    format!(
        "module.exports = class {{ data() {{ return {{ x: 1 }}; }} async render(d) {{ const l = d.collections.post; {code} }} }};\n"
    )
}

const JS_TITLES: &str = ".map((p) => p.data.title).join() + ',';";

/// The same, where `.11ty.js` pages are given the kept list by calling the filter themselves
/// (#1448). Real 11ty 3.1.8: corpus probe `r1445-jsread`.
#[test]
fn an_edit_that_sorts_a_list_kept_for_js_templates_needs_the_check() {
    if !has_node() {
        return;
    }
    let s = keeps_a_list(&[]);
    let page = js_page(&format!("return this.tagged(l, 'x'){JS_TITLES}"));
    for i in [0, 1, 3, 4, 5, 6, 7] {
        s.write(&format!("proj/src/q{i:02}.11ty.js"), &page);
    }
    s.write("proj/src/q02.md", "plain\n");
    assert!(!s.skips(&[]));
    assert!(s.skips(&[]), "a kept list that never changes needs none");
    s.write("proj/src/q02.md", "{% sortKept %}\n");
    let shown = format!("{BY_TITLE},");
    let mut want = [shown.as_str(); 8];
    want[2] = "sorted";
    checks_and_shows(&s, &want);
    checks_and_shows(&s, &want);
}

/// The same, where the filter is `async` (#1564): the list is the one its promise gives, settled
/// when the filter returns or after it has waited. Real 11ty 3.1.8: corpus run 52808674054.
#[test]
fn an_edit_that_sorts_a_list_an_async_filter_gives_js_templates_needs_the_check() {
    if !has_node() {
        return;
    }
    for filter in ["asyncTagged", "slowTagged"] {
        let s = keeps_a_list(&[]);
        let page = js_page(&format!("return (await this.{filter}(l, 'x')){JS_TITLES}"));
        for i in [0, 1, 3, 4, 5, 6, 7] {
            s.write(&format!("proj/src/q{i:02}.11ty.js"), &page);
        }
        s.write("proj/src/q02.md", "plain\n");
        assert!(!s.skips(&[]));
        // A filter that waits before it gives the list is only seen late: the check runs
        // for its kept list even while that never changes.
        assert_eq!(s.skips(&[]), filter == "asyncTagged", "{filter}");
        s.write("proj/src/q02.md", "{% sortKept %}\n");
        let shown = format!("{BY_TITLE},");
        let mut want = [shown.as_str(); 8];
        want[2] = "sorted";
        checks_and_shows(&s, &want);
        checks_and_shows(&s, &want);
    }
}

/// The same, where the page sorts the list an `async` filter gave it before it waits for it: the
/// order noted is the one the filter gave. The other pages wait, so that `q05` runs first. A list
/// of another realm is read only later, so the check runs for it. Real 11ty 3.1.8: corpus run
/// 52895347041.
#[test]
fn an_edit_that_sorts_an_async_filters_list_before_waiting_needs_the_check() {
    if !has_node() {
        return;
    }
    for filter in ["tagged", "asyncTagged", "otherRealm"] {
        let s = keeps_a_list(&[]);
        let page = js_page(&format!(
            "await new Promise((r) => setTimeout(r, 40)); return (await this.{filter}(l, 'x')){JS_TITLES}"
        ));
        for i in [0, 1, 2, 3, 4, 6, 7] {
            s.write(&format!("proj/src/q{i:02}.11ty.js"), &page);
        }
        let sorts = js_page(&format!(
            "const [t] = await Promise.all([this.{filter}(l, 'x'), this.sortKey(l.some((p) => p.data.flag) ? 'x' : 'y')]); return t{JS_TITLES}"
        ));
        s.write("proj/src/q05.11ty.js", &sorts);
        assert!(!s.skips(&[]));
        assert_eq!(s.skips(&[]), filter != "otherRealm", "{filter}");
        s.write(
            "proj/src/p/one.md",
            "---\ntitle: one\nrank: 2\ndate: 2024-01-01\ntags: post\nflag: true\n---\nx\n",
        );
        let (before, after) = (format!("{BY_TITLE},"), format!("{BY_RANK},"));
        let mut want = [before.as_str(); 8];
        want[5..].fill(&after);
        checks_and_shows(&s, &want);
    }
}

/// A rejected promise that nothing waits for is left unhandled, though the list another one gives is
/// noted: the build stops, as 11ty does.
#[test]
fn a_rejection_a_js_template_does_not_wait_for_stays_unhandled() {
    if !has_node() {
        return;
    }
    for filter in ["fails", "slowFails"] {
        let s = keeps_a_list(&[]);
        let code =
            format!("this.{filter}(); await new Promise((r) => setTimeout(r, 20)); return 'x';");
        s.write("proj/src/q00.11ty.js", &js_page(&code));
        let (ok, text) = s.run(&mut s.command(&["build"]));
        assert!(!ok && text.contains("nobody waits"), "{filter}: {text}");
    }
}

/// The same, where the filter keeps the list the first page passed it: that page is handed its own
/// list back, and the only other one is given it once.
#[test]
fn an_edit_that_sorts_a_list_a_js_template_passed_needs_the_check() {
    if !has_node() {
        return;
    }
    let s = keeps_a_list(&["", "", "plain\n"]);
    let page = js_page(&format!("return this.keep([...l], 'x'){JS_TITLES}"));
    for i in 0..2 {
        fs::remove_file(s.dir.path().join(format!("proj/src/q{i:02}.md"))).unwrap();
        s.write(&format!("proj/src/q{i:02}.11ty.js"), &page);
    }
    assert!(!s.skips(&[]));
    assert!(s.skips(&[]), "a kept list that never changes needs none");
    s.write("proj/src/q02.md", "{% sortKept %}\n");
    let shown = format!("{BY_TITLE},");
    checks_and_shows(&s, &[&shown, &shown, "sorted"]);
}

/// As [`an_edit_that_sorts_a_new_list_skips_the_check`], where a `.11ty.js` page calls the filters,
/// or one filter calls the others.
#[test]
fn an_edit_that_sorts_a_new_list_in_a_js_template_skips_the_check() {
    if !has_node() {
        return;
    }
    for sorted in [
        "this.byRank(this.fresh(l))",
        "this.byRank(this.byTitle(this.fresh(l)))",
        "this.freshByRank(l)",
        "this.byRank([...l])",
        "this.boxed({ items: this.fresh(l) })",
    ] {
        let page = |more: &str| js_page(&format!("return {sorted}{JS_TITLES} {more}"));
        let s = keeps_a_list(&[]);
        for i in 0..4 {
            s.write(&format!("proj/src/q{i:02}.11ty.js"), &page(""));
        }
        s.write("proj/src/q04.md", "plain\n");
        assert!(!s.skips(&[]));
        assert!(s.skips(&[]), "{sorted}");
        s.write("proj/src/q04.md", "edited\n");
        assert!(s.skips(&[]), "{sorted}");
        let html = fs::read_to_string(s.dir.path().join("proj/_site/q02/index.html")).unwrap();
        assert_eq!(html.trim(), format!("{BY_RANK},"), "{sorted}");
    }
}

/// The same, where a computed function returns the list: one call gives it twice, by the filter and
/// as its own result.
#[test]
fn an_edit_that_sorts_a_new_list_in_a_computed_function_skips_the_check() {
    if !has_node() {
        return;
    }
    for sorted in [
        "this.fresh(l).sort((a, b) => b.data.rank - a.data.rank)",
        "this.byRank(this.fresh(l))",
        "this.boxed({ items: this.fresh(l) })",
    ] {
        let computed = format!(
            "eleventyComputed: {{ picked: function (d) {{ const l = d.collections.post || []; return {sorted}; }} }}"
        );
        for js_page in [false, true] {
            let s = keeps_a_list(&["plain\n"; 5]);
            for i in 0..4 {
                let page = format!("proj/src/q{i:02}");
                if js_page {
                    fs::remove_file(s.dir.path().join(format!("{page}.md"))).unwrap();
                    s.write(
                        &format!("{page}.11ty.js"),
                        &format!("module.exports = class {{ data() {{ return {{ {computed} }}; }} render(d) {{ return d.picked{JS_TITLES} }} }};\n"),
                    );
                } else {
                    s.write(
                        &format!("{page}.11tydata.js"),
                        &format!("module.exports = {{ {computed} }};\n"),
                    );
                    s.write(&format!("{page}.md"), "{{ picked | titles }},\n");
                }
            }
            let case = format!("{sorted}, .11ty.js: {js_page}");
            assert!(!s.skips(&[]), "{case}");
            assert!(s.skips(&[]), "{case}");
            s.write("proj/src/q04.md", "edited\n");
            assert!(s.skips(&[]), "{case}");
            let html = fs::read_to_string(s.dir.path().join("proj/_site/q02/index.html")).unwrap();
            assert!(html.contains(&format!("{BY_RANK},")), "{case}: {html}");
        }
    }
}

/// A kept list that computed functions are given by a filter, one page's call after another's: each
/// is a call of its own, though the worker runs them one at a time.
#[test]
fn an_edit_that_sorts_a_list_kept_for_computed_functions_needs_the_check() {
    if !has_node() {
        return;
    }
    let s = keeps_a_list(&["{{ shown }}\n", "{{ shown }}\n", "plain\n", "{{ shown }}\n"]);
    for i in [0, 1, 3] {
        s.write(
            &format!("proj/src/q{i:02}.11tydata.js"),
            "module.exports = { eleventyComputed: { shown: function (d) { return this.tagged(d.collections.post || [], (d.collections.post || []).length ? 'x' : 'none').map((p) => p.data.title).join(); } } };\n",
        );
    }
    assert!(!s.skips(&[]));
    assert!(s.skips(&[]), "a kept list that never changes needs none");
    s.write("proj/src/q02.md", "{% sortKept %}\n");
    checks_and_shows(&s, &[BY_TITLE, BY_TITLE, "sorted", BY_TITLE]);
}

/// A `.11ty.js` page gets the very promise a filter returns: its properties, its identity and when
/// it settles. Real 11ty 3.1.8: corpus probes `v1559-*`.
#[test]
fn a_js_template_gets_the_promise_a_filter_returns() {
    if !has_node() {
        return;
    }
    let s = keeps_a_list(&[]);
    let steps = |call: &str| {
        js_page(&format!(
            "const seen = []; const all = []; \
             for (let n = 0; n < 6; n++) {{ let p = Promise.resolve(); for (let i = 0; i < n; i++) p = p.then(() => {{}}); all.push(p.then(() => seen.push(n))); }} all.push({call}.then(() => seen.push('F'))); \
             await Promise.all(all); return seen.join();"
        ))
    };
    for (i, page) in [
        js_page("return String(this.withTag(l).tag);"),
        js_page("return String(this.cached(l) === this.cached(l));"),
        steps("this.later(l)"),
        steps("this.plainLater(l)"),
    ]
    .iter()
    .enumerate()
    {
        s.write(&format!("proj/src/q{i:02}.11ty.js"), page);
    }
    s.built(&[]);
    let shown: Vec<String> = (0..4)
        .map(|i| {
            let page = format!("proj/_site/q{i:02}/index.html");
            fs::read_to_string(s.dir.path().join(page)).unwrap()
        })
        .collect();
    assert_eq!(shown, ["T", "true", "0,F,1,2,3,4,5", "0,F,1,2,3,4,5"]);
}

/// A kept list that only one page is given, sorted by a function that no page called when the check
/// last passed (#1449): nothing shows the worker that it is kept. Real 11ty 3.1.8: corpus probes
/// `r1445-once`, `r1445-oncefirst` and `r1445-oncemid`.
#[test]
fn an_edit_that_sorts_a_list_only_one_page_is_given_needs_the_check() {
    if !has_node() {
        return;
    }
    let config = "const early = [{ t: 'a' }, { t: 'b' }, { t: 'c' }];
module.exports = (c) => {
  c.addFilter('early', () => early);
  c.addShortcode('flip', () => { early.reverse(); return 'flipped'; });
  return { dir: { input: 'src' }, markdownTemplateEngine: 'njk' };
};
";
    let shows = "{% for p in [1] | early %}{{ p.t }},{% endfor %}\n";
    for (edited, shown, want) in [(2, 6, "c,b,a,"), (3, 0, "a,b,c,"), (4, 3, "a,b,c,")] {
        let mut pages = ["plain\n"; 8];
        pages[shown] = shows;
        let s = keeps_a_list(&pages);
        s.write("proj/eleventy.config.js", config);
        assert!(!s.skips(&[]));
        assert!(s.skips(&[]), "a kept list that never changes needs none");
        s.write(&format!("proj/src/q{edited:02}.md"), "{% flip %}\n");
        let mut all = ["plain"; 8];
        all[shown] = want;
        all[edited] = "flipped";
        checks_and_shows(&s, &all);
        // The check may now be left out again, with the pages rendered as it found they must be.
        // The order the threads come in differs from one build to the next.
        for _ in 0..3 {
            shows_pages(&s, &all);
        }
    }
}

/// The same where what the call changes isn't a list a function returns: a number, a text made from
/// a kept list, or a list inside a kept object (#1566). Real 11ty 3.1.8: corpus probes
/// `r1563-scalar`, `r1563-text`, `r1563-box`.
#[test]
fn an_edit_that_changes_a_kept_number_text_or_object_needs_the_check() {
    if !has_node() {
        return;
    }
    let config = "let n = 0;
const early = [{ t: 'a' }, { t: 'b' }, { t: 'c' }];
const box = { list: early };
module.exports = (c) => {
  c.addFilter('n', () => n);
  c.addFilter('names', () => early.map((e) => e.t).join());
  c.addFilter('box', () => box);
  c.addShortcode('flip', () => { early.reverse(); n++; return 'flipped'; });
  return { dir: { input: 'src' }, markdownTemplateEngine: 'njk' };
};
";
    for (shows, want) in [
        ("{{ 1 | n }}", "1"),
        ("{{ 1 | names }}", "c,b,a"),
        (
            "{% for p in ([1] | box).list %}{{ p.t }},{% endfor %}",
            "c,b,a,",
        ),
    ] {
        let shows = format!("{shows}\n");
        let mut pages = ["plain\n"; 8];
        pages[6] = &shows;
        let s = keeps_a_list(&pages);
        s.write("proj/eleventy.config.js", config);
        assert!(!s.skips(&[]));
        assert!(s.skips(&[]), "{shows}");
        s.write("proj/src/q02.md", "{% flip %}\n");
        let mut all = ["plain"; 8];
        all[2] = "flipped";
        all[6] = want;
        checks_and_shows(&s, &all);
        for _ in 0..3 {
            shows_pages(&s, &all);
        }
    }
}

/// The first call of `j`, a filter that only reads what it is given, is in the edited page `edit`,
/// which gives it an object with code of its own: the reading runs that code, which changes what
/// other pages show (#1566). Real 11ty 3.1.8: corpus probes `r1610-*`.
#[track_caller]
fn reading_runs_the_objects_code(object: &str, reads: &str, edit: &str, want: &str) {
    if !has_node() {
        return;
    }
    let config = format!(
        "let n = 0;
const early = [{{ t: 'a' }}, {{ t: 'b' }}, {{ t: 'c' }}];
const flip = () => {{ n++; early.reverse(); return 'S'; }};
const o = {object};
module.exports = (c) => {{
  c.addFilter('early', () => early);
  c.addFilter('n', () => n);
  c.addFilter('obj', () => o);
  c.addFilter('j', (x) => {reads});
  return {{ dir: {{ input: 'src' }}, markdownTemplateEngine: 'njk' }};
}};
"
    );
    let mut pages = ["plain\n"; 8];
    pages[0] = "{% set o = 1 | obj %}x\n";
    pages[5] = "{{ 1 | n }}\n";
    pages[6] = "{% for p in ([1] | early) %}{{ p.t }},{% endfor %}\n";
    let s = keeps_a_list(&pages);
    s.write("proj/eleventy.config.js", &config);
    assert!(!s.skips(&[]));
    assert!(s.skips(&[]), "{object}");
    s.write("proj/src/q02.md", &format!("{edit}\n"));
    checks_and_shows(
        &s,
        &["x", "plain", want, "plain", "plain", "1", "c,b,a,", "plain"],
    );
}

#[test]
fn an_edit_that_first_reads_an_object_with_its_own_to_string_needs_the_check() {
    reading_runs_the_objects_code(
        "{ toString() { return flip(); } }",
        "`${x}`",
        "{{ 1 | obj | j }}",
        "S",
    );
}

#[test]
fn an_edit_that_first_reads_an_object_with_its_own_value_of_needs_the_check() {
    reading_runs_the_objects_code(
        "{ valueOf() { flip(); return 2; } }",
        "x * 2",
        "{{ 1 | obj | j }}",
        "4",
    );
}

#[test]
fn an_edit_that_first_reads_an_object_with_its_own_to_json_needs_the_check() {
    reading_runs_the_objects_code(
        "{ toJSON() { return flip(); } }",
        "JSON.stringify(x).length",
        "{{ 1 | obj | j }}",
        "3",
    );
}

#[test]
fn an_edit_that_first_reads_an_object_with_its_own_join_needs_the_check() {
    reading_runs_the_objects_code(
        "{ join() { return flip(); } }",
        "x.join('+')",
        "{{ 1 | obj | j }}",
        "S",
    );
}

#[test]
fn an_edit_that_first_reads_an_object_in_a_list_with_its_own_code_needs_the_check() {
    reading_runs_the_objects_code(
        "[{ toString() { return flip(); } }]",
        "x.join('+')",
        "{{ 1 | obj | j }}",
        "S",
    );
}

/// Called with plain values first, so that the call that counts may go the shorter way.
#[test]
fn an_edit_that_first_reads_an_object_with_its_own_code_after_plain_values_needs_the_check() {
    reading_runs_the_objects_code(
        "{ toString() { return flip(); } }",
        "`${x}`",
        "{{ 'a' | j }}{{ 'b' | j }}{{ 1 | obj | j }}",
        "abS",
    );
}

#[test]
fn an_edit_that_first_reads_an_object_with_its_own_code_after_plain_lists_needs_the_check() {
    reading_runs_the_objects_code(
        "[{ toString() { return flip(); } }]",
        "x.join('+')",
        "{{ ['a'] | j }}{{ ['b'] | j }}{{ 1 | obj | j }}",
        "abS",
    );
}

/// A function that touches no state changes nothing a page shows, so the first call of one needs no
/// check: given plain values, or a list it only reads.
#[test]
fn an_edit_that_first_calls_a_filter_that_touches_no_state_skips_the_check() {
    if !has_node() {
        return;
    }
    let config = "module.exports = (c) => {
  c.addFilter('up', (s) => s.toUpperCase());
  c.addFilter('month', (s) => { const [y, m] = s.split('-'); return `${m} of ${y}`; });
  c.addFilter('joined', (l) => l.join('+'));
  c.addFilter('first', (l) => l[0].t.u);
  return { dir: { input: 'src' }, markdownTemplateEngine: 'njk' };
};
";
    for (first, want) in [
        ("{{ 'a' | up }}", "A"),
        ("{{ '2024-3' | month }}", "3 of 2024"),
        ("{{ ['a', 'b'] | joined }}", "a+b"),
        ("{{ [{ t: { u: 'a' } }, 1] | first }}", "a"),
    ] {
        let s = keeps_a_list(&["plain\n", "plain\n"]);
        s.write("proj/eleventy.config.js", config);
        assert!(!s.skips(&[]));
        s.write("proj/src/q01.md", &format!("{first}\n"));
        let text = shows_pages(&s, &["plain", want]);
        assert!(text.contains(SKIPPED), "{first}:\n{text}");
    }
}

/// A function that every page of the last check called is given a new argument, and changes a kept
/// list that only one page shows (#1567). Whether that page is given it before or after the change
/// differs from build to build. Real 11ty 3.1.8: corpus probe `r1563-calledarg`.
#[test]
fn an_edit_that_has_a_called_function_sort_a_list_only_one_page_is_given_needs_the_check() {
    if !has_node() {
        return;
    }
    let config = "const early = [{ t: 'a' }, { t: 'b' }, { t: 'c' }];
module.exports = (c) => {
  c.addFilter('early', () => early);
  c.addShortcode('maybe', (x) => { if (x) early.reverse(); return 'flipped'; });
  return { dir: { input: 'src' }, markdownTemplateEngine: 'njk' };
};
";
    let mut pages = ["plain\n"; 8];
    pages[1] = "{% maybe false %}\n";
    pages[6] = "{% for p in [1] | early %}{{ p.t }},{% endfor %}\n";
    let s = keeps_a_list(&pages);
    s.write("proj/eleventy.config.js", config);
    assert!(!s.skips(&[]));
    assert!(s.skips(&[]), "a kept list that never changes needs none");
    s.write("proj/src/q02.md", "{% maybe true %}\n");
    let mut all = ["plain"; 8];
    (all[1], all[2], all[6]) = ("flipped", "flipped", "c,b,a,");
    checks_and_shows(&s, &all);
    for _ in 0..3 {
        shows_pages(&s, &all);
    }
}

/// The same edit where the config keeps `keeps` as `early`, the filter gives `gives`, and the
/// shortcode's new argument has it run `change` (all code): the page then shows `want`.
#[track_caller]
fn a_called_function_changes(keeps: &str, gives: &str, change: &str, want: &str) {
    let config = format!(
        "const early = {keeps};
module.exports = (c) => {{
  c.addFilter('early', () => {gives});
  c.addShortcode('maybe', (x) => {{ if (x) {{ {change}; }} return 'flipped'; }});
  return {{ dir: {{ input: 'src' }}, markdownTemplateEngine: 'njk' }};
}};
"
    );
    let mut pages = ["plain\n"; 8];
    pages[1] = "{% maybe false %}\n";
    pages[6] = "{% set l = [1] | early %}{% for p in l.list or l %}{% if p.t %}{{ p.t }},{% endif %}{% endfor %}\n";
    let s = keeps_a_list(&pages);
    s.write("proj/eleventy.config.js", &config);
    assert!(!s.skips(&[]));
    assert!(s.skips(&[]), "what is kept and never changes needs none");
    s.write("proj/src/q02.md", "{% maybe true %}\n");
    let mut all = ["plain"; 8];
    (all[1], all[2], all[6]) = ("flipped", "flipped", want);
    checks_and_shows(&s, &all);
    for _ in 0..3 {
        shows_pages(&s, &all);
    }
}

/// A value in the list that can't be read as text leaves the rest of the list readable (#1567).
/// Real 11ty 3.1.8: corpus probe `r1618-date`.
#[test]
fn a_called_function_that_sorts_a_list_with_dates_needs_the_check() {
    if has_node() {
        let keeps = "['a', 'b', 'c'].map((t, i) => ({ t, d: new Date(i) }))";
        a_called_function_changes(keeps, "early", "early.reverse()", "c,b,a,");
    }
}

/// Nothing but the date tells the items apart before the change and after it.
#[test]
fn a_called_function_that_sets_a_date_in_a_list_needs_the_check() {
    if has_node() {
        a_called_function_changes(
            "[{ d: new Date(5), get t() { return this.d.getTime(); } }]",
            "early",
            "early[0].d.setTime(7)",
            "7,",
        );
    }
}

/// Real 11ty 3.1.8: corpus probe `r1618-class`.
#[test]
fn a_called_function_that_sorts_a_list_of_class_instances_needs_the_check() {
    if has_node() {
        let keeps = "(() => { class P { constructor(t) { this.t = t; } } return ['a', 'b', 'c'].map((t) => new P(t)); })()";
        a_called_function_changes(keeps, "early", "early.reverse()", "c,b,a,");
    }
}

/// Real 11ty 3.1.8: corpus probe `r1618-method`.
#[test]
fn a_called_function_that_sorts_a_list_of_items_with_methods_needs_the_check() {
    if has_node() {
        let keeps = "['a', 'b', 'c'].map((t) => ({ up() {}, t }))";
        a_called_function_changes(keeps, "early", "early.reverse()", "c,b,a,");
    }
}

/// More than is read of a list: the part that is read has the change. Real 11ty 3.1.8: corpus probe
/// `r1618-big`.
#[test]
fn a_called_function_that_sorts_a_long_list_needs_the_check() {
    if has_node() {
        let keeps =
            "Array.from({ length: 700 }, (_, i) => ({ t: i < 3 ? 'abc'[i] : '', x: i, y: i }))";
        let change = "early.unshift(early.splice(2, 1)[0])";
        a_called_function_changes(keeps, "early", change, "c,a,b,");
    }
}

/// Nothing but what the `Map` holds tells the item apart before the change and after it.
#[test]
fn a_called_function_that_sets_a_key_of_a_map_in_a_list_needs_the_check() {
    if has_node() {
        a_called_function_changes(
            "[{ m: new Map([['t', 'a']]), get t() { return this.m.get('t'); } }]",
            "early",
            "early[0].m.set('t', 'z')",
            "z,",
        );
    }
}

/// The list is kept, and the object around it is new each time. Real 11ty 3.1.8: corpus probe
/// `r1618-inobj`.
#[test]
fn a_called_function_that_sorts_a_list_given_in_an_object_needs_the_check() {
    if has_node() {
        let keeps = "[{ t: 'a' }, { t: 'b' }, { t: 'c' }]";
        a_called_function_changes(keeps, "({ list: early })", "early.reverse()", "c,b,a,");
    }
}

/// A frozen list keeps its order, but its items may change. Real 11ty 3.1.8: corpus probe
/// `r1618-frozen`.
#[test]
fn a_called_function_that_changes_an_item_of_a_frozen_list_needs_the_check() {
    if has_node() {
        let keeps = "Object.freeze([{ t: 'a' }, { t: 'b' }, { t: 'c' }])";
        a_called_function_changes(keeps, "early", "early[0].t = 'z'", "z,b,c,");
    }
}

/// A function that may keep something is given each page's title, and gives a list: a new title is a
/// new call, which says nothing of a list it gave before (#1567).
#[test]
fn an_edit_of_a_title_given_to_a_function_that_gives_a_list_skips_the_check() {
    if !has_node() {
        return;
    }
    let config = "let calls = 0;
module.exports = (c) => {
  c.addFilter('words', (s) => { calls++; return s.split(' '); });
  return { dir: { input: 'src' }, markdownTemplateEngine: 'njk' };
};
";
    let page = |title: &str, body: &str| {
        format!(
            "---\ntitle: {title}\n---\n{body} {{% for w in title | words %}}{{{{ w }}}};{{% endfor %}}\n"
        )
    };
    let pages = [page("one here", "x"), page("two here", "x")];
    let s = keeps_a_list(&[&pages[0], &pages[1]]);
    s.write("proj/eleventy.config.js", config);
    assert!(!s.skips(&[]));
    assert!(s.skips(&[]));
    for (edited, want) in [
        (page("two there", "x"), "x two;there;"),
        (page("two there", "y"), "y two;there;"),
    ] {
        s.write("proj/src/q01.md", &edited);
        let text = shows_pages(&s, &["x one;here;", want]);
        assert!(text.contains(SKIPPED), "no kept list changes:\n{text}");
    }
}

/// A call of a function that only reads its arguments is answered on a shorter way, but not each
/// time: the first call of a build isn't. The record has the function either way, so it isn't new to
/// the build after an edit (#1584).
#[test]
fn an_edit_that_calls_a_proven_filter_the_long_way_skips_the_check() {
    if !has_node() {
        return;
    }
    let config = "const early = ['a'];
module.exports = (c) => {
  c.addFilter('early', () => early);
  c.addFilter('month', (s) => { const [y, m] = s.split('-'); return `${m} of ${y}`; });
  return { dir: { input: 'src' }, markdownTemplateEngine: 'njk' };
};
";
    let kept = "{% for p in [1] | early %}{{ p }}{% endfor %}";
    let month = "{{ '2024-3' | month }}";
    let s = keeps_a_list(&[&format!("{kept} {month}\n")]);
    s.write("proj/eleventy.config.js", config);
    assert!(!s.skips(&[]));
    s.write("proj/src/q00.md", &format!("{month} {kept}\n"));
    let text = shows_pages(&s, &["3 of 2024 a"]);
    assert!(text.contains(SKIPPED), "nothing new is called:\n{text}");
}

/// Where an edit does need the check for a function that is new to it, the build starts again at that
/// call: it doesn't render the pages to the end first, to render them all once more (#1584).
#[test]
fn a_build_that_needs_the_check_for_a_new_call_starts_again_at_once() {
    if !has_node() {
        return;
    }
    let config = "const early = ['a', 'b'];
module.exports = (c) => {
  c.addFilter('early', () => early);
  c.addShortcode('flip', () => { early.reverse(); return 'flipped'; });
  return { dir: { input: 'src' }, markdownTemplateEngine: 'njk' };
};
";
    let kept = "{% for p in [1] | early %}{{ p }}{% endfor %}";
    let s = keeps_a_list(&[&format!("{kept}\n")]);
    s.write("proj/eleventy.config.js", config);
    assert!(!s.skips(&[]));
    s.write("proj/src/q00.md", &format!("{{% flip %}} {kept} {kept}\n"));
    let (ok, text) = s.run(s.command(&["build"]).env("BRRRTY_JS_TRACE", "1"));
    assert!(ok, "{text}");
    let (before, _) = text
        .split_once(
            "made again with the order check: the function (eleventy.config.js:4:26) is called",
        )
        .unwrap_or_else(|| panic!("it names the function:\n{text}"));
    let ended = "the pages' calls ended";
    assert!(!before.contains(ended), "it stops at the call:\n{text}");
    let page = fs::read_to_string(s.dir.path().join("proj/_site/q00/index.html")).unwrap();
    assert_eq!(page.trim(), "<p>flipped ba ba</p>");
}

/// The build may learn that it has to start again while a call still waits in Node, from a request
/// that isn't a call of its own: here the one that asks whether `up` is pure, which `q01` comes to
/// after a long loop. The waiting call, which then finds Node gone, doesn't turn the restart into a
/// crash.
#[test]
fn a_restart_learned_while_another_call_waits_is_no_crash() {
    if !has_node() {
        return;
    }
    let config = "const memo = { n: 0 };
module.exports = (c) => {
  c.addShortcode('slow', async () => { await new Promise((r) => setTimeout(r, 3000)); memo.n++; return 'slow'; });
  c.addFilter('up', (s) => s.toUpperCase());
  return { dir: { input: 'src' }, markdownTemplateEngine: 'njk' };
};
";
    let late = "{% for i in range(0, 200000) %}{% endfor %}{{ 'a' | up }}\n";
    let s = keeps_a_list(&["plain\n", late]);
    s.write("proj/eleventy.config.js", config);
    assert!(!s.skips(&[]));
    s.write("proj/src/q00.md", "{% slow %}\n");
    checks_and_shows(&s, &["slow", "A"]);
}

/// One page is given a kept list by a filter, another page sorts the list, and only then does the
/// first page's next filter take it: it is put back in the order the page left it in. Loops that are
/// given it after that show that order too, and 11ty's show the sorted one.
#[test]
fn a_kept_list_sorted_between_two_filters_of_another_page_needs_the_check() {
    if !has_node() {
        return;
    }
    // In 11ty's order nothing here waits. Side by side, the sort comes while the macro runs, and the
    // loops after `titles`.
    let config = "const memo = {};
const until = async (there) => { for (let i = 0; i < 400 && !there(); i++) await new Promise((r) => setTimeout(r, 5)); };
module.exports = (c) => {
  c.addFilter('tagged', (l, k) => (memo[k] ??= l.filter((p) => p.data.rank > 0)));
  c.addFilter('titles', (l) => { memo.shown = true; return l.map((p) => p.data.title).join(); });
  c.addFilter('later', async (x) => { await until(() => memo.shown); return x; });
  c.addShortcode('sortKept', async () => { await until(() => memo.x); memo.x.sort((a, b) => b.data.rank - a.data.rank); return 'sorted'; });
  return { dir: { input: 'src' }, markdownTemplateEngine: 'njk' };
};
";
    let chain = "{% macro busy() %}{% for i in range(0, 20) %}{% for j in range(0, 1000) %}{% endfor %}{% endfor %}{% endmacro %}{{ collections.post | tagged('x') | titles(busy() | length) }}\n";
    let after = format!("{{{{ '' | later }}}}{LOOP}");
    let s = keeps_a_list(&[chain, &after, &after, &after]);
    s.write("proj/eleventy.config.js", config);
    assert!(!s.skips(&[]));
    assert!(s.skips(&[]), "a kept list that never changes needs none");
    s.write("proj/src/q02.md", "{% sortKept %}\n");
    checks_and_shows(
        &s,
        &[BY_TITLE, "one,three,two,", "sorted", "two,one,three,"],
    );
}

/// A site whose data file `src/_data/d.js` has `code`, with the folder `tools` for what it writes.
/// `at()` is another text in every build.
fn with_index(code: &str) -> Site {
    let s = Site::new(&[
        SITE[0],
        (
            "proj/.eleventy.js",
            "module.exports = (c) => { c.addFilter('up', (s) => s.toUpperCase()); return { dir: { input: 'src' } }; };\n",
        ),
        ("proj/tools/keep.txt", ""),
        ("proj/src/a.njk", "{{ 'a' | up }}\n"),
        ("proj/src/post.md", "{{ 'post' | up }}\n"),
    ]);
    data_file(&s, code);
    s
}

fn data_file(s: &Site, code: &str) {
    s.write(
        "proj/src/_data/d.js",
        &format!(
            "'use strict';\nconst fs = require('fs');\nconst index = __dirname + '/../../tools/index.json';\nconst at = () => JSON.stringify({{ at: process.hrtime.bigint().toString() }});\n{code}\n"
        ),
    );
}

const WRITES: &str = "fs.writeFileSync(index, at());\nmodule.exports = { a: 1 };";

/// Whether each of `n` builds skipped the check.
fn builds(s: &Site, n: usize) -> Vec<bool> {
    (0..n)
        .map(|_| {
            settle();
            s.skips(&[])
        })
        .collect()
}

/// An index that a data file writes in every build before anything reads it follows from the site's
/// files (#1316), so it ends no record, however often the build after skips the check.
#[test]
fn an_index_a_data_file_writes_ends_nothing() {
    if !has_node() {
        return;
    }
    if node_version::older_than(
        22,
        15,
        "without module load hooks more is taken to have read the index, so the check runs again",
    ) {
        return;
    }
    for code in [
        WRITES,
        "module.exports = async () => { await fs.promises.writeFile(index, at()); return fs.readFileSync(index, 'utf8').length; };",
        "module.exports = () => new Promise((ok) => fs.writeFile(index, at(), () => ok(1)));",
        "try { require('child_process').execSync('git rev-parse --short HEAD', { stdio: 'pipe' }); } catch {}\nfs.writeFileSync(index, at());\nmodule.exports = 1;",
    ] {
        let s = with_index(code);
        let got = builds(&s, 4);
        assert!(!got[0], "{code}");
        assert_eq!(got[2..], [true, true], "{code}");
        s.write("proj/src/post.md", "edited {{ 'post' | up }}\n");
        assert!(s.skips(&[]), "after an edit: {code}");
        // Something else wrote it.
        s.write("proj/tools/index.json", "{}");
        assert!(!s.skips(&[]), "an edit of the index: {code}");
        assert_eq!(builds(&s, 2), [true, true], "{code}");
    }
}

/// The data file is code: a change to it ends the record, though the index doesn't.
#[test]
fn a_change_to_the_data_file_that_writes_an_index_runs_the_check() {
    if !has_node() {
        return;
    }
    let s = with_index(WRITES);
    assert!(builds(&s, 3)[2]);
    data_file(&s, &WRITES.replace("a: 1", "a: 2"));
    assert!(!s.skips(&[]));
    assert_eq!(builds(&s, 1), [true]);
}

/// What the site reads before it writes it is an input: the last build's index may say what this
/// one does. So is one that something Brrrty can't follow may have read, or that a page includes.
#[test]
fn an_index_that_may_be_read_first_runs_the_check() {
    if !has_node() {
        return;
    }
    let first = |read: &str| format!("{read}\n{WRITES}");
    for code in [
        first("if (fs.existsSync(index)) fs.readFileSync(index);"),
        first("fs.closeSync(fs.openSync(index, 'a'));"),
        first(
            "fs.copyFileSync(__dirname + '/../../tools/keep.txt', index); fs.copyFileSync(index, index + '.old');",
        ),
        first("require('child_process').execSync('cat tools/index.json || true');"),
        "fs.appendFileSync(index, at());\nmodule.exports = 1;".to_string(),
        "fs.writeFileSync(index, at(), { flag: 'a' });\nmodule.exports = 1;".to_string(),
    ] {
        let s = with_index(&code);
        assert_eq!(builds(&s, 4), [false; 4], "{code}");
    }
    let s = with_index(WRITES);
    s.write(
        "proj/src/a.njk",
        "{{ 'a' | up }}{% include 'tools/index.json' %}\n",
    );
    assert_eq!(builds(&s, 4), [false; 4], "a page includes it");
}

/// A link to the index is the index.
#[cfg(unix)]
#[test]
fn an_index_read_first_through_a_link_runs_the_check() {
    if !has_node() {
        return;
    }
    let s = with_index(&format!(
        "const other = __dirname + '/../../node_modules/tools/index.json';\nif (fs.existsSync(other)) fs.readFileSync(other);\n{WRITES}"
    ));
    fs::create_dir_all(s.dir.path().join("proj/node_modules")).unwrap();
    std::os::unix::fs::symlink("../tools", s.dir.path().join("proj/node_modules/tools")).unwrap();
    assert_eq!(builds(&s, 4), [false; 4]);
}

/// A build that skips the check and doesn't write the index any more reads what the last one left,
/// which no check saw.
#[test]
fn a_build_that_stops_writing_the_index_ends_the_record() {
    if !has_node() {
        return;
    }
    if node_version::older_than(
        22,
        15,
        "without module load hooks a file a data file reads counts as code, so the change that stops the write runs the check",
    ) {
        return;
    }
    let s = with_index(
        "const on = fs.readFileSync(__dirname + '/on.json', 'utf8').includes('true');\nif (on) fs.writeFileSync(index, at());\nmodule.exports = 1;",
    );
    s.write("proj/src/_data/on.json", "true");
    assert!(builds(&s, 3)[2]);
    s.write("proj/src/_data/on.json", "false");
    s.skips(&[]);
    assert_eq!(builds(&s, 1), [false]);
}

/// A data file that takes some milliseconds to look through for a change, with functions that wait
/// as long.
const BIG_DATA: &str = "const rows = [];\nfor (let i = 0; i < 8000; i++) rows.push({ a: i, b: 'x' + i, c: [i, i + 1], d: { e: i } });\nconst wait = () => Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 5);\nmodule.exports = { rows, f(i) { wait(); return i + 1; }, add() { rows.push(1); return ''; }, count() { return rows.length; }, take() { rows.pop(); return ''; } };\n";

const BIG_SITE: &[(&str, &str)] = &[
    (
        "proj/brrrty.config.rhai",
        "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
    ),
    (
        "proj/eleventy.config.js",
        "module.exports = () => ({ dir: { input: 'src' }, markdownTemplateEngine: 'njk' });\n",
    ),
    ("proj/package.json", "{ \"name\": \"site\" }\n"),
    ("proj/src/_data/d.js", BIG_DATA),
    (
        "proj/src/index.md",
        "{% for i in range(0, 500) %}{{ d.f(i) }}{% endfor %}\n",
    ),
];

/// Build a site that has its data looked through for changes, not frozen: whether it passed, and
/// what it printed.
fn walked_build(s: &Site) -> (bool, String) {
    s.run(
        s.command(&["build"])
            .env("BRRRTY_JS_EXPORTS", "walk")
            .env("BRRRTY_JS_TRACE", "1"),
    )
}

/// How often the data was looked through, from the trace of the last Node that said so.
fn walks(out: &str) -> u64 {
    let (_, rest) = out
        .rsplit_once("the data files' values were walked ")
        .unwrap_or_else(|| panic!("no walk count in the trace:\n{out}"));
    rest.split(' ').next().unwrap().parse().unwrap()
}

/// The check passed with the same code, and it looked through the data files' values for a change
/// after many calls. The builds after an edit do so less often: on sites with large data files it
/// was a tenth of their time (#1766).
#[test]
fn a_build_after_an_edit_looks_for_changed_data_less_often() {
    if !has_node() {
        return;
    }
    let s = Site::new(BIG_SITE);
    let (ok, first) = walked_build(&s);
    assert!(ok && !first.contains(SKIPPED), "{first}");
    s.write(
        "proj/src/index.md",
        "edited {% for i in range(0, 500) %}{{ d.f(i) }}{% endfor %}\n",
    );
    let (ok, edit) = walked_build(&s);
    assert!(ok && edit.contains(SKIPPED), "{edit}");
    let (first, edit) = (walks(&first), walks(&edit));
    assert!(
        edit > 0 && edit * 2 <= first,
        "walked {edit} times after the edit, {first} times before"
    );
}

/// Less often, but after the first call of each function all the same, however late it comes: `add`'s
/// change is found though the next call takes it back.
#[test]
fn a_build_after_an_edit_finds_a_change_that_is_taken_back() {
    if !has_node() {
        return;
    }
    let s = Site::new(BIG_SITE);
    let (ok, first) = walked_build(&s);
    assert!(ok && !first.contains(SKIPPED), "{first}");
    s.write(
        "proj/src/index.md",
        "{% for i in range(0, 500) %}{{ d.f(i) }}{% endfor %}{{ d.add() }}[{{ d.count() }}]{{ d.take() }}\n",
    );
    let (ok, edit) = walked_build(&s);
    // It ran again with the check.
    assert!(!ok && !edit.contains(SKIPPED), "{edit}");
    assert!(
        edit.contains("changes the data src/_data/d.js gives"),
        "{edit}"
    );
}

/// A change that stays, by a later call, is found when the pages are done.
#[test]
fn a_build_after_an_edit_finds_a_change_that_stays() {
    if !has_node() {
        return;
    }
    let data = BIG_DATA.replace(
        "wait(); return",
        "wait(); if (i === 1000) rows.push(1); return",
    );
    let files: Vec<(&str, &str)> = (BIG_SITE.iter().copied())
        .map(|(rel, body)| (rel, if rel.ends_with("d.js") { &*data } else { body }))
        .collect();
    let s = Site::new(&files);
    let (ok, first) = walked_build(&s);
    assert!(ok && !first.contains(SKIPPED), "{first}");
    s.write(
        "proj/src/index.md",
        "{% for i in range(0, 500) %}{{ d.f(i) }}{% endfor %}{{ d.f(1000) }}\n",
    );
    let (ok, edit) = walked_build(&s);
    // It ran again with the check.
    assert!(!ok && !edit.contains(SKIPPED), "{edit}");
    assert!(
        edit.contains("changes the data src/_data/d.js gives"),
        "{edit}"
    );
}
