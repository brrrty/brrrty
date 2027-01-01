//! How long the replay check waits for a request before it gives up.

use std::fs;

use brrrty_js::Value;
use brrrty_js::runtime::{JsResult, JsRuntime};
use brrrty_node::{NodeInfo, RunMode, Worker, find_node};

mod watch;

fn node() -> Option<NodeInfo> {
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

fn ok<T: std::fmt::Debug>(r: JsResult<T>) -> T {
    match r {
        JsResult::Ok(v) => v,
        other => panic!("{other:?}"),
    }
}

/// The floor is read once per process, so the test sets it for a run of
/// itself in a process of its own.
const FLOOR: &str = "BRRRTY_JS_REPLAY_FLOOR_MS";

/// Build one page whose template returns at once the first time and does
/// `again` when it runs again, then run the replay check.
fn verify(node: &NodeInfo, again: &str) -> JsResult<()> {
    let t = tempfile::tempdir().unwrap();
    let template = format!(
        "const fs = require('fs');\nmodule.exports = () => {{\n  const again = fs.readFileSync('marker', 'utf8') === '1';\n  fs.writeFileSync('marker', '1');\n  if (again) {{ {again} }}\n  return 'x';\n}};\n"
    );
    fs::write(t.path().join("p.11ty.js"), template).unwrap();
    // There before the build: the check hides a file the first run made.
    fs::write(t.path().join("marker"), "0").unwrap();
    let mut w = Worker::start(node, t.path(), RunMode::Build).expect("starts");
    ok(w.set_argument(&Value::from_json(&serde_json::json!({}))));
    ok(w.template_setup(&[], &[], &[], &Default::default()));
    let page = ok(w.load_template(&t.path().join("p.11ty.js"), false));
    ok(w.begin_calls());
    let _unit = brrrty_js::functions::UnitGuard::enter("content p".to_string());
    ok(w.render(
        page.id,
        &Value::from_json(&serde_json::json!({})),
        None,
        &[],
        &mut |name: &str, _: &[Value]| Err(format!("no filter {name}")),
    ));
    w.verify()
}

/// A call may take far longer when it runs again than it did the first time
/// (a busy machine, work the first run did once): the check waits for it. A
/// call that never returns still ends the check.
#[test]
fn a_slow_call_is_waited_for_and_a_stuck_one_is_not() {
    let Some(node) = node() else { return };
    if std::env::var_os(FLOOR).is_none() {
        let run = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "a_slow_call_is_waited_for_and_a_stuck_one_is_not",
                "--nocapture",
            ])
            .env(FLOOR, "300")
            .output()
            .unwrap();
        let out = String::from_utf8_lossy(&run.stdout);
        assert!(
            run.status.success() && out.contains("1 passed"),
            "{out}{}",
            String::from_utf8_lossy(&run.stderr)
        );
        return;
    }
    // Several times the floor, and thousands of times the first run's.
    ok(verify(
        &node,
        "Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 2000);",
    ));
    match verify(&node, "for (;;) {}") {
        JsResult::Failed(f) => assert!(
            f.message.contains("longer than the first run allows"),
            "{f:?}"
        ),
        other => panic!("{other:?}"),
    }
}
