//! Loading the site's 11ty config in Node against a recording
//! `eleventyConfig`.

use std::fs;

use brrrty_js::Value;
use brrrty_js::runtime::{JsResult, JsRuntime, PathPart};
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

fn site(files: &[(&str, &str)]) -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    for (rel, body) in files {
        let p = t.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }
    t
}

fn get<'a>(v: &'a Value, k: &str) -> &'a Value {
    match v {
        Value::Object(o) => o.get(k).unwrap_or_else(|| panic!("no `{k}` in {v:?}")),
        other => panic!("not an object: {other:?}"),
    }
}

fn list(v: &Value) -> &[Value] {
    match v {
        Value::Array(a) => a,
        other => panic!("not an array: {other:?}"),
    }
}

fn s(v: &str) -> Value {
    Value::String(v.into())
}

const CONFIG: &str = r#"module.exports = function (eleventyConfig) {
  eleventyConfig.addPassthroughCopy("a").addPassthroughCopy("b");
  require("./_config/filters.js")(eleventyConfig);
  eleventyConfig.setTemplateFormats(["njk", "md"]);
  eleventyConfig.addGlobalData("x", 1);
  eleventyConfig.setSomethingNew(true);
  return { dir: { input: "src" } };
};
"#;

const FILTERS: &str = r#"module.exports = (eleventyConfig) => {
  eleventyConfig.addFilter("upper", function upper(s) { return String(s).toUpperCase(); });
  eleventyConfig.addAsyncFilter("slow", async function slow(s) { return s; });
};
"#;

#[test]
fn the_config_loads_against_a_recorder_and_replies_with_what_it_set() {
    let Some(node) = node() else { return };
    let t = site(&[
        ("eleventy.config.js", CONFIG),
        ("_config/filters.js", FILTERS),
    ]);
    let mut w = Worker::start(&node, t.path(), RunMode::Build).expect("starts");
    let d = match w.load_config(&t.path().join("eleventy.config.js")) {
        JsResult::Ok(d) => d,
        other => panic!("{other:?}"),
    };
    let v = &d.value;
    let values = get(v, "values");
    let copies: Vec<&Value> = list(get(values, "passthroughCopy"))
        .iter()
        .map(|c| get(c, "input"))
        .collect();
    assert_eq!(copies, [&s("a"), &s("b")]);
    let formats = get(values, "templateFormats");
    assert_eq!(get(formats, "got"), &s("list"));
    assert_eq!(
        get(formats, "list"),
        &Value::Array(vec![s("njk"), s("md")].into())
    );
    assert_eq!(get(get(values, "globalData"), "x"), &Value::Number(1.0));
    let dir = get(get(v, "returned"), "dir");
    assert_eq!(get(dir, "input"), &s("src"));

    let funcs = list(get(v, "functions"));
    let names: Vec<&Value> = funcs.iter().map(|f| get(f, "name")).collect();
    assert_eq!(names, [&s("upper"), &s("slow")]);
    assert_eq!(get(&funcs[0], "kind"), &s("filter"));
    assert_eq!(get(&funcs[1], "async"), &Value::Bool(true));
    // Each function is a handle, at `functions[i].fn`. With no event handler, the runner for one
    // a page's call may add comes apart from them.
    assert_eq!(d.functions.len(), 3);
    assert_eq!(d.functions[2].0, vec![PathPart::Key("lateEvents".into())]);
    assert_eq!(
        d.functions[0].0,
        vec![
            PathPart::Key("functions".into()),
            PathPart::Index(0),
            PathPart::Key("fn".into())
        ]
    );

    let un = list(get(v, "unsupported"));
    assert_eq!(un.len(), 1);
    assert_eq!(get(&un[0], "method"), &s("setSomethingNew"));
    assert_eq!(get(&un[0], "at"), &s("eleventy.config.js:6"));
}

#[test]
fn a_config_that_throws_refuses_with_the_file_and_line() {
    let Some(node) = node() else { return };
    let t = site(&[(
        "eleventy.config.js",
        "module.exports = function (eleventyConfig) {\n  eleventyConfig.addGlobalData(\"x\", 1);\n  throw new Error(\"boom\");\n};\n",
    )]);
    let mut w = Worker::start(&node, t.path(), RunMode::Build).expect("starts");
    match w.load_config(&t.path().join("eleventy.config.js")) {
        JsResult::Thrown(e) => {
            assert_eq!(e.message, "boom");
            assert_eq!(e.line, Some(3));
            assert!(
                e.file
                    .as_ref()
                    .is_some_and(|f| f.ends_with("eleventy.config.js")),
                "{:?}",
                e.file
            );
        }
        other => panic!("{other:?}"),
    }
}

