//! JavaScript data files through the `brrrty` binary: on, off, without Node,
//! errors, values that can't cross, and stopping.

use std::fs;
use std::path::Path;
use std::process::{Command, Output};
use std::time::{Duration, Instant};

#[path = "support/node_version.rs"]
mod node_version;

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

fn site(files: &[(&str, &str)]) -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    for (rel, body) in files {
        let p = t.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }
    t
}

fn build(dir: &Path, args: &[&str], env: &[(&str, &str)]) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_brrrty"));
    cmd.current_dir(dir)
        .args(["build", "--input", "src"])
        .args(args)
        .env_remove("BRRRTY_NODE")
        .env("BRRRTY_JS_EXPORTS", "freeze");
    for (k, v) in env {
        cmd.env(k, v);
    }
    cmd.output().expect("run brrrty")
}

fn text(o: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

const ON: &str = "config.set_js_data(\"node\");\n";

#[test]
fn with_node_on_a_global_data_file_builds_its_pages() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/_data/site.js",
            "module.exports = async () => ({ title: \"Hi\" });",
        ),
        ("src/index.njk", "{{ site.title }}"),
    ]);
    let o = build(t.path(), &[], &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "Hi"
    );
}

#[test]
fn off_refuses_the_page_and_names_both_fixes() {
    let t = site(&[
        ("src/_data/site.js", "module.exports = { title: \"Hi\" };"),
        ("src/index.njk", "{{ site.title }}"),
    ]);
    let o = build(t.path(), &[], &[]);
    assert_eq!(o.status.code(), Some(1));
    let out = text(&o);
    assert!(out.contains("data-js-unsupported"), "{out}");
    assert!(out.contains("config.set_js_data(\"node\")"), "{out}");
    assert!(out.contains("site.rhai"), "{out}");
    // The flag turns it off for one run too.
    let t = site(&[
        ("brrrty.config.rhai", ON),
        ("src/_data/site.js", "module.exports = { title: \"Hi\" };"),
        ("src/index.njk", "{{ site.title }}"),
    ]);
    let o = build(t.path(), &["--js-data=off"], &[]);
    assert_eq!(o.status.code(), Some(1), "{}", text(&o));
    assert!(!t.path().join("_site/index.html").exists());
}

#[test]
fn on_without_node_says_so_and_refuses_only_the_pages_that_need_it() {
    let t = site(&[
        ("brrrty.config.rhai", ON),
        ("src/_data/site.js", "module.exports = { title: \"Hi\" };"),
        ("src/index.njk", "{{ site.title }}"),
        ("src/other.njk", "plain"),
    ]);
    let o = build(t.path(), &[], &[("BRRRTY_NODE", "/nonexistent/node")]);
    assert_eq!(o.status.code(), Some(1));
    let out = text(&o);
    assert!(out.contains("js-data-node-missing"), "{out}");
    assert!(out.contains("BRRRTY_NODE=/nonexistent/node"), "{out}");
    assert!(!t.path().join("_site/index.html").exists());
    assert_eq!(
        fs::read_to_string(t.path().join("_site/other/index.html")).unwrap(),
        "plain"
    );
}

#[test]
fn a_rhai_port_beside_the_file_still_wins() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        ("src/_data/site.js", "throw new Error(\"never run\");"),
        ("src/_data/site.rhai", "#{ title: \"from rhai\" }"),
        ("src/index.njk", "{{ site.title }}"),
    ]);
    let o = build(t.path(), &[], &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert!(
        text(&o).contains("site.rhai supplies this key"),
        "{}",
        text(&o)
    );
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "from rhai"
    );
}

#[test]
fn a_thrown_error_names_the_file_and_other_pages_build() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/_data/posts.js",
            "module.exports = () => { const x = undefined; return x.map((p) => p); };",
        ),
        ("src/index.njk", "{{ posts }}"),
        ("src/other.njk", "plain"),
    ]);
    let o = build(t.path(), &[], &[]);
    assert_eq!(o.status.code(), Some(1));
    let out = text(&o);
    assert!(out.contains("js-data-error"), "{out}");
    assert!(out.contains("src/_data/posts.js"), "{out}");
    assert!(out.contains("TypeError"), "{out}");
    assert!(!t.path().join("_site/index.html").exists());
    assert!(t.path().join("_site/other/index.html").exists());
}

#[test]
fn a_value_that_cannot_cross_refuses_the_pages_that_read_it() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/_data/stuff.js",
            "module.exports = { posts: [{ title: \"a\" }, { when: new Set() }] };",
        ),
        ("src/_data/fine.js", "module.exports = { ok: 1 };"),
        ("src/reads.njk", "{{ stuff.posts[1].when }}"),
        ("src/other.njk", "{{ fine.ok }}"),
        ("src/plain.njk", "{{ stuff.posts[0].title }}"),
    ]);
    let o = build(t.path(), &[], &[]);
    assert_eq!(o.status.code(), Some(1));
    let out = text(&o);
    assert!(out.contains("js-data-value"), "{out}");
    assert!(
        out.contains("data.posts[1].when (from src/_data/stuff.js) is a Set object"),
        "{out}"
    );
    assert!(!t.path().join("_site/reads/index.html").exists());
    assert_eq!(
        fs::read_to_string(t.path().join("_site/other/index.html")).unwrap(),
        "1"
    );
    // The page that reads only the plain part builds.
    assert_eq!(
        fs::read_to_string(t.path().join("_site/plain/index.html")).unwrap(),
        "a"
    );
}

#[test]
fn a_message_about_a_value_that_cannot_cross_refuses_it_instead_of_calling_it_null() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/_data/computed.js",
            "module.exports = { title: \"Hello\", set: new Set([1, 2]) };",
        ),
        (
            "src/c.njk",
            "---\npagination:\n  data: computed.set\n  size: 1\npermalink: \"set/{{ pagination.pageNumber }}/\"\n---\n{{ pagination.items | length }}\n",
        ),
    ]);
    let o = build(t.path(), &[], &[]);
    assert_eq!(o.status.code(), Some(1));
    let out = text(&o);
    assert!(out.contains("js-data-value"), "{out}");
    assert!(
        out.contains("data.set (from src/_data/computed.js) is a Set object"),
        "{out}"
    );
    assert!(!out.contains("found null"), "{out}");
}

#[test]
fn a_function_that_throws_on_what_was_read_from_a_refused_value_names_the_value() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/_data/c.js",
            "class I { constructor() { this.t = { year: 7 }; } } module.exports = { i: new I() };",
        ),
        (
            "src/_data/h.js",
            "module.exports = { t: (x) => x.year, s: (x) => 'got ' + x };",
        ),
        ("src/throws.njk", "{{ h.t(c.i.t) }}"),
        ("src/returns.njk", "{{ h.s(c.i.t) }}"),
        ("src/_includes/l.njk", "{{ h.t(c.i.t) }}{{ content }}"),
        ("src/layout.njk", "---\nlayout: l.njk\n---\nx"),
        (
            "src/link.njk",
            "---\npermalink: \"{{ h.t(c.i.t) }}/\"\n---\nx",
        ),
        // The whole data file is what can't cross.
        (
            "src/_data/top.js",
            "class I { constructor() { this.t = { year: 7 }; } } module.exports = new I();",
        ),
        ("src/top.njk", "{{ h.t(top.t) }}"),
        (
            "src/toplink.njk",
            "---\npermalink: \"{{ h.t(top.t) }}/\"\n---\nx",
        ),
    ]);
    let o = build(t.path(), &[], &[]);
    assert_eq!(o.status.code(), Some(1));
    let out = text(&o);
    assert!(!out.contains("js-data-function"), "{out}");
    assert!(!out.contains("TypeError"), "{out}");
    for (page, value) in [
        ("throws.njk", "data.i"),
        ("returns.njk", "data.i"),
        ("layout.njk", "data.i"),
        ("link.njk", "data.i"),
        ("top.njk", "`top`"),
        ("toplink.njk", "`top`"),
    ] {
        let line = out.lines().find(|l| l.contains(&format!("src/{page}:")));
        let line = line.unwrap_or_else(|| panic!("{page}: {out}"));
        assert!(line.contains(value), "{page}: {out}");
    }
    assert!(out.contains("js-data-value"), "{out}");
}

#[test]
fn a_page_that_prints_what_an_async_data_function_returns_writes_object_promise() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/_data/h.js",
            "module.exports = { f: async (n) => 'x' + n, late: (n) => new Promise((r) => setTimeout(() => r(n), 20)) };",
        ),
        ("src/index.njk", "<img src=\"{{ h.f(1) }}\">"),
        (
            "src/more.njk",
            "{% set p = h.f(2) %}{{ p }}|{{ h.late(3) | safe }}|{{ h['f'](4) }}",
        ),
    ]);
    let o = build(t.path(), &[], &[]);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    let read = |p: &str| std::fs::read_to_string(t.path().join("_site").join(p)).unwrap();
    assert_eq!(read("index.html"), "<img src=\"[object Promise]\">");
    assert_eq!(
        read("more/index.html"),
        "[object Promise]|[object Promise]|[object Promise]"
    );
}

#[test]
fn an_async_data_function_that_rejects_still_stops_the_build() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/_data/h.js",
            "module.exports = { now: async () => { throw new Error('no luck'); }, late: () => new Promise((_, no) => setTimeout(() => no(new Error('too late')), 20)) };",
        ),
        ("src/now.njk", "{{ h.now() }}"),
        ("src/later.njk", "{{ h.late() }}"),
    ]);
    let o = build(t.path(), &[], &[]);
    assert_eq!(o.status.code(), Some(1), "{}", text(&o));
    let out = text(&o);
    assert!(out.contains("threw Error: no luck"), "{out}");
    assert!(out.contains("threw Error: too late"), "{out}");
}

#[test]
fn any_other_use_of_what_an_async_data_function_returns_is_refused() {
    if !has_node() {
        return;
    }
    let pages = [
        ("test", "{% if h.f() %}y{% endif %}"),
        ("property", "{{ h.f().then }}"),
        ("filter", "{{ h.f() | upper }}"),
        ("length", "{{ h.f() | length }}"),
        ("loop", "{% for x in h.f() %}{{ x }}{% endfor %}"),
        ("compare", "{{ h.f() == h.f() }}"),
        ("argument", "{{ h.g(h.f()) }}"),
        ("thenable", "{{ h.then() }}"),
        ("own", "{{ h.own() }}"),
        ("safe", "{{ h.f() | safe | upper }}"),
        ("dump", "{{ [h.f()] | dump }}"),
        ("nested", "{{ h.g([h.f()]) }}"),
    ];
    let mut files = vec![
        ("brrrty.config.rhai".to_string(), ON),
        (
            "src/_data/h.js".to_string(),
            "module.exports = { f: async () => 'a', g: (x) => typeof x, then: () => ({ then: (r) => r(1) }), own: () => { const p = Promise.resolve(1); p.toString = () => 'mine'; return p; } };",
        ),
    ];
    for (name, page) in pages {
        files.push((format!("src/{name}.njk"), page));
    }
    let files: Vec<(&str, &str)> = files.iter().map(|(p, c)| (p.as_str(), *c)).collect();
    let t = site(&files);
    let o = build(t.path(), &[], &[]);
    let out = text(&o);
    assert_eq!(o.status.code(), Some(1), "{out}");
    for (name, _) in pages {
        assert!(
            out.lines().any(|l| l.contains(&format!("src/{name}.njk:"))),
            "{name}: {out}"
        );
        assert!(
            !t.path().join(format!("_site/{name}/index.html")).exists(),
            "{name}: {out}"
        );
    }
}

#[test]
fn a_data_file_that_exits_stops_the_build_with_its_status() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/_data/bye.js",
            "console.error(\"leaving now\"); process.exit(4);",
        ),
        ("src/index.njk", "plain"),
    ]);
    let o = build(t.path(), &[], &[]);
    assert_eq!(o.status.code(), Some(1));
    let out = text(&o);
    assert!(out.contains("js-worker-failed"), "{out}");
    assert!(out.contains("status 4"), "{out}");
    assert!(out.contains("leaving now"), "{out}");
}

/// Whether a process with this id still runs.
fn alive(pid: &str) -> bool {
    Command::new("kill")
        .args(["-0", pid])
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

#[cfg(unix)]
#[test]
fn ctrl_c_mid_load_leaves_no_node_behind() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/_data/hang.js",
            "require(\"fs\").writeFileSync(require(\"path\").join(__dirname, \"..\", \"..\", \"pid\"), String(process.pid));\nmodule.exports = () => new Promise(() => setInterval(() => {}, 1000));",
        ),
        ("src/index.njk", "{{ hang }}"),
    ]);
    let mut child = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .args(["build", "--input", "src"])
        .env_remove("BRRRTY_NODE")
        .env("BRRRTY_JS_EXPORTS", "freeze")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let pid_file = t.path().join("pid");
    let start = Instant::now();
    while !pid_file.exists() && start.elapsed() < Duration::from_secs(20) {
        std::thread::sleep(Duration::from_millis(20));
    }
    std::thread::sleep(Duration::from_millis(100));
    let node_pid = fs::read_to_string(&pid_file).expect("the data file ran");
    assert!(alive(&node_pid));
    Command::new("kill")
        .args(["-INT", &child.id().to_string()])
        .status()
        .unwrap();
    let _ = child.wait();
    let start = Instant::now();
    while alive(&node_pid) && start.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!alive(&node_pid), "Node {node_pid} outlived brrrty");
}

#[cfg(unix)]
#[test]
fn ctrl_c_stops_a_data_file_stuck_in_a_loop() {
    signal_stops_a_data_file_stuck_in_a_loop("-INT");
}

#[cfg(unix)]
#[test]
fn a_hangup_stops_a_data_file_stuck_in_a_loop() {
    signal_stops_a_data_file_stuck_in_a_loop("-HUP");
    signal_stops_a_data_file_stuck_in_a_loop("-QUIT");
}

#[cfg(unix)]
fn signal_stops_a_data_file_stuck_in_a_loop(signal: &str) {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/_data/spin.js",
            "require(\"fs\").writeFileSync(require(\"path\").join(__dirname, \"..\", \"..\", \"pid\"), String(process.pid));\nfor (;;) {}",
        ),
        ("src/index.njk", "{{ spin }}"),
    ]);
    let mut child = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .args(["build", "--input", "src"])
        .env_remove("BRRRTY_NODE")
        .env("BRRRTY_JS_EXPORTS", "freeze")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let pid_file = t.path().join("pid");
    let start = Instant::now();
    while !pid_file.exists() && start.elapsed() < Duration::from_secs(20) {
        std::thread::sleep(Duration::from_millis(20));
    }
    std::thread::sleep(Duration::from_millis(100));
    let node_pid = fs::read_to_string(&pid_file).expect("the data file ran");
    assert!(alive(&node_pid));
    Command::new("kill")
        .args([signal, &child.id().to_string()])
        .status()
        .unwrap();
    let _ = child.wait();
    let start = Instant::now();
    while alive(&node_pid) && start.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(20));
    }
    let survived = alive(&node_pid);
    if survived {
        let _ = Command::new("kill").args(["-9", &node_pid]).status();
    }
    assert!(!survived, "Node {node_pid} outlived brrrty");
}

#[cfg(unix)]
#[test]
fn a_build_started_ignoring_ctrl_c_keeps_ignoring_it() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/_data/slow.js",
            "require(\"fs\").writeFileSync(require(\"path\").join(__dirname, \"..\", \"..\", \"pid\"), String(process.pid));\nmodule.exports = () => new Promise((r) => setTimeout(() => r({ a: 1 }), 1500));",
        ),
        ("src/index.njk", "{{ slow.a }}"),
    ]);
    let bin = env!("CARGO_BIN_EXE_brrrty");
    let mut child = Command::new("sh")
        .args([
            "-c",
            &format!("trap '' INT; exec '{bin}' build --input src"),
        ])
        .current_dir(t.path())
        .env_remove("BRRRTY_NODE")
        .env("BRRRTY_JS_EXPORTS", "freeze")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let pid_file = t.path().join("pid");
    let start = Instant::now();
    while !pid_file.exists() && start.elapsed() < Duration::from_secs(20) {
        std::thread::sleep(Duration::from_millis(20));
    }
    std::thread::sleep(Duration::from_millis(100));
    Command::new("kill")
        .args(["-INT", &child.id().to_string()])
        .status()
        .unwrap();
    let status = child.wait().unwrap();
    assert!(status.success(), "{status:?}");
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "1"
    );
}

#[cfg(unix)]
#[test]
fn a_process_a_data_file_leaves_running_does_not_keep_the_build_open() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/_data/kid.js",
            "require(\"child_process\").spawn(\"sleep\", [\"8\"], { stdio: \"inherit\", detached: true }).unref();\nmodule.exports = { a: 1 };",
        ),
        ("src/index.njk", "{{ kid.a }}"),
    ]);
    let start = Instant::now();
    let o = build(t.path(), &[], &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "took {:?}",
        start.elapsed()
    );
}

/// A withheld key read through another page's `data`: a collection loop,
/// a pagination alias and a permalink over the items.
fn reads_through_items(on: bool) -> (Output, tempfile::TempDir) {
    let config = if on { ON } else { "" };
    // With Node the data file runs, and only a read of the part that can't cross is refused.
    let k = if on { "m" } else { "t" };
    let t = site(&[
        ("brrrty.config.rhai", config),
        (
            "src/_data/v.js",
            "module.exports = { m: new Set(), t: \"x\" };",
        ),
        (
            "src/index.njk",
            &format!(
                "---\ntags: post\n---\n{{% for p in collections.post %}}[{{{{ p.data.v.{k} }}}}]{{% endfor %}}"
            ),
        ),
        ("src/other.md", "---\ntags: post\nlayout: false\n---\nhi"),
        (
            "src/pg.njk",
            &format!(
                "---\npagination:\n  data: collections.post\n  size: 1\n  alias: it\npermalink: \"pg/{{{{ pagination.pageNumber }}}}/\"\n---\n[{{{{ it.data.v.{k} }}}}]"
            ),
        ),
        (
            "src/link.njk",
            &format!(
                "---\npagination:\n  data: collections.post\n  size: 1\n  alias: it\npermalink: \"link/{{{{ it.data.v.{k} }}}}{{{{ pagination.pageNumber }}}}/\"\n---\nlink"
            ),
        ),
        (
            "src/fine.njk",
            "{% for p in collections.post %}[{{ p.data.title }}{{ p.url }}]{% endfor %}",
        ),
    ]);
    (build(t.path(), &[], &[]), t)
}

fn check_reads_through_items(on: bool) {
    let (o, t) = reads_through_items(on);
    let out = text(&o);
    assert_eq!(o.status.code(), Some(1), "{out}");
    for page in ["index/index.html", "pg/0/index.html", "pg/1/index.html"] {
        assert!(!t.path().join("_site").join(page).exists(), "{page}: {out}");
    }
    assert!(!t.path().join("_site/link").exists(), "{out}");
    assert!(out.contains("src/index.njk"), "{out}");
    assert!(out.contains("src/pg.njk"), "{out}");
    assert!(out.contains("src/link.njk"), "{out}");
    assert!(out.contains("_data/v.js"), "{out}");
    assert!(
        out.contains("src/fine.njk"),
        "a pagination that fails leaves the collections incomplete: {out}"
    );
}

#[test]
fn a_withheld_key_read_through_collection_items_refuses_the_page_with_node() {
    if !has_node() {
        return;
    }
    check_reads_through_items(true);
}

#[test]
fn a_withheld_key_read_through_collection_items_refuses_the_page_without_node() {
    check_reads_through_items(false);
}

#[test]
fn a_proxy_of_a_plain_object_is_merged_as_11ty_merges_it() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/posts/posts.11tydata.js",
            "module.exports = new Proxy({ title: \"T\" }, {});",
        ),
        (
            "src/_data/p.js",
            "module.exports = new Proxy({ t: \"x\" }, {});",
        ),
        ("src/posts/a.njk", "[{{ title }}] [{{ p.t }}]"),
    ]);
    let o = build(t.path(), &[], &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert!(!text(&o).contains("js-data-not-object"), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/posts/a/index.html")).unwrap(),
        "[T] [x]"
    );
}

#[test]
fn a_local_data_object_that_cannot_cross_is_refused_not_ignored() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/posts/posts.11tydata.js",
            "const o = { title: \"T\" }; Object.defineProperty(o, \"hid\", { value: 1 }); module.exports = { inner: Object.freeze(o) };",
        ),
        (
            "src/posts/root.11tydata.js",
            "const o = { title: \"T\" }; Object.defineProperty(o, \"hid\", { value: 1 }); module.exports = Object.freeze(o);",
        ),
        ("src/posts/a.njk", "[{{ inner.hid }}]"),
        ("src/posts/root.njk", "[{{ title }}]"),
    ]);
    let o = build(t.path(), &[], &[]);
    let out = text(&o);
    assert_eq!(o.status.code(), Some(1), "{out}");
    assert!(!out.contains("js-data-not-object"), "{out}");
    assert!(!t.path().join("_site/posts/a/index.html").exists(), "{out}");
    assert!(
        !t.path().join("_site/posts/root/index.html").exists(),
        "{out}"
    );
}

#[test]
fn a_local_data_function_runs_once_for_each_template_it_applies_to() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/posts/posts.11tydata.js",
            "const fs = require(\"fs\");\nmodule.exports = () => { fs.appendFileSync(require(\"path\").join(__dirname, \"..\", \"..\", \"calls\"), \"x\\n\"); return { tags: \"post\", section: \"posts\" }; };",
        ),
        (
            "src/posts/a.njk",
            "a {{ section }} {{ tags | dump | safe }}",
        ),
        ("src/posts/b.njk", "b {{ section }}"),
        ("src/posts/c.njk", "c {{ section }}"),
        ("src/top.njk", "[{{ section }}]"),
    ]);
    let o = build(t.path(), &[], &[]);
    assert!(o.status.success(), "{}", text(&o));
    // Once per template, and once more in each of the two checks that load
    // the data again in another order.
    assert_eq!(
        fs::read_to_string(t.path().join("calls"))
            .unwrap()
            .lines()
            .count(),
        9
    );
    assert_eq!(
        fs::read_to_string(t.path().join("_site/posts/a/index.html")).unwrap(),
        "a posts [\"post\"]"
    );
    assert_eq!(
        fs::read_to_string(t.path().join("_site/top/index.html")).unwrap(),
        "[]"
    );
}

#[test]
fn a_local_data_function_that_changes_between_templates_is_refused() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/posts/posts.11tydata.js",
            "let n = 0;\nmodule.exports = () => ({ n: ++n });",
        ),
        ("src/posts/a.njk", "{{ n }}"),
        ("src/posts/b.njk", "{{ n }}"),
        ("src/other.njk", "plain"),
    ]);
    let o = build(t.path(), &[], &[]);
    assert_eq!(o.status.code(), Some(1));
    let out = text(&o);
    assert!(out.contains("js-data-impure"), "{out}");
    assert!(
        out.contains("returned different data for src/posts/a.njk and src/posts/b.njk"),
        "{out}"
    );
    assert!(!t.path().join("_site/posts/a/index.html").exists());
    assert!(t.path().join("_site/other/index.html").exists());
}

#[test]
fn a_data_function_returning_eleventy_computed_closures_is_pure() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/posts/posts.11tydata.js",
            "module.exports = () => ({ eleventyComputed: { permalink: (d) => \"/x/\" + d.page.fileSlug + \"/\" } });",
        ),
        ("src/posts/a.md", "hi"),
        ("src/posts/b.md", "ho"),
    ]);
    let o = build(t.path(), &[], &[]);
    let out = text(&o);
    assert_eq!(o.status.code(), Some(0), "{out}");
    let a = fs::read_to_string(t.path().join("_site/x/a/index.html")).unwrap();
    let b = fs::read_to_string(t.path().join("_site/x/b/index.html")).unwrap();
    assert!(a.contains("hi"), "{a}");
    assert!(b.contains("ho"), "{b}");
}

#[test]
fn a_local_data_file_that_is_not_an_object_is_skipped_with_a_warning() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        ("src/x.11tydata.js", "module.exports = [1, 2];"),
        ("src/x.njk", "[{{ title }}]"),
    ]);
    let o = build(t.path(), &[], &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert!(text(&o).contains("js-data-not-object"), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/x/index.html")).unwrap(),
        "[]"
    );
}

/// The build's output for one global data file `src/_data/d.<ext>` that a
/// page reads, plus `extra` files.
fn failing(ext: &str, body: &str, extra: &[(&str, &str)]) -> String {
    let name = format!("src/_data/d.{ext}");
    let mut files = vec![
        ("brrrty.config.rhai", ON),
        (name.as_str(), body),
        ("src/index.njk", "{{ d }}"),
    ];
    files.extend_from_slice(extra);
    let t = site(&files);
    let o = build(t.path(), &[], &[]);
    assert_eq!(o.status.code(), Some(1), "{}", text(&o));
    text(&o)
}

#[test]
fn a_sync_throw_is_reported_at_its_line_and_column() {
    if !has_node() {
        return;
    }
    let out = failing(
        "js",
        "module.exports = () => {\n  const posts = undefined;\n  return posts.map((p) => p);\n};\n",
        &[],
    );
    assert!(out.contains("js-data-error"), "{out}");
    assert!(out.contains("[src/_data/d.js:3:16]"), "{out}");
    assert!(
        out.contains("TypeError: Cannot read properties of undefined (reading 'map')"),
        "{out}"
    );
}

#[test]
fn an_async_rejection_is_reported_at_its_line() {
    if !has_node() {
        return;
    }
    let out = failing(
        "js",
        "module.exports = async () => {\n  await null;\n  throw new RangeError(\"too far\");\n};\n",
        &[],
    );
    assert!(out.contains("[src/_data/d.js:3:9]"), "{out}");
    assert!(out.contains("RangeError: too far"), "{out}");
}

#[test]
fn syntax_errors_are_reported_at_their_line() {
    if !has_node() {
        return;
    }
    let cjs = failing("js", "module.exports = {\n  a: 1,\n  b: ,\n};\n", &[]);
    assert!(cjs.contains("[src/_data/d.js:3"), "{cjs}");
    assert!(cjs.contains("SyntaxError"), "{cjs}");
    let esm = failing("mjs", "export default {\n  a: 1\n  b: 2,\n};\n", &[]);
    assert!(esm.contains("[src/_data/d.mjs:3"), "{esm}");
    assert!(esm.contains("SyntaxError"), "{esm}");
}

#[test]
fn an_error_in_a_required_helper_is_reported_there() {
    if !has_node() {
        return;
    }
    let out = failing(
        "js",
        "const h = require(\"../../lib/h.js\");\nmodule.exports = () => h.run();\n",
        &[(
            "lib/h.js",
            "exports.run = function () {\n  return null.x;\n};\n",
        )],
    );
    assert!(out.contains("[lib/h.js:2:15]"), "{out}");
    assert!(out.contains("src/_data/d.js"), "{out}");
}

