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

/// As the real plugin does, `eleventy.env` makes the function folder and copies the config there, and
/// `eleventy.directories` writes into it. The other two would throw if they ran.
const PLUGIN: &str = r#"const fs = require("fs");
module.exports.EleventyServerlessBundlerPlugin = function EleventyPlugin(c, options) {
  if (!options.name) throw new Error("must have a name");
  const dir = (options.functionsDir || "./functions/") + options.name;
  c.on("eleventy.env", async (env) => {
    await fs.promises.mkdir(dir, { recursive: true });
    if (options.copyEnabled !== false) fs.copyFileSync(env.config, dir + "/eleventy.config.js");
  });
  c.on("eleventy.globalDataFiles", async () => { throw new Error("ran"); });
  c.on("eleventy.dataFiles", async () => { throw new Error("ran"); });
  c.on("eleventy.directories", async (dirs) => {
    await fs.promises.writeFile(dir + "/eleventy-serverless.json", JSON.stringify({ dir: dirs }));
  });
  c.on("eleventy.serverlessUrlMap", () => { throw new Error("ran"); });
};
"#;

/// A site with this config, without a function folder. `None` without Node.
fn site(config: &str) -> Option<tempfile::TempDir> {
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
    Some(site)
}

/// Whether the command succeeded, and what it printed.
fn run(site: &tempfile::TempDir, command: &str) -> (bool, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .arg(command)
        .current_dir(site.path())
        .output()
        .unwrap();
    let out = [o.stdout, o.stderr].map(|b| String::from_utf8_lossy(&b).into_owned());
    (o.status.success(), out.concat())
}

/// Whether the build succeeded, what it printed, and the two pages. `None` without Node.
fn build(config: &str) -> Option<(bool, String, Option<String>, bool)> {
    let site = site(config)?;
    let (ok, out) = run(&site, "build");
    let index = fs::read_to_string(site.path().join("_site/index.html")).ok();
    let later = site.path().join("_site/later").exists();
    Some((ok, out, index, later))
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

/// The plugin makes its function folder in `eleventy.env` and writes into it in
/// `eleventy.directories`: a site that doesn't have the folder yet builds.
#[test]
fn a_missing_function_folder_is_made() {
    for (options, dir) in [
        ("{ name: \"f\" }", "functions/f"),
        (
            "{ name: \"f\", functionsDir: \"./netlify/functions/\" }",
            "netlify/functions/f",
        ),
        ("{ name: \"f\", copyEnabled: false }", "functions/f"),
    ] {
        for command in ["build", "doctor"] {
            let Some(site) = site(&add_plugin(options)) else {
                return;
            };
            let (ok, out) = run(&site, command);
            assert!(ok, "{command} {options}: {out}");
            assert!(!out.contains("ENOENT"), "{command} {options}: {out}");
            if command == "build" {
                let index = fs::read_to_string(site.path().join("_site/index.html")).ok();
                assert_eq!(index.as_deref(), Some("<p>hi</p>"), "{options}: {out}");
                let dir = site.path().join(dir);
                assert!(dir.join("eleventy-serverless.json").exists(), "{options}");
                let copied = dir.join("eleventy.config.js").exists();
                assert_eq!(copied, !options.contains("copyEnabled"), "{options}");
            }
        }
    }
}

/// "Brrrty builds the pages" isn't said when the plugin itself stops the build.
#[test]
fn no_warning_when_the_plugin_throws() {
    let Some((ok, out, index, _)) = build(&add_plugin("{}")) else {
        return;
    };
    assert!(!ok && index.is_none(), "{out}");
    assert!(out.contains("must have a name"), "{out}");
    assert!(!out.contains("serverless plugin"), "{out}");
}
