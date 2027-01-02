//! Which functions the worker proves pure though they call helpers of their file or look words up in
//! its tables (`worker/pure.mjs` with `worker/outer.mjs`).

use std::process::Command;

/// What the two files use of the rest of the worker.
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

/// Files that give `out` a function, and whether it is proven.
const CASES: &[(&str, bool)] = &[
    // helpers
    ("function h(s) { return s + 1; } out((u) => h(u));", true),
    ("const h = (s) => s + 1; out((u) => h(u));", true),
    ("out((u) => h(u)); function h(s) { return s + 1; }", true),
    (
        "function a(s) { return s ? b(s - 1) : 0; } function b(s) { return a(s); } out((u) => a(u));",
        true,
    ),
    (
        "const P = 'p'; function a(s) { return P + s; } function b(s) { return a(s); } out((u) => b(u));",
        true,
    ),
    (
        "function h(o) { return o.x; } out((u) => h({ x: u }));",
        true,
    ),
    (
        "function h() { return 1; } h = () => 2; out((u) => h(u));",
        false,
    ),
    (
        "function h() { return 1; } [h] = [() => 2]; out((u) => h(u));",
        false,
    ),
    (
        "function h() { return 1; } ({ a: h } = { a: () => 2 }); out((u) => h(u));",
        false,
    ),
    (
        "function h() { return 1; } for (h of [() => 2]); out((u) => h(u));",
        false,
    ),
    (
        "function f() { function h() { return 1; } { function h() { return 2; } } return (u) => h(u); } out(f());",
        false,
    ),
    ("let h = () => 1; out((u) => h(u));", false),
    (
        "let n = 0; function h() { return n++; } out((u) => h(u));",
        false,
    ),
    (
        "let n = 0; function b() { return n; } function a() { return b(); } out((u) => a(u));",
        true,
    ),
    (
        "let n = 0; function b() { return n; } function a() { return b(); } out((u) => a(u)); out.n = () => n++;",
        false,
    ),
    (
        "function h() { return Math.random(); } out((u) => h(u));",
        false,
    ),
    (
        "function h(s) { h.n = s; return 1; } out((u) => h(u));",
        false,
    ),
    // a helper used as anything but a function to call
    (
        "function h() { return 1; } out((u) => { const k = h; return k(u); });",
        false,
    ),
    ("function h() { return 1; } out((u) => h.n);", false),
    ("function h() { return 1; } out((u) => new h(u));", false),
    ("function h() { return 1; } out((u) => h`a`);", false),
    ("const h = ((s) => s).bind(null); out((u) => h(u));", false),
    (
        "const h = new Proxy((s) => s, {}); out((u) => h(u));",
        false,
    ),
    // what neither may do with what the other made
    (
        "function h() { return new Intl.DateTimeFormat('en'); } out((u) => h().format());",
        false,
    ),
    (
        "function h(k) { const o = {}; o.map = (f) => f; return o; } out((u) => h().map(String));",
        false,
    ),
    // tables
    ("const T = { a: 1 }; out((u) => T[u]);", true),
    ("const T = { a: 1 }; out((u) => T[u.k] || T.a);", true),
    ("const T = ['a']; out((u) => T[u - 1].slice(1));", true),
    ("const T = ['a']; out((u) => T[0]);", true),
    (
        "const T = { a: 1 }; const other = (k) => [T[k], T.a]; out((u) => T[u]);",
        true,
    ),
    (
        "const T = Object.freeze({ a: 1 }); globalThis.kept = T; out((u) => T[u]);",
        true,
    ),
    ("const T = { a: 1 }; T.a = 2; out((u) => T[u]);", false),
    ("const T = { a: 1 }; T.a++; out((u) => T[u]);", false),
    (
        "const T = { a: 1 }; const g = () => { delete T.a; }; out((u) => T[u]);",
        false,
    ),
    (
        "const T = { a: 1 }; const g = () => { [T.a] = [2]; }; out((u) => T[u]);",
        false,
    ),
    (
        "const T = { a: 1 }; const g = () => { ({ x: T.a } = { x: 2 }); }; out((u) => T[u]);",
        false,
    ),
    (
        "const T = { a: 1 }; const g = () => { for (T.a of [2]); }; out((u) => T[u]);",
        false,
    ),
    (
        "const T = ['a']; const g = () => T.push('b'); out((u) => T[u - 1]);",
        false,
    ),
    (
        "const T = ['a']; const g = () => T?.push('b'); out((u) => T[u - 1]);",
        false,
    ),
    (
        "const T = ['a']; const g = () => (T?.push)('b'); out((u) => T[u - 1]);",
        false,
    ),
    (
        "const T = { a: 1 }; const g = () => T['x']`b`; out((u) => T[u]);",
        false,
    ),
    (
        "const T = { a: 1 }; const g = { T }; out((u) => T[u]);",
        false,
    ),
    (
        "const T = { a: 1 }; const g = [...Object.keys(T)]; out((u) => T[u]);",
        false,
    ),
    ("const O = { a: 1 }; const T = O; out((u) => T[u]);", false),
    ("let T = { a: 1 }; out((u) => T[u]);", false),
    ("const T = { a: {} }; out((u) => T[u]);", false),
    (
        "const T = Object.freeze({ a: {} }); out((u) => T[u]);",
        false,
    ),
    (
        "const T = { get a() { return Math.random(); } }; out((u) => T[u]);",
        false,
    ),
    (
        "const T = { __proto__: { b: 1 } }; out((u) => T[u]);",
        false,
    ),
    // the table itself, not a member
    ("const T = { a: 1 }; out((u) => T);", false),
    (
        "const T = { a: 1 }; out((u) => { T[u] = 1; return 1; });",
        false,
    ),
    // What JavaScript has under any object's names is one object for all: `T["constructor"]`.
    ("const T = { a: 1 }; out((u) => T[u](u));", false),
    ("const T = { a: 1 }; out((u) => T.toString);", false),
    (
        "const T = { a: 1 }; out((u) => { const c = T[u]; const f = c[u]; return f('return 1'); });",
        false,
    ),
    (
        "const T = { a: 1 }; out((u) => { const c = T[u]; return c.freeze(c); });",
        false,
    ),
    (
        "const T = { a: 1 }; out((u) => { const c = T[u]; return c.call(u); });",
        false,
    ),
    (
        "const T = { a: 1 }; function h(l) { return l.push(1); } out((u) => h(T[u]));",
        false,
    ),
    ("const T = ['a']; out((u) => T[u]);", false),
    ("const T = ['a']; out((u) => T[u - 1 + 'x']);", false),
    // a regex that only tests, and keeps no place between two tests
    ("const R = /^a+$/i; out((u) => R.test(u));", true),
    (
        "const R = /^a+$/; function d(u) { return R.test(u) ? 1 : 2; } out((u) => d(u));",
        true,
    ),
    (
        "const R = /a/; const other = (v) => R.test(v); out((u) => R.test(u));",
        true,
    ),
    ("const R = /a/g; out((u) => R.test(u));", false),
    ("const R = /a/y; out((u) => R.test(u));", false),
    ("let R = /a/; out((u) => R.test(u));", false),
    ("const R = new RegExp('a'); out((u) => R.test(u));", false),
    ("const R = /a/; out((u) => R.lastIndex);", false),
    ("const R = /a/; out((u) => R);", false),
    (
        "const R = /a/; const g = () => R.compile('b'); out((u) => R.test(u));",
        false,
    ),
    (
        "const R = /a/; R.test = () => Math.random(); out((u) => R.test(u));",
        false,
    ),
    (
        "const R = /a/; const g = { R }; out((u) => R.test(u));",
        false,
    ),
    (
        "const R = /a/; globalThis.kept = R; out((u) => R.test(u));",
        false,
    ),
    // Nunjucks's `SafeString`, made anew in each call
    (
        "const { SafeString } = nj.runtime; out((u) => new SafeString(u));",
        true,
    ),
    (
        "const { runtime: r } = nj; out((u) => { if (!u) return new r.SafeString(''); return new r.SafeString(String(u)); });",
        true,
    ),
    (
        "const n = nj; out((u) => new n.runtime.SafeString(u));",
        true,
    ),
    (
        "let { SafeString } = nj.runtime; out((u) => new SafeString(u));",
        false,
    ),
    ("const r = nj.runtime; out((u) => new r.Other(u));", false),
    ("const r = nj.runtime; out((u) => r.SafeString(u));", false),
    ("const r = nj.runtime; out((u) => r.SafeString);", false),
    (
        "const r = nj.runtime; out((u) => [new r.SafeString(u), r]);",
        false,
    ),
    (
        "const r = { get SafeString() { return nj.runtime.SafeString; } }; out((u) => new r.SafeString(u));",
        false,
    ),
    (
        "class SafeString { constructor(s) { SafeString.n = s; } } const S = SafeString; out((u) => new S(u));",
        false,
    ),
];

