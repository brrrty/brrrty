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
    let mut all = vec![("XDG_CACHE_HOME", cache)];
    all.extend(env);
    build_env(dir, &all)
}

/// Build the site with only `env` saying where the user's cache folder is.
fn build_env(dir: &Path, env: &[(&str, &Path)]) -> String {
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(dir)
        .arg("build")
        .env_remove("XDG_CACHE_HOME")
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

/// The worker's own source is most of a small site's JavaScript, so it is kept like the config is.
#[test]
fn the_workers_own_compiled_code_is_kept_for_the_next_build() {
    if !has_node() {
        return;
    }
    let (t, cache) = (site(), tempfile::tempdir().unwrap());
    let from_cache = || {
        let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
            .current_dir(t.path())
            .args(["build", "--no-order-check"])
            .env("XDG_CACHE_HOME", cache.path())
            .env("NODE_DEBUG_NATIVE", "COMPILE_CACHE")
            .env_remove("NODE_COMPILE_CACHE")
            .env_remove("NODE_DISABLE_COMPILE_CACHE")
            .env_remove("BRRRTY_NODE")
            .output()
            .expect("run brrrty");
        let err = String::from_utf8_lossy(&o.stderr).into_owned();
        assert!(o.status.success(), "{err}");
        assert!(err.contains("[compile cache]"), "{err}");
        err.lines()
            .any(|l| l.contains("brrrty-worker-source.mjs") && l.contains("was accepted"))
    };
    assert!(!from_cache(), "the first build has nothing to read");
    assert!(from_cache(), "the second build compiled it again");
}

/// The order check loads the config in two more Nodes: they get what the build's own compiled,
/// also in the first build, which finds nothing kept (#1322).
#[test]
fn the_order_check_reuses_what_the_build_compiled() {
    if !has_node() {
        return;
    }
    let (t, cache) = (site(), tempfile::tempdir().unwrap());
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .args(["build", "--order-check"])
        .env("XDG_CACHE_HOME", cache.path())
        .env("NODE_DEBUG_NATIVE", "COMPILE_CACHE")
        .env_remove("NODE_COMPILE_CACHE")
        .env_remove("NODE_DISABLE_COMPILE_CACHE")
        .env_remove("BRRRTY_NODE")
        .output()
        .expect("run brrrty");
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(o.status.success(), "{err}");
    for file in ["eleventy.config.js", "lib.js"] {
        let reused = err
            .lines()
            .filter(|l| l.contains("reading cache") && l.contains(file) && l.contains("success"))
            .count();
        assert_eq!(reused, 2, "{file}\n{err}");
    }
}

/// The files in the user's `cache` folder that aren't Brrrty's own notes: the order check's record
/// and the output folders.
fn compiled(cache: &Path) -> usize {
    let notes = ["order-check", "output-folders"].map(|n| cache.join("brrrty").join(n));
    let notes = notes.iter().filter(|n| n.exists()).map(|n| files(n));
    files(cache) - notes.sum::<usize>()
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
    assert_eq!(compiled(cache.path()), 0);
    build(
        t.path(),
        cache.path(),
        &[("NODE_COMPILE_CACHE", own.path())],
    );
    assert_eq!(compiled(cache.path()), 0);
    assert!(files(own.path()) > 0);
}

/// Every path under `dir` but the output folder's, sorted.
fn paths(dir: &Path) -> Vec<std::path::PathBuf> {
    let mut all = Vec::new();
    for e in fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.ends_with("_site") {
            continue;
        }
        if p.is_dir() && !p.is_symlink() {
            all.extend(paths(&p));
        }
        all.push(p);
    }
    all.sort();
    all
}

/// A build with `env` writes nothing in the project but its output: `serve` would take
/// Brrrty's own cache for an edit, and build again without end.
fn assert_nothing_kept_in(dir: &Path, env: &[(&str, &Path)]) {
    let before = paths(dir);
    assert_eq!(build_env(dir, env), "A[]\n");
    assert_eq!(paths(dir), before, "with {env:?}");
}

