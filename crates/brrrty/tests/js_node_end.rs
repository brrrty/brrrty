//! Once Node has run all the site's code, Brrrty doesn't wait for the system to take its memory back,
//! tens of milliseconds at the end of every build (brrrty#1337). What the site's code does as Node
//! ends is still done, and shown, by the time Brrrty has ended.

use std::fs;
use std::process::Command;

fn has_node() -> bool {
    let ok = Command::new("node").arg("--version").output().is_ok();
    if !ok {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node");
        eprintln!("skipped: no node on PATH");
    }
    ok
}

const LEFT: &str = "note: Node was done, and wasn't waited for";

/// A site whose config has `code` before its function and `config` in it: what the build printed with
/// the trace on, and what `ended.txt` holds right after.
fn build(code: &str, config: &str, env: &[(&str, &str)]) -> (String, String) {
    let t = tempfile::tempdir().unwrap();
    let config = format!(
        "const fs = require(\"node:fs\");\n{code}\nmodule.exports = (c) => {{\n{config}\n  return {{ dir: {{ input: \"src\" }} }};\n}};\n"
    );
    for (rel, body) in [
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        ("eleventy.config.js", config.as_str()),
        ("package.json", "{\"type\":\"commonjs\"}"),
        ("src/a.md", "{{ \"x\" | up }}\n"),
    ] {
        let p = t.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }
    let out = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .args(["build", "--no-order-check"])
        .env_remove("BRRRTY_NODE")
        .env_remove("NODE_OPTIONS")
        .env_remove("NODE_V8_COVERAGE")
        .env("BRRRTY_JS_TRACE", "1")
        .envs(env.iter().copied())
        .output()
        .expect("run brrrty");
    let err = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(out.status.success(), "{err}");
    let page = fs::read_to_string(t.path().join("_site/a/index.html")).unwrap();
    assert_eq!(page, "<p>X</p>\n");
    let ended = fs::read_to_string(t.path().join("ended.txt")).unwrap_or_default();
    (err, ended)
}

const FILTER: &str = "  c.addFilter(\"up\", (s) => s.toUpperCase());";
/// Its last words don't end their line.
const AT_EXIT: &str = "process.on(\"exit\", () => { fs.writeFileSync(\"ended.txt\", \"yes\"); process.stderr.write(\"one more line\\nand then some\"); });";

/// Whether both lines [`AT_EXIT`] writes are in `err`, in the order written.
fn shows_last_words(err: &str) -> bool {
    err.split_once("one more line\n")
        .is_some_and(|(_, rest)| rest.contains("and then some"))
}

/// Brrrty writes its own lines as Node's arrive, so one can come between two of Node's.
#[test]
fn a_trace_line_may_fall_between_nodes_lines() {
    let between = "one more line\nbrrrty: phase: build done at 142 ms\nand then some";
    assert!(shows_last_words("one more line\nand then some"));
    assert!(shows_last_words(between));
    assert!(!shows_last_words("and then some\none more line\n"));
    assert!(!shows_last_words("one more line\n"));
    assert!(!shows_last_words("and then some"));
}

#[test]
#[cfg(unix)]
fn the_end_of_node_isnt_waited_for() {
    if !has_node() {
        return;
    }
    let (err, ended) = build(AT_EXIT, FILTER, &[]);
    assert!(err.contains(LEFT), "{err}");
    assert_eq!(ended, "yes");
    assert!(shows_last_words(&err), "{err}");
    assert!(!err.contains('\u{1e}'), "{err}");
}

/// The handlers run once the pages are written, and Node ends after them.
#[test]
#[cfg(unix)]
fn nor_after_the_after_handlers() {
    if !has_node() {
        return;
    }
    let after = "  c.on(\"eleventy.after\", () => { setTimeout(() => fs.writeFileSync(\"ended.txt\", \"later\"), 30); });";
    let (err, ended) = build("", &format!("{FILTER}\n{after}"), &[]);
    assert!(err.contains(LEFT), "{err}");
    assert_eq!(ended, "later");
}

/// What a thread of the site's has loaded isn't known, and Node writes a profile as it ends.
#[test]
fn it_is_where_something_may_be_left_to_do() {
    if !has_node() {
        return;
    }
    let thread =
        "const { Worker } = require(\"node:worker_threads\");\nnew Worker(\"0\", { eval: true });";
    let (err, ended) = build(&format!("{thread}\n{AT_EXIT}"), FILTER, &[]);
    assert!(!err.contains(LEFT), "{err}");
    assert_eq!(ended, "yes");
    let (err, _) = build("", FILTER, &[("NODE_OPTIONS", "--trace-exit")]);
    assert!(!err.contains(LEFT), "{err}");
}

/// Stands in for sharp's addon: `pipeline(options, done)` writes `ended.txt` on Node's thread pool,
/// slowly and in two parts, or, where `options.fileOut` isn't set, only takes as long. Built from C,
/// so that Node sees as little of the work as it does of sharp's.
#[cfg(unix)]
const ENCODER: &str = r#"
#include <stddef.h>
#include <stdio.h>
#include <stdlib.h>
#include <time.h>
typedef struct napi_env__ *napi_env;
typedef struct napi_value__ *napi_value;
typedef struct napi_ref__ *napi_ref;
typedef struct napi_async_work__ *napi_async_work;
typedef struct napi_callback_info__ *napi_callback_info;
typedef napi_value (*napi_callback)(napi_env, napi_callback_info);
extern int napi_get_cb_info(napi_env, napi_callback_info, size_t *, napi_value *, napi_value *, void **);
extern int napi_has_named_property(napi_env, napi_value, const char *, _Bool *);
extern int napi_typeof(napi_env, napi_value, int *);
extern int napi_create_reference(napi_env, napi_value, unsigned, napi_ref *);
extern int napi_get_reference_value(napi_env, napi_ref, napi_value *);
extern int napi_get_global(napi_env, napi_value *);
extern int napi_make_callback(napi_env, void *, napi_value, napi_value, size_t, const napi_value *, napi_value *);
extern int napi_create_string_utf8(napi_env, const char *, size_t, napi_value *);
extern int napi_create_async_work(napi_env, napi_value, napi_value, void (*)(napi_env, void *), void (*)(napi_env, int, void *), void *, napi_async_work *);
extern int napi_queue_async_work(napi_env, napi_async_work);
extern int napi_create_function(napi_env, const char *, size_t, napi_callback, void *, napi_value *);
extern int napi_set_named_property(napi_env, napi_value, const char *, napi_value);

