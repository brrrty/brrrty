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
    // The best of a few, so a pause on a busy machine doesn't count.
    let a = Infinity, b = Infinity;
    for (let n = 0; n < 8; n++) {
      a = Math.min(a, time(() => related(coll, "/p1/", own)));
      b = Math.min(b, time(() => { for (let k = 0; k < 10; k++) related(plain, "/p1/", own); }) / 10);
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
    assert!(ratio < 30.0, "{ratio} times a plain list's time");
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
