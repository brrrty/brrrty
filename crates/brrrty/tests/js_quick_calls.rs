//! A filter or shortcode that does little must cost little: what the worker does around each call
//! was most of the build on a site with many of them (#1183). What a call sees and what the
//! build says of it stay the same.

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

fn has_node() -> bool {
    let found = Command::new("node").arg("--version").output().is_ok();
    assert!(
        found || std::env::var_os("CI").is_none(),
        "CI must run these tests with Node"
    );
    found
}

fn site(config: &str, pages: &[(&str, &str)]) -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    let all = [
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        ("eleventy.config.js", config),
    ];
    for (path, content) in all.iter().chain(pages) {
        let p = t.path().join(path);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, content).unwrap();
    }
    t
}

fn run(dir: &Path, args: &[&str]) -> (Output, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(dir)
        .args(args)
        .env_remove("BRRRTY_NODE")
        .env("BRRRTY_JS_TRACE", "1")
        .output()
        .expect("run brrrty");
    let all = format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    (o, all)
}

fn page(dir: &Path, name: &str) -> String {
    fs::read_to_string(dir.join(format!("_site/{name}/index.html"))).unwrap()
}

/// The numbers in the trace's line that has `what` in it.
fn counts(all: &str, what: &str) -> (u64, u64) {
    let line = all
        .lines()
        .find(|l| l.contains(what))
        .unwrap_or_else(|| panic!("no `{what}` in the trace:\n{all}"));
    let n: Vec<u64> = line
        .split(|c: char| !c.is_ascii_digit())
        .filter_map(|w| w.parse().ok())
        .collect();
    (n[0], n[1])
}

/// Not provably pure: each keeps what it made.
const KEEPS: &str = r#""use strict";
const seen = new Map();
let calls = 0;
module.exports = (c) => {
  c.addFilter("icon", (n) => { if (!seen.has(n)) seen.set(n, "<i>" + n + "</i>"); return seen.get(n); });
  c.addFilter("patch", (n) => { calls++; if (calls === 1500) Array.prototype.last = function () { return this[this.length - 1]; }; return n; });
"#;

fn config(more: &str) -> String {
    format!("{KEEPS}{more}\n}};\n")
}

#[test]
fn the_built_in_prototypes_are_not_compared_after_every_call() {
    if !has_node() {
        return;
    }
    let t = site(
        &config(""),
        &[(
            "a.njk",
            "{% for n in range(0, 2000) %}{{ n | icon | safe }}{% endfor %}",
        )],
    );
    let (o, all) = run(t.path(), &["build", "--no-order-check"]);
    assert!(o.status.success(), "{all}");
    let (compared, calls) = counts(&all, "built-in prototypes were compared");
    assert!(calls >= 2000, "{all}");
    assert!(
        compared * 2 <= calls,
        "compared {compared} times for {calls} calls"
    );
    assert!(page(t.path(), "a").ends_with("<i>1998</i><i>1999</i>"));
}

#[test]
fn a_change_to_a_built_in_prototype_in_one_of_many_calls_stops_the_build() {
    if !has_node() {
        return;
    }
    let t = site(
        &config(""),
        &[(
            "a.njk",
            "{% for n in range(0, 1500) %}{{ n | patch }}{% endfor %}",
        )],
    );
    let (o, all) = run(t.path(), &["build", "--no-order-check"]);
    assert!(!o.status.success(), "{all}");
    assert!(all.contains("built-in prototypes"), "{all}");
    assert!(all.contains("eleventy.config.js"), "{all}");
}

#[test]
fn calls_that_wait_and_calls_that_dont_give_each_its_own_result() {
    if !has_node() {
        return;
    }
    let more = r#"
  let left = 0;
  c.addFilter("leave", (n) => { let p = Promise.resolve(); for (let i = 0; i < 5; i++) p = p.then(() => {}); p.then(() => { left = n; }); return ""; });
  c.addFilter("left", () => left);
  c.addAsyncShortcode("later", async (n) => { await new Promise((r) => setTimeout(r, 5)); return "later" + n; });
  c.addAsyncShortcode("soon", async (n) => "soon" + n);
  c.addShortcode("where", function () { return this.page.url; });
"#;
    let pages: Vec<(String, String)> = (0..40)
        .map(|n| {
            (
                format!("p{n}.njk"),
                format!("{{{{ {n} | icon | safe }}}} {{% later {n} %}} {{% where %}} {{% soon {n} %}} {{{{ {n} | icon | safe }}}}"),
            )
        })
        .chain([("one/a.njk".into(), "{{ 7 | leave }}{{ 1 | left }}".into())])
        .collect();
    let pages: Vec<(&str, &str)> = pages
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let t = site(&config(more), &pages);
    let (o, all) = run(t.path(), &["build", "--no-order-check"]);
    assert!(o.status.success(), "{all}");
    for n in 0..40 {
        assert_eq!(
            page(t.path(), &format!("p{n}")),
            format!("<i>{n}</i> later{n} /p{n}/ soon{n} <i>{n}</i>")
        );
    }
    assert_eq!(page(t.path(), "one/a"), "7");
}

#[test]
fn a_call_that_throws_is_named_and_so_is_one_that_rejects() {
    if !has_node() {
        return;
    }
    let more = r#"
  c.addFilter("breaks", (n) => { calls++; throw new Error("broke at " + n); });
  c.addAsyncShortcode("rejects", async (n) => { calls++; throw new Error("rejected at " + n); });
"#;
    for (body, says) in [
        ("{{ 3 | icon | safe }}{{ 4 | breaks }}", "broke at 4"),
        ("{{ 3 | icon | safe }}{% rejects 5 %}", "rejected at 5"),
    ] {
        let t = site(&config(more), &[("a.njk", body)]);
        let (o, all) = run(t.path(), &["build", "--no-order-check"]);
        assert!(!o.status.success(), "{all}");
        assert!(all.contains(says), "{all}");
        assert!(all.contains("eleventy.config.js"), "{all}");
    }
}

#[test]
fn a_filter_sees_the_templates_variables_as_they_are_at_each_call() {
    if !has_node() {
        return;
    }
    let more = r#"
  c.addFilter("lookup", function (name) { return seen.has("never") ? "" : JSON.stringify(this.ctx[name]); });
"#;
    let body = "---\nmine: {n}\nlist: [1, 2]\n---\n{% for i in range(0, 5) %}{{ 'mine' | lookup | safe }}{% endfor %}{% set mine = 'set' %}{{ 'mine' | lookup | safe }}{{ 'list' | lookup | safe }}{{ '$vars' | lookup | safe }}";
    let mut pages: Vec<(String, String)> = (0..100)
        .map(|n| (format!("p{n}.njk"), body.replace("{n}", &n.to_string())))
        .collect();
    pages.push(("_data/$vars.json".into(), "{\"v\": 1}".into()));
    let pages: Vec<(&str, &str)> = pages
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let t = site(&config(more), &pages);
    // With the order check, whose workers get the variables with each call.
    let (o, all) = run(t.path(), &["build"]);
    assert!(o.status.success(), "{all}");
    for n in 0..100 {
        assert_eq!(
            page(t.path(), &format!("p{n}")),
            format!("{}\"set\"[1,2]{{\"v\":1}}", n.to_string().repeat(5))
        );
    }
}
