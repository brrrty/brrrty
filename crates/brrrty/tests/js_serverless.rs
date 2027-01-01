//! 11ty's serverless bundler plugin (brrrty#1648). Brrrty doesn't run its handlers that only
//! write the function bundle and redirects; the pages build, and a warning says what is missing.
//! The plugin here is a stand-in for the `@11ty/eleventy` export of 11ty 1.x and 2.x.

use std::fs;
use std::process::Command;

const EVENTS: [&str; 4] = [
    "eleventy.env",
    "eleventy.globalDataFiles",
    "eleventy.dataFiles",
    "eleventy.serverlessUrlMap",
];

const PLUGIN: &str = r#"module.exports.EleventyServerlessBundlerPlugin = function EleventyPlugin(c, options) {
  c.on("eleventy.env", async () => {});
  c.on("eleventy.globalDataFiles", async () => {});
  c.on("eleventy.dataFiles", async () => {});
  c.on("eleventy.directories", async () => {});
  c.on("eleventy.serverlessUrlMap", () => {});
};
"#;

/// Whether the build succeeded, what it printed, and the two pages. `None` without Node.
fn build(config: &str) -> Option<(bool, String, Option<String>, bool)> {
    let found = Command::new("node").arg("--version").output().is_ok();
    assert!(found || std::env::var_os("CI").is_none(), "CI needs Node");
    if !found {
        return None;
    }
    let site = tempfile::tempdir().unwrap();
    let config = format!("module.exports = function (eleventyConfig) {{\n{config}\n}};\n");
    for (path, text) in [
        ("package.json", "{\"type\":\"commonjs\"}"),
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        (".eleventy.js", config.as_str()),
        (
            "node_modules/@11ty/eleventy/package.json",
            r#"{"name":"@11ty/eleventy","version":"2.0.1","main":"index.js"}"#,
        ),
        ("node_modules/@11ty/eleventy/index.js", PLUGIN),
        ("index.njk", "<p>{{ \"hi\" }}</p>"),
        (
            "later.njk",
            "---\npermalink:\n  serverless: /later/\n---\nx",
        ),
    ] {
        let path = site.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .arg("build")
        .current_dir(site.path())
        .output()
        .unwrap();
    let out = [o.stdout, o.stderr].map(|b| String::from_utf8_lossy(&b).into_owned());
    let index = fs::read_to_string(site.path().join("_site/index.html")).ok();
    let later = site.path().join("_site/later").exists();
    Some((o.status.success(), out.concat(), index, later))
}

fn add_plugin(options: &str) -> String {
    format!(
        "eleventyConfig.addPlugin(require(\"@11ty/eleventy\").EleventyServerlessBundlerPlugin, {options});"
    )
}

#[test]
fn the_plugin_builds_and_says_what_is_not_written() {
    let Some((ok, out, index, later)) = build(&add_plugin("{ name: \"on-demand\" }")) else {
        return;
    };
    assert!(ok, "{out}");
    assert_eq!(index.as_deref(), Some("<p>hi</p>"), "{out}");
    assert!(!later, "a serverless-only page was written: {out}");
    assert!(out.contains("serverless plugin"), "{out}");
    assert!(out.contains("netlify.toml"), "{out}");
    assert!(!out.contains("config-todo"), "{out}");
}

#[test]
fn a_sites_own_handlers_still_refuse() {
    let own: String = EVENTS
        .iter()
        .map(|e| format!("eleventyConfig.on(\"{e}\", () => {{}});\n"))
        .collect();
    // Alone, and beside the plugin.
    for config in [own.clone(), add_plugin("{ name: \"f\" }") + "\n" + &own] {
        let Some((ok, out, index, _)) = build(&config) else {
            return;
        };
        assert!(!ok && index.is_none(), "{out}");
        for e in EVENTS {
            assert!(out.contains(&format!("on({e})")), "{e}: {out}");
        }
    }
}

/// A `redirects` function takes the plugin's URL map, which Brrrty doesn't make: it isn't run, and
/// the warning says so (Duosmium/duosmium's writes `netlify.toml`).
#[test]
fn a_redirects_function_is_not_run_and_the_warning_says_so() {
    let options = "{ name: \"f\", redirects: () => { throw new Error(\"ran\"); } }";
    let Some((ok, out, index, _)) = build(&add_plugin(options)) else {
        return;
    };
    assert!(ok, "{out}");
    assert_eq!(index.as_deref(), Some("<p>hi</p>"), "{out}");
    assert!(
        out.contains("doesn't run your `redirects` function"),
        "{out}"
    );
}
