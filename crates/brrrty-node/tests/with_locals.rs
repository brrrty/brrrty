//! `worker/with_locals.mjs`: a template function made from text that reads its data through
//! `with (locals)`, as ejs makes them, is compiled without the `with` where that changes nothing.

use std::process::Command;

const START: &str = r#"
import vm from "node:vm";
import { types } from "node:util";
const source = process.binding("natives")["internal/deps/acorn/acorn/dist/acorn"];
const m = { exports: {} };
new Function("exports", "module", source)(m.exports, m);
// A page's data as the worker gives it: ejs hands the function that itself.
const view = new Proxy({ title: "v", toString: undefined, who() { return this === view } }, {});
const make = withLocalsCompiler(() => m.exports, Function, (data) => data === view || (!types.isProxy(data) && Object.getPrototypeOf(data) === null));
const PARAMS = "locals, escapeFn, include, rethrow";
// The text ejs 3.1.10 makes of a template whose code is `body`.
const text = (body) => `var __line = 1
  , __lines = "text"
  , __filename = undefined;
try {
  var __output = "";
  function __append(s) { if (s !== undefined && s !== null) __output += s }
  with (locals || {}) {
    ; ${body}
  }
  return __output;
} catch (e) {
 rethrow(e, __lines, __filename, __line, escapeFn);
}
`;
const rethrow = (e, lines, file, line) => { throw new Error(`${line}: ${e.name}: ${e.message}`); };
const bare = (data) => Object.create(null, Object.getOwnPropertyDescriptors(data));
const call = (fn, data) => {
  const self = { me: "context" };
  try { return fn.call(self, data, String, () => "inc", rethrow); } catch (e) { return `threw ${e.message}`; }
};
"#;

/// What the module, then `START` and `script`, prints as JSON.
fn run(script: &str) -> Option<serde_json::Value> {
    let Ok(_) = Command::new("node").arg("--version").output() else {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node");
        return None;
    };
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("run.mjs");
    let source = include_str!("../src/worker/with_locals.mjs");
    std::fs::write(&file, format!("{START}\n{source}\n{script}\n")).unwrap();
    let o = Command::new("node")
        .arg("--no-deprecation")
        .arg(&file)
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    Some(serde_json::from_slice(&o.stdout).unwrap())
}

