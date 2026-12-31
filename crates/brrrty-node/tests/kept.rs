//! Which functions the worker proves that keep what they read from files in a `Map`
//! (`worker/kept.mjs`, with `worker/pure.mjs` and `worker/outer.mjs`).

use std::process::Command;

/// What the files use of the rest of the worker.
const START: &str = r#"
import inspector from "node:inspector";
import fs from "node:fs";
import path from "node:path";
import nodeCrypto from "node:crypto";
import nodeModule, { createRequire } from "node:module";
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
const root = process.cwd();
const fileMisses = { paused: false };
const lstatRaw = fs.lstatSync.bind(fs);
const statFollowed = fs.statSync.bind(fs);
const realpathRaw = fs.realpathSync.bind(fs);
const within = (p, dir) => p === dir || p.startsWith(dir + path.sep);
"#;

const THEN: &str = r#"
for (const name of ["readFileSync", "existsSync"]) {
  const real = fs[name];
  fs[name] = function (p, ...rest) {
    noteAsked(typeof p === "string" ? path.resolve(root, p) : null);
    return real.call(this, p, ...rest);
  };
  readsNoted.add(fs[name]);
}
nodeModule.syncBuiltinESMExports();
outerHelpers = (fn, names, top, inside) => helpersAround(fn, names, inside);
outerKept = (fn) => keptAround(fn);
const require = createRequire(import.meta.url);
let given;
globalThis.out = (f) => { given = f; };
const got = [];
"#;

/// The one that fills `C`, and gives what is there.
const PLAIN: &str = "if (!C.has(k)) C.set(k, readFileSync(k + '.txt', 'utf8')); return C.get(k);";

/// The bodies of a function `(k, other)`, and whether it is proven.
const BODIES: &[(&str, bool)] = &[
    (PLAIN, true),
    (
        "if (!C.has(k)) { C.set(k, readFileSync(`${D}/${k}`, { encoding: 'utf-8' }).trim().replace(/a/g, 'b')); } return C.get(k) + other;",
        true,
    ),
    (
        "const u = other || 'x'; if (!C.has(k)) { const f = 'a' + k; if (!existsSync(f)) { throw new Error(`no ${k}`); } C.set(k, readFileSync(f).toString('utf8')); } return `${C.get(k)}${u}`;",
        true,
    ),
    (
        "if (!C.has(k)) C.set(k, createHash('md5').update(readFileSync('a' + k)).digest('hex')); return C.get(k).slice(0, 8);",
        true,
    ),
    // what is kept follows from more than the key
    (
        "if (!C.has(k)) C.set(k, readFileSync('a' + k, 'utf8') + other); return C.get(k);",
        false,
    ),
    (
        "if (!C.has(k)) C.set(k, readFileSync('a' + k, 'utf8') + n); return C.get(k);",
        false,
    ),
    (
        "if (!C.has(k)) C.set(k, readFileSync('a' + k, 'utf8') + Date.now()); return C.get(k);",
        false,
    ),
    (
        "const f = other; if (!C.has(k)) C.set(k, readFileSync(f, 'utf8')); return C.get(k);",
        false,
    ),
    (
        "if (!C.has(k)) C.set(k, readFileSync('a' + this.page, 'utf8')); return C.get(k);",
        false,
    ),
    // `0` and `-0` are one key
    (
        "if (!C.has(k)) C.set(k, readFileSync('a' + 1 / k, 'utf8')); return C.get(k);",
        false,
    ),
    // the key isn't what the call was given
    (
        "k = k + n; if (!C.has(k)) C.set(k, readFileSync('a' + k, 'utf8')); return C.get(k);",
        false,
    ),
    (
        "if (!C.has(k)) C.set(other, readFileSync('a' + k, 'utf8')); return C.get(k);",
        false,
    ),
    (
        "if (!C.has(other)) C.set(k, readFileSync('a' + k, 'utf8')); return C.get(k);",
        false,
    ),
    // more is done with the `Map` than that
    (
        "if (!C.has(k)) C.set(k, readFileSync('a' + k, 'utf8')); return C.get(other);",
        false,
    ),
    (
        "if (!C.has(k)) C.set(k, readFileSync('a' + k, 'utf8')); return C.get(k) + C.size;",
        false,
    ),
    (
        "const was = C.get(k); if (!C.has(k)) C.set(k, readFileSync('a' + k, 'utf8')); return was;",
        false,
    ),
    (
        "const was = g(); if (!C.has(k)) C.set(k, readFileSync('a' + k, 'utf8')); return was; function g() { return C.get(k); }",
        false,
    ),
    (
        "if (!C.has(k)) C.set(k, readFileSync('a' + k, 'utf8')); return C;",
        false,
    ),
    (
        "if (other) { if (!C.has(k)) C.set(k, readFileSync('a' + k, 'utf8')); } return C.get(k);",
        false,
    ),
    // an object, which who gets it can change
    (
        "if (!C.has(k)) C.set(k, readFileSync('a' + k)); return C.get(k);",
        false,
    ),
    (
        "if (!C.has(k)) C.set(k, readFileSync('a' + k, 'utf8').split('a')); return C.get(k);",
        false,
    ),
    // a step that does something else, or may
    (
        "if (!C.has(k)) { n++; C.set(k, readFileSync('a' + k, 'utf8')); } return C.get(k);",
        false,
    ),
    (
        "if (!C.has(k)) { C.set(k, readFileSync('a' + k, 'utf8').replace(/a/, () => n++)); } return C.get(k);",
        false,
    ),
    // and all else has to be pure as ever
    (
        "n++; if (!C.has(k)) C.set(k, readFileSync('a' + k, 'utf8')); return C.get(k);",
        false,
    ),
    (
        "if (!C.has(k)) C.set(k, readFileSync('a' + k, 'utf8')); return C.get(k) + Math.random();",
        false,
    ),
];