#[test]
fn an_error_inside_a_package_is_reported_where_the_data_file_calls_it() {
    if !has_node() {
        return;
    }
    let out = failing(
        "js",
        "const t = require(\"thrower\");\nmodule.exports = () => {\n  return t();\n};\n",
        &[(
            "node_modules/thrower/index.js",
            "module.exports = function () { throw new Error(\"inside\"); };\n",
        )],
    );
    assert!(out.contains("[src/_data/d.js:3:10]"), "{out}");
    assert!(out.contains("Error: inside"), "{out}");
}

#[test]
fn a_thrown_non_error_is_reported_at_the_data_file() {
    if !has_node() {
        return;
    }
    let out = failing("js", "throw \"plain text\";\n", &[]);
    assert!(out.contains("Uncaught \"plain text\""), "{out}");
    assert!(out.contains("src/_data/d.js"), "{out}");
}

#[test]
fn collections_with_unrelated_javascript_data_files_build_and_their_order_is_refused() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/posts/posts.11tydata.js",
            "module.exports = { tags: \"post\" };",
        ),
        // A second file that covers other templates: 11ty adds the two
        // directories' templates in the order the files load, which changes
        // from build to build.
        (
            "src/notes/notes.11tydata.js",
            "module.exports = { tags: \"note\" };",
        ),
        ("src/notes/n.md", "---\ndate: 2024-01-03\n---\nn"),
        ("src/posts/a.md", "---\ndate: 2024-01-01\n---\na"),
        ("src/posts/b.md", "---\ndate: 2024-01-02\n---\nb"),
        (
            "src/list.njk",
            "{% for p in collections.post %}{{ p.url }}{% endfor %}",
        ),
        (
            "src/keys.njk",
            "{% for k, v in collections %}{{ k }}{% endfor %}",
        ),
    ]);
    let o = build(t.path(), &[], &[]);
    assert_eq!(o.status.code(), Some(1));
    let out = text(&o);
    assert!(out.contains("by file-read timing"), "{out}");
    assert!(
        out.contains("posts.11tydata.js") && out.contains("notes.11tydata.js"),
        "{out}"
    );
    assert_eq!(
        written(&t, "list/index.html").as_deref(),
        Some("/posts/a//posts/b/")
    );
    assert_eq!(written(&t, "keys/index.html"), None);
}

/// What the build wrote at `rel` under `_site`, or nothing.
fn written(t: &tempfile::TempDir, rel: &str) -> Option<String> {
    fs::read_to_string(t.path().join("_site").join(rel)).ok()
}

#[test]
fn a_counter_across_pages_builds_in_11tys_page_order() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/_data/ids.js",
            "let n = 0;\nmodule.exports = {\n  next: () => ++n,\n};\n",
        ),
        ("src/a.njk", "{{ ids.next() }}"),
        ("src/b.njk", "{{ ids.next() }}"),
        ("src/c.njk", "plain"),
    ]);
    // 11ty renders a, b, c in input path order: the counter gives 1 and 2.
    let o = build(t.path(), &[], &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(written(&t, "a/index.html").as_deref(), Some("1"));
    assert_eq!(written(&t, "b/index.html").as_deref(), Some("2"));
    assert_eq!(written(&t, "c/index.html").as_deref(), Some("plain"));
}

#[test]
fn a_function_that_remembers_earlier_calls_follows_11tys_page_order() {
    if !has_node() {
        return;
    }
    // Each page sees "new" the first time it asks: the second call of the
    // same arguments differs.
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/_data/seen.js",
            "const s = new Set();\nmodule.exports = { mark: (x) => (s.has(x) ? \"again\" : (s.add(x), \"new\")) };\n",
        ),
        ("src/a.njk", "{{ seen.mark(\"x\") }}"),
        ("src/b.njk", "{{ seen.mark(\"x\") }}"),
    ]);
    let o = build(t.path(), &[], &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(written(&t, "a/index.html").as_deref(), Some("new"));
    assert_eq!(written(&t, "b/index.html").as_deref(), Some("again"));
}

#[test]
fn computed_functions_refuse_what_brrrty_cannot_hand_them() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/this/this.11tydata.js",
            "module.exports = { eleventyComputed: { t: function (d) { return typeof this.slugify; } } };",
        ),
        ("src/this/page.njk", "{{ t }}"),
        (
            "src/poke/poke.11tydata.js",
            "module.exports = { eleventyComputed: { n: (d) => { d.extra = 1; return 1; } } };",
        ),
        ("src/poke/page.njk", "{{ n }}"),
        (
            "src/throw/throw.11tydata.js",
            "module.exports = {\n  eleventyComputed: {\n    n: (d) => d.missing.deep,\n  },\n};\n",
        ),
        ("src/throw/page.njk", "{{ n }}"),
        ("src/fine.njk", "fine"),
    ]);
    let o = build(t.path(), &[], &[]);
    assert_eq!(o.status.code(), Some(1), "{}", text(&o));
    let out = text(&o);
    assert!(out.contains("changes the data it is given"), "{out}");
    assert!(out.contains("Cannot read properties of undefined"), "{out}");
    assert!(out.contains("src/throw/throw.11tydata.js:3:"), "{out}");
    for page in ["poke", "throw"] {
        assert_eq!(
            written(&t, &format!("{page}/page/index.html")),
            None,
            "{page}"
        );
    }
    // `this` is 11ty's filters, Brrrty's own.
    assert_eq!(
        written(&t, "this/page/index.html").as_deref(),
        Some("function")
    );
    assert_eq!(written(&t, "fine/index.html").as_deref(), Some("fine"));
}

#[test]
fn a_function_that_reads_a_withheld_key_is_refused() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        ("src/_data/odd.js", "module.exports = { m: new Set() };"),
        (
            "src/_data/f.js",
            "module.exports = { size: (d) => { try { return typeof d.odd.m; } catch { return 'caught'; } } };",
        ),
        (
            "src/p/p.11tydata.js",
            "module.exports = { eleventyComputed: { s: (d) => require('./helper.js')(d) } };",
        ),
        (
            "src/p/helper.js",
            "module.exports = (d) => { try { return Object.keys(d.odd.m).length; } catch { return -1; } };",
        ),
        ("src/p/page.njk", "{{ s }}"),
    ]);
    let o = build(t.path(), &[], &[]);
    assert_eq!(o.status.code(), Some(1), "{}", text(&o));
    let out = text(&o);
    assert!(out.contains("reads a value whose data.m"), "{out}");
    assert!(out.contains("a Set object"), "{out}");
    assert_eq!(written(&t, "p/page/index.html"), None);
}

#[test]
fn a_value_that_cannot_cross_nested_deep_does_not_refuse_functions_that_never_read_it() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/_data/computed.js",
            "class Node{constructor(n){this.name=n}} module.exports = { title: \"Hello\", deep: [[new Node(\"a\")]] };",
        ),
        (
            "src/_data/eleventyComputed.js",
            "module.exports = { greeting: () => \"hi\" };",
        ),
        ("src/index.njk", "<p>{{ greeting }}</p>"),
    ]);
    let o = build(t.path(), &[], &[]);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    assert_eq!(written(&t, "index.html").as_deref(), Some("<p>hi</p>"));
}

#[test]
fn pagination_over_a_value_that_cannot_cross_builds_beside_a_function_reading_a_plain_key() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/_data/computed.js",
            "class Node{constructor(n){this.name=n}} module.exports = { title: \"Hello\", nodes: [new Node(\"a\"), new Node(\"b\"), new Node(\"c\")] };",
        ),
        (
            "src/_data/eleventyComputed.js",
            "module.exports = { greeting: (data) => \"hi \" + data.computed.title };",
        ),
        (
            "src/pg.njk",
            "---\npagination:\n  data: computed.nodes\n  size: 1\npermalink: \"pg/{{ pagination.pageNumber }}/\"\n---\nx\n",
        ),
    ]);
    let o = build(t.path(), &[], &[]);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    for i in 0..3 {
        assert!(written(&t, &format!("pg/{i}/index.html")).is_some());
    }
}

#[test]
fn functions_where_11ty_builds_differently_stay_refused() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/l/l.11tydata.js",
            "module.exports = { layout: () => 'x.njk' };",
        ),
        ("src/l/page.njk", "x"),
        (
            "src/n/n.11tydata.js",
            "module.exports = { permalink: () => 5 };",
        ),
        ("src/n/page.njk", "x"),
        (
            "src/liquid.liquid",
            "---\npermalink: /liquid/\n---\n{{ helper }}",
        ),
        (
            "src/liquid.11tydata.js",
            "module.exports = { helper() { return this.title; }, title: 'T' };",
        ),
    ]);
    let o = build(t.path(), &[], &[]);
    assert_eq!(o.status.code(), Some(1), "{}", text(&o));
    let out = text(&o);
    assert!(out.contains("data.layout is a function"), "{out}");
    assert!(
        out.contains("`permalink` function returned a number"),
        "{out}"
    );
    assert!(out.contains("LiquidJS's variable scope"), "{out}");
    assert_eq!(written(&t, "liquid/index.html"), None);
}

#[test]
fn builds_with_data_functions_are_the_same_every_time() {
    if !has_node() {
        return;
    }
    let mut files: Vec<(String, String)> = vec![
        ("brrrty.config.rhai".into(), ON.into()),
        (
            "src/_data/fmt.js".into(),
            "module.exports = { money: (n) => '$' + n.toFixed(2), slug: (s) => s.toLowerCase().replace(/ +/g, '-') };".into(),
        ),
        // Global computed data, so the collection's order stays 11ty's own
        // (local JavaScript data makes it depend on file-read timing).
        (
            "src/_data/eleventyComputed.js".into(),
            "module.exports = { slug: (d) => d.title ? d.fmt.slug(d.title) : '', heading: async (d) => d.title + ' / ' + d.slug, permalink: (d) => d.title ? `/p/${d.slug}/` : undefined };".into(),
        ),
        (
            "src/posts/posts.11tydata.json".into(),
            "{ \"tags\": [\"post\"] }".into(),
        ),
        (
            "src/index.njk".into(),
            "{% for p in collections.post %}{{ p.data.heading }} {{ fmt.money(loop.index) }} {{ p.url }}\n{% endfor %}".into(),
        ),
    ];
    for i in 0..40 {
        files.push((
            format!("src/posts/p{i}.njk"),
            format!(
                "---\ntitle: Post {i}\ndate: 2026-01-{:02}\n---\nbody {{{{ fmt.money({i}) }}}}",
                i % 28 + 1
            ),
        ));
    }
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let t = site(&refs);
    let mut first: Option<Vec<(String, String)>> = None;
    for _ in 0..5 {
        let _ = fs::remove_dir_all(t.path().join("_site"));
        let o = build(t.path(), &[], &[]);
        assert!(o.status.success(), "{}", text(&o));
        let mut all = Vec::new();
        let mut stack = vec![t.path().join("_site")];
        while let Some(d) = stack.pop() {
            for e in fs::read_dir(&d).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                } else {
                    all.push((
                        p.strip_prefix(t.path()).unwrap().display().to_string(),
                        fs::read_to_string(&p).unwrap(),
                    ));
                }
            }
        }
        all.sort();
        assert_eq!(all.len(), 41);
        match &first {
            None => first = Some(all),
            Some(f) => assert_eq!(f, &all),
        }
    }
    let index = written(&t, "index.html").unwrap();
    assert!(index.contains("Post 3 / post-3 $"), "{index}");
    assert!(index.contains("/p/post-3/"), "{index}");
}

#[test]
fn a_function_that_changes_a_shared_list_is_refused() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/_data/list.js",
            "module.exports = { items: [1, 2, 3, 4, 5, 6, 7, 8, 9, 10] };",
        ),
        (
            "src/_data/eleventyComputed.js",
            "module.exports = { n: (d) => { d.list.items.push(0); return d.list.items.length; } };",
        ),
        ("src/a.njk", "{{ n }}"),
        ("src/b.njk", "{{ n }}"),
    ]);
    let o = build(t.path(), &[], &[]);
    assert_eq!(o.status.code(), Some(1), "{}", text(&o));
    let out = text(&o);
    // The change is refused where it happens, and the list is sent again,
    // unchanged, for the pages after.
    assert!(out.contains("changes the data it is given"), "{out}");
    assert_eq!(written(&t, "a/index.html"), None);
    assert_eq!(written(&t, "b/index.html"), None);
}

#[test]
fn a_long_list_passed_to_functions_on_many_pages_stays_one_list() {
    if !has_node() {
        return;
    }
    let mut files: Vec<(String, String)> = vec![
        ("brrrty.config.rhai".into(), ON.into()),
        (
            "src/_data/list.js".into(),
            "module.exports = { items: Array.from({ length: 50 }, (_, i) => ({ i })) };".into(),
        ),
        (
            "src/_data/h.js".into(),
            "let seen; module.exports = { same: (l) => { const s = seen === undefined || seen === l; seen = seen || l; return l.length + (s ? ' same' : ' other'); } };".into(),
        ),
    ];
    for i in 0..20 {
        files.push((format!("src/p{i}.njk"), "{{ h.same(list.items) }}".into()));
    }
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let t = site(&refs);
    let o = build(t.path(), &[], &[]);
    // The function keeps state (the first list it saw), so it is checked:
    // each page hands it the same list, as 11ty does, and it gives the
    // same result every time.
    assert!(o.status.success(), "{}", text(&o));
    for i in 0..20 {
        assert_eq!(
            written(&t, &format!("p{i}/index.html")).as_deref(),
            Some("50 same")
        );
    }
}

/// A build's exit code and the pages it wrote.
type Outcome = (Option<i32>, Vec<(String, String)>);

/// Build `files` `runs` times; each gives the same exit code and the same
/// pages (none when refused).
fn same_every_run(files: &[(&str, &str)], runs: usize) -> (Output, tempfile::TempDir) {
    let t = site(files);
    let mut first: Option<Outcome> = None;
    let mut last = None;
    for _ in 0..runs {
        let _ = fs::remove_dir_all(t.path().join("_site"));
        let o = build(t.path(), &[], &[]);
        let mut pages = Vec::new();
        if let Ok(entries) = fs::read_dir(t.path().join("_site")) {
            for e in entries.flatten() {
                let p = e.path().join("index.html");
                pages.push((
                    e.file_name().to_string_lossy().into_owned(),
                    fs::read_to_string(p).unwrap_or_default(),
                ));
            }
        }
        pages.sort();
        let now = (o.status.code(), pages);
        match &first {
            None => first = Some(now),
            Some(f) => assert_eq!(f, &now, "{}", text(&o)),
        }
        last = Some(o);
    }
    (last.expect("ran"), t)
}

#[test]
fn a_registry_shared_between_calls_builds_as_11ty_does_every_time() {
    if !has_node() {
        return;
    }
    // 11ty 3.1.8 prints p1:1, p2:2, p3:3, p4:4, in its own page order.
    let reg = "const seen = [];\nmodule.exports = {\n  add(x) { seen.push(x); return \"\"; },\n  total(label) { return label + \":\" + seen.length; },\n};\n";
    let pages: Vec<(String, String)> = (1..=4)
        .map(|i| {
            (
                format!("src/p{i}.njk"),
                format!("{{{{ reg.add(\"p{i}\") }}}}{{{{ reg.total(\"p{i}\") }}}}"),
            )
        })
        .collect();
    let mut files: Vec<(&str, &str)> = vec![("brrrty.config.rhai", ON), ("src/_data/reg.js", reg)];
    files.extend(pages.iter().map(|(a, b)| (a.as_str(), b.as_str())));
    let (o, t) = same_every_run(&files, 10);
    assert!(o.status.success(), "{}", text(&o));
    for i in 1..=4 {
        assert_eq!(
            written(&t, &format!("p{i}/index.html")).as_deref(),
            Some(format!("p{i}:{i}").as_str())
        );
    }
}

#[test]
fn a_flag_one_page_sets_and_another_reads_builds_in_11tys_page_order() {
    if !has_node() {
        return;
    }
    let (o, t) = same_every_run(
        &[
            ("brrrty.config.rhai", ON),
            (
                "src/_data/flag.js",
                "let on = false;\nmodule.exports = { set() { on = true; return \"\"; }, get() { return String(on); } };\n",
            ),
            ("src/a.njk", "{{ flag.set() }}"),
            ("src/b.njk", "{{ flag.get() }}"),
            ("src/c.liquid", "{{ flag.get }}"),
        ],
        10,
    );
    // 11ty renders a before b, so b reads the flag a set.
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(written(&t, "b/index.html").as_deref(), Some("true"));
}

#[test]
fn caches_closures_and_bound_functions_build() {
    if !has_node() {
        return;
    }
    let mut files = vec![
        ("brrrty.config.rhai", ON),
        (
            "src/_data/i18n.js",
            "const strings = { en: { home: \"Home\" }, fr: { home: \"Accueil\" } };\nconst make = (lang) => ({ t: (key) => strings[lang][key] });\nfunction tr(lang, key) { return lang + \"/\" + key; }\nconst cache = new Map();\nfunction slow(x) { if (!cache.has(x)) cache.set(x, x.toUpperCase()); return cache.get(x); }\nmodule.exports = { en: make(\"en\"), fr: make(\"fr\"), ben: tr.bind(null, \"en\"), bfr: tr.bind(null, \"fr\"), slow };\n",
        ),
    ];
    let pages: Vec<(String, String)> = (0..12)
        .map(|i| {
            (
                format!("src/p{i}.njk"),
                format!("{{{{ i18n.en.t(\"home\") }}}} {{{{ i18n.fr.t(\"home\") }}}} {{{{ i18n.ben(\"x\") }}}} {{{{ i18n.bfr(\"x\") }}}} {{{{ i18n.slow(\"k{}\") }}}}", i % 3),
            )
        })
        .collect();
    files.extend(pages.iter().map(|(a, b)| (a.as_str(), b.as_str())));
    let (o, t) = same_every_run(&files, 5);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        written(&t, "p4/index.html").as_deref(),
        Some("Home Accueil en/x fr/x K1")
    );
}

#[test]
fn a_computed_value_from_the_clock_builds_every_time() {
    if !has_node() {
        return;
    }
    // The time of the call, as under 11ty: the replay check is handed the
    // same values, so the outcome never depends on the millisecond.
    let mut files = vec![
        ("brrrty.config.rhai", ON),
        (
            "src/_data/eleventyComputed.js",
            "const c = require(\"crypto\");\nmodule.exports = { built: () => new Date(), lucky: () => Math.random() < 2, id: () => c.randomUUID(), t: () => performance.now() > 0, hr: () => String(process.hrtime.bigint() % 7n), f: () => new Intl.DateTimeFormat(\"en-US\", { timeStyle: \"medium\" }).format() };",
        ),
    ];
    let pages: Vec<(String, String)> = (0..40)
        .map(|i| {
            (
                format!("src/p{i}.njk"),
                "{{ built }}|{{ id | length }}|{{ t }}|{{ f | length > 0 }}".to_string(),
            )
        })
        .collect();
    files.extend(pages.iter().map(|(a, b)| (a.as_str(), b.as_str())));
    let t = site(&files);
    for _ in 0..8 {
        let _ = fs::remove_dir_all(t.path().join("_site"));
        let o = build(t.path(), &[], &[]);
        assert!(o.status.success(), "{}", text(&o));
        let p = written(&t, "p3/index.html").unwrap();
        assert!(p.ends_with("|36|true|true"), "{p}");
    }
}

#[test]
fn process_hrtime_in_a_data_file_does_not_overflow_the_stack() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/_data/t.js",
            "module.exports = () => {\n  const a = process.hrtime();\n  const d = process.hrtime(a);\n  const b = process.hrtime.bigint();\n  return { ok: Array.isArray(d), b: typeof b };\n};\n",
        ),
        (
            "src/index.njk",
            "---\npermalink: /x/\n---\n{{ t.ok }}{{ t.b }}",
        ),
    ]);
    let o = build(t.path(), &[], &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(written(&t, "x/index.html").as_deref(), Some("truebigint"));
}

#[test]
fn the_time_a_data_file_read_as_it_loaded_is_fine() {
    if !has_node() {
        return;
    }
    // The replay check loads the data again: it is handed the same clock.
    let (o, _t) = same_every_run(
        &[
            ("brrrty.config.rhai", ON),
            (
                "src/_data/age.js",
                "const now = Date.now();\nconst salt = Math.random();\nmodule.exports = { stamp: (x) => x + \":\" + now + salt };\n",
            ),
            ("src/a.njk", "{{ age.stamp(\"a\") | length }}"),
            ("src/b.njk", "{{ age.stamp(\"b\") | length }}"),
        ],
        1,
    );
    assert!(o.status.success(), "{}", text(&o));
}

/// The corpus harness seeds 11ty's `Math.random` with a preload; with the same
/// seed, Brrrty's Node worker draws the same numbers.
#[test]
fn a_seeded_math_random_matches_the_harness_preload() {
    if !has_node() {
        return;
    }
    let shim = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../xtask/src/seed-random.cjs"
    );
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/_data/draws.js",
            "module.exports = [Math.random(), Math.random(), Math.random()].join();",
        ),
        ("src/a.njk", "{{ draws }}"),
    ]);
    let eleventy = Command::new("node")
        .args(["--require", shim, "-p", "require('./src/_data/draws.js')"])
        .current_dir(t.path())
        .env("BRRRTY_JS_RANDOM_SEED", "1")
        .output()
        .unwrap();
    let o = build(t.path(), &[], &[("BRRRTY_JS_RANDOM_SEED", "1")]);
    assert!(o.status.success(), "{}", text(&o));
    let page = std::fs::read_to_string(t.path().join("_site/a/index.html")).unwrap();
    assert_eq!(
        page.trim(),
        String::from_utf8_lossy(&eleventy.stdout).trim()
    );
}