/// 11ty's `processPlugins` runs after the config merged, with `userConfig.pathPrefix` set to
/// the merged `pathPrefix` (default `/`), so plugins like HtmlBasePlugin see a string.
#[test]
fn plugins_see_the_merged_path_prefix() {
    let Some(node) = node() else { return };
    for (returned, want) in [("{}", "/"), (r#"{ pathPrefix: "/blog/" }"#, "/blog/")] {
        let cfg = format!(
            "module.exports = (c) => {{\n  c.addPlugin((p) => {{\n    if (p.pathPrefix === undefined) throw new Error(\"The `baseHref` option is required\");\n    p.addGlobalData(\"seen\", p.pathPrefix);\n  }});\n  return {returned};\n}};\n"
        );
        let t = site(&[("eleventy.config.js", &cfg)]);
        let mut w = Worker::start(&node, t.path(), RunMode::Build).expect("starts");
        let d = match w.load_config(&t.path().join("eleventy.config.js")) {
            JsResult::Ok(d) => d,
            other => panic!("{other:?}"),
        };
        let seen = get(get(&d.value, "values"), "globalData");
        assert_eq!(get(seen, "seen"), &s(want));
    }
}

/// 11ty's `processPlugins` also sets `userConfig.dir` to the merged `dir` (defaults plus the
/// returned and exported `dir`), so plugins can read `dir.output` and `dir.input`.
#[test]
fn plugins_see_the_merged_dir() {
    let Some(node) = node() else { return };
    for (returned, want_out, want_in) in [
        ("{}", "_site", "."),
        (
            r#"{ dir: { input: "src", output: "dist" } }"#,
            "dist",
            "src",
        ),
    ] {
        let cfg = format!(
            "module.exports = (c) => {{\n  c.addPlugin((p) => {{\n    p.addGlobalData(\"out\", p.dir.output);\n    p.addGlobalData(\"inp\", p.dir.input);\n  }});\n  return {returned};\n}};\n"
        );
        let t = site(&[("eleventy.config.js", &cfg)]);
        let mut w = Worker::start(&node, t.path(), RunMode::Build).expect("starts");
        let d = match w.load_config(&t.path().join("eleventy.config.js")) {
            JsResult::Ok(d) => d,
            other => panic!("{other:?}"),
        };
        let seen = get(get(&d.value, "values"), "globalData");
        assert_eq!(get(seen, "out"), &s(want_out));
        assert_eq!(get(seen, "inp"), &s(want_in));
    }
}

/// `setOutputDirectory` and friends never reach `userConfig.dir` in 11ty: a plugin sees the
/// defaults plus the returned `dir` only.
#[test]
fn set_directory_calls_do_not_leak_into_dir() {
    let Some(node) = node() else { return };
    let cfg = "module.exports = (c) => {\n  c.setOutputDirectory(\"dist\");\n  c.setLayoutsDirectory(\"lay\");\n  c.addPlugin((p) => {\n    p.addGlobalData(\"out\", p.dir.output);\n    p.addGlobalData(\"inp\", p.dir.input);\n    p.addGlobalData(\"lay\", String(p.dir.layouts));\n  });\n  return { dir: { input: \"src\" } };\n};\n";
    let t = site(&[("eleventy.config.js", cfg)]);
    let mut w = Worker::start(&node, t.path(), RunMode::Build).expect("starts");
    let d = match w.load_config(&t.path().join("eleventy.config.js")) {
        JsResult::Ok(d) => d,
        other => panic!("{other:?}"),
    };
    let seen = get(get(&d.value, "values"), "globalData");
    assert_eq!(get(seen, "out"), &s("_site"));
    assert_eq!(get(seen, "inp"), &s("src"));
    assert_eq!(get(seen, "lay"), &s("undefined"));
}

/// `eleventyConfig.directories` is 11ty's userspace `Directories`: `./x/` paths, with the
/// set-directory calls, the exported and the returned `dir` all applied.
#[test]
fn plugins_see_the_directories() {
    let Some(node) = node() else { return };
    let plugin = "c.addPlugin((p) => {\n    const d = p.directories;\n    p.addGlobalData(\"seen\", [d.input, d.output, d.data, d.includes, String(d.layouts)].join(\" \"));\n  });";
    for (body, want) in [
        ("return {};", "./ ./_site/ ./_data/ ./_includes/ undefined"),
        (
            "return { dir: { input: \"src\", output: \"dist\" } };",
            "./src/ ./dist/ ./src/_data/ ./src/_includes/ undefined",
        ),
        (
            "c.setOutputDirectory(\"out\"); return {};",
            "./ ./out/ ./_data/ ./_includes/ undefined",
        ),
        (
            "c.setLayoutsDirectory(\"lay\"); return { dir: { input: \"src\" } };",
            "./src/ ./_site/ ./src/_data/ ./src/_includes/ ./src/lay/",
        ),
        (
            "c.setOutputDirectory(\"dist\"); c.setInputDirectory(\"src\"); return { dir: { output: undefined, input: \"\" } };",
            "./src/ ./dist/ ./src/_data/ ./src/_includes/ undefined",
        ),
    ] {
        let (setup, ret) = match body.find("return") {
            Some(i) => body.split_at(i),
            None => (body, ""),
        };
        let cfg = format!("module.exports = (c) => {{\n  {setup}\n  {plugin}\n  {ret}\n}};\n");
        let t = site(&[("eleventy.config.js", &cfg)]);
        let mut w = Worker::start(&node, t.path(), RunMode::Build).expect("starts");
        let d = match w.load_config(&t.path().join("eleventy.config.js")) {
            JsResult::Ok(d) => d,
            other => panic!("{other:?}"),
        };
        let seen = get(get(&d.value, "values"), "globalData");
        assert_eq!(get(seen, "seen"), &s(want), "{body}");
    }
}

/// 11ty's plugins (HtmlBasePlugin, InputPathToUrlTransformPlugin) call
/// `eleventyConfig.htmlTransformer.addUrlTransform(...)`. The recorder must not throw a
/// TypeError there: it records the call as unsupported, so the build refuses by name.
/// `addPosthtmlPlugin` is kept as a function (Brrrty runs it in Node, see below).
#[test]
fn html_transformer_calls_are_recorded_not_thrown() {
    let Some(node) = node() else { return };
    let cfg = "module.exports = (c) => {\n  c.addPlugin((p) => {\n    p.htmlTransformer.addUrlTransform([\"html\"], (u) => u, { priority: -1 });\n    p.htmlTransformer.addPosthtmlPlugin(\"html\", () => {});\n  });\n  return {};\n};\n";
    let t = site(&[("eleventy.config.js", cfg)]);
    let mut w = Worker::start(&node, t.path(), RunMode::Build).expect("starts");
    let d = match w.load_config(&t.path().join("eleventy.config.js")) {
        JsResult::Ok(d) => d,
        other => panic!("{other:?}"),
    };
    let methods: Vec<&Value> = list(get(&d.value, "unsupported"))
        .iter()
        .map(|u| get(u, "method"))
        .collect();
    assert_eq!(methods, [&s("htmlTransformer.addUrlTransform")]);
    // The plugin, and the runner that calls it.
    assert_eq!(list(get(&d.value, "functions")).len(), 2);
}

/// `addPosthtmlPlugin(extensions, fn, options)` is kept with its extensions, priority (11ty's
/// default is 0), name and plugin options, and a sequence number that orders it among the
/// native plugins (`values.nativePlugins`) registered in the same config.
#[test]
fn posthtml_plugins_are_recorded_as_functions() {
    let Some(node) = node() else { return };
    let cfg = r#"function IdAttributePlugin(c, options = {}) {
  const sel = "[id],h1,h2,h3,h4,h5,h6", checkDuplicates = 1;
  c.htmlTransformer.addPosthtmlPlugin("html", () => {}, { name: "x" });
}
module.exports = (c) => {
  c.htmlTransformer.addPosthtmlPlugin("html,css", function first() {}, { priority: 3, name: "first", pluginOptions: { a: 1 } });
  c.addPlugin(IdAttributePlugin);
  c.htmlTransformer.addPosthtmlPlugin("html", function second() {});
  return {};
};
"#;
    let t = site(&[("eleventy.config.js", cfg)]);
    let mut w = Worker::start(&node, t.path(), RunMode::Build).expect("starts");
    let d = match w.load_config(&t.path().join("eleventy.config.js")) {
        JsResult::Ok(d) => d,
        other => panic!("{other:?}"),
    };
    let fns: Vec<&Value> = list(get(&d.value, "functions"))
        .iter()
        .filter(|f| get(f, "kind") == &s("posthtml"))
        .collect();
    assert_eq!(fns.len(), 2, "{:?}", d.value);
    assert!(
        list(get(&d.value, "functions"))
            .iter()
            .any(|f| get(f, "kind") == &s("posthtmlRunner"))
    );
    assert_eq!(get(fns[0], "extensions"), &s("html,css"));
    assert_eq!(get(fns[0], "priority"), &Value::Number(3.0));
    assert_eq!(get(fns[0], "name"), &s("first"));
    assert_eq!(get(get(fns[0], "options"), "a"), &Value::Number(1.0));
    assert_eq!(get(fns[1], "priority"), &Value::Number(0.0));
    assert!(
        list(get(&d.value, "unsupported")).is_empty(),
        "{:?}",
        d.value
    );
    // Calls in the config body run before the queued plugin, as in 11ty.
    let native = list(get(get(&d.value, "values"), "nativeOrder"));
    assert_eq!(get(&native[0], "name"), &s("idattribute"));
    let seq = |v: &Value| match get(v, "seq") {
        Value::Number(n) => *n,
        other => panic!("{other:?}"),
    };
    assert!(seq(fns[0]) < seq(fns[1]) && seq(fns[1]) < seq(&native[0]));
}

