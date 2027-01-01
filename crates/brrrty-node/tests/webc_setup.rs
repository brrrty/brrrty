//! A WebC component's `webc:setup` script in the worker, against real Node: the fixtures marked
//! `needs-js` in brrrty-webc's fixtures (pinned to real @11ty/webc by the `WebC expected
//! output` workflow), and what a build shares between pages.

use std::cell::RefCell;
use std::fs;
use std::path::Path;

use brrrty_js::Value;
use brrrty_js::runtime::{ExprMode, JsResult, JsRuntime};
use brrrty_node::{RunMode, Worker, find_node};
use brrrty_webc::{Components, Evaluator, ExprScope, PageScope, Session, Webc};

mod watch;

const PAGE: ExprMode = ExprMode {
    page_data: true,
    type_js: false,
};

fn worker(dir: &Path) -> Option<RefCell<Worker>> {
    watch::started();
    let node = match find_node(None) {
        Ok(n) => n,
        Err(e) => {
            if std::env::var_os("CI").is_some() {
                panic!("CI needs Node for these tests: {e}");
            }
            eprintln!("skipped: {e}");
            return None;
        }
    };
    let mut w = Worker::start(&node, dir, RunMode::Build).expect("starts");
    ok(w.set_argument(&Value::from_json(&serde_json::json!({}))));
    ok(w.template_setup(&[], &[], &[], &Default::default()));
    Some(RefCell::new(w))
}

fn ok<T: std::fmt::Debug>(r: JsResult<T>) -> T {
    match r {
        JsResult::Ok(v) => v,
        other => panic!("{other:?}"),
    }
}

fn why<T: std::fmt::Debug>(r: JsResult<T>) -> String {
    match r {
        JsResult::Refused(r) => r.why,
        other => panic!("{other:?}"),
    }
}

struct Live<'a>(&'a RefCell<Worker>, std::cell::Cell<u64>);

struct LiveSession<'a>(&'a RefCell<Worker>, u64);

impl Evaluator for Live<'_> {
    fn session(&self, data: &Value) -> Result<Box<dyn Session + '_>, String> {
        let id = self.1.get() + 1;
        self.1.set(id);
        match self.0.borrow_mut().scope_open(id, data) {
            JsResult::Ok(()) => Ok(Box::new(LiveSession(self.0, id))),
            other => Err(format!("{other:?}")),
        }
    }
}

impl Session for LiveSession<'_> {
    fn eval(&self, code: &str, s: &ExprScope<'_>) -> Result<Value, String> {
        match self
            .0
            .borrow_mut()
            .eval_expression(self.1, s.mode, code, s.local, s.under, s.setup)
        {
            JsResult::Ok(d) => Ok(d.value),
            JsResult::Refused(r) => Err(r.why),
            other => Err(format!("{other:?}")),
        }
    }

    fn setup(&self, key: &str, file: &str, code: &str) -> Result<(), String> {
        match self.0.borrow_mut().eval_setup(self.1, key, file, code) {
            JsResult::Ok(_) => Ok(()),
            JsResult::Refused(r) => Err(r.why),
            other => Err(format!("{other:?}")),
        }
    }
}

impl Drop for LiveSession<'_> {
    fn drop(&mut self) {
        let _ = self.0.borrow_mut().scope_close(self.1);
    }
}

#[test]
fn setup_fixtures_match_webc() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../brrrty-webc/tests/fixtures");
    let t = tempfile::tempdir().unwrap();
    let Some(w) = worker(t.path()) else { return };
    let live = Live(&w, Default::default());
    let mut count = 0;
    let mut dirs: Vec<_> = fs::read_dir(&fixtures)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.join("needs-js").exists())
        .collect();
    dirs.sort();
    for dir in dirs {
        count += 1;
        let name = dir.file_name().unwrap().to_string_lossy().into_owned();
        let mut components = Components::new();
        if dir.join("components").exists() {
            components.add_dir(&dir.join("components")).unwrap();
        }
        let input = dir.join("input.webc");
        let source = fs::read_to_string(&input).unwrap();
        let data = fs::read_to_string(dir.join("data.json")).unwrap();
        let data = Value::from_json(&serde_json::from_str(&data).unwrap());
        let page = PageScope {
            data: &data,
            evaluator: &live,
        };
        let got = Webc::new(&dir, components)
            .render(&source, Some(&input), Some(page))
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        let expected = fs::read_to_string(dir.join("expected.html")).unwrap();
        assert_eq!(got.html, expected, "{name}");
    }
    assert!(count >= 2, "setup fixtures went missing");
}

