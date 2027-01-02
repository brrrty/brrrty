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
    // the time now, which shows at the call
    ("(u) => Date.now() + u", true),
    ("(u) => new Date().getTime() + u", true),
    ("() => new Date().getFullYear()", true),
    ("(u) => Date() + u", false),
    ("(u) => new Date + u", false),
    ("(u) => { const now = Date.now; return now() + u; }", false),
    ("(u) => [u].map(Date.now)", false),
    ("(u, a) => new Date(...a).getTime() + u", false),
    ("(u) => { String.prototype.x = 1; return u; }", false),
    ("(u) => { Math.foo = 1; return u; }", false),
    ("(u) => /a/.test(u) ? RegExp.$1 : u", false),
    ("(u) => process.env.X + u", false),
    ("(u) => require(\"fs\").readFileSync(u)", false),
    ("async (u) => u", false),
    ("(u) => eval(u)", false),
    ("(u) => u.constructor.constructor(\"return 1\")()", false),
    // a name declared in one scope and used free in another
    ("(u) => { [1].map(seen => seen); return seen + u; }", false),
    (
        "(u) => { function f() { var seen; } return seen + u; }",
        false,
    ),
    ("(u) => { { let seen = 1; } return seen + u; }", false),
    (
        "(u) => { try { } catch (seen) { } return seen + u; }",
        false,
    ),
    (
        "(u) => { const f = function seen() { return 1; }; return seen + u; }",
        false,
    ),
    (
        "(u) => { return seen + u; function g(seen) { return seen; } }",
        false,
    ),
    ("(u) => [1].map(seen => seen).concat(seen)", false),
    // string-keyed and computed access
    (
        "(u) => u['constructor']['constructor']('return 1')()",
        false,
    ),
    ("(u) => u[\"con\" + \"structor\"]", false),
    (
        "(u) => { const k = 'constructor'; const f = u[k]; return f[k]('return seen')(); }",
        false,
    ),
    ("(u) => u['length']", false),
    // names used inside their own scopes
    (
        "(u) => { let n = 0; for (let i = 0; i < u.length; i++) { n += i; } return n; }",
        true,
    ),
    (
        "(u) => { try { return u.x; } catch (e) { return e; } }",
        true,
    ),
    (
        "function (u) { function g(a) { return a + 1; } return g(u); }",
        true,
    ),
    (
        "(u) => { const f = function inner(n) { return n ? inner(n - 1) : 0; }; return f(u); }",
        true,
    ),
    ("(a) => [a[0], a[1]]", true),
    // names taken out of an argument or a value by a pattern
    ("({ a }) => a", true),
    ("(u, { by, to: { x } }) => u + by + x", true),
    (
        "function (u, [a, , ...rest]) { return a + rest.length; }",
        true,
    ),
    (
        "(o) => Object.entries(o).map(([k, v]) => `${k}:${v}`).join(' ')",
        true,
    ),
    (
        "(d) => { const m = new Date(d).toDateString().match(/^(?<w>\\w+) (?<mo>\\w+)/); if (m) { const { mo, w: day } = m.groups; return `${mo}${day}`; } return d; }",
        true,
    ),
    (
        "(o) => { let s = ''; for (const [k, v] of Object.entries(o)) { s += k + v; } return s; }",
        true,
    ),
    ("({ a }) => { a = a || 1; return a; }", true),
    // a pattern that runs or reaches something else, or isn't followed
    ("({ a = seen }) => a", false),
    ("({ a = 1 }) => a", false),
    ("({ [seen]: a }) => a", false),
    ("({ 'constructor': c }) => c", false),
    ("({ constructor: c }) => c('return seen')()", false),
    ("({ a: { constructor: c } }) => c", false),
    ("(u) => { const { constructor: c } = u; return c; }", false),
    ("(u) => { const { now } = Date; return now() + u; }", false),
    (
        "(u) => { const { random } = Math; return random() + u; }",
        false,
    ),
    ("(u) => { const { $1 } = RegExp; return $1 + u; }", false),
    (
        "(u) => { const { format } = new Intl.DateTimeFormat('en'); return format() + u; }",
        false,
    ),
    ("({ a }) => { a.b = 1; return a; }", false),
    ("({ a }) => a + b", false),
    ("(u) => { { const { seen } = u; } return seen; }", false),
    ("(u) => { const { a } = u, b = seen; return a + b; }", false),
    ("(u) => { const { a } = u, b = 2; return a + b; }", true),
    ("(u) => { ({ a: seen } = u); return u; }", false),
    ("(u, v = outer) => u", false),
    // a default value that is a literal runs nothing (#1252)
    (
        r#"(p, label = "", size = 24) => `${p}${label}${size}`"#,
        true,
    ),
    (
        "function (u, a = -1.5, b = true, c = false, d = null, e = 'x', f = ``) { return [u, a, b, c, d, e, f]; }",
        true,
    ),
    ("(u) => u.map((x, sep = \", \") => x + sep)", true),
    ("(p, n = seen) => p", false),
    ("(p, n = count++) => p", false),
    ("(p, n = Date.now()) => p", false),
    ("(p, n = -seen) => p", false),
    ("(p, n = 1 + seen) => p", false),
    ("(p, n = null ?? seen) => p", false),
    (r#"(p, n = "" + seen) => p"#, false),
    ("(p, n = `${seen}`) => p", false),
    ("(p, n = true.constructor) => p", false),
    (r#"(p, n = "constructor") => p"#, false),
    ("(p, n = undefined) => p", false),
    ("(u) => u.map((x, n = seen) => x)", false),
    ("class A {}", false),
    ("function* (u) { yield u; }", false),
    ("(u) => { const { a } = outer; return a; }", false),
    // its own name is the same object in every call: it may only be called (#988)
    (
        "function count(v) { count.n = (count.n || 0) + 1; return v + count.n; }",
        false,
    ),
    (
        "function count(v) { const s = count; s.n++; return v + s.n; }",
        false,
    ),
    ("function count(v) { return v + count.n; }", false),
    (
        "function count(v) { return [count].map((c) => c.n)[0] + v; }",
        false,
    ),
    ("function count(v) { count = v; return v; }", false),
    ("function count(v) { return new count(v); }", false),
    (
        "function fact(n) { return n < 2 ? 1 : n * fact(n - 1); }",
        true,
    ),
    // so is a built-in: called, an allowed member called or a constant read, nothing else (#988)
    (
        "(v) => { Math.floor.n = (Math.floor.n || 0) + 1; return v + Math.floor.n; }",
        false,
    ),
    ("(v) => { Math.floor.n++; return v; }", false),
    ("(v) => { ++Math.floor.n; return v; }", false),
    ("(v) => { JSON.parse.n++; return v; }", false),
    ("(v) => { [Math.floor.n] = [v]; return v; }", false),
    (
        "(v) => { const m = Math; m.n = (m.n || 0) + 1; return v + m.n; }",
        false,
    ),
    ("(v) => { const s = String; s.n++; return v + s.n; }", false),
    (
        "(v) => { const f = Math.floor; f.n++; return v + f.n; }",
        false,
    ),
    (
        "(v) => { const o = { String }; o.String.n++; return v; }",
        false,
    ),
    ("(v) => v + String.n", false),
    ("(v) => v + Math.floor.n", false),
    ("(v) => ((s) => s.n)(String) + v", false),
    (
        "(v) => { const o = []; o.map = (f) => f.n; return o.map(String) + v; }",
        false,
    ),
    ("(v) => Math.floor(v) + Math.PI", true),
    ("(v) => v.split(\",\").map(Number).filter(Boolean)", true),
    ("(v) => [...new Set(v)].map(String).join()", true),
    (
        "(v) => new RegExp(v, \"g\").test(\"a\") ? NaN : undefined",
        true,
    ),
    // a built-in reached through a value is shared too: only an object made here is written to
    (
        "(v) => { v.trim.n = (v.trim.n || 0) + 1; return v + v.trim.n; }",
        false,
    ),
    ("(v) => { const t = v.trim; t.n++; return v + t.n; }", false),
    ("(v) => { [].map.n++; return v; }", false),
    ("(v) => { ++v.trim.n; return v; }", false),
    ("(v) => { [v.trim.n] = [1]; return v; }", false),
    ("(v) => { for (v.trim.n of [1]) { } return v; }", false),
    ("(v) => { const a = [v.trim][0]; a.n++; return v; }", false),
    ("(v) => { let a = []; a = v.trim; a.n++; return v; }", false),
    (
        "(v) => { const a = []; [v.trim].forEach((a) => { a.n++; }); return v; }",
        false,
    ),
    (
        "(v) => { const o = {}; for (const k of v) { o[k] = 1; o.last = k; } return o; }",
        true,
    ),
    // a division is not a regex that hides a name, nor the other way round (#988)
    ("(v) => { let i = 1; return i++ / g / 1; }", false),
    ("(c) => c.of / g / 1", false),
    ("(c) => c.return / g / 1", false),
    (
        "(v) => { if (v) /'/.test(v), g++, \"'\"; return v; }",
        false,
    ),
    (
        "(v) => { if (v) { } /'/.test(v), g++, \"'\"; return v; }",
        false,
    ),
    ("(v) => (v + 1) / 2 / v.length", true),
    // other text that could hide an outer name
    ("(v) => v + of", false),
    ("(v) => { // note\r g++; return v; }", false),
    ("(v) => { // note\u{2028} g++; return v; }", false),
    ("(v) => 1..constructor.n + v", false),
    ("(v) => `${ (() => { return 1 } )() + g }` + v", false),
    ("(v) => { const z = `${1, g = 2}`; return v + z; }", false),
    ("(v) => `a${ v ? `${v}b` : { v }.v }c`", true),
    // a local reaches no further than its scope
    ("(v) => v ? g => g : g", false),
    ("(v) => { const f = g => g + 1\n return g }", false),
    ("(v) => { let a = 1\n f(v), g = 2; return a }", false),
    (
        "(v) => { for (const g of v) if (g) { v.at(g); } return g + 1; }",
        false,
    ),
    ("(v) => { let a = 1,\n b = 2\n return a + b + v }", true),
    (
        "(v) => { const f = (x) => x\n .trim()\n .toUpperCase()\n return f(v) }",
        true,
    ),
    // dates: built from a value, never from the clock (#533)
    (NICE_DATE, true),
    ("(v) => new Date(v).getTime()", true),
    (
        "(v) => (v instanceof Date ? v : new Date(v)).toISOString()",
        true,
    ),
    ("(v) => Date.UTC(v, 0) + Date.parse(\"2024-01-02\")", true),
    (
        "(v) => new Intl.DateTimeFormat(\"en\", { month: \"long\" }).format(new Date(v))",
        true,
    ),
    ("(v) => new Date() - v", true),
    ("(v) => new Date - v", false),
    ("(v) => new Date(...v).getTime()", false),
    ("(v) => Date(v)", false),
    ("(v) => [v].map(Date)[0]", false),
    ("(v) => { const D = Date; return new D() - v; }", false),
    ("(v) => { Date.n = v; return v; }", false),
    ("(v) => v instanceof Date.n", false),
    ("(v) => new Intl.DateTimeFormat(\"en\").format()", false),
    // `v` may be `undefined`, for which `format` reads the clock
    ("(v) => new Intl.DateTimeFormat(\"en\").format(v)", false),
    (
        "(v) => [v].map(new Intl.DateTimeFormat(\"en\").format)[0]",
        false,
    ),
    (
        "(v) => { const f = new Intl.DateTimeFormat(\"en\")[v]; return f(); }",
        false,
    ),
    (
        "(v) => { let d = new Date(v); d = undefined; return new Intl.DateTimeFormat(\"en\").format(d); }",
        false,
    ),
    (
        "(v) => { const s = g(); var d = new Date(v); function g() { return new Intl.DateTimeFormat(\"en\").format(d); } return s; }",
        false,
    ),
    (
        "(v) => { const Date = Object; const d = new Date(v); return new Intl.DateTimeFormat(\"en\").formatToParts(d); }",
        false,
    ),
    // a name that holds a date outside may be another one here, `undefined` until it is given a value
    (
        "(v) => { const d = new Date(v); function h() { const s = new Intl.DateTimeFormat(\"en\").format(d); var d; return s; } return h(); }",
        false,
    ),
    (
        "(v) => { const d = new Date(v); function h() { if (v) { var d; } return new Intl.DateTimeFormat(\"en\").format(d); } return h(); }",
        false,
    ),
    (
        "(v) => { const d = new Date(v); function h() { const s = new Intl.DateTimeFormat(\"en\").format(d); var a = 1, d\n return s; } return h(); }",
        false,
    ),
    (
        "(v) => { const d = new Date(v); { let a = 1, d\n return new Intl.DateTimeFormat(\"en\").format(d); } }",
        false,
    ),
    (
        "(v) => { const d = new Date(v); { let a = 1, { d } = {}; return new Intl.DateTimeFormat(\"en\").format(d); } }",
        false,
    ),
    (
        "(v) => { const d = new Date(v); function h() { const s = new Intl.DateTimeFormat(\"en\").format(d); { function d() {} } return s; } return h(); }",
        false,
    ),
    // the same for an object made here: the one written to is the argument
    (
        "(v) => { const o = {}; function h() { for (const n of [1, 2]) { if (n > 1) { o.x = n; } var o = v; } } h(); return o.x; }",
        false,
    ),
    (
        "(v) => { const d = new Date(v); var a = 1, b = 2; return a + b + new Intl.DateTimeFormat(\"en\").format(d); }",
        true,
    ),
    ("(v) => { var o = {}; o.x = v; return o.x; }", true),
    ("(v) => { Intl.n = v; return v; }", false),
    // a key of an object reads nothing, but `case` takes a list of values
    ("(v) => { const o = { a: v, b: 1 }; return o.a; }", true),
    (
        "(v) => { switch (v) { case 0, seen: return 1; default: return 2; } }",
        false,
    ),
    ("(v) => ({ map: (f) => f.n }).map(String) + v", false),
    // a member read by a pattern's key counts as one read after a dot
    (
        "() => [new Intl.DateTimeFormat(\"en\")].map(({ format }) => format())",
        false,
    ),
    (
        "(u) => u + [new Intl.DateTimeFormat(\"en\", { second: \"numeric\" })].map(({ format: now }) => now())",
        false,
    ),
    (
        "(u) => u + [[new Intl.DateTimeFormat(\"en\")]].map(function ([{ formatToParts: now }]) { return now()[0].value; })",
        false,
    ),
    (
        "(v) => { const { lang } = v; return new Intl.DateTimeFormat(lang).format(new Date(v)); }",
        true,
    ),
    // a built-in method that writes, run on an object of another's
    ("(v) => { [].push.call(v.trim, 1); return v; }", false),
    ("(v) => { [].push.apply(v.trim, [1]); return v; }", false),
    (
        "(v) => { const add = [].push.bind(v.trim); add(1); return v; }",
        false,
    ),
    ("(v) => { [1].map([].push, v.trim); return v; }", false),
    ("(v) => { [1].forEach([].push, v.trim); return v; }", false),
    (
        "(v) => { Array.from([1], [].push, v.trim); return v; }",
        false,
    ),
    (
        "(v) => { const add = [].push; [1].map(add, v.trim); return v; }",
        false,
    ),
    (
        "(v) => { const { push: add } = []; [1].map(add, v.trim); return v; }",
        false,
    ),
    (
        "(v) => { const l = [3, 1]; l.push(2); l?.sort(); return l.reverse?.().join() + v; }",
        true,
    ),
];

/// The date filter of brrrty#533's shape: dates built from its argument, and formatted.
const NICE_DATE: &str = r#"function (when) {
    let text;
    text = new Date(when).toLocaleString("en-US", { timeZone: "Asia/Tokyo" });
    const iso = new Date(when).toISOString();
    const style = {
        year: "numeric",
        month: "short"
    };
    const day = new Date(iso);
    text = new Intl.DateTimeFormat("en-GB", style).format(day);
    return text;
}"#;

