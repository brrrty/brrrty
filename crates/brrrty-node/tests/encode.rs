//! The value encoding, run through real Node: every value either crosses
//! exactly or is refused with what it is.

use std::process::Command;

use brrrty_js::Value;
use brrrty_js::runtime::{Decoded, FnHandle, PathPart};
use brrrty_node::{ENCODE_SOURCE, decode};

/// `expr` encoded by the worker's code in Node, then decoded. `None` (with
/// a printed reason) when this machine has no Node; CI has one.
mod watch;

fn through_node(expr: &str) -> Option<Decoded> {
    watch::started();
    let source = format!(
        "{ENCODE_SOURCE}\nconst handles = [];\nconst v = ({expr});\nprocess.stdout.write(JSON.stringify(encodeValue(v, (f) => handles.push(f) - 1)));\n"
    );
    let out = match Command::new("node")
        .args(["--input-type=module", "--eval", &source])
        .output()
    {
        Ok(o) => o,
        Err(e) => {
            if std::env::var_os("CI").is_some() {
                panic!("CI needs Node for these tests: {e}");
            }
            eprintln!("skipped: no node on PATH ({e})");
            return None;
        }
    };
    assert!(
        out.status.success(),
        "node failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).expect("JSON");
    Some(decode(&json).expect("decodes"))
}

fn keys(v: &Value) -> Vec<String> {
    match v {
        Value::Object(o) => o.keys().cloned().collect(),
        other => panic!("not an object: {other:?}"),
    }
}

fn get<'a>(v: &'a Value, k: &str) -> &'a Value {
    match v {
        Value::Object(o) => &o[k],
        other => panic!("not an object: {other:?}"),
    }
}

fn key(k: &str) -> PathPart {
    PathPart::Key(k.into())
}

#[test]
fn keys_keep_javascript_order() {
    let Some(d) = through_node(r#"{"b":1,"a":2,"2":3,"1":4,"-1":5}"#) else {
        return;
    };
    assert_eq!(keys(&d.value), ["1", "2", "b", "a", "-1"]);
    assert!(d.is_exact());
}

#[test]
fn negative_zero_and_other_numbers_cross_exactly() {
    let Some(d) = through_node(
        "{z: -0, n: NaN, i: Infinity, m: -Infinity, f: 0.1 + 0.2, big: 1e21, tiny: 5e-324}",
    ) else {
        return;
    };
    let Value::Number(z) = get(&d.value, "z") else {
        panic!()
    };
    assert!(*z == 0.0 && z.is_sign_negative());
    let Value::Number(n) = get(&d.value, "n") else {
        panic!()
    };
    assert!(n.is_nan());
    assert_eq!(get(&d.value, "i"), &Value::Number(f64::INFINITY));
    assert_eq!(get(&d.value, "m"), &Value::Number(f64::NEG_INFINITY));
    assert_eq!(get(&d.value, "f"), &Value::Number(0.1 + 0.2));
    assert_eq!(get(&d.value, "big"), &Value::Number(1e21));
    assert_eq!(get(&d.value, "tiny"), &Value::Number(5e-324));
}

#[test]
fn dates_cross_to_the_millisecond() {
    let Some(d) = through_node("{d: new Date(Date.UTC(2026, 1, 3, 4, 5, 6, 7))}") else {
        return;
    };
    let Value::Date(date) = get(&d.value, "d") else {
        panic!()
    };
    assert_eq!(
        date.time()
            .unwrap()
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        "2026-02-03T04:05:06.007Z"
    );
}

#[test]
fn undefined_keeps_its_key_and_holes_read_as_undefined() {
    let Some(d) = through_node("{u: undefined, a: [1, , 3], n: null}") else {
        return;
    };
    assert_eq!(keys(&d.value), ["u", "a", "n"]);
    assert_eq!(get(&d.value, "u"), &Value::Undefined);
    // Probed with 11ty 3.1.8 (fixture js-data-values): Liquid and Nunjucks
    // `for`, `length`/`size`, `dump`/`json`, `join` and `compact` print a
    // hole exactly as they print `undefined`, so a hole crosses as one.
    let Value::Array(a) = get(&d.value, "a") else {
        panic!()
    };
    assert_eq!(
        a.as_slice(),
        [Value::Number(1.0), Value::Undefined, Value::Number(3.0)]
    );
    assert_eq!(get(&d.value, "n"), &Value::Null);
}

