//! Which names around a function the worker takes for constants (`worker/outer.mjs`): only a `const`
//! that holds a primitive value, and only the one the function's name means where it is written.

use std::process::Command;

/// What `outer.mjs` uses of the rest of the worker.
const START: &str = r#"
import inspector from "node:inspector";
const InspectorSession = inspector.Session;
const FUNCTIONS = new Set(["FunctionDeclaration", "FunctionExpression"]);
const SCRIPT = { ecmaVersion: "latest", sourceType: "script", allowReturnOutsideFunction: true, allowHashBang: true };
const m = { exports: {} };
new Function("exports", "module", process.binding("natives")["internal/deps/acorn/acorn/dist/acorn"])(m.exports, m);
const acornParser = () => m.exports;
function lineStarts(text) {
  const starts = [0];
  for (const l of text.matchAll(/\r\n|[\n\r\u2028\u2029]/g)) starts.push(l.index + l[0].length);
  return starts;
}
"#;

/// Files that export functions, which all read `x`, and whether it is a constant to each.
const CASES: &[(&str, bool)] = &[
    ("const x = 'a'; out((u) => u + x);", true),
    ("const x = 1, y = 2; out((u) => u + x);", true),
    ("const x = null; out((u) => u + x);", true),
    ("const x = undefined; out((u) => u + x);", true),
    ("const { a: x } = { a: 'a' }; out((u) => u + x);", true),
    (
        "const { b: [, x = 3] } = { b: [] }; out((u) => u + x);",
        true,
    ),
    (
        "function f() { const x = 'a'; return function (u) { return u + x; }; } out(f());",
        true,
    ),
    ("for (const x of ['a']) out((u) => u + x);", true),
    (
        "{ const x = 'a'; { let y = {}; out((u) => [y, u + x]); } }",
        true,
    ),
    (
        "/* two\n lines */\n  const x = 'a';\n\n  out((u) => {\n    return u + x;\n  });",
        true,
    ),
    // another of the name, nearer or further out, doesn't matter when it isn't the one meant
    ("let x = 'b'; { const x = 'a'; out((u) => u + x); }", true),
    (
        "const x = 'a'; { let x = 'b'; x; } out((u) => u + x);",
        true,
    ),
    // not a `const`
    ("let x = 'a'; out((u) => u + x);", false),
    ("var x = 'a'; out((u) => u + x);", false),
    ("function f(x) { return (u) => u + x; } out(f('a'));", false),
    (
        "function f({ x }) { return (u) => u + x; } out(f({ x: 'a' }));",
        false,
    ),
    ("function x() {} x = 'a'; out((u) => u + x);", false),
    ("try { throw 'a'; } catch (x) { out((u) => u + x); }", false),
    ("for (let x = 0; x < 1; x++) out((u) => u + x);", false),
    ("const x = 'a'; { let x = 'b'; out((u) => u + x); }", false),
    (
        "const x = 'a'; function f(x) { return (u) => u + x; } out(f('b'));",
        false,
    ),
    (
        "const x = 'a'; function f() { if (true) { var x = 'b'; } return (u) => u + x; } out(f());",
        false,
    ),
    (
        "const x = 'a'; switch (1) { case 1: let x = 'b'; out((u) => u + x); }",
        false,
    ),
    (
        "const x = 'a'; function f(c) { eval(c); return (u) => u + x; } out(f('var x = 2'));",
        false,
    ),
    (
        "const x = 'a'; with ({ x: 'b' }) { out((u) => u + x); }",
        false,
    ),
    // a `const` whose value can change inside
    ("const x = { a: 1 }; out((u) => u + x);", false),
    ("const x = ['a']; out((u) => u + x);", false),
    ("const x = () => 1; out((u) => u + x);", false),
    // one that has no value yet
    (
        "try { out((u) => u + x); throw 1; const x = {}; } catch {}",
        false,
    ),
    // one of no file
    (
        "const x = 'a'; out(new Function('x', 'return (u) => u + x')('b'));",
        false,
    ),
    ("const x = 'a'; out(((u) => u + x).bind(null));", false),
];

#[test]
fn only_a_const_that_holds_a_primitive_is_a_constant() {
    let Ok(version) = Command::new("node").arg("--version").output() else {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node");
        return;
    };
    // Node 20 and older give `undefined` for a `const` the code hasn't come to, so there a name
    // that holds `undefined` isn't taken for a constant.
    let version = String::from_utf8_lossy(&version.stdout).into_owned();
    let old = ["v18.", "v19.", "v20.", "v21."]
        .iter()
        .any(|v| version.starts_with(v));
    let dir = tempfile::tempdir().unwrap();
    let mut script = format!(
        "{START}{}\nimport {{ createRequire }} from \"node:module\";\nconst require = createRequire(import.meta.url);\nlet given;\nglobalThis.out = (f) => {{ given = f; }};\nconst got = [];\n",
        include_str!("../src/worker/outer.mjs")
    );
    // Each as CommonJS, and as an ES module where that is strict enough to load it.
    let mut wanted = Vec::new();
    for (i, (text, want)) in CASES.iter().enumerate() {
        for (ext, load) in [("cjs", "require"), ("mjs", "await import")] {
            if ext == "mjs" && (text.contains("with (") || text.contains("eval(")) {
                continue;
            }
            std::fs::write(dir.path().join(format!("c{i}.{ext}")), text).unwrap();
            script.push_str(&format!(
                "{load}(\"./c{i}.{ext}\");\ngot.push(helpersAround(given, new Map([[\"x\", new Set([\"value\"])]])) !== null);\n"
            ));
            let want = *want && !(old && text.starts_with("const x = undefined;"));
            wanted.push((format!("{ext}: {text}"), want));
        }
    }
    script.push_str("console.log(JSON.stringify([got, \"__brrrtyFunction\" in globalThis]));\n");
    let file = dir.path().join("run.mjs");
    std::fs::write(&file, script).unwrap();
    let o = Command::new("node").arg(&file).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let (got, left): (Vec<bool>, bool) = serde_json::from_slice(&o.stdout).unwrap();
    assert!(!left, "the worker's own global is still there");
    assert_eq!(got.len(), wanted.len());
    let wrong: Vec<String> = wanted
        .iter()
        .zip(got)
        .filter(|((_, want), got)| got != want)
        .map(|((text, _), got)| format!("constant = {got}: {text}"))
        .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
