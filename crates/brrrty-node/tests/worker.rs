//! The worker and its client, against real Node: lifecycle, framing, crashes
//! and finding Node.

use std::fs;
use std::path::Path;
use std::process::Command;

use brrrty_js::Value;
use brrrty_js::runtime::{Begun, JsResult, JsRuntime, Op, Settle, This};
use brrrty_node::{NodeMissing, RunMode, Worker, find_node};

mod watch;

fn node() -> Option<brrrty_node::NodeInfo> {
    watch::started();
    match find_node(None) {
        Ok(n) => Some(n),
        Err(e) => {
            if std::env::var_os("CI").is_some() {
                panic!("CI needs Node for these tests: {e}");
            }
            eprintln!("skipped: {e}");
            None
        }
    }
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

fn ok<T: std::fmt::Debug>(r: JsResult<T>) -> T {
    match r {
        JsResult::Ok(v) => v,
        other => panic!("{other:?}"),
    }
}

fn get<'a>(v: &'a Value, k: &str) -> &'a Value {
    match v {
        Value::Object(o) => &o[k],
        other => panic!("not an object: {other:?}"),
    }
}

/// Whether a process with this id still runs.
fn alive(pid: u32) -> bool {
    Command::new("kill")
        .args(["-0", &pid.to_string()])
        .stderr(std::process::Stdio::null())
        .status()
        .expect("kill")
        .success()
}

#[test]
fn loads_a_file_and_calls_its_function_with_the_argument() {
    let Some(node) = node() else { return };
    let t = site(&[
        ("a.js", "module.exports = { a: 1 };"),
        ("f.js", "module.exports = (arg) => ({ got: arg.x, n: 2 });"),
    ]);
    let mut w = Worker::start(&node, t.path(), RunMode::Build).expect("starts");
    ok(w.set_argument(&Value::from_json(&serde_json::json!({"x": "hi"}))));
    let a = ok(w.load(&t.path().join("a.js"), true));
    assert_eq!(get(&a.value, "a"), &Value::Number(1.0));
    let f = ok(w.load(&t.path().join("f.js"), true));
    assert_eq!(get(&f.value, "got"), &Value::String("hi".into()));
    // Not called: the function stays a handle.
    let raw = ok(w.load(&t.path().join("f.js"), false));
    assert_eq!(raw.functions.len(), 1);
    let called = ok(w.call(
        raw.functions[0].1,
        This::Opaque("nothing"),
        &[Value::from_json(&serde_json::json!({"x": 5}))],
        Settle::Await,
    ));
    assert_eq!(get(&called.value, "got"), &Value::Number(5.0));
}

#[test]
fn eleventy_environment_variables_are_set() {
    let Some(node) = node() else { return };
    let t = site(&[(
        "e.js",
        "module.exports = { root: process.env.ELEVENTY_ROOT, source: process.env.ELEVENTY_SOURCE, mode: process.env.ELEVENTY_RUN_MODE, v: process.env.ELEVENTY_VERSION, cwd: process.cwd(), serving: process.argv.includes(\"--serve\"), frames: process.env.BRRRTY_FRAMES_FD === undefined };",
    )]);
    let mut w = Worker::start(&node, t.path(), RunMode::Serve).expect("starts");
    let e = ok(w.load(&t.path().join("e.js"), true));
    let root = t.path().canonicalize().unwrap();
    assert_eq!(get(&e.value, "source"), &Value::String("cli".into()));
    assert_eq!(get(&e.value, "mode"), &Value::String("serve".into()));
    assert_eq!(get(&e.value, "v"), &Value::String("3.1.8".into()));
    assert_eq!(get(&e.value, "serving"), &Value::Bool(true));
    assert_eq!(get(&e.value, "frames"), &Value::Bool(true));
    let Value::String(cwd) = get(&e.value, "cwd") else {
        panic!()
    };
    assert_eq!(Path::new(&**cwd).canonicalize().unwrap(), root);
    let Value::String(r) = get(&e.value, "root") else {
        panic!()
    };
    assert_eq!(Path::new(&**r).canonicalize().unwrap(), root);
}

#[test]
fn starting_and_stopping_leaves_no_node_behind() {
    let Some(node) = node() else { return };
    let t = site(&[("a.js", "module.exports = 1;")]);
    let mut pids = Vec::new();
    for _ in 0..200 {
        let mut w = Worker::start(&node, t.path(), RunMode::Build).expect("starts");
        ok(w.load(&t.path().join("a.js"), true));
        pids.push(w.pid());
    }
    let left: Vec<u32> = pids.into_iter().filter(|p| alive(*p)).collect();
    assert!(left.is_empty(), "still running: {left:?}");
}