#[test]
fn strings_cross_whole() {
    let Some(d) =
        through_node(r#"{s: "quote \" slash \\ tab \t snow ☃ pair 😀", k: {"$o": 1, "$u": 2}}"#)
    else {
        return;
    };
    assert_eq!(
        get(&d.value, "s"),
        &Value::String("quote \" slash \\ tab \t snow \u{2603} pair \u{1f600}".into())
    );
    // A user key that looks like the wire's own stays a key.
    assert_eq!(keys(get(&d.value, "k")), ["$o", "$u"]);
}

#[test]
fn an_invalid_date_crosses() {
    let Some(d) = through_node(r#"{bad: new Date("x"), ok: new Date(0)}"#) else {
        return;
    };
    assert!(d.refused.is_empty(), "{:?}", d.refused);
    assert_eq!(
        get(&d.value, "bad"),
        &Value::Date(brrrty_js::JsDate::INVALID)
    );
    assert!(matches!(get(&d.value, "ok"), Value::Date(_)));
}

#[test]
fn values_that_cannot_cross_are_refused_with_their_path() {
    let Some(d) = through_node(
        r#"{
            m: new Set(),
            foo: new (class Foo {})(),
            big: 10n,
            sym: Symbol("s"),
            list: [1, new Set()],
            re: /x/,
            buf: new Uint8Array(2),
            lone: "a\ud800b",
            ok: 1,
        }"#,
    ) else {
        return;
    };
    let refused: Vec<(Vec<PathPart>, &str)> = d
        .refused
        .iter()
        .map(|(p, w)| (p.clone(), w.as_str()))
        .collect();
    assert_eq!(
        refused,
        vec![
            (vec![key("m")], "a Set object"),
            (vec![key("foo")], "a Foo object"),
            (vec![key("big")], "a BigInt"),
            (vec![key("sym")], "a Symbol"),
            (vec![key("list"), PathPart::Index(1)], "a Set object"),
            (vec![key("re")], "a RegExp object"),
            (vec![key("buf")], "a Uint8Array object"),
            (vec![key("lone")], "a string with a lone surrogate"),
        ]
    );
    // Refused values never print: they are undefined until refused.
    assert_eq!(get(&d.value, "m"), &Value::Undefined);
    assert_eq!(get(&d.value, "ok"), &Value::Number(1.0));
}

#[test]
fn a_cycle_is_refused_naming_where_it_points() {
    let Some(d) =
        through_node("(() => { const a = {x: {}}; a.x.back = a.x; a.x.top = a; return {a}; })()")
    else {
        return;
    };
    assert_eq!(
        d.refused,
        vec![
            (
                vec![key("a"), key("x"), key("back")],
                "a circular reference to data.a.x".to_string()
            ),
            (
                vec![key("a"), key("x"), key("top")],
                "a circular reference to data.a".to_string()
            ),
        ]
    );
}

#[test]
fn a_shared_object_that_is_not_a_cycle_crosses() {
    let Some(d) = through_node("(() => { const s = {v: 1}; return {a: s, b: [s, s]}; })()") else {
        return;
    };
    assert!(d.is_exact(), "{:?}", d.refused);
}

#[test]
fn functions_are_handles() {
    let Some(d) = through_node("{f() {}, nested: {g: () => 1}, c: class {}}") else {
        return;
    };
    assert_eq!(
        d.functions,
        vec![
            (vec![key("f")], FnHandle(0, true)),
            (vec![key("nested"), key("g")], FnHandle(1, true)),
            (vec![key("c")], FnHandle(2, true)),
        ]
    );
    assert_eq!(get(&d.value, "f"), &Value::Function(FnHandle(0, true)));
}

#[test]
fn a_function_at_the_root_is_a_handle_at_the_root() {
    let Some(d) = through_node("function () {}") else {
        return;
    };
    assert_eq!(d.functions, vec![(vec![], FnHandle(0, true))]);
}

#[test]
fn symbol_keys_and_hidden_keys_are_dropped() {
    let Some(d) = through_node(
        r#"(() => { const o = {[Symbol("s")]: 1, shown: 2}; Object.defineProperty(o, "hidden", {value: 3, enumerable: false}); return o; })()"#,
    ) else {
        return;
    };
    assert_eq!(keys(&d.value), ["shown"]);
}