#[test]
fn setup_runs_once_per_build_and_refuses_a_later_page_when_it_read_the_first() {
    let t = tempfile::tempdir().unwrap();
    let Some(w) = worker(t.path()) else { return };
    let mut w = w.into_inner();
    let none = Value::from_json(&serde_json::json!({}));
    let page = |title: &str| Value::from_json(&serde_json::json!({ "title": title }));
    let eval = |w: &mut Worker, sid: u64, code: &str, setup: &str| {
        w.eval_expression(sid, PAGE, code, &none, &none, Some(setup))
    };
    // A setup that reads no page data: page 2 reuses page 1's run.
    ok(w.scope_open(1, &page("A")));
    ok(w.eval_setup(1, "k", "k.webc", "let n = 0; const next = () => ++n;"));
    assert_eq!(ok(eval(&mut w, 1, "next()", "k")).value, Value::Number(1.0));
    ok(w.scope_open(2, &page("B")));
    ok(w.eval_setup(2, "k", "k.webc", "let n = 0; const next = () => ++n;"));
    assert_eq!(ok(eval(&mut w, 2, "next()", "k")).value, Value::Number(2.0));
    // One that read `title`: page 2 can't have its own value, and 11ty gives it page 1's.
    ok(w.eval_setup(1, "r", "r.webc", "const t = title;"));
    let refused = why(w.eval_setup(2, "r", "r.webc", "const t = title;"));
    assert!(
        refused.contains("r.webc") && refused.contains("`title`") && refused.contains("first page"),
        "{refused}"
    );
    // One that reads the page's data only later, in a function: caught when it is called.
    ok(w.eval_setup(1, "f", "f.webc", "function t() { return title; }"));
    ok(w.eval_setup(2, "f", "f.webc", "function t() { return title; }"));
    let refused = why(eval(&mut w, 2, "t()", "f"));
    assert!(
        refused.contains("f.webc") && refused.contains("`title`"),
        "{refused}"
    );
}

#[test]
fn a_throwing_setup_is_refused_with_its_message() {
    let t = tempfile::tempdir().unwrap();
    let Some(w) = worker(t.path()) else { return };
    let mut w = w.into_inner();
    ok(w.scope_open(1, &Value::from_json(&serde_json::json!({}))));
    let refused = why(w.eval_setup(1, "k", "k.webc", "throw new Error('nope');"));
    assert!(
        refused.contains("failed") && refused.contains("nope"),
        "{refused}"
    );
}

/// What a script's `this` says of its keys is 11ty's answer (the `script-this` fixture) or a
/// refusal. In a setup script and a `webc:type="js"`, 11ty's `Object.keys` leaves the data out and a
/// spread has it, and `hasOwn` says no where a descriptor is there: Brrrty can't tell them apart.
#[test]
fn a_look_at_the_keys_of_this_is_refused_where_brrrty_cannot_answer_it() {
    let t = tempfile::tempdir().unwrap();
    let Some(w) = worker(t.path()) else { return };
    let live = Live(&w, Default::default());
    let data = Value::from_json(&serde_json::json!({ "title": "Hi" }));
    let render = |source: &str| {
        let page = PageScope {
            data: &data,
            evaluator: &live,
        };
        Webc::new(t.path(), Components::new())
            .render(source, Some(&t.path().join("input.webc")), Some(page))
            .map(|r| r.html)
            .map_err(|e| e.to_string())
    };
    for look in [
        "({...this}).title",
        "Object.keys(this).includes('title')",
        "(({ title, ...rest }) => title)(this)",
        "Object.hasOwn(this, 'title')",
        "delete this.title",
        "Object.freeze(this)",
    ] {
        for source in [
            format!("<p><script webc:type=\"js\">{look};</script></p>"),
            format!("<script webc:setup>const a = {look};</script><p @text=\"a\"></p>"),
        ] {
            let e = render(&source).expect_err(&source);
            assert!(e.contains("`this`"), "{source}: {e}");
        }
    }
    // A function the script declares is on 11ty's `this`.
    for look in ["this.f", "'f' in this", "Object.keys(this)"] {
        let e = render(&format!("<p @text=\"function f() {{}} {look}\"></p>")).expect_err(look);
        assert!(e.contains("`this`"), "{look}: {e}");
    }
}