/// What `worker/pure.mjs`, then `script`, prints as JSON.
fn run(script: &str) -> Option<serde_json::Value> {
    let Ok(_) = Command::new("node").arg("--version").output() else {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node");
        return None;
    };
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("run.mjs");
    let source = include_str!("../src/worker/pure.mjs");
    std::fs::write(&file, format!("{source}\n{script}\n")).unwrap();
    let o = Command::new("node").arg(&file).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    Some(serde_json::from_slice(&o.stdout).unwrap())
}

/// A function given a `Date` can change it, or run what the site put on `Date.prototype`.
#[test]
fn only_a_function_that_leaves_a_date_alone_may_be_given_one() {
    let Some(got) = run(r#"
const ask = (f) => isPureFunction(f) && takesDates(f);
console.log(JSON.stringify([
  ask((d) => d.toISOString().slice(0, 10)),
  ask((d) => new Date(d).getFullYear()),
  ask((d) => d.setDate(1)),
  ask((d) => { const f = d.setDate; return f.call(d, 1); }),
  ask((d, k) => { const f = d[k]; return f.call(d, 1); }),
  ask((d, k) => { const f = d[k]; return f(1); }),
  ask((d) => { const { setFullYear: s } = d; [2000].map(s, d); return 1; }),
  ask(({ setFullYear: s }) => s),
  ask((d) => [d].map(({ setDate }) => [1].map(setDate, d))),
  ask((d) => { const { call: c } = d.getTime; return c; }),
  ask((d) => { const { length } = d.toISOString(); return length; }),
]));"#)
    else {
        return;
    };
    assert_eq!(
        got,
        serde_json::json!([
            true, true, false, false, false, false, false, false, false, false, true
        ])
    );
}

/// `list.sort()` is nothing to a text, and a change to a list: a function given one as it is may
/// not have it, in any form.
#[test]
fn only_a_function_that_reads_may_be_given_a_list_as_it_is() {
    let cases = [
        (
            "(s) => ({ x: s.x ? { text: s.x, href: encodeURIComponent(s.x) } : null })",
            true,
        ),
        ("(l) => l.map((x) => x.n).join()", true),
        ("(l) => [...l].sort()", true),
        ("(l) => l.slice().reverse()", true),
        ("(l) => l.filter((x) => x.n > 1).length", true),
        ("(l) => l.sort()", false),
        ("(l) => l.reverse()", false),
        ("(v) => v.list.shift()", false),
        (
            "(v) => { const l = v.list; l.push(1); return l.length; }",
            false,
        ),
        (
            "(v) => { const { list } = v; return list.sort()[0]; }",
            false,
        ),
        (
            "(l) => { const { sort: s } = l; return [1].map(s, l); }",
            false,
        ),
        ("(l) => { const s = l.sort; return [1].map(s, l); }", false),
        ("(l) => l.map((x) => x.tags.reverse())", false),
        ("(l, k) => l[k]", false),
        ("(l) => { const f = l.sort; return f.call(l); }", false),
        ("(l) => { l.length = 0; return l; }", false),
        (
            "(v) => { const o = { l: v.list }; o.l.length = 0; return o; }",
            false,
        ),
    ];
    let list: Vec<&str> = cases.iter().map(|(f, _)| *f).collect();
    let Some(got) = run(&format!(
        "console.log(JSON.stringify([{}].map((f) => readsArgumentsOnly(f))));",
        list.join(",\n")
    )) else {
        return;
    };
    for ((f, want), got) in cases.iter().zip(got.as_array().unwrap()) {
        assert_eq!(got, want, "{f}");
    }
}

#[test]
fn a_function_of_dates_is_not_pure_once_the_site_changes_dates() {
    for change in [
        "Date.prototype.getTime = function () { return ++n; };",
        "Object.defineProperty(Date.prototype, Symbol.toPrimitive, { value: () => ++n });",
        "globalThis.Date = class extends Date {};",
        "Intl.DateTimeFormat = function () { n++; };",
        "Object.defineProperty(Intl.DateTimeFormat.prototype, \"format\", { value: () => ++n });",
        "process.env.TZ = \"Asia/Tokyo\";",
    ] {
        let Some(got) = run(&format!(
            "let n = 0;\n{change}\nconsole.log(JSON.stringify(isPureFunction((v) => new Date(v).getTime() + new Intl.DateTimeFormat(\"en\").format(new Date(v)))));"
        )) else {
            return;
        };
        assert_eq!(got, serde_json::json!(false), "{change}");
    }
}

/// Such a function is marked, as what one call gives isn't what the next does.
#[test]
fn a_function_that_tells_the_time_is_known_to() {
    let Some(got) = run(r#"
const ask = (f) => [isPureFunction(f), mayReadClock.has(f)];
console.log(JSON.stringify([
  ask((d) => new Date(d).getFullYear()),
  ask(() => new Date().getFullYear()),
  ask((d) => Date.now() - Date.parse(d)),
]));
"#)
    else {
        return;
    };
    assert_eq!(
        got,
        serde_json::json!([[true, false], [true, true], [true, true]])
    );
    let Some(got) = run(
        "Date.now = () => ++n;\nlet n = 0;\nconsole.log(JSON.stringify(isPureFunction(() => Date.now())));",
    ) else {
        return;
    };
    assert_eq!(got, serde_json::json!(false));
}

/// A method the site added to a built-in prototype, or a built-in it replaced, is the site's own
/// code: the text of the function calling it proves nothing about it.
#[test]
fn a_function_that_calls_a_patched_built_in_is_not_pure() {
    let Ok(_) = Command::new("node").arg("--version").output() else {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let script = format!(
        "{}\nlet n = 0;\nString.prototype.stamp = function () {{ return this + ++n; }};\nMath.round = (v) => v + ++n;\nconsole.log(JSON.stringify([isPureFunction((v) => v.stamp()), isPureFunction((v) => Math.round(v)), isPureFunction((v) => Math.floor(v.trim()))]));\n",
        include_str!("../src/worker/pure.mjs"),
    );
    let file = dir.path().join("run.mjs");
    std::fs::write(&file, script).unwrap();
    let o = Command::new("node").arg(&file).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(
        String::from_utf8_lossy(&o.stdout).trim(),
        "[false,false,true]"
    );
}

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
        "{}\nconst cases = [{}];\nconst out = cases.map((s) => isPureFunction(new Function(\"return (\" + s + \")\")(), true));\nconsole.log(JSON.stringify(out));\n",
        include_str!("../src/worker/pure.mjs"),
        cases.join(",")
    );
    let file = dir.path().join("run.mjs");
    std::fs::write(&file, script).unwrap();
    let o = Command::new("node").arg(&file).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let got: Vec<bool> = serde_json::from_slice(&o.stdout).unwrap();
    let wrong: Vec<String> = CASES
        .iter()
        .zip(got)
        .filter(|((_, want), got)| got != want)
        .map(|((src, _), got)| format!("pure = {got}: {src}"))
        .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Collection callbacks, and whether their text proves that they only return a list.
const COLLECTION_CASES: &[(&str, bool)] = &[
    ("(api) => api.getAll()", true),
    ("api => { return api.getSortedByDate(); }", true),
    (
        "function (api) { return api.getAll().filter(function (p) { return p.data.draft !== true; }); }",
        true,
    ),
    (
        "(api) =>\n  api.getAll().filter((item) => item.url && item.url !== false)",
        true,
    ),
    (
        "(api) => api.getAll().filter((p) => (p.data?.kind === 'a' ? !p.data.draft : typeof p.date === \"object\"),).slice(0, 5).reverse()",
        true,
    ),
    // code of the site's that a page's data reaches: a method, a getter, a conversion to text
    (
        "(api) => api.getAll().filter((p) => p.data.g.keep(p.url))",
        false,
    ),
    (
        "(api) => api.getAll().filter((p) => p.data.keep(p.url))",
        false,
    ),
    (
        "(api) => api.getAll().filter((p) => p.data.g.filter(p.url))",
        false,
    ),
    ("(api) => api.getAll().filter((p) => p.data.g.seen)", false),
    (
        "(api) => api.getAll().filter((p) => p.data.text != 'x')",
        false,
    ),
    (
        "(api) => api.getAll().filter((p) => p.data.text < 'x')",
        false,
    ),
    (
        "(api) => api.getAll().filter((p) => p.data.text in {})",
        false,
    ),
    (
        "(api) => api.getAll().filter((p) => `${p.data.text}`)",
        false,
    ),
    ("(api) => api.getAll().filter((p) => p.data[p.url])", false),
    (
        "(api) => api.getAll().filter((p) => p.templateContent)",
        false,
    ),
    // writes, names from outside, and other forms
    ("(api) => api.getAll().filter((p) => (p.data.a = 1))", false),
    // names from outside are read, and never handed a page
    (
        "(api) => api.getAll().filter((p) => p.data.kind === settings.menu.key)",
        true,
    ),
    ("(api) => api.getAll().filter((p) => kept)", true),
    ("(api) => api.getAll().filter((p) => kept(p))", false),
    (
        "(api) => api.getAll().filter((p) => kept.has(p.url))",
        false,
    ),
    ("(api) => api.getAll().filter((p) => kept[p.url])", false),
    ("(api) => api.getAll().filter((p) => this.kept)", false),
    // a text's own methods, on what is a text for certain
    (
        "(api) => api.getAll().filter((p) => { const url = p.url || ''; const out = p.data.draft === true || url.startsWith('/x'); return url.endsWith(\"/\") && !out; })",
        true,
    ),
    (
        "(api) => api.getAll().filter((p) => p.inputPath.includes('/a/'))",
        true,
    ),
    (
        "(api) => api.getAll().filter((p) => p.url.includes(p.data.text))",
        false,
    ),
    (
        "(api) => api.getAll().filter((p) => { const t = p.data.text; return t.includes('a'); })",
        false,
    ),
    (
        "(api) => api.getAll().filter((p) => (p.data.text || '').includes('a'))",
        false,
    ),
    (
        "(api) => api.getAll().filter((p) => p.date.includes('a'))",
        false,
    ),
    (
        "(api) => api.getAll().filter((p) => p.url.concat('a'))",
        false,
    ),
    (
        "(api) => api.getAll().filter((p) => p.url.includes('a').valueOf())",
        false,
    ),
    (
        "(api) => api.getAll().filter((p) => { const t = kept(p); return t; })",
        false,
    ),
    (
        "(api) => api.getAll().filter((p) => { const undefined = p.data.text; return undefined.includes('a'); })",
        false,
    ),
    (
        "(api) => api.getAll().filter((p) => { let t = p.url; return t; })",
        false,
    ),
    ("(api) => api.getAll().filter(kept)", false),
    ("(api) => kept.getAll()", false),
    ("(api) => (kept = api.getAll())", false),
    ("(api) => { kept = api; return api.getAll(); }", false),
    ("(api) => api.getAll().filter((p) => api)", false),
    ("(api) => api.getAll().filter((p) => p)", false),
    ("(api) => { return api.getAll(), kept; }", false),
    ("(api) => api.getAll().sort((a, b) => 1)", false),
    ("(api) => api.getAll().slice(kept)", false),
    ("(api) => api.getAll().push(1)", false),
    ("(api = kept()) => api.getAll()", false),
    ("async (api) => api.getAll()", false),
    ("function* (api) { return api.getAll(); }", false),
    ("((api) => api.getAll()).bind(null)", false),
];

#[test]
fn a_collection_callback_only_lists_when_its_text_proves_it() {
    let Ok(_) = Command::new("node").arg("--version").output() else {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let cases: Vec<&str> = COLLECTION_CASES.iter().map(|(src, _)| *src).collect();
    let script = format!(
        "{}\nconst out = {}.map((s) => onlyListsPages((0, eval)(\"(\" + s + \")\")));\nout.push(onlyListsPages((api) => api.getAll().filter((p) => p.data.nav.in), (paths) => paths.join() === \"nav,in\"));\nString.prototype.includes = function () {{ return true; }};\nout.push(onlyListsPages((api) => api.getAll().filter((p) => p.url.includes(\"a\"))));\nArray.prototype.filter = function () {{ return this; }};\nout.push(onlyListsPages((api) => api.getAll().filter((p) => p.url)));\nconsole.log(JSON.stringify(out));\n",
        include_str!("../src/worker/pure.mjs"),
        serde_json::to_string(&cases).unwrap()
    );
    let file = dir.path().join("run.mjs");
    std::fs::write(&file, script).unwrap();
    let o = Command::new("node").arg(&file).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let got: Vec<serde_json::Value> = serde_json::from_slice(&o.stdout).unwrap();
    // A `slice` keeps other pages in another order; without one they are all there in any.
    for ((src, want), got) in COLLECTION_CASES.iter().zip(&got) {
        let kept = if src.contains(".slice(") {
            "some"
        } else {
            "all"
        };
        assert_eq!(*got == kept, *want, "{src}: {got}");
    }
    let mut got: Vec<bool> = got.iter().map(|g| *g != false).collect();
    // A `filter` the site put in the built-in's place is its own code.
    assert_eq!(got.pop(), Some(false), "a patched `filter`");
    assert_eq!(got.pop(), Some(false), "a patched `includes`");
    // A deeper read of a page's data is asked about.
    assert_eq!(got.pop(), Some(true), "data known to be plain");
    let wrong: Vec<String> = COLLECTION_CASES
        .iter()
        .zip(got)
        .filter(|((_, want), got)| got != want)
        .map(|((src, _), got)| format!("only lists = {got}: {src}"))
        .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Collection callbacks, and whether they may write onto the pages they are given.
const WRITE_CASES: &[(&str, bool)] = &[
    ("(api) => api.getAll()", false),
    (
        "(api) => api.getFilteredByTag('post').filter((p) => !p.data.draft).sort((a, b) => b.date - a.date).slice(0, 5)",
        false,
    ),
    (
        "function (api) { const out = [...api.getFilteredByGlob(['a/*.md', `b/*.md`])].reverse(); return out; }",
        false,
    ),
    (
        "(api) => { let n = 0; for (const p of api.getAll()) { if (p.data.a) n += 1; n++; } return [n]; }",
        false,
    ),
    (
        "(api) => { const { a, b } = api.getAll()[0].data; return [a, b]; }",
        false,
    ),
    // assignments
    ("(api) => { api.getAll()[0].k = 1; }", true),
    ("(api) => { api.getAll()[0].data['k'] ??= 1; }", true),
    ("(api) => { for (const p of api.getAll()) p.n++; }", true),
    ("(api) => { const p = api.getAll()[0]; ++p.n; }", true),
    (
        "(api) => { let a = 1, p = api.getAll()[0]; a\n++p.n; }",
        true,
    ),
    ("(api) => { const p = api.getAll()[0]; [p.k] = [1]; }", true),
    (
        "(api) => { const p = api.getAll()[0]; ({ a: p.k } = p); }",
        true,
    ),
    (
        "(api) => { const p = api.getAll()[0]; for (p.k of [1]); }",
        true,
    ),
    ("(api) => { delete api.getAll()[0].k; }", true),
    // a page's own list, changed where it is
    ("(api) => api.getAll().map((p) => p.data.list.sort())", true),
    (
        "(api) => api.getAll().map((p) => (p.data.list).sort())",
        true,
    ),
    (
        "(api) => api.getAll().map((p) => p.data['list'].reverse())",
        true,
    ),
    (
        "(api) => api.getAll().map((p) => p.data.list.push(1))",
        true,
    ),
    (
        "(api) => api.getAll().find((p) => p.data.list).data.list.reverse()",
        true,
    ),
    // the site's own code gets the pages
    ("(api) => posts(api)", true),
    ("(api) => api.getAll().map(mark)", true),
    ("(api) => api.getAll().forEach(site.mark)", true),
    ("(api) => api.getAll().map((mark))", true),
    ("(api) => api.getAll().map((p) => site.mark(p))", true),
    ("(api) => api.getAll().map((p) => mark?.(p))", true),
    ("(api) => api.getAll().map((p) => (0, mark)(p))", true),
    ("(api) => api.getAll().map((p) => mark`${p}`)", true),
    ("(api) => api.getAll().map((p) => new Mark(p))", true),
    ("(api) => Object.assign(api.getAll()[0], { k: 1 })", true),
    ("((api) => api.getAll()).bind(null)", true),
];

#[test]
fn a_collection_callback_may_write_unless_its_text_shows_it_cannot() {
    let Ok(_) = Command::new("node").arg("--version").output() else {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let cases: Vec<&str> = WRITE_CASES.iter().map(|(src, _)| *src).collect();
    let script = format!(
        "{}\nconst out = {}.map((s) => mayWriteOntoPages((0, eval)(\"(\" + s + \")\")));\nArray.prototype.filter = function () {{ return this; }};\nout.push(mayWriteOntoPages((api) => api.getAll().filter((p) => p.url)));\nconsole.log(JSON.stringify(out));\n",
        include_str!("../src/worker/pure.mjs"),
        serde_json::to_string(&cases).unwrap()
    );
    let file = dir.path().join("run.mjs");
    std::fs::write(&file, script).unwrap();
    let o = Command::new("node").arg(&file).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let mut got: Vec<bool> = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(got.pop(), Some(true), "a patched `filter`");
    let wrong: Vec<String> = WRITE_CASES
        .iter()
        .zip(got)
        .filter(|((_, want), got)| got != want)
        .map(|((src, _), got)| format!("may write = {got}: {src}"))
        .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Collection callbacks, and whether their text proves that they keep nothing of what they are given.
const KEEP_CASES: &[(&str, bool)] = &[
    ("(api) => api.getAll()", true),
    (
        "(api) => [...new Set(api.getAll().map((p) => p.data.topic).filter(Boolean))].sort()",
        true,
    ),
    (
        "function (api) { return api.getAll().filter((p) => p.data.title).sort((a, b) => a.url.localeCompare(b.url)); }",
        true,
    ),
    (
        "(api) => { const n = new Map(); api.getAll().forEach((p) => { if (p.data.tags) { p.data.tags.filter((t) => !['a', 'b'].includes(t)).forEach((t) => { const had = n.get(t) ?? 0; n.set(t, had + 1); }); } }); return Array.from(n).sort(([a, i], [b, j]) => { if (j !== i) { return j - i; } return a.localeCompare(b); }).map(([t]) => t); }",
        true,
    ),
    (
        "(api) => { const s = new Set(); for (const p of api.getAll()) s.add(p.data.topic); return [...s].sort(); }",
        true,
    ),
    // in a name from outside, by writing, by a method, by a function
    ("(api) => { kept = api.getAll(); return kept; }", false),
    ("(api) => { kept.push(...api.getAll()); return []; }", false),
    (
        "(api) => { api.getAll().forEach((p) => kept.set(p.url, p)); return []; }",
        false,
    ),
    (
        "(api) => { api.getAll().forEach((p) => { kept[p.url] = p; }); return []; }",
        false,
    ),
    ("(api) => note(api.getAll())", false),
    ("(api) => api.getAll().map(note)", false),
    // what it reads from outside may be what another callback kept
    ("(api) => api.getAll().filter((p) => p.url !== kept)", false),
    // where all code finds it
    (
        "(api) => { globalThis.kept = api.getAll().length; return []; }",
        false,
    ),
    (
        "(api) => { Array.kept = api.getAll().length; return []; }",
        false,
    ),
    (
        "(api) => { [].constructor.kept = api.getAll().length; return []; }",
        false,
    ),
    (
        "(api) => { process.env.KEPT = api.getAll().length; return []; }",
        false,
    ),
    (
        "function kept(api) { kept.n = api.getAll().length; return []; }",
        false,
    ),
    (
        "function (api) { this.n = api.getAll().length; return []; }",
        false,
    ),
    // on the pages, or in what they hold
    (
        "(api) => { const l = api.getAll(); l.forEach((p) => { p.data.n = l.length; }); return l; }",
        false,
    ),
    (
        "(api) => { const l = api.getAll(); l[0].data.list.push(l.length); return l; }",
        false,
    ),
    (
        "(api) => { const l = api.getAll(); l.forEach((p) => p.data.set.add(l.length)); return l; }",
        false,
    ),
    (
        "(api) => { const l = api.getAll(); l.forEach(({ data }) => { data.n = l.length; }); return l; }",
        false,
    ),
    (
        "(api) => { const l = api.getAll(); l.forEach((p) => p.date.setTime(l.length)); return l; }",
        false,
    ),
    (
        "(api) => api.getAll().map((p) => p.data.tags.sort())",
        false,
    ),
    // a name that is one made here only in another scope, or gets another value
    (
        "(api) => { { const s = new Set(); s.add(1); } s.add(api.getAll().length); return []; }",
        false,
    ),
    (
        "(api) => { let s = new Set(); s = api.getAll()[0].data.set; s.add(1); return []; }",
        false,
    ),
    // the site's code, or one that isn't the same each time
    ("(api) => api.getAll().filter((p) => p.data.code())", false),
    ("(api) => api.getAll().map((p) => new Date())", false),
    (
        "(api) => api.getAll().filter(() => Math.random() > 0.5)",
        false,
    ),
    ("async (api) => api.getAll()", false),
    ("((api) => api.getAll()).bind(null)", false),
];

/// Brrrty calls such a callback with other pages than 11ty does, so it must leave nothing (#1673).
#[test]
fn a_collection_callback_keeps_nothing_only_when_its_text_proves_it() {
    let Ok(_) = Command::new("node").arg("--version").output() else {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let cases: Vec<&str> = KEEP_CASES.iter().map(|(src, _)| *src).collect();
    // As main.mjs has them of encode.mjs. Then with a function in the data under a name it uses, one
    // under another, and code whose name isn't known.
    let script = format!(
        "const getterKeys = new Set();\nconst codeKeys = new Set();\nlet looseCode = false;\n{}\nlet kept;\nconst note = () => 1;\nconst out = {}.map((s) => keepsNothing((0, eval)(\"(\" + s + \")\")));\nconst f = (api) => api.getAll().filter((p) => p.data.topic);\ncodeKeys.add('other');\nout.push(keepsNothing(f));\ncodeKeys.add('topic');\nout.push(keepsNothing(f));\ncodeKeys.clear();\nlooseCode = true;\nout.push(keepsNothing(f));\nlooseCode = false;\nMap.prototype.set = function () {{}};\nout.push(keepsNothing(f));\nconsole.log(JSON.stringify(out));\n",
        include_str!("../src/worker/pure.mjs"),
        serde_json::to_string(&cases).unwrap()
    );
    let file = dir.path().join("run.mjs");
    std::fs::write(&file, script).unwrap();
    let o = Command::new("node").arg(&file).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let mut got: Vec<bool> = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(got.split_off(KEEP_CASES.len()), [true, false, false, false]);
    let wrong: Vec<String> = KEEP_CASES
        .iter()
        .zip(got)
        .filter(|((_, want), got)| got != want)
        .map(|((src, _), got)| format!("keeps nothing = {got}: {src}"))
        .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Functions, and what their text shows they read of `this`.
const THIS_CASES: &[(&str, &str)] = &[
    ("(list) => list.length", "[]"),
    (
        "function (list, l) { const lang = l || this.page.lang; return list.filter((p) => p.data.lang === lang); }",
        "[\"lang\"]",
    ),
    (
        "function (a) { return this.page.url.length + this.page.lang + this.page.url; }",
        "[\"url\",\"lang\"]",
    ),
    ("function () { return this.ctx.title; }", "null"),
    ("function () { return this.page; }", "null"),
    ("function () { return this.page[0]; }", "null"),
    ("function () { return this.page.read(); }", "null"),
    ("function () { return this.page.read (); }", "null"),
    (
        "function () { return this.page.lang + Object.keys(this); }",
        "null",
    ),
    ("function () { return this /**/ .page.lang; }", "null"),
    ("function () { return eval('th' + 'is.page.url'); }", "null"),
    ("(function () { return 1; }).bind({})", "null"),
    ("Math.max", "null"),
];

#[test]
fn what_a_function_reads_of_this_is_known_from_its_text() {
    let Ok(_) = Command::new("node").arg("--version").output() else {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let cases: Vec<&str> = THIS_CASES.iter().map(|(src, _)| *src).collect();
    let script = format!(
        "{}\nconst out = {}.map((s) => JSON.stringify(readsOfThis((0, eval)(\"(\" + s + \")\"))));\nconsole.log(JSON.stringify(out));\n",
        include_str!("../src/worker/pure.mjs"),
        serde_json::to_string(&cases).unwrap()
    );
    let file = dir.path().join("run.mjs");
    std::fs::write(&file, script).unwrap();
    let o = Command::new("node").arg(&file).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let got: Vec<String> = serde_json::from_slice(&o.stdout).unwrap();
    for ((src, want), got) in THIS_CASES.iter().zip(got) {
        assert_eq!(got, *want, "{src}");
    }
}

/// The names a function reads as `this.ctx.name`, or `null` when it may read others.
const CTX_CASES: &[(&str, &str)] = &[
    ("(x) => x", "[]"),
    (
        "function (k) { return k + this.ctx.lang + this.ctx?.title; }",
        "[\"lang\",\"title\"]",
    ),
    (
        "function (k) { const l = this.page.lang || this.ctx.lang; return k + l + this.page['url']; }",
        "[\"lang\"]",
    ),
    ("function () { return this.ctx['lang']; }", "null"),
    ("function () { return this.ctx.read(); }", "null"),
    (
        "function () { const { ctx } = this; return ctx.lang; }",
        "null",
    ),
    ("function () { return this.getVariables().lang; }", "null"),
    ("function () { return helper.call(this); }", "null"),
    ("function () { return this.pages; }", "null"),
    ("function () { return this.ctx; }", "null"),
    ("(function () { return 1; }).bind({})", "null"),
];

#[test]
fn what_a_function_reads_of_the_variables_is_known_from_its_text() {
    let Ok(_) = Command::new("node").arg("--version").output() else {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let cases: Vec<&str> = CTX_CASES.iter().map(|(src, _)| *src).collect();
    let script = format!(
        "{}\nconst out = {}.map((s) => JSON.stringify(readsOfCtx((0, eval)(\"(\" + s + \")\"))));\nconsole.log(JSON.stringify(out));\n",
        include_str!("../src/worker/pure.mjs"),
        serde_json::to_string(&cases).unwrap()
    );
    let file = dir.path().join("run.mjs");
    std::fs::write(&file, script).unwrap();
    let o = Command::new("node").arg(&file).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let got: Vec<String> = serde_json::from_slice(&o.stdout).unwrap();
    for ((src, want), got) in CTX_CASES.iter().zip(got) {
        assert_eq!(got, *want, "{src}");
    }
}

/// Whether a function may read `this.page.date`.
const PAGE_DATE_CASES: &[(&str, bool)] = &[
    ("(d) => d.getFullYear()", false),
    (
        "function () { return this.page.url + this.page?.fileSlug; }",
        false,
    ),
    ("function () { return this.page.dateText; }", false),
    (
        "function () { return this.ctx.title + this.eleventy.version; }",
        false,
    ),
    ("function () { return this.getVariables().title; }", false),
    ("function () { return this.page.date.getFullYear(); }", true),
    ("function () { return this.page?.date; }", true),
    ("function () { return this.page['date']; }", true),
    (
        "function () { const { date } = this.page; return date; }",
        true,
    ),
    (
        "function () { const { page } = this; return page.date; }",
        true,
    ),
    ("function () { return helper.call(this); }", true),
    ("function () { return eval('th' + 'is.page.date'); }", true),
    ("(function () { return 1; }).bind({})", true),
];

#[test]
fn whether_a_function_reads_the_pages_date_is_known_from_its_text() {
    let Ok(_) = Command::new("node").arg("--version").output() else {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let cases: Vec<&str> = PAGE_DATE_CASES.iter().map(|(src, _)| *src).collect();
    let script = format!(
        "{}\nconst out = {}.map((s) => mayReadPageDate((0, eval)(\"(\" + s + \")\")));\nconsole.log(JSON.stringify(out));\n",
        include_str!("../src/worker/pure.mjs"),
        serde_json::to_string(&cases).unwrap()
    );
    let file = dir.path().join("run.mjs");
    std::fs::write(&file, script).unwrap();
    let o = Command::new("node").arg(&file).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let got: Vec<bool> = serde_json::from_slice(&o.stdout).unwrap();
    for ((src, want), got) in PAGE_DATE_CASES.iter().zip(got) {
        assert_eq!(got, *want, "{src}");
    }
}

/// Whether a call may be answered with what the same call gave before, though a page of the site's
/// was among its arguments and others were called in between.
const REPEATABLE: &[(&str, &str)] = &[
    ("(list) => list.filter((p) => p.url)", "[]"),
    (
        "function lang(list, o) { const l = o || this.page.lang; return list.filter((e) => e.data.lang === l); }",
        "[\"lang\"]",
    ),
    (
        "(list) => [...list].sort((a, b) => a.at - b.at).map((p) => p.url).join()",
        "[]",
    ),
    (
        "(list) => list.map((p) => p.url).sort().reverse().join()",
        "[]",
    ),
    (
        "(list) => { const out = []; for (const p of list) out.push(p.url); return out; }",
        "[]",
    ),
    (
        "(list) => { const kids = (k) => list.filter((p) => p.parent === k).sort((a, b) => a.at - b.at).map((p) => ({ url: p.url, kids: kids(p.key) })); return kids(\"\"); }",
        "[]",
    ),
    // Keeps something, or shows what another kept.
    (
        "(list) => list.map((p) => ({ url: last, key: p.url }))",
        "null",
    ),
    ("(list) => list.map((p) => p.url ? last : p)", "null"),
    ("(list) => { last = list[0].url; return \"\"; }", "null"),
    ("(x) => last", "null"),
    ("(x) => kept.url", "null"),
    ("(list) => { kept.set(1, list); return \"\"; }", "null"),
    // Changes what it is given.
    ("(list) => list.sort()", "null"),
    ("(list) => list.reverse().map((p) => p.url)", "null"),
    ("(list, p) => { list.push(p); return list; }", "null"),
    ("(list) => list[0].tags.sort()", "null"),
    ("(list) => list.filter((p) => p.seen.add(1))", "null"),
    ("(list) => { list[0].seen = true; return list; }", "null"),
    // Runs a function the data holds under `go`.
    ("(list) => list.map((p) => p.go())", "null"),
    ("(list) => list.map(({ go }) => go())", "null"),
    (
        "(list) => list.map((p) => { const f = p.data.go; return f(); })",
        "null",
    ),
    (
        "(list) => list.map((p) => Object.values(p).map((f) => f()))",
        "null",
    ),
    // A member read by an argument: it depends on the key each call gives.
    (
        "(p, k) => { const f = p[k]; return f(); }",
        "{\"names\":[],\"keys\":[1]}",
    ),
    ("(p) => p.run()", "null"),
    // Reads more of its `this`.
    ("function (list) { return this.ctx.title; }", "null"),
    // Writes to an object it made, under a key the page holds.
    (
        "(all, page) => { const out = {}; for (const p of all ?? []) if (p.data.key === page.data.key) out[p.data.lang] = p.url; return out; }",
        "[]",
    ),
    (
        "(all) => { for (const p of all) p[p.data.lang] = 1; return all; }",
        "null",
    ),
    (
        "(all) => { const out = {}; out[all.key](1); return out; }",
        "null",
    ),
    (
        "(all) => { const out = {}; return out[all.key].x; }",
        "null",
    ),
    (
        "(all) => { const out = {}; out[all.key].x = 1; return out; }",
        "null",
    ),
    (
        "(all) => { const out = {}; out[shared.key] = 1; return out; }",
        "null",
    ),
    (
        "(all) => { const out = {}; out[all.next()] = 1; return out; }",
        "null",
    ),
    (
        "(all) => { let n = 0; for (const p of all) if (p.key) if (p.url) n = 1; return n; }",
        "[]",
    ),
    // Past the loop, `p` is another one.
    (
        "(all) => { for (const p of all) if (p.key) p.url; return p.url; }",
        "null",
    ),
    (
        "(all) => { const p = {}; for (const p of all) if (p.key) p.url; else p.seen = 1; return p; }",
        "null",
    ),
    (
        "(all) => { const p = {}; for (const p of all) if (p.key) { p.url; } else p.seen = 1; return p; }",
        "null",
    ),
    // A list it made, made again from itself.
    (
        "function flat(items) { let r = []; for (let i of items) { r.push(i); if (i.children) { r = r.concat(flat(i.children)); } } return r; }",
        "[]",
    ),
    (
        "(items) => { let r = []; r = items.concat([]); r = items; r.push(1); return r; }",
        "null",
    ),
    (
        "(items) => { let r = []; r = r.concat(items)[0]; r.push(1); return r; }",
        "null",
    ),
    (
        "(items) => { let r = []; r = r.concat(items) && items; r.push(1); return r; }",
        "null",
    ),
    (
        "(items) => { let r = []; r.concat = (x) => x; r = r.concat(items); r.push(1); return r; }",
        "null",
    ),
    (
        "(items) => { let r = { concat: (x) => x }; r = r.concat(items); r.push(1); return r; }",
        "null",
    ),
    // Keys that are the arguments given, at their places.
    (
        "(list, a, b) => list.map((p) => p.data[b] + p.data[a])",
        "{\"names\":[],\"keys\":[2,1]}",
    ),
    (
        "function by(list, n = 1, key) { return list.map((p) => p.data[key]); }",
        "{\"names\":[],\"keys\":[2]}",
    ),
    ("key => ({ a: 1 })[key]", "{\"names\":[],\"keys\":[0]}"),
    // Keys that may be something else than the argument.
    ("(list, key) => { key = 'go'; return list[key]; }", "null"),
    ("(list, key) => { key += 'o'; return list[key]; }", "null"),
    ("(list, key) => { [key] = list; return list[key]; }", "null"),
    (
        "(list, key) => { for (key of list) {} return list[key]; }",
        "null",
    ),
    (
        "(list, key) => { var key = 'go'; return list[key]; }",
        "null",
    ),
    ("(list, key) => { const k = key; return list[k]; }", "null"),
    ("(list, key) => list.map((key) => list[key])", "null"),
    ("(list, key = 'go') => list[key]", "null"),
    ("(list, ...key) => list[key]", "null"),
    ("(list, key) => list[key + 'o']", "null"),
    ("(list, key) => list.map((p) => p[p.key])", "null"),
];

#[test]
fn a_function_that_keeps_or_changes_something_is_called_every_time() {
    let Ok(_) = Command::new("node").arg("--version").output() else {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let cases: Vec<&str> = REPEATABLE.iter().map(|(src, _)| *src).collect();
    let script = format!(
        "const getterKeys = new Set(), codeKeys = new Set(['go']), navigationFns = new WeakSet();\nlet looseCode = false;\n{}\nconst out = {}.map((s) => JSON.stringify(repeatable((0, eval)(\"(\" + s + \")\")), (k, v) => k === \"not\" ? undefined : v));\nconsole.log(JSON.stringify(out));\n",
        include_str!("../src/worker/pure.mjs"),
        serde_json::to_string(&cases).unwrap()
    );
    let file = dir.path().join("run.mjs");
    std::fs::write(&file, script).unwrap();
    let o = Command::new("node").arg(&file).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let got: Vec<String> = serde_json::from_slice(&o.stdout).unwrap();
    for ((src, want), got) in REPEATABLE.iter().zip(got) {
        assert_eq!(got, *want, "{src}");
    }
}

/// Whether a function provably keeps nothing of the list it is given first.
const LETS_GO: &[(&str, bool)] = &[
    ("(l) => l.sort((a, b) => a - b)", true),
    ("(l) => l.sort((a, b) => a - b).reverse().slice(0, 3)", true),
    ("(l, n) => l.slice(0, n)", true),
    ("(l) => l.length", true),
    ("(l) => l[0]", true),
    ("(l) => [...l].sort()", true),
    ("l => l?.map((x) => fmt(x, kept))", true),
    ("(l) => l.filter(Boolean)", true),
    ("(l) => l.reduce((n, x, i) => n + x, 0)", true),
    ("async (l) => l.length", true),
    (
        "(l, dir = \"asc\") => { if (dir === \"asc\") return l.sort((a, b) => a - b); else return l; }",
        true,
    ),
    (
        "function by(l) { l.sort((a, b) => new Date(b.d) - new Date(a.d)); return l.slice(0, 2) }",
        true,
    ),
    (
        "(l) => { if (!Array.isArray(l)) return []; for (const x of l) go(x); return l }",
        true,
    ),
    ("(l) => { kept = l; }", false),
    ("(l) => { kept = l.sort(); }", false),
    ("(l) => { kept.push(l.reverse()); }", false),
    ("(l) => ({ l })", false),
    ("(l) => { kept = { l }; }", false),
    ("(l) => [l]", false),
    ("(l) => go(l)", false),
    ("(l) => () => l", false),
    ("(l) => { later(() => { return l; }); }", false),
    ("(l) => { later({ go() { return l; } }); }", false),
    ("(l) => { later(function () { return l.sort(); }); }", false),
    ("(l) => l.map((x, i, all) => go(all))", false),
    ("(l) => l.map((x, ...rest) => go(rest))", false),
    ("(l) => l.map(go)", false),
    ("(l) => l.map(Array)", false),
    ("(l) => l.sort(go)", false),
    ("(l) => l.reduce((n, x, i, all) => all)", false),
    ("(l) => l.concat(1)", false),
    ("(l) => l.go()", false),
    ("(l) => l[go](1)", false),
    ("(l) => l.valueOf()", false),
    ("(l, m = l) => 1", false),
    ("(...l) => l.length", false),
    ("({ l }) => l", false),
    ("function (l) { kept = arguments[0]; }", false),
    ("function (l) { return eval(\"kept = l\"); }", false),
    ("function () { return kept = arguments; }", false),
    ("(l) => l || kept", false),
    ("(l) => { x = l\n return 1; }", false),
    // Their text is only `function () { [native code] }`, whatever they do.
    ("((l) => { kept = l; }).bind(null)", false),
    ("new Proxy((l) => { kept = l; }, {})", false),
    ("[].push.bind([])", false),
];

#[test]
fn a_function_lets_a_list_go_only_when_its_text_proves_it() {
    let Ok(_) = Command::new("node").arg("--version").output() else {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let cases: Vec<&str> = LETS_GO.iter().map(|(src, _)| *src).collect();
    let script = format!(
        "{}\nconst out = {}.map((s) => letsListsGo((0, eval)(\"(\" + s + \")\"), 0));\nconsole.log(JSON.stringify(out));\n",
        include_str!("../src/worker/pure.mjs"),
        serde_json::to_string(&cases).unwrap()
    );
    let file = dir.path().join("run.mjs");
    std::fs::write(&file, script).unwrap();
    let o = Command::new("node").arg(&file).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let got: Vec<bool> = serde_json::from_slice(&o.stdout).unwrap();
    for ((src, want), got) in LETS_GO.iter().zip(got) {
        assert_eq!(got, *want, "{src}");
    }
}

/// Collection callbacks, and what `sortsAll` says of them: how many pages it keeps of the sorted
/// list (0: maybe all), or nothing when the text doesn't prove that only the sort settles the order.
const SORT_CASES: &[(&str, Option<i64>)] = &[
    (
        "(api) => api.getAll().sort((a, b) => b.date - a.date)",
        Some(0),
    ),
    (
        "(api) => api.getAll().sort((a, b) => b.date - a.date).slice(0, 5)",
        Some(5),
    ),
    (
        "(api) => api.getAll().sort((a, b) => a.date - b.date).reverse().slice(0, 5)",
        Some(-5),
    ),
    (
        "(api) => api.getAll().sort((a, b) => b.date - a.date).slice(1, 5)",
        Some(0),
    ),
    (
        "(api) => api.getAll().sort((a, b) => b.date - a.date).slice(0, most)",
        Some(0),
    ),
    (
        "(api) => api.getAll().sort((a, b) => b.date - a.date).slice(0, 5 - 9)",
        Some(0),
    ),
    (
        "(api) => api.getAll().sort((a, b) =>\n  ms(b.data.updated || b.date) - ms(a.data.updated || a.date)).slice(0, 20)",
        Some(20),
    ),
    (
        "function (api) { return api.getAll().filter(function (p) { return p.data.title; }).sort(function (x, y) { return y.date - x.date; }).map((p, i) => [p, i]); }",
        Some(0),
    ),
    (
        "(api) => { const all = api.getAll(); for (const p of all) { work(p); } return all.sort((a, b) => b.date - a.date); }",
        Some(0),
    ),
    (
        "(api) => { const out = []; for (const p of api.getAll()) { if (!p.url) continue; out.push(p); } return out.sort((a, b) => b.date - a.date); }",
        Some(0),
    ),
    (
        "(api) => api.getAll().sort((a, b) => (a.data.n || 0) - (b.data.n || 0))",
        Some(0),
    ),
    // comparisons that aren't of one number for each page
    (
        "(api) => api.getAll().sort((a, b) => (a.data.n || 0) - (b.data.n || 1))",
        None,
    ),
    (
        "(api) => api.getAll().sort((a, b) => a.date - b.data.date)",
        None,
    ),
    (
        "(api) => api.getAll().sort((a, b) => a.date - a.date)",
        None,
    ),
    (
        "(api) => api.getAll().sort((a, b) => a.date > b.date ? 1 : -1)",
        None,
    ),
    (
        "(api) => api.getAll().sort((a, b) => a.date - b.date || 1)",
        None,
    ),
    (
        "(api) => api.getAll().sort((a, b) => ms({ a }) - ms({ b }))",
        None,
    ),
    ("(api) => api.getAll().sort(byDate)", None),
    ("(api) => api.getAll().sort()", None),
    // the order seen before the sort, or beside it
    ("(api) => api.getAll()", None),
    (
        "(api) => api.getAll().filter((p, i) => i > 2).sort((a, b) => b.date - a.date)",
        None,
    ),
    (
        "(api) => api.getAll().filter((...p) => p[1] > 2).sort((a, b) => b.date - a.date)",
        None,
    ),
    (
        "(api) => api.getAll().filter(function (p) { return arguments[1] > 2; }).sort((a, b) => b.date - a.date)",
        None,
    ),
    (
        "(api) => api.getAll().filter(live).sort((a, b) => b.date - a.date)",
        None,
    ),
    (
        "(api) => api.getAll().filter((p) => p !== api.getAll()[0]).sort((a, b) => b.date - a.date)",
        None,
    ),
    (
        "(api) => api.getAll().filter((p) => n++ < 5).sort((a, b) => b.date - a.date)",
        None,
    ),
    (
        "(api) => api.getAll().slice(0, 9).sort((a, b) => b.date - a.date)",
        None,
    ),
    (
        "(api) => api.getAll().sort((a, b) => b.date - a.date).concat(api.getAll())",
        None,
    ),
    (
        "(api) => { const seen = new Set(); return api.getAll().filter((p) => !seen.has(p.url)).sort((a, b) => b.date - a.date); }",
        None,
    ),
    (
        "(api) => { const all = api.getAll(); const top = all[0]; return all.sort((a, b) => b.date - a.date); }",
        None,
    ),
    (
        "(api) => { const out = []; for (const p of api.getAll()) { if (out.length < 5) out.push(p); } return out.sort((a, b) => b.date - a.date); }",
        None,
    ),
    (
        "(api) => { const out = []; for (const p of api.getAll()) { if (out.push(p) > 5) work(p); } return out.sort((a, b) => b.date - a.date); }",
        None,
    ),
    (
        "(api) => { const out = []; for (const p of api.getAll()) { out.push(p); break; } return out.sort((a, b) => b.date - a.date); }",
        None,
    ),
    (
        "(api) => { const out = []; for (const p of api.getAll()) { var last; if (last) out.push(p); last = p; } return out.sort((a, b) => b.date - a.date); }",
        None,
    ),
    (
        "(api) => { const out = []; for (const p of api.getAll()) { if (kept.last) out.push(p); kept.last = p; } return out.sort((a, b) => b.date - a.date); }",
        None,
    ),
    (
        "(api) => { const out = []; for (const p of api.getAll()) { out.push(p); } return out.sort((a, b) => b.date - out[0].date); }",
        None,
    ),
    (
        "async (api) => api.getAll().sort((a, b) => b.date - a.date)",
        None,
    ),
    (
        "(api) => api.getAll().filter((p) => { const r = last === \"a\"; for (last of [p.data.kind]) {} return r; }).sort((a, b) => b.date - a.date)",
        None,
    ),
    (
        "(api) => api.getAll().filter((p) => { const r = last === \"a\"; for (last in p.data) {} return r; }).sort((a, b) => b.date - a.date)",
        None,
    ),
    (
        "(api) => api.getAll().filter((p) => { for (kept.last of [p.data.kind]) {} return true; }).sort((a, b) => b.date - a.date)",
        None,
    ),
    (
        "(api) => api.getAll().filter((p) => { for (const k of p.data.tags) if (k === \"a\") return true; return false; }).sort((a, b) => b.date - a.date)",
        Some(0),
    ),
    (
        "(api) => api.getAll().filter((p) => { for (let k in p.data) if (k === \"a\") return true; return false; }).sort((a, b) => b.date - a.date)",
        Some(0),
    ),
    (
        "(api) => api.getAll().filter((p) => { let k; for (k of p.data.tags) if (k === \"a\") return true; return false; }).sort((a, b) => b.date - a.date)",
        Some(0),
    ),
    (
        "(api) => api.getAll().filter((p) => { for (let i = 0; i < p.data.n; i++) if (i > 2) return true; return false; }).sort((a, b) => b.date - a.date)",
        Some(0),
    ),
];

#[test]
fn a_collection_callback_sorts_all_it_lists_when_its_text_proves_it() {
    let Ok(_) = Command::new("node").arg("--version").output() else {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let cases: Vec<&str> = SORT_CASES.iter().map(|(src, _)| *src).collect();
    let script = format!(
        r#"{}
const out = {}.map((s) => {{ const p = sortsAll((0, eval)("(" + s + ")")); return p && (p.fromEnd ? -p.keep : p.keep); }});
// Sorted lists of keys, how many are kept, and whether those are the same from any order.
const by = (a, b) => a - b;
const settled = [
  [[1, 2, 3], 0], [[1, 2, 2], 0], [[1, 2, 2], 1], [[1, 2, 2], 2], [[1, 1, 2], -1], [[1, 1, 2], -2],
  [[1, NaN, 2], 0], [[1, 2, NaN], 1], [[2, 1, 3], 0], [[], 0], [[1], 4], [[1, 2], 2], [[1, 2, 2], 9],
].map(([list, keep]) => oneOrder(list, by, {{ keep: Math.abs(keep), fromEnd: keep < 0 }}));
Array.prototype.sort = function () {{ return this; }};
console.log(JSON.stringify([out, settled, sortsAll((api) => api.getAll().sort((a, b) => b.date - a.date))]));
"#,
        include_str!("../src/worker/pure.mjs"),
        serde_json::to_string(&cases).unwrap()
    );
    let file = dir.path().join("run.mjs");
    std::fs::write(&file, script).unwrap();
    let o = Command::new("node").arg(&file).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let (got, settled, patched): (Vec<Option<i64>>, Vec<bool>, Option<i64>) =
        serde_json::from_slice(&o.stdout).unwrap();
    let wrong: Vec<String> = SORT_CASES
        .iter()
        .zip(got)
        .filter(|((_, want), got)| got != want)
        .map(|((src, _), got)| format!("{got:?}: {src}"))
        .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    let (t, f) = (true, false);
    assert_eq!(settled, [t, f, t, f, t, f, f, f, f, t, t, t, f]);
    assert_eq!(patched, None, "a patched `sort`");
}

#[test]
fn a_function_that_only_looks_up_a_variable_is_known_by_its_text() {
    let Ok(_) = Command::new("node").arg("--version").output() else {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node");
        return;
    };
    let cases = [
        ("(function (p) { return this.ctx[p]; })", true),
        ("(function v(p) { return this.getVariables()[p] })", true),
        ("({ v(p) {\n // why\n return this.ctx[p];\n } }).v", true),
        ("(function (p) { return\n this.ctx[p]; })", false),
        ("(function (p, q) { return this.ctx[p]; })", false),
        ("(function (p) { return this.ctx[q]; })", false),
        ("(function (p = 'a') { return this.ctx[p]; })", false),
        ("(function (p) { return this.ctx[p].x; })", false),
        ("(function (p) { return this.ctx[p] || n++; })", false),
        ("(function (p) { n++; return this.ctx[p]; })", false),
        ("(function (p) { return this.page[p]; })", false),
        ("(async function (p) { return this.ctx[p]; })", false),
        ("(function* (p) { return this.ctx[p]; })", false),
        ("(function (p) { return this.ctx[p]; }).bind({})", false),
    ];
    let sources: Vec<&str> = cases.iter().map(|(src, _)| *src).collect();
    let script = format!(
        "{}\nconsole.log(JSON.stringify({}.map((s) => looksUpVariable((0, eval)(s)))));\n",
        include_str!("../src/worker/pure.mjs"),
        serde_json::to_string(&sources).unwrap()
    );
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("run.mjs");
    std::fs::write(&file, script).unwrap();
    let o = Command::new("node").arg(&file).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let got: Vec<bool> = serde_json::from_slice(&o.stdout).unwrap();
    for ((src, want), got) in cases.iter().zip(got) {
        assert_eq!(got, *want, "{src}");
    }
}