/// eleventy-img's `eleventyImageTransformPlugin` checks `"addPosthtmlPlugin" in
/// eleventyConfig.htmlTransformer` and throws "not compatible" when it is false. The
/// recorder must answer `in` for 11ty 3.1.8's `HtmlTransformer` methods, and still record
/// the call.
#[test]
fn html_transformer_answers_the_in_check() {
    let Some(node) = node() else { return };
    let cfg = r#"module.exports = (c) => {
  if (!("addPosthtmlPlugin" in c.htmlTransformer)) {
    throw new Error("`eleventyImageTransformPlugin` is not compatible with this version of Eleventy.");
  }
  if ("nope" in c.htmlTransformer) throw new Error("unknown name reported present");
  c.htmlTransformer.addPosthtmlPlugin("html", () => {});
  return {};
};
"#;
    let t = site(&[("eleventy.config.js", cfg)]);
    let mut w = Worker::start(&node, t.path(), RunMode::Build).expect("starts");
    let d = match w.load_config(&t.path().join("eleventy.config.js")) {
        JsResult::Ok(d) => d,
        other => panic!("{other:?}"),
    };
    let methods: Vec<&Value> = list(get(&d.value, "unsupported"))
        .iter()
        .map(|u| get(u, "method"))
        .collect();
    assert!(methods.is_empty(), "{methods:?}");
}