const HEAD: &str = "const { readFileSync, existsSync } = require('node:fs'); const { createHash } = require('node:crypto'); const D = 'd'; let n = 0; const C = new Map();";

/// Whole files, with `PLAIN` for the body, and whether the function they give is proven.
const FILES: &[(&str, bool)] = &[
    (
        "HEAD const h = (k) => { PLAIN }; out((k, l) => h(k) + l);",
        true,
    ),
    (
        "const fs = require('fs'); const C = new Map(); out((k) => { if (!C.has(k)) C.set(k, fs.readFileSync('a' + k, 'utf8')); return C.get(k); });",
        true,
    ),
    (
        "HEAD function f() { const D = 'e'; return D; } out((k) => { PLAIN });",
        true,
    ),
    // something else has the `Map`
    (
        "HEAD out((k) => { PLAIN }); const clear = () => C.clear();",
        false,
    ),
    ("HEAD out((k) => { PLAIN }); globalThis.kept = C;", false),
    (
        "HEAD out((k) => { PLAIN }); const g = (k) => { PLAIN };",
        false,
    ),
    (
        "const { readFileSync } = require('node:fs'); let C = new Map(); out((k) => { PLAIN });",
        false,
    ),
    (
        "const { readFileSync } = require('node:fs'); class M extends Map {} const C = new M(); out((k) => { PLAIN });",
        false,
    ),
    // functions of one text that share the `Map` and mean something else by another name
    (
        "HEAD const make = (d) => { const E = d; return (k) => { if (!C.has(k)) C.set(k, readFileSync(E + k, 'utf8')); return C.get(k); }; }; make('a'); out(make('b'));",
        false,
    ),
    (
        "HEAD const make = (d) => { const E = d; return (k) => { PLAIN + E }; }; make('a'); out(make('b'));",
        false,
    ),
    // not Node's function
    (
        "const readFileSync = (f) => f + Math.random(); const C = new Map(); out((k) => { PLAIN });",
        false,
    ),
    (
        "const fs = { readFileSync: () => Math.random() }; const C = new Map(); out((k) => { if (!C.has(k)) C.set(k, fs.readFileSync('a' + k, 'utf8')); return C.get(k); });",
        false,
    ),
];

const MODULES: &[(&str, bool)] = &[
    (
        "import { readFileSync } from 'node:fs'; const C = new Map(); out((k) => { PLAIN });",
        true,
    ),
    (
        "import * as fs from 'node:fs'; const C = new Map(); out((k) => { if (!C.has(k)) C.set(k, fs.readFileSync('a' + k, 'utf8')); return C.get(k); });",
        true,
    ),
    (
        "import { readFileSync } from 'node:fs'; export const C = new Map(); out((k) => { PLAIN });",
        false,
    ),
    (
        "import { readFileSync } from 'node:fs'; const C = new Map(); export { C }; out((k) => { PLAIN });",
        false,
    ),
];

