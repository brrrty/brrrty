//! Which names around a function the worker takes for constants (`worker/outer.mjs`): only a `const`, or
//! a `let` that gets no other value any more, that holds a primitive value, and only the one the
//! function's name means where it is written.

use std::process::Command;

/// What `outer.mjs` uses of the rest of the worker.
const START: &str = r#"
import inspector from "node:inspector";
import { types as utilTypes } from "node:util";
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
    // a `let` that only the code it is declared in gives a value: that code is over
    ("let x = 'a'; out((u) => u + x);", true),
    ("let x = 0; x = 2; x++; out((u) => u + x);", true),
    (
        "function f(c) { let x = 0; try { for (const t of [1, 3]) if (t > x) x = t; } catch {} c((u) => u + x); } f(out);",
        true,
    ),
    (
        "let x = 0; function f() { let y = 1; y = 2; return y; } x = f(); out((u) => u + x);",
        true,
    ),
    ("for (let x = 0; x < 1; x++) out((u) => u + x);", true),
    ("const x = 'a'; { let x = 'b'; out((u) => u + x); }", true),
    (
        "const x = 'a'; switch (1) { case 1: let x = 'b'; out((u) => u + x); }",
        true,
    ),
    // one that other code may give another value later
    (
        "let x = 0; function f() { x = 1; } out((u) => u + x);",
        false,
    ),
    ("let x = 0; const f = () => x++; out((u) => u + x);", false),
    (
        "let x = 0; const f = (o) => { ({ a: [x] } = o); }; out((u) => u + x);",
        false,
    ),
    (
        "let x = 0; const f = (o) => { for (x of o); }; out((u) => u + x);",
        false,
    ),
    (
        "let x = 0; const f = (a = (x = 1)) => a; out((u) => u + x);",
        false,
    ),
    (
        "let x = 0; class A { b = (x = 1); } out((u) => u + x);",
        false,
    ),
    (
        "async function f(c) { let x = 0; c((u) => u + x); await null; x = 1; } f(out);",
        false,
    ),
    (
        "function* f(c) { let x = 0; c((u) => u + x); yield; x = 1; } f(out).next();",
        false,
    ),
    (
        "let x = 0; const f = (c) => eval(c); out((u) => u + x);",
        false,
    ),
    (
        "import 'node:fs'; let x = 0; out((u) => u + x); await null; x = 1;",
        false,
    ),
    // not a `const`
    ("var x = 'a'; out((u) => u + x);", false),
    ("function f(x) { return (u) => u + x; } out(f('a'));", false),
    (
        "function f({ x }) { return (u) => u + x; } out(f({ x: 'a' }));",
        false,
    ),
    ("function x() {} x = 'a'; out((u) => u + x);", false),
    ("try { throw 'a'; } catch (x) { out((u) => u + x); }", false),
    (
        "const x = 'a'; function f(x) { return (u) => u + x; } out(f('b'));",
        false,
    ),
    (
        "const x = 'a'; function f() { if (true) { var x = 'b'; } return (u) => u + x; } out(f());",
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
    // one of no file
    (
        "const x = 'a'; out(new Function('x', 'return (u) => u + x')('b'));",
        false,
    ),
    ("const x = 'a'; out(((u) => u + x).bind(null));", false),
];

/// Files whose `x` holds `undefined`, or nothing yet. Node 21 and older don't tell those apart, so
/// there it is a constant only where its declaration is certain to have run: the last column.
const UNDEFINED: &[(&str, bool, bool)] = &[
    // the function is made after the declaration
    ("const x = undefined; out((u) => u + x);", true, true),
    ("const { x } = {}; out((u) => u + x);", true, true),
    (
        "const { x } = {}; const f = (c) => { c((u) => u + x); }; f(out);",
        true,
        true,
    ),
    (
        "const { x } = {}; { function f(u) { return u + x; } out(f); }",
        true,
        true,
    ),
    (
        "for (const x of [undefined]) out((u) => u + x);",
        true,
        true,
    ),
    (
        "try { const x = undefined; out((u) => u + x); throw 1; } catch {}",
        true,
        true,
    ),
    // a function declaration that nothing names before the declaration
    (
        "const { x } = {}; function f(c) { c((u) => u + x); } f(out);",
        true,
        true,
    ),
    (
        "function f(u) { return u + x; } const { x } = {}; out(f);",
        true,
        true,
    ),
    (
        "function g(c) { const { x } = {}; c(f); function f(u) { return u + x; } } g(out);",
        true,
        true,
    ),
    (
        "import \"node:fs\"; const { x } = {}; out(f); function f(u) { return u + x; }",
        true,
        true,
    ),
    // a file it imports could import it back, and have the function before its code runs
    (
        "import \"./c0.mjs\"; const { x } = {}; out(f); function f(u) { return u + x; }",
        true,
        false,
    ),
    // named before it, though nothing goes wrong
    (
        "const l = [f]; const { x } = {}; out(l[0]); function f(u) { return u + x; }",
        true,
        false,
    ),
    // made before it, though nothing goes wrong
    (
        "const f = (u) => u + x; const x = undefined; out(f);",
        true,
        false,
    ),
    // the code never came to it
    (
        "try { out((u) => u + x); throw 1; const x = {}; } catch {}",
        false,
        false,
    ),
    (
        "try { out(f); throw 1; const x = {}; function f(u) { return u + x; } } catch {}",
        false,
        false,
    ),
    (
        "try { function f(u) { return u + x; } throw 1; const x = {}; } catch { out(f); }",
        false,
        false,
    ),
    (
        "function g() { out(f); return; const x = {}; function f(u) { return u + x; } } g();",
        false,
        false,
    ),
    (
        "function g() { h(); return; const x = {}; function h() { out((u) => u + x); } } g();",
        false,
        false,
    ),
    (
        "switch (1) { case 0: const x = {}; case 1: out((u) => u + x); }",
        false,
        false,
    ),
    (
        "try { const x = (out((u) => u + x), null.a); } catch {}",
        false,
        false,
    ),
    (
        "try { const { a = out((u) => u + x), x = null.a } = {}; } catch {}",
        false,
        false,
    ),
    (
        "try { for (const x of [out((u) => u + x), null.a]) { } } catch {}",
        false,
        false,
    ),
    // a `let`, which has its value too
    ("let x; out((u) => u + x);", true, false),
    (
        "try { out((u) => u + x); null.a; let x; } catch {}",
        false,
        false,
    ),
];

#[test]
fn only_a_settled_name_that_holds_a_primitive_is_a_constant() {
    let Ok(version) = Command::new("node").arg("--version").output() else {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node");
        return;
    };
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
    let cases = CASES.iter().copied().chain(
        UNDEFINED
            .iter()
            .map(|&(text, want, on_old)| (text, if old { on_old } else { want })),
    );
    for (i, (text, want)) in cases.enumerate() {
        for (ext, load) in [("cjs", "require"), ("mjs", "await import")] {
            let sloppy = ["with (", "eval(", "catch { out(f)"];
            if ext == "mjs" && sloppy.iter().any(|s| text.contains(s))
                || ext == "cjs" && text.starts_with("import")
            {
                continue;
            }
            std::fs::write(dir.path().join(format!("c{i}.{ext}")), text).unwrap();
            script.push_str(&format!(
                "{load}(\"./c{i}.{ext}\");\ngot.push(helpersAround(given, new Map([[\"x\", new Set([\"value\"])]])) !== null);\n"
            ));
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