/// 11ty's `IdAttributePlugin` and `HtmlBasePlugin` with no options are what Brrrty runs
/// natively: the recorder records them by name and doesn't run the JS (whose
/// `htmlTransformer` calls would refuse every page). With options, or for a plugin of the
/// same name that isn't 11ty's, it runs the function as before.
#[test]
fn built_in_plugins_are_recorded_by_name() {
    let Some(node) = node() else { return };
    let cfg = r#"const POSTHTML_PLUGIN_NAME = "11ty/eleventy/id-attribute";
function IdAttributePlugin(c, options = {}) {
  const sel = "[id],h1,h2,h3,h4,h5,h6", checkDuplicates = "error";
  c.htmlTransformer.addPosthtmlPlugin("html", () => {}, { name: POSTHTML_PLUGIN_NAME });
}
function eleventyHtmlBasePlugin(c, options = {}) {
  c.addFilter("addPathPrefixToFullUrl", (u) => u);
  c.htmlTransformer.addUrlTransform(["html"], (u) => u, { priority: -1 });
}
eleventyHtmlBasePlugin.eleventyPackage = "@11ty/eleventy/html-base-plugin";
function TransformPlugin(c, options = {}) {
  c.on("eleventy.contentMap", () => {});
  c.htmlTransformer.addUrlTransform("html", () => { throw new Error("Internal error: contentMap not available for the `pathToUrl` Transform."); });
}
TransformPlugin.eleventyPackage = "@11ty/eleventy/inputpath-to-url-transform-plugin";
function Other(c) {
  c.htmlTransformer.addPosthtmlPlugin("html", () => {});
}
module.exports = (c) => {
  c.addPlugin(IdAttributePlugin);
  c.addPlugin(eleventyHtmlBasePlugin, {});
  c.addPlugin(TransformPlugin);
  c.addPlugin(IdAttributePlugin, { selector: "h2" });
  c.addPlugin(Other);
  return {};
};
"#;
    let t = site(&[("eleventy.config.js", cfg)]);
    let mut w = Worker::start(&node, t.path(), RunMode::Build).expect("starts");
    let d = match w.load_config(&t.path().join("eleventy.config.js")) {
        JsResult::Ok(d) => d,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        list(get(get(&d.value, "values"), "nativePlugins")),
        [s("idattribute"), s("htmlbase"), s("inputpathtourl")]
    );
    let methods: Vec<&Value> = list(get(&d.value, "unsupported"))
        .iter()
        .map(|u| get(u, "method"))
        .collect();
    assert!(methods.is_empty(), "{methods:?}");
    // Only the call with options and the other plugin ran: both kept as functions.
    assert_eq!(list(get(&d.value, "functions")).len(), 3);
}

/// `addPlugin(HtmlBasePlugin, opts())` with options that spell out the plugin's defaults
/// (`baseHref: "/"`, `extensions: "html"`, computed by a helper) is the same plugin as with
/// none, so it is native; any other `baseHref` or option still runs the real plugin.
#[test]
fn html_base_with_default_valued_options_is_native() {
    let Some(node) = node() else { return };
    let cfg = r#"function eleventyHtmlBasePlugin(c, options = {}) {
  c.addFilter("addPathPrefixToFullUrl", (u) => u);
  c.htmlTransformer.addUrlTransform(["html"], (u) => u, { priority: -1 });
}
eleventyHtmlBasePlugin.eleventyPackage = "@11ty/eleventy/html-base-plugin";
const helper = { opts: () => ({ baseHref: "/", extensions: "html" }), other: () => ({ baseHref: "/x/" }) };
module.exports = (c) => {
  c.addPlugin(eleventyHtmlBasePlugin, helper.opts());
  return {};
};
"#;
    let t = site(&[("eleventy.config.js", cfg)]);
    let mut w = Worker::start(&node, t.path(), RunMode::Build).expect("starts");
    let d = match w.load_config(&t.path().join("eleventy.config.js")) {
        JsResult::Ok(d) => d,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        list(get(get(&d.value, "values"), "nativePlugins")),
        [s("htmlbase")]
    );
    let methods: Vec<&Value> = list(get(&d.value, "unsupported"))
        .iter()
        .map(|u| get(u, "method"))
        .collect();
    assert!(methods.is_empty(), "{methods:?}");

    // A different `baseHref` changes the URLs: the real plugin runs and is refused.
    let t = site(&[(
        "eleventy.config.js",
        &cfg.replace("helper.opts()", "helper.other()"),
    )]);
    let mut w = Worker::start(&node, t.path(), RunMode::Build).expect("starts");
    let d = match w.load_config(&t.path().join("eleventy.config.js")) {
        JsResult::Ok(d) => d,
        other => panic!("{other:?}"),
    };
    let methods: Vec<&Value> = list(get(&d.value, "unsupported"))
        .iter()
        .map(|u| get(u, "method"))
        .collect();
    assert_eq!(methods, [&s("htmlTransformer.addUrlTransform")]);
}

