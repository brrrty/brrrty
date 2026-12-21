//! Which functions the worker proves pure from their text (`worker/pure.mjs`): only those that
//! use nothing but their own names and a few stateless built-ins.

use std::process::Command;

const CASES: &[(&str, bool)] = &[
    // pure
    (
        r#"(u) => (!u ? "/" : typeof u !== "string" ? u : /^(https?:)?\/\//.test(u) ? u : u.startsWith("/") ? u : "/" + u)"#,
        true,
    ),
    (
        "function (s) { const t = String(s).trim(); return t.toUpperCase(); }",
        true,
    ),
    ("s => `${s}-${s.length}`", true),
    ("(a, b) => Math.max(a, b)", true),
    (
        "(list) => list.map((x) => x * 2).filter((x) => x > 1)",
        true,
    ),
    // reads or writes something outside, or can't be followed
    ("() => seen", false),
    ("(u) => { count++; return u; }", false),
    ("(u) => { total += 1; return u; }", false),
    ("function (u) { return this.page.url + u; }", false),
    ("(u) => Math.random() + u", false),
    ("(u) => Date.now() + u", false),
    ("(u) => new Date().getTime() + u", false),
    ("(u) => { String.prototype.x = 1; return u; }", false),
    ("(u) => { Math.foo = 1; return u; }", false),
    ("(u) => /a/.test(u) ? RegExp.$1 : u", false),
    ("(u) => process.env.X + u", false),
    ("(u) => require(\"fs\").readFileSync(u)", false),
    ("async (u) => u", false),
    ("(u) => eval(u)", false),
    ("(u) => u.constructor.constructor(\"return 1\")()", false),
    ("({ a }) => a", false),
    ("(u, v = outer) => u", false),
    ("class A {}", false),
    ("function* (u) { yield u; }", false),
    ("(u) => { const { a } = outer; return a; }", false),
];

#[test]
fn only_self_contained_functions_are_pure() {
    let Ok(_) = Command::new("node").arg("--version").output() else {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let cases: Vec<String> = CASES
        .iter()
        .map(|(src, _)| serde_json::to_string(src).unwrap())
        .collect();
    let script = format!(
        "{}\nconst cases = [{}];\nconst out = cases.map((s) => isPureFunction(new Function(\"return (\" + s + \")\")()));\nconsole.log(JSON.stringify(out));\n",
        include_str!("../src/worker/pure.mjs"),
        cases.join(",")
    );
    let file = dir.path().join("run.mjs");
    std::fs::write(&file, script).unwrap();
    let o = Command::new("node").arg(&file).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let got: Vec<bool> = serde_json::from_slice(&o.stdout).unwrap();
    for ((src, want), got) in CASES.iter().zip(got) {
        assert_eq!(got, *want, "{src}");
    }
}
