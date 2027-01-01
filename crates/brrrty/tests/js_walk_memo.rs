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

/// `node:inspector/promises` rules out freezing.
const CONFIG: &str = r#"const inspector = require("node:inspector/promises");
module.exports = (c) => {
  c.addFilter("shout", (s) => s.toUpperCase());
};
"#;

/// Looking ahead doesn't see this `node:vm`, so the build freezes and is sent back.
const UNSEEN_VM: &str = "require(['node:vm'][0]).runInThisContext('1');
module.exports = (c) => { c.addFilter('shout', (s) => s.toUpperCase()); };
";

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

/// Build the site as if it were a large one; whether the worker looked ahead of the config.
fn looks_ahead(dir: &Path, cache: &Path, env: &[(&str, &str)]) -> bool {
    let mut all = vec![("BRRRTY_JS_EXPORTS", "freeze")];
    all.extend(env);
    looks_ahead_as_is(dir, cache, &all)
}

/// Build the site; whether the worker looked ahead of the config.
fn looks_ahead_as_is(dir: &Path, cache: &Path, env: &[(&str, &str)]) -> bool {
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
    for build in 2..=9 {
        assert!(!looks(), "build {build}");
    }
    // Now and then it looks again, then walks for twice as long.
    assert!(looks(), "build 10");
    for build in 11..=26 {
        assert!(!looks(), "build {build}");
    }
    assert!(looks(), "build 27");
}