/// HtmlBasePlugin is native under any `pathPrefix`; only a `baseHref` that is not the prefix
/// runs the real plugin, whose `addUrlTransform` call is recorded, so the build refuses.
#[test]
fn html_base_is_native_under_a_path_prefix_unless_the_base_href_differs() {
    let Some(node) = node() else { return };
    let cfg = r#"function eleventyHtmlBasePlugin(c, options = {}) {
  c.addFilter("addPathPrefixToFullUrl", (u) => u);
  c.htmlTransformer.addUrlTransform(["html"], (u) => u, { priority: -1 });
}
eleventyHtmlBasePlugin.eleventyPackage = "@11ty/eleventy/html-base-plugin";
module.exports = (c) => {
  c.addPlugin(eleventyHtmlBasePlugin, { baseHref: "/other/" });
  return { pathPrefix: "/blog/" };
};
"#;
    let t = site(&[("eleventy.config.js", cfg)]);
    let mut w = Worker::start(&node, t.path(), RunMode::Build).expect("starts");
    let d = match w.load_config(&t.path().join("eleventy.config.js")) {
        JsResult::Ok(d) => d,
        other => panic!("{other:?}"),
    };
    match get(&d.value, "values") {
        Value::Object(o) => assert!(o.get("nativePlugins").is_none(), "{o:?}"),
        other => panic!("{other:?}"),
    }
    let methods: Vec<&Value> = list(get(&d.value, "unsupported"))
        .iter()
        .map(|u| get(u, "method"))
        .collect();
    assert_eq!(methods, [&s("htmlTransformer.addUrlTransform")]);
}

#[test]
fn html_base_is_native_under_a_path_prefix() {
    let Some(node) = node() else { return };
    let cfg = r#"function eleventyHtmlBasePlugin(c, options = {}) {
  c.addFilter("addPathPrefixToFullUrl", (u) => u);
  c.htmlTransformer.addUrlTransform(["html"], (u) => u, { priority: -1 });
}
eleventyHtmlBasePlugin.eleventyPackage = "@11ty/eleventy/html-base-plugin";
module.exports = (c) => {
  c.addPlugin(eleventyHtmlBasePlugin);
  return { pathPrefix: "/blog/" };
};
"#;
    let t = site(&[("eleventy.config.js", cfg)]);
    let mut w = Worker::start(&node, t.path(), RunMode::Build).expect("starts");
    let d = match w.load_config(&t.path().join("eleventy.config.js")) {
        JsResult::Ok(d) => d,
        other => panic!("{other:?}"),
    };
    let Value::Object(o) = get(&d.value, "values") else {
        panic!("values is not an object");
    };
    assert!(o.get("nativePlugins").is_some(), "{o:?}");
    assert!(list(get(&d.value, "unsupported")).is_empty());
}

/// `eleventyConfig.getFilter(name)` returns the filter a config added, and 11ty's own
/// `slugify` (the one `@11ty/eleventy` resolves), so a plugin that calls it while it
/// loads (eleventy-plugin-rss's feed plugin) doesn't throw "slugifyFilter is not a function".
#[test]
fn get_filter_returns_added_and_built_in_filters() {
    let Some(node) = node() else { return };
    let cfg = r#"module.exports = function (c) {
  c.addFilter("shout", (s) => String(s).toUpperCase());
  c.addPlugin(function plugin(config) {
    const slugify = config.getFilter("slugify");
    config.addGlobalData("slug", slugify("Hello World"));
    config.addGlobalData("shout", config.getFilter("shout")("hi"));
    config.addGlobalData("none", config.getFilter("nope") === undefined);
  });
  return {};
};
"#;
    let t = site(&[
        ("eleventy.config.js", cfg),
        (
            "node_modules/@11ty/eleventy/package.json",
            r#"{"name":"@11ty/eleventy","version":"3.1.8","main":"./src/main.cjs"}"#,
        ),
        (
            "node_modules/@11ty/eleventy/src/main.cjs",
            "module.exports = {};\n",
        ),
        (
            "node_modules/@11ty/eleventy/node_modules/@sindresorhus/slugify/package.json",
            r#"{"name":"@sindresorhus/slugify","type":"module","exports":"./index.js"}"#,
        ),
        (
            "node_modules/@11ty/eleventy/node_modules/@sindresorhus/slugify/index.js",
            "export default (s, o) => String(s).toLowerCase().replace(/\\W+/g, \"-\") + (o && o.decamelize === false ? \"\" : \"!\");\n",
        ),
    ]);
    let mut w = Worker::start(&node, t.path(), RunMode::Build).expect("starts");
    let d = match w.load_config(&t.path().join("eleventy.config.js")) {
        JsResult::Ok(d) => d,
        other => panic!("{other:?}"),
    };
    let data = get(get(&d.value, "values"), "globalData");
    assert_eq!(get(data, "slug"), &s("hello-world"));
    assert_eq!(get(data, "shout"), &s("HI"));
    assert_eq!(get(data, "none"), &Value::Bool(true));
}

