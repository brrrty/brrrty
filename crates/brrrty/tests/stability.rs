//! Holds `site/docs/stability.md` to the code: the interfaces it promises exist
//! as it lists them, and every test it names is real. Removing or renaming one
//! fails here, so the page can't change by accident.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read(path: &str) -> String {
    std::fs::read_to_string(root().join(path)).unwrap_or_else(|e| panic!("{path}: {e}"))
}

/// The page's text under one `##` or `###` heading.
fn section(title: &str) -> String {
    let page = read("site/docs/stability.md");
    let mut lines = page.lines();
    lines
        .find(|l| l.trim_start_matches('#').trim() == title && l.starts_with('#'))
        .unwrap_or_else(|| panic!("no section {title:?}"));
    lines
        .take_while(|l| !l.starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n")
}

/// What is between backticks.
fn code_spans(text: &str) -> impl Iterator<Item = &str> {
    text.split('`').skip(1).step_by(2)
}

fn brrrty(dir: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .args(args)
        .current_dir(dir)
        .output()
        .expect("run brrrty")
}

fn help(args: &[&str]) -> String {
    let out = brrrty(&root(), args);
    assert!(out.status.success(), "{args:?}");
    String::from_utf8(out.stdout).expect("utf-8 help")
}

/// The `--flags` that a `--help` text defines.
fn flags(help: &str) -> BTreeSet<String> {
    help.lines()
        .map(str::trim_start)
        .filter(|l| l.starts_with('-'))
        .filter_map(|l| l.split_whitespace().find(|w| w.starts_with("--")))
        .map(|w| w.trim_end_matches(',').to_string())
        .filter(|f| f != "--help" && f != "--version")
        .collect()
}

#[test]
fn commands_and_flags_are_the_ones_listed() {
    let listed = section("Commands and flags");
    let mut commands = BTreeSet::new();
    // Table rows: | `build` | `--input` ... |
    for row in listed.lines().filter(|l| l.starts_with("| `")) {
        let mut spans = code_spans(row);
        let command = spans.next().expect("a command");
        commands.insert(command.to_string());
        assert_eq!(
            spans.map(str::to_string).collect::<BTreeSet<_>>(),
            flags(&help(&[command, "--help"])),
            "flags of {command}"
        );
    }
    let real: BTreeSet<String> = help(&["--help"])
        .lines()
        .skip_while(|l| *l != "Commands:")
        .skip(1)
        .take_while(|l| !l.is_empty())
        // A wrapped description is indented further than a command.
        .filter(|l| !l.starts_with("   "))
        .filter_map(|l| l.split_whitespace().next())
        .filter(|c| *c != "help")
        .map(str::to_string)
        .collect();
    assert_eq!(commands, real);
}

/// Every form of every `config` function the page lists, one call per line.
const CONFIG: &str = r##"
config.add_passthrough_copy("img");
config.add_passthrough_copy(#{ "from": "to" });
config.add_filter("a", |v| v);
config.add_random_filter("b", |v| v);
config.add_nondeterministic_filter("c");
config.add_collection("d", |api| []);
config.set_js_data("off");
config.set_js_data("node");
config.set_js_config("off");
config.set_js_config("node");
config.set_js_config("off");
config.set_order_check(true);
config.set_order_check(false);
config.set_use_gitignore(false);
config.set_use_gitignore(true);
config.set_front_matter_excerpt(#{});
config.set_front_matter_excerpt(#{ separator: "---", alias: "excerpt" });
config.add_layout_alias("e", "e.html");
config.set_template_formats("md,html");
config.set_template_formats(["md", "html"]);
config.add_template_formats("liquid");
config.add_template_formats(["njk"]);
config.add_plugin("htmlbase");
config.add_plugin("htmlbase", #{});
config.add_plugin("idattribute");
config.add_plugin("idattribute", #{});
config.add_plugin("inputpathtourl");
config.add_plugin("inputpathtourl", #{});
config.add_plugin("render");
config.add_plugin("render", #{});
config.add_plugin("rss", #{ feed: false });
config.add_plugin("syntaxhighlight", #{ trim: true });
config.amend_library("md", |md| {});
config.ignores.add("f/**");
config.ignores.delete("f/**");
config.add_global_data("g", 1);
config.add_global_data("h", || 1);
"##;

fn build_with_config(config: &str) -> std::process::Output {
    let site = tempfile::tempdir().expect("tempdir");
    std::fs::write(site.path().join("brrrty.config.rhai"), config).unwrap();
    std::fs::write(site.path().join("index.md"), "# Hi\n").unwrap();
    brrrty(site.path(), &["build"])
}

#[test]
fn every_form_of_the_listed_config_functions_runs() {
    let called: BTreeSet<&str> = CONFIG
        .split("config.")
        .skip(1)
        .filter_map(|s| s.split('(').next())
        .collect();
    let listed = section("Config functions");
    let listed: BTreeSet<&str> = code_spans(&listed)
        .filter_map(|s| s.strip_prefix("config."))
        .collect();
    assert_eq!(listed, called);

    let out = build_with_config(CONFIG);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// A form `api.rs` registers and `CONFIG` doesn't call could be removed with
/// nothing failing.
#[test]
fn every_registered_form_of_a_config_function_is_called() {
    let api = read("crates/brrrty-config/src/api.rs");
    let mut forms: BTreeMap<(String, usize), usize> = BTreeMap::new();
    for registered in api.split("e.register_fn(").skip(1) {
        let name = registered.split('"').nth(1).expect("a name");
        let params = registered
            .split_once('|')
            .and_then(|(_, rest)| rest.split_once('|'))
            .map_or("", |(params, _)| params);
        let object = match params {
            p if p.contains("&mut Config") => "",
            p if p.contains("&mut Ignores") => "ignores.",
            _ => continue,
        };
        // It only explains that it isn't ported.
        if name == "set_library" {
            continue;
        }
        let arguments = params
            .split(',')
            .filter(|p| p.contains(':'))
            .filter(|p| !p.contains("NativeCallContext") && !p.contains("&mut "))
            .count();
        *forms
            .entry((format!("{object}{name}"), arguments))
            .or_default() += 1;
    }
    assert!(forms.len() >= 19, "{forms:?}");
    for ((name, arguments), count) in forms {
        let calls = CONFIG
            .lines()
            .filter_map(|l| l.strip_prefix(&format!("config.{name}(")))
            .filter(|args| top_level_arguments(args) == arguments)
            .count();
        assert!(
            calls >= count,
            "config.{name} with {arguments} arguments has {count} forms, CONFIG calls {calls}"
        );
    }
}

/// How many arguments are in `"a", |b, c| d);`.
fn top_level_arguments(call: &str) -> usize {
    let (mut depth, mut in_string, mut in_params, mut count) = (0, false, false, 1);
    for c in call.trim_end_matches(");").chars() {
        match c {
            '"' => in_string = !in_string,
            _ if in_string => {}
            '|' => in_params = !in_params,
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            ',' if depth == 0 && !in_params => count += 1,
            _ => {}
        }
    }
    count
}

/// The page says the fixtures' expected files come from real 11ty.
#[test]
fn no_fixture_is_marked_as_written_by_hand() {
    let mut checked = 0;
    let mut by_hand = Vec::new();
    for fixture in std::fs::read_dir(root().join("tests/fixtures")).expect("fixtures") {
        let fixture = fixture.expect("a fixture").path();
        let Ok(text) = std::fs::read_to_string(fixture.join("fixture.toml")) else {
            continue;
        };
        checked += 1;
        // A comment's phrase can wrap to the next line.
        let text = text.replace('#', " ").to_lowercase();
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        let marks = ["by hand", "hand-written", "handwritten", "derived from"];
        if marks.iter().any(|m| text.contains(m)) {
            by_hand.push(fixture);
        }
    }
    assert!(checked > 100, "{checked}");
    assert!(
        by_hand.is_empty(),
        "build these with the fixtures-refresh workflow and say so in fixture.toml: {by_hand:#?}"
    );
}

#[test]
fn doctor_json_has_the_listed_fields() {
    let site = tempfile::tempdir().expect("tempdir");
    std::fs::write(site.path().join("index.md"), "{{ 1 | nope }}\n").unwrap();
    let out = brrrty(site.path(), &["doctor", "--json"]);
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).expect("JSON");
    let group = &report["groups"][0];
    let listed = section("JSON output");
    let mut checked = 0;
    // Bullets: - `pages`: `total`, `building`
    for bullet in listed.lines().filter(|l| l.starts_with("- ")) {
        let mut spans = code_spans(bullet);
        let object = match spans.next().expect("an object") {
            "report" => &report,
            "pages" => &report["pages"],
            "group" => group,
            "location" => &group["locations"][0],
            other => panic!("unknown object {other}"),
        };
        let real: BTreeSet<&str> = object
            .as_object()
            .unwrap_or_else(|| panic!("no object for {bullet}"))
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(spans.collect::<BTreeSet<_>>(), real, "{bullet}");
        checked += 1;
    }
    assert_eq!(checked, 4);
    assert_eq!(report["schema"], 1);
}

#[test]
fn the_platforms_and_node_floor_are_the_codes() {
    let page = section("Supported versions");
    let launcher = read("npm/brrrty/bin/brrrty");
    let (_, table) = launcher.split_once("const PACKAGES = {").expect("PACKAGES");
    let (table, _) = table.split_once("};").expect("end of PACKAGES");
    let real: BTreeSet<&str> = table.split('\'').skip(1).step_by(4).collect();
    let listed: BTreeSet<&str> = code_spans(&page)
        .filter(|s| s.starts_with("linux-") || s.starts_with("darwin-"))
        .collect();
    assert_eq!(listed, real);

    let (major, _, _) = brrrty_node::MIN_NODE;
    assert!(page.contains(&format!("Node {major} or later")), "{page}");
}

/// `file.rs::test_name` is a test, `name.yml` a workflow, and `cargo xtask name`
/// a check that `ci.yml` runs.
#[test]
fn every_test_and_job_the_page_names_exists() {
    let page = read("site/docs/stability.md");
    let mut named = 0;
    for span in code_spans(&page) {
        if let Some((file, test)) = span.split_once("::") {
            assert!(
                read(file).contains(&format!("fn {test}(")),
                "no test {span}"
            );
            named += 1;
        } else if span.starts_with("cargo xtask ") {
            let ci = read(".github/workflows/ci.yml");
            assert!(ci.contains(span), "ci.yml doesn't run {span}");
        } else if span.ends_with(".yml") {
            read(&format!(".github/workflows/{span}"));
        }
    }
    assert!(named > 0, "the page names no test");
}

/// `main` gets a push more often than a macOS run finishes, so a run that a
/// push cancels would mostly never report.
#[test]
fn a_newer_push_does_not_cancel_a_macos_run() {
    let workflow = read(".github/workflows/macos.yml");
    assert!(
        workflow.contains("\n  cancel-in-progress: false\n"),
        "{workflow}"
    );
}

/// The page says macOS holds the output promise, so a workflow has to run the
/// whole suite there on `main`.
#[test]
fn the_page_lists_macos_and_its_workflow_runs_the_full_suite() {
    let platforms = section("Supported versions");
    assert!(
        platforms.contains("macOS on Apple silicon (`macos.yml`)"),
        "{platforms}"
    );
    let workflow = read(".github/workflows/macos.yml");
    for part in [
        "branches: [main]",
        "runs-on: macos-latest",
        "cargo test --workspace",
    ] {
        assert!(workflow.contains(part), "macos.yml lacks {part}");
    }
}

/// One job of `ci.yml`: its lines, up to the next job.
fn ci_job(name: &str) -> String {
    let ci = read(".github/workflows/ci.yml");
    let (_, jobs) = ci
        .split_once(&format!("\n  {name}:\n"))
        .unwrap_or_else(|| panic!("ci.yml has no job {name}"));
    jobs.lines()
        .take_while(|l| l.is_empty() || l.starts_with("    "))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The page names the oldest Node and Rust, so jobs have to run those, and
/// raising a floor in the code has to move its job too.
#[test]
fn ci_runs_the_oldest_node_and_rust() {
    let page = section("Supported versions");

    let (node, _, _) = brrrty_node::MIN_NODE;
    let job = ci_job("oldest-node");
    assert!(job.contains(&format!("node-version: {node}\n")), "{job}");
    assert!(job.contains("BRRRTY_FIXTURES:"), "{job}");
    assert!(job.contains("--test fixtures"), "{job}");
    assert!(page.contains("`oldest-node`"), "{page}");

    let manifest = read("Cargo.toml");
    let rust = manifest
        .lines()
        .find_map(|l| l.strip_prefix("rust-version = "))
        .expect("rust-version")
        .trim_matches('"');
    let job = ci_job("oldest-rust");
    assert!(job.contains(&format!("toolchain: \"{rust}\"\n")), "{job}");
    // `rust-toolchain.toml` overrides the toolchain the action installs.
    assert!(job.contains(&format!("cargo +{rust} check ")), "{job}");
    assert!(page.contains(&format!("Rust {rust}")), "{page}");
    assert!(page.contains("`oldest-rust`"), "{page}");
}
