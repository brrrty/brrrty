//! jsdom builds each of a window's interfaces anew for every window, some 180 classes, and a page's
//! HTML needs few of them. The order check's Nodes put off each until something reads it. The build's
//! own Node leaves jsdom as it is, so a function that could tell the two apart fails the check.

use std::collections::HashMap;
use std::fs;
use std::process::Command;

fn has_node() -> bool {
    let ok = Command::new("node").arg("--version").output().is_ok();
    if !ok {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node");
        eprintln!("skipped: no node on PATH");
    }
    ok
}

/// One interface as jsdom's generated files have it. It says so when it is installed.
fn interface(name: &str, parent: Option<&str>, more: &str) -> String {
    let extends = parent.map_or(String::new(), |p| format!("extends globalObject.{p} "));
    let reads = parent.map_or(String::new(), |p| format!("require(\"./{p}.js\");\n"));
    format!(
        r#""use strict";
const utils = require("./utils.js");
{reads}const interfaceName = "{name}";
exports.create = (globalObject) => Object.create(globalObject[utils.ctorRegistrySymbol][interfaceName].prototype);
exports.install = (globalObject, globalNames) => {{
  if (!globalNames.includes("Window")) return;
  process.stderr.write(`\ninstalled ${{process.pid}} ${{interfaceName}}\n`);
  const ctorRegistry = utils.initCtorRegistry(globalObject);
  class {name} {extends}{{ get kind() {{ return interfaceName; }} }}
  Object.defineProperties({name}.prototype, {{ kind: {{ enumerable: true }}, [Symbol.toStringTag]: {{ value: interfaceName, configurable: true }} }});
  ctorRegistry[interfaceName] = {name};
  Object.defineProperty(globalObject, interfaceName, {{ configurable: true, writable: true, value: {name} }});
{more}}};
"#
    )
}

const UTILS: &str = r#""use strict";
const ctorRegistrySymbol = Symbol.for("[webidl2js] constructor registry");
exports.ctorRegistrySymbol = ctorRegistrySymbol;
exports.initCtorRegistry = (globalObject) => (globalObject[ctorRegistrySymbol] ??= Object.create(null));
"#;

const INTERFACES: &str = r#""use strict";
const generatedInterfaces = {
  EventTarget: require("./generated/EventTarget.js"),
  Node: require("./generated/Node.js"),
  Element: require("./generated/Element.js"),
  ImageElement: require("./generated/ImageElement.js"),
  Rare: require("./generated/Rare.js"),
  Rarer: require("./generated/Rarer.js"),
};
exports.installInterfaces = (window, globalNames) => {
  for (const generatedInterface of Object.values(generatedInterfaces)) generatedInterface.install(window, globalNames);
  Object.defineProperty(window, "HTMLDocument", { configurable: true, writable: true, value: window.Node });
};
exports.getInterfaceWrapper = (name) => generatedInterfaces[name];
"#;

const API: &str = r#""use strict";
const { installInterfaces, getInterfaceWrapper } = require("./jsdom/living/interfaces.js");
exports.JSDOM = class {
  constructor(vm) {
    const window = {};
    window._globalObject = window;
    window._globalProxy = vm ? { window } : window;
    installInterfaces(window, ["Window"]);
    this.window = window;
    this.element = getInterfaceWrapper("Element").create(window);
  }
};
"#;