/// The JS glob matcher of `getFilteredByGlob` (worker/config.mjs) must agree with the Rust
/// one on every row of the picomatch table in `brrrty-config` (each row is what 11ty's
/// picomatch gave).
#[test]
fn js_glob_matcher_agrees_with_the_picomatch_table() {
    let Some(node) = node() else { return };
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let src = fs::read_to_string(root.join("src/worker/config.mjs")).unwrap();
    let start = src.find("function compileGlob(").expect("compileGlob");
    let last = start
        + src[start..]
            .find("function compileGlob1(")
            .expect("compileGlob1");
    let end = last + src[last..].find("\n}\n").expect("end of compileGlob1") + 3;
    let rows = fs::read_to_string(root.join("../brrrty-core/src/glob_rows.tsv")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let script = format!(
        "{}\nconst fs = require('fs');\nlet bad = [];\nlet n = 0;\nfor (const line of fs.readFileSync(process.argv[2], 'utf8').split('\\n')) {{\n  if (!line) continue;\n  const [p, g, want] = line.split('\\t');\n  n++;\n  let got;\n  try {{ got = compileGlob(g)(p); }} catch (e) {{ got = 'threw: ' + e.message; }}\n  if (got !== (want === 'true')) bad.push(p + ' ' + g + ' -> ' + got);\n}}\nconsole.log(JSON.stringify({{ n, bad }}));\n",
        &src[start..end]
    );
    let script_path = dir.path().join("glob.cjs");
    fs::write(&script_path, script).unwrap();
    let rows_path = dir.path().join("rows.tsv");
    fs::write(&rows_path, &rows).unwrap();
    let out = std::process::Command::new(&node.path)
        .arg(&script_path)
        .arg(&rows_path)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8_lossy(&out.stdout);
    let want_rows = rows.lines().filter(|l| !l.is_empty()).count();
    assert!(text.contains(&format!("\"n\":{want_rows}")), "{text}");
    assert!(text.contains("\"bad\":[]"), "JS matcher disagrees: {text}");
}

#[test]
fn event_handlers_for_a_build_are_kept_and_other_events_are_named_unsupported() {
    let Some(node) = node() else { return };
    let cfg = r#"
module.exports = (c) => {
  c.on("eleventy.before", () => {});
  c.on("afterBuild", () => {});
  c.on("eleventy.beforeWatch", () => {});
  c.on("eleventy.layouts", () => {});
  return {};
};
"#;
    let t = site(&[("eleventy.config.js", cfg)]);
    let file = t.path().join("eleventy.config.js");
    let mut w = Worker::start_for_config(&node.path, t.path(), RunMode::Build, &file)
        .expect("starts")
        .build(true);
    let d = match w.load_config(&t.path().join("eleventy.config.js")) {
        JsResult::Ok(d) => d,
        other => panic!("{other:?}"),
    };
    assert!(
        list(get(&d.value, "functions"))
            .iter()
            .any(|f| get(f, "kind") == &s("eventRunner")),
        "{:?}",
        d.value
    );
    let methods: Vec<&Value> = list(get(&d.value, "unsupported"))
        .iter()
        .map(|u| get(u, "method"))
        .collect();
    assert_eq!(methods, vec![&s("on(eleventy.layouts)")]);
}

/// `eleventyConfig.resolvePlugin(name)` returns 11ty's own bundled plugin, so a plugin that
/// adds it (the RSS plugin does) is recorded by name, not refused.
#[test]
fn resolve_plugin_returns_the_built_in_plugin() {
    let Some(node) = node() else { return };
    let t = site(&[
        (
            "node_modules/@11ty/eleventy/package.json",
            r#"{"name":"@11ty/eleventy","main":"src/Eleventy.js"}"#,
        ),
        (
            "node_modules/@11ty/eleventy/src/Eleventy.js",
            "module.exports = {};",
        ),
        (
            "node_modules/@11ty/eleventy/src/Plugins/HtmlBasePlugin.js",
            r#"module.exports = function eleventyHtmlBasePlugin(c, options = {}) {
  c.addFilter("addPathPrefixToFullUrl", (u) => u);
  c.htmlTransformer.addUrlTransform(["html"], (u) => u, { priority: -1 });
};
module.exports.eleventyPackage = "@11ty/eleventy/html-base-plugin";
module.exports.default = module.exports;"#,
        ),
        (
            "eleventy.config.js",
            r#"module.exports = (c) => {
  c.addPlugin(c.resolvePlugin("@11ty/eleventy/html-base-plugin"));
  let threw = "";
  try { c.resolvePlugin("nope"); } catch (e) { threw = e.message; }
  c.addGlobalData("threw", threw);
  return {};
};
"#,
        ),
    ]);
    let mut w = Worker::start(&node, t.path(), RunMode::Build).expect("starts");
    let d = match w.load_config(&t.path().join("eleventy.config.js")) {
        JsResult::Ok(d) => d,
        other => panic!("{other:?}"),
    };
    let methods: Vec<&Value> = list(get(&d.value, "unsupported"))
        .iter()
        .map(|u| get(u, "method"))
        .collect();
    assert!(methods.is_empty(), "{methods:?}");
    assert_eq!(
        list(get(get(&d.value, "values"), "nativePlugins")),
        [s("htmlbase")]
    );
}