/// The template's code, its data, and whether the `with` can go. Each gives what it gives with it.
const CASES: &[(&str, &str, bool)] = &[
    (
        "for (const i of list) __append(i + title)",
        "{ list: [1, 2], title: 'x' }",
        true,
    ),
    // Names nothing declares are globals, in and out of a callback.
    (
        "g1 = 2; for (g2 of list) g1 += g2; __append(list.findIndex((i) => i === g2) + ':' + g1)",
        "{ list: [1, 2] }",
        true,
    ),
    (
        "for (const i of list) __append(typeof nothing + typeof title)",
        "{ list: [1], title: 'x' }",
        true,
    ),
    (
        "for (const i of list) __append(nothing)",
        "{ list: [1] }",
        true,
    ),
    (
        "var n = 0; for (const i of list) n += i; __append(n)",
        "{ list: [1, 2] }",
        true,
    ),
    // The data hides what is outside: a global, the template's own names.
    (
        "for (const i of list) __append(Math + __line + undefined)",
        "{ list: [1], Math: 'm', __line: 'l', undefined: 'u' }",
        true,
    ),
    (
        "for (const i of list) { __append(let) }",
        "{ list: [1], let: 1 }",
        true,
    ),
    (
        "for (const i of list) __append(typeof toString)",
        "{ list: [1], toString: 1 }",
        true,
    ),
    // What is spelled like a name of the data and is none.
    (
        "for (const i of list) __append(i.title + ({ title: 1 }).title + ({ title() { return 2 } }).title() + this.me)",
        "{ list: [{ title: 2 }], title: 'x' }",
        true,
    ),
    (
        "title: for (const i of list) { for (;;) { if (i > 1) break title; continue title } }",
        "{ list: [1, 2, 3], title: 'x' }",
        true,
    ),
    (
        "for (const i of list) __append(new (class { title = 3; static get list() { return 1 } })().title)",
        "{ list: [1], title: 'x' }",
        true,
    ),
    // Every place a name is read in.
    (
        "for (const i of list) __append(JSON.stringify({ title, list, [title]: title, a: { title } }))",
        "{ list: [1], title: 'x' }",
        true,
    ),
    (
        "for (const i of list) __append(`${title}${list[title.length - 1]}${title?.length}` + (title in { x: 1 }) + [...title, ...list])",
        "{ list: [1], title: 'x' }",
        true,
    ),
    (
        "for (const i of list) __append(((a = title, { b = title } = {}) => a + b)())",
        "{ list: [1], title: 'x' }",
        true,
    ),
    (
        "for (const i of list) { const { [title]: b = title } = {}; __append(b) }",
        "{ list: [1], title: 'x' }",
        true,
    ),
    (
        "for (const i of list) __append(new title(i).a + (new title).a)",
        "{ list: [1], title: function (a) { this.a = a } }",
        true,
    ),
    (
        "for (const i of list) { box.n = title; box[title]++; __append(JSON.stringify(box)) }",
        "{ list: [1], title: 'x', box: { x: 1 } }",
        true,
    ),
    (
        "for (const i of list) __append(title\n/ 2 / i)",
        "{ list: [1], title: 8 }",
        true,
    ),
    (
        "for (const i of list) __append(/title/g.test(title) + `title${i}`)",
        "{ list: [1], title: 'title' }",
        true,
    ),
    // The data's own functions get the data as `this`.
    (
        "for (const i of list) __append(who(i) + who?.(i) + who`a` + (who)(i) + (0, who)(i))",
        "{ list: [1], name: 'n', who() { return this && this.name } }",
        false,
    ),
    (
        "for (const i of list) __append(title)",
        "{ list: [1], n: 0, get title() { return ++this.n } }",
        true,
    ),
    // A write, a declaration and a delete of a name of the data.
    (
        "for (const i of list) title += i; __append(title)",
        "{ list: [1], title: 'x' }",
        false,
    ),
    (
        "for (const i of list) n++; __append(n)",
        "{ list: [1], n: 1 }",
        false,
    ),
    (
        "for (title of list); __append(title)",
        "{ list: [1], title: 'x' }",
        false,
    ),
    (
        "for (title in list); __append(title)",
        "{ list: [1], title: 'x' }",
        false,
    ),
    (
        "for (const i of list) [title, { a: n = 2, ...rest }] = [i, {}]; __append(title + n)",
        "{ list: [1], title: 'x', n: 1, rest: 1 }",
        false,
    ),
    (
        "for (var title of list); __append(title)",
        "{ list: [1], title: 'x' }",
        false,
    ),
    (
        "for (const i of list) { function title() {} } __append(typeof title)",
        "{ list: [1], title: 'x' }",
        false,
    ),
    (
        "for (const i of list) delete title; __append(typeof title)",
        "{ list: [1], title: 'x' }",
        false,
    ),
    // The code's own names hide the data's.
    (
        "for (const title of list) __append(title); __append(title)",
        "{ list: [1], title: 'x' }",
        false,
    ),
    (
        "let title = 5; for (const i of list) __append(title)",
        "{ list: [1], title: 'x' }",
        false,
    ),
    (
        "__append(list.map((title) => title)); __append(title)",
        "{ list: [1], title: 'x' }",
        false,
    ),
    (
        "__append(list.map(({ a: { title = 2 } = {} }) => title)); __append(title)",
        "{ list: [1], title: 'x' }",
        false,
    ),
    (
        "__append(list.map((...title) => title.length)); __append(title)",
        "{ list: [1], title: 'x' }",
        false,
    ),
    (
        "__append(list.map(function title() { return typeof title })); __append(title)",
        "{ list: [1], title: 'x' }",
        false,
    ),
    (
        "for (const i of list) __append(typeof class title { static t = typeof title }.t); __append(title)",
        "{ list: [1], title: 'x' }",
        false,
    ),
    // An error the code catches names the text that failed.
    (
        "for (const i of list) try { title() } catch (e) { __append(e.message) }",
        "{ list: [1], title: 'x' }",
        false,
    ),
    // The data itself, and code that names nothing.
    (
        "for (const i of list) locals.later = i; __append(later)",
        "{ list: [1] }",
        false,
    ),
    (
        "for (const i of list) __append(eval('title'))",
        "{ list: [1], title: 'x' }",
        false,
    ),
    (
        "for (const i of list) arguments[0].later = i; __append(later)",
        "{ list: [1] }",
        false,
    ),
    (
        "for (const i of list) with ({ a: 1 }) __append(a + title)",
        "{ list: [1], title: 'x' }",
        false,
    ),
    (
        "for (const i of list) __append(typeof title)",
        "{ list: [1], title: 'x', [Symbol.unscopables]: { title: true } }",
        false,
    ),
];