/// Builds a site of ten pages, each of which prints what `look` makes of a window of its own.
fn build(look: &str) -> (bool, String, Vec<String>) {
    let t = tempfile::tempdir().unwrap();
    let config = format!(
        "const {{ JSDOM }} = require(\"jsdom\");\nconst look = {look};\nmodule.exports = (c) => {{\n  c.addFilter(\"look\", (s) => {{ const seen = look(new JSDOM(false), s, JSDOM); return JSON.stringify(seen); }});\n  return {{ dir: {{ input: \"src\" }} }};\n}};\n"
    );
    let dom = "node_modules/jsdom/lib";
    let made = |name: &str| format!("{dom}/jsdom/living/generated/{name}.js");
    let image = "  const Image = function () { return exports.create(globalObject); };\n  Object.defineProperty(globalObject, \"Image\", { configurable: true, writable: true, value: Image });\n";
    let mut files = vec![
        (
            "brrrty.config.rhai".into(),
            "config.set_js_config(\"node\");\n".into(),
        ),
        ("eleventy.config.js".into(), config),
        ("package.json".into(), "{\"type\":\"commonjs\"}".into()),
        (
            "node_modules/jsdom/package.json".into(),
            "{\"name\":\"jsdom\",\"version\":\"25.0.1\",\"main\":\"lib/api.js\"}".into(),
        ),
        (format!("{dom}/api.js"), API.to_string()),
        (
            format!("{dom}/jsdom/living/interfaces.js"),
            INTERFACES.to_string(),
        ),
        (made("utils"), UTILS.to_string()),
        (made("EventTarget"), interface("EventTarget", None, "")),
        (made("Node"), interface("Node", Some("EventTarget"), "")),
        (made("Element"), interface("Element", Some("Node"), "")),
        (
            made("ImageElement"),
            interface("ImageElement", Some("Element"), image),
        ),
        (made("Rare"), interface("Rare", None, "")),
        (made("Rarer"), interface("Rarer", Some("Rare"), "")),
    ];
    for i in 0..10 {
        files.push((
            format!("src/p{i}.njk"),
            format!("{{{{ 'p{i}' | look | safe }}}}"),
        ));
    }
    for (rel, body) in files {
        let p = t.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }
    let out = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .arg("build")
        .env_remove("BRRRTY_NODE")
        .output()
        .expect("run brrrty");
    let pages = (0..10)
        .map(|i| fs::read_to_string(t.path().join(format!("_site/p{i}/index.html"))))
        .map(Result::unwrap_or_default)
        .collect();
    let err = String::from_utf8_lossy(&out.stderr).into_owned();
    (out.status.success(), err, pages)
}

/// How often each Node installed `name`, the most first.
fn installs(err: &str, name: &str) -> Vec<usize> {
    let mut by: HashMap<&str, usize> = HashMap::new();
    for l in err.lines().filter_map(|l| l.strip_prefix("installed ")) {
        let (pid, what) = l.split_once(' ').unwrap();
        *by.entry(pid).or_default() += usize::from(what == name);
    }
    let mut counts: Vec<usize> = by.into_values().collect();
    counts.sort_unstable_by(|a, b| b.cmp(a));
    counts
}

#[test]
fn the_check_installs_only_what_a_window_is_asked_for() {
    if !has_node() {
        return;
    }
    let (built, err, pages) = build("(dom, s) => [s, dom.element.kind]");
    assert!(built, "{err}");
    assert_eq!(pages[3], "[\"p3\",\"Element\"]");
    // The build's own Node and the check's two. In those, the first window shows what there is.
    assert_eq!(installs(&err, "Rarer"), [10, 1, 1], "{err}");
    assert_eq!(installs(&err, "ImageElement"), [10, 1, 1], "{err}");
    assert_eq!(installs(&err, "Element"), [10, 10, 10], "{err}");
    assert_eq!(installs(&err, "EventTarget"), [10, 10, 10], "{err}");
}

/// The check compares what the build's untouched windows gave with what its own give.
#[test]
fn a_window_is_the_same_to_the_sites_code() {
    if !has_node() {
        return;
    }
    for look in [
        // Its keys in their order, and what is behind them.
        "({ window: w }) => [Object.getOwnPropertyNames(w), 'Rarer' in w, Object.keys(w), Object.getOwnPropertyNames(w).map((k) => typeof w[k])]",
        // One class is the parent of another, whichever is read first.
        "({ window: w }) => [Object.getPrototypeOf(w.Rarer) === w.Rare, new w.ImageElement() instanceof w.Node, w.HTMLDocument === w.Node]",
        "({ window: w, element }) => [element instanceof w.Element, element.constructor === w.Element, String(new w.Rarer()), new w.Image().kind]",
        // The site puts its own in: what jsdom made before keeps its parent.
        "({ window: w }) => { w.Rare = class Own {}; w.Extra = 1; return [w.Rare.name, Object.getPrototypeOf(w.Rarer).name, new w.Rarer().kind, Object.getOwnPropertyNames(w)]; }",
        "({ window: w }) => { delete w.Rare; return ['Rare' in w, new w.Rarer().kind]; }",
        "({ window: w }) => { const g = {}; for (const k of Object.getOwnPropertyNames(w)) g[k] = w[k]; return new g.Rarer().kind; }",
        // A window with a realm of its own is left alone.
        "(dom, s, JSDOM) => Object.getOwnPropertyNames(new JSDOM(true).window)",
    ] {
        let (built, err, pages) = build(look);
        assert!(built, "{look}: {err}");
        assert!(pages[9].len() > 4, "{look}: {pages:?}");
    }
}