/// A function made from text draws at its own place, though the worker's stand-in for `Function` made
/// it: Pug's templates are such functions.
#[test]
fn a_seeded_math_random_in_a_function_made_from_text_matches_the_harness_preload() {
    if !has_node() {
        return;
    }
    let shim = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../xtask/src/seed-random.cjs"
    );
    let t = site(&[
        ("package.json", "{\"type\":\"commonjs\"}"),
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        (
            "eleventy.config.js",
            "const { one } = require(\"./old.js\");
const make = (text) => Function(text)();
module.exports = (c) => {
  c.addTemplateFormats(\"tt\");
  c.addExtension(\"tt\", { compile: (text) => { const draw = make(text); return () => draw(one(1)); } });
  return { dir: { input: \"src\" } };
};
",
        ),
        // Strict mode would change it, so the build walks.
        (
            "old.js",
            "exports.one = function (a) { a = 2; return arguments[0]; };",
        ),
        ("src/a.tt", "return (n) => `${n} ${Math.random()}`;"),
    ]);
    let script = "let e; require('./eleventy.config.js')({ addTemplateFormats() {}, addExtension(_, o) { e = o; } });
console.log(e.compile(fs.readFileSync('src/a.tt', 'utf8'))());";
    let eleventy = Command::new("node")
        .args(["--require", shim, "-e", script])
        .current_dir(t.path())
        .env("BRRRTY_JS_RANDOM_SEED", "1")
        .output()
        .unwrap();
    // Each build is made again for the numbers it drew. Where the walk the cache folder promised was
    // used up by then, the worker finds the file itself, and only there is its stand-in in place.
    let cache = tempfile::tempdir().unwrap();
    let env = [
        ("BRRRTY_JS_RANDOM_SEED", "1"),
        ("XDG_CACHE_HOME", cache.path().to_str().unwrap()),
    ];
    for n in 1..=3 {
        let o = build(t.path(), &[], &env);
        assert!(o.status.success(), "{}", text(&o));
        let page = std::fs::read_to_string(t.path().join("_site/a/index.html")).unwrap();
        assert_eq!(
            page.trim(),
            String::from_utf8_lossy(&eleventy.stdout).trim(),
            "build {n}"
        );
    }
}

#[test]
fn a_computed_key_inside_shared_global_data_stays_the_pages_own() {
    if !has_node() {
        return;
    }
    // `site` has enough keys to be kept in the worker and shared by pages;
    // setting `site.title` must still change only each page's copy, as
    // 11ty's merge gives every page its own copy of a plain object.
    let (o, t) = same_every_run(
        &[
            ("brrrty.config.rhai", ON),
            (
                "src/_data/site.js",
                "module.exports = { a: 1, b: 2, c: 3, d: 4, e: 5, f: 6, g: 7, h: 8, name: \"S\" };",
            ),
            (
                "src/_data/eleventyComputed.js",
                "module.exports = { site: { title: (d) => d.site.name + \"/\" + d.page.fileSlug } };",
            ),
            ("src/a.njk", "{{ site.title }}"),
            ("src/b.njk", "{{ site.title }}"),
        ],
        3,
    );
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(written(&t, "a/index.html").as_deref(), Some("S/a"));
    assert_eq!(written(&t, "b/index.html").as_deref(), Some("S/b"));
}

#[test]
fn a_function_that_changes_a_data_files_own_list_is_refused() {
    if !has_node() {
        return;
    }
    // 11ty's templates see the list sorted, or the style added, from that
    // call on; Brrrty's see it as it loaded.
    for (data, page) in [
        (
            "const all = [{t:\"b\",d:2},{t:\"a\",d:1},{t:\"c\",d:3}];\nmodule.exports = { all, newest() { return all.sort((x, y) => y.d - x.d); } };\n",
            "{% for p in d.newest() %}{{ p.t }}{% endfor %} first={{ d.all[0].t }}",
        ),
        (
            "const styles = [];\nmodule.exports = { styles, use(n) { if (!styles.includes(n)) styles.push(n); return \"\"; } };\n",
            "{{ d.use(\"gallery\") }}css=[{{ d.styles | join(\",\") }}]",
        ),
        // Changed and changed back within one page: 11ty's template between
        // the two calls sees the change.
        (
            "const stack = [];\nmodule.exports = { stack, open(n) { stack.push(n); return \"\"; }, close() { stack.pop(); return \"\"; } };\n",
            "{{ d.open(\"x\") }}[{{ d.stack | join }}]{{ d.close() }}",
        ),
    ] {
        let (o, t) = same_every_run(
            &[
                ("brrrty.config.rhai", ON),
                ("src/_data/d.js", data),
                ("src/a.njk", page),
            ],
            3,
        );
        assert_eq!(o.status.code(), Some(1), "{}", text(&o));
        let out = text(&o);
        assert!(
            out.contains("changes the data src/_data/d.js gives"),
            "{out}"
        );
        assert!(out.contains("js-data-impure"), "{out}");
        assert_eq!(written(&t, "a/index.html"), None);
    }
}

#[test]
fn state_a_function_keeps_to_itself_and_returns_later_follows_page_order() {
    if !has_node() {
        return;
    }
    // Not part of what the file exports: the replay check sees it.
    let (o, _t) = same_every_run(
        &[
            ("brrrty.config.rhai", ON),
            (
                "src/_data/d.js",
                "const seen = [];\nmodule.exports = { add(x) { seen.push(x); return \"\"; }, list() { return seen.join(\",\"); } };\n",
            ),
            ("src/a.njk", "{{ d.add(\"a\") }}"),
            ("src/b.njk", "[{{ d.list() }}]"),
        ],
        5,
    );
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(written(&_t, "b/index.html").as_deref(), Some("[a]"));
}

#[test]
fn a_helper_that_resets_and_counts_within_each_page_builds_every_time() {
    if !has_node() {
        return;
    }
    // 11ty renders one page at a time and builds this; Brrrty's pages call
    // functions at the same time, and the replay check runs the calls
    // interleaved too, so it refuses it every time, never only sometimes.
    let mut files = vec![
        ("brrrty.config.rhai", ON),
        (
            "src/_data/c.js",
            "let n = 0;\nmodule.exports = { reset() { n = 0; return \"\"; }, next() { n += 1; return n; } };\n",
        ),
    ];
    let pages: Vec<(String, String)> = (0..40)
        .map(|i| {
            (
                format!("src/n{i}.njk"),
                "{{ c.reset() }}{{ c.next() }}{{ c.next() }}{{ c.next() }}".to_string(),
            )
        })
        .collect();
    files.extend(pages.iter().map(|(a, b)| (a.as_str(), b.as_str())));
    let (o, t) = same_every_run(&files, 10);
    assert!(o.status.success(), "{}", text(&o));
    for i in 0..40 {
        assert_eq!(
            written(&t, &format!("n{i}/index.html")).as_deref(),
            Some("123")
        );
    }
}

#[test]
fn a_replay_that_never_finishes_is_given_up_on() {
    if !has_node() {
        return;
    }
    // The data file hangs only when it loads a second time.
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/_data/d.js",
            "const fs = require(\"fs\");\nconst again = fs.readFileSync(\"marker\", \"utf8\") === \"1\";\nfs.writeFileSync(\"marker\", \"1\");\nmodule.exports = async () => { if (again) await new Promise(() => {}); return { f: () => \"x\" }; };\n",
        ),
        // There before the build: the order check hides a file the first load made.
        ("marker", "0"),
        ("src/a.njk", "{{ d.f() }}"),
    ]);
    let started = Instant::now();
    // The default wait is two minutes: a floor of 1 s makes it 12 s.
    let o = build(t.path(), &[], &[("BRRRTY_JS_REPLAY_FLOOR_MS", "1000")]);
    assert!(
        started.elapsed() < Duration::from_secs(60),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(o.status.code(), Some(1), "{}", text(&o));
    assert!(
        text(&o).contains("longer than the first run allows"),
        "{}",
        text(&o)
    );
    // A request that is only slow is not shown as impure data.
    assert!(!text(&o).contains("js-data-impure"), "{}", text(&o));
    assert!(
        !text(&o).contains("behaves differently when it runs again"),
        "{}",
        text(&o)
    );
    assert!(text(&o).contains("may only be slow"), "{}", text(&o));
}

/// 11ty's copy of a plain object has no hidden property and no symbol key, so a change to one can't
/// be seen in the data. What a function returns is the object itself: there 11ty shows it.
#[test]
fn a_hidden_change_to_an_object_a_function_returns_is_refused() {
    if !has_node() {
        return;
    }
    let hide = "Object.defineProperty(o, \"own\", { value: \"O\", configurable: true })";
    let symbol = "o[Symbol.for(\"s\")] = \"O\"";
    let behind = "o.hid.x = \"O\"";
    let hidden = "Object.defineProperty(o, \"hid\", { value: { x: 1 } });";
    // What real 11ty 3.1.8 shows is in the page: `O` after the call, by name or to a filter.
    for (first, change, page, refused) in [
        ("", hide, "{{ h.f() }}[{{ h.get().own }}]", true),
        (
            "",
            hide,
            "{% set b = h.get() %}{{ h.f() }}[{{ b.own }}]",
            true,
        ),
        ("", symbol, "{{ h.f() }}[{{ h.get() | sym }}]", true),
        (hidden, behind, "{{ h.f() }}[{{ h.get().hid.x }}]", true),
        ("", hide, "{{ h.f() }}[{{ h.o.own }}]", false),
        ("", symbol, "{{ h.f() }}[{{ h.o.own }}]", false),
        (hidden, behind, "{{ h.f() }}[{{ h.o.hid }}]", false),
        // It is returned, and nothing hidden in it changes.
        (hidden, "", "{{ h.f() }}[{{ h.get().b }}]", false),
    ] {
        let data = format!(
            "const o = {{ a: 1 }}; {first} module.exports = {{ o, f() {{ {change}; return \"\"; }}, get: () => o }};"
        );
        let (o, t) = same_every_run(
            &[
                (
                    "brrrty.config.rhai",
                    "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
                ),
                (
                    "eleventy.config.js",
                    "module.exports = (c) => { c.addFilter(\"sym\", (x) => String(x[Symbol.for(\"s\")])); };",
                ),
                ("src/_data/h.js", &data),
                ("src/a.njk", page),
            ],
            2,
        );
        let out = text(&o);
        if refused {
            assert_eq!(o.status.code(), Some(1), "{data}\n{page}\n{out}");
            assert!(out.contains("js-data-impure"), "{data}\n{page}\n{out}");
            assert_eq!(written(&t, "a/index.html"), None);
        } else {
            assert!(o.status.success(), "{data}\n{page}\n{out}");
            assert_eq!(written(&t, "a/index.html").as_deref(), Some("[]"));
        }
    }
}

/// Where a template's own data replaces a string or a list with a data file's object, 11ty puts the
/// object itself in the page, so a change to its hidden properties shows there.
#[test]
fn a_hidden_change_to_an_object_a_templates_own_data_gives_is_refused() {
    if !has_node() {
        return;
    }
    let both = "Object.defineProperty(o, \"own\", { value: v, configurable: true }); o[Symbol.for(\"s\")] = v;";
    let hidden = "Object.defineProperty(o, \"hid\", { value: { x: 1 } });";
    let own = "d.title.own + \"|\" + String(d.title[Symbol.for(\"s\")])";
    // Real 11ty 3.1.8 writes `[a|a|1]`, `[a|a|1]` and `[a|1]`.
    let mut wrong = Vec::new();
    for (first, change, read, before) in [
        ("", both, own, ("src/_data/title.json", "\"x\"")),
        ("", both, own, ("src/src.json", "{ \"title\": [\"x\"] }")),
        (
            hidden,
            "o.hid.x = v;",
            "(d.title.hid || {}).x",
            ("src/_data/title.json", "\"x\""),
        ),
    ] {
        let data = format!(
            "const o = {{ a: 1 }}; {first} module.exports = {{ get: () => o, set(v) {{ {change} return \"\"; }} }};"
        );
        let page = format!(
            "const h = require(\"./_data/h.js\");\nmodule.exports = class {{\n  data() {{ return {{ title: h.get() }}; }}\n  render(d) {{ h.set(\"a\"); return \"[\" + {read} + \"|\" + d.title.a + \"]\"; }}\n}};\n"
        );
        let (o, t) = same_every_run(
            &[
                (
                    "brrrty.config.rhai",
                    "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
                ),
                ("eleventy.config.js", "module.exports = () => {};"),
                ("src/_data/h.js", &data),
                before,
                ("src/a.11ty.js", &page),
            ],
            2,
        );
        let out = text(&o);
        if o.status.code() != Some(1) || !out.contains("js-data-impure") {
            wrong.push(format!(
                "{:?}\n{data}\n{page}\n{out}",
                written(&t, "a/index.html")
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n---\n"));
}

#[test]
fn every_kind_of_change_to_a_data_files_value_is_refused() {
    if !has_node() {
        return;
    }
    // Each changes, in a call, something 11ty's templates then read.
    for (data, page) in [
        (
            "const list = [1,2]; module.exports = { list, f() { list.label = \"L\"; return \"\"; } };",
            "{{ h.f() }}[{{ h.list.label }}]",
        ),
        (
            "const list = [1,2]; module.exports = { list, f() { Object.defineProperty(list, \"label\", { value: \"L\", enumerable: false }); return \"\"; } };",
            "{{ h.f() }}[{{ h.list.label }}]",
        ),
        (
            "const arr = [1]; module.exports = { get list() { return arr; }, f() { arr.push(2); return \"\"; } };",
            "{{ h.f() }}[{{ h.list | length }}]",
        ),
        (
            "module.exports = { l: [1], f() { Array.prototype.extra = \"E\"; return \"\"; } };",
            "{{ h.f() }}[{{ h.l.extra }}]",
        ),
        (
            "module.exports = { o: { a: 1 }, f() { Object.prototype.polluted = \"P\"; return \"\"; } };",
            "{{ h.f() }}[{{ h.o.polluted }}]",
        ),
        (
            "const d = new Date(Date.UTC(2020,0,1)); module.exports = { d, f() { d.setUTCFullYear(2021); return \"\"; } };",
            "{{ h.f() }}[{{ h.d.getUTCFullYear() }}]",
        ),
        (
            "const o = { a: { b: [ { c: 1 } ] } }; module.exports = { o, f() { o.a.b[0].c = 2; return \"\"; } };",
            "{{ h.f() }}[{{ h.o.a.b[0].c }}]",
        ),
        (
            "const o = { a: 1 }; module.exports = { o, f() { Object.setPrototypeOf(o, { inh: \"I\" }); return \"\"; } };",
            "{{ h.f() }}[{{ h.o.inh }}]",
        ),
        (
            "const list = [{ a: 1 }]; module.exports = { list, f() { list[0][Symbol(\"s\")] = 1; return \"\"; } };",
            "{{ h.f() }}[{{ h.list[0].a }}]",
        ),
        (
            "const list = [{ on: false }, { on: false }]; module.exports = { list, on(i) { list[i].on = true; return \"\"; }, off(i) { list[i].on = false; return \"\"; } };",
            "{{ h.on(0) }}[{{ h.list[0].on }}]{{ h.off(0) }}",
        ),
    ] {
        let (o, t) = same_every_run(
            &[
                ("brrrty.config.rhai", ON),
                ("src/_data/h.js", data),
                ("src/a.njk", page),
            ],
            2,
        );
        assert_eq!(o.status.code(), Some(1), "{data}\n{}", text(&o));
        let out = text(&o);
        assert!(out.contains("js-data-impure"), "{data}\n{out}");
        // One problem for one cause.
        assert_eq!(out.matches("  × ").count(), 1, "{data}\n{out}");
        assert_eq!(written(&t, "a/index.html"), None);
    }
}

#[test]
fn a_data_file_that_changes_another_while_template_data_loads_is_refused() {
    if !has_node() {
        return;
    }
    // 11ty 3.1.8 prints `[1,3,2]`: it loads a template's directory data
    // before the global data, and then the order is its own.
    for f in [
        "module.exports = { list: [1] };",
        "module.exports = { list: [1], f() { return \"f\"; } };",
    ] {
        let (o, t) = same_every_run(
            &[
                ("brrrty.config.rhai", ON),
                ("src/_data/a.js", f),
                (
                    "src/_data/b.js",
                    "require(\"./a\").list.push(2); module.exports = { b: 1 };",
                ),
                (
                    "src/sub/sub.11tydata.js",
                    "require(\"../_data/a\").list.push(3); module.exports = { t: 1 };",
                ),
                ("src/sub/p1.njk", "{{ a.list | dump | safe }}"),
                ("src/p2.njk", "{{ a.list | dump | safe }}"),
            ],
            2,
        );
        assert_eq!(o.status.code(), Some(1), "{}", text(&o));
        let out = text(&o);
        assert!(
            out.contains(
                "src/_data/a.js gave changed while template and directory data files loaded"
            ),
            "{out}"
        );
        assert_eq!(written(&t, "p2/index.html"), None);
    }
}

#[test]
fn a_value_saved_from_the_first_call_that_read_the_clock_builds_every_time() {
    if !has_node() {
        return;
    }
    let mut files = vec![
        ("brrrty.config.rhai", ON),
        (
            "src/_data/h.js",
            "const c = require(\"crypto\");\nlet t; let id;\nmodule.exports = { when() { if (!t) t = new Date(); return t.toISOString(); }, id() { id ??= c.randomUUID(); return id; } };\n",
        ),
    ];
    let pages: Vec<(String, String)> = (0..6)
        .map(|i| {
            (
                format!("src/p{i}.njk"),
                "{{ h.when() }} {{ h.id() }}".to_string(),
            )
        })
        .collect();
    files.extend(pages.iter().map(|(a, b)| (a.as_str(), b.as_str())));
    let t = site(&files);
    for _ in 0..6 {
        let _ = fs::remove_dir_all(t.path().join("_site"));
        let o = build(t.path(), &[], &[]);
        assert!(o.status.success(), "{}", text(&o));
        let pages: Vec<String> = (0..6)
            .map(|i| written(&t, &format!("p{i}/index.html")).unwrap())
            .collect();
        assert!(pages.iter().all(|p| *p == pages[0]), "{pages:?}");
    }
}

#[test]
fn pure_functions_on_pages_paginated_over_a_collection_build() {
    if !has_node() {
        return;
    }
    let mut files: Vec<(String, String)> = vec![
        ("brrrty.config.rhai".into(), ON.into()),
        ("src/_data/h.js".into(), "module.exports = { up(s) { return String(s).toUpperCase(); } };".into()),
        ("src/_data/eleventyComputed.js".into(), "module.exports = { shout: (d) => (d.title || \"\") + \"!\" };".into()),
        ("src/posts/posts.json".into(), "{\"tags\":[\"posts\"],\"layout\":\"post.njk\"}".into()),
        ("src/_includes/post.njk".into(), "{{ h.up(title) }}{{ content | safe }}".into()),
        ("src/_includes/base.njk".into(), "<html>{{ h.up(\"x\") }}{{ content | safe }}</html>".into()),
        (
            "src/list.njk".into(),
            "---\npagination:\n  data: collections.posts\n  size: 10\nlayout: base.njk\npermalink: \"/list/{{ pagination.pageNumber }}/\"\n---\n{% for p in pagination.items %}{{ h.up(p.data.title) }}{{ p.templateContent | safe }}{% endfor %}".into(),
        ),
    ];
    for i in 0..60 {
        files.push((
            format!("src/posts/p{i}.njk"),
            format!("---\ntitle: post {i}\n---\n{{{{ shout }}}}"),
        ));
    }
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let (o, t) = same_every_run(&refs, 3);
    assert!(o.status.success(), "{}", text(&o));
    assert!(written(&t, "list/2/index.html").unwrap().contains("POST"));
}

#[test]
fn a_key_order_changed_and_restored_between_pages_is_refused() {
    if !has_node() {
        return;
    }
    // 11ty prints `ba` on b (a.njk's call moved `a` last); Brrrty's
    // templates list the keys as they loaded.
    let (o, t) = same_every_run(
        &[
            ("brrrty.config.rhai", ON),
            (
                "src/_data/h.js",
                "const list=[{a:1,b:2}]; module.exports={list, f1(){ const o=list[0]; const v=o.a; delete o.a; o.a=v; return \"\"; }, f2(){ const o=list[0]; const v=o.b; delete o.b; o.b=v; return \"\"; }};",
            ),
            ("src/a.njk", "{{ h.f1() }}"),
            (
                "src/b.njk",
                "{% for k, v in h.list[0] %}{{ k }}{% endfor %}",
            ),
            ("src/c.njk", "{{ h.f2() }}"),
        ],
        3,
    );
    assert_eq!(o.status.code(), Some(1), "{}", text(&o));
    assert!(text(&o).contains("js-data-impure"), "{}", text(&o));
    assert_eq!(written(&t, "b/index.html"), None);
}

/// Whether the worker can show Brrrty every file that loads (Node 22.15
/// and later): only then does it freeze the data files' values.
fn node_freezes() -> bool {
    Command::new("node")
        .args(["-p", "typeof require('node:module').registerHooks"])
        .output()
        .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).trim() == "function")
}

const TRACE: (&str, &str) = ("BRRRTY_JS_TRACE", "1");
const FROZEN: &str = "the data files' values are frozen";
const WALKED: &str = "the data files' values are walked after every call";

/// A site whose functions change nothing is built once, its data files'
/// values frozen: as an ES module, as CommonJS that says "use strict",
/// and as CommonJS that doesn't (loaded as strict, since that changes
/// nothing in it).
#[test]
fn a_site_that_changes_nothing_is_frozen_and_built_once() {
    if !has_node() || !node_freezes() {
        return;
    }
    let body = "{ title: 'Hi', list: [{ n: 1 }, { n: 2 }], up(s) { return String(s).toUpperCase() + this.title; }, count: () => list.length }";
    let log =
        "require('fs').appendFileSync(require('path').join(__dirname, '..', '..', 'loads'), 'x');";
    for (package, file) in [
        (
            r#"{"type":"module"}"#,
            format!(
                "import fs from 'node:fs';\nfs.appendFileSync(new URL('../../loads', import.meta.url), 'x');\nconst list = [{{ n: 1 }}, {{ n: 2 }}];\nexport default {body};"
            ),
        ),
        (
            "{}",
            format!(
                "'use strict';\n{log}\nconst list = [{{ n: 1 }}, {{ n: 2 }}];\nmodule.exports = {body};"
            ),
        ),
        (
            "{}",
            format!("{log}\nvar list = [{{ n: 1 }}, {{ n: 2 }}];\nmodule.exports = {body};"),
        ),
    ] {
        let t = site(&[
            ("brrrty.config.rhai", ON),
            ("package.json", package),
            ("src/_data/site.js", &file),
            (
                "src/index.njk",
                "{{ site.up('a') }} {{ site.count() }} {{ site.list | length }}",
            ),
        ]);
        let o = build(t.path(), &[], &[TRACE]);
        let out = text(&o);
        assert!(o.status.success(), "{out}");
        assert!(out.contains(FROZEN), "{file}\n{out}");
        assert!(!out.contains(WALKED), "{file}\n{out}");
        assert_eq!(written(&t, "index.html").as_deref(), Some("AHi 2 2"));
        // The build's own load, and one for each of the check's two workers.
        assert_eq!(
            fs::read_to_string(t.path().join("loads")).unwrap(),
            "xxx",
            "{file}"
        );
    }
}

/// A frozen build that meets a write is built again with the walk, which
/// refuses it as it always did; `BRRRTY_JS_EXPORTS=walk` gives the same
/// from the start.
#[test]
fn a_frozen_build_that_meets_a_write_is_decided_by_the_walk() {
    if !has_node() || !node_freezes() {
        return;
    }
    let files = [
        ("brrrty.config.rhai", ON),
        (
            "src/_data/h.js",
            "const list = [{ n: 1 }];\nmodule.exports = { list, push() { list.push({ n: 2 }); return ''; }, pop() { list.pop(); return ''; } };",
        ),
        // The list ends as it began, and no function shows it in between.
        ("src/a.njk", "{{ h.push() }}{{ h.pop() }}"),
        ("src/b.njk", "{{ h.list | length }}"),
    ];
    let t = site(&files);
    let o = build(t.path(), &[], &[TRACE]);
    let out = text(&o);
    assert_eq!(o.status.code(), Some(1), "{out}");
    assert!(out.contains(FROZEN) && out.contains(WALKED), "{out}");
    assert!(out.contains("js-data-impure"), "{out}");
    assert!(
        out.contains("changes the data src/_data/h.js gives"),
        "{out}"
    );
    assert_eq!(written(&t, "b/index.html"), None);

    let t = site(&files);
    let walked = build(t.path(), &[], &[TRACE, ("BRRRTY_JS_EXPORTS", "walk")]);
    let walked_out = text(&walked);
    assert_eq!(walked.status.code(), Some(1), "{walked_out}");
    assert!(!walked_out.contains(FROZEN), "{walked_out}");
    assert!(
        walked_out.contains("changes the data src/_data/h.js gives"),
        "{walked_out}"
    );
}

/// A CommonJS file with no "use strict" is loaded as strict when strict
/// mode changes nothing in it without a sound. What strict mode makes
/// loud (here an assignment to a name nothing declares, which makes a
/// global as written) sends the build back, and it is built as written.
#[test]
fn a_sloppy_file_that_strict_mode_would_stop_is_built_as_written() {
    if !has_node() || !node_freezes() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/_data/h.js",
            "module.exports = { list: [1], next() { counter = 5; return counter; } };",
        ),
        ("src/index.njk", "{{ h.next() }} {{ h.list | length }}"),
    ]);
    let o = build(t.path(), &[], &[TRACE]);
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    assert!(out.contains(FROZEN) && out.contains(WALKED), "{out}");
    assert_eq!(written(&t, "index.html").as_deref(), Some("5 1"));
}

/// The freeze and the walk agree on builds neither refuses: the same
/// pages, byte for byte.
#[test]
fn the_freeze_and_the_walk_write_the_same_pages() {
    if !has_node() || !node_freezes() {
        return;
    }
    let mut files: Vec<(String, String)> = vec![
        ("brrrty.config.rhai".into(), ON.into()),
        (
            "src/_data/site.js".into(),
            "const posts = []; for (let i = 0; i < 50; i++) posts.push({ id: i, title: 'Post ' + i, tags: ['t' + (i % 3)] });\nmodule.exports = { posts, when: new Date(86400000), label(p) { return p.title.toUpperCase() + ' #' + p.id; }, byTag(t) { return posts.filter((p) => p.tags.includes(t)).length; } };".into(),
        ),
        (
            "src/posts/posts.11tydata.js".into(),
            "module.exports = { eleventyComputed: { shout: (d) => d.title + '!', permalink: (d) => '/p/' + d.page.fileSlug + '/' } };".into(),
        ),
        (
            "src/item.11ty.js".into(),
            "module.exports = { data: { pagination: { data: 'site.posts', size: 1, alias: 'post' }, permalink: (d) => '/item/' + d.post.id + '/' }, render(d) { return '<p>' + d.post.title + ' of ' + d.site.posts.length + ' ' + this.slugify(d.post.title) + '</p>'; } };".into(),
        ),
    ];
    for i in 0..12 {
        files.push((
            format!("src/posts/p{i}.njk"),
            format!(
                "---\ntitle: post {i}\n---\n{{{{ shout }}}} {{{{ site.label(site.posts[{i}]) }}}} {{{{ site.byTag('t1') }}}} {{{{ site.when | dump }}}}"
            ),
        ));
    }
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let pages = |env: &[(&str, &str)]| {
        let t = site(&refs);
        let o = build(t.path(), &[], env);
        let out = text(&o);
        assert!(o.status.success(), "{out}");
        let mut pages = Vec::new();
        let mut dirs = vec![t.path().join("_site")];
        while let Some(dir) = dirs.pop() {
            for e in fs::read_dir(&dir).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    dirs.push(p);
                } else {
                    let rel = p.strip_prefix(t.path()).unwrap().to_path_buf();
                    pages.push((rel, fs::read(&p).unwrap()));
                }
            }
        }
        pages.sort();
        (out, pages)
    };
    let (frozen_out, frozen) = pages(&[TRACE]);
    let (walked_out, walked) = pages(&[TRACE, ("BRRRTY_JS_EXPORTS", "walk")]);
    assert!(frozen_out.contains(FROZEN), "{frozen_out}");
    assert!(walked_out.contains(WALKED), "{walked_out}");
    assert_eq!(frozen.len(), 62);
    assert_eq!(frozen, walked);
}

/// A site that throws (and catches) errors by the hundred: the worker
/// stops watching each one, and the build runs again walking, where an
/// error costs what it costs in 11ty. The pages are the same. (The functions count their calls, or
/// they would be proven to use only their arguments, and not watched.)
#[test]
fn a_site_that_throws_a_lot_is_walked_instead_of_watched() {
    if !has_node() || !node_freezes() {
        return;
    }
    let mut files = vec![
        ("brrrty.config.rhai".to_string(), ON.to_string()),
        (
            "src/_data/f.js".to_string(),
            "'use strict';\nlet calls = 0;\nmodule.exports = { tryParse(x) { calls++; let n = 0; for (let i = 0; i < 60; i++) { try { JSON.parse('{'); } catch (e) { n++; } } return x + ':' + n; } };".to_string(),
        ),
    ];
    for i in 0..12 {
        files.push((
            format!("src/p{i}.njk"),
            format!("{{{{ f.tryParse({i}) }}}}"),
        ));
    }
    let files: Vec<(&str, &str)> = files
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let t = site(&files);
    let o = build(t.path(), &[], &[TRACE]);
    let out = text(&o);
    assert_eq!(o.status.code(), Some(0), "{out}");
    assert!(out.contains(FROZEN), "{out}");
    assert!(
        out.contains(
            "throws more than 500 errors, and watching each one costs more than walking the data"
        ),
        "{out}"
    );
    assert_eq!(written(&t, "p7/index.html").as_deref(), Some("7:60"));

    // One error in every call is the same site, seen sooner.
    let mut each = vec![
        ("brrrty.config.rhai".to_string(), ON.to_string()),
        (
            "src/_data/f.js".to_string(),
            "'use strict';\nlet calls = 0;\nmodule.exports = { tryParse(x) { calls++; try { JSON.parse('{'); } catch (e) { return x + ':caught'; } } };".to_string(),
        ),
    ];
    for i in 0..130 {
        each.push((
            format!("src/q{i}.njk"),
            format!("{{{{ f.tryParse({i}) }}}}"),
        ));
    }
    let each: Vec<(&str, &str)> = each.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let t = site(&each);
    let o = build(t.path(), &[], &[TRACE]);
    let out = text(&o);
    assert_eq!(o.status.code(), Some(0), "{out}");
    assert!(
        out.contains("throws an error in each of 100 requests in a row"),
        "{out}"
    );
    assert_eq!(written(&t, "q7/index.html").as_deref(), Some("7:caught"));

    // A few errors are watched, and the build stays frozen.
    let t = site(&files[..4]);
    let o = build(t.path(), &[], &[TRACE]);
    let out = text(&o);
    assert_eq!(o.status.code(), Some(0), "{out}");
    assert!(out.contains(FROZEN) && !out.contains(WALKED), "{out}");
}

