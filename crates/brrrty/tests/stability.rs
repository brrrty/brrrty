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

/// Every form of every helper the page lists. The script's top level calls what
/// runs there; the rest needs a collection, a renderer rule or a random filter.
const HELPERS: &str = r##"
let d = now();
get_time(d); year(d); date_to_utc_string(d); to_locale_date_string(d);
d.to_iso_string();
d.get_full_year(); d.get_month(); d.get_date(); d.get_day(); d.get_hours();
d.get_minutes(); d.get_seconds(); d.get_milliseconds(); d.get_timezone_offset();
date(0); date(0.5); date(()); date(null_value()); date(d);
date(2020, 1); date(2020, 1, 2); date(2020, 1, 2, 3); date(2020, 1, 2, 3, 4);
date(2020, 1, 2, 3, 4, 5); date(2020, 1, 2, 3, 4, 5, 6);
luxon_format(d, "yyyy", "utc"); luxon_format(d, "yyyy", "utc", "en-US");

to_fixed(1.5); to_fixed(1.5, 1);
to_locale_string(1.5); to_locale_string(1.5, "en-US");
locale_compare("a", "b"); locale_compare("a", "b", "en-US");
js_string(1); json_stringify([1]); js_concat("a", 1); js_div(7, 2); js_round(1.5);
truthy("");

regex_replace("a", "a", "b"); regex_replace("aa", "a", "b", "g");
regex_split("a,b", ","); regex_split("aXb", "x", "i");
regex_test("a", "a"); regex_test("A", "a", "i");
url_hostname("https://example.com/");