/// A megabyte of logging in one write, in lines of a kilobyte. Not one
/// line of a megabyte: Brrrty passes Node's output on to its own stderr,
/// and a GitHub Actions runner takes time that grows with the square of
/// a line's length to record one (about 3 seconds at 64 KiB, 3 minutes
/// at 450 KiB, and 20 minutes before and again after a whole megabyte,
/// which ran a job with every test passing into its 45-minute limit).
#[test]
fn site_logging_never_breaks_the_frames() {
    let Some(node) = node() else { return };
    let t = site(&[(
        "noisy.js",
        r#"console.log(("x".repeat(1023) + "\n").repeat(1 << 10).trimEnd());
process.stdout.write("\x1eBRRRTY 5\nhello");
console.info("info"); console.error("err");
module.exports = { fine: true };"#,
    )]);
    let mut w = Worker::start(&node, t.path(), RunMode::Build).expect("starts");
    let v = ok(w.load(&t.path().join("noisy.js"), true));
    assert_eq!(get(&v.value, "fine"), &Value::Bool(true));
}

#[test]
fn an_exit_from_a_data_file_stops_the_worker_with_its_status_and_stderr() {
    let Some(node) = node() else { return };
    let t = site(&[(
        "exit.js",
        r#"console.error("about to leave"); process.exit(3);"#,
    )]);
    let mut w = Worker::start(&node, t.path(), RunMode::Build).expect("starts");
    match w.load(&t.path().join("exit.js"), true) {
        JsResult::Failed(f) => {
            assert!(f.message.contains("status 3"), "{}", f.message);
            assert!(
                f.stderr_tail.iter().any(|l| l.contains("about to leave")),
                "{:?}",
                f.stderr_tail
            );
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_thrown_error_is_the_sites_error_not_a_crash() {
    let Some(node) = node() else { return };
    let t = site(&[
        ("bad.js", "module.exports = () => { null.x; };"),
        ("ok.js", "module.exports = 1;"),
    ]);
    let mut w = Worker::start(&node, t.path(), RunMode::Build).expect("starts");
    match w.load(&t.path().join("bad.js"), true) {
        JsResult::Thrown(e) => {
            assert_eq!(e.name, "TypeError");
            assert!(e.stack.contains("bad.js"), "{}", e.stack);
        }
        other => panic!("{other:?}"),
    }
    // The worker goes on.
    assert_eq!(
        ok(w.load(&t.path().join("ok.js"), true)).value,
        Value::Number(1.0)
    );
}

#[test]
fn reads_lists_files_and_modules_the_code_touched() {
    let Some(node) = node() else { return };
    let t = site(&[
        ("data.csv", "a,b\n"),
        ("lib/helper.js", "module.exports = 2;"),
        (
            "r.js",
            r#"const fs = require("fs"); const path = require("path");
const h = require("./lib/helper.js");
module.exports = { t: fs.readFileSync(path.join(__dirname, "data.csv"), "utf8"), h };"#,
        ),
    ]);
    let mut w = Worker::start(&node, t.path(), RunMode::Build).expect("starts");
    ok(w.load(&t.path().join("r.js"), true));
    let reads: Vec<_> = ok(w.reads())
        .into_iter()
        .map(|p| p.canonicalize().unwrap_or(p))
        .collect();
    let root = t.path().canonicalize().unwrap();
    for f in ["data.csv", "lib/helper.js", "r.js"] {
        assert!(reads.contains(&root.join(f)), "{f} not in {reads:?}");
    }
}

#[test]
fn a_missing_node_is_not_found_and_an_old_one_too_old() {
    match find_node(Some("/nonexistent/node".as_ref())) {
        Err(NodeMissing::NotFound { tried }) => {
            assert_eq!(tried, ["BRRRTY_NODE=/nonexistent/node"]);
        }
        other => panic!("{other:?}"),
    }
    let t = tempfile::tempdir().unwrap();
    let fake = t.path().join("node");
    fs::write(
        &fake,
        "#!/bin/sh\nprintf '[\"v16.20.2\",\"2023c\",\"73.1\",\"undefined\",\"node\"]'\n",
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
        match find_node(Some(fake.as_os_str())) {
            Err(NodeMissing::TooOld { version, .. }) => assert_eq!(version, "v16.20.2"),
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn a_slow_data_file_is_reported_and_waited_for() {
    let Some(node) = node() else { return };
    let t = site(&[(
        "slow.js",
        "module.exports = async () => { await new Promise((r) => setTimeout(r, 700)); return { done: true }; };",
    )]);
    let mut w = Worker::start(&node, t.path(), RunMode::Build).expect("starts");
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let s = seen.clone();
    w.set_notes(
        move |n| s.lock().unwrap().push(n.to_string()),
        std::time::Duration::from_millis(200),
        std::time::Duration::from_millis(200),
    );
    let v = ok(w.load(&t.path().join("slow.js"), true));
    assert_eq!(get(&v.value, "done"), &Value::Bool(true));
    let notes = seen.lock().unwrap().clone();
    assert!(notes.len() >= 2, "{notes:?}");
    assert!(
        notes[0].starts_with("note: still waiting on slow.js"),
        "{notes:?}"
    );
}

#[test]
fn raw_writes_to_stdout_are_noise_not_a_failure() {
    let Some(node) = node() else { return };
    let t = site(&[(
        "raw.js",
        r#"const fs = require("fs");
fs.writeSync(1, "garbage\n");
require("child_process").execSync("echo hello-from-child", { stdio: "inherit" });
fs.writeSync(1, "\x1eBRRRTY 2\n{}");
module.exports = { a: 1 };"#,
    )]);
    let mut w = Worker::start(&node, t.path(), RunMode::Build).expect("starts");
    let d = ok(w.load(&t.path().join("raw.js"), true));
    assert_eq!(get(&d.value, "a"), &Value::Number(1.0));
    let again = ok(w.load(&t.path().join("raw.js"), true));
    assert_eq!(get(&again.value, "a"), &Value::Number(1.0));
}

#[test]
fn a_data_function_that_changes_its_argument_stops_the_build() {
    let Some(node) = node() else { return };
    let t = site(&[(
        "m.js",
        "module.exports = (d) => { d.site = { title: \"x\" }; return {}; };",
    )]);
    let mut w = Worker::start(&node, t.path(), RunMode::Build).expect("starts");
    ok(w.set_argument(&Value::from_json(&serde_json::json!({"a": 1}))));
    match w.load(&t.path().join("m.js"), true) {
        JsResult::Failed(f) => assert!(
            f.message.contains("changes the data 11ty hands it"),
            "{}",
            f.message
        ),
        other => panic!("{other:?}"),
    }
}

#[test]
fn opened_files_are_reads_too() {
    let Some(node) = node() else { return };
    let t = site(&[
        ("rows.csv", "a\n"),
        (
            "o.js",
            "module.exports = async () => { const h = await require(\"fs\").promises.open(require(\"path\").join(__dirname, \"rows.csv\")); const s = await h.readFile(\"utf8\"); await h.close(); return { s }; };",
        ),
    ]);
    let mut w = Worker::start(&node, t.path(), RunMode::Build).expect("starts");
    ok(w.load(&t.path().join("o.js"), true));
    let root = t.path().canonicalize().unwrap();
    let reads: Vec<_> = ok(w.reads())
        .into_iter()
        .map(|p| p.canonicalize().unwrap_or(p))
        .collect();
    assert!(reads.contains(&root.join("rows.csv")), "{reads:?}");
}

/// `{c: {c: ... {leaf: "x"}}}` with `levels` objects around the leaf, and
/// a `{children: [...]}` tree as deep.
fn deep_site(levels: usize) -> tempfile::TempDir {
    site(&[(
        "deep.js",
        &format!(
            "let o = {{ leaf: \"x\" }}; for (let i = 0; i < {levels}; i++) o = {{ c: o }};\nlet t = {{ name: \"t\" }}; for (let i = 0; i < {levels}; i++) t = {{ children: [t] }};\nmodule.exports = {{ o, t }};"
        ),
    )])
}

#[test]
fn data_nested_two_hundred_levels_deep_crosses() {
    let Some(node) = node() else { return };
    let t = deep_site(200);
    let mut w = Worker::start(&node, t.path(), RunMode::Build).expect("starts");
    let d = ok(w.load(&t.path().join("deep.js"), true));
    assert!(d.refused.is_empty(), "{:?}", d.refused);
    let mut v = get(&d.value, "o");
    for _ in 0..200 {
        v = get(v, "c");
    }
    assert_eq!(get(v, "leaf"), &Value::String("x".into()));
    let mut v = get(&d.value, "t");
    for _ in 0..200 {
        v = match get(v, "children") {
            Value::Array(a) => &a[0],
            other => panic!("{other:?}"),
        };
    }
    assert_eq!(get(v, "name"), &Value::String("t".into()));
}

#[test]
fn data_nested_deeper_than_brrrty_reads_is_refused_not_a_crash() {
    let Some(node) = node() else { return };
    let t = deep_site(5000);
    let mut w = Worker::start(&node, t.path(), RunMode::Build).expect("starts");
    let d = ok(w.load(&t.path().join("deep.js"), true));
    let whats: Vec<&str> = d.refused.iter().map(|(_, w)| w.as_str()).collect();
    assert_eq!(whats.len(), 2, "{whats:?}");
    assert!(
        whats.iter().all(|w| w.contains("nested more than")),
        "{whats:?}"
    );
}

#[cfg(unix)]
#[test]
fn a_child_that_keeps_nodes_pipes_never_keeps_brrrty_waiting() {
    let Some(node) = node() else { return };
    let t = site(&[(
        "kids.js",
        r#"const { spawn } = require("child_process");
const fs = require("fs");
const path = require("path");
// One in Node's process group, one in a session of its own; both hold
// Node's stdout and stderr.
const near = spawn("sleep", ["30"], { stdio: "inherit" });
near.unref();
const far = spawn("sleep", ["8"], { stdio: "inherit", detached: true });
far.unref();
fs.writeFileSync(path.join(__dirname, "near"), String(near.pid));
module.exports = { a: 1 };"#,
    )]);
    let mut w = Worker::start(&node, t.path(), RunMode::Build).expect("starts");
    ok(w.load(&t.path().join("kids.js"), true));
    let near: u32 = fs::read_to_string(t.path().join("near"))
        .unwrap()
        .parse()
        .unwrap();
    let start = std::time::Instant::now();
    drop(w);
    assert!(
        start.elapsed() < std::time::Duration::from_secs(4),
        "dropping the worker took {:?}",
        start.elapsed()
    );
    let start = std::time::Instant::now();
    while alive(near) && start.elapsed() < std::time::Duration::from_secs(3) {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(!alive(near), "Node's child {near} outlived the worker");
}

#[cfg(unix)]
#[test]
fn node_exiting_while_a_child_holds_its_pipes_fails_promptly() {
    let Some(node) = node() else { return };
    let t = site(&[(
        "gone.js",
        r#"require("child_process").spawn("sleep", ["8"], { stdio: "inherit", detached: true }).unref();
process.exit(3);"#,
    )]);
    let mut w = Worker::start(&node, t.path(), RunMode::Build).expect("starts");
    let start = std::time::Instant::now();
    match w.load(&t.path().join("gone.js"), true) {
        JsResult::Failed(f) => assert!(f.message.contains("status 3"), "{}", f.message),
        other => panic!("{other:?}"),
    }
    drop(w);
    assert!(
        start.elapsed() < std::time::Duration::from_secs(4),
        "took {:?}",
        start.elapsed()
    );
}

#[test]
fn a_file_that_gives_the_same_data_again_crosses_once() {
    let Some(node) = node() else { return };
    let t = site(&[
        (
            "same.js",
            "module.exports = () => ({ list: Array.from({ length: 50 }, (_, i) => ({ i })) });",
        ),
        (
            "count.js",
            "let n = 0; module.exports = () => ({ n: ++n });",
        ),
    ]);
    let mut w = Worker::start(&node, t.path(), RunMode::Build).expect("starts");
    let same = |v: &Value| match v {
        Value::Object(o) => std::sync::Arc::as_ptr(o) as usize,
        other => panic!("{other:?}"),
    };
    let a = ok(w.load(&t.path().join("same.js"), true));
    let b = ok(w.load(&t.path().join("same.js"), true));
    assert_eq!(same(&a.value), same(&b.value), "decoded twice");
    let one = ok(w.load(&t.path().join("count.js"), true));
    let two = ok(w.load(&t.path().join("count.js"), true));
    assert_eq!(get(&one.value, "n"), &Value::Number(1.0));
    assert_eq!(get(&two.value, "n"), &Value::Number(2.0));
}

#[test]
fn a_lone_surrogate_in_a_key_or_an_error_is_the_sites_problem_not_a_crash() {
    let Some(node) = node() else { return };
    let t = site(&[
        (
            "key.js",
            r#"module.exports = { ["a\ud800"]: 1, deep: { ["b\udc00"]: 2 }, ok: 3 };"#,
        ),
        ("err.js", r#"throw new Error("bad \ud800 text");"#),
    ]);
    let mut w = Worker::start(&node, t.path(), RunMode::Build).expect("starts");
    let d = ok(w.load(&t.path().join("key.js"), true));
    assert_eq!(get(&d.value, "ok"), &Value::Number(3.0));
    assert_eq!(d.refused.len(), 2, "{:?}", d.refused);
    match w.load(&t.path().join("err.js"), true) {
        JsResult::Thrown(e) => assert!(e.message.starts_with("bad "), "{}", e.message),
        other => panic!("{other:?}"),
    }
    ok(w.load(&t.path().join("key.js"), true));
}

/// Where each open descriptor of process `pid` points (`pipe:[123]`).
#[cfg(target_os = "linux")]
fn fd_links(pid: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = fs::read_dir(format!("/proc/{pid}/fd"))
        .map(|d| {
            d.filter_map(|e| {
                let e = e.ok()?;
                let link = fs::read_link(e.path()).ok()?;
                Some((
                    e.file_name().to_string_lossy().into_owned(),
                    link.to_string_lossy().into_owned(),
                ))
            })
            .collect()
        })
        .unwrap_or_default();
    out.sort();
    out
}

/// A child process a data file leaves running holds nothing of the
/// worker's beyond its standard three descriptors: never the replies'
/// pipe. (A descriptor this test process already had, inherited from
/// whatever started it, may pass through.)
#[cfg(target_os = "linux")]
#[test]
fn a_child_process_never_inherits_the_reply_pipe() {
    let Some(node) = node() else { return };
    let t = site(&[(
        "kid.js",
        r#"const kid = require("child_process").spawn("sleep", ["5"], { stdio: "inherit", detached: true });
kid.unref();
module.exports = { pid: kid.pid };"#,
    )]);
    let before: Vec<String> = fd_links("self").into_iter().map(|(_, l)| l).collect();
    let mut w = Worker::start(&node, t.path(), RunMode::Build).expect("starts");
    let d = ok(w.load(&t.path().join("kid.js"), true));
    let Value::Number(pid) = get(&d.value, "pid") else {
        panic!("{:?}", d.value)
    };
    let pid = format!("{}", *pid as u32);
    let kid = fd_links(&pid);
    let node_fds = fd_links(&w.pid().to_string());
    let _ = Command::new("kill").arg(&pid).status();
    // A pipe of the worker's past the standard three: one Node holds that
    // this test process didn't have before it started the worker.
    let ours: Vec<&(String, String)> = kid
        .iter()
        .filter(|(n, l)| {
            !["0", "1", "2"].contains(&n.as_str())
                && l.starts_with("pipe:")
                && !before.contains(l)
                && node_fds.iter().any(|(_, nl)| nl == l)
        })
        .collect();
    assert!(
        ours.is_empty(),
        "child holds {ours:?}; Node holds {node_fds:?}"
    );
}

fn handle_at(v: &Value, path: &[&str]) -> brrrty_js::FnHandle {
    let mut v = v;
    for k in path {
        v = get(v, k);
    }
    match v {
        Value::Function(h) => *h,
        other => panic!("not a function: {other:?}"),
    }
}

fn refused<T: std::fmt::Debug>(r: JsResult<T>) -> brrrty_js::runtime::Refusal {
    match r {
        JsResult::Refused(why) => why,
        other => panic!("not refused: {other:?}"),
    }
}

fn json(v: serde_json::Value) -> Value {
    Value::from_json(&v)
}

#[test]
fn a_page_keeps_its_data_between_computed_calls() {
    let Some(node) = node() else { return };
    let t = site(&[(
        "c.js",
        "module.exports = { c: (d) => d.b + '!', b: (d) => d.a + '-b', a: (d) => d.title.toUpperCase(), all: (d) => d.collections.post.length, page: (d) => d.page.url };",
    )]);
    let mut w = Worker::start(&node, t.path(), RunMode::Build).expect("starts");
    let c = ok(w.load(&t.path().join("c.js"), true)).value;
    let keys: Vec<String> = ["page.url", "page.outputPath", "c", "b", "a"]
        .map(String::from)
        .to_vec();
    let data = json(serde_json::json!({"title": "Hi", "page": {"fileSlug": "x"}}));
    let page = ok(w.page_open(&data, &[], &keys));
    // 11ty's proxy pass: what each function reads; computed keys not set
    // yet read as "".
    assert_eq!(ok(w.page_vars(page, handle_at(&c, &["c"]), &keys)), ["b"]);
    assert_eq!(ok(w.page_vars(page, handle_at(&c, &["b"]), &keys)), ["a"]);
    assert_eq!(
        ok(w.page_vars(page, handle_at(&c, &["a"]), &keys)),
        ["title"]
    );
    assert_eq!(
        ok(w.page_vars(page, handle_at(&c, &["all"]), &keys)),
        ["collections", "collections.post"]
    );
    assert_eq!(
        ok(w.page_vars(page, handle_at(&c, &["page"]), &keys)),
        ["page.url"]
    );
    let a = ok(w.page_call(page, handle_at(&c, &["a"]), Some("a")));
    assert_eq!(a.value, Value::String("HI".into()));
    let b = ok(w.page_call(page, handle_at(&c, &["b"]), Some("b")));
    assert_eq!(b.value, Value::String("HI-b".into()));
    ok(w.page_set(page, "page.url", &Value::String("/x/".into())));
    let u = ok(w.page_call(page, handle_at(&c, &["page"]), None));
    assert_eq!(u.value, Value::String("/x/".into()));
    w.page_close(page);
}

#[test]
fn a_method_call_has_its_object_as_this() {
    let Some(node) = node() else { return };
    let t = site(&[(
        "f.js",
        "module.exports = { label: 'Price', who() { return 'who:' + this.label; }, same: (a, b) => a === b, top() { return typeof this.slugify; } };",
    )]);
    let mut w = Worker::start(&node, t.path(), RunMode::Build).expect("starts");
    let f = ok(w.load(&t.path().join("f.js"), true)).value;
    let who = ok(w.call(handle_at(&f, &["who"]), This::Value(&f), &[], Settle::Await));
    assert_eq!(who.value, Value::String("who:Price".into()));
    // An object passed twice is one object, as in 11ty.
    let shared = json(serde_json::json!({"k": [1, 2]}));
    let same = ok(w.call(
        handle_at(&f, &["same"]),
        This::Opaque("nothing"),
        &[shared.clone(), shared],
        Settle::Await,
    ));
    assert_eq!(same.value, Value::Bool(true));
    // `this` Brrrty doesn't model refuses the call, naming the function.
    let r = refused(w.call(
        handle_at(&f, &["top"]),
        This::Opaque("Nunjucks's render context"),
        &[],
        Settle::AsIs,
    ));
    assert!(r.why.contains("`top`"), "{}", r.why);
    assert!(r.why.contains("f.js:1:"), "{}", r.why);
    assert!(r.why.contains("this.slugify"), "{}", r.why);
    assert!(!r.impure);
}

#[test]
fn calls_run_once_and_changing_their_arguments_is_refused() {
    let Some(node) = node() else { return };
    let t = site(&[(
        "f.js",
        "let n = 0; module.exports = { count: () => ++n, poke: (o) => { o.x = 1; return 'ok'; }, later: async () => 'x', peek: (item) => { try { return item.templateContent; } catch { return 'caught'; } } };",
    )]);
    let mut w = Worker::start(&node, t.path(), RunMode::Build).expect("starts");
    let f = ok(w.load(&t.path().join("f.js"), true)).value;
    ok(w.begin_calls());
    // A call runs once, as in 11ty; whether state mattered is the replay
    // check's to say.
    for want in [1.0, 2.0] {
        let n = ok(w.call(
            handle_at(&f, &["count"]),
            This::Value(&f),
            &[],
            Settle::Await,
        ));
        assert_eq!(n.value, Value::Number(want));
    }
    let r = refused(w.call(
        handle_at(&f, &["poke"]),
        This::Value(&f),
        &[json(serde_json::json!({}))],
        Settle::Await,
    ));
    assert!(r.why.contains("changes the data"), "{}", r.why);
    // Nunjucks doesn't await: a promise can't cross.
    let p = ok(w.call(
        handle_at(&f, &["later"]),
        This::Value(&f),
        &[],
        Settle::AsIs,
    ));
    assert_eq!(p.refused.len(), 1, "{p:?}");
    // Liquid does.
    let p = ok(w.call(
        handle_at(&f, &["later"]),
        This::Value(&f),
        &[],
        Settle::Await,
    ));
    assert_eq!(p.value, Value::String("x".into()));
    // A collection item's content isn't there: reading it refuses the
    // call, even when the function catches the error.
    let item = json(serde_json::json!({"url": "/a/"}));
    let Value::Object(mut o) = item else { panic!() };
    std::sync::Arc::make_mut(&mut o).insert("templateContent".into(), Value::Undefined);
    let r = refused(w.call(
        handle_at(&f, &["peek"]),
        This::Value(&f),
        &[Value::Object(o)],
        Settle::Await,
    ));
    assert!(r.why.contains("templateContent"), "{}", r.why);
}

#[test]
fn a_nunjucks_function_gets_this_ctx_only_when_it_reads_it() {
    use brrrty_js::TemplateVars;
    use brrrty_js::functions::{NEEDS_CTX, NunjucksThis, Vars};
    let Some(node) = node() else { return };
    let t = site(&[
        (
            "quiet.js",
            "module.exports = (s) => String(s).toUpperCase();",
        ),
        (
            "loud.js",
            "module.exports = function () { return this.ctx.title; };",
        ),
        (
            "vars.js",
            "module.exports = function () { return Object.keys(this.getVariables()).join(); };",
        ),
    ]);
    let mut w = Worker::start(&node, t.path(), RunMode::Build).expect("starts");
    let base = Value::from_json(&serde_json::json!({"page": {"url": "/"}}));
    let mut vars = TemplateVars::new(&Value::Undefined, &[]);
    vars.set("title", Value::String("T".into()));
    let vars = std::sync::Arc::new(vars);
    let mut call = |file: &str, vars: Option<&std::sync::Arc<TemplateVars>>| {
        let f = ok(w.load(&t.path().join(file), false)).functions[0].1;
        let this = NunjucksThis {
            base: &base,
            guard: &[],
            vars: vars.map_or(Vars::NotSent, Vars::Sent),
            kind: brrrty_js::functions::VarsThis::NunjucksFilter,
            shared: None,
        };
        w.call(
            f,
            This::Nunjucks(&this),
            &[Value::String("a".into())],
            Settle::AsIs,
        )
    };
    // A function that never reads `this.ctx` runs with none sent.
    assert_eq!(ok(call("quiet.js", None)).value, Value::String("A".into()));
    // One that does is told to ask again with them, and then runs.
    for file in ["loud.js", "vars.js"] {
        match call(file, None) {
            JsResult::Refused(r) => assert!(
                format!("{r:?}").contains(&NEEDS_CTX.escape_debug().to_string()),
                "{file}: {r:?}"
            ),
            other => panic!("{file}: {other:?}"),
        }
    }
    assert_eq!(
        ok(call("loud.js", Some(&vars))).value,
        Value::String("T".into())
    );
    assert_eq!(
        ok(call("vars.js", Some(&vars))).value,
        Value::String("title".into())
    );
}

#[test]
fn a_function_that_reads_this_ctx_runs_its_body_once_per_call() {
    use brrrty_js::TemplateVars;
    use brrrty_js::functions::{NEEDS_CTX, NunjucksThis, Vars};
    let Some(node) = node() else { return };
    let t = site(&[(
        "count.js",
        "let n = 0; module.exports = function () { n++; return n + ':' + this.ctx.title; };",
    )]);
    let mut w = Worker::start(&node, t.path(), RunMode::Build).expect("starts");
    let base = Value::from_json(&serde_json::json!({"page": {"url": "/"}}));
    let mut vars = TemplateVars::new(&Value::Undefined, &[]);
    vars.set("title", Value::String("T".into()));
    let vars = std::sync::Arc::new(vars);
    let f = ok(w.load(&t.path().join("count.js"), false)).functions[0].1;
    let mut call = |vars: Option<&std::sync::Arc<TemplateVars>>| {
        let this = NunjucksThis {
            base: &base,
            guard: &[],
            vars: vars.map_or(Vars::NotSent, Vars::Sent),
            kind: brrrty_js::functions::VarsThis::NunjucksShortcode,
            shared: None,
        };
        w.call(f, This::Nunjucks(&this), &[], Settle::AsIs)
    };
    // Asked for again before its body ran, so the count starts at 1.
    match call(None) {
        JsResult::Refused(r) => {
            assert!(format!("{r:?}").contains(&NEEDS_CTX.escape_debug().to_string()))
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(ok(call(Some(&vars))).value, Value::String("1:T".into()));
    assert_eq!(ok(call(Some(&vars))).value, Value::String("2:T".into()));
}

/// What a filter leaves on `this` is there for the calls with the same `SharedThis`, until that
/// is over: the worker doesn't hold what every render of a build left.
#[test]
fn what_is_left_on_this_goes_when_its_context_does() {
    use brrrty_js::functions::{FilterThis, NunjucksThis, Vars};
    let Some(node) = node() else { return };
    let t = site(&[(
        "n.js",
        "module.exports = function () { this.n = (this.n || 0) + 1; return this.n; };",
    )]);
    let mut w = Worker::start(&node, t.path(), RunMode::Build).expect("starts");
    let base = Value::from_json(&serde_json::json!({"page": {"url": "/"}}));
    let f = ok(w.load(&t.path().join("n.js"), false)).functions[0].1;
    let call = |w: &mut Worker, shared: &FilterThis| {
        let this = NunjucksThis {
            base: &base,
            guard: &[],
            vars: Vars::NotSent,
            kind: brrrty_js::functions::VarsThis::NunjucksFilter,
            shared: Some(shared),
        };
        ok(w.call(f, This::Nunjucks(&this), &[], Settle::AsIs)).value
    };
    let (a, b) = (FilterThis::default(), FilterThis::default());
    assert_eq!(call(&mut w, &a), Value::Number(1.0));
    assert_eq!(call(&mut w, &a), Value::Number(2.0));
    assert_eq!(call(&mut w, &b), Value::Number(1.0));
    let mut filters = |_: &str, _: &[Value]| Err("no filter is asked for".to_string());
    if let Begun::Sent(sent) = w.begin(Op::ThisOver { id: a.this.id() }, &mut filters) {
        let waited = sent.wait(&mut filters);
        w.finish(waited);
    }
    assert_eq!(call(&mut w, &a), Value::Number(1.0));
    assert_eq!(call(&mut w, &b), Value::Number(2.0));
}

#[test]
fn eleventy_version_env_is_the_raw_installed_version() {
    let Some(node) = node() else { return };
    let t = site(&[
        (
            "e.js",
            "module.exports = { v: process.env.ELEVENTY_VERSION };",
        ),
        (
            "node_modules/@11ty/eleventy/package.json",
            r#"{"name":"@11ty/eleventy","version":"3.0.0-alpha.6"}"#,
        ),
    ]);
    let mut w = Worker::start(&node, t.path(), RunMode::Build).expect("starts");
    let e = ok(w.load(&t.path().join("e.js"), true));
    assert_eq!(get(&e.value, "v"), &Value::String("3.0.0-alpha.6".into()));
}

/// The replay check's two Node processes start with the worker's, not after
/// it has loaded the data: the check then doesn't add their startup to the
/// build (about a fifth of a second for a small site).
#[cfg(target_os = "linux")]
#[test]
fn replay_nodes_start_with_the_worker() {
    let Some(node) = node() else { return };
    let t = site(&[("a.txt", "x")]);
    let root = fs::canonicalize(t.path()).unwrap();
    let _worker = Worker::start(&node, &root, RunMode::Build).unwrap();
    let in_root = || {
        fs::read_dir("/proc")
            .unwrap()
            .flatten()
            .filter(|e| fs::read_link(e.path().join("cwd")).is_ok_and(|c| c == root))
            .count()
    };
    let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while in_root() < 3 && std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(in_root(), 3, "the worker's Node and the two replay Nodes");
}

#[cfg(unix)]
#[test]
fn node_is_asked_what_it_is_once_per_process() {
    use std::os::unix::fs::PermissionsExt;
    let t = tempfile::tempdir().unwrap();
    let fake = t.path().join("node");
    let count = t.path().join("count");
    fs::write(
        &fake,
        format!(
            "#!/bin/sh\necho x >> '{}'\nprintf '[\"v22.20.0\",\"2025b\",\"77.1\",\"function\",\"node\"]'\n",
            count.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
    let a = find_node(Some(fake.as_os_str())).expect("first");
    let b = find_node(Some(fake.as_os_str())).expect("second");
    assert_eq!(a, b);
    let asked = fs::read_to_string(&count).unwrap().lines().count();
    assert_eq!(asked, 1, "the probe ran {asked} times");
}