/// The replay check loads the data files again, several in one request,
/// and a load may take as long as it took the first time: a slow data
/// file isn't a stuck worker. (The least a request is allowed is 2 min;
/// the test sets a floor that makes it 1.2 s, so that a file slower than
/// that shows it.)
#[test]
fn a_slow_data_file_loads_again_in_the_replay_check() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/_data/slow.js",
            "Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 1300);\nmodule.exports = { f: () => 'done' };",
        ),
        ("src/a.njk", "{{ slow.f() }}"),
    ]);
    let o = build(t.path(), &[], &[("BRRRTY_JS_REPLAY_FLOOR_MS", "100")]);
    let out = text(&o);
    assert_eq!(o.status.code(), Some(0), "{out}");
    assert_eq!(written(&t, "a/index.html").as_deref(), Some("done"));
}

/// The replay check's orders are made from the order Node ran the calls
/// in, which is not the order the render threads took their replies in.
/// Two pages that call a counter are built the same every time, whichever
/// thread was first to its reply: built 200 times, with more pages than
/// threads so that the replies race.
#[test]
fn a_counter_builds_the_same_every_time_however_the_threads_race() {
    if !has_node() {
        return;
    }
    let mut files: Vec<(String, String)> = vec![
        ("brrrty.config.rhai".into(), ON.into()),
        (
            "src/_data/ids.js".into(),
            "let n = 0;\nmodule.exports = {\n  next: () => ++n,\n};\n".into(),
        ),
    ];
    for name in ["a", "b"] {
        files.push((format!("src/{name}.njk"), "{{ ids.next() }}".into()));
    }
    let files: Vec<(&str, &str)> = files
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let passed = std::sync::Mutex::new(Vec::new());
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..8 {
            s.spawn(|| {
                while next.fetch_add(1, std::sync::atomic::Ordering::SeqCst) < 200 {
                    let t = site(&files);
                    let o = build(t.path(), &[], &[]);
                    let out = text(&o);
                    if !o.status.success()
                        || written(&t, "a/index.html").as_deref() != Some("1")
                        || written(&t, "b/index.html").as_deref() != Some("2")
                    {
                        passed.lock().unwrap().push(format!(
                            "a={:?} b={:?}\n{out}",
                            written(&t, "a/index.html"),
                            written(&t, "b/index.html")
                        ));
                    }
                }
            });
        }
    });
    let passed = passed.into_inner().unwrap();
    assert!(
        passed.is_empty(),
        "{} of 200 builds were not 1 and 2; the first:\n{}",
        passed.len(),
        passed[0]
    );
}

/// `--no-order-check` and `config.set_order_check(false)` build a site
/// without running its JavaScript again in other orders: the counter two
/// pages share is built, where the check refuses it, and the build says
/// what it skipped. `brrrty doctor` runs the check whichever is set.
#[test]
fn the_order_check_can_be_skipped_and_doctor_still_runs_it() {
    if !has_node() {
        return;
    }
    let counter = [
        (
            "src/_data/ids.js",
            "let n = 0;\nmodule.exports = {\n  next: () => ++n,\n};\n",
        ),
        ("src/a.njk", "{{ ids.next() }}"),
        ("src/b.njk", "{{ ids.next() }}"),
    ];
    let with_config = |config: &'static str| {
        let mut files = vec![("brrrty.config.rhai", config)];
        files.extend(counter);
        site(&files)
    };
    let skipped = "The order check was skipped";
    let pages = |t: &tempfile::TempDir| {
        let mut both = [written(t, "a/index.html"), written(t, "b/index.html")];
        both.sort();
        both
    };
    let one_and_two = [Some("1".to_string()), Some("2".to_string())];

    // Checked, as always: the check finds the counter depends on the
    // order, the pages are built one at a time in 11ty's order, and the
    // check passes there.
    let t = with_config(ON);
    let o = build(t.path(), &[], &[]);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    assert!(!text(&o).contains(skipped), "{}", text(&o));
    assert_eq!(pages(&t), one_and_two);

    // The flag.
    let t = with_config(ON);
    let o = build(t.path(), &["--no-order-check"], &[]);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    assert!(text(&o).contains(skipped), "{}", text(&o));
    assert_eq!(pages(&t), one_and_two);

    // The config.
    let off = "config.set_js_data(\"node\");\nconfig.set_order_check(false);\n";
    let t = with_config(off);
    let o = build(t.path(), &[], &[]);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    assert!(text(&o).contains(skipped), "{}", text(&o));
    assert_eq!(pages(&t), one_and_two);

    // Doctor checks either way, and writes nothing.
    for config in [ON, off] {
        let t = with_config(config);
        let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
            .current_dir(t.path())
            .args(["doctor", "--input", "src"])
            .env_remove("BRRRTY_NODE")
            .env("BRRRTY_JS_EXPORTS", "freeze")
            .output()
            .expect("run brrrty doctor");
        let out = text(&o);
        assert!(!out.contains(skipped), "{out}");
        assert!(!out.contains("js-data-impure"), "{out}");
        assert!(out.contains("All 2 pages will build"), "{out}");
    }
}
/// Requests go to Node ahead of its replies, a shared value's definition
/// with them. When a call changes the data, the worker forgets every
/// value it kept, and Brrrty hears of it only with that call's reply: a
/// definition written in between may refer to a value that is gone.
/// That is no fault of the protocol (the request that follows it is told
/// the value is stale, and is sent again), and the build ends with the
/// site's problem, the function that changed its data, not with a
/// stopped worker.
///
/// Here the changing call takes a while (a fixed sleep, not a CPU loop,
/// so a slow runner cannot stretch it past the replay check's limit), and the other pages meanwhile
/// define `site`, which refers to `site.o` as an earlier call defined
/// it. Without the fix about four builds in ten ended with "the worker
/// refused a request: definition 12: no kept value 1".
#[test]
fn a_definition_written_before_brrrty_hears_of_a_change_is_not_a_protocol_error() {
    if !has_node() {
        return;
    }
    let mut files: Vec<(String, String)> = vec![
        ("brrrty.config.rhai".into(), ON.into()),
        (
            "src/_data/site.json".into(),
            r#"{"o":{"k":1},"list":[{"n":1},{"n":2}]}"#.into(),
        ),
        (
            "src/_data/h.js".into(),
            "module.exports = {\n  key(o) { return o.k; },\n  size(s) { return s.list.length; },\n  poke(o) { Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 400); o.k = 2; return \"\"; },\n};\n".into(),
        ),
        ("src/p0.njk".into(), "{{ h.poke(site.o) }}".into()),
    ];
    for i in 1..=20 {
        files.push((
            format!("src/y{i}.njk"),
            "{{ h.key(site.o) }}/{{ h.size(site) }}".into(),
        ));
    }
    let files: Vec<(&str, &str)> = files
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let t = site(&files);
    for run in 0..12 {
        let o = build(t.path(), &[], &[]);
        let out = text(&o);
        assert_eq!(o.status.code(), Some(1), "run {run}: {out}");
        assert!(!out.contains("no kept value"), "run {run}: {out}");
        assert!(!out.contains("JavaScript data stopped"), "run {run}: {out}");
        assert!(
            out.contains("the function `poke`") && out.contains("changes the data it is given"),
            "run {run}: {out}"
        );
    }
}

/// A result that only shows when one page's call comes after both of the
/// others': `x` gets its `X` when `c` and `d` ran before it, as they do
/// in 11ty (it reaches a page with a layout last) and in name order. A
/// build that happens to run c, x, d agrees with its own reverse
/// (d, x, c), and the replay one page at a time in name order is what
/// shows the difference: the build is refused whatever order its threads
/// took.
#[test]
fn a_result_two_orders_agree_on_is_built_as_11ty_does_every_time() {
    if !has_node() {
        return;
    }
    let files = [
        ("brrrty.config.rhai", ON),
        (
            "src/_data/h.js",
            "\"use strict\";\nconst seen = [];\nmodule.exports = { f(name) { const before = seen.slice().sort().join(\"\"); seen.push(name); return name === \"x\" && before === \"cd\" ? \"X\" : \"-\"; } };\n",
        ),
        ("src/_includes/base.njk", "B{{ content | safe }}"),
        (
            "src/c.html",
            "---\ntemplateEngineOverride: njk\n---\n{{ h.f(\"c\") }}",
        ),
        ("src/d.njk", "{{ h.f(\"d\") }}"),
        ("src/x.njk", "---\nlayout: base.njk\n---\n{{ h.f(\"x\") }}"),
    ];
    let t = site(&files);
    for run in 0..30 {
        let o = build(t.path(), &[], &[]);
        let out = text(&o);
        assert_eq!(o.status.code(), Some(0), "run {run}: {out}");
        assert_eq!(
            fs::read_to_string(t.path().join("_site/x/index.html")).unwrap(),
            "BX",
            "run {run}: {out}"
        );
    }
}

#[test]
fn a_data_schema_that_passes_builds_the_pages_and_its_result_is_ignored() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/_data/eleventyDataSchema.js",
            "module.exports = function () { return async (data) => { if (typeof data.title !== 'string') throw new Error('title required'); }; };",
        ),
        ("src/index.njk", "---\ntitle: Hi\n---\n{{ title }}"),
    ]);
    let o = build(t.path(), &[], &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "Hi"
    );
}

#[test]
fn a_data_schema_that_throws_names_the_page_and_carries_the_message() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/_data/eleventyDataSchema.js",
            "module.exports = function () { return (data) => { if (typeof data.title !== 'string') throw new Error('title required'); }; };",
        ),
        ("src/good.njk", "---\ntitle: Hi\n---\n{{ title }}"),
        ("src/bad.njk", "no title"),
    ]);
    let o = build(t.path(), &[], &[]);
    assert!(!o.status.success(), "{}", text(&o));
    let out = text(&o);
    assert!(out.contains("title required"), "{out}");
    assert!(out.contains("src/bad.njk"), "{out}");
    assert!(out.contains("eleventyDataSchema"), "{out}");
    assert!(!out.contains("can't cross"), "{out}");
}

#[test]
fn js_front_matter_runs_in_node_for_pages_and_layouts() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/_includes/base.njk",
            "---js\nconst tag = \"L\";\n---\n[{{ tag }}|{{ title }}] {{ content | safe }}",
        ),
        (
            "src/a.md",
            "---js\nconst title = \"T\";\nconst layout = \"base.njk\";\nfunction twice(n) { return n * 2; }\nconst n = twice(21);\n---\n# {{ title }} {{ n }}\n",
        ),
        (
            "src/b.md",
            "---js\n{ title: \"Obj\", permalink: \"/b.html\" }\n---\nb {{ title }}\n",
        ),
        (
            "src/draft.md",
            "---js\nconst permalink = false;\n---\nnever\n",
        ),
        (
            "src/c.md",
            "--- javascript\nconst title = \"C\";\n---\n{{ title }}\n",
        ),
    ]);
    let o = build(t.path(), &[], &[]);
    assert!(o.status.success(), "{}", text(&o));
    let read = |p: &str| fs::read_to_string(t.path().join("_site").join(p)).unwrap();
    assert_eq!(read("a/index.html"), "[L|T] <h1>T 42</h1>\n");
    assert_eq!(read("b.html"), "<p>b Obj</p>\n");
    assert_eq!(read("c/index.html"), "<p>C</p>\n");
    assert!(!t.path().join("_site/draft").exists());
}

#[test]
fn js_front_matter_that_throws_names_the_file() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        ("src/a.md", "---js\nthrow new Error(\"boom\");\n---\nx\n"),
        ("src/ok.md", "ok\n"),
    ]);
    let o = build(t.path(), &[], &[]);
    let out = text(&o);
    assert!(!o.status.success(), "{out}");
    assert!(out.contains("a.md") && out.contains("boom"), "{out}");
    assert!(t.path().join("_site/ok/index.html").exists());
}

#[test]
fn js_front_matter_is_per_file_with_11tys_input_path_and_imports() {
    if !has_node() {
        return;
    }
    let same = "---js\nconst where = page.inputPath;\n---\n{{ where }}\n";
    let t = site(&[
        ("brrrty.config.rhai", ON),
        ("src/a.md", same),
        ("src/b.md", same),
        (
            "src/i.md",
            "---js\nimport path from \"node:path\";\nimport { sep as s } from \"node:path\";\nconst base = path.basename(\"x/y.txt\") + s;\n---\n{{ base }}\n",
        ),
        (
            "src/lay.md",
            "---js\nconst layout = \"base.11ty.js\";\n---\nbody\n",
        ),
        (
            "src/_includes/base.11ty.js",
            "module.exports = (d) => `[JS ${d.content}]`;\n",
        ),
    ]);
    let o = build(t.path(), &[], &[]);
    assert!(o.status.success(), "{}", text(&o));
    let read = |p: &str| fs::read_to_string(t.path().join("_site").join(p)).unwrap();
    assert_eq!(read("a/index.html"), "<p>./src/a.md</p>\n");
    assert_eq!(read("b/index.html"), "<p>./src/b.md</p>\n");
    assert_eq!(read("i/index.html"), "<p>y.txt/</p>\n");
    assert!(
        read("lay/index.html").contains("[JS "),
        "{}",
        read("lay/index.html")
    );
}

#[test]
fn js_front_matter_error_line_is_the_files_line() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/a.md",
            "---js\nconst a = 1;\nthrow new Error(\"boom\");\n---\nx\n",
        ),
    ]);
    let o = build(t.path(), &[], &[]);
    let out = text(&o);
    assert!(!o.status.success(), "{out}");
    assert!(out.contains("a.md:3"), "{out}");
}

#[test]
fn js_front_matter_relative_import_resolves_from_the_project_root() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        ("v.mjs", "export default \"root\";\n"),
        ("src/posts/v.mjs", "export default \"page-dir\";\n"),
        (
            "src/posts/a.md",
            "---js\nimport v from \"./v.mjs\";\n---\n{{ v }}\n",
        ),
    ]);
    let o = build(t.path(), &[], &[]);
    assert!(o.status.success(), "{}", text(&o));
    let got = fs::read_to_string(t.path().join("_site/posts/a/index.html")).unwrap();
    assert_eq!(got, "<p>root</p>\n");
}

#[test]
fn js_front_matter_input_path_matches_pages_with_input_outside_the_root() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("proj/brrrty.config.rhai", ON),
        (
            "x/b.md",
            "---js\nconst w = page.inputPath;\n---\n{{ w }} / {{ page.inputPath }}\n",
        ),
    ]);
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_brrrty"));
    let o = cmd
        .current_dir(t.path().join("proj"))
        .args(["build", "--input", "../x"])
        .env_remove("BRRRTY_NODE")
        .env("BRRRTY_JS_EXPORTS", "freeze")
        .output()
        .expect("run brrrty");
    assert!(o.status.success(), "{}", text(&o));
    let got = fs::read_to_string(t.path().join("proj/_site/b/index.html")).unwrap();
    assert_eq!(got, "<p>../x/b.md / ../x/b.md</p>\n");
}

#[test]
fn js_front_matter_bare_import_resolves_from_the_projects_node_modules() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "node_modules/fakepkg/package.json",
            "{\"name\":\"fakepkg\",\"type\":\"module\",\"exports\":{\".\":{\"import\":\"./index.js\"},\"./sub\":\"./sub.js\"}}",
        ),
        (
            "node_modules/fakepkg/index.js",
            "export default \"pkg-ok\";\nexport const n = 2;\n",
        ),
        (
            "node_modules/fakepkg/sub.js",
            "export default \"sub-ok\";\n",
        ),
        (
            "src/posts/a.md",
            "---js\nimport v, { n } from \"fakepkg\";\nimport s from \"fakepkg/sub\";\nconst all = v + n + s;\n---\n{{ all }}\n",
        ),
    ]);
    let o = build(t.path(), &[], &[]);
    assert!(o.status.success(), "{}", text(&o));
    let got = fs::read_to_string(t.path().join("_site/posts/a/index.html")).unwrap();
    assert_eq!(got, "<p>pkg-ok2sub-ok</p>\n");
}

#[test]
fn js_front_matter_missing_package_names_the_file_and_line() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/a.md",
            "---js\nconst a = 1;\nimport v from \"nopkg-here\";\n---\nx\n",
        ),
    ]);
    let o = build(t.path(), &[], &[]);
    let out = text(&o);
    assert!(!o.status.success(), "{out}");
    assert!(
        out.contains("a.md:3") && out.contains("nopkg-here"),
        "{out}"
    );
    assert!(!out.contains("brrrty-worker-source"), "{out}");
}

#[test]
fn js_front_matter_import_uses_the_most_specific_exports_pattern() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "node_modules/p/package.json",
            "{\"name\":\"p\",\"type\":\"module\",\"exports\":{\"./*\":\"./dist/*.js\",\"./lib/*\":\"./lib/*.js\"}}",
        ),
        (
            "node_modules/p/dist/lib/x.js",
            "export default \"dist-lib-x\";\n",
        ),
        ("node_modules/p/lib/x.js", "export default \"lib-x\";\n"),
        (
            "src/a.md",
            "---js\nimport v from \"p/lib/x\";\n---\n{{ v }}\n",
        ),
    ]);
    let o = build(t.path(), &[], &[]);
    assert!(o.status.success(), "{}", text(&o));
    let got = fs::read_to_string(t.path().join("_site/a/index.html")).unwrap();
    assert_eq!(got, "<p>lib-x</p>\n");
}

#[test]
fn js_front_matter_absolute_and_file_url_imports_still_work() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        ("helpers/h.mjs", "export default \"helper\";\n"),
    ]);
    let abs = t.path().join("helpers/h.mjs");
    let abs = abs.to_string_lossy().to_string();
    fs::create_dir_all(t.path().join("src")).unwrap();
    fs::write(
        t.path().join("src/a.md"),
        format!(
            "---js\nimport a from \"{abs}\";\nimport b from \"file://{abs}\";\n---\n{{{{ a }}}}{{{{ b }}}}\n"
        ),
    )
    .unwrap();
    let o = build(t.path(), &[], &[]);
    assert!(o.status.success(), "{}", text(&o));
    let got = fs::read_to_string(t.path().join("_site/a/index.html")).unwrap();
    assert_eq!(got, "<p>helperhelper</p>\n");
}

#[test]
fn js_front_matter_import_supports_package_imports_and_self_reference() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "package.json",
            "{\"name\":\"site\",\"type\":\"module\",\"imports\":{\"#h\":\"./helpers/h.js\"},\"exports\":{\"./h\":\"./helpers/h.js\"}}",
        ),
        ("helpers/h.js", "export default \"h\";\n"),
        (
            "src/a.md",
            "---js\nimport a from \"#h\";\nimport b from \"site/h\";\n---\n{{ a }}{{ b }}\n",
        ),
    ]);
    let o = build(t.path(), &[], &[]);
    assert!(o.status.success(), "{}", text(&o));
    let got = fs::read_to_string(t.path().join("_site/a/index.html")).unwrap();
    assert_eq!(got, "<p>hh</p>\n");
}

/// Data files with a lot in them: the walk that looks for a function
/// changing them costs more with every value, and a page that calls a
/// function hundreds of times used to pay it after every call (a site with
/// 2200 pages and a 2200-entry data file took half an hour). The walks are
/// now a share of the build's time, not one per call.
/// (`f` reads `rows`, or it would be proven to use only its arguments, and never followed by a walk.)
const BIG_DATA: &str = "const rows = [];\nfor (let i = 0; i < 6000; i++) rows.push({ a: i, b: 'x' + i, c: [i, i + 1], d: { e: i } });\nmodule.exports = { rows, f(i) { return i + rows.length - 5999; }, poke(i) { if (i === 350) rows[0].a = -1; return i; } };\n";
const MANY_CALLS: &str = "{% for i in range(0, 400) %}{{ d.f(i) }}{% endfor %}";

#[test]
fn a_big_data_file_is_not_walked_after_every_call() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        ("src/_data/d.js", BIG_DATA),
        ("src/a.njk", MANY_CALLS),
    ]);
    let o = build(t.path(), &[], &[TRACE, ("BRRRTY_JS_EXPORTS", "walk")]);
    let out = text(&o);
    assert_eq!(o.status.code(), Some(0), "{out}");
    let (walked, calls) = walks(&out);
    assert!(calls >= 400, "{out}");
    assert!(
        walked * 2 <= calls,
        "walked {walked} times for {calls} calls"
    );
}

/// How often the values were walked, and for how many calls, from the trace.
fn walks(out: &str) -> (u64, u64) {
    let line = out
        .lines()
        .find(|l| l.contains("values were walked"))
        .unwrap_or_else(|| panic!("no walk count in the trace:\n{out}"));
    let n: Vec<u64> = line
        .split(|c: char| !c.is_ascii_digit())
        .filter_map(|w| w.parse().ok())
        .collect();
    (n[0], n[1])
}

/// In a build that takes long, the walks take a smaller share of the time than in a short one: a
/// site whose pages keep Node busy for a minute paid a tenth of it for them (#909). `f` takes 5 ms,
/// and a walk of this data about as long. The first calls of a function are still followed by a
/// walk, however late in the build they come.
#[test]
fn the_walks_take_a_smaller_share_of_a_long_build() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/_data/d.js",
            "const rows = [];\nfor (let i = 0; i < 60000; i++) rows.push({ a: i, b: 'x' + i, c: [i, i + 1], d: { e: i } });\nmodule.exports = { rows, f(i) { Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 5); return i + 1; } };\n",
        ),
        (
            "src/a.njk",
            "{% for i in range(0, 900) %}{{ d.f(i) }}{% endfor %}",
        ),
    ]);
    let o = build(t.path(), &[], &[TRACE, ("BRRRTY_JS_EXPORTS", "walk")]);
    let out = text(&o);
    assert_eq!(o.status.code(), Some(0), "{out}");
    let (ms, since) = walk_ms(&out);
    assert!(since >= 4500, "the calls took {since} ms");
    assert!(ms * 100 <= since * 12, "{ms} ms of walks in {since} ms");
}

/// A function that a long build comes to late, when the walks have had their time, is looked at as
/// closely as an early one: `add`'s change is found though the next call takes it back (#909).
#[test]
fn a_change_late_in_a_long_build_is_found_though_it_is_undone() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/_data/d.js",
            "const rows = [];\nfor (let i = 0; i < 60000; i++) rows.push({ a: i, b: 'x' + i, c: [i, i + 1], d: { e: i } });\nmodule.exports = { rows, f(i) { Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 5); return i + 1; }, add() { rows.push(1); return ''; }, count() { return rows.length; }, take() { rows.pop(); return ''; } };\n",
        ),
        (
            "src/a.njk",
            "{% for i in range(0, 700) %}{{ d.f(i) }}{% endfor %}{{ d.add() }}[{{ d.count() }}]{{ d.take() }}",
        ),
    ]);
    let o = build(t.path(), &[], &[TRACE, ("BRRRTY_JS_EXPORTS", "walk")]);
    let out = text(&o);
    assert_eq!(o.status.code(), Some(1), "{out}");
    assert!(
        out.contains("changes the data src/_data/d.js gives"),
        "{out}"
    );
}

/// A change that no walk came after until the end of the build gets the error a walk after the call
/// gives: which function, and what to do instead (#909).
#[test]
fn a_change_found_at_the_end_of_the_build_names_the_function() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/_data/d.js",
            "const rows = [];\nfor (let i = 0; i < 60000; i++) rows.push({ a: i, b: 'x' + i, c: [i, i + 1], d: { e: i } });\nlet n = 0;\nmodule.exports = { rows, f(i) { Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 5); if (++n === 700) rows.push(1); return i + 1; } };\n",
        ),
        (
            "src/a.njk",
            "{% for i in range(0, 700) %}{{ d.f(i) }}{% endfor %}",
        ),
    ]);
    let o = build(t.path(), &[], &[TRACE, ("BRRRTY_JS_EXPORTS", "walk")]);
    let out = text(&o);
    assert_eq!(o.status.code(), Some(1), "{out}");
    // The message is wrapped to the terminal's width.
    let flat = out.replace('│', " ");
    let flat = flat.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        flat.contains("changes the data src/_data/d.js gives (an `all.sort()`, a `list.push()`"),
        "{out}"
    );
    assert!(
        flat.contains("the function `f` (src/_data/d.js:4:"),
        "{out}"
    );
}

/// The first calls of a custom extension's `compile` are looked at as closely when another
/// extension's came before: `late` changes the data and takes it back, after `soon` had its first
/// calls and the walks their time (#909).
#[test]
fn a_late_extensions_compile_is_walked_after_though_another_extension_had_calls() {
    if !has_node() {
        return;
    }
    // `late` waits for `soon`'s calls: 11ty's order says nothing about which come first here.
    let config = r#"const { rows } = require("./src/_data/d.js");
const wait = () => Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 5);
let soon = 0;
module.exports = (c) => {
  c.addTemplateFormats(["soon", "late"]);
  c.addExtension("soon", { compile: (s) => () => { if (s.startsWith("soon")) { wait(); soon++; } return s; } });
  c.addExtension("late", {
    compile: (s) => async () => {
      for (let i = 0; s === "late add" && soon < 700 && i < 2000; i++) await new Promise((r) => setTimeout(r, 5));
      if (s === "late add") rows.push(1);
      if (s === "late take") rows.pop();
      return s;
    },
  });
};
"#;
    let soon: String = (0..350).map(|i| format!("  k{i}: soon {i}\n")).collect();
    let soon = format!("---\ndate: 2020-01-01\neleventyComputed:\n{soon}---\nx");
    let t = site(&[
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        ("eleventy.config.js", config),
        (
            "src/_data/d.js",
            "const rows = [];\nfor (let i = 0; i < 60000; i++) rows.push({ a: i, b: 'x' + i, c: [i, i + 1], d: { e: i } });\nmodule.exports = { rows };\n",
        ),
        ("src/a.soon", &soon),
        (
            "src/b.late",
            "---\ndate: 2021-01-01\neleventyComputed:\n  k1: late add\n  k2: late take\n---\nx",
        ),
    ]);
    let o = build(t.path(), &[], &[TRACE, ("BRRRTY_JS_EXPORTS", "walk")]);
    let out = text(&o);
    assert_eq!(o.status.code(), Some(1), "{out}");
    assert!(
        out.contains("changes the data src/_data/d.js gives"),
        "{out}"
    );
}

/// How long the walks took, and the time since the first call, in milliseconds, from the trace.
fn walk_ms(out: &str) -> (u64, u64) {
    let line = out
        .lines()
        .find(|l| l.contains("the walks took"))
        .unwrap_or_else(|| panic!("no walk time in the trace:\n{out}"));
    let n: Vec<u64> = line
        .split(|c: char| !c.is_ascii_digit())
        .filter_map(|w| w.parse().ok())
        .collect();
    (n[0], n[1])
}