struct job { _Bool writes; napi_ref done; napi_async_work work; };

static void run(napi_env env, void *data) {
  struct job *job = data;
  struct timespec pause = { 0, 400000000 };
  FILE *f = job->writes ? fopen("ended.txt", "w") : NULL;
  if (f) { fputs("half", f); fflush(f); }
  nanosleep(&pause, NULL);
  if (f) { fputs("+rest", f); fclose(f); }
}

static void ran(napi_env env, int status, void *data) {
  struct job *job = data;
  napi_value global, done, result;
  if (!job->done) return;
  napi_get_global(env, &global);
  napi_get_reference_value(env, job->done, &done);
  napi_make_callback(env, NULL, global, done, 0, NULL, &result);
}

static napi_value pipeline(napi_env env, napi_callback_info info) {
  size_t n = 2;
  int type = 0;
  napi_value args[2], name;
  struct job *job = calloc(1, sizeof *job);
  napi_get_cb_info(env, info, &n, args, NULL, NULL);
  napi_has_named_property(env, args[0], "fileOut", &job->writes);
  napi_typeof(env, args[1], &type);
  if (type == 7) napi_create_reference(env, args[1], 1, &job->done);
  napi_create_string_utf8(env, "encode", 6, &name);
  napi_create_async_work(env, NULL, name, run, ran, job, &job->work);
  napi_queue_async_work(env, job->work);
  return NULL;
}

__attribute__((visibility("default"))) int node_api_module_get_api_version_v1(void) { return 8; }
__attribute__((visibility("default"))) napi_value napi_register_module_v1(napi_env env, napi_value exports) {
  napi_value f;
  napi_create_function(env, "pipeline", 8, pipeline, NULL, &f);
  napi_set_named_property(env, exports, "pipeline", f);
  return exports;
}
"#;

/// The start of a config that has the stand-in as `enc`, built into `dir` where sharp's would be.
#[cfg(unix)]
fn encoder(dir: &std::path::Path) -> String {
    let lib = dir.join("node_modules/sharp/lib");
    fs::create_dir_all(&lib).unwrap();
    let (source, addon) = (lib.join("enc.c"), lib.join("enc.node"));
    fs::write(&source, ENCODER).unwrap();
    let mut cc = Command::new("cc");
    cc.args(["-shared", "-fPIC", "-o"]).arg(&addon).arg(&source);
    if cfg!(target_os = "macos") {
        cc.args(["-undefined", "dynamic_lookup"]);
    }
    let out = cc.output().expect("run cc, which Rust links with");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    format!("const enc = require({:?});", addon.to_str().unwrap())
}

/// sharp writes its files itself, and the site's code may not wait for it. Whether or not it is told
/// when the file is there, and even where it starts as Node ends, the file is whole.
#[test]
#[cfg(unix)]
fn a_file_sharp_is_writing_is_finished() {
    if !has_node() {
        return;
    }
    let t = tempfile::tempdir().unwrap();
    let enc = encoder(t.path());
    // Loaded, and nothing under way: Node still isn't waited for.
    let (err, ended) = build(&format!("{enc}\n{AT_EXIT}"), FILTER, &[]);
    assert!(err.contains(LEFT), "{err}");
    assert_eq!(ended, "yes");

    let after = |call: &str| format!("{FILTER}\n  c.on(\"eleventy.after\", () => {{ {call} }});");
    let (err, ended) = build(
        &enc,
        &after("enc.pipeline({ fileOut: \"x\" }, () => {});"),
        &[],
    );
    assert_eq!(ended, "half+rest", "{err}");
    let (err, ended) = build(&enc, &after("enc.pipeline({ fileOut: \"x\" });"), &[]);
    assert_eq!(ended, "half+rest", "{err}");
    assert!(!err.contains(LEFT), "{err}");
    let at_exit = "process.on(\"exit\", () => enc.pipeline({ fileOut: \"x\" }, () => {}));";
    let (err, ended) = build(&format!("{enc}\n{at_exit}"), FILTER, &[]);
    assert_eq!(ended, "half+rest", "{err}");
    assert!(!err.contains(LEFT), "{err}");
}

/// An image made in memory is handed to the site's code, which may write it.
#[test]
#[cfg(unix)]
fn what_is_done_with_an_image_from_sharp_is_waited_for() {
    if !has_node() {
        return;
    }
    let t = tempfile::tempdir().unwrap();
    let enc = encoder(t.path());
    let after = "  c.on(\"eleventy.after\", () => { enc.pipeline({}, () => fs.writeFile(\"ended.txt\", \"image\", () => {})); });";
    let (err, ended) = build(&enc, &format!("{FILTER}\n{after}"), &[]);
    assert_eq!(ended, "image", "{err}");
}
