//! `BRRRTY_JS_TRACE=1` also says how long each phase of a build took, so a slow site can be
//! profiled from a log without running it here.

use std::fs;
use std::process::Command;

fn trace(set: bool) -> String {
    let t = tempfile::tempdir().expect("tempdir");
    fs::write(t.path().join("index.md"), "# hi\n").expect("write");
    let mut c = Command::new(env!("CARGO_BIN_EXE_brrrty"));
    c.current_dir(t.path()).args(["build"]);
    if set {
        c.env("BRRRTY_JS_TRACE", "1");
    }
    let o = c.output().expect("run brrrty");
    assert!(o.status.success(), "{o:?}");
    String::from_utf8_lossy(&o.stderr).into_owned()
}

#[test]
fn the_trace_names_each_phase_of_a_build_in_order() {
    let err = trace(true);
    let names = [
        "config loaded",
        "templates loaded",
        "pages rendered",
        "build done",
    ];
    let mut at = 0;
    for n in names {
        let found = err[at..]
            .find(&format!("phase: {n} "))
            .unwrap_or_else(|| panic!("no `phase: {n}` line in order:\n{err}"));
        at += found;
    }
}

#[test]
fn without_the_trace_a_build_says_nothing_of_phases() {
    assert!(!trace(false).contains("phase:"));
}