/// Walking a long list costs little more than comparing its items: listing
/// its keys, a string for each index, cost many times that (#909). Each call
/// here takes 5 ms, so the walks' share of the time is 1 ms a call: enough
/// for a walk after most calls, where listing the keys left one in several.
#[test]
fn a_long_list_is_cheap_to_walk() {
    if !has_node() {
        return;
    }
    if node_version::older_than(
        22,
        15,
        "what walks cost on an older Node was never measured, and they are spaced by their cost",
    ) {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/_data/d.js",
            "const nums = Array.from({ length: 100000 }, (_, i) => i * 2);\nmodule.exports = { nums, f(i) { Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 5); return i + 1; } };\n",
        ),
        (
            "src/a.njk",
            "{% for i in range(0, 100) %}{{ d.f(i) }}{% endfor %}",
        ),
    ]);
    let o = build(t.path(), &[], &[TRACE, ("BRRRTY_JS_EXPORTS", "walk")]);
    let out = text(&o);
    assert_eq!(o.status.code(), Some(0), "{out}");
    let (walked, calls) = walks(&out);
    assert!(calls >= 100, "{out}");
    assert!(
        walked * 2 >= calls,
        "walked {walked} times for {calls} calls"
    );
}

/// A long list with a gap and a key that isn't an index has as many keys as
/// items. Deleting that key is still a change, though another call puts it
/// back before the build ends (#909).
#[test]
fn a_key_deleted_from_a_long_list_with_a_gap_stops_the_build() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/_data/d.js",
            "const list = Array.from({ length: 16 }, (_, i) => i);\ndelete list[3];\nlist.total = 5;\nmodule.exports = { list, f() { delete list.total; return ''; }, g() { list.total = 5; return ''; }, t() { return String(list.total); } };\n",
        ),
        ("src/a.njk", "{{ d.f() }}[{{ d.t() }}]{{ d.g() }}"),
    ]);
    let o = build(t.path(), &[], &[("BRRRTY_JS_EXPORTS", "walk")]);
    let out = text(&o);
    assert_eq!(o.status.code(), Some(1), "{out}");
    assert!(out.contains("changes the data"), "{out}");
}

/// What the walk has to notice besides changed values: in a long list, a key
/// that isn't an index and a gap where an `undefined` was; in an object, a
/// key more or less, whatever its value, and the keys in another order.
#[test]
fn a_change_of_keys_in_a_walked_value_stops_the_build() {
    if !has_node() {
        return;
    }
    for change in [
        "list.extra = 1",
        "list.extra = undefined",
        "delete list[5]",
        "item.extra = undefined",
        "delete item.none",
        "delete item.a, item.a = 1",
        "bare.extra = undefined",
        "delete bare.none",
    ] {
        let data = format!(
            "const list = Array.from({{ length: 40 }}, (_, i) => (i === 5 ? undefined : {{ i }}));\nconst item = {{ a: 1, n: NaN, none: undefined }};\nconst bare = Object.assign(Object.create(null), {{ a: 1, none: undefined }});\nmodule.exports = {{ list, item, bare, f() {{ {change}; return 1; }}, same() {{ return 2; }} }};\n"
        );
        for (call, code) in [("same", 0), ("f", 1)] {
            let page = format!("{{{{ d.{call}() }}}}");
            let t = site(&[
                ("brrrty.config.rhai", ON),
                ("src/_data/d.js", &data),
                ("src/a.njk", &page),
            ]);
            let o = build(t.path(), &[], &[("BRRRTY_JS_EXPORTS", "walk")]);
            let out = text(&o);
            assert_eq!(o.status.code(), Some(code), "{change}, {call}: {out}");
            assert_eq!(
                out.contains("changes the data src/_data/d.js gives"),
                code == 1,
                "{change}, {call}: {out}"
            );
        }
    }
}

/// A change the walk was not run for is still found: by a later walk, or at
/// the end of the build, and the build stops either way.
#[test]
fn a_change_between_walks_of_a_big_data_file_still_stops_the_build() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        ("src/_data/d.js", BIG_DATA),
        (
            "src/a.njk",
            "{% for i in range(0, 400) %}{{ d.poke(i) }}{% endfor %}",
        ),
    ]);
    let o = build(t.path(), &[], &[("BRRRTY_JS_EXPORTS", "walk")]);
    let out = text(&o);
    assert_eq!(o.status.code(), Some(1), "{out}");
    assert!(
        out.contains("changes the data src/_data/d.js gives"),
        "{out}"
    );
    assert!(out.contains("js-data-impure"), "{out}");
    assert_eq!(written(&t, "a/index.html"), None);
}

#[test]
fn a_map_in_a_data_file_is_read_with_get_has_size_and_loops() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        ("package.json", "{\"type\":\"module\"}"),
        (
            "src/_data/meta.js",
            "export default { links: new Map([[\"a\", \"https://example.com/a\"], [\"b\", \"https://example.com/b\"]]) };",
        ),
        (
            "src/index.njk",
            "<p>{{ meta.links.get(\"a\") }}</p>|{{ meta.links.size }}|{% if meta.links.has(\"b\") %}yes{% endif %}|{% if not meta.links.has(\"z\") %}no{% endif %}|{{ meta.links.get(\"z\") }}|{% for k, v in meta.links %}{{ k }}={{ v }};{% endfor %}",
        ),
    ]);
    let o = build(t.path(), &[], &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "<p>https://example.com/a</p>|2|yes|no||a=https://example.com/a;b=https://example.com/b;"
    );
}

const MAP_DATA: &str = "export default { links: new Map([[\"a\", \"x1\"], [\"b\", \"x2\"]]) };";

fn map_site(name: &str, template: &str) -> tempfile::TempDir {
    site(&[
        ("brrrty.config.rhai", ON),
        ("package.json", "{\"type\":\"module\"}"),
        ("src/_data/meta.js", MAP_DATA),
        (name, template),
    ])
}

#[test]
fn liquid_reads_a_map_size_and_loops_over_its_entries() {
    if !has_node() {
        return;
    }
    let t = map_site(
        "src/index.liquid",
        "{{ meta.links.size }}|{% for x in meta.links %}[{{ x }}]{% endfor %}|{% if meta.links == empty %}e{% else %}n{% endif %}",
    );
    let o = build(t.path(), &[], &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "2|[ax1][bx2]|e"
    );
}

#[test]
fn nunjucks_length_of_a_map_is_its_size() {
    if !has_node() {
        return;
    }
    let t = map_site("src/index.njk", "{{ meta.links | length }}");
    let o = build(t.path(), &[], &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "2"
    );
}

/// A Map given to a filter Brrrty doesn't model must be refused, never
/// printed as an empty or wrong value.
#[test]
fn every_filter_given_a_map_matches_11ty_or_refuses() {
    if !has_node() {
        return;
    }
    // Filters whose result on a Map is checked against the engines' sources.
    let nunjucks_ok = ["length", "dump", "first", "join", "list", "default", "d"];
    let liquid_ok = ["size", "json", "jsonify", "default"];
    let nunjucks = [
        "abs",
        "batch(2)",
        "capitalize",
        "center",
        "dictsort",
        "escape",
        "e",
        "safe",
        "forceescape",
        "groupby('a')",
        "indent",
        "last",
        "lower",
        "upper",
        "nl2br",
        "random",
        "reject('x')",
        "select('x')",
        "rejectattr('x')",
        "selectattr('x')",
        "replace('a','b')",
        "reverse",
        "round",
        "slice(2)",
        "sort",
        "string",
        "striptags",
        "sum",
        "title",
        "trim",
        "truncate(3)",
        "urlencode",
        "urlize",
        "wordcount",
        "float",
        "int",
    ];
    let liquid = [
        "append: 'x'",
        "capitalize",
        "compact",
        "concat: a",
        "downcase",
        "escape",
        "first",
        "join",
        "last",
        "map: 'a'",
        "reverse",
        "sort",
        "sort_natural",
        "split: 'a'",
        "strip",
        "sum",
        "truncate: 3",
        "uniq",
        "upcase",
        "where: 'a'",
        "where: 'a', 'b'",
        "slice: 0",
        "url_encode",
        "newline_to_br",
        "strip_html",
        "plus: 1",
        "abs",
        "at_least: 1",
        "default: 'z'",
        "jsonify",
        "find: 'a', 'b'",
        "has: 'a', 'b'",
        "sample",
        "shuffle",
    ];
    let cases = nunjucks
        .iter()
        .map(|f| (*f, "njk", format!("{{{{ meta.links | {f} }}}}")))
        .chain(
            liquid
                .iter()
                .map(|f| (*f, "liquid", format!("{{{{ meta.links | {f} }}}}"))),
        );
    let mut silent = Vec::new();
    for (f, ext, tpl) in cases {
        let name = f.split(['(', ':']).next().unwrap();
        if (ext == "njk" && nunjucks_ok.contains(&name))
            || (ext == "liquid" && liquid_ok.contains(&name))
        {
            continue;
        }
        let t = map_site(&format!("src/index.{ext}"), &tpl);
        let o = build(t.path(), &[], &[]);
        if o.status.success() {
            silent.push(format!("{ext}: {f}"));
        }
    }
    assert!(silent.is_empty(), "built without refusing: {silent:?}");
}

const MAP_LIST_DATA: &str = "const m = new Map([[\"a\", \"x1\"], [\"b\", \"x2\"]]); export default { links: m, same: m, list: [new Map([[\"k\", 1]]), new Map([[\"k\", 1]])] };";

fn map_list_site(name: &str, template: &str) -> tempfile::TempDir {
    site(&[
        ("brrrty.config.rhai", ON),
        ("package.json", "{\"type\":\"module\"}"),
        ("src/_data/meta.js", MAP_LIST_DATA),
        (name, template),
    ])
}

fn built(t: &tempfile::TempDir) -> String {
    let o = build(t.path(), &[], &[]);
    assert!(o.status.success(), "{}", text(&o));
    fs::read_to_string(t.path().join("_site/index.html")).unwrap()
}

/// A Map is the same object as itself and as nothing else, in both engines
/// and in every identity path (`==`, `===`, `includes`, `uniq`).
#[test]
fn a_map_is_identical_to_itself_and_to_no_other_map() {
    if !has_node() {
        return;
    }
    let t = map_list_site(
        "src/index.njk",
        "{{ meta.links == meta.links }}|{{ meta.list[0] === meta.list[1] }}|{{ meta.links !== meta.links }}|{{ meta.list | length }}",
    );
    assert_eq!(built(&t), "true|false|false|2");
    let t = map_list_site(
        "src/index.liquid",
        "{% if meta.links == meta.links %}t{% else %}f{% endif %}|{% if meta.list[0] == meta.list[1] %}t{% else %}f{% endif %}",
    );
    assert_eq!(built(&t), "t|f");
}

/// A Map inside an array reaches filters too: it must give 11ty's result
/// or be refused, never a merged or empty one.
#[test]
fn an_array_of_maps_given_to_liquid_filters_matches_11ty_or_refuses() {
    if !has_node() {
        return;
    }
    // liquidjs: `uniq` is by identity (2 items); `where: "size", 1` finds
    // `'size' in map` then reads `.size` (1, so both stay).
    for (tpl, want) in [
        ("{{ meta.list | uniq | size }}", "2"),
        ("{{ meta.list | where: 'size', 1 | size }}", "2"),
    ] {
        let t = map_list_site("src/index.liquid", tpl);
        let o = build(t.path(), &[], &[]);
        if o.status.success() {
            let got = fs::read_to_string(t.path().join("_site/index.html")).unwrap();
            assert_eq!(got, want, "{tpl}");
        }
    }
    // Any other filter on the array must not build silently either.
    let mut silent = Vec::new();
    for f in [
        "compact",
        "concat: meta.list",
        "first",
        "join",
        "last",
        "map: 'k'",
        "reverse",
        "sort",
        "sort_natural",
        "sum",
        "slice: 0",
        "find: 'k', 1",
        "has: 'k', 1",
        "where: 'k'",
        "sample",
        "shuffle",
    ] {
        let t = map_list_site("src/index.liquid", &format!("{{{{ meta.list | {f} }}}}"));
        if build(t.path(), &[], &[]).status.success() {
            silent.push(f);
        }
    }
    assert!(silent.is_empty(), "built without refusing: {silent:?}");
}

/// Every Nunjucks test (`is ...`) on a Map gives nunjucks 3.2.4's answer
/// or is refused.
#[test]
fn every_nunjucks_test_given_a_map_matches_11ty_or_refuses() {
    if !has_node() {
        return;
    }
    // nunjucks 3.2.4 `tests.js`, for a Map (an object with Symbol.iterator).
    let want = [
        ("callable", "false"),
        ("defined", "true"),
        ("escaped", "false"),
        ("falsy", "false"),
        ("truthy", "true"),
        ("null", "false"),
        ("undefined", "false"),
        ("number", "false"),
        ("string", "false"),
        ("iterable", "true"),
        ("mapping", "true"),
        ("even", "false"),
        ("odd", "false"),
    ];
    let mut wrong = Vec::new();
    for (name, expect) in want {
        let t = map_list_site(
            "src/index.njk",
            &format!("{{% if meta.links is {name} %}}true{{% else %}}false{{% endif %}}"),
        );
        let o = build(t.path(), &[], &[]);
        if o.status.success() {
            let got = fs::read_to_string(t.path().join("_site/index.html")).unwrap();
            if got != expect {
                wrong.push(format!("{name}: {got} (want {expect})"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// A Map's contents are held by reference, as an array's items are: 11ty's
/// merge hands them over untouched, so a non-enumerable property survives.
/// Brrrty can't pass it on, so it must refuse (as for an array's items),
/// never print nothing.
#[test]
fn a_map_holds_its_values_by_reference() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/_data/meta.js",
            "const inner = { a: 1 };\nObject.defineProperty(inner, \"hid\", { value: \"H\", enumerable: false });\nmodule.exports = { deep: new Map([[\"o\", inner]]) };\n",
        ),
        ("src/index.njk", "{{ meta.deep.get(\"o\").hid }}"),
    ]);
    let o = build(t.path(), &[], &[]);
    let out = text(&o);
    assert!(!o.status.success(), "{out}");
    assert!(out.contains("js-data-value"), "{out}");
    assert!(out.contains("hid"), "{out}");
    assert!(out.contains("data.deep.get(\"o\")"), "{out}");
    assert!(!out.contains("data.deep[0]"), "{out}");
}

/// A Map key that is an object has no text to name its value by, so the
/// problem text gives the entry's position.
#[test]
fn a_map_value_under_an_object_key_is_named_by_position() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/_data/meta.js",
            "const inner = { a: 1 };\nObject.defineProperty(inner, \"hid\", { value: \"H\", enumerable: false });\nmodule.exports = { deep: new Map([[1, 1], [{}, inner]]) };\n",
        ),
        ("src/index.njk", "{{ meta.deep.size }}"),
    ]);
    let o = build(t.path(), &[], &[]);
    let out = text(&o);
    assert!(!o.status.success(), "{out}");
    assert!(out.contains("data.deep.get(<key 1>)"), "{out}");
}

/// Directory data returning a Map that holds a function is the same data
/// for every template, as the same data in a plain object is.
#[test]
fn directory_data_with_a_function_in_a_map_is_pure() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/posts/posts.11tydata.js",
            "module.exports = () => ({ m: new Map([[\"f\", (x) => x + \"!\"]]) });\n",
        ),
        ("src/posts/a.njk", "A{{ m.get(\"f\")(\"a\") }}"),
        ("src/posts/b.njk", "B{{ m.get(\"f\")(\"b\") }}"),
    ]);
    let o = build(t.path(), &[], &[]);
    assert!(o.status.success(), "{}", text(&o));
    let read = |n: &str| fs::read_to_string(t.path().join(n)).unwrap();
    assert_eq!(read("_site/posts/a/index.html"), "Aa!");
    assert_eq!(read("_site/posts/b/index.html"), "Bb!");
}

/// A Map refused by a filter gate is named as a Map, not as a function.
#[test]
fn a_map_refused_by_a_filter_is_not_called_a_function() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/_data/meta.js",
            "module.exports = { list: [new Map([[\"k\", 1]])] };\n",
        ),
        ("src/index.njk", "{{ meta.list | string }}"),
    ]);
    let o = build(t.path(), &[], &[]);
    assert!(!o.status.success(), "{}", text(&o));
    let out = text(&o);
    assert!(out.contains("js-data-value"), "{out}");
    assert!(!out.contains("js-data-function"), "{out}");
    assert!(out.contains("Object.fromEntries"), "{out}");
}

#[test]
fn a_computed_function_reads_the_collections_after_they_are_built() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/_data/eleventyComputed.js",
            "module.exports = { graph: async (data) => JSON.stringify((data.collections.all || []).map(i => i.url)), after: (data) => data.graph + '!' };",
        ),
        ("src/a.njk", "---\ntags: note\n---\n{{ graph }}|{{ after }}"),
        ("src/b.njk", "---\ntags: note\n---\nb"),
    ]);
    let o = build(t.path(), &[], &[]);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    let want = "[&quot;/a/&quot;,&quot;/b/&quot;]";
    assert_eq!(
        written(&t, "a/index.html").as_deref(),
        Some(format!("{want}|{want}!").as_str())
    );
    assert_eq!(written(&t, "b/index.html").as_deref(), Some("b"));
}

/// Before what [`refused_computed`] maps the notes to: has the function wait first.
const TIMER: &str = "/* waits */";

/// A refused build: exit 1, no page, and the refusal text names `want`.
fn refused_computed(body: &str, want: &str) {
    let (wait, body) = match body.strip_prefix(TIMER) {
        Some(body) => ("await new Promise((r) => setTimeout(r, 1)); ", body),
        None => ("", body),
    };
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/_data/eleventyComputed.js",
            &format!(
                "module.exports = {{ graph: async (data) => {{ {wait}return JSON.stringify(data.collections.note.map(v => {body})); }} }};"
            ),
        ),
        ("src/a.njk", "---\ntags: note\n---\n{{ graph }}"),
        ("src/b.njk", "---\ntags: note\n---\n{{ graph }}"),
    ]);
    let o = build(t.path(), &[], &[]);
    assert_eq!(o.status.code(), Some(1), "{body}: {}", text(&o));
    assert_eq!(written(&t, "a/index.html"), None, "{body}: {}", text(&o));
    assert!(text(&o).contains(want), "{body}: {}", text(&o));
}

/// Items without a late key (the computed key is on one page only): their
/// `data.collections` is an object in 11ty too, so copying or listing it is
/// fine and using it is refused with the `collections` text.
#[test]
fn a_computed_function_using_a_listed_items_collections_is_refused() {
    if !has_node() {
        return;
    }
    for (body, ok) in [
        ("Object.entries(v.data).length > 0", true),
        ("Object.keys({ ...v.data }).length > 0", true),
        (
            "Object.entries(v.data).filter(e => e[0] === 'collections')[0][1]",
            false,
        ),
        (
            "Object.entries(v.data).filter(e => e[0] === 'collections')[0][1].note",
            false,
        ),
    ] {
        let t = site(&[
            ("brrrty.config.rhai", ON),
            (
                "src/_data/eleventyComputed.js",
                &format!(
                    "module.exports = {{ graph: async (data) => data.page.fileSlug === 'a' ? JSON.stringify(data.collections.note.map(v => {body})) : undefined }};"
                ),
            ),
            ("src/a.njk", "---\n---\n{{ graph }}"),
            ("src/b.njk", "---\ntags: note\n---\nb"),
        ]);
        let o = build(t.path(), &[], &[]);
        if ok {
            assert_eq!(o.status.code(), Some(0), "{body}: {}", text(&o));
            assert_eq!(
                written(&t, "a/index.html").as_deref(),
                Some("[true]"),
                "{body}"
            );
        } else {
            assert_eq!(o.status.code(), Some(1), "{body}: {}", text(&o));
            assert!(
                text(&o).contains("reads `collections`"),
                "{body}: {}",
                text(&o)
            );
        }
    }
}

#[test]
fn a_computed_function_copying_or_reading_a_late_key_of_an_items_data_is_refused() {
    if !has_node() {
        return;
    }
    // Once the function has waited for a timer, the late key's value is one
    // Brrrty doesn't have: reading, copying or listing it refuses. (Before
    // that it is `""`: see `js_late_keys.rs`.)
    let late = "reads `graph` of another page's `data`";
    for body in [
        "!!v.data.graph",
        "typeof v.data.graph",
        "v.data.graph === undefined",
        "v.data.graph ?? 1",
        "Object.entries(v.data).length > 0",
        "Object.keys({ ...v.data }).length > 0",
        "Object.values(v.data).length > 0",
        "Object.entries(v.data).filter(e => e[1]).length",
        "Object.entries(v.data).map(e => !!e[1])",
        "!!({ ...v.data }).graph",
        "!!Object.assign({}, v.data).graph",
        "typeof ({ ...v.data }).graph",
        "(() => { const r = []; for (const k in v.data) if (k === 'graph') r.push(!!v.data[k]); return r; })()",
        "Object.keys(v.data).filter(k => k === 'graph').map(k => !!v.data[k])",
    ] {
        refused_computed(&format!("{TIMER}{body}"), late);
    }
}

#[test]
fn collection_items_hold_the_computed_values_pages_get_after_the_collections() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/_data/eleventyComputed.js",
            "module.exports = { n: (data) => (data.collections.note || []).length };",
        ),
        (
            "src/a.njk",
            "---\ntags: note\n---\n{% for i in collections.note %}[{{ i.data.n }}]{% endfor %}",
        ),
        ("src/b.njk", "---\ntags: note\n---\nb"),
    ]);
    let o = build(t.path(), &[], &[]);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    assert_eq!(written(&t, "a/index.html").as_deref(), Some("[2][2]"));
}

#[test]
fn a_computed_function_reading_another_pages_late_value_is_refused() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/_data/eleventyComputed.js",
            "module.exports = { n: async (data) => { await new Promise((r) => setTimeout(r, 1)); return (data.collections.note || []).map(i => i.data.n).join(); } };",
        ),
        ("src/a.njk", "---\ntags: note\n---\n{{ n }}"),
        ("src/b.njk", "---\ntags: note\n---\nb"),
    ]);
    let o = build(t.path(), &[], &[]);
    assert_eq!(o.status.code(), Some(1), "{}", text(&o));
    assert_eq!(written(&t, "a/index.html"), None, "{}", text(&o));
}

#[test]
fn missing_collections_refuse_only_the_pages_with_a_late_computed_function() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/late/late.11tydata.js",
            "module.exports = { eleventyComputed: { n: (data) => data.collections.all.length } };",
        ),
        ("src/late/page.njk", "{{ n }}"),
        ("src/plain.njk", "plain"),
        ("src/bad.md", "---\nlayout: missing\n---\nbad\n"),
    ]);
    let o = build(t.path(), &[], &[]);
    let out = text(&o);
    assert_eq!(o.status.code(), Some(1), "{out}");
    assert_eq!(written(&t, "late/page/index.html"), None, "{out}");
    assert_eq!(
        written(&t, "plain/index.html").as_deref(),
        Some("plain"),
        "{out}"
    );
    assert!(
        out.contains("could not be built, so the collections would be missing"),
        "{out}"
    );
}

#[test]
fn pagination_items_hold_the_computed_values_pages_get_after_the_collections() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/_data/eleventyComputed.js",
            "module.exports = { n: (data) => (data.collections.note || []).length };",
        ),
        ("src/a.njk", "---\ntags: note\n---\na"),
        ("src/b.njk", "---\ntags: note\n---\nb"),
        (
            "src/list.njk",
            "---\npagination:\n  data: collections.note\n  size: 5\npermalink: list/\n---\n{% for i in pagination.items %}[{{ i.data.n }}]{% endfor %}",
        ),
    ]);
    let o = build(t.path(), &[], &[]);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    assert_eq!(written(&t, "list/index.html").as_deref(), Some("[2][2]"));
}

/// 11ty copies a plain object each time its data merge meets one, and passes
/// lists, Maps and frozen objects as they are: `===` and `uniq` see that.
#[test]
fn an_object_reached_by_two_paths_keeps_its_identity_only_where_11ty_shares_it() {
    if !has_node() {
        return;
    }
    let cmp = |a: &str, b: &str| format!("{{% if d.{a} == d.{b} %}}yes{{% else %}}no{{% endif %}}");
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/_data/d.js",
            "const o = { t: \"b\" };\nconst p = { t: \"p\" };\nconst f = Object.freeze({ t: \"f\" });\n\
             module.exports = { r: o, same: [o, o], a: p, b: p, fa: f, fb: f };",
        ),
        (
            "src/o.liquid",
            "{% if d.same[0] == d.r %}yes{% else %}no{% endif %}|{{ d.same | uniq | size }}",
        ),
        (
            "src/n.njk",
            "{% if d.same[0] === d.r %}yes{% else %}no{% endif %}|{{ d.same | length }}",
        ),
        (
            "src/c.liquid",
            &[
                cmp("same[0]", "same[1]"),
                cmp("same[0]", "r"),
                cmp("a", "b"),
                cmp("fa", "fb"),
            ]
            .join("|"),
        ),
    ]);
    let o = build(t.path(), &[], &[]);
    assert!(o.status.success(), "{}", text(&o));
    let read = |f: &str| fs::read_to_string(t.path().join(f)).unwrap();
    assert_eq!(read("_site/o/index.html"), "no|1");
    assert_eq!(read("_site/n/index.html"), "no|2");
    assert_eq!(read("_site/c/index.html"), "yes|no|no|yes");
}

#[test]
fn a_yaml_computed_template_string_reads_the_collections_after_they_are_built() {
    let t = site(&[
        ("src/a.md", "---\ntags: post\n---\nhi"),
        (
            "src/i.njk",
            "---\neleventyComputed:\n  title: \"{{ collections.post[collections.post.length - 1].url }}\"\n  shout: \"{{ title }}!\"\n---\n{{ title }}|{{ shout }}",
        ),
    ]);
    let o = build(t.path(), &[], &[]);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    assert_eq!(written(&t, "i/index.html").as_deref(), Some("/a/|/a/!"));
}

#[test]
fn a_class_instance_with_its_own_to_string_prints_as_that_text() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/_data/styles.js",
            "class Result { constructor(css) { this.css = css; } toString() { return this.css; } }\n\
             module.exports = async () => new Result(\"a{color:red}\");",
        ),
        ("src/index.njk", "<style>{{ styles | safe }}</style>"),
    ]);
    let o = build(t.path(), &[], &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "<style>a{color:red}</style>"
    );
}

#[test]
fn a_class_instance_read_as_an_object_still_refuses_the_page() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/_data/styles.js",
            "class Result { constructor(css) { this.css = css; } toString() { return this.css; } }\n\
             module.exports = async () => new Result(\"a{color:red}\");",
        ),
        ("src/index.njk", "{{ styles.css }}"),
    ]);
    let o = build(t.path(), &[], &[]);
    assert!(!o.status.success(), "{}", text(&o));
    assert!(text(&o).contains("only print as its text"), "{}", text(&o));
    assert!(!t.path().join("_site/index.html").exists());
}