#[test]
fn a_cache_folder_inside_the_project_is_not_used() {
    if !has_node() {
        return;
    }
    let t = site();
    let inside = t.path().join("kept");
    assert_nothing_kept_in(t.path(), &[("XDG_CACHE_HOME", &inside)]);
    assert_nothing_kept_in(t.path(), &[("XDG_CACHE_HOME", t.path())]);
    // Also when the folder is there already.
    fs::create_dir(&inside).unwrap();
    assert_nothing_kept_in(t.path(), &[("XDG_CACHE_HOME", &inside)]);
}

/// Vercel and Cloudflare Pages keep only folders of the project between builds, `.cache` for an
/// 11ty site (#1663).
#[test]
fn a_cache_folder_in_the_projects_dot_cache_is_used() {
    if !has_node() {
        return;
    }
    let t = site();
    let cache = t.path().join(".cache");
    for _ in 0..2 {
        assert_eq!(build(t.path(), &cache, &[]), "A[]\n");
    }
    assert!(files(&cache.join("brrrty/order-check")) > 0);
}

#[cfg(unix)]
#[test]
fn a_home_folder_that_is_the_project_gets_no_cache() {
    if !has_node() {
        return;
    }
    let t = site();
    assert_nothing_kept_in(t.path(), &[("HOME", t.path())]);
}

#[cfg(unix)]
#[test]
fn a_link_into_the_project_is_followed_before_the_cache_folder_is_used() {
    use std::os::unix::fs::symlink;
    if !has_node() {
        return;
    }
    let (t, outside) = (site(), tempfile::tempdir().unwrap());
    // The cache folder is a link to the project, and Brrrty's folder in it is one.
    let link = outside.path().join("link");
    symlink(t.path(), &link).unwrap();
    assert_nothing_kept_in(t.path(), &[("XDG_CACHE_HOME", &link)]);
    assert_nothing_kept_in(t.path(), &[("XDG_CACHE_HOME", &link.join("new/deeper"))]);
    let cache = outside.path().join("cache");
    fs::create_dir(&cache).unwrap();
    symlink(t.path(), cache.join("brrrty")).unwrap();
    assert_nothing_kept_in(t.path(), &[("XDG_CACHE_HOME", &cache)]);
    // The project reached through a link is the same project.
    let env = [("XDG_CACHE_HOME", t.path().join("kept"))];
    let before = paths(t.path());
    build_env(&link, &env.each_ref().map(|(k, v)| (*k, v.as_path())));
    assert_eq!(paths(t.path()), before);
}

#[test]
fn a_cache_folder_beside_the_project_is_used() {
    if !has_node() {
        return;
    }
    // Its name starts with the project's, or with two dots.
    let outer = tempfile::tempdir().unwrap();
    let project = outer.path().join("site");
    fs::rename(site().keep(), &project).unwrap();
    for name in ["site-cache", "..cache"] {
        let cache = outer.path().join(name);
        build(&project, &cache, &[]);
        assert!(files(&cache) > 0, "nothing kept in {name}");
    }
}

/// Start `serve` in `project` and fail if it builds again with nothing edited.
fn serves_without_rebuilding(project: &Path, input: &str, cache: &Path) {
    use std::io::{BufRead, BufReader};
    use std::process::Stdio;
    use std::time::{Duration, Instant};
    let mut child = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(project)
        .args(["serve", "--input", input, "--port", "0"])
        .env("XDG_CACHE_HOME", cache)
        .env_remove("NODE_COMPILE_CACHE")
        .env_remove("NODE_DISABLE_COMPILE_CACHE")
        .env_remove("BRRRTY_NODE")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let (tx, lines) = std::sync::mpsc::channel();
    let out = child.stdout.take().unwrap();
    std::thread::spawn(move || {
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            let _ = tx.send(line);
        }
    });
    let mut seen = Vec::new();
    let mut until = Instant::now() + Duration::from_secs(30);
    while let Ok(line) = lines.recv_timeout(until.saturating_duration_since(Instant::now())) {
        if line.starts_with("Watching") && !seen.contains(&line) {
            // Long enough for several builds of this site.
            until = Instant::now() + Duration::from_secs(4);
        }
        seen.push(line);
    }
    let _ = child.kill();
    let _ = child.wait();
    assert!(files(cache) > 0, "nothing kept: the test shows nothing");
    assert!(seen.iter().any(|l| l.starts_with("Watching")), "{seen:?}");
    assert!(
        !seen.iter().any(|l| l.starts_with("File changed")),
        "{seen:?}"
    );
}