/// The same, only as an ES module.
const MODULES: &[(&str, bool)] = &[
    (
        "export function h(s) { return s + 1; } out((u) => h(u));",
        true,
    ),
    (
        "export default function h(s) { return s + 1; } out((u) => h(u));",
        true,
    ),
    ("export const T = { a: 1 }; out((u) => T[u]);", false),
    ("const T = { a: 1 }; export { T }; out((u) => T[u]);", false),
    (
        "const T = { a: 1 }; export default T; out((u) => T[u]);",
        false,
    ),
    (
        "export const T = Object.freeze({ a: 1 }); out((u) => T[u]);",
        true,
    ),
];

#[test]
fn a_function_is_pure_with_its_helpers_and_tables_only_when_nothing_changes_them() {
    let Ok(_) = Command::new("node").arg("--version").output() else {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let mut script = format!(
        "{START}{}\n{}\nouterHelpers = (fn, names) => helpersAround(fn, names);\nimport {{ createRequire }} from \"node:module\";\nconst require = createRequire(import.meta.url);\nlet given;\nglobalThis.out = (f) => {{ given = f; }};\nglobalThis.nj = {{ runtime: {{ SafeString: function (v) {{ this.val = v; }}, Other: class {{}} }} }};\nnunjucksSafeString = () => globalThis.nj.runtime.SafeString;\nconst got = [];\n",
        include_str!("../src/worker/pure.mjs"),
        include_str!("../src/worker/outer.mjs")
    );
    let common = CASES.iter().flat_map(|c| [("cjs", c), ("mjs", c)]);
    let mut wanted = Vec::new();
    for (i, (ext, (text, want))) in common.chain(MODULES.iter().map(|c| ("mjs", c))).enumerate() {
        // An ES module is strict: a function's name in a block is that block's own.
        if ext == "mjs" && text.contains("{ function h() { return 2; } }") {
            continue;
        }
        let load = if ext == "cjs" {
            "require"
        } else {
            "await import"
        };
        std::fs::write(dir.path().join(format!("c{i}.{ext}")), text).unwrap();
        script.push_str(&format!(
            "{load}(\"./c{i}.{ext}\");\ngot.push(isPureFunction(given, true));\n"
        ));
        wanted.push((format!("{ext}: {text}"), *want));
    }
    script.push_str("console.log(JSON.stringify(got));\n");
    let file = dir.path().join("run.mjs");
    std::fs::write(&file, script).unwrap();
    let o = Command::new("node").arg(&file).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let got: Vec<bool> = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(got.len(), wanted.len());
    let wrong: Vec<String> = wanted
        .iter()
        .zip(got)
        .filter(|((_, want), got)| got != want)
        .map(|((text, _), got)| format!("pure = {got}: {text}"))
        .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