#[test]
fn a_function_that_keeps_what_it_reads_is_pure_only_when_the_key_says_it_all() {
    let Ok(_) = Command::new("node").arg("--version").output() else {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let mut script = format!(
        "{START}{}\n{}\n{}\n{THEN}",
        include_str!("../src/worker/pure.mjs"),
        include_str!("../src/worker/outer.mjs"),
        include_str!("../src/worker/kept.mjs")
    );
    let bodies = BODIES.iter().flat_map(|(body, want)| {
        ["function (k, other) {", "(k, other) => {"]
            .map(|open| ("cjs", format!("{HEAD} out({open} {body} }});"), *want))
    });
    let whole = |ext: &'static str, list: &'static [(&str, bool)]| {
        list.iter().map(move |(text, want)| {
            let text = text
                .replace("HEAD", HEAD)
                .replace("PLAIN + E", &PLAIN.replace("C.get(k)", "C.get(k) + E"));
            (ext, text.replace("PLAIN", PLAIN), *want)
        })
    };
    let cases: Vec<_> = bodies
        .chain(whole("cjs", FILES))
        .chain(whole("mjs", MODULES))
        .collect();
    for (i, (ext, text, _)) in cases.iter().enumerate() {
        let load = if *ext == "cjs" {
            "require"
        } else {
            "await import"
        };
        std::fs::write(dir.path().join(format!("c{i}.{ext}")), text).unwrap();
        script.push_str(&format!(
            "{load}(\"./c{i}.{ext}\");\ngot.push(isPureFunction(given, true));\n"
        ));
    }
    script.push_str("console.log(JSON.stringify(got));\n");
    let file = dir.path().join("run.mjs");
    std::fs::write(&file, script).unwrap();
    let o = Command::new("node").arg(&file).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let got: Vec<bool> = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(got.len(), cases.len());
    let wrong: Vec<String> = cases
        .iter()
        .zip(got)
        .filter(|((_, _, want), got)| got != want)
        .map(|((_, text, _), got)| format!("pure = {got}: {text}"))
        .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// What a `Map` held before the proof is made again to see its files, and is as it was after.
#[test]
fn what_was_kept_before_the_proof_is_looked_at_again() {
    let Ok(_) = Command::new("node").arg("--version").output() else {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let mut script = format!(
        "{START}{}\n{}\n{}\n{THEN}",
        include_str!("../src/worker/pure.mjs"),
        include_str!("../src/worker/outer.mjs"),
        include_str!("../src/worker/kept.mjs")
    );
    script.push_str(
        r#"
const say = (...x) => got.push(x.join(" "));
// Read before the proof, and not changed.
require("./c.cjs");
given("old");
say(isPureFunction(given, true), given("old"), keptUnsure(given), reliedChanged() === undefined);
// Changed after it was read: what was kept stays.
fs.writeFileSync("old.txt", "new");
say(given("old"), keptUnsure(given), reliedChanged() !== undefined);
// Read, and changed before the proof.
delete require.cache[require.resolve("./c.cjs")];
require("./c.cjs");
given("two");
fs.writeFileSync("two.txt", "other");
say(isPureFunction(given, true), given("two"), keptUnsure(given));
// Gone before the proof: it doesn't throw where it didn't.
delete require.cache[require.resolve("./c.cjs")];
require("./c.cjs");
given("three");
fs.unlinkSync("three.txt");
say(isPureFunction(given, true), given("three"), keptUnsure(given));
// A list is another key each time.
delete require.cache[require.resolve("./c.cjs")];
require("./c.cjs");
say(isPureFunction(given, true), given(["four"]), keptUnsure(given));
console.log(JSON.stringify(got));
"#,
    );
    for name in ["old", "two", "three", "four"] {
        std::fs::write(dir.path().join(format!("{name}.txt")), name).unwrap();
    }
    let text = format!("{HEAD} out((k) => {{ {PLAIN} }});");
    std::fs::write(dir.path().join("c.cjs"), text).unwrap();
    std::fs::write(dir.path().join("run.mjs"), script).unwrap();
    let o = Command::new("node")
        .current_dir(dir.path())
        .arg("run.mjs")
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let got: Vec<String> = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(
        got,
        [
            "true old false true",
            "old false true",
            "true two true",
            "true three true",
            "true four true"
        ]
    );
}