#[test]
fn a_class_instance_with_a_symbol_to_primitive_is_refused_not_printed_by_to_string() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/_data/d.js",
            "class P { [Symbol.toPrimitive]() { return \"prim\"; } toString() { return \"ts\"; } }\n\
             module.exports = { p: new P() };",
        ),
        ("src/index.liquid", "{{ d.p }}"),
    ]);
    let o = build(t.path(), &[], &[]);
    assert!(!o.status.success(), "{}", text(&o));
    assert!(!t.path().join("_site/index.html").exists());
}

#[test]
fn a_class_instance_whose_to_string_changes_between_calls_is_refused() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/_data/d.js",
            "let n = 0;\n\
             class C { toString() { n += 1; return \"call\" + n; } }\n\
             module.exports = { c: new C() };",
        ),
        ("src/index.njk", "{{ d.c }}{{ d.c }}"),
    ]);
    let o = build(t.path(), &[], &[]);
    assert!(!o.status.success(), "{}", text(&o));
    assert!(!t.path().join("_site/index.html").exists());
}

#[test]
fn a_class_instance_handed_to_a_function_reaches_it_as_the_object() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/_data/d.js",
            "class R { toString() { return \"r\"; } }\n\
             module.exports = { r: new R() };",
        ),
        (
            "src/index.11tydata.js",
            "module.exports = { eleventyComputed: { t: (data) => String(data.d.r) } };",
        ),
        ("src/index.njk", "{{ t }}"),
    ]);
    let o = build(t.path(), &[], &[]);
    assert!(o.status.success(), "{}", text(&o));
    let page = std::fs::read_to_string(t.path().join("_site/index.html")).unwrap();
    assert_eq!(page.trim(), "r");
}

const R_CLASS: &str = "class R { constructor() { this.css = \"a\"; this.n = 2; } toString() { return \"TXT\"; } }\n\
                       module.exports = { r: new R() };";

fn class_instance_page_is_refused(page: &str, source: &str, says: &str) {
    let t = site(&[
        ("brrrty.config.rhai", ON),
        ("src/_data/d.js", R_CLASS),
        (page, source),
    ]);
    let o = build(t.path(), &[], &[]);
    assert!(!o.status.success(), "{}", text(&o));
    let out = text(&o);
    assert!(out.contains(says), "{out}");
    assert!(!t.path().join("_site/index.html").exists());
}

#[test]
fn a_class_instance_looped_over_with_two_names_in_nunjucks_is_refused() {
    if !has_node() {
        return;
    }
    class_instance_page_is_refused(
        "src/index.njk",
        "{% for k, v in d.r %}{{ k }}={{ v }};{% endfor %}",
        "an object from JavaScript data that has a `toString()`",
    );
}

#[test]
fn a_class_instance_looped_over_in_liquid_is_refused() {
    if !has_node() {
        return;
    }
    class_instance_page_is_refused(
        "src/index.liquid",
        "{% for x in d.r %}[{{ x }}]{% endfor %}",
        "an object from JavaScript data that has a `toString()`",
    );
}

#[test]
fn a_class_instance_in_a_tablerow_or_comparison_is_refused_in_words_that_fit_it() {
    if !has_node() {
        return;
    }
    class_instance_page_is_refused(
        "src/index.liquid",
        "{% tablerow x in d.r %}{{ x }}{% endtablerow %}",
        "an object from JavaScript data that has a `toString()`",
    );
    class_instance_page_is_refused(
        "src/index.njk",
        "{% if d.r == \"TXT\" %}yes{% endif %}",
        "an object from JavaScript data that has a `toString()`",
    );
}

#[test]
fn a_class_instance_compared_with_itself_is_equal_in_nunjucks() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        ("src/_data/d.js", R_CLASS),
        (
            "src/index.njk",
            "{% if d.r == d.r %}yes{% else %}no{% endif %}{% if d.r === d.r %}yes{% else %}no{% endif %}",
        ),
    ]);
    let o = build(t.path(), &[], &[]);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    assert_eq!(written(&t, "index.html").as_deref(), Some("yesyes"));
}

#[test]
fn a_class_instance_compared_with_itself_is_equal_in_liquid() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        ("src/_data/d.js", R_CLASS),
        (
            "src/index.liquid",
            "{% if d.r == d.r %}yes{% else %}no{% endif %}",
        ),
    ]);
    let o = build(t.path(), &[], &[]);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    assert_eq!(written(&t, "index.html").as_deref(), Some("yes"));
}

/// 11ty passes a class instance as it is, never copying it, so every path to
/// one instance is the same object.
#[test]
fn a_class_instance_reached_by_two_paths_is_one_object() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/_data/d.js",
            "class R { constructor(t) { this.t = t; } toString() { return this.t; } }\n\
             const a = new R(\"A\");\nmodule.exports = { a, list: [a, new R(\"A\")] };",
        ),
        (
            "src/l.liquid",
            "{% if d.list[0] == d.a %}yes{% else %}no{% endif %}|{% if d.list[1] == d.a %}yes{% else %}no{% endif %}",
        ),
        (
            "src/n.njk",
            "{% if d.list[0] === d.a %}yes{% else %}no{% endif %}|{% if d.list[1] === d.a %}yes{% else %}no{% endif %}",
        ),
    ]);
    let o = build(t.path(), &[], &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(written(&t, "l/index.html").as_deref(), Some("yes|no"));
    assert_eq!(written(&t, "n/index.html").as_deref(), Some("yes|no"));
}

#[test]
fn a_function_eleventy_computed_date_sets_date() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        ("package.json", r#"{"type":"module"}"#),
        (
            "src/_data/eleventyComputed.js",
            "export const date = (data) => data.page.fileSlug === \"a\" ? new Date(\"2024-01-02\") : data.date;\n",
        ),
        (
            "src/a.md",
            "---\n---\nhi {{ date | date: \"%Y\" }}x{{ page.date | date: \"%Y\" }}",
        ),
        (
            "src/b.md",
            "---\ndate: 2020-05-06\n---\nbye {{ date | date: \"%Y\" }}",
        ),
    ]);
    let o = build(t.path(), &[], &[]);
    assert!(o.status.success(), "{}", text(&o));
    // 11ty dates `page.date` before it runs computed data, so only `date` changes.
    let a = written(&t, "a/index.html").unwrap();
    assert!(a.contains("hi 2024x"), "{a}");
    assert!(!a.contains("x2024"), "{a}");
    assert!(written(&t, "b/index.html").unwrap().contains("bye 2020"));
}

/// A site that needs both reruns, the walk (a sloppy file strict mode
/// would stop) and the serial one (a counter two pages share): the build
/// and `brrrty doctor` both get to the end, and doctor says the pages
/// build, not that the worker failed.
#[test]
fn doctor_and_build_agree_on_a_site_that_needs_the_walk_and_the_serial_rerun() {
    if !has_node() || !node_freezes() {
        return;
    }
    let files = [
        ("brrrty.config.rhai", ON),
        (
            "src/_data/s.js",
            "module.exports = { next() { sloppy = 5; return sloppy; } };",
        ),
        (
            "src/_data/ids.js",
            "let n = 0;\nmodule.exports = { next: () => ++n };\n",
        ),
        ("src/a.njk", "{{ ids.next() }}{{ s.next() }}"),
        ("src/b.njk", "{{ ids.next() }}{{ s.next() }}"),
    ];
    let t = site(&files);
    let o = build(t.path(), &[], &[]);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    let mut both = [written(&t, "a/index.html"), written(&t, "b/index.html")];
    both.sort();
    assert_eq!(both, [Some("15".to_string()), Some("25".to_string())]);

    let t = site(&files);
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .args(["doctor", "--input", "src"])
        .env_remove("BRRRTY_NODE")
        .env("BRRRTY_JS_EXPORTS", "freeze")
        .output()
        .expect("run brrrty doctor");
    let out = text(&o);
    assert!(!out.contains("js-worker-failed"), "{out}");
    assert!(!out.contains("rendered one at a time"), "{out}");
    assert!(out.contains("All 2 pages will build"), "{out}");
}

#[test]
fn a_data_value_too_large_to_check_is_refused_not_a_crash() {
    if !has_node() {
        return;
    }
    // A graph of class instances that all point at each other: the record
    // Brrrty keeps to see whether a function changes the data has an entry
    // for every link. The limit is lowered so the test stays quick.
    // A template may read the plain parts of such a root; a refused part
    // or a function from it is refused.
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/_data/big.js",
            "class N { constructor() { this.all = null; } }\n\
             const n = []; for (let i = 0; i < 300; i++) n.push(new N());\n\
             for (const x of n) x.all = n.slice();\n\
             module.exports = { title: 'Hi', nodes: n, f: () => 'x' };",
        ),
        ("src/_data/fine.js", "module.exports = { ok: 1 };"),
        ("src/reads.njk", "{{ big.nodes[0].all }}"),
        ("src/calls.njk", "{{ big.f() }}"),
        ("src/plain.njk", "{{ big.title }}"),
        ("src/other.njk", "{{ fine.ok }}"),
    ]);
    let o = build(t.path(), &[], &[("BRRRTY_JS_RECORD_LIMIT", "100000")]);
    let out = text(&o);
    assert!(!out.contains("js-worker-failed"), "{out}");
    assert!(out.contains("js-data-value"), "{out}");
    assert!(out.contains("too large to check"), "{out}");
    assert!(!t.path().join("_site/reads/index.html").exists(), "{out}");
    assert!(!t.path().join("_site/calls/index.html").exists(), "{out}");
    assert_eq!(
        fs::read_to_string(t.path().join("_site/plain/index.html")).unwrap(),
        "Hi",
        "{out}"
    );
    assert_eq!(
        fs::read_to_string(t.path().join("_site/other/index.html")).unwrap(),
        "1"
    );
}

const BIG_ROOT: &str = "class N { constructor() { this.all = null; } }\n\
    const n = []; for (let i = 0; i < 300; i++) n.push(new N());\n\
    for (const x of n) x.all = n.slice();\n\
    module.exports = { title: 'Hi', nodes: n };";

#[test]
fn a_data_file_changing_the_plain_part_of_a_too_large_root_at_load_is_seen() {
    if !has_node() {
        return;
    }
    // Another file changes `title` of the too-large root when it loads: 11ty's
    // pages see `Changed`, so Brrrty's must not show the value as first loaded.
    let t = site(&[
        ("brrrty.config.rhai", ON),
        ("src/_data/big.js", BIG_ROOT),
        (
            "src/_data/z.js",
            "require('./big').title = 'Changed'; module.exports = { z: 1 };",
        ),
        ("src/plain.njk", "{{ big.title }}"),
    ]);
    let o = build(t.path(), &[], &[("BRRRTY_JS_RECORD_LIMIT", "100000")]);
    let out = text(&o);
    assert_eq!(
        fs::read_to_string(t.path().join("_site/plain/index.html")).unwrap_or_default(),
        "Changed",
        "{out}"
    );
}

#[test]
fn a_function_changing_the_plain_part_of_a_too_large_root_is_refused() {
    if !has_node() {
        return;
    }
    // A page calls a function that changes `title` of the too-large root,
    // another page reads it: the pages would differ from 11ty's.
    let t = site(&[
        ("brrrty.config.rhai", ON),
        ("src/_data/big.js", BIG_ROOT),
        (
            "src/_data/z.js",
            "module.exports = { set() { require('./big').title = 'Changed'; return ''; } };",
        ),
        ("src/a.njk", "{{ z.set() }}"),
        ("src/b.njk", "{{ big.title }}"),
    ]);
    let o = build(t.path(), &[], &[("BRRRTY_JS_RECORD_LIMIT", "100000")]);
    let out = text(&o);
    assert!(out.contains("js-data-impure"), "{out}");
    assert!(!t.path().join("_site/b/index.html").exists(), "{out}");
}

/// A module outside the data folder whose root is too large to record, with
/// functions that read and change what is inside its instances.
const BIG_LIB: &str = "class N { constructor() { this.v = 'orig'; this.all = null; } }\n\
    const n = []; for (let i = 0; i < 300; i++) n.push(new N());\n\
    for (const x of n) x.all = n.slice();\n\
    const get = () => n[0].v; const bump = () => { n[0].v = 'bumped'; return ''; };\n\
    module.exports = { title: 'Hi', nodes: n, api: { get, bump }, get, bump };";

/// Build a site whose data files `files` share `BIG_LIB`: every page in
/// `refused` must be refused as too large, and every page in `written` hold its text.
fn shared_too_large_root(
    files: &[(&str, &str)],
    refused: &[(&str, &str)],
    written: &[(&str, &str, &str)],
) {
    let mut all = vec![("brrrty.config.rhai", ON), ("lib/big.js", BIG_LIB)];
    all.extend_from_slice(files);
    let pages: Vec<(String, &str)> = refused
        .iter()
        .map(|(n, b)| (format!("src/{n}.njk"), *b))
        .chain(written.iter().map(|(n, b, _)| (format!("src/{n}.njk"), *b)))
        .collect();
    all.extend(pages.iter().map(|(p, b)| (p.as_str(), *b)));
    let t = site(&all);
    let o = build(t.path(), &[], &[("BRRRTY_JS_RECORD_LIMIT", "100000")]);
    let out = text(&o);
    assert!(out.contains("too large to check"), "{out}");
    for (name, _) in refused {
        let page = t.path().join(format!("_site/{name}/index.html"));
        assert!(!page.exists(), "{name} is written: {out}");
    }
    for (name, _, want) in written {
        let got = fs::read_to_string(t.path().join(format!("_site/{name}/index.html")));
        assert_eq!(got.unwrap_or_default(), *want, "{name}: {out}");
    }
}

#[test]
fn a_too_large_root_two_data_files_share_is_refused_the_same_through_both() {
    if !has_node() {
        return;
    }
    // Two files `require` one module, a data function returns it, and
    // another wraps it: the root's functions are refused through each.
    let lib = "module.exports = require('../../lib/big');";
    shared_too_large_root(
        &[
            ("src/_data/a.js", lib),
            ("src/_data/b.js", lib),
            (
                "src/_data/c.js",
                "module.exports = async () => require('../../lib/big');",
            ),
            (
                "src/_data/d.js",
                "module.exports = { in: require('../../lib/big') };",
            ),
        ],
        &[
            ("a1", "{{ b.bump() }}"),
            ("a2", "{{ a.get() }}"),
            ("b2", "{{ b.get() }}"),
            ("c2", "{{ c.get() }}"),
            ("d2", "{{ d.in.get() }}"),
        ],
        &[
            ("at", "{{ a.title }}", "Hi"),
            ("bt", "{{ b.title }}", "Hi"),
            ("ct", "{{ c.title }}", "Hi"),
            ("dt", "{{ d.in.title }}", "Hi"),
        ],
    );
}

#[test]
fn a_function_of_a_too_large_root_is_refused_through_a_small_root_too() {
    if !has_node() {
        return;
    }
    // `m.js` is the too-large root; `a.js` and `z.js` give only its functions,
    // one loading before it and one after.
    let api = "module.exports = require('../../lib/big').api;";
    shared_too_large_root(
        &[
            ("src/_data/a.js", api),
            (
                "src/_data/m.js",
                "module.exports = require('../../lib/big');",
            ),
            ("src/_data/z.js", api),
        ],
        &[
            ("a1", "{{ a.bump() }}"),
            ("a2", "{{ a.get() }}"),
            ("z2", "{{ z.get() }}"),
        ],
        &[("mt", "{{ m.title }}", "Hi")],
    );
}

#[test]
fn a_function_of_a_too_large_root_a_page_loads_later_is_refused_through_a_global_one() {
    if !has_node() {
        return;
    }
    // The too-large root is a directory data file's, which loads after the
    // global data has crossed.
    shared_too_large_root(
        &[
            (
                "src/_data/a.js",
                "module.exports = require('../../lib/big').api;",
            ),
            (
                "src/sub/sub.11tydata.js",
                "module.exports = { big: require('../../lib/big') };",
            ),
        ],
        &[("a1", "{{ a.bump() }}"), ("sub/get", "{{ big.get() }}")],
        &[],
    );
}

#[test]
fn a_change_to_a_map_a_data_file_gives_is_seen() {
    if !has_node() {
        return;
    }
    // A Map's entries aren't properties. `a.js` is recorded whole, then only
    // by its surface; a change at load shows, one from a page is refused.
    let list = "{% for k, v in a.m %}{{ k }}={{ v }}{% endfor %}";
    let small = "module.exports = { m: new Map([['k', 'orig']]) };";
    let big = BIG_ROOT.replace("title: 'Hi'", "m: new Map([['k', 'orig']])");
    for a in [small, big.as_str()] {
        let t = site(&[
            ("brrrty.config.rhai", ON),
            ("src/_data/a.js", a),
            (
                "src/_data/z.js",
                "require('./a').m.set('k', 'changed'); module.exports = {};",
            ),
            ("src/b.njk", list),
        ]);
        let o = build(t.path(), &[], &[("BRRRTY_JS_RECORD_LIMIT", "100000")]);
        assert_eq!(
            fs::read_to_string(t.path().join("_site/b/index.html")).unwrap_or_default(),
            "k=changed",
            "{}",
            text(&o)
        );
        let t = site(&[
            ("brrrty.config.rhai", ON),
            ("src/_data/a.js", a),
            (
                "src/_data/z.js",
                "module.exports = { set() { require('./a').m.set('k', 'changed'); return ''; } };",
            ),
            ("src/a.njk", "{{ z.set() }}"),
            ("src/b.njk", list),
        ]);
        let o = build(t.path(), &[], &[("BRRRTY_JS_RECORD_LIMIT", "100000")]);
        let out = text(&o);
        assert!(out.contains("js-data-impure"), "{out}");
        assert!(!t.path().join("_site/b/index.html").exists(), "{out}");
    }
}

#[test]
fn a_js_template_whose_data_is_too_large_to_check_is_refused_not_blank() {
    if !has_node() {
        return;
    }
    // The same graph, but in a JavaScript template's `data`, which loads
    // through another path than a global data file.
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/big.11ty.js",
            "class N { constructor() { this.all = null; } }\n\
             const n = []; for (let i = 0; i < 300; i++) n.push(new N());\n\
             for (const x of n) x.all = n.slice();\n\
             module.exports = { data() { return { nodes: n }; }, render(d) { return String(d.nodes.length); } };",
        ),
        ("src/other.njk", "1"),
    ]);
    let o = build(t.path(), &[], &[("BRRRTY_JS_RECORD_LIMIT", "100000")]);
    let out = text(&o);
    assert!(!out.contains("js-data-error"), "{out}");
    assert!(!out.contains("js-worker-failed"), "{out}");
    assert!(out.contains("js-data-value"), "{out}");
    // The refused part is named, as a smaller one would be.
    assert!(out.contains("can't cross"), "{out}");
}

const NODE_CLASS: &str = "class Node { constructor(n){this.name=n;this.links=[];} }\nmodule.exports = async () => {\n  const nodes = [];\n  for (let i = 0; i < 300; i++) nodes.push(new Node(\"n\" + i));\n  for (const a of nodes) for (const b of nodes) a.links.push(b);\n  return { title: \"Hello\", nodes };\n};\n";

/// A data file that holds class instances (which can't cross) next to plain
/// values: a page that reads only the plain values builds, as in 11ty.
#[test]
fn a_page_reading_only_plain_keys_builds_beside_instances_that_cannot_cross() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        ("src/_data/computed.js", NODE_CLASS),
        ("src/index.njk", "<p>{{ computed.title }}</p>"),
        (
            "src/second.njk",
            "{% if computed.title %}<b>{{ computed.title | upper }}</b>{% endif %}",
        ),
    ]);
    let o = build(t.path(), &[], &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "<p>Hello</p>"
    );
    assert_eq!(
        fs::read_to_string(t.path().join("_site/second/index.html")).unwrap(),
        "<b>HELLO</b>"
    );
}

/// A page that prints or loops over an instance that can't cross is still
/// refused, with the clear `js-data-value` message, and writes nothing.
#[test]
fn a_page_touching_an_instance_that_cannot_cross_is_still_refused() {
    if !has_node() {
        return;
    }
    for (name, page) in [
        ("print", "{{ computed.nodes[0] }}"),
        ("loop", "{% for n in computed.nodes %}{{ n }}{% endfor %}"),
        ("whole", "{{ computed.nodes | join(\",\") }}"),
        ("prop", "{{ computed.nodes[0].name }}"),
        ("test", "{% if computed.nodes[0] %}y{% endif %}"),
    ] {
        let t = site(&[
            ("brrrty.config.rhai", ON),
            ("src/_data/computed.js", NODE_CLASS),
            ("src/index.njk", "<p>{{ computed.title }}</p>"),
            (&format!("src/{name}.njk"), page),
        ]);
        let o = build(t.path(), &[], &[]);
        let out = text(&o);
        assert_eq!(o.status.code(), Some(1), "{name}: {out}");
        assert!(out.contains("js-data-value"), "{name}: {out}");
        assert!(out.contains("a Node object"), "{name}: {out}");
        assert!(
            !t.path().join(format!("_site/{name}/index.html")).exists(),
            "{name}"
        );
        assert_eq!(
            fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
            "<p>Hello</p>",
            "{name}"
        );
    }
}

/// A list of class instances, `count` of them, all linked to each other when `linked`, so
/// that the root is too large to record with a low limit.
fn instance_list(count: usize, linked: bool) -> String {
    let link = if linked {
        "for (const x of n) x.all = n.slice();\n"
    } else {
        ""
    };
    format!(
        "class N {{ constructor() {{ this.v = 'orig'; this.all = null; }} }}\n\
         const n = []; for (let i = 0; i < {count}; i++) n.push(new N());\n{link}\
         module.exports = {{ title: 'Hi', nodes: n, one: n[0] }};"
    )
}

/// JavaScript that reads an instance in a list, or is handed one, is refused by every path; what
/// reads only the list's length or a plain key beside it builds. All pages are in one build:
/// a refusal must not leave the list half read for the next page.
#[test]
fn javascript_reading_a_refused_list_item_is_refused_not_given_undefined() {
    if !has_node() {
        return;
    }
    let refused = [
        ("src/arg.njk", "{{ h.f(big) }}", "arg"),
        ("src/list.njk", "{{ h.first(big.nodes) }}", "list"),
        ("src/walk.njk", "{{ h.walk(big.nodes) }}", "walk"),
        ("src/item.njk", "{{ h.item(big.nodes[0]) }}", "item"),
        ("src/key.njk", "{{ h.item(big.one) }}", "key"),
        (
            "src/loop.njk",
            "{% for n in big.nodes %}{{ h.item(n) }}{% endfor %}",
            "loop",
        ),
        (
            "src/paged.njk",
            "---\npagination:\n  data: big.nodes\n  size: 1\npermalink: \"paged{{ pagination.pageNumber }}/\"\n---\n{{ h.paged(pagination) }}",
            "paged0",
        ),
        (
            "src/render.11ty.js",
            "exports.render = (d) => 'v=' + d.big.nodes[0].v;",
            "render",
        ),
        (
            "src/type.11ty.js",
            "exports.render = (d) => 't=' + typeof d.big.nodes[0];",
            "type",
        ),
        ("src/c/c.njk", "{{ c }}", "c"),
    ];
    let written = [
        ("src/len.njk", "{{ h.len(big) }}", "len"),
        (
            "src/rlen.11ty.js",
            "exports.render = (d) => d.big.title + d.big.nodes.length;",
            "rlen",
        ),
    ];
    for (count, linked) in [(300, true), (3, false)] {
        let big = instance_list(count, linked);
        let mut files = vec![
            ("brrrty.config.rhai", ON),
            ("src/_data/big.js", big.as_str()),
            (
                "src/_data/h.js",
                "module.exports = {\n\
                 f: (b) => 'f=' + b.nodes[0].v,\n\
                 first: (l) => 'l=' + l[0].v,\n\
                 walk: (l) => 'w=' + l.map((x) => x.v).join(),\n\
                 item: (x) => 'i=' + x.v,\n\
                 paged: (p) => 'p=' + p.items[0].v,\n\
                 len: (b) => b.title + b.nodes.length };",
            ),
            (
                "src/c/c.11tydata.js",
                "module.exports = { eleventyComputed: { c: (d) => 'c=' + d.big.nodes[0].v } };",
            ),
        ];
        files.extend(refused.iter().map(|(p, b, _)| (*p, *b)));
        files.extend(written.iter().map(|(p, b, _)| (*p, *b)));
        let t = site(&files);
        let o = build(t.path(), &[], &[("BRRRTY_JS_RECORD_LIMIT", "100000")]);
        let out = text(&o);
        assert_eq!(o.status.code(), Some(1), "{out}");
        for (page, _, name) in refused {
            let got = fs::read_to_string(t.path().join(format!("_site/{name}/index.html")));
            assert!(got.is_err(), "{count}: {page} is written as {got:?}: {out}");
            let part = if name == "key" {
                "data.one"
            } else {
                "data.nodes[0]"
            };
            assert!(
                out.lines()
                    .any(|l| l.contains(page) && l.contains(part) && l.contains("can't cross")),
                "{count}: {page} doesn't name {part}: {out}"
            );
        }
        for (page, _, name) in written {
            let got = fs::read_to_string(t.path().join(format!("_site/{name}/index.html")));
            assert_eq!(
                got.unwrap_or_default(),
                format!("Hi{count}"),
                "{page}: {out}"
            );
        }
    }
}

/// A write to a refused item in a list is a change to the data like any other, whoever makes it
/// and however large the root: `peek` would otherwise print the old item's type.
#[test]
fn writing_to_a_refused_list_item_is_refused_as_a_change_to_the_data() {
    if !has_node() {
        return;
    }
    let writers = [
        ("src/a.njk", "{{ h.wr(big.mix) }}"),
        ("src/a.njk", "{{ h.caught(big.mix) }}"),
        ("src/a.njk", "{{ h.define(big.mix) }}"),
        ("src/a.njk", "{{ h.key(big) }}"),
        (
            "src/a.11ty.js",
            "exports.render = (d) => { d.big.mix[1] = 5; return 'ok'; };",
        ),
    ];
    for (count, linked) in [(300, true), (3, false)] {
        let big = format!(
            "{}\nmodule.exports.mix = [1, n[0], 3];",
            instance_list(count, linked)
        );
        for (page, body) in writers {
            let t = site(&[
                ("brrrty.config.rhai", ON),
                ("src/_data/big.js", big.as_str()),
                (
                    "src/_data/h.js",
                    "const b = require('./big');\n\
                     module.exports = {\n\
                     wr: (l) => { l[1] = 5; return 'ok'; },\n\
                     caught: (l) => { try { l[1] = 5; } catch {} return 'ok'; },\n\
                     define: (l) => { Object.defineProperty(l, 1, { value: 5 }); return 'ok'; },\n\
                     key: (o) => { o.one = 5; return 'ok'; },\n\
                     peek: () => typeof b.mix[1] };",
                ),
                (page, body),
                ("src/b.njk", "{{ h.peek() }}"),
            ]);
            let o = build(t.path(), &[], &[("BRRRTY_JS_RECORD_LIMIT", "100000")]);
            let out = text(&o);
            assert_eq!(o.status.code(), Some(1), "{count}: {body}: {out}");
            assert!(
                !t.path().join("_site/a/index.html").exists(),
                "{count}: {body} is written: {out}"
            );
            assert!(
                out.contains("changes the data it is given"),
                "{count}: {body}: {out}"
            );
        }
    }
}

