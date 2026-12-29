//! Holds `site/docs/stability.md` to the code: the interfaces it promises exist
//! as it lists them, and every test it names is real. Removing or renaming one
//! fails here, so the page can't change by accident.

use std::collections::BTreeSet;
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

/// One call of every `config` function the page lists.
const CONFIG: &str = r#"
config.add_passthrough_copy("img");
config.add_filter("a", |v| v);
config.add_random_filter("b", |v| v);
config.add_nondeterministic_filter("c");
config.add_collection("d", |api| []);
config.set_js_data("off");
config.set_js_config("off");
config.set_order_check(true);
config.set_use_gitignore(true);
config.set_front_matter_excerpt(#{ separator: "---", alias: "excerpt" });
config.add_layout_alias("e", "e.html");
config.set_template_formats("md,html");
config.add_template_formats("liquid");
config.add_plugin("htmlbase");
config.amend_library("md", |md| {});
config.ignores.add("f/**");
config.ignores.delete("f/**");
config.add_global_data("g", 1);
"#;

#[test]
fn every_listed_config_function_runs() {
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

    let site = tempfile::tempdir().expect("tempdir");
    std::fs::write(site.path().join("brrrty.config.rhai"), CONFIG).unwrap();
    std::fs::write(site.path().join("index.md"), "# Hi\n").unwrap();
    let out = brrrty(site.path(), &["build"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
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

/// `file.rs::test_name` is a test, and `name.yml` a workflow.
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
        } else if span.ends_with(".yml") {
            read(&format!(".github/workflows/{span}"));
        }
    }
    assert!(named > 0, "the page names no test");
}