/// The issue's repro: no `@11ty/eleventy` installed, a plugin still resolves the HTML base plugin.
#[test]
fn resolve_plugin_without_eleventy_installed() {
    let Some(node) = node() else { return };
    let t = site(&[
        (
            "node_modules/my-plugin/package.json",
            r#"{"name":"my-plugin","main":"index.js"}"#,
        ),
        (
            "node_modules/my-plugin/index.js",
            r#"module.exports = function (c) {
  c.addPlugin(c.resolvePlugin("@11ty/eleventy/html-base-plugin"), {});
  c.addFilter("x", (s) => s);
};"#,
        ),
        (
            "eleventy.config.js",
            r#"const p = require("my-plugin");
module.exports = (c) => { c.addPlugin(p); return {}; };"#,
        ),
    ]);
    let mut w = Worker::start(&node, t.path(), RunMode::Build).expect("starts");
    let d = match w.load_config(&t.path().join("eleventy.config.js")) {
        JsResult::Ok(d) => d,
        other => panic!("{other:?}"),
    };
    let methods: Vec<&Value> = list(get(&d.value, "unsupported"))
        .iter()
        .map(|u| get(u, "method"))
        .collect();
    assert!(methods.is_empty(), "{methods:?}");
    assert_eq!(
        list(get(get(&d.value, "values"), "nativePlugins")),
        [s("htmlbase")]
    );
}

/// Build Awesome (11ty 4.x) renamed the built-in plugin functions (`RenderPlugin`,
/// `HtmlBasePlugin`) and the events they hook (`buildawesome.contentmap`). They are still the
/// built-ins, told by the `eleventyPackage` they carry and their body, not by version-specific
/// names, so they register natively and none of their code runs as config.
#[test]
fn built_in_plugins_renamed_in_4x_are_recorded_natively() {
    let Some(node) = node() else { return };
    let cfg = r#"function RenderPlugin(c, options = {}) {
  async function _renderStringShortcodeFn() {}
  const opts = { tagName: "renderTemplate", tagNameFile: "renderFile" };
  c.on("buildawesome.config", () => {});
  c.on("buildawesome.extensionmap", () => {});
  c.addNunjucksTag(opts.tagName, () => ({}));
}
RenderPlugin.eleventyPackage = "@11ty/eleventy/render-plugin";
function HtmlBasePlugin(c, options = {}) {
  c.addFilter("addPathPrefixToFullUrl", (u) => u);
  c.htmlTransformer.addUrlTransform(["html"], (u) => u, { priority: -1 });
}
HtmlBasePlugin.eleventyPackage = "@11ty/eleventy/html-base-plugin";
function TransformPlugin(c, options = {}) {
  c.on("buildawesome.contentmap", () => {});
  c.htmlTransformer.addUrlTransform("html", () => { throw new Error("Internal error: contentMap not available for the `pathToUrl` Transform."); });
}
TransformPlugin.eleventyPackage = "@11ty/eleventy/inputpath-to-url-transform-plugin";
module.exports = (c) => {
  c.addPlugin(RenderPlugin);
  c.addPlugin(HtmlBasePlugin);
  c.addPlugin(TransformPlugin);
  return {};
};
"#;
    let t = site(&[("eleventy.config.js", cfg)]);
    let mut w = Worker::start(&node, t.path(), RunMode::Build).expect("starts");
    let d = match w.load_config(&t.path().join("eleventy.config.js")) {
        JsResult::Ok(d) => d,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        list(get(get(&d.value, "values"), "nativePlugins")),
        [s("render"), s("htmlbase"), s("inputpathtourl")]
    );
    let methods: Vec<&Value> = list(get(&d.value, "unsupported"))
        .iter()
        .map(|u| get(u, "method"))
        .collect();
    assert!(methods.is_empty(), "{methods:?}");
}