#[test]
fn a_template_gives_the_same_without_its_with() {
    let cases: Vec<String> = CASES
        .iter()
        .map(|(code, data, _)| {
            format!(
                "[{}, () => bare({data})]",
                serde_json::to_string(code).unwrap()
            )
        })
        .collect();
    let Some(got) = run(&format!(
        r#"
const cases = [{}];
console.log(JSON.stringify(cases.map(([code, data]) => {{
  const real = new Function(PARAMS, text(code));
  const made = make([PARAMS, text(code)], real);
  const want = call(real, data());
  delete globalThis.g1; delete globalThis.g2;
  const got = made === null ? want : call(made, data());
  return [want, got, made !== null && made.without(data()) !== null];
}})));"#,
        cases.join(",\n")
    )) else {
        return;
    };
    for ((code, data, gone), got) in CASES.iter().zip(got.as_array().unwrap()) {
        assert_eq!(got[0], got[1], "{code} with {data}");
        assert_eq!(got[2], *gone, "{code} with {data}: {got}");
    }
}

/// The data may hold other names on another page, and may be nothing or no plain copy.
#[test]
fn each_call_looks_at_its_own_data() {
    let Some(got) = run(r#"
const code = "for (const i of [1, 2]) __append(typeof title === 'undefined' ? '-' : title)";
const real = new Function(PARAMS, text(code));
const made = make([PARAMS, text(code)], real);
const locals = [bare({ title: "a" }), bare({}), bare({ title: "b" }), undefined, { title: "plain" }, new Proxy(bare({ title: "p" }), {}), view];
console.log(JSON.stringify(locals.map((l) => [call(real, l), call(made, l), made.without(l) !== null])));"#)
    else {
        return;
    };
    assert_eq!(
        got,
        serde_json::json!([
            ["aa", "aa", true],
            ["--", "--", true],
            ["bb", "bb", true],
            ["--", "--", false],
            ["plainplain", "plainplain", false],
            ["pp", "pp", false],
            ["vv", "vv", true],
        ])
    );
}

/// A function of the page's own data still has that as its `this`.
#[test]
fn a_function_of_the_view_is_called_on_it() {
    let Some(got) = run(r#"
const code = "for (const i of [1]) __append([who(i), who?.(i), who`a`, (who)(i), (0, who)(i)].join())";
const real = new Function(PARAMS, text(code));
const made = make([PARAMS, text(code)], real);
console.log(JSON.stringify([call(real, view), call(made, view), made.without(view) !== null]));"#)
    else {
        return;
    };
    let want = "true,true,true,true,false";
    assert_eq!(got, serde_json::json!([want, want, true]));
}

/// Only a function of ejs's shape, and one whose code repeats something: the rest costs a parse and
/// gains nothing.
#[test]
fn other_functions_are_left_alone() {
    let Some(got) = run(r#"
const kept = (params, body) => make([params, body], new Function(params, body)) === null;
console.log(JSON.stringify([
  kept(PARAMS, text("__append(title)")),
  kept("locals", text("for (const i of list) __append(i)")),
  kept(PARAMS, "with (locals) { for (const i of list) i }"),
  kept(PARAMS, "with (locals || {}) { for (const i of list) i } with (locals || {}) { for (;;) break }"),
  kept(PARAMS, "const l = locals; with (locals || {}) { for (const i of list) i }"),
  kept(PARAMS, "return () => { with (locals || {}) { for (const i of list) i } }"),
  kept(PARAMS, "return 1"),
  kept("a", "return a"),
]));"#)
    else {
        return;
    };
    assert_eq!(got, serde_json::json!(vec![true; 8]));
}

/// Errors name the same line of the template and of the function's text.
#[test]
fn line_numbers_stay() {
    let Some(got) = run(r#"
const code = "for (const i of list) {\n __line = 7;\n at.push(new Error('x').stack.split('\\n')[1].match(/:(\\d+):\\d+\\)$/)[1]);\n nothing.here }";
const real = new Function(PARAMS, text(code));
const made = make([PARAMS, text(code)], real);
const [a, b] = [[], []];
console.log(JSON.stringify([call(real, bare({ list: [1], at: a })), call(made, bare({ list: [1], at: b })), a[0] === b[0], b.length]));"#)
    else {
        return;
    };
    let want = "threw 7: ReferenceError: nothing is not defined";
    assert_eq!(got, serde_json::json!([want, want, true, 1]));
}

/// A function of the data gets the data as its `this`, and may add a name to it. On the page's own
/// data that refuses the page; an include's copy would only read otherwise.
#[test]
fn a_copy_whose_functions_are_called_keeps_its_with() {
    let Some(got) = run(r#"
const text2 = (code) => { const real = new Function(PARAMS, text(code)); return [real, make([PARAMS, text(code)], real)]; };
const data = () => bare({ list: [1], add() { this.later = "added" } });
console.log(JSON.stringify(["add()", "add``", "add?.()"].map((c) => {
  const [real, made] = text2(`for (const i of list) { ${c}; __append(typeof later) }`);
  return [call(real, data()), call(made, data()), made.without(data()) !== null];
})));"#)
    else {
        return;
    };
    assert_eq!(
        got,
        serde_json::json!(vec![serde_json::json!(["string", "string", false]); 3])
    );
}

/// ejs makes an include's function from its text again for every page, unless the site turns its cache
/// on. Each is a function of its own, and only the first is read and compiled.
#[test]
fn a_text_made_again_is_read_and_compiled_once() {
    let Some(got) = run(r#"
let parsed = 0, compiled = 0;
const again = withLocalsCompiler(() => { parsed++; return m.exports; }, Function, () => true, () => compiled++);
const rounds = (body, data, params = PARAMS) => {
  [parsed, compiled] = [0, 0];
  const made = new Set(), gave = new Set();
  for (let i = 0; i < 50; i++) {
    const fn = again([params, body], new Function(params, body));
    made.add(fn);
    gave.add(fn === null ? null : call(fn, bare(data(i))));
  }
  return [parsed, compiled, made.size, [...gave]];
};
const loop = text("for (const i of [1, 2]) __append(typeof title === 'undefined' ? '-' : title)");
console.log(JSON.stringify([
  rounds(loop, () => ({ title: "a" })),
  // Read before, and compiled once more for data without the name.
  rounds(loop, (i) => (i % 2 ? { title: "b" } : {})),
  // The same code with another name for the data is another function.
  rounds(loop.replace("(locals ||", "(it ||"), () => ({ title: "c" }), "it, escapeFn, include, rethrow"),
  // One that keeps its `with` whatever the data.
  rounds(text("for (const i of [1]) __append(eval('title'))"), () => ({ title: "d" })),
]));"#)
    else {
        return;
    };
    assert_eq!(
        got,
        serde_json::json!([
            [1, 1, 50, ["aa"]],
            [0, 1, 50, ["--", "bb"]],
            [1, 1, 50, ["cc"]],
            [1, 0, 1, [null]],
        ])
    );
}

/// A site can make any number of functions, each from a text of its own: those aren't all kept.
#[test]
fn the_kept_texts_are_bounded() {
    let Some(got) = run(r#"
let parsed = 0;
const again = withLocalsCompiler(() => { parsed++; return m.exports; }, Function, () => true);
const one = (n) => again([PARAMS, text(`for (const i of [1]) __append(${n}) /*${"x".repeat(1 << 20)}*/`)], () => "real");
for (let n = 0; n < 40; n++) one(n);
const all = parsed;
one(39);
const last = parsed;
one(0);
console.log(JSON.stringify([all, last, parsed, call(one(0), bare({}))]));"#)
    else {
        return;
    };
    assert_eq!(got, serde_json::json!([40, 40, 41, "0"]));
}
