//! A function given a large collection: it reads thousands of items on every page, so a read must
//! stay cheap, and a write must still be seen however it is made.

use std::fs;

use brrrty_js::Value;
use brrrty_js::runtime::{Decoded, JsResult, JsRuntime, Settle, This};
use brrrty_node::{RunMode, Worker, find_node};

fn node() -> Option<brrrty_node::NodeInfo> {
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

struct Site {
    w: Worker,
    data: Value,
    _dir: tempfile::TempDir,
}

/// A project whose one data file exports the functions in `data`.
fn site(node: &brrrty_node::NodeInfo, data: &str) -> Site {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("package.json"), r#"{"type":"module"}"#).unwrap();
    fs::write(dir.path().join("d.js"), data).unwrap();
    let mut w = Worker::start(node, dir.path(), RunMode::Build).expect("starts");
    let JsResult::Ok(d) = w.load(&dir.path().join("d.js"), true) else {
        panic!("d.js doesn't load")
    };
    assert!(matches!(w.begin_calls(), JsResult::Ok(_)));
    Site {
        w,
        data: d.value,
        _dir: dir,
    }
}

impl Site {
    fn call(&mut self, name: &str, args: &[Value]) -> JsResult<Decoded> {
        let Value::Object(o) = &self.data else {
            panic!("not an object")
        };
        let Value::Function(f) = &o[name] else {
            panic!("no function `{name}`")
        };
        self.w.call(*f, This::Value(&self.data), args, Settle::AsIs)
    }

    fn json(&mut self, name: &str, args: &[Value]) -> Value {
        match self.call(name, args) {
            JsResult::Ok(d) => d.value,
            other => panic!("{name}: {other:?}"),
        }
    }
}

/// An item's tags: `post`, two that vary, and a few that every item has.
fn tags(i: usize) -> Vec<String> {
    let mut t = vec![
        "post".to_string(),
        format!("t{}", i % 40),
        format!("u{}", i % 7),
    ];
    t.extend((0..12).map(|n| format!("x{n}")));
    t
}

/// `n` collection items, each with its own `page`, in its `data` too.
fn items(n: usize) -> Value {
    let list: Vec<_> = (0..n)
        .map(|i| {
            let page = serde_json::json!({ "inputPath": format!("./p{i}.md"), "url": format!("/p{i}/"), "outputPath": format!("_site/p{i}/index.html"), "fileSlug": format!("p{i}") });
            serde_json::json!({
                "inputPath": format!("./p{i}.md"), "url": format!("/p{i}/"), "page": page,
                "data": { "page": page, "title": format!("P{i}"), "tags": tags(i) },
            })
        })
        .collect();
    Value::from_json(&serde_json::Value::Array(list))
}

/// The filter a "related posts" list calls on every page. It times itself over the collection and
/// over a plain copy of it, so the bound follows the machine. Building each item's page key
/// again on every read made this about 55 times the plain copy's time.
#[test]
fn a_filter_over_a_large_collection_reads_it_cheaply() {
    let Some(node) = node() else { return };
    let mut s = site(
        &node,
        r#"
const related = (coll, url, tags) =>
  coll.filter((i) => i.page.url !== url && i.data.page.url !== url && tags.filter((t) => i.data.tags.includes(t)).length >= 2);
let plain;
const time = (f) => { const t = performance.now(); f(); return performance.now() - t; };
export default {
  ratio(coll, tags) {
    plain ??= JSON.parse(JSON.stringify(coll));
    const own = [...tags];
    const wrapped = () => related(coll, "/p1/", own);
    const copied = () => related(plain, "/p1/", own);
    // As many calls of each before any is timed, so neither is measured before it is optimised.
    for (let k = 0; k < 50; k++) { wrapped(); copied(); }
    // The best of many, so a pause on a busy machine doesn't count. Each sample of the plain
    // copy is ten calls, so that it is not too short to time.
    let a = Infinity, b = Infinity;
    for (let n = 0; n < 30; n++) {
      a = Math.min(a, time(wrapped));
      b = Math.min(b, time(() => { for (let k = 0; k < 10; k++) copied(); }) / 10);
    }
    return a / b;
  },
};
"#,
    );
    let coll = items(3000);
    let tags = Value::from_json(&serde_json::json!(["post", "t1", "u1"]));
    let Value::Number(ratio) = s.json("ratio", &[coll, tags]) else {
        panic!("not a number")
    };
    eprintln!("ratio {ratio}");
    // GitHub's macOS runners have measured 38 and 40 without the fault.
    let most = if cfg!(target_os = "macos") {
        48.0
    } else {
        30.0
    };
    assert!(ratio < most, "{ratio} times a plain list's time");
}

/// The list methods that run over the list itself give what they give on a plain list.
#[test]
fn list_methods_give_what_a_plain_list_gives() {
    let Some(node) = node() else { return };
    let mut s = site(
        &node,
        r#"
const probe = (list) => {
  const seen = [];
  const at = list[1];
  return [
    list.filter((x, i, l) => { seen.push(i, l === list, x === list[i]); return i > 0; }).map((x) => x.url),
    seen,
    list.find((x) => x.url === "/p1/") === at,
    list.findIndex((x) => x === at),
    list.some((x) => x.url === "/nope/"),
    list.every((x) => x.url),
    list.includes(at), list.indexOf(at), list.lastIndexOf(at), list.includes({}),
    at.data.tags.includes("t1"), at.data.tags.includes("t1", 2), at.data.tags.indexOf("u1"),
    at.data.tags.lastIndexOf("post"), at.data.tags.lastIndexOf("u1", 1), at.data.tags.includes(),
    // Borrowed for another list, and with a `this` for the callback.
    list.filter.call([1, 2, 3], (x) => x > 1), list.includes.call([7], 7), list.map.call("ab", (c) => c + c),
    list.map(function () { return this.k; }, { k: 1 }),
    list[0].page === list[0].page, list[0].page === list[1].page,
  ];
};
export default {
  wrapped: (list) => JSON.stringify(probe(list)),
  plain: (list) => JSON.stringify(probe(JSON.parse(JSON.stringify(list)))),
};
"#,
    );
    let coll = items(3);
    let args = std::slice::from_ref(&coll);
    assert_eq!(s.json("wrapped", args), s.json("plain", args));
}

/// Each way a filter can write to an item it reached through a list method or a kept `page`.
#[test]
fn a_write_to_an_item_is_refused_however_it_is_reached() {
    const WRITES: &[&str] = &[
        "l.filter((i) => { i.x = 1; return true; })",
        "l.filter(() => true)[0].x = 1",
        "l.map((i) => i)[0].x = 1",
        "l.forEach((i) => { delete i.url; })",
        "l.find(() => true).data.x = 1",
        "l.some((i) => { i.data.tags.push('z'); })",
        "l.every((i) => Object.defineProperty(i, 'x', { value: 1 }))",
        "l.forEach((i, n, all) => { all[n] = 0; })",
        "l.filter((i) => i.data.page.url).forEach((i) => { i.data.page.url = 'x'; })",
        "l[0].page.url; l[0].page.url = 'x'",
        "l[0].data.tags.includes('post') && l[0].data.tags.sort()",
        "try { l[0].page.x = 1; } catch {}",
    ];
    let Some(node) = node() else { return };
    let mut body = String::from(
        "export default {\n  url: (l) => l.map((i) => i.page.url + i.data.page.url + i.data.tags.length).join(),\n",
    );
    for (n, w) in WRITES.iter().enumerate() {
        body.push_str(&format!("  w{n}(l) {{ {w}; return 1; }},\n"));
    }
    body.push_str("};\n");
    let mut s = site(&node, &body);
    let coll = items(3);
    let args = std::slice::from_ref(&coll);
    let before = s.json("url", args);
    for (n, code) in WRITES.iter().enumerate() {
        match s.call(&format!("w{n}"), args) {
            JsResult::Refused(r) => {
                assert!(
                    r.why.contains("changes the data it is given"),
                    "{code}: {}",
                    r.why
                )
            }
            other => panic!("{code}: {other:?}"),
        }
        // The next call sees the values as they were, the kept `page` too.
        assert_eq!(s.json("url", args), before, "after {code}");
    }
}

/// A list Brrrty holds in more than one place is kept by the worker under an id, as every
/// collection is; the second handle is what makes it so.
fn kept(n: usize) -> (Value, Value) {
    let v = items(n);
    (v.clone(), v)
}

/// Where every file is strict, a kept collection's items are read with no trap at all.
/// About 3.4 times a plain list's time, and 34 before; a bound of 5 failed once on a busy machine.
/// Each sample is one call, and there are many: other tests run beside this one, and on a busy
/// machine a sample of twenty calls is rarely run without a pause. The best of twelve such samples
/// read 2 to 22 times on macOS where the best single calls read 3.1 every time.
#[test]
fn a_kept_collection_is_read_like_a_plain_list() {
    let Some(node) = node() else { return };
    if !node.load_hooks {
        return;
    }
    let mut s = site(
        &node,
        r#"
const pick = (coll, url) => coll.filter((i) => {
  let n = 0;
  for (let k = 0; k < 10; k++) if (i.url === url || (i.data && i.data.nav) || i.data.title === url) n++;
  return n > 0;
});
let plain;
const time = (f) => { const t = performance.now(); f(); return performance.now() - t; };
export default {
  ratio(coll) {
    plain ??= JSON.parse(JSON.stringify(coll));
    let a = Infinity, b = Infinity;
    for (let n = 0; n < 240; n++) {
      a = Math.min(a, time(() => pick(coll, "/p1/")));
      b = Math.min(b, time(() => pick(plain, "/p1/")));
    }
    return a / b;
  },
};
"#,
    );
    let (coll, _held) = kept(3000);
    let Value::Number(ratio) = s.json("ratio", &[coll]) else {
        panic!("not a number")
    };
    eprintln!("kept ratio {ratio}");
    assert!(ratio < 12.0, "{ratio} times a plain list's time");
}

/// What a kept collection's items look like to a function: as a plain list's.
#[test]
fn a_kept_collection_looks_like_a_plain_list() {
    let Some(node) = node() else { return };
    let mut s = site(
        &node,
        r#"
import util from "node:util";
const probe = (list) => [
  list, Object.keys(list[0]), { ...list[1] }, Object.entries(list[2]).length, "url" in list[0],
  list.slice(1).concat(list[0]).map((i) => i.url), [...list].reverse()[0].data.title,
  Object.create(list[0]).data.title, Object.create(list[0]).url, list[0] instanceof Object,
  structuredClone(list[0]), structuredClone(list).length,
  util.inspect(list[0], { depth: 9 }), util.inspect({ a: list[0], b: [list[1]] }, { depth: 9 }), util.format("%o", "x"),
];
export default {
  wrapped: (list) => JSON.stringify(probe(list)),
  plain: (list) => JSON.stringify(probe(JSON.parse(JSON.stringify(list)))),
};
"#,
    );
    let (coll, _held) = kept(3);
    let args = std::slice::from_ref(&coll);
    assert_eq!(s.json("wrapped", args), s.json("plain", args));
    assert_eq!(s.w.verify(), JsResult::Ok(()));
}

/// An item is one object wherever it is reached from, in every call.
#[test]
fn a_kept_collections_items_are_the_same_objects_in_every_call() {
    let Some(node) = node() else { return };
    let mut s = site(
        &node,
        r#"
const seen = new Set();
export default {
  first(list) { for (const i of list) seen.add(i).add(i.data).add(i.page).add(list); return seen.size; },
  again(o) { return [seen.has(o.list), o.list.every((i) => seen.has(i) && seen.has(i.data) && seen.has(i.page))].join(); },
};
"#,
    );
    let (coll, _held) = kept(3);
    let args = std::slice::from_ref(&coll);
    assert_eq!(s.json("first", args), Value::Number(10.0));
    let holder = Value::Object(std::sync::Arc::new(
        [("list".to_string(), coll.clone())].into_iter().collect(),
    ));
    assert_eq!(
        s.json("again", &[holder]),
        Value::String("true,true".into())
    );
}

/// A write to a kept collection never passes unseen: the call is refused, or the build is sent
/// back to run with every write trapped, whatever the site's code catches.
#[test]
fn a_write_to_a_kept_collection_never_passes() {
    const WRITES: &[&str] = &[
        "l[0].url = 'x'",
        "l[0].x = 1",
        "delete l[0].url",
        "l[0].data = {}",
        "l[0].page = {}",
        "Object.create(l[0]).data = {}",
        "l[0].data.title = 'x'",
        "l[0].page.url = 'x'",
        "l[0].data.tags.push('x')",
        "l.sort(() => 1)",
        "l.reverse()",
        "l.length = 0",
        "l.push(1)",
        "l.splice(0, 1)",
        "Object.assign(l[0], { x: 1 })",
        "Object.defineProperty(l[0], 'x', { value: 1 })",
        "Reflect.set(l[0], 'url', 'x')",
        "Reflect.set({}, 'url', 'x', l[0])",
        "Reflect.defineProperty(l[0], 'url', { value: 'x' })",
        "Reflect.deleteProperty(l[0], 'url')",
        "Reflect.setPrototypeOf(l[0], null)",
        "l[0].__defineGetter__('url', () => 'x')",
        // Not a write, but it would show the stand-in.
        "Object.getOwnPropertyDescriptor(l[0], 'data').get",
        "Object.isFrozen(l[0])",
    ];
    // What only a stand-in stops or shows, and there are none without module load hooks. There a
    // property a call adds to an item is that call's own, and a reorder is followed: the call
    // passes, the build is told, and refuses what reads either (`brrrty`'s js_item_writes.rs).
    const ONLY_STAND_INS: &[&str] = &[
        "l[0].x = 1",
        "Object.assign(l[0], { x: 1 })",
        "l.sort(() => 1)",
        "Object.getOwnPropertyDescriptor(l[0], 'data').get",
        "Object.isFrozen(l[0])",
    ];
    let Some(node) = node() else { return };
    std::thread::scope(|sc| {
        for lane in 0..4 {
            let node = &node;
            sc.spawn(move || {
                for code in WRITES.iter().skip(lane).step_by(4) {
                    if !node.load_hooks && ONLY_STAND_INS.contains(code) {
                        continue;
                    }
                    for code in [code.to_string(), format!("try {{ {code}; }} catch {{}}")] {
                        let mut s = site(
                            node,
                            &format!("export default {{ w(l) {{ {code}; return 1; }} }};"),
                        );
                        let (coll, _held) = kept(3);
                        let r = s.call("w", &[coll]);
                        assert!(
                            !matches!(r, JsResult::Ok(_)) || s.w.verify() != JsResult::Ok(()),
                            "{code}: {r:?}"
                        );
                    }
                }
            });
        }
    });
}

/// Every function JavaScript has for looking at an object or changing it, called on a kept
/// collection's item: it answers as for a plain object, or the build is sent back. The list is
/// the engine's own, so a function a later Node adds is asked too.
#[test]
fn no_builtin_tells_a_kept_item_from_a_plain_one() {
    const NAMES: &str = r#"[
  ...Object.getOwnPropertyNames(Object).filter((n) => typeof Object[n] === "function").map((n) => ["Object", n]),
  ...Object.getOwnPropertyNames(Reflect).filter((n) => typeof Reflect[n] === "function").map((n) => ["Reflect", n]),
  ...Object.getOwnPropertyNames(Object.prototype).filter((n) => n !== "constructor" && n !== "__proto__").map((n) => ["proto", n]),
]"#;
    let Some(node) = node() else { return };
    let source = format!(
        r#"
const names = {NAMES};
const show = (v) => {{
  if (typeof v === "function") return "function";
  if (v !== null && typeof v === "object") return "object " + Object.keys(v).join();
  return String(v);
}};
const ask = (item, [where, name], key) => {{
  try {{
    if (where === "proto") return show(item[name](key));
    return show((where === "Object" ? Object : Reflect)[name](item, key));
  }} catch (e) {{
    return "throws " + e.name;
  }}
}};
export default {{
  count: () => names.length,
  name: (n) => names[n].join("."),
  item: (l, n, key) => ask(l[0], names[n], key),
  plain: (l, n, key) => ask(JSON.parse(JSON.stringify(l[0])), names[n], key),
}};
"#
    );
    let Value::Number(count) = site(&node, &source).json("count", &[]) else {
        panic!("not a number")
    };
    let count = count as usize;
    assert!(count > 30, "{count}");
    std::thread::scope(|sc| {
        for lane in 0..4 {
            let (node, source) = (&node, &source);
            sc.spawn(move || {
                for n in (lane..count).step_by(4) {
                    // One key held as an object, one as a text.
                    for key in ["data", "url"] {
                        let mut s = site(node, source);
                        let (coll, _held) = kept(2);
                        let at = Value::Number(n as f64);
                        let name = s.json("name", std::slice::from_ref(&at));
                        let args = [coll, at, Value::String(key.into())];
                        let plain = s.json("plain", &args);
                        let r = s.call("item", &args);
                        let JsResult::Ok(got) = r else { continue };
                        assert!(
                            got.value == plain || s.w.verify() != JsResult::Ok(()),
                            "{name:?} of `{key}`: {:?}, a plain item gives {plain:?}",
                            got.value
                        );
                    }
                }
            });
        }
    });
}