/// 11ty 2.x has no `eleventyPackage` on its plugins: `EleventyRenderPlugin` is told by being the
/// `@11ty/eleventy` package's own export, even when added from inside another plugin.
#[test]
fn render_plugin_export_of_eleventy_is_native_from_a_nested_plugin() {
    let Some(node) = node() else { return };
    let pkg = r#"function R(c){ c.addLiquidTag("renderTemplate", function(){return {parse(){}, *render(){return ""}}}); c.addNunjucksTag("renderTemplate", function(){}); } module.exports={EleventyRenderPlugin:R};"#;
    let cfg = r#"const { EleventyRenderPlugin } = require('@11ty/eleventy');
const inner = (c) => { c.addPlugin(EleventyRenderPlugin); };
module.exports = (c) => { c.addPlugin(inner); return {}; };
"#;
    let t = site(&[
        ("package.json", r#"{"name":"x"}"#),
        (
            "node_modules/@11ty/eleventy/package.json",
            r#"{"name":"@11ty/eleventy","version":"2.0.1","main":"index.js"}"#,
        ),
        ("node_modules/@11ty/eleventy/index.js", pkg),
        ("eleventy.config.js", cfg),
    ]);
    let mut w = Worker::start(&node, t.path(), RunMode::Build).expect("starts");
    let d = match w.load_config(&t.path().join("eleventy.config.js")) {
        JsResult::Ok(d) => d,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        list(get(get(&d.value, "values"), "nativePlugins")),
        [s("render")]
    );
    let methods: Vec<&Value> = list(get(&d.value, "unsupported"))
        .iter()
        .map(|u| get(u, "method"))
        .collect();
    assert!(methods.is_empty(), "{methods:?}");
}

/// 11ty 2.0.1's `EleventyI18nPlugin` is a function named `EleventyPlugin` with no
/// `eleventyPackage`: it is told by being the `@11ty/eleventy` package's own export.
#[test]
fn i18n_plugin_export_of_eleventy_2x_is_native() {
    let Some(node) = node() else { return };
    let pkg = r#"function EleventyPlugin(c, o){ c.on("eleventy.contentMap", () => {}); c.addFilter("locale_url", () => ""); /* __locale_page_resolved */ } module.exports={EleventyI18nPlugin:EleventyPlugin};"#;
    let cfg = r#"const { EleventyI18nPlugin } = require('@11ty/eleventy');
module.exports = (c) => { c.addPlugin(EleventyI18nPlugin, { defaultLanguage: "en" }); return {}; };
"#;
    let t = site(&[
        ("package.json", r#"{"name":"x"}"#),
        (
            "node_modules/@11ty/eleventy/package.json",
            r#"{"name":"@11ty/eleventy","version":"2.0.1","main":"index.js"}"#,
        ),
        ("node_modules/@11ty/eleventy/index.js", pkg),
        ("eleventy.config.js", cfg),
    ]);
    let mut w = Worker::start(&node, t.path(), RunMode::Build).expect("starts");
    let d = match w.load_config(&t.path().join("eleventy.config.js")) {
        JsResult::Ok(d) => d,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        get(get(get(&d.value, "values"), "i18n"), "defaultLanguage"),
        &s("en")
    );
    let methods: Vec<&Value> = list(get(&d.value, "unsupported"))
        .iter()
        .map(|u| get(u, "method"))
        .collect();
    assert!(methods.is_empty(), "{methods:?}");
}

/// 11ty 3.1.8 and 4.x give the input-path-to-URL transform the package
/// `@11ty/eleventy/inputpath-to-url-transform-plugin`; it is told by that, not by its function name.
#[test]
fn input_path_to_url_transform_is_told_by_its_real_package() {
    let Some(node) = node() else { return };
    let cfg = r#"function PathToUrlTransform(c, options = {}) {
  c.on("buildawesome.contentmap", () => {});
  c.htmlTransformer.addUrlTransform("html", () => { throw new Error("Internal error: contentMap not available for the `pathToUrl` Transform."); });
}
PathToUrlTransform.eleventyPackage = "@11ty/eleventy/inputpath-to-url-transform-plugin";
module.exports = (c) => {
  c.addPlugin(PathToUrlTransform);
  return {};
};
"#;
    let t = site(&[("eleventy.config.js", cfg)]);
    let mut w = Worker::start(&node, t.path(), RunMode::Build).expect("starts");
    let d = match w.load_config(&t.path().join("eleventy.config.js")) {
        JsResult::Ok(d) => d,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        list(get(get(&d.value, "values"), "nativePlugins")),
        [s("inputpathtourl")]
    );
    let methods: Vec<&Value> = list(get(&d.value, "unsupported"))
        .iter()
        .map(|u| get(u, "method"))
        .collect();
    assert!(methods.is_empty(), "{methods:?}");
}

/// `deasync` (used by plugins such as eleventy-plugin-shiki-twoslash to wait on an async
/// setup) spins libuv from inside the call, which only finishes promises when the call is
/// not itself running as a microtask. So the config function and the plugins it adds must
/// start from a fresh macrotask, not from the continuation of an `await`.
#[test]
fn the_config_and_its_plugins_run_from_a_macrotask_so_deasync_can_spin_the_loop() {
    let Some(node) = node() else { return };
    let t = site(&[(
        "eleventy.config.js",
        r#"const fromMacrotask = () => /processImmediate|listOnTimeout|processTimers/.test(new Error().stack);
module.exports = function (eleventyConfig) {
  eleventyConfig.addGlobalData("inConfig", fromMacrotask());
  eleventyConfig.addPlugin((c) => { c.addGlobalData("inPlugin", fromMacrotask()); });
  return {};
};
"#,
    )]);
    let mut w = Worker::start(&node, t.path(), RunMode::Build).expect("starts");
    let d = match w.load_config(&t.path().join("eleventy.config.js")) {
        JsResult::Ok(d) => d,
        other => panic!("{other:?}"),
    };
    let data = get(get(&d.value, "values"), "globalData");
    assert_eq!(get(data, "inConfig"), &Value::Bool(true));
    assert_eq!(get(data, "inPlugin"), &Value::Bool(true));
}
