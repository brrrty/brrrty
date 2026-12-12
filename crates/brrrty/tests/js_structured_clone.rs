//! `structuredClone` of page data in a JS template: 11ty clones plain data fine.

use std::fs;
use std::process::Command;

#[test]
fn structured_clone_of_paginated_alias_in_js_template() {
    if Command::new("node").arg("--version").output().is_err() {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node");
        eprintln!("skipped: no node on PATH");
        return;
    }
    let t = tempfile::tempdir().unwrap();
    let files = [
        ("package.json", r#"{"name":"fx","private":true}"#),
        (
            ".eleventy.js",
            "module.exports = c => ({ dir: { input: 'site', output: 'dist' } });",
        ),
        (
            "site/_data/lexicons.js",
            "module.exports = [ { id: 'a.b', type: 'object', object: { ex: ['x'] } }, { id: 'c.d', type: 'record', object: {} } ];",
        ),
        (
            "site/_includes/lex.11ty.js",
            "module.exports = class { data(){ return { permalink: d => `/lex/${d.lex.id}.json` }; } render(d){ return JSON.stringify(structuredClone(d.lex)); } };",
        ),
        (
            "site/lexicon.md",
            "---\nlayout: lex.11ty.js\npagination: { data: lexicons, size: 1, alias: lex }\n---\n",
        ),
    ];
    for (rel, body) in files {
        let p = t.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }
    let init = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .args(["init", "-y"])
        .output()
        .unwrap();
    assert!(init.status.success());
    let out = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .args(["--output", "out"])
        .env_remove("BRRRTY_NODE")
        .output()
        .unwrap();
    let log = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.status.success(), "{log}");
    assert_eq!(
        fs::read_to_string(t.path().join("out/lex/a.b.json")).unwrap(),
        r#"{"id":"a.b","type":"object","object":{"ex":["x"]}}"#
    );
    assert_eq!(
        fs::read_to_string(t.path().join("out/lex/c.d.json")).unwrap(),
        r#"{"id":"c.d","type":"record","object":{}}"#
    );
}

// A view inside a Map, a Set or a class instance: Node clones the data inside
// them, so 11ty does too.
#[test]
fn structured_clone_of_data_inside_map_set_and_instance() {
    if Command::new("node").arg("--version").output().is_err() {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node");
        eprintln!("skipped: no node on PATH");
        return;
    }
    let t = tempfile::tempdir().unwrap();
    let files = [
        ("package.json", r#"{"name":"fx","private":true}"#),
        (
            ".eleventy.js",
            "module.exports = c => ({ dir: { input: 'site', output: 'dist' } });",
        ),
        (
            "site/_data/things.js",
            "module.exports = [ { id: 'a', list: [1, , 3] } ];",
        ),
        (
            "site/_includes/t.11ty.js",
            "class Box { constructor(v){ this.v = v; } }\nmodule.exports = class { data(){ return { permalink: d => `/t/${d.thing.id}.json` }; } render(d){ const m = structuredClone(new Map([['k', d.thing]])); const s = structuredClone(new Set([d.thing])); const b = structuredClone(new Box(d.thing)); const l = structuredClone([[1, , 3], d.thing])[0]; return JSON.stringify({ map: m.get('k'), set: [...s], box: b, hole: 1 in l, proto: Object.getPrototypeOf(b) === Object.prototype }); } };",
        ),
        (
            "site/t.md",
            "---\nlayout: t.11ty.js\npagination: { data: things, size: 1, alias: thing }\n---\n",
        ),
    ];
    for (rel, body) in files {
        let p = t.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }
    let init = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .args(["init", "-y"])
        .output()
        .unwrap();
    assert!(init.status.success());
    let out = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .args(["--output", "out"])
        .env_remove("BRRRTY_NODE")
        .output()
        .unwrap();
    let log = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.status.success(), "{log}");
    // What Node writes for the same script with plain objects.
    assert_eq!(
        fs::read_to_string(t.path().join("out/t/a.json")).unwrap(),
        r#"{"map":{"id":"a","list":[1,null,3]},"set":[{"id":"a","list":[1,null,3]}],"box":{"v":{"id":"a","list":[1,null,3]}},"hole":false,"proto":true}"#
    );
}