/// A sloppy 11ty config that changes nothing loads as strict like a data
/// file does, even though it is the first file to load: the build stays
/// frozen instead of walking the values after every call.
#[test]
fn a_sloppy_config_that_changes_nothing_keeps_the_build_frozen() {
    if !has_node() || !node_freezes() {
        return;
    }
    let t = site(&[
        (
            ".eleventy.js",
            "const path = require('path');\nmodule.exports = function (eleventyConfig) {\n  eleventyConfig.addFilter('up', function (s) { return String(s).toUpperCase(); });\n  return { dir: { input: 'src', output: '_site' } };\n};\n",
        ),
        ("src/index.njk", "{{ 'a' | up }}"),
    ]);
    let o = build(
        t.path(),
        &["--js-config", "node", "--js-data", "node"],
        &[TRACE],
    );
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    assert!(out.contains(FROZEN) && !out.contains(WALKED), "{out}");
}

/// A plugin written the way `@11ty/eleventy-navigation` and what it loads are, with no "use strict"
/// (`this` handed on as a value, and `arguments.length`), keeps the build frozen: walking instead
/// made a filter given `collections.all` on every page many times slower than in 11ty.
#[test]
fn a_sloppy_plugin_that_hands_on_this_keeps_the_build_frozen() {
    if !has_node() || !node_freezes() {
        return;
    }
    let t = site(&[
        (
            ".eleventy.js",
            "const nav = require('./nav.js');\nmodule.exports = function (eleventyConfig) {\n  eleventyConfig.addFilter('nav', nav.find);\n  eleventyConfig.addFilter('navHtml', nav.html);\n  return { dir: { input: 'src', output: '_site' } };\n};\n",
        ),
        (
            "nav.js",
            "function Graph() { this.nodes = new Map(); }\nGraph.prototype = { add: function (k, v) { if (arguments.length === 2) { this.nodes.set(k, v); } else { this.nodes.set(k, k); } } };\nfunction urlOf(ctx) { return ctx.page.url; }\nfunction find(nodes) { const g = new Graph(); for (const n of nodes) { if (n.data.nav) g.add(n.data.nav, n.url); } return [...g.nodes].map(([key, url]) => ({ key, url })); }\nfunction html(entries) { const at = urlOf(this); return entries.map((e) => e.key + (e.url === at ? '*' : '')).join(' '); }\nmodule.exports = { find, html };\n",
        ),
        (
            "src/a.njk",
            "---\nnav: A\n---\n{{ collections.all | nav | navHtml }}",
        ),
        (
            "src/b.njk",
            "---\nnav: B\n---\n{{ collections.all | nav | navHtml }}",
        ),
    ]);
    let o = build(
        t.path(),
        &["--js-config", "node", "--js-data", "node"],
        &[TRACE],
    );
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    assert_eq!(written(&t, "a/index.html").as_deref(), Some("A* B"));
    assert_eq!(written(&t, "b/index.html").as_deref(), Some("A B*"));
    assert!(out.contains(FROZEN) && !out.contains(WALKED), "{out}");
}

/// The worker loads the installed 11ty to tell its own plugins apart only when the site's code
/// loaded it: 11ty loads `node:vm`, which sent every build with a plugin function back to the walk.
#[test]
fn a_plugin_function_doesnt_make_the_worker_load_11ty() {
    if !has_node() || !node_freezes() {
        return;
    }
    let t = site(&[
        (
            "node_modules/@11ty/eleventy/package.json",
            r#"{"name":"@11ty/eleventy","version":"3.1.8","main":"index.js"}"#,
        ),
        (
            "node_modules/@11ty/eleventy/index.js",
            "require('node:vm');\nrequire('fs').writeFileSync(require('path').join(__dirname, 'loaded'), '');\nmodule.exports = {};\n",
        ),
        (
            ".eleventy.js",
            "module.exports = function (eleventyConfig) {\n  eleventyConfig.addPlugin(function mine(c) { c.addFilter('up', (s) => s.toUpperCase()); });\n  return { dir: { input: 'src', output: '_site' } };\n};\n",
        ),
        ("src/index.njk", "{{ 'a' | up }}"),
    ]);
    let o = build(
        t.path(),
        &["--js-config", "node", "--js-data", "node"],
        &[TRACE],
    );
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    assert_eq!(written(&t, "index.html").as_deref(), Some("A"));
    assert!(
        !t.path().join("node_modules/@11ty/eleventy/loaded").exists(),
        "{out}"
    );
    assert!(out.contains(FROZEN) && !out.contains(WALKED), "{out}");
}

/// A config that requires a sloppy file (which the worker loads as strict) and then `code`.
fn config_after_sloppy_file(code: &str) -> tempfile::TempDir {
    let config = format!(
        "const tag = require('./helper.js');\n{code}\nmodule.exports = function (eleventyConfig) {{\n  eleventyConfig.addFilter('tag', tag);\n  return {{ dir: {{ input: 'src', output: '_site' }} }};\n}};\n"
    );
    site(&[
        (
            "helper.js",
            "module.exports = function (s) { return '<' + s + '>'; };\n",
        ),
        (".eleventy.js", &config),
        ("src/index.njk", "{{ 'a' | tag | safe }}"),
    ])
}

/// Loading `node:vm` runs nothing, so the data is still frozen (#996).
#[test]
fn loading_vm_without_using_it_leaves_the_data_frozen() {
    if !has_node() || !node_freezes() {
        return;
    }
    for code in [
        "require('vm');",
        "require('node:vm');",
        "process.getBuiltinModule('node:vm');",
    ] {
        let t = config_after_sloppy_file(code);
        let o = build(t.path(), &["--js-config", "node"], &[TRACE]);
        let out = text(&o);
        assert!(o.status.success(), "{code}: {out}");
        assert_eq!(
            written(&t, "index.html").as_deref(),
            Some("<a>"),
            "{code}: {out}"
        );
        assert!(!out.contains("sent back"), "{code}: {out}");
        assert!(
            out.contains(FROZEN) && !out.contains(WALKED),
            "{code}: {out}"
        );
    }
}

/// 11ty's core loads `node:vm`, so a config that imports it for a plugin had every value walked
/// after every call (#996).
#[test]
fn a_config_that_imports_11ty_is_frozen() {
    if !has_node() || !node_freezes() {
        return;
    }
    let t = site(&[
        ("package.json", r#"{"type":"module"}"#),
        (
            "node_modules/@11ty/eleventy/package.json",
            r#"{"name":"@11ty/eleventy","version":"3.1.8","type":"module","main":"index.js"}"#,
        ),
        (
            "node_modules/@11ty/eleventy/index.js",
            "import vm from \"node:vm\";\nexport function HtmlBasePlugin() {}\n",
        ),
        (
            "eleventy.config.js",
            "import * as eleventy from \"@11ty/eleventy\";\nexport default function (c) {\n  c.addCollection('toots', (a) => a.getFilteredByGlob('src/toots/*.md'));\n  c.addFilter('sameDay', (toots, d) => toots.filter((t) => t.date.getTime() === d.getTime()).length);\n  return { dir: { input: 'src', output: '_site' } };\n}\n",
        ),
        ("src/toots/a.md", "---\ndate: 2020-01-01\n---\na\n"),
        ("src/toots/b.md", "---\ndate: 2020-01-02\n---\nb\n"),
        (
            "src/post.njk",
            "---\ndate: 2020-01-01\n---\n{{ collections.toots | sameDay(page.date) }}",
        ),
    ]);
    let o = build(t.path(), &["--js-config", "node"], &[TRACE]);
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    assert_eq!(
        written(&t, "post/index.html").as_deref(),
        Some("1"),
        "{out}"
    );
    assert!(out.contains(FROZEN) && !out.contains(WALKED), "{out}");
}

/// lightningcss's addon (a Sass or CSS plugin loads it with the config) only computes on what
/// it is handed, so it doesn't make the config load a second time; another addon does. The
/// files here aren't real addons: `dlopen` is asked for them and throws.
#[test]
fn loading_lightningcsss_addon_doesnt_load_the_config_again() {
    if !has_node() || !node_freezes() {
        return;
    }
    for (path, vouched) in [
        (
            "lightningcss-linux-x64-gnu/lightningcss.linux-x64-gnu.node",
            true,
        ),
        (
            "lightningcss-win32-x64-msvc/lightningcss.win32-x64-msvc.node",
            true,
        ),
        ("lightningcss/lightningcss.darwin-arm64.node", true),
        ("lightningcss-linux-x64-gnu/other.node", false),
        ("not-lightningcss/lightningcss.linux-x64-gnu.node", false),
    ] {
        let code = format!("try {{ require('./node_modules/{path}'); }} catch {{}}");
        let t = config_after_sloppy_file(&code);
        let addon = t.path().join("node_modules").join(path);
        std::fs::create_dir_all(addon.parent().unwrap()).unwrap();
        std::fs::write(addon, "not an addon").unwrap();
        let o = build(t.path(), &["--js-config", "node"], &[TRACE]);
        let out = text(&o);
        assert!(o.status.success(), "{path}: {out}");
        assert_eq!(
            written(&t, "index.html").as_deref(),
            Some("<a>"),
            "{path}: {out}"
        );
        assert_eq!(!out.contains("sent back"), vouched, "{path}: {out}");
    }
}

/// Once a file has ruled out freezing, the build walks: rewriting the files loaded after it as
/// strict would only make them slow to load (a plugin's compiled Sass is megabytes).
#[test]
fn files_after_one_that_cant_be_strict_load_as_written() {
    if !has_node() || !node_freezes() {
        return;
    }
    let t = site(&[
        (
            "old.js",
            "var o = { a: 1 };\nwith (o) { module.exports = a; }\n",
        ),
        (
            "helper.js",
            "module.exports = function (s) { return '<' + s + '>'; };\n",
        ),
        (
            ".eleventy.js",
            "'use strict';\nrequire('./old.js');\nconst tag = require('./helper.js');\nmodule.exports = function (eleventyConfig) {\n  eleventyConfig.addFilter('tag', tag);\n  return { dir: { input: 'src', output: '_site' } };\n};\n",
        ),
        ("src/index.njk", "{{ 'a' | tag | safe }}"),
    ]);
    let o = build(t.path(), &["--js-config", "node"], &[TRACE]);
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    assert_eq!(written(&t, "index.html").as_deref(), Some("<a>"), "{out}");
    assert!(out.contains("old.js is not in strict mode"), "{out}");
    assert!(
        out.contains("note: 0 files run as strict (worker)"),
        "{out}"
    );
}

/// Reading through the config's files is half of a small site's config load: each sloppy file is
/// parsed once for it, not once more to check the strict text V8 compiles anyway (#1086).
#[test]
fn each_file_looked_at_ahead_of_the_config_is_parsed_once() {
    if !has_node() || !node_freezes() {
        return;
    }
    let t = site(&[
        (
            "helper.js",
            "module.exports = function (s) { return '<' + s + '>'; };\n",
        ),
        (
            "other.js",
            "module.exports = function () { return this && this.x; };\n",
        ),
        (
            ".eleventy.js",
            "const tag = require('./helper.js');\nrequire('./other.js');\nmodule.exports = function (eleventyConfig) {\n  eleventyConfig.addFilter('tag', tag);\n  return { dir: { input: 'src', output: '_site' } };\n};\n",
        ),
        ("src/index.njk", "{{ 'a' | tag | safe }}"),
    ]);
    let o = build(t.path(), &["--js-config", "node"], &[TRACE]);
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    assert_eq!(written(&t, "index.html").as_deref(), Some("<a>"), "{out}");
    assert!(out.contains("3 files run as strict (worker)"), "{out}");
    let looked = out
        .lines()
        .find(|l| l.contains("looked ahead of the config"))
        .unwrap_or_else(|| panic!("{out}"));
    assert!(looked.ends_with(" 3 parses"), "{looked}\n{out}");
}

/// Code strict mode refuses to compile stays as written: V8 alone says so (#1086).
#[test]
fn a_file_strict_mode_cant_compile_loads_as_written() {
    if !has_node() || !node_freezes() {
        return;
    }
    for code in [
        "var n = 010;",
        "var s = '\\07';",
        "function f(a, a) {}",
        "var x = 1; delete x;",
        "var interface = 1;",
    ] {
        let helper =
            format!("{code}\nmodule.exports = function (s) {{ return '<' + s + '>'; }};\n");
        let t = site(&[
            ("helper.js", &helper),
            (
                ".eleventy.js",
                "'use strict';\nconst tag = require('./helper.js');\nmodule.exports = function (eleventyConfig) {\n  eleventyConfig.addFilter('tag', tag);\n  return { dir: { input: 'src', output: '_site' } };\n};\n",
            ),
            ("src/index.njk", "{{ 'a' | tag | safe }}"),
        ]);
        let o = build(t.path(), &["--js-config", "node"], &[TRACE]);
        let out = text(&o);
        assert!(o.status.success(), "{code}: {out}");
        assert_eq!(
            written(&t, "index.html").as_deref(),
            Some("<a>"),
            "{code}: {out}"
        );
        assert!(
            out.contains("helper.js is not in strict mode"),
            "{code}: {out}"
        );
    }
}

/// The files of #1097: `lib/sloppy.js` runs as strict, and its `probe` throws an error only
/// there; `lib/legacy.js` can't run as strict, so the build walks.
const SLOPPY_THEN_LEGACY: &[(&str, &str)] = &[
    (
        "lib/sloppy.js",
        "exports.mark = function () { return typeof this + arguments.length; };\nexports.probe = function () { try { Object.defineProperty({}, 'a', { get: () => 1 }).a = 2; } catch (e) {} };\n",
    ),
    (
        "lib/legacy.js",
        "function f(a) { arguments[0] = 2; return a; }\nwith ({ q: 1 }) { exports.q = f(q); }\n",
    ),
    ("src/p1.njk", "{{ 'x1' | probe }}"),
    ("src/p2.njk", "{{ 'x2' | probe }}"),
];

/// Where a file the config always loads can't run as strict, the build walks. That is known
/// before the first file loads, so none is loaded as strict, and no page is rendered by a
/// worker that is then sent back (#1097).
#[test]
fn a_build_that_will_walk_isnt_rendered_and_sent_back() {
    if !has_node() || !node_freezes() {
        return;
    }
    let body = "(c) => {\n  c.addFilter('probe', (v) => { probe(); return mark(v); });\n  return { dir: { input: 'src', output: '_site' } };\n};\n";
    for (what, extra) in [
        (
            "CommonJS",
            vec![(
                ".eleventy.js",
                format!(
                    "const {{ mark, probe }} = require('./lib/sloppy.js');\nrequire('./lib/legacy.js');\nmodule.exports = {body}"
                ),
            )],
        ),
        (
            "through a strict file and a package",
            vec![
                (
                    ".eleventy.js",
                    format!(
                        "const {{ mark, probe }} = require('./lib/sloppy.js');\nconst p = require('./lib/strict.js');\nmodule.exports = {body}"
                    ),
                ),
                (
                    "lib/strict.js",
                    "\"use strict\";\nObject.defineProperty(exports, \"__esModule\", { value: true });\nconst old = __importDefault(require(\"old\"));\nfunction __importDefault(m) { return { default: m }; }\nexports.old = old;\n".to_string(),
                ),
                (
                    "node_modules/old/package.json",
                    "{\"name\":\"old\",\"main\":\"./main\"}".to_string(),
                ),
                (
                    "node_modules/old/main.js",
                    "module.exports = require('../../lib/legacy');\n".to_string(),
                ),
            ],
        ),
        (
            "ES module",
            vec![(
                "eleventy.config.mjs",
                format!(
                    "import {{\n  mark,\n  probe,\n}} from './lib/sloppy.js';\nimport './lib/legacy.js';\nexport default {body}"
                ),
            )],
        ),
    ] {
        let mut files = SLOPPY_THEN_LEGACY.to_vec();
        files.extend(extra.iter().map(|(p, s)| (*p, s.as_str())));
        let t = site(&files);
        let o = build(
            t.path(),
            &["--js-config", "node", "--js-data", "node"],
            &[TRACE],
        );
        let out = text(&o);
        assert!(o.status.success(), "{what}: {out}");
        assert_eq!(
            written(&t, "p1/index.html").as_deref(),
            Some("object1"),
            "{what}: {out}"
        );
        assert_eq!(
            out.matches("phase: build done").count(),
            1,
            "{what}: rendered more than once: {out}"
        );
        assert!(!out.contains("sent back"), "{what}: {out}");
        assert!(
            out.contains("legacy.js is not in strict mode"),
            "{what}: {out}"
        );
    }
}

/// Finding out that the build will walk doesn't parse every file the config loads: on most sites
/// that took longer than loading them (#1152). The file that settles it is found in the text.
#[test]
fn a_build_that_will_walk_is_found_out_without_parsing_every_file() {
    if !has_node() || !node_freezes() {
        return;
    }
    let mut files: Vec<(String, String)> = (0..40)
        .map(|i| {
            (
                format!("lib/m{i}.js"),
                format!(
                    "var made = {{}};\nexports.f{i} = function (s) {{ return made[s] || s; }};\n"
                ),
            )
        })
        .collect();
    let loads: String = (0..40)
        .map(|i| format!("var m{i} = require('./m{i}');\n"))
        .collect();
    files.push((
        "lib/index.js".into(),
        format!("{loads}var a = 1,\n  old = require('./legacy');\nexports.mark = function (v) {{ return old.f(v); }};\n"),
    ));
    files.push((
        "lib/legacy.js".into(),
        "exports.f = function (a) { arguments[0] = 2; return a; };\n".into(),
    ));
    files.push((
        ".eleventy.js".into(),
        "const { mark } = require('./lib/index.js');\nmodule.exports = (c) => {\n  c.addFilter('mark', (v) => mark(v));\n  return { dir: { input: 'src', output: '_site' } };\n};\n".into(),
    ));
    files.push(("src/index.njk".into(), "{{ 1 | mark }}".into()));
    let files: Vec<(&str, &str)> = files.iter().map(|(p, s)| (&**p, &**s)).collect();
    let t = site(&files);
    let o = build(
        t.path(),
        &["--js-config", "node", "--js-data", "node"],
        &[TRACE],
    );
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    assert_eq!(written(&t, "index.html").as_deref(), Some("2"), "{out}");
    assert!(out.contains("legacy.js is not in strict mode"), "{out}");
    let parses = parses(&out);
    assert!(parses <= 5, "{parses} parses: {out}");
}

/// Files that make a harmless function from text aren't parsed when another file's text already
/// shows that the build will walk (#1490).
#[test]
fn files_that_make_a_function_are_not_parsed_where_another_file_settles_it() {
    if !has_node() || !node_freezes() {
        return;
    }
    let mut files: Vec<(String, String)> = (0..20)
        .map(|i| {
            (
                format!("lib/m{i}.js"),
                format!("var all = Function('return this')();\nexports.f{i} = typeof all;\n"),
            )
        })
        .collect();
    let loads: String = (0..20).map(|i| format!("require('./m{i}');\n")).collect();
    files.push((
        "lib/index.js".into(),
        format!("{loads}var old = require('./legacy');\nexports.mark = old.f;\n"),
    ));
    files.push((
        "lib/legacy.js".into(),
        "exports.f = function (a) { arguments[0] = 2; return a; };\n".into(),
    ));
    files.push((
        ".eleventy.js".into(),
        "const { mark } = require('./lib/index.js');\nmodule.exports = (c) => {\n  c.addFilter('mark', (v) => mark(v));\n  return { dir: { input: 'src', output: '_site' } };\n};\n".into(),
    ));
    files.push(("src/index.njk".into(), "{{ 1 | mark }}".into()));
    let files: Vec<(&str, &str)> = files.iter().map(|(p, s)| (&**p, &**s)).collect();
    let t = site(&files);
    let o = build(
        t.path(),
        &["--js-config", "node", "--js-data", "node"],
        &[TRACE],
    );
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    assert_eq!(written(&t, "index.html").as_deref(), Some("2"), "{out}");
    assert!(out.contains("legacy.js is not in strict mode"), "{out}");
    let parses = parses(&out);
    assert!(parses <= 5, "{parses} parses: {out}");
}

/// An order check's Node that hasn't run any of the site's code has no file half written: a build
/// that is made again stops it at once (#1490).
#[test]
fn an_order_check_that_only_looks_ahead_is_stopped_when_the_build_is_made_again() {
    if !has_node() || !node_freezes() {
        return;
    }
    // Enough to look through that the build is sent back long before a replay is done with it.
    let body: String = (0..200)
        .map(|j| format!("exports.g{j} = function (a) {{ return [a, {j}].map(String); }};\n"))
        .collect();
    let mut files: Vec<(String, String)> = (0..40)
        .map(|i| (format!("lib/m{i}.js"), body.clone()))
        .collect();
    let loads: String = (0..40)
        .map(|i| format!("require('./lib/m{i}.js');\n"))
        .collect();
    // The value is frozen, and the write to it sends the build back.
    files.push((
        ".eleventy.js".into(),
        format!("'use strict';\n{loads}const info = require('./src/_data/info.js');\nmodule.exports = (c) => {{\n  c.addCollection('empty', () => {{ try {{ info.n = 1; }} catch {{}} return []; }});\n  return {{ dir: {{ input: 'src', output: '_site' }} }};\n}};\n"),
    ));
    files.push((
        "src/_data/info.js".into(),
        "module.exports = { n: 1 };\n".into(),
    ));
    files.push((
        "src/index.njk".into(),
        "{{ info.n }}{{ collections.empty.length }}".into(),
    ));
    let files: Vec<(&str, &str)> = files.iter().map(|(p, s)| (&**p, &**s)).collect();
    let t = site(&files);
    let o = build(
        t.path(),
        &["--js-config", "node", "--js-data", "node"],
        &[TRACE, ("BRRRTY_JS_EXPORTS", "freeze")],
    );
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    assert_eq!(written(&t, "index.html").as_deref(), Some("10"), "{out}");
    assert!(out.contains("the build is made again"), "{out}");
    let loaded = out.matches("note: the config's files loaded").count();
    // The first build's Node, then the second's and the two of its order check.
    assert_eq!(loaded, 4, "{out}");
}

/// A file that makes a function from text as it loads makes the build walk, and its text says
/// where to look: the other files aren't parsed to learn it (#1315). `uglify-js` does this, and
/// `html-minifier`, which is strict, loads it.
#[test]
fn a_function_made_from_text_is_found_without_parsing_every_file() {
    if !has_node() || !node_freezes() {
        return;
    }
    let mut files: Vec<(String, String)> = (0..40)
        .map(|i| {
            (
                format!("node_modules/maker/m{i}.js"),
                format!(
                    "var made = {{}};\nmade.f{i} = function (s) {{ return s; }};\nmodule.exports = made;\n"
                ),
            )
        })
        .collect();
    let loads: String = (0..40).map(|i| format!("require('./m{i}');\n")).collect();
    files.push((
        "node_modules/maker/index.js".into(),
        format!("var fs = require('fs');\n{loads}new Function('exports', 'exports.f = function (v) {{ return v + 1; }};')(exports);\n"),
    ));
    files.push((
        "lib/strict.js".into(),
        "'use strict';\nvar maker = require('maker');\nexports.mark = function (v) { return maker.f(v); };\n".into(),
    ));
    files.push((
        ".eleventy.js".into(),
        "const { mark } = require('./lib/strict.js');\nmodule.exports = (c) => {\n  c.addFilter('mark', (v) => mark(v));\n  return { dir: { input: 'src', output: '_site' } };\n};\n".into(),
    ));
    files.push(("src/index.njk".into(), "{{ 1 | mark }}".into()));
    let files: Vec<(&str, &str)> = files.iter().map(|(p, s)| (&**p, &**s)).collect();
    let t = site(&files);
    let o = build(
        t.path(),
        &["--js-config", "node", "--js-data", "node"],
        &[TRACE],
    );
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    assert_eq!(written(&t, "index.html").as_deref(), Some("2"), "{out}");
    assert!(
        out.contains("makes a function from text (`new Function`)"),
        "{out}"
    );
    let parses = parses(&out);
    assert!(parses <= 5, "{parses} parses: {out}");
}

/// `'use strict'` without a semicolon, as many packages write it, is known by the text for what it is
/// when a word starts the next line: none of these files is parsed to learn that (brrrty#1318).
#[test]
fn a_directive_without_a_semicolon_is_known_without_parsing_the_file() {
    if !has_node() || !node_freezes() {
        return;
    }
    let starts = [
        "'use strict'\n\n",
        "'use strict' // so\n",
        "\"use strict\"\n'more'\n",
    ];
    let mut files: Vec<(String, String)> = (0..40)
        .map(|i| {
            let start = starts[i % starts.len()];
            (
                format!("node_modules/strict/m{i}.js"),
                format!("{start}exports.f{i} = function (s) {{ return s }}\n"),
            )
        })
        .collect();
    let loads: String = (0..40)
        .map(|i| format!("const m{i} = require('./m{i}')\n"))
        .collect();
    files.push((
        "node_modules/strict/index.js".into(),
        format!("'use strict'\n{loads}require('node:inspector/promises')\nexports.mark = function (v) {{ return m0.f0(v) + 1 }}\n"),
    ));
    files.push((
        ".eleventy.js".into(),
        "const { mark } = require('strict');\nmodule.exports = (c) => {\n  c.addFilter('mark', (v) => mark(v));\n  return { dir: { input: 'src', output: '_site' } };\n};\n".into(),
    ));
    files.push(("src/index.njk".into(), "{{ 1 | mark }}".into()));
    let files: Vec<(&str, &str)> = files.iter().map(|(p, s)| (&**p, &**s)).collect();
    let t = site(&files);
    let o = build(
        t.path(),
        &["--js-config", "node", "--js-data", "node"],
        &[TRACE],
    );
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    assert_eq!(written(&t, "index.html").as_deref(), Some("2"), "{out}");
    assert!(
        out.contains("the site's code loads node:inspector/promises"),
        "{out}"
    );
    let parses = parses(&out);
    assert!(parses <= 5, "{parses} parses: {out}");
}

/// Only a function made as the file loads, from text the worker can't vouch for, settles it
/// ahead: one in a function or a branch may never be made, and `Function("return this")` writes
/// nothing.
#[test]
fn a_function_that_may_not_be_made_from_text_leaves_the_data_frozen() {
    if !has_node() || !node_freezes() {
        return;
    }
    let t = site(&[
        (
            "lib/maker.js",
            "var root = Function('return this')();\nvar never = function () { return new Function('a', 'return a'); };\nif (!root) { new Function('a', 'return a'); }\nexports.other = root && typeof never;\nexports.mark = function (v) { return v + 1; };\n",
        ),
        (
            ".eleventy.js",
            "const { mark } = require('./lib/maker.js');\nmodule.exports = (c) => {\n  c.addFilter('mark', (v) => mark(v));\n  return { dir: { input: 'src', output: '_site' } };\n};\n",
        ),
        ("src/index.njk", "{{ 1 | mark }}"),
    ]);
    let o = build(
        t.path(),
        &["--js-config", "node", "--js-data", "node"],
        &[TRACE],
    );
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    assert_eq!(written(&t, "index.html").as_deref(), Some("2"), "{out}");
    assert!(out.contains(FROZEN), "{out}");
}

/// How many files the worker parsed before it loaded the config.
fn parses(out: &str) -> usize {
    out.split_once("looked ahead of the config in ")
        .and_then(|(_, r)| r.split_once(" ms, "))
        .and_then(|(_, r)| r.split(' ').next())
        .and_then(|n| n.parse().ok())
        .unwrap_or_else(|| panic!("no count of parses: {out}"))
}

/// A package's file of several megabytes (sass has one) takes longer to parse than most sites take
/// to build, only to learn that the build walks. The site's own files are still looked through:
/// one may be data that is worth freezing.
#[test]
fn a_very_large_package_file_isnt_parsed_to_learn_that_the_build_walks() {
    if !has_node() || !node_freezes() {
        return;
    }
    let big = format!(
        "var made = {{}};\nexports.mark = function (a) {{ return a + arguments.length; }};\n{}",
        "// a line that makes the file large\n".repeat(40_000)
    );
    for (file, walks) in [("node_modules/big/index.js", true), ("lib/big.js", false)] {
        let t = site(&[
            (file, &big),
            (
                ".eleventy.js",
                &format!(
                    "'use strict';\nconst big = require('./{file}');\nmodule.exports = (c) => {{\n  c.addFilter('mark', (v) => big.mark(v));\n  return {{ dir: {{ input: 'src', output: '_site' }} }};\n}};\n"
                ),
            ),
            ("src/index.njk", "{{ 1 | mark }}"),
        ]);
        let o = build(
            t.path(),
            &["--js-config", "node", "--js-data", "node"],
            &[TRACE],
        );
        let out = text(&o);
        assert!(o.status.success(), "{file}: {out}");
        assert_eq!(
            written(&t, "index.html").as_deref(),
            Some("2"),
            "{file}: {out}"
        );
        assert_eq!(out.contains(FROZEN), !walks, "{file}: {out}");
        if walks {
            assert!(out.contains("too large to look through"), "{file}: {out}");
            // The config alone, to see that it always loads the file.
            assert!(parses(&out) <= 1, "{file}: {out}");
        }
    }
}

/// Asking which version Node is takes a Node of its own, about 50 ms, and the config's worker
/// doesn't have to wait for the answer to start (#1152).
#[cfg(unix)]
#[test]
fn the_worker_starts_while_node_says_what_it_is() {
    use std::os::unix::fs::PermissionsExt;
    if !has_node() {
        return;
    }
    let t = site(&[
        (
            "slow-node",
            "#!/bin/sh\nif [ \"$1\" = -e ]; then\n  sleep 1\n  echo answered >> order.txt\nelse\n  echo worker >> order.txt\nfi\nexec node \"$@\"\n",
        ),
        (
            ".eleventy.js",
            "module.exports = (c) => {\n  c.addFilter('tag', (s) => '<' + s + '>');\n  return { dir: { input: 'src', output: '_site' } };\n};\n",
        ),
        ("src/index.njk", "{{ 'a' | tag | safe }}"),
    ]);
    let node = t.path().join("slow-node");
    std::fs::set_permissions(&node, std::fs::Permissions::from_mode(0o755)).unwrap();
    let o = build(
        t.path(),
        &["--js-config", "node", "--no-order-check"],
        &[("BRRRTY_NODE", node.to_str().unwrap())],
    );
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    assert_eq!(written(&t, "index.html").as_deref(), Some("<a>"), "{out}");
    assert_eq!(
        written(&t, "../order.txt").as_deref(),
        Some("worker\nanswered\n"),
        "{out}"
    );
}

/// What was started as the worker before it turned out not to be Node is stopped, not waited for.
#[cfg(unix)]
#[test]
fn a_worker_that_isnt_node_is_stopped_at_once() {
    use std::os::unix::fs::PermissionsExt;
    let t = site(&[
        (
            "not-node",
            "#!/bin/sh\nif [ \"$1\" = -e ]; then\n  echo '[\"v24.3.0\",\"2025b\",\"77.1\",\"function\",\"Bun\"]'\nelse\n  exec sleep 60\nfi\n",
        ),
        (
            ".eleventy.js",
            "module.exports = () => ({ dir: { input: 'src', output: '_site' } });\n",
        ),
        ("src/index.njk", "a"),
    ]);
    let node = t.path().join("not-node");
    std::fs::set_permissions(&node, std::fs::Permissions::from_mode(0o755)).unwrap();
    let start = std::time::Instant::now();
    let o = build(
        t.path(),
        &["--js-config", "node"],
        &[("BRRRTY_NODE", node.to_str().unwrap())],
    );
    let out = text(&o);
    assert!(!o.status.success(), "{out}");
    assert!(
        out.contains("the 11ty config can't run") && out.contains("it is Bun"),
        "{out}"
    );
    let took = start.elapsed();
    assert!(took < std::time::Duration::from_secs(10), "{took:?}: {out}");
}

/// Only files that are sure to load count: one the config names but may never load, or that
/// only a `require` would find, doesn't make the build walk.
#[test]
fn a_file_that_may_never_load_doesnt_make_the_build_walk() {
    if !has_node() || !node_freezes() {
        return;
    }
    let end = "(c) => {\n  c.addFilter('tag', (s) => '<' + s + '>');\n  return { dir: { input: 'src', output: '_site' } };\n};\n";
    let legacy = "with ({ q: 1 }) { exports.q = q; }\n";
    for (config, before) in [
        (
            ".eleventy.js",
            "if (process.env.NEVER_SET) require('./legacy.js');\nconst later = () => require('./legacy.js');\nconst or = true || require('./legacy.js');\nmodule.exports = ",
        ),
        (
            ".eleventy.js",
            "'use strict';\n/*\nconst old = require('./legacy.js');\n*/\nfunction later() {\n  return require('./legacy.js');\n}\nmodule.exports = ",
        ),
        (
            "eleventy.config.mjs",
            "import 'dual';\n/*\nimport './legacy.js';\n*/\nconst text = `\nimport './legacy.js';\n`;\nexport default ",
        ),
    ] {
        let t = site(&[
            (config, &format!("{before}{end}")),
            ("legacy.js", legacy),
            (
                "node_modules/dual/package.json",
                r#"{"name":"dual","exports":{"import":"./i.mjs","require":"./r.cjs"}}"#,
            ),
            ("node_modules/dual/i.mjs", "export default 1;\n"),
            ("node_modules/dual/r.cjs", legacy),
            ("src/index.njk", "{{ 'a' | tag | safe }}"),
        ]);
        let o = build(
            t.path(),
            &["--js-config", "node", "--js-data", "node"],
            &[TRACE],
        );
        let out = text(&o);
        assert!(o.status.success(), "{before}: {out}");
        assert_eq!(
            written(&t, "index.html").as_deref(),
            Some("<a>"),
            "{before}: {out}"
        );
        assert!(out.contains(FROZEN), "{before}: {out}");
    }
}

/// Using it does: code the worker never saw may tell that a file runs as strict.
#[test]
fn using_vm_after_a_file_loaded_as_strict_loads_the_config_again() {
    if !has_node() || !node_freezes() {
        return;
    }
    for code in [
        "load('node:vm').runInThisContext('1');",
        "new (load('node:vm').Script)('1');",
        "new (load('node:vm').Script.prototype.constructor)('1');",
        "process.getBuiltinModule('node:vm').runInNewContext('1');",
        "load('node:v8').serialize(1);",
    ] {
        let t = config_after_sloppy_file(&format!("const load = (id) => require(id);\n{code}"));
        let o = build(t.path(), &["--js-config", "node"], &[TRACE]);
        let out = text(&o);
        assert!(o.status.success(), "{code}: {out}");
        assert_eq!(
            written(&t, "index.html").as_deref(),
            Some("<a>"),
            "{code}: {out}"
        );
        assert!(out.contains("sent back"), "{code}: {out}");
    }
}

/// The replay check's workers load files as strict only to watch frozen values: where the build
/// walks, rewriting every file again only makes them slow to load.
#[test]
fn a_walking_builds_replay_check_loads_files_as_written() {
    if !has_node() || !node_freezes() {
        return;
    }
    let t = site(&[
        (
            "helper.js",
            "const made = {};\nmodule.exports = function (s) { return made[s] || (made[s] = '<' + s + '>'); };\n",
        ),
        // Strict mode would change it, so the build walks from where it loads.
        (
            "legacy.js",
            "module.exports = (function (a) { return arguments[0]; })(1);\n",
        ),
        (
            ".eleventy.js",
            "const tag = require('./helper.js');\nrequire(['./legacy.js'][0]);\nmodule.exports = function (eleventyConfig) {\n  eleventyConfig.addFilter('tag', tag);\n  return { dir: { input: 'src', output: '_site' } };\n};\n",
        ),
        ("src/a.njk", "{{ 'a' | tag | safe }}"),
        ("src/b.njk", "{{ 'b' | tag | safe }}"),
    ]);
    let o = build(t.path(), &["--js-config", "node"], &[TRACE]);
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    assert_eq!(written(&t, "a/index.html").as_deref(), Some("<a>"), "{out}");
    assert!(out.contains("2 files run as strict (worker)"), "{out}");
    assert!(out.contains("0 files run as strict (replay)"), "{out}");
    assert!(!out.contains("2 files run as strict (replay)"), "{out}");
}

/// Where the build walks, nothing is frozen and no file runs as strict, so the replay check's
/// workers have nothing to watch for: errors the config catches while it loads don't stop them,
/// and they load it no slower than the build did (#604).
#[test]
fn a_walking_builds_replay_check_does_not_watch_the_config_load() {
    if !has_node() || !node_freezes() {
        return;
    }
    let t = site(&[
        (
            ".eleventy.js",
            "require('node:inspector/promises');\nconst made = {};\nfor (let i = 0; i < 300; i++) { try { throw new Error('caught'); } catch {} }\nmodule.exports = function (eleventyConfig) {\n  eleventyConfig.addFilter('tag', (s) => made[s] || (made[s] = '<' + s + '>'));\n  return { dir: { input: 'src', output: '_site' } };\n};\n",
        ),
        ("src/a.njk", "{{ 'a' | tag | safe }}"),
        ("src/b.njk", "{{ 'b' | tag | safe }}"),
    ]);
    let o = build(t.path(), &["--js-config", "node"], &[TRACE]);
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    assert_eq!(written(&t, "a/index.html").as_deref(), Some("<a>"), "{out}");
    assert!(out.contains("the replay check took"), "{out}");
    let stops: Vec<usize> = out
        .lines()
        .filter_map(|l| {
            let (_, n) = l.split_once("the watcher stopped at ")?;
            n.split(' ').next()?.parse().ok()
        })
        .collect();
    // The build's own worker and the two replays'.
    assert_eq!(stops.len(), 3, "{out}");
    assert!(stops.iter().all(|n| *n < 300), "{stops:?}\n{out}");
}

/// The trace says what each function cost a replay. The worker sends quick
/// replies together, so the time once went to whichever function's reply came
/// first in a batch: here to `quick`, on a real site to a filter that reads a
/// small file rather than to the transforms (#909).
#[test]
fn the_trace_gives_a_replays_time_to_the_function_that_took_it() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/_data/d.js",
            "let n = 0;\nmodule.exports = { slow(i) { n++; Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 20); return i; }, quick(i) { n++; return i; } };\n",
        ),
        (
            "src/a.njk",
            "{% for i in range(0, 30) %}{{ d.slow(i) }}{{ d.quick(i) }}{% endfor %}",
        ),
    ]);
    let o = build(t.path(), &[], &[TRACE]);
    let out = text(&o);
    assert_eq!(o.status.code(), Some(0), "{out}");
    // Both replays give both functions' times, and the 600 ms are `slow`'s.
    let took: Vec<(&str, f64)> = out
        .lines()
        .filter_map(|l| l.strip_prefix("note:   replay: 30 call of function #"))
        .filter_map(|l| l.strip_suffix(" s")?.split_once(", "))
        .map(|(handle, secs)| (handle, secs.parse().unwrap()))
        .collect();
    let of = |handle| -> Vec<f64> {
        let mine = took.iter().filter(|(h, _)| *h == handle);
        mine.map(|(_, secs)| *secs).collect()
    };
    let (slow, quick) = (of("0"), of("1"));
    assert_eq!((slow.len(), quick.len()), (2, 2), "{out}");
    assert!(slow.iter().all(|s| *s >= 0.5), "{took:?}\n{out}");
    assert!(quick.iter().all(|s| *s < 0.1), "{took:?}\n{out}");
}