/// The build after an edit mustn't be the one that finds out again what the first was sent back
/// for (#1765).
#[test]
fn the_builds_after_one_that_was_sent_back_arent() {
    if !has_node() {
        return;
    }
    let (t, cache) = (site(), tempfile::tempdir().unwrap());
    fs::write(t.path().join("eleventy.config.js"), UNSEEN_VM).unwrap();
    let looks = || looks_ahead(t.path(), cache.path(), &[]);
    assert!(looks(), "the first build");
    for build in 2..=8 {
        fs::write(t.path().join("note.md"), format!("edit {build}\n")).unwrap();
        assert!(!looks(), "build {build}");
    }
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

/// A build writes only its output in the project, but for a cache folder set to be in its `.cache`.
#[test]
fn nothing_is_kept_in_the_project() {
    if !has_node() {
        return;
    }
    let t = site();
    let inside = t.path().join("kept");
    assert!(looks_ahead(t.path(), &inside, &[]));
    assert!(!inside.exists());
}

/// A build that is sent back runs again walking whatever the cache folder holds: here an entry
/// that says to look again, in a folder that can no longer be written.
#[cfg(unix)]
#[test]
fn a_build_sent_back_walks_with_a_cache_folder_it_cant_write() {
    use std::os::unix::fs::PermissionsExt;
    if !has_node() {
        return;
    }
    let (t, cache) = (site(), tempfile::tempdir().unwrap());
    // Looking ahead doesn't see this `node:vm`, so the build freezes and is sent back.
    for (rel, body) in [
        (
            "helper.js",
            "const made = {};\nmodule.exports = (s) => (made[s] ||= s.toUpperCase());\n",
        ),
        (
            "eleventy.config.js",
            "const shout = require('./helper.js');\n\
             require(['node:vm'][0]).runInThisContext('1');\n\
             module.exports = (c) => { c.addFilter('shout', shout); };\n",
        ),
    ] {
        fs::write(t.path().join(rel), body).unwrap();
    }
    assert!(looks_ahead(t.path(), cache.path(), &[]));
    let folder = cache.path().join("brrrty/walk-memo");
    let kept = || {
        let files: Vec<_> = fs::read_dir(&folder).unwrap().collect();
        assert_eq!(files.len(), 1);
        fs::read_to_string(files[0].as_ref().unwrap().path()).unwrap()
    };
    // As after the builds that walk: none is left.
    let file = fs::read_dir(&folder).unwrap().next().unwrap().unwrap();
    let text = kept();
    let mut lines: Vec<_> = text.split('\n').collect();
    assert_eq!(lines[1], "7", "walks left: {text}");
    lines[1] = "0";
    fs::write(file.path(), lines.join("\n")).unwrap();
    let before = kept();
    let mode = |m| fs::set_permissions(&folder, fs::Permissions::from_mode(m)).unwrap();
    mode(0o555);
    // Root writes anyway, and then there is nothing to test.
    let writable = tempfile::NamedTempFile::new_in(&folder).is_ok();
    let built = std::panic::catch_unwind(|| {
        // Each is sent back again, as nothing can be kept of the one before.
        for _ in 0..2 {
            assert!(looks_ahead(t.path(), cache.path(), &[]));
        }
    });
    mode(0o755);
    if let Err(e) = built {
        std::panic::resume_unwind(e);
    }
    assert!(writable || kept() == before);
}

/// Finding out whether the values can be frozen takes longer than a small site's whole build, and
/// going through them after each call next to nothing.
#[test]
fn a_small_site_walks_without_looking_ahead() {
    if !has_node() {
        return;
    }
    let (t, cache) = (site(), tempfile::tempdir().unwrap());
    let looks = || looks_ahead_as_is(t.path(), cache.path(), &[]);
    for build in 1..=3 {
        assert!(!looks(), "build {build}");
    }
    // What is installed isn't the site's size.
    let package = t.path().join("node_modules/large");
    fs::create_dir_all(&package).unwrap();
    fs::write(package.join("data.json"), "1".repeat(3_000_000)).unwrap();
    assert!(!looks(), "with a large package installed");
}

#[test]
fn a_site_with_much_data_or_many_pages_looks_ahead() {
    if !has_node() {
        return;
    }
    let looks = |t: &Path| looks_ahead_as_is(t, tempfile::tempdir().unwrap().path(), &[]);
    let t = site();
    fs::create_dir(t.path().join("_data")).unwrap();
    let data = format!("[\"{}\"]", "a".repeat(3_000_000));
    fs::write(t.path().join("_data/large.json"), data).unwrap();
    assert!(looks(t.path()), "much data");
    let t = site();
    fs::create_dir(t.path().join("posts")).unwrap();
    for i in 0..400 {
        fs::write(t.path().join(format!("posts/{i}.md")), "a\n").unwrap();
    }
    assert!(looks(t.path()), "many pages");
}

/// Builds a small site and says whether each build counted it as small. Its 60 pages are written
/// to a folder that isn't `_site`, so with them the project has more than 100 files.
fn counted_as_small(dirs: &str, builds: &[&[&str]]) -> Vec<bool> {
    let (t, cache) = (site(), tempfile::tempdir().unwrap());
    fs::remove_file(t.path().join("index.njk")).unwrap();
    let config = CONFIG.replace("\n};\n", &format!("\n  return {{ dir: {dirs} }};\n}};\n"));
    fs::write(t.path().join("eleventy.config.js"), config).unwrap();
    fs::create_dir(t.path().join("src")).unwrap();
    for i in 0..60 {
        fs::write(t.path().join(format!("src/{i}.njk")), "{{ 'a' | shout }}\n").unwrap();
    }
    let build = |args: &&[&str]| {
        let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
            .current_dir(t.path())
            .args(["build", "--no-order-check"])
            .args(*args)
            .env("XDG_CACHE_HOME", cache.path())
            .env("BRRRTY_JS_TRACE", "1")
            .env_remove("BRRRTY_NODE")
            .env_remove("BRRRTY_JS_EXPORTS")
            .output()
            .expect("run brrrty");
        let err = String::from_utf8_lossy(&o.stderr);
        assert!(o.status.success(), "{err}");
        err.contains("the site is small")
    };
    builds.iter().map(build).collect()
}

/// What Brrrty wrote is no part of a site's size, whatever the output folder is called.
#[test]
fn a_small_site_stays_small_after_it_was_built() {
    if !has_node() {
        return;
    }
    let dist = "{ input: 'src', output: 'dist' }";
    assert_eq!(counted_as_small(dist, &[&[], &[], &[]]), [true; 3], "dist");
    let nested = "{ input: 'src', output: 'out/www' }";
    assert_eq!(counted_as_small(nested, &[&[], &[]]), [true; 2], "nested");
    let to = &["--output", "public"][..];
    assert_eq!(
        counted_as_small(dist, &[&[], to, &[], to]),
        [true; 4],
        "two output folders in turn"
    );
}