/// The input folder may be outside the project folder, and is only known once the config has
/// loaded, so a cache folder can still be inside it: `serve` must not take what Node writes
/// there for an edit.
#[test]
fn serve_does_not_rebuild_for_the_cache_in_an_input_folder_beside_the_project() {
    if !has_node() {
        return;
    }
    let (t, outer) = (site(), tempfile::tempdir().unwrap());
    let project = outer.path().join("site");
    fs::rename(t.keep(), &project).unwrap();
    let content = outer.path().join("content");
    let cache = content.join(".cache");
    fs::create_dir_all(cache.join("brrrty")).unwrap();
    fs::rename(project.join("index.njk"), content.join("index.njk")).unwrap();
    serves_without_rebuilding(&project, "../content", &cache);
}

/// The input is the project, and the cache is in its `.cache` (#1663): `serve` must not take what
/// it writes there for an edit.
#[test]
fn serve_does_not_rebuild_for_the_cache_in_the_projects_dot_cache() {
    if !has_node() {
        return;
    }
    let t = site();
    let cache = t.path().join(".cache");
    serves_without_rebuilding(t.path(), ".", &cache);
}

/// An unchanged site is built again from the cache, so it adds nothing to it: Node keeps an ES
/// module by its URL, and nothing removes what a URL that is new every time leaves there.
#[test]
fn building_an_unchanged_es_module_site_again_adds_nothing_to_the_cache() {
    if !has_node() {
        return;
    }
    let (t, cache) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    fs::create_dir_all(t.path().join("_includes")).unwrap();
    fs::create_dir_all(t.path().join("_data")).unwrap();
    for (rel, body) in [
        ("package.json", "{\"type\":\"module\"}"),
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        ("eleventy.config.js", "export default (c) => {};\n"),
        ("_data/d.js", "export default () => ({ a: 1 });\n"),
        (
            "_includes/l.11ty.js",
            "export default class { render(d) { return `[${d.content}]`; } }\n",
        ),
        (
            "index.11ty.js",
            "export default class { data() { return { layout: 'l.11ty.js' }; } render(d) { return `one${d.d.a}`; } }\n",
        ),
        (
            "two.11ty.js",
            "export const data = { layout: 'l.11ty.js' };\nexport const render = () => 'two';\n",
        ),
    ] {
        fs::write(t.path().join(rel), body).unwrap();
    }
    assert_eq!(build(t.path(), cache.path(), &[]), "[one1]");
    let kept = paths(cache.path());
    assert!(!kept.is_empty(), "nothing kept: the test shows nothing");
    for _ in 0..2 {
        assert_eq!(build(t.path(), cache.path(), &[]), "[one1]");
        assert_eq!(paths(cache.path()), kept);
    }
}

/// The site's own code may import a file under a new URL each time (`./lib.js?t=<now>`), and
/// other sites share the folder: past a limit it is emptied, so it never grows without end.
#[test]
fn a_cache_that_has_grown_too_large_is_emptied() {
    if !has_node() {
        return;
    }
    let (t, cache) = (site(), tempfile::tempdir().unwrap());
    build(t.path(), cache.path(), &[]);
    let kept = cache.path().join("brrrty/node-compile-cache");
    let of_node = fs::read_dir(&kept).unwrap().next().unwrap().unwrap().path();
    let few = files(&kept);
    let fill = |n: usize| {
        for i in 0..n {
            fs::write(of_node.join(format!("old{i}")), "").unwrap();
        }
    };
    // Under the limit it is left as it is.
    fill(1_000);
    build(t.path(), cache.path(), &[]);
    assert_eq!(files(&kept), few + 1_000);
    fill(20_001);
    build(t.path(), cache.path(), &[]);
    // The replay check's worker may have read a file just before it went, and then doesn't
    // write it again: the next build does.
    assert!(files(&kept) <= few, "{} files left", files(&kept));
    build(t.path(), cache.path(), &[]);
    assert_eq!(files(&kept), few);
}