#[test]
fn objects_11ty_shares_keep_hidden_and_symbol_keys_so_they_are_refused() {
    // 11ty copies a plain object's enumerable keys, but hands arrays, and
    // the objects in them, and frozen objects, to templates as they are.
    let Some(d) = through_node(
        r#"(() => {
            const hidden = () => { const o = { a: 1 }; Object.defineProperty(o, "hid", { value: 5, enumerable: false }); return o; };
            const prim = () => ({ a: 1, [Symbol.toPrimitive]: () => "PRIM" });
            const list = [1, 2]; Object.defineProperty(list, "total", { value: 2, enumerable: false });
            return {
                copied: { inner: hidden(), sym: prim(), tag: { [Symbol("mine")]: 1, b: 2 } },
                inList: [hidden()],
                symInList: [prim()],
                deepInList: [{ x: { y: hidden() } }],
                inFrozen: Object.freeze({ inner: hidden() }),
                frozenHidden: Object.freeze(hidden()),
                list,
                plainList: [{ ok: 1, [Symbol("mine")]: 2 }],
            };
        })()"#,
    ) else {
        return;
    };
    let refused: Vec<String> = d
        .refused
        .iter()
        .map(|(p, _)| brrrty_js::runtime::path_text(p))
        .collect();
    assert_eq!(
        refused,
        [
            "data.inList[0]",
            "data.symInList[0]",
            "data.deepInList[0].x.y",
            "data.inFrozen.inner",
            "data.frozenHidden",
            "data.list",
        ]
    );
    assert!(brrrty_js::runtime::refused_plain_object(&d.refused[0].1));
    assert!(d.refused[0].1.contains("hid"), "{:?}", d.refused[0].1);
    assert!(
        d.refused[1].1.contains("Symbol.toPrimitive"),
        "{:?}",
        d.refused[1].1
    );
    assert_eq!(keys(get(get(&d.value, "copied"), "inner")), ["a"]);
}

#[test]
fn a_steady_getter_is_read_and_a_changing_one_refused() {
    let Some(d) = through_node(
        r#"(() => { let n = 0; return {get steady() { return "s"; }, get counter() { n += 1; return n; }}; })()"#,
    ) else {
        return;
    };
    assert_eq!(get(&d.value, "steady"), &Value::String("s".into()));
    assert_eq!(
        d.refused,
        vec![(
            vec![key("counter")],
            "a getter that returns a different value each time it is read".to_string()
        )]
    );
}

#[test]
fn null_prototype_objects_are_plain() {
    let Some(d) = through_node(r#"Object.assign(Object.create(null), {a: 1})"#) else {
        return;
    };
    assert_eq!(keys(&d.value), ["a"]);
    assert!(d.is_exact());
}

#[test]
fn malformed_wire_forms_are_errors() {
    for bad in [
        r#"{"$o": 1}"#,
        r#"{"$o": [["a"]]}"#,
        r#"{"$n": "1"}"#,
        r#"{"$d": "x"}"#,
        r#"{"$f": -1}"#,
        r#"{"$x": 1}"#,
        r#"{"plain": 1}"#,
        r#"{"$hole": 1}"#,
    ] {
        let json: serde_json::Value = serde_json::from_str(bad).unwrap();
        assert!(decode(&json).is_err(), "{bad} should not decode");
    }
}

#[test]
fn proxies_and_extra_properties_are_refused() {
    let Some(d) = through_node(
        r#"(() => {
            const list = [1, 2]; list.total = 5;
            const when = new Date(0); when.label = "x";
            return {
                p: new Proxy({ hello: "Hi" }, { get: (o, k) => o[k] ?? "MISSING" }),
                list,
                when,
                plain: [1, 2],
            };
        })()"#,
    ) else {
        return;
    };
    let what: Vec<(Vec<PathPart>, &str)> = d
        .refused
        .iter()
        .map(|(p, w)| (p.clone(), w.as_str()))
        .collect();
    assert_eq!(
        what,
        vec![
            (vec![key("p")], "a Proxy"),
            (vec![key("list")], "an array with other properties (total)"),
            (vec![key("when")], "a Date with other properties (label)"),
        ]
    );
}

