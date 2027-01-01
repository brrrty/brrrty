//! The worker's JavaScript twins of 11ty's `url`, `slug` and `slugify` filters give what Brrrty's
//! Rust ones give, on the same inputs, so a template gets the same text whichever runs.

use std::fs;

use brrrty_js::runtime::{JsResult, JsRuntime, Twins};
use brrrty_js::{FilterEnv, Tz, Value, eleventy_filters_with};
use brrrty_node::{RunMode, Worker, find_node};

mod watch;

fn inputs() -> Vec<String> {
    let mut v: Vec<String> = [
        "",
        " ",
        "Hello World",
        "  padded  out  ",
        "It's a dog's life",
        "don't",
        "it's",
        "Ünï cödé",
        "ß straße",
        "Ǆ ǅ",
        "CamelCaseWord",
        "a--b",
        "-lead-",
        "a_b c",
        "100% & more < > |",
        "你好 世界",
        "😀 emoji",
        "tab\there",
        "e\u{301}",
        "ﬁ ligature",
        "a.b/c",
        "x$y",
        "🙂",
        "♥ love",
        "Ⅷ",
        "İ",
        "/",
        "//",
        "/a/",
        "/a/b",
        "a/b",
        "../x",
        "./x",
        "/a/../b",
        "https://example.com/x",
        "mailto:a@b.c",
        "//cdn.example.com/x",
        "/docs/",
        "/docs",
        "docs",
        "/a b/",
        "?q=1",
        "#top",
        "/a//b///",
        "x:y",
        "http:/x",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    // Every character in the tables' ranges, alone and between letters.
    for c in (0x20u32..0x2200)
        .chain(0xfb00..0xfb10)
        .chain(0xff00..0xff60)
    {
        if let Some(c) = char::from_u32(c) {
            v.push(c.to_string());
            v.push(format!("a{c}b"));
        }
    }
    v
}

#[test]
fn the_workers_url_slug_and_slugify_give_what_brrrtys_give() {
    watch::started();
    let Ok(node) = find_node(None) else {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node");
        return;
    };
    for prefix in [None, Some("/docs/"), Some("/a/b")] {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("f.11ty.js"),
            // Stands in for a Node with a newer Unicode than the tables (U+0558 is a diacritic
            // from Unicode 18 on): the twins must go by the tables, not by the engine.
            r#"const replace = RegExp.prototype[Symbol.replace];
            RegExp.prototype[Symbol.replace] = function (s, by) {
              if (this.source === "\\p{Diacritic}") s = String(s).replaceAll("\u0558", "");
              return replace.call(this, s, by);
            };
            module.exports = function (d) { return JSON.stringify(d.cases.map(([f, ...a]) => { return this[f](...a); })); };"#,
        )
        .unwrap();
        let mut w = Worker::start(&node, dir.path(), RunMode::Build).expect("starts");
        let JsResult::Ok(()) = w.set_argument(&Value::from_json(&serde_json::json!({}))) else {
            panic!("argument")
        };
        let names: Vec<String> = ["url", "slug", "slugify"].map(String::from).to_vec();
        let twins = Twins {
            names: names.clone(),
            path_prefix: prefix.unwrap_or("/").to_string(),
        };
        let JsResult::Ok(()) = w.template_setup(&names, &[], &[], &twins) else {
            panic!("setup")
        };
        let JsResult::Ok(l) = w.load_template(&dir.path().join("f.11ty.js"), false) else {
            panic!("load")
        };

        let filters = eleventy_filters_with(prefix);
        let run = |name: &str, args: &[&str]| -> String {
            let (_, f) = filters.iter().find(|(n, _)| *n == name).unwrap();
            let args: Vec<Value> = args.iter().map(|a| Value::String((*a).into())).collect();
            match f(&args[0], &args[1..], &FilterEnv::new(Tz::Local)) {
                Ok(Value::String(s)) => s.to_string(),
                Ok(other) => panic!("{other:?}"),
                Err(why) => panic!("{name}({args:?}): {why}"),
            }
        };
        let mut cases: Vec<(&str, Vec<String>)> = Vec::new();
        for i in inputs() {
            for f in ["url", "slug", "slugify"] {
                cases.push((f, vec![i.clone()]));
            }
            cases.push(("url", vec![i.clone(), "/p/".to_string()]));
        }
        let data = Value::from_json(&serde_json::json!({
            "cases": cases.iter().map(|(f, a)| {
                let mut row = vec![serde_json::json!(f)];
                row.extend(a.iter().map(|s| serde_json::json!(s)));
                row
            }).collect::<Vec<_>>()
        }));
        let mut refuse = |n: &str, _: &[Value]| -> Result<Value, String> {
            Err(format!("asked Brrrty for {n}"))
        };
        let r = match w.render(l.id, &data, None, &[], &mut refuse) {
            JsResult::Ok(r) => r,
            other => panic!("render: {other:?}"),
        };
        let Value::String(got) = r.value else {
            panic!("not text")
        };
        let got: Vec<String> = serde_json::from_str(&got).unwrap();
        assert_eq!(got.len(), cases.len());
        for ((f, a), got) in cases.iter().zip(got) {
            let args: Vec<&str> = a.iter().map(String::as_str).collect();
            assert_eq!(got, run(f, &args), "{f}({a:?}) with pathPrefix {prefix:?}");
        }
    }
}

/// `worker/twin_tables.mjs` is the tables in brrrty-js, as `tools/gen-twin-tables.mjs` writes it.
#[test]
fn the_twin_tables_are_current() {
    if find_node(None).is_err() {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node");
        return;
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let out = std::process::Command::new("node")
        .arg("tools/gen-twin-tables.mjs")
        .current_dir(root)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let have = fs::read_to_string(root.join("src/worker/twin_tables.mjs")).unwrap();
    assert!(
        String::from_utf8(out.stdout).unwrap() == have,
        "run `node tools/gen-twin-tables.mjs > src/worker/twin_tables.mjs` in crates/brrrty-node"
    );
}