/// The harness seeds `Math.random` in both builds, so each draw follows the
/// calls made before it: a seeded build makes the pages' calls in 11ty's order.
#[test]
fn a_seeded_math_random_is_drawn_in_11tys_page_order() {
    if !has_node() {
        return;
    }
    let draws = "module.exports = { draw: () => Math.floor(Math.random() * 1e9) };";
    let names: Vec<String> = (0..40).map(|i| format!("src/p{i:02}.njk")).collect();
    let mut files = vec![("brrrty.config.rhai", ON), ("src/_data/h.js", draws)];
    files.extend(names.iter().map(|n| (n.as_str(), "{{ h.draw() }}")));
    let t = site(&files);
    let shim = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../xtask/src/seed-random.cjs"
    );
    // 11ty draws one number per page, in input path order.
    let eleventy = Command::new("node")
        .args([
            "--require",
            shim,
            "-p",
            "const h = require('./src/_data/h.js'); Array.from({ length: 40 }, h.draw).join()",
        ])
        .current_dir(t.path())
        .env("BRRRTY_JS_RANDOM_SEED", "1")
        .output()
        .unwrap();
    let o = build(t.path(), &[], &[("BRRRTY_JS_RANDOM_SEED", "1")]);
    assert!(o.status.success(), "{}", text(&o));
    let drawn: Vec<String> = (0..40)
        .map(|i| written(&t, &format!("p{i:02}/index.html")).unwrap_or_default())
        .collect();
    assert_eq!(
        drawn.join(","),
        String::from_utf8_lossy(&eleventy.stdout).trim()
    );
}

/// That build is made again one page at a time, so what the first run does after its first draw is
/// thrown away: it stops there (brrrty#1142).
#[test]
fn a_seeded_draw_stops_the_run_that_is_made_again() {
    if !has_node() {
        return;
    }
    // Outside the project: a run made again starts without the files the one before it wrote.
    let log = tempfile::tempdir().unwrap();
    let log = log.path().join("calls.txt");
    let draws = "const fs = require('fs');\n\
        module.exports = { draw(i) { fs.appendFileSync(process.env.CALLS, process.pid + '\\n'); \
        Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 2); return i + (Math.random() < 2 ? 'x' : ''); } };";
    let pages: Vec<(String, String)> = (0..400)
        .map(|i| (format!("src/p{i:03}.njk"), format!("{{{{ h.draw({i}) }}}}")))
        .collect();
    let mut files = vec![("brrrty.config.rhai", ON), ("src/_data/h.js", draws)];
    files.extend(pages.iter().map(|(n, t)| (n.as_str(), t.as_str())));
    let t = site(&files);
    let env = [
        ("BRRRTY_JS_RANDOM_SEED", "1"),
        ("CALLS", log.to_str().unwrap()),
        TRACE,
    ];
    let o = build(t.path(), &[], &env);
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    assert!(out.contains("seeded random numbers were drawn"), "{out}");
    for i in [0, 200, 399] {
        let page = written(&t, &format!("p{i:03}/index.html"));
        assert_eq!(page.as_deref(), Some(format!("{i}x").as_str()), "{out}");
    }
    let calls = std::fs::read_to_string(&log).unwrap();
    let first = calls.lines().next().unwrap();
    let made = calls.lines().filter(|l| *l == first).count();
    assert!(made < 200, "the first run made {made} of its 400 calls");
}

/// The pages are written by the time an `eleventy.after` handler runs, so what it draws makes no
/// build again: 11ty runs the handler once (brrrty#1142).
#[test]
fn a_seeded_draw_in_an_after_handler_makes_no_build_again() {
    if !has_node() {
        return;
    }
    let on = format!("{ON}config.set_js_config(\"node\");\n");
    for draw in ["Math.random()", "require('crypto').randomUUID()"] {
        let config = format!(
            "const fs = require('fs');\n\
            module.exports = (c) => {{\n\
            c.addFilter('up', (s) => String(s).toUpperCase());\n\
            c.on('eleventy.after', () => {{ {draw}; fs.appendFileSync(process.env.AFTER, 'after\\n'); }});\n\
            return {{ dir: {{ input: 'src' }} }};\n\
            }};\n"
        );
        for page in ["{{ 'a' | up }}", "no call"] {
            let t = site(&[
                ("brrrty.config.rhai", on.as_str()),
                ("eleventy.config.js", config.as_str()),
                ("src/a.njk", page),
                ("src/b.njk", page),
                ("src/c.njk", page),
            ]);
            // Outside the project: a run made again starts without the files the one before it wrote.
            let log = tempfile::tempdir().unwrap();
            let log = log.path().join("after.txt");
            let env = [
                ("BRRRTY_JS_RANDOM_SEED", "1"),
                ("AFTER", log.to_str().unwrap()),
                TRACE,
            ];
            let o = build(t.path(), &[], &env);
            let out = text(&o);
            assert!(o.status.success(), "{out}");
            let ran = std::fs::read_to_string(&log).unwrap();
            assert_eq!(ran, "after\n", "{draw}, {page}: {out}");
            assert!(!out.contains("the build is made again"), "{out}");
        }
    }
}

/// The same for `crypto`'s draws (brrrty#1198), as nanoid makes its ids.
#[test]
fn a_seeded_crypto_draws_the_same_bytes_as_11tys_in_page_order() {
    if !has_node() {
        return;
    }
    if node_version::older_than(19, 0, "there is no global `crypto`, in 11ty either") {
        return;
    }
    let draws = "const c = require('crypto');\n\
        module.exports = { draw: () => [c.randomBytes(4).toString('hex'), c.randomUUID(), \
        Buffer.from(globalThis.crypto.getRandomValues(new Uint8Array(4))).toString('hex'), \
        c.randomInt(1000000)].join('.') };";
    let names: Vec<String> = (0..40).map(|i| format!("src/p{i:02}.njk")).collect();
    let mut files = vec![("brrrty.config.rhai", ON), ("src/_data/h.js", draws)];
    files.extend(names.iter().map(|n| (n.as_str(), "{{ h.draw() }}")));
    let t = site(&files);
    let shim = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../xtask/src/seed-random.cjs"
    );
    let eleventy = Command::new("node")
        .args([
            "--require",
            shim,
            "-p",
            "const h = require('./src/_data/h.js'); Array.from({ length: 40 }, h.draw).join()",
        ])
        .current_dir(t.path())
        .env("BRRRTY_JS_RANDOM_SEED", "1")
        .output()
        .unwrap();
    let o = build(t.path(), &[], &[("BRRRTY_JS_RANDOM_SEED", "1")]);
    assert!(o.status.success(), "{}", text(&o));
    let drawn: Vec<String> = (0..40)
        .map(|i| written(&t, &format!("p{i:02}/index.html")).unwrap_or_default())
        .collect();
    assert_eq!(
        drawn.join(","),
        String::from_utf8_lossy(&eleventy.stdout).trim()
    );
}

/// brrrty#1129: a paginated template that fails takes `collections` away from
/// the pages; a function then given `collections.post` must not be reported as
/// throwing in 11ty, which has the collections.
#[test]
fn a_function_given_missing_collections_reports_why_they_are_missing() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/_data/helpers.js",
            "module.exports = { urls: (list) => list.filter(Boolean).map((x) => x.url).join() };",
        ),
        ("src/a.njk", "---\ntags: post\n---\na"),
        (
            "src/list.njk",
            "---\npagination:\n  data: collections.post\n  size: 1\n  alias: p\npermalink: \"{{ p.url | nosuchfilter }}\"\n---\nx",
        ),
        ("src/index.njk", "{{ helpers.urls(collections.post) }}"),
    ]);
    let o = build(t.path(), &[], &[]);
    assert_eq!(o.status.code(), Some(1));
    let out = text(&o);
    assert!(!out.contains("11ty stops the whole build"), "{out}");
    assert!(
        out.contains("the collections would be missing its pages"),
        "{out}"
    );
}

/// A large value a data file gave is one the worker has as text already: a function handed it is
/// told which, and Brrrty doesn't send it back.
#[test]
fn a_large_data_value_is_not_sent_back_to_node() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        ("package.json", "{\"type\":\"commonjs\"}"),
        (
            "eleventy.config.js",
            "module.exports = (c) => { c.addFilter(\"last\", (l) => l[l.length - 1].t.slice(0, 5)); return { dir: { input: \"src\" } }; };",
        ),
        (
            "src/_data/big.js",
            "module.exports = () => Array.from({ length: 2000 }, (_, i) => ({ n: i, t: \"word \".repeat(100) }));",
        ),
        ("src/a.njk", "{{ big | last }}"),
    ]);
    let o = build(
        t.path(),
        &[
            "--js-config",
            "node",
            "--js-data",
            "node",
            // The order check's workers have no such texts: each value is sent to them.
            "--no-order-check",
        ],
        &[TRACE],
    );
    let err = text(&o);
    assert!(o.status.success(), "{err}");
    let page = fs::read_to_string(t.path().join("_site/a/index.html")).unwrap();
    assert_eq!(page, "word ");
    // The value is a megabyte.
    let sent: Vec<&str> = err
        .lines()
        .filter(|l| l.contains("definitions ("))
        .collect();
    assert!(!sent.is_empty(), "{err}");
    assert!(
        sent.iter().all(|l| l.contains("definitions (0.0 MB) sent")),
        "{sent:?}"
    );
}

/// The walk that makes the text of a data file's plain value also notes what is in it: the checks
/// for a change go by that, and make no complete record of it. A part may be in several places.
#[test]
fn a_plain_data_value_is_recorded_as_its_text_is_made() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        ("package.json", "{\"type\":\"commonjs\"}"),
        (
            "eleventy.config.js",
            "module.exports = (c) => { c.addFilter(\"sum\", (d) => d.all.length + d.top[0].tags[0]); return { dir: { input: \"src\" } }; };",
        ),
        (
            "src/_data/big.js",
            r#"module.exports = () => {
  const tags = ["a", ["b"]];
  const all = Array.from({ length: 300 }, (_, n) => ({ n, none: undefined, tags }));
  return { all, by: { first: all[0] }, top: [...all].reverse(), last: { n: 7 } };
};"#,
        ),
        (
            "src/_data/other.js",
            "module.exports = { a: [1, { b: 2 }] };",
        ),
        (
            "src/a.njk",
            "{{ big | sum }}{{ big.top[0].n }}{{ big.by.first.tags[1][0] }}{{ other.a[1].b }}",
        ),
    ]);
    for exports in ["freeze", "walk"] {
        let o = build(
            t.path(),
            &[
                "--js-config",
                "node",
                "--js-data",
                "node",
                "--no-order-check",
            ],
            &[TRACE, ("BRRRTY_JS_EXPORTS", exports)],
        );
        let err = text(&o);
        assert!(o.status.success(), "{err}");
        let page = fs::read_to_string(t.path().join("_site/a/index.html")).unwrap();
        assert_eq!(page, "300a299b2", "{exports}");
        let note: Vec<&str> = (err.lines())
            .filter(|l| l.contains("complete records"))
            .collect();
        assert_eq!(
            note,
            ["note: complete records of values went over 0 lists and objects"],
            "{exports}"
        );
    }
}

/// Nor is one with a part that it holds in several places: a function finds the same list or object
/// in each of them, and the one a template picked out of it.
#[test]
fn a_large_data_value_with_shared_parts_is_not_sent_back_to_node() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        ("package.json", "{\"type\":\"commonjs\"}"),
        (
            "eleventy.config.js",
            r#"module.exports = (c) => {
  c.addFilter("look", (d, row) => [
    d.top[0] === d.all[1999], // one object in two lists
    d.top[0].tags === d.all[0].tags, // one list in all of them
    d.by.first === d.all[0], // 11ty copies an object that only objects lead to
    d.by.first.tags === d.all[0].tags, // but not a list in it
    d.all.indexOf(row),
    d.top.indexOf(row),
    d.last.n,
    d.none,
  ].join(" "));
  return { dir: { input: "src" } };
};"#,
        ),
        (
            "src/_data/big.js",
            r#"module.exports = () => {
  const tags = ["a", ["b"]];
  const all = Array.from({ length: 2000 }, (_, n) => ({ n, none: undefined, tags, t: "word ".repeat(100) }));
  return { all, by: { first: all[0] }, top: [...all].reverse(), none: -0, last: { n: 7 } };
};"#,
        ),
        ("src/a.njk", "{{ big | look(big.top[3]) }}"),
    ]);
    let build = |args: &[&str]| {
        let all = [&["--js-config", "node", "--js-data", "node"], args].concat();
        let o = build(t.path(), &all, &[TRACE]);
        let err = text(&o);
        assert!(o.status.success(), "{err}");
        let page = fs::read_to_string(t.path().join("_site/a/index.html")).unwrap();
        assert_eq!(page, "true true false true 1996 3 7 0", "{args:?}");
        err
    };
    // The order check's workers are sent each value.
    build(&[]);
    let err = build(&["--no-order-check"]);
    let sent: Vec<&str> = err
        .lines()
        .filter(|l| l.contains("definitions ("))
        .collect();
    assert!(!sent.is_empty(), "{err}");
    assert!(
        sent.iter().all(|l| l.contains("definitions (0.0 MB) sent")),
        "{sent:?}"
    );
}