/// `script`, run after the worker's encoding code, and what it prints.
fn script(script: &str) -> Option<serde_json::Value> {
    watch::started();
    let out = Command::new("node")
        .args([
            "--input-type=module",
            "--eval",
            &format!("{ENCODE_SOURCE}\n{script}"),
        ])
        .output();
    let out = match out {
        Ok(o) => o,
        Err(e) => {
            assert!(std::env::var_os("CI").is_none(), "CI needs Node: {e}");
            eprintln!("skipped: no node on PATH ({e})");
            return None;
        }
    };
    assert!(
        out.status.success(),
        "node failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    Some(serde_json::from_slice(&out.stdout).expect("JSON"))
}

/// A large value that is the same on every page is compared with the last page's on each: an entry in
/// a weak collection for each object in it cost most of that.
#[test]
fn comparing_an_unchanged_value_puts_nothing_in_a_weak_collection() {
    let Some(r) = script(
        r#"
        const make = () => ({ nodes: Array.from({ length: 50 }, (_, i) => ({ id: i, out: ["a", { b: 1 }] })) });
        const wire = encodeValue(make(), () => 0);
        const next = make();
        let entries = 0;
        for (const [proto, name] of [[WeakSet.prototype, "add"], [WeakMap.prototype, "set"]]) {
          const native = proto[name];
          proto[name] = function (...args) { entries++; return Reflect.apply(native, this, args); };
        }
        const same = encodeValue(next, () => 0, false, false, wire) === wire;
        const sent = next.nodes.every((n) => sentObjects.has(n) && sentObjects.has(n.out) && sentObjects.has(n.out[1]));
        console.log(JSON.stringify({ same, sent, entries }));
        "#,
    ) else {
        return;
    };
    assert_eq!(
        r,
        serde_json::json!({ "same": true, "sent": true, "entries": 0 })
    );
}

/// What decides whether a value is the last page's: the same object in two places, frozen or not,
/// one that was compared before, and any difference deep inside.
#[test]
fn an_unchanged_value_is_told_from_one_that_only_looks_like_it() {
    let Some(r) = script(
        r#"
        const make = (at) => ({ a: [{ x: 1 }], b: [{ x: 1 }], c: { d: [at ?? 2] } });
        const wire = encodeValue(make(), () => 0);
        const as = (v) => {
          const got = encodeValue(v, () => 0, false, false, wire);
          return got === wire ? "same" : JSON.stringify(got) === JSON.stringify(encodeValue(v, () => 0)) ? "anew" : "wrong";
        };
        const twice = make();
        const shared = make();
        shared.b = shared.a;
        const frozen = make();
        frozen.b[0] = frozen.a[0] = Object.freeze({ x: 1 });
        const circular = make();
        circular.c.d = circular;
        const getter = make();
        Object.defineProperty(getter.c, "d", { get: () => [2], enumerable: true });
        const hidden = make();
        Object.defineProperty(hidden.a[0], "y", { value: 1, enumerable: false });
        const copy = { ...make() };
        const allFrozen = make();
        Object.freeze(allFrozen.a[0]);
        Object.freeze(allFrozen);
        console.log(JSON.stringify({
          twice: [as(twice), as(twice)],
          shared: [as(shared), as(shared)],
          frozen: as(frozen),
          circular: as(circular),
          getter: as(getter),
          hidden: as(hidden),
          allFrozen: [as(allFrozen), as(allFrozen)],
          changed: as(make(3)),
          marks: [sentObjects.has(twice), sentObjects.has({ ...twice }), sentObjects.has([...twice.a]), sentObjects.has("a"), sentObjects.has(undefined), sentObjects.has(copy)],
        }));
        "#,
    ) else {
        return;
    };
    assert_eq!(
        r,
        serde_json::json!({
            "twice": ["same", "same"],
            "shared": ["anew", "anew"],
            "frozen": "anew",
            "circular": "anew",
            "getter": "anew",
            "hidden": "anew",
            "allFrozen": ["same", "same"],
            "changed": "anew",
            "marks": [true, false, false, false, false, false],
        })
    );
}

/// `expr` as a data file's whole value crosses: the text Node sends for it,
/// and that text decoded.
fn through_load(expr: &str) -> Option<(String, Decoded)> {
    watch::started();
    let source = format!(
        "{ENCODE_SOURCE}\nconst v = ({expr});\nprocess.stdout.write(plainText(v, [], new FlatRecord())?.text ?? JSON.stringify(encodeValue(v, () => 0)));\n"
    );
    let out = match Command::new("node")
        .args(["--input-type=module", "--eval", &source])
        .output()
    {
        Ok(o) => o,
        Err(e) => {
            if std::env::var_os("CI").is_some() {
                panic!("CI needs Node for these tests: {e}");
            }
            eprintln!("skipped: no node on PATH ({e})");
            return None;
        }
    };
    assert!(
        out.status.success(),
        "node failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8(out.stdout).expect("UTF-8");
    let json: serde_json::Value = serde_json::from_str(&text).expect("JSON");
    let d = decode(&json).expect("decodes");
    Some((text, d))
}

/// A wire form for every object of a large value takes longer to build and to
/// read than the value takes to make.
#[test]
fn a_data_files_plain_value_crosses_as_json() {
    let Some((text, d)) = through_load(
        r#"[{"b":1,"a":[true,null,"é {\"$f\":1}",0.1],"2":{},"__x":[]}, {"n":-1e21}]"#,
    ) else {
        return;
    };
    assert_eq!(
        text,
        r#"{"$j":[{"2":{},"b":1,"a":[true,null,"é {\"$f\":1}",0.1],"__x":[]},{"n":-1e+21}]}"#
    );
    assert!(d.is_exact());
    let Value::Array(items) = &d.value else {
        panic!("{:?}", d.value)
    };
    assert_eq!(keys(&items[0]), ["2", "b", "a", "__x"]);
    assert_eq!(get(&items[1], "n"), &Value::Number(-1e21));
}

/// Whatever JSON can't say, or says another way, crosses as before.
#[test]
fn only_plain_data_crosses_as_json() {
    for expr in [
        "{a: -0}",
        "{a: NaN}",
        "{a: 1 / 0}",
        "{a: new Date(0)}",
        "{a: new Map()}",
        "{a: () => 1}",
        "{a: 1n}",
        "{a: '\\uD800'}",
        "{['\\uD800']: 1}",
        "{$f: 1}",
        "{toJSON: 1}",
        "{eleventyComputed: {}}",
        "[, 1]",
        "Object.assign([1], {total: 1})",
        "(() => { const a = []; a.push([a]); return a; })()",
        "(() => { const o = {}; o.o = o; return o; })()",
        "{a: Object.freeze({})}",
        "{get a() { return 1; }}",
        "{a: Object.defineProperty({}, 'h', {value: 1})}",
        "{a: {[Symbol.iterator]: 1}}",
        "{a: new Proxy({}, {})}",
        "{a: new (class A {})()}",
        "(Object.prototype.toJSON = () => 2, {a: 1})",
    ] {
        let Some((text, _)) = through_load(expr) else {
            return;
        };
        assert!(!text.starts_with(r#"{"$j":"#), "{expr}: {text}");
        assert!(!text.starts_with(r#"{"$J":"#), "{expr}: {text}");
    }
}

/// A list or object that 11ty passes as it is in several places is one in each of them, and a copy
/// where only objects lead to it. Only what holds such a part, or `undefined`, is not plain JSON.
#[test]
fn plain_data_with_shared_parts_crosses_as_json() {
    let Some((text, d)) = through_load(
        r#"(() => { const t = ["t"], x = { t, n: 1 }; return { one: x, "a\"b": [x, { u: undefined, e: [] }], two: x, last: [x, x.t] }; })()"#,
    ) else {
        return;
    };
    assert_eq!(
        text,
        r#"{"$J":{"one":{"t":["t"],"n":1},"a\"b":[{"t":{"$i":0},"n":1},{"u":{"$u":1},"e":[]}],"two":{"t":{"$i":0},"n":1},"last":[{"$i":2},{"$i":0}]}}"#
    );
    assert!(d.is_exact());
    let same = |a: &Value, b: &Value| match (a, b) {
        (Value::Array(a), Value::Array(b)) => std::sync::Arc::ptr_eq(a, b),
        (Value::Object(a), Value::Object(b)) => std::sync::Arc::ptr_eq(a, b),
        // value-wildcard-ok: only lists and objects can be shared.
        _ => false,
    };
    let item = |v: &Value, i: usize| match v {
        Value::Array(a) => a[i].clone(),
        // value-wildcard-ok: the test fails for anything that is not a list.
        v => panic!("{v:?}"),
    };
    let (one, two) = (get(&d.value, "one"), get(&d.value, "two"));
    let first = item(get(&d.value, "a\"b"), 0);
    let last = get(&d.value, "last");
    assert_eq!(one, two);
    assert!(!same(one, two) && !same(one, &first));
    assert!(same(&first, &item(last, 0)));
    for v in [two, &first] {
        assert!(same(get(one, "t"), get(v, "t")));
    }
    assert!(same(get(one, "t"), &item(last, 1)));
    let second = item(get(&d.value, "a\"b"), 1);
    assert_eq!(get(&second, "u"), &Value::Undefined);
}