markdown("*a*"); markdown("*a*", #{ linkify: true }); markdown_inline("*a*");

read_text("data/a.csv"); read_json("data/a.json");
read_dir("data"); read_dir("data", #{ recursive: true });
file_exists("data/a.csv");
parse_csv("a\n1\n"); parse_csv("a\n1\n", #{ columns: true });
git_head();

js_sort([2, 1]); js_sort_by([2, 1], |a, b| a - b);
let a = [2, 1, 3];
a.sort(); a.sort(|a, b| a - b); a.reverse(); a.slice(1); a.slice(0, 1);
a.map(|x| x); a.filter(|x| true); a.reduce(|s, x| x); a.reduce(|s, x| s + x, 0);

let o = object(#{ a: 1 });
object(); o.keys(); o.values(); o.entries(); o.len(); o.is_empty();
o.contains("a"); o.remove("a");

fn rule(tokens, idx, options, env, renderer) {
    let token = tokens[idx];
    tokens.len(); tokens.len; tokens.length;
    token.type = token.type; token.tag = token.tag; token.content = token.content;
    token.markup = token.markup; token.info = token.info;
    token.nesting = token.nesting; token.level = token.level;
    token.block = token.block; token.hidden = token.hidden;
    token.attrs = token.attrs;
    token.children; token.map; token.meta;
    token.attr_push(["title", "t"]); token.attr_set("rel", "a");
    token.attr_join("rel", "b"); token.attr_get("rel"); token.attr_index("rel");
    escape_html("<"); renderer.render_attrs(token);
    renderer.render_token(tokens, idx, options)
}
let md = markdown_it(#{ linkify: true });
md.renderer.rules.link_open = Fn("rule");
md.render("[a](b)");
markdown_it().render("a");

config.add_random_filter("r", |x| random());
config.add_collection("c", |api| {
    api.get_all(); api.get_all_sorted();
    api.get_filtered_by_tag("t"); api.get_filtered_by_tag(());
    api.get_filtered_by_tags(); api.get_filtered_by_tags("t");
    api.get_filtered_by_tags("t", "u"); api.get_filtered_by_tags("t", "u", "v");
    api.get_filtered_by_tags("t", "u", "v", "w");
    api.get_filtered_by_glob("./*.md");
    let tags = api.get_filtered_by_tag("t")[0].data.tags;
    tags.to_array(); tags.len(); tags.is_empty(); tags.contains("t");
    []
});
"##;

/// The names `HELPERS` calls, and the token fields it reads.
fn used_helpers() -> BTreeSet<String> {
    let is_name = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let mut used = BTreeSet::new();
    for (i, _) in HELPERS.match_indices('(') {
        let before = &HELPERS[..i];
        let name = &before[before.trim_end_matches(is_name).len()..];
        let rest = &before[..before.len() - name.len()];
        if !name.is_empty()
            && name != "rule"
            && !rest.ends_with("fn ")
            && !rest.ends_with("config.")
        {
            used.insert(name.to_string());
        }
    }
    for part in HELPERS.split("token.").skip(1) {
        let field: String = part.chars().take_while(|c| is_name(*c)).collect();
        if !part[field.len()..].starts_with('(') {
            used.insert(format!("token.{field}"));
        }
    }
    used.remove("Fn");
    // Properties of the token list, which no rule above tells apart by name.
    for property in ["tokens.len", "tokens.length"] {
        assert!(HELPERS.contains(&format!("{property};")), "{property}");
        used.insert(property.to_string());
    }
    used
}

#[test]
fn every_form_of_the_listed_helpers_runs() {
    let section = section("Rhai helpers");
    let listed: BTreeSet<String> = code_spans(&section)
        .filter(|s| !s.contains("::") && !s.contains(".rhai"))
        .map(str::to_string)
        .collect();
    assert_eq!(listed, used_helpers());

    let site = tempfile::tempdir().expect("tempdir");
    let write = |path: &str, text: &str| {
        let path = site.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    write("brrrty.config.rhai", HELPERS);
    write("data/a.csv", "a\n1\n");
    write("data/a.json", "{}");
    write(".git/HEAD", "0123456789012345678901234567890123456789\n");
    write(
        "index.md",
        "---\ntags: t\n---\n{{ 1 | r }} {{ collections.c.size }}\n",
    );
    for folder in [".git/objects", ".git/refs"] {
        std::fs::create_dir_all(site.path().join(folder)).unwrap();
    }
    let out = brrrty(site.path(), &["build"]);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{err}");
}

/// A helper registered under a new name, or renamed, has to be listed. What
/// isn't a helper to call by name is named here.
#[test]
fn every_registered_helper_is_listed() {
    const NOT_HELPERS: [&str; 7] = [
        // Printing, and operators on Brrrty's values.
        "to_string",
        "to_debug",
        "+",
        "==",
        "!=",
        // Only an error that points to `now()`, and a debug build's test hook.
        "timestamp",
        "__brrrty_test_panic",
    ];
    let used = used_helpers();
    let mut checked = 0;
    for file in std::fs::read_dir(root().join("crates/brrrty-config/src")).expect("src") {
        let text = std::fs::read_to_string(file.expect("a file").path()).expect("source");
        for registered in text.split("register_fn(").skip(1) {
            let Some(name) = registered.trim_start().strip_prefix('"') else {
                continue;
            };
            let (name, rest) = name.split_once('"').expect("a name");
            let params = rest.split('|').nth(1).unwrap_or("");
            // `config`'s own functions are held by the tests above.
            if params.contains("&mut Config") || params.contains("&mut Ignores") {
                continue;
            }
            if !NOT_HELPERS.contains(&name) {
                assert!(used.contains(name), "`{name}` isn't listed or in HELPERS");
                checked += 1;
            }
        }
    }
    assert!(checked > 60, "{checked}");
}

/// A site whose `doctor --verify --json` report has every object: a filter and
/// an unsupported call in its JavaScript config, a data file that ran and one
/// whose port differs, a blocker, and a stand-in for 11ty.
fn reported_site() -> tempfile::TempDir {
    let site = tempfile::tempdir().expect("tempdir");
    let write = |path: &str, text: &str| {
        let path = site.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    write(
        "eleventy.config.js",
        "module.exports = c => { c.addFilter('d', x => x); c.addExtension('foo', {}); };\n",
    );
    write("brrrty.config.rhai", "config.set_js_config(\"node\");\n");
    write("_data/ran.js", "module.exports = 1;\n");
    write("_data/port.js", "module.exports = 1;\n");
    write("_data/port.rhai", "2\n");
    write("index.md", "{{ 1 | d }} {{ port }}\n");
    write("bad.md", "{{ 1 | nope }}\n");
    write(
        "node_modules/@11ty/eleventy/package.json",
        r#"{"version":"3.1.8"}"#,
    );
    write(
        "node_modules/@11ty/eleventy/cmd.cjs",
        "const fs = require('fs');\n\
         const out = process.argv.find(a => a.startsWith('--output=')).slice(9);\n\
         fs.mkdirSync(out, { recursive: true });\n\
         fs.writeFileSync(out + '/only-11ty.html', '');\n",
    );
    site
}

fn doctor_report(site: &Path, args: &[&str]) -> serde_json::Value {
    let out = brrrty(site, args);
    serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&out.stderr)))
}

#[test]
fn doctor_json_has_the_listed_fields() {
    let site = reported_site();
    let report = doctor_report(site.path(), &["doctor", "--verify", "--yes", "--json"]);
    // A config that doesn't load has a report of its own.
    let broken = tempfile::tempdir().expect("tempdir");
    std::fs::write(broken.path().join("brrrty.config.rhai"), "nope();\n").unwrap();
    let failed = doctor_report(broken.path(), &["doctor", "--json"]);
    // So does a `--verify` whose 11ty fails.
    std::fs::write(
        site.path().join("node_modules/@11ty/eleventy/cmd.cjs"),
        "process.exit(1);\n",
    )
    .unwrap();
    let stopped = doctor_report(site.path(), &["doctor", "--verify", "--yes", "--json"]);

    let listed = section("JSON output");
    let mut checked = 0;
    // Bullets: - `pages`: `total`, `building`
    for bullet in listed.lines().filter(|l| l.starts_with("- ")) {
        let mut spans = code_spans(bullet);
        // Where the object is, as a JSON pointer with `*` for each element.
        let path = match spans.next().expect("an object") {
            "report" => "",
            "pages" => "pages",
            "group" => "groups/*",
            "location" => "groups/*/locations/*",
            "jsData" => "jsData",
            "node" => "jsData/node",
            "file" => "jsData/files/*",
            "jsConfig" => "jsConfig",
            "function" => "jsConfig/functions/*",
            "unsupported" => "jsConfig/unsupported/*",
            "verify" => "verify",
            "difference" => "verify/differences/*",
            other => panic!("unknown object {other}"),
        };
        let mut real = BTreeSet::new();
        for report in [&report, &failed, &stopped] {
            keys_at(report, path.split('/').filter(|p| !p.is_empty()), &mut real);
        }
        assert_eq!(spans.collect::<BTreeSet<_>>(), real, "{bullet}\n{report:#}");
        checked += 1;
    }
    assert_eq!(checked, 12);
    assert_eq!(report["schema"], 1);
}

fn keys_at<'a>(
    value: &'a serde_json::Value,
    mut path: impl Iterator<Item = &'a str> + Clone,
    keys: &mut BTreeSet<&'a str>,
) {
    match path.next() {
        None => keys.extend(
            value
                .as_object()
                .into_iter()
                .flatten()
                .map(|(k, _)| k.as_str()),
        ),
        Some("*") => {
            for element in value.as_array().into_iter().flatten() {
                keys_at(element, path.clone(), keys);
            }
        }
        Some(key) => {
            if let Some(value) = value.get(key) {
                keys_at(value, path, keys);
            }
        }
    }
}

#[test]
fn the_platforms_and_versions_are_the_codes() {
    let page = section("Supported versions");
    let launcher = read("npm/brrrty/bin/brrrty");
    let (_, table) = launcher.split_once("const PACKAGES = {").expect("PACKAGES");
    let (table, _) = table.split_once("};").expect("end of PACKAGES");
    let real: BTreeSet<&str> = table.split('\'').skip(1).step_by(4).collect();
    let listed: BTreeSet<&str> = code_spans(&page)
        .filter(|s| s.starts_with("linux-") || s.starts_with("darwin-"))
        .collect();
    assert_eq!(listed, real);

    let xtask = read("xtask/src/fixtures.rs");
    let (_, eleventy) = xtask
        .split_once("const ELEVENTY: &str = \"@11ty/eleventy@")
        .expect("ELEVENTY");
    let (eleventy, _) = eleventy.split_once('"').expect("end of ELEVENTY");
    assert!(page.contains(&format!("**11ty:** {eleventy}.")), "{page}");

    let (major, _, _) = brrrty_node::MIN_NODE;
    assert!(page.contains(&format!("Node {major} or later")), "{page}");
}

/// `file.rs::test_name` is a test, `name.yml` a workflow, and `cargo xtask name`
/// or a `.mjs` script a check that `ci.yml` runs.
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
        } else if span.ends_with(".mjs") {
            read(span);
            let ci = read(".github/workflows/ci.yml");
            assert!(ci.contains(span), "ci.yml doesn't run {span}");
        } else if span.ends_with(".yml") {
            read(&format!(".github/workflows/{span}"));
        }
    }
    assert!(named > 0, "the page names no test");
}

/// The check tries some orders, not every one, so the page that promises the output
/// says so. The known misses change with every issue, so it gives examples, one kind of function
/// each, and points to the open issues for the rest: a count, or a kind of site they are all on,
/// would tell the others they are safe.
#[test]
fn the_page_says_the_order_check_can_miss_an_order() {
    let check = section("The order check");
    for part in [
        "not every one",
        "/issues/1529)",
        "/issues/1530)",
        "/issues/1520)",
        "/issues/1046)",
        "for example",
        "[open issues](https://github.com/brrrty/brrrty/issues)",
        "--order-check",
        "`brrrty doctor`",
    ] {
        assert!(check.contains(part), "no {part}: {check}");
    }
    for limit in ["we know of", "three or more"] {
        assert!(!check.contains(limit), "{limit}: {check}");
    }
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
