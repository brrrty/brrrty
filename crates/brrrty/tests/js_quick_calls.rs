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
        // Filters are proven as soon as a call of one is made again.
        .env("BRRRTY_JS_PROOF_MS", "0")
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
    (n[0], n.get(1).copied().unwrap_or(0))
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
        compared < calls,
        "compared {compared} times for {calls} calls"
    );
    // It may take 2% of the time. How many comparisons that is depends on how busy the machine is.
    let line = all
        .lines()
        .find(|l| l.contains("comparing them took"))
        .unwrap_or_else(|| panic!("no time of the comparisons in the trace:\n{all}"));
    let us: Vec<u64> = line
        .split(|c: char| !c.is_ascii_digit())
        .filter_map(|w| w.parse().ok())
        .collect();
    let [took, longest, since] = us[..] else {
        panic!("{line}");
    };
    assert!(took <= since / 50 + longest + 2, "{line}");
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

/// A dated page's variables, which most of its calls find as the one before left them.
const DATED: &str = "---\ntitle: T{n}\ndate: 2024-01-02\n---\n";

#[test]
fn a_templates_variables_are_written_once_while_they_stay_the_same() {
    if !has_node() {
        return;
    }
    let more = r#"
  // Not only a lookup, which would be remembered.
  c.addFilter("v", function (name) { const all = this.getVariables(); return all[name]; });
"#;
    let body = "{% for i in range(0, 100) %}{{ 'title' | v }}{% endfor %}{% set title = 'set' %}{% for i in range(0, 100) %}{{ 'title' | v }}{% endfor %}";
    let pages: Vec<(String, String)> = (0..5)
        .map(|n| {
            let front = DATED.replace("{n}", &n.to_string());
            (format!("p{n}.njk"), format!("{front}{body}"))
        })
        .collect();
    let pages: Vec<(&str, &str)> = pages
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let t = site(&config(more), &pages);
    let (o, all) = run(t.path(), &["build", "--no-order-check"]);
    assert!(o.status.success(), "{all}");
    for n in 0..5 {
        assert_eq!(
            page(t.path(), &format!("p{n}")),
            format!("{}{}", format!("T{n}").repeat(100), "set".repeat(100))
        );
    }
    // What each function cost, which is what a slow site is looked at for.
    let (_, asked) = {
        let ended = all
            .find("the pages' calls ended")
            .expect("the calls' costs");
        counts(&all[ended..], "function #")
    };
    assert!(asked >= 1000, "{all}");
    let (written, calls) = counts(&all, "templates' variables were written");
    assert!(calls >= 1000, "{all}");
    // Each page has two sets of them.
    assert!(
        written <= 20,
        "written {written} times for {calls} calls
{all}"
    );
}

/// The variables are kept in Node by what they hold, so two pages may have the same ones: a date
/// is never the same object in two calls, as one a function changes late would show in the other.
#[test]
fn a_date_among_the_variables_is_each_calls_own() {
    if !has_node() {
        return;
    }
    let more = r#"
  const had = new Set();
  c.addFilter("again", function (name) { const d = this.ctx[name]; const again = had.has(d); had.add(d); return again + "" + (d === this.ctx[name]) + (d === Object.getOwnPropertyDescriptor(this.ctx, name).value) + d.getUTCFullYear(); });
  c.addFilter("raw", function (name) { calls++; const d = Object.getOwnPropertyDescriptor(this, "ctx").value[name]; const again = had.has(d); had.add(d); return again; });
  c.addFilter("names", function () { calls++; return Object.keys(this.ctx).filter((k) => k === "title" || k === "date" || k === "nope").join("-"); });
"#;
    let front = DATED.replace("{n}", "1");
    let body = format!(
        "{front}{{% set nope = nothing %}}{}|{}|{{{{ '' | names }}}}|{{{{ '' | names }}}}",
        "{{ 'date' | again }},".repeat(3),
        "{{ 'date' | raw }},".repeat(3),
    );
    let t = site(&config(more), &[("a.njk", &body), ("b.njk", &body)]);
    let (o, all) = run(t.path(), &["build", "--no-order-check"]);
    assert!(o.status.success(), "{all}");
    for p in ["a", "b"] {
        assert_eq!(
            page(t.path(), p),
            format!(
                "{}|{}|title-date-nope|title-date-nope",
                "falsetruetrue2024,".repeat(3),
                "false,".repeat(3)
            )
        );
    }
}

/// A change to a date of `this.ctx` refuses the page, however often its variables were sent.
#[test]
fn a_date_among_the_variables_that_a_later_call_changes_is_refused() {
    if !has_node() {
        return;
    }
    let more = r#"
  c.addFilter("year", function (name) { calls++; const d = this.ctx[name]; if (calls > 5) d.setUTCFullYear(1999); return d.getUTCFullYear(); });
"#;
    let body = format!(
        "{}{}",
        DATED.replace("{n}", "1"),
        "{{ 'date' | year }}".repeat(8)
    );
    let t = site(&config(more), &[("a.njk", &body)]);
    let (o, all) = run(t.path(), &["build", "--no-order-check"]);
    assert!(!o.status.success(), "{all}");
    assert!(all.contains("changes the data it is given"), "{all}");
}

/// 11ty gives every call the same `Date`, so a change to one a filter kept from an earlier call
/// shows in later reads (`2024 1990 1990`). Brrrty can't follow that.
#[test]
fn a_date_kept_from_an_earlier_call_that_a_later_one_changes_is_refused() {
    if !has_node() {
        return;
    }
    for (read, arg) in [
        ("this.ctx[name]", "'date'"),
        ("this.page[name]", "'date'"),
        ("name", "date"),
    ] {
        let more = format!(
            r#"
  let kept;
  c.addFilter("year", function (name) {{ if (kept) kept.setUTCFullYear(1990); kept = {read}; return kept.getUTCFullYear(); }});
"#
        );
        let body = format!(
            "{}{}",
            DATED.replace("{n}", "1"),
            format!("{{{{ {arg} | year }}}} ").repeat(3)
        );
        let t = site(&config(&more), &[("a.njk", &body)]);
        let (o, all) = run(t.path(), &["build"]);
        assert!(!o.status.success(), "{read}: {all}");
        assert!(
            all.contains("changes the data it is given"),
            "{read}: {all}"
        );
    }
}

/// `this.page.date` is the page's own `Date` in 11ty too: a change to it shows in every later read
/// (`2023 2022 2022`), so a call that makes one is refused.
#[test]
fn a_change_to_this_page_date_is_refused() {
    if !has_node() {
        return;
    }
    let change = "const d = this.page.date; d.setUTCFullYear(d.getUTCFullYear() - 1); return d.getUTCFullYear();";
    let more = format!(
        r#"
  c.addFilter("back", function () {{ {change} }});
  c.addShortcode("back", function () {{ {change} }});
  c.addTransform("t", function (content) {{ if (this.page.url === "/t/") {{ {change} }} return content; }});
"#
    );
    for (name, text) in [
        ("a.njk", "{{ '' | back }}"),
        ("a.njk", "{% back %}"),
        ("a.liquid", "{{ '' | back }}"),
        ("a.liquid", "{% back %}"),
        ("t.njk", "t"),
    ] {
        let body = format!("{}{text}", DATED.replace("{n}", "1"));
        let t = site(&config(&more), &[(name, &body)]);
        let (o, all) = run(t.path(), &["build"]);
        assert!(!o.status.success(), "{name} {text}: {all}");
        assert!(
            all.contains("changes the data it is given"),
            "{name} {text}: {all}"
        );
    }
}

/// Keeping a date and reading it later changes nothing, and neither does setting a copy or a
/// date of the function's own, or a change undone before the call returns.
#[test]
fn a_kept_date_that_is_only_read_builds() {
    if !has_node() {
        return;
    }
    let more = r#"
  let kept;
  const own = new Date(0);
  c.addFilter("year", function (name) {
    if (kept) { const copy = new Date(kept); copy.setUTCFullYear(1990); const t = kept.getTime(); kept.setUTCFullYear(1990); kept.setTime(t); }
    own.setUTCFullYear(2000);
    kept = this.ctx[name];
    return kept.getUTCFullYear();
  });
"#;
    let body = format!(
        "{}{}",
        DATED.replace("{n}", "1"),
        "{{ 'date' | year }};".repeat(3)
    );
    let t = site(&config(more), &[("a.njk", &body)]);
    let (o, all) = run(t.path(), &["build"]);
    assert!(o.status.success(), "{all}");
    assert_eq!(page(t.path(), "a"), "2024;".repeat(3));
}

/// An Invalid Date is the same one in every call in 11ty too: a change to it shows in later reads
/// (`NaN 1970`), whether the call was handed it or kept it from an earlier one.
#[test]
fn a_change_to_an_invalid_date_is_refused() {
    if !has_node() {
        return;
    }
    for (filters, body) in [
        (
            r#"
  c.addFilter("mk", () => new Date(NaN));
  c.addFilter("f", (d) => { const y = d.getUTCFullYear(); d.setTime(0); return y; });
"#,
            "{% set z = 'x' | mk %}{{ z | f }} {{ z | f }}",
        ),
        (
            r#"
  let kept;
  c.addFilter("mk", () => new Date(NaN));
  c.addFilter("f", (d) => { if (kept) kept.setTime(0); kept = d; return d.getUTCFullYear(); });
"#,
            "{% set z = 'x' | mk %}{% set w = 'y' | mk %}{{ z | f }} {{ w | f }} {{ z | f }}",
        ),
        (
            r#"
  let kept;
  c.addFilter("mk", () => new Date(NaN));
  c.addFilter("f", function (name) { const d = Object.getOwnPropertyDescriptor(this, "ctx").value[name]; if (kept) kept.setTime(0); kept = d; return d.getUTCFullYear(); });
"#,
            "{% set z = 'x' | mk %}{{ 'z' | f }} {{ 'z' | f }}",
        ),
    ] {
        let t = site(&config(filters), &[("a.njk", body)]);
        let (o, all) = run(t.path(), &["build"]);
        assert!(!o.status.success(), "{body}: {all}");
        assert!(
            all.contains("changes the data it is given"),
            "{body}: {all}"
        );
    }
}

/// Reading an Invalid Date changes nothing, and neither does setting it to an invalid time again.
#[test]
fn an_invalid_date_that_is_only_read_builds() {
    if !has_node() {
        return;
    }
    let more = r#"
  let kept;
  c.addFilter("mk", () => new Date(NaN));
  c.addFilter("f", (d) => { if (kept) kept.setTime(NaN); kept = d; return d.getUTCFullYear(); });
"#;
    let body = "{% set z = 'x' | mk %}{{ z | f }} {{ z | f }} {{ z | f }}";
    let t = site(&config(more), &[("a.njk", body)]);
    let (o, all) = run(t.path(), &["build"]);
    assert!(o.status.success(), "{all}");
    assert_eq!(page(t.path(), "a"), "NaN NaN NaN");
}

/// How many calls reached Node, and the page, for a page that makes `calls`.
fn calls_of(config: &str, page_text: &str) -> (u64, String) {
    let t = site(config, &[("a.njk", page_text)]);
    let (o, all) = run(t.path(), &["build", "--no-order-check"]);
    assert!(o.status.success(), "{all}");
    let (_, calls) = counts(&all, "built-in prototypes were compared");
    (calls, page(t.path(), "a"))
}

/// A filter that reads a `const` from around it holding a text gives the same for the same
/// arguments: nothing can change that `const`.
#[test]
fn a_filter_that_reads_an_outer_constant_is_called_once_per_argument() {
    if !has_node() {
        return;
    }
    let config = r#"
const { UNSET_BY_THE_TEST: unset } = process.env;
module.exports = (c) => {
  const prefix = ["/", "docs"].join("");
  c.addFilter("link", function (u) { return unset ? u : `${prefix}/${u}`; });
};
"#;
    let page_text = "{% for n in range(0, 400) %}{{ \"x\" | link }} {% endfor %}";
    let (calls, html) = calls_of(config, page_text);
    assert!(calls <= 10, "{calls} calls");
    assert_eq!(html, "/docs/x ".repeat(400));
}

/// What isn't a `const` that holds a text or a number for good is read by a call each time.
#[test]
fn a_filter_that_reads_an_outer_name_that_can_change_is_called_every_time() {
    if !has_node() {
        return;
    }
    for (outer, body) in [
        // Set again by the filter `next`.
        ("let n = 0; const step = () => { n += 1; };", "u + n"),
        ("var n = 0; const step = () => { n += 1; };", "u + n"),
        // An object, whose members change.
        (
            "const o = { n: 0 }; const step = () => { o.n += 1; };",
            "u + o.n",
        ),
        (
            "const l = []; const step = () => { l.push(1); };",
            "u + l.length",
        ),
        // The one it reads is the `let` nearest to it, not the `const` further out.
        (
            "const n = 0; let step; let f; { let n = 0; step = () => { n += 1; }; f = (u) => u + n; }",
            "",
        ),
    ] {
        let filter = if body.is_empty() {
            "f".to_string()
        } else {
            format!("(u) => {body}")
        };
        let config = format!(
            "{outer}\nmodule.exports = (c) => {{\n  c.addFilter(\"next\", () => {{ step(); return \"\"; }});\n  c.addFilter(\"show\", {filter});\n}};\n"
        );
        let page_text =
            "{% for i in range(0, 3) %}{{ \"x\" | show }}{{ \"\" | next }} {% endfor %}";
        let (_, html) = calls_of(&config, page_text);
        assert_eq!(html, "x0 x1 x2 ", "{outer}");
    }
}

/// A helper function of the file that nothing assigns again, and a table that the file only looks
/// things up in, are the same in every call.
#[test]
fn a_filter_that_calls_a_helper_or_reads_a_table_is_called_once_per_argument() {
    if !has_node() {
        return;
    }
    let config = r#"
const TABLE = { a: "A!" };
const MONTHS = ["jan", "feb"];
function up(s) { return s.toUpperCase(); }
module.exports = (c) => {
  c.addFilter("table", (k) => TABLE[k] || k);
  c.addFilter("helper", (s) => up(s) + "!");
  c.addFilter("month", (s) => { const [, m] = s.split("-").map(Number); return up(MONTHS[m - 1].slice(0, 2)); });
};
"#;
    let page_text = "{% for n in range(0, 400) %}{{ \"a\" | table }} {{ \"b\" | table }} {{ \"c\" | helper }} {{ \"2026-02\" | month }} {% endfor %}";
    let (calls, html) = calls_of(config, page_text);
    assert!(calls <= 10, "{calls} calls");
    assert_eq!(html, "A! b C! FE ".repeat(400));
}

/// A table something may change, and a helper that is set again or keeps something, count each call.
#[test]
fn a_filter_whose_helper_or_table_can_change_is_called_every_time() {
    if !has_node() {
        return;
    }
    for (outer, body) in [
        // A table something writes to.
        (
            "const T = { x: 0 }; const step = () => { T.x += 1; };",
            "u + T[u]",
        ),
        // One that other code has: here, and in whatever loads the file.
        (
            "const T = { x: 0 }; const bump = (o) => { o.x += 1; }; const step = () => bump(T);",
            "u + T[u]",
        ),
        (
            "const T = { x: 0 }; module.exports.T = T; const own = module.exports; const step = () => { own.T.x += 1; };",
            "u + T[u]",
        ),
        // A helper that is assigned again, and one that keeps something.
        (
            "let n = 0; function h() { return 0; } const step = () => { n += 1; const m = n; h = () => m; };",
            "u + h()",
        ),
        (
            "let n = 0; function h() { return n; } const step = () => { n += 1; };",
            "u + h()",
        ),
    ] {
        let config = format!(
            "{outer}\nmodule.exports = (c) => {{\n  c.addFilter(\"next\", () => {{ step(); return \"\"; }});\n  c.addFilter(\"show\", (u) => {body});\n}};\n"
        );
        let page_text =
            "{% for i in range(0, 3) %}{{ \"x\" | show }}{{ \"\" | next }} {% endfor %}";
        let (_, html) = calls_of(&config, page_text);
        assert_eq!(html, "x0 x1 x2 ", "{outer}");
    }
}

#[test]
fn a_filter_that_takes_its_argument_apart_is_called_once_per_argument() {
    if !has_node() {
        return;
    }
    let config = r#"
module.exports = (c) => {
  c.addFilter("route", (slug, { by }) => (by === "added" ? `/${slug}/latest/` : `/${slug}/`));
  c.addFilter("classes", (v) => Object.entries(v).map(([key, value]) => `${key}:${value}`).join(" "));
};
"#;
    let page_text = "{% for n in range(0, 400) %}{{ \"x\" | route({ by: \"added\" }) }} {{ { sm: \"a\", md: \"b\" } | classes }} {% endfor %}";
    let (calls, html) = calls_of(config, page_text);
    assert!(calls <= 10, "{calls} calls");
    assert_eq!(html, "/x/latest/ sm:a md:b ".repeat(400));
}

/// Filters that only look up one of the template's variables give the same while it holds the
/// same, so Node isn't asked again.
const LOOKUPS: &str = r#"
  c.addFilter("v", function (s) { return this.getVariables()[s]; });
  c.addFilter("w", function (name) {
    // A name with a dash in it.
    return this.ctx[name];
  });
"#;

#[test]
fn a_filter_that_looks_up_a_variable_is_called_once_per_page_and_name() {
    if !has_node() {
        return;
    }
    let body = "{% for n in range(0, 20) %}{{ 'title' | v }}{{ 'a-b' | w }}{% endfor %}";
    let pages: Vec<(String, String)> = (0..50)
        .map(|n| {
            let front = format!("---\ntitle: T{n}\na-b: B{n}\n---\n");
            (format!("p{n}.njk"), format!("{front}{body}"))
        })
        .collect();
    let pages: Vec<(&str, &str)> = pages
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let t = site(&config(LOOKUPS), &pages);
    let (o, all) = run(t.path(), &["build", "--no-order-check"]);
    assert!(o.status.success(), "{all}");
    for n in 0..50 {
        assert_eq!(
            page(t.path(), &format!("p{n}")),
            format!("T{n}B{n}").repeat(20)
        );
    }
    let (_, calls) = counts(&all, "built-in prototypes were compared");
    // Two names a page, and the first calls, made again with the variables.
    assert!(calls <= 120, "{calls} calls\n{all}");
}

/// What is remembered of a lookup follows the variable's value, not only the name.
#[test]
fn a_lookup_of_a_variable_gives_what_it_holds_then() {
    if !has_node() {
        return;
    }
    let body = "---\ntitle: a\nlist: [1, 2]\n---\n{% for n in range(0, 3) %}{{ 'title' | v }}{{ 'title' | w }}{% endfor %}{% set title = 'b' %}{{ 'title' | v }}{{ 'title' | w }}{% set title = 'a' %}{{ 'title' | v }}|{{ 'list' | v }}{% set list = [3] %}{{ 'list' | v }}|{{ 'later' | v }}{% set later = 'some' %}{{ 'later' | v }}|{% set title = 5 %}{{ ('title' | v) + 1 }}{% set title = '5' %}{{ ('title' | v) + 1 }}";
    let t = site(&config(LOOKUPS), &[("a.njk", body), ("b.njk", body)]);
    for flags in [&["build", "--no-order-check"][..], &["build"]] {
        let (o, all) = run(t.path(), flags);
        assert!(o.status.success(), "{all}");
        for p in ["a", "b"] {
            assert_eq!(page(t.path(), p), "aaaaaabba|1,23|some|651", "{flags:?}");
        }
    }
}

/// A variable Brrrty can't hand over still refuses the page, though the same name was remembered.
#[test]
fn a_lookup_of_a_variable_that_cant_be_handed_over_is_still_refused() {
    if !has_node() {
        return;
    }
    let body = "---\ntitle: a\n---\n{{ 'title' | v }}{{ 'title' | v }}{% set title = 'x' | safe %}{{ 'title' | v }}";
    let t = site(&config(LOOKUPS), &[("a.njk", body)]);
    let (o, all) = run(t.path(), &["build", "--no-order-check"]);
    assert!(!o.status.success(), "{all}");
    assert!(all.contains("can't hand to a function"), "{all}");
}

/// A function proven to use only its arguments can leave nothing behind, so nothing is looked at
/// around its calls (#1313). What it gives, throws or can't hand over is as for any other: each
/// filter here has a twin that isn't proven, as it reads a variable that may change.
#[test]
fn calls_of_a_proven_function_are_answered_at_once_and_give_the_same() {
    if !has_node() {
        return;
    }
    let bodies = [
        "{ x: v.t.toUpperCase(), n: [v.n, -0, NaN, null] }",
        "v.t + `<${v.n}>`",
        "v.none",
        "v.n / 0",
        "v.tags",
        "v.n % 2 ? v : v.tags",
        "Object.keys(v).join()",
        "v.t.length > 2 && v.tags.map((t) => t + '!')",
    ];
    let filters: String = bodies
        .iter()
        .enumerate()
        .map(|(n, b)| {
            format!(
                "  c.addFilter(\"p{n}\", (v) => ({b}));\n  c.addFilter(\"q{n}\", (v) => (moves, {b}));\n"
            )
        })
        .collect();
    let config = format!("let moves = 0;\nmodule.exports = (c) => {{\n  moves++;\n{filters}}};\n");
    let shown: String = (0..bodies.len())
        .map(|n| format!("{{{{ v | p{n} | dump }}}} = {{{{ v | q{n} | dump }}}}\n"))
        .collect();
    let list: Vec<String> = (0..40)
        .map(|n| format!("{{\"t\":\"t\u{e9}{n}\",\"n\":{n},\"tags\":[\"a{n}\",\"b\"]}}"))
        .collect();
    let list = format!("[{}]", list.join(","));
    let page_text = format!("{{% for v in list %}}{shown}{{% endfor %}}");
    let t = site(
        &config,
        &[("_data/list.json", &list), ("a.njk", &page_text)],
    );
    for args in [&["build", "--no-order-check"][..], &["build"]] {
        let (o, all) = run(t.path(), args);
        assert!(o.status.success(), "{all}");
        let said = page(t.path(), "a");
        let lines: Vec<&str> = said.lines().filter(|l| l.contains(" = ")).collect();
        assert_eq!(lines.len(), 40 * bodies.len(), "{said}");
        for (i, line) in lines.iter().enumerate() {
            let (proven, other) = line.split_once(" = ").unwrap();
            assert_eq!(proven, other, "{}", bodies[i % bodies.len()]);
        }
        let (at_once, _) = counts(&all, "calls of proven functions were answered at once");
        assert!(at_once >= 200, "{all}");
    }
}

#[test]
fn a_proven_function_that_throws_is_named_as_any_other() {
    if !has_node() {
        return;
    }
    let config = "module.exports = (c) => {\n  c.addFilter(\"first\", (v) => v.none.first);\n};\n";
    let t = site(
        config,
        &[
            ("_data/v.json", "{\"list\":[{\"a\":1}]}"),
            ("a.njk", "{% for x in v.list %}{{ x | first }}{% endfor %}"),
        ],
    );
    let (o, all) = run(t.path(), &["build", "--no-order-check"]);
    assert!(!o.status.success(), "{all}");
    assert!(
        all.contains("Cannot read properties of undefined (reading 'first')"),
        "{all}"
    );
    assert!(all.contains("eleventy.config.js:2"), "{all}");
}

/// What another function left running still stops the build, though only proven ones are called
/// after it.
#[test]
fn a_late_write_is_seen_where_only_proven_functions_are_called_after_it() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = (c) => {
  c.addAsyncShortcode("wait", () => new Promise((r) => setTimeout(r, 60)));
  c.addFilter("late", (v) => { setTimeout(() => { v[0].n = 9; }, 5); return ""; });
  c.addFilter("show", (v) => v.n + "!");
};
"#;
    let pages = [
        ("_data/list.json", "[{\"n\":1},{\"n\":2}]"),
        (
            "a.njk",
            "{{ list | late }}{% wait %}{% for v in list %}{{ v | show }}{% endfor %}",
        ),
    ];
    let (o, all) = run(site(config, &pages).path(), &["build", "--no-order-check"]);
    assert!(!o.status.success(), "{all}");
}

/// What a data file gave, Node has already: where a function there reads a page's data, it isn't
/// sent all of that again (#1313). A function that does read it sees the same as on any build.
#[test]
fn what_a_data_file_gave_is_not_sent_back_to_node() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = (c) => {
  let calls = 0;
  c.addFilter("count", (l) => `${++calls && l.length} ${l[1].in.deep[0]} ${l === l.self} ${Object.keys(l[2])} ${JSON.stringify(l[3]).slice(0, 60)}`);
};
"#;
    let data = "module.exports = () => Array.from({ length: 3000 }, (_, n) => (\n\
        { 'name': `\u{e9} \"${n}\"`, 2: undefined, 1: -0, in: { deep: [`d${n}`, null, NaN] }, text: 'x'.repeat(100) }));\n";
    let computed = "module.exports = { eleventyComputed: {\n\
        a: (d) => { Math.abs(1); return d.title + '!'; },\n\
        b: (d) => { Math.abs(1); return d.big ? `${d.reads ? d.big[7].name + Object.is(d.big[7][1], -0) + ('2' in d.big[7]) : 'no'}` : 'none'; },\n} };\n";
    let page = |title: &str, more: &str| {
        format!(
            "---\ntitle: {title}\n{more}---\n{{{{ a }}}} {{{{ b | safe }}}} {{{{ big[7].name | safe }}}}\n"
        )
    };
    let (one, two) = (page("one", ""), page("two", "reads: true\n"));
    let t = site(
        config,
        &[
            ("_data/big.js", data),
            ("p/p.11tydata.js", computed),
            ("p/one.njk", &one),
            ("p/two.njk", &two),
        ],
    );
    let (o, all) = run(t.path(), &["build", "--no-order-check"]);
    assert!(o.status.success(), "{all}");
    let checked = |t: &tempfile::TempDir| {
        assert_eq!(page_of(t, "p/one"), "one! no \u{e9} \"7\"");
        assert_eq!(
            page_of(t, "p/two"),
            "two! \u{e9} \"7\"truetrue \u{e9} \"7\""
        );
    };
    checked(&t);
    let sent = sent_mb(&all);
    assert!(sent < 0.1, "{sent} MB of definitions\n{all}");
    // As the order check has it, with everything sent, and for a filter that is handed the value.
    fs::write(t.path().join("c.njk"), "{{ big | count | safe }}").unwrap();
    let said: Vec<String> = [&["build", "--no-order-check"][..], &["build"]]
        .iter()
        .map(|args| {
            let (o, all) = run(t.path(), args);
            assert!(o.status.success(), "{all}");
            checked(&t);
            page_of(&t, "c")
        })
        .collect();
    assert_eq!(
        said[0],
        "3000 d1 false 1,2,name,in,text {\"1\":0,\"name\":\"\u{e9} \\\"3\\\"\",\"in\":{\"deep\":[\"d3\",null,null]},\"text"
    );
    assert_eq!(said[0], said[1]);
}

fn page_of(t: &tempfile::TempDir, name: &str) -> String {
    page(t.path(), name).trim().to_string()
}

/// How many megabytes of definitions the trace says were sent by the end.
fn sent_mb(all: &str) -> f64 {
    let line = all
        .lines()
        .find(|l| l.contains("the pages' calls ended"))
        .unwrap_or_else(|| panic!("no end of the calls in the trace:\n{all}"));
    let from = line.split("definitions (").nth(1).unwrap();
    from.split(' ').next().unwrap().parse().unwrap()
}

/// A page's text comes back from its transforms as it is, not as JSON to write and read again
/// (#1313), where no order check compares the replies. The page is the same, whatever is in it.
#[test]
fn a_transformed_page_comes_back_as_it_is() {
    if !has_node() {
        return;
    }
    // Neither can be proven pure. Text that looks like a frame of the worker's must not be read as one.
    let first = r#"  let n = 0;
  c.addTransform("one", (s) => { n++; return s.replace("MARK", "\x1eBRRRTY s 1 0 5\n{\"ok\"}\\ \u2028 \u0001\t"); });
"#;
    let second = r#"  let m = 0;
  c.addTransform("two", async function (s) { m++; if (this.page.url === "/bytes/") return Buffer.from(s + "buffer"); return this.page.url === "/short/" ? "short \u{1f600}" : s + this.page.url; });
"#;
    let long = "<p class=\"a\">caf\u{e9} \u{1f600} \\n 'x'</p>\n".repeat(400);
    let marked = format!("MARK{long}");
    for config in [first.to_string(), format!("{first}{second}")] {
        let config = format!("module.exports = (c) => {{\n{config}}};\n");
        let t = site(
            &config,
            &[
                ("long.html", &marked),
                ("bytes.html", &marked),
                ("short.html", "MARK"),
            ],
        );
        let names = ["long", "bytes", "short"];
        let (o, all) = run(t.path(), &["build", "--no-order-check"]);
        assert!(o.status.success(), "{all}");
        let raw = names.map(|n| page(t.path(), n));
        assert_eq!(counts(&all, "results came back as they are").0, 2, "{all}");
        let mark = "\u{1e}BRRRTY s 1 0 5\n{\"ok\"}\\ \u{2028} \u{1}\t";
        assert!(raw[0].starts_with(&format!("{mark}{long}")));
        // As JSON, for the order check to compare.
        let (o, all) = run(t.path(), &["build"]);
        assert!(o.status.success(), "{all}");
        assert!(!all.contains("results came back as they are"), "{all}");
        assert_eq!(raw, names.map(|n| page(t.path(), n)));
    }
}

/// Half a character can't be written to a file: it is refused as it is with the order check.
#[test]
fn a_transform_that_gives_half_a_character_is_answered_as_before() {
    if !has_node() {
        return;
    }
    let config = "module.exports = (c) => {\n  let n = 0;\n  c.addTransform(\"half\", (s) => { n++; return s + \"\\ud83d\"; });\n};\n";
    let long = "x".repeat(9000);
    let said = [&["build", "--no-order-check"][..], &["build"]].map(|args| {
        let t = site(config, &[("a.html", &long)]);
        let (o, all) = run(t.path(), args);
        let error: Vec<String> = all
            .lines()
            .filter(|l| l.contains("half") && !l.starts_with("note:"))
            .map(str::to_string)
            .collect();
        (
            o.status.success(),
            error,
            fs::read(t.path().join("_site/a/index.html")).ok(),
        )
    });
    assert_eq!(said[0], said[1]);
}

/// How many calls of functions went to Node, all functions together.
fn calls_made(all: &str) -> u64 {
    all.lines()
        .filter_map(|l| l.split_once("function #")?.1.split_once(": "))
        .filter_map(|(_, rest)| rest.split(' ').next()?.parse::<u64>().ok())
        .sum()
}

/// Brrrty writes what such a filter gives of a text or a number by itself, so a new value takes no
/// trip to Node (#1787).
#[test]
fn a_filter_that_only_gives_json_stringify_doesnt_go_to_node_for_each_text() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = (c) => {
  c.addFilter("json", (v) => {
    return JSON.stringify(v);
  });
  return { dir: { input: "src" }, markdownTemplateEngine: "njk" };
};
"#;
    let pages: Vec<(String, String)> = (1..=1500)
        .map(|n| {
            (
                format!("src/p{n}.md"),
                format!("---\ntitle: \"Page {n}\"\nn: {n}\n---\n{{{{ title | json | safe }}}} {{{{ page.url | json | safe }}}} {{{{ page.inputPath | json | safe }}}} {{{{ n | json | safe }}}}\n"),
            )
        })
        .collect();
    let pages: Vec<(&str, &str)> = pages
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let t = site(config, &pages);
    for args in [&["build"][..], &["build", "--no-order-check"]] {
        let (o, all) = run(t.path(), args);
        assert!(o.status.success(), "{all}");
        let made = calls_made(&all);
        assert!(made < 10, "{made} calls went to Node:\n{all}");
        for n in [1, 2, 1500] {
            assert_eq!(
                page(t.path(), &format!("p{n}")),
                format!(
                    "<p>&quot;Page {n}&quot; &quot;/p{n}/&quot; &quot;./src/p{n}.md&quot; {n}</p>\n"
                )
            );
        }
    }
}

/// Values a page can hold, as JavaScript: all that `JSON.stringify` writes in a way of its own.
const JSON_VALUES: &str = r#"[
  "", "plain", "a \"quoted\" \\ back/slash </script> & <b>", "\b\f\n\r\t\v\0\u0001\u001f\u007f\u0080", "\u2028\u2029\ufeff\uffff",
  "h\u00e9 \u{1f600} e\u0301", "__proto__", "1", 0, -0, 1, -1.5, 0.1, 1e21, 1e-7, 123456789012345680000, 5e-324, 1.7976931348623157e308,
  9007199254740993, NaN, Infinity, -Infinity, true, false, null, undefined, [], [1, "a", null], {}, { a: 1, b: [NaN] }, new Date(0),
]"#;

/// A page that puts each value through the filters `a` and `b`, which are to give the same.
const BOTH: &str = "{% for v in values %}{{ v | a | safe }}\n{% endfor %}=\n{% for v in values %}{{ v | b | safe }}\n{% endfor %}=\n{{ missing | a | safe }}=\n{{ missing | b | safe }}";

/// `b` counts its calls, so it isn't proven and each goes to Node.
fn both(before: &str, a: &str) -> tempfile::TempDir {
    let config = format!(
        "{before}\nlet calls = 0;\nmodule.exports = (c) => {{\n  c.addGlobalData(\"values\", () => ({JSON_VALUES}));\n  c.addFilter(\"a\", {a});\n  c.addFilter(\"b\", (v) => {{ calls++; return JSON.stringify(v); }});\n}};\n"
    );
    site(&config, &[("x.njk", BOTH)])
}

fn halves(dir: &Path) -> [String; 4] {
    let text = page(dir, "x");
    let parts: Vec<String> = text.split("=\n").map(str::to_string).collect();
    parts.try_into().unwrap_or_else(|p| panic!("{p:?}"))
}

#[test]
fn what_brrrty_writes_for_a_json_filter_is_what_node_writes() {
    if !has_node() {
        return;
    }
    // `JSON.stringify` asks only objects for a `toJSON`, not a text or a number.
    let to_json = "for (const C of [String, Number, Boolean]) Object.defineProperty(C.prototype, \"toJSON\", { value: () => \"mine\", configurable: true });";
    for before in ["", to_json] {
        for a in [
            "(v) => { return JSON.stringify(v); }",
            "v => JSON.stringify(v)",
            "function json(v) { return JSON.stringify(v) }",
        ] {
            let t = both(before, a);
            let (o, all) = run(t.path(), &["build", "--no-order-check"]);
            assert!(o.status.success(), "{before} {a}\n{all}");
            let [a1, b1, a2, b2] = halves(t.path());
            assert_eq!(a1, b1, "{before} {a}");
            assert_eq!(a2, b2, "{before} {a}");
            assert!(a1.contains("\n\"plain\"\n"), "{a1}");
        }
    }
}

/// Filters whose text looks like it, but that don't give JavaScript's own `JSON.stringify`.
#[test]
fn a_json_stringify_of_the_sites_own_is_still_called() {
    if !has_node() {
        return;
    }
    let replaced =
        "const own = JSON.stringify; JSON.stringify = (v) => \"mine\" + own.call(JSON, v);";
    let native = "JSON.stringify = String;";
    let shadowed = "const own = globalThis.JSON; const JSON = { stringify: (v) => \"mine\" + own.stringify(v) };";
    for (before, plain) in [
        (replaced, "mine\"plain\""),
        (native, "plain"),
        (shadowed, "mine\"plain\""),
    ] {
        let t = both(before, "(v) => { return JSON.stringify(v); }");
        let (o, all) = run(t.path(), &["build", "--no-order-check"]);
        assert!(o.status.success(), "{before}\n{all}");
        let [a1, b1, a2, b2] = halves(t.path());
        assert_eq!(a1, b1, "{before}");
        assert_eq!(a2, b2, "{before}");
        assert!(a1.contains(&format!("\n{plain}\n")), "{before}\n{a1}");
    }
}

/// Brrrty must find out which `JSON` a filter means without running the site's code: one of its own
/// that counts its calls would then be a call ahead of 11ty's.
#[test]
fn a_json_of_the_sites_own_is_called_once_for_each_use() {
    if !has_node() {
        return;
    }
    let counts = "{ stringify: (v) => v + \":\" + n++ }";
    let (common, module) = ("module.exports = (c) => {", "export default (c) => {");
    let filter = "c.addFilter(\"json\", (v) => JSON.stringify(v));";
    let commonjs = [
        // Around the whole file, in the function around the filter, and in a block of it.
        format!("let n = 0;\nconst JSON = {counts};\n{common} {filter} }};"),
        format!("let n = 0;\n{common} const JSON = {counts}; {filter} }};"),
        format!("let n = 0;\n{common} {{ let JSON = {counts}; {filter} }} }};"),
        // As a parameter, and as a member of an object that `with` looks names up in.
        format!("let n = 0;\n{common} ((JSON) => {{ {filter} }})({counts}); }};"),
        format!(
            "let n = 0;\n{common} with (Object.create({{ JSON: {counts} }})) {{ {filter} }} }};"
        ),
        // Given its value only after the filter is made, and declared by an `eval`.
        format!("let n = 0;\n{common} {filter} var JSON = {counts}; }};"),
        format!(
            "let n = 0;\nmodule.exports = function (c) {{ eval('var JSON = {counts}'); {filter} }};"
        ),
        // In place of JavaScript's own.
        format!("let n = 0;\nglobalThis.JSON = {{ ...JSON, ...{counts} }};\n{common} {filter} }};"),
        // That of another global object.
        format!(
            "let n = 0;\nconst other = require(\"node:vm\").createContext({{}});\nother.JSON = {counts};\n{common} c.addFilter(\"json\", require(\"node:vm\").runInContext(\"(v) => JSON.stringify(v)\", other)); }};"
        ),
    ];
    let modules = [
        format!("let n = 0;\nconst JSON = {counts};\n{module} {filter} }};"),
        format!("import {{ JSON }} from \"./own.js\";\n{module} {filter} }};"),
    ];
    let own = format!("let n = 0;\nexport const JSON = {counts};\n");
    let x = ("src/x.njk", "{{ 'a' | json }} {{ 'b' | json }}");
    let input = "{ dir: { input: \"src\" } }";
    for (config, kind) in
        (commonjs.iter().map(|c| (c, "commonjs"))).chain(modules.iter().map(|c| (c, "module")))
    {
        let config = config
            .strip_suffix(" };")
            .map(|c| format!("{c} return {input}; }};\n"))
            .unwrap();
        let package = format!("{{ \"type\": \"{kind}\" }}");
        let mut files = vec![x, ("package.json", package.as_str())];
        if kind == "module" {
            files.push(("own.js", &own));
        }
        let t = site(&config, &files);
        let (o, all) = run(t.path(), &["build", "--no-order-check"]);
        assert!(o.status.success(), "{config}\n{all}");
        assert_eq!(page(t.path(), "x"), "a:0 b:1", "{config}");
    }
}

/// The names a file has around such a filter don't make it one to call, as long as none is `JSON`.
#[test]
fn a_json_filter_with_other_names_around_it_doesnt_go_to_node() {
    if !has_node() {
        return;
    }
    let body = "{ const mine = c; const other = () => [n, mine]; c.addGlobalData(\"other\", () => other().length); c.addFilter(\"json\", (v) => JSON.stringify(v)); }";
    for (config, kind) in [
        (
            format!("let n = 0;\nmodule.exports = (c) => {body};\n"),
            "commonjs",
        ),
        (
            format!(
                "import {{ sep }} from \"node:path\";\nexport let n = sep;\nexport default function (c) {body}\n"
            ),
            "module",
        ),
    ] {
        let package = format!("{{ \"type\": \"{kind}\" }}");
        let x = "{% for i in range(50) %}{{ i | json }}{% endfor %}";
        let t = site(&config, &[("package.json", &package), ("x.njk", x)]);
        let (o, all) = run(t.path(), &["build", "--no-order-check"]);
        assert!(o.status.success(), "{config}\n{all}");
        let made = calls_made(&all);
        assert!(made < 10, "{config}\n{made} calls went to Node:\n{all}");
        let wrote: String = (0..50).map(|n| n.to_string()).collect();
        assert_eq!(page(t.path(), "x"), wrote);
    }
}

/// Two whose text has the same words as one that gives the JSON of its argument.
#[test]
fn a_filter_that_only_looks_like_json_stringify_is_still_called() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = (c) => {
  c.addFilter("nothing", (v) => { return
    JSON.stringify(v); });
  c.addFilter("its_own", (JSON) => JSON.stringify(JSON));
};
"#;
    let t = site(config, &[("x.njk", "[{{ 'a' | nothing }}]")]);
    let (o, all) = run(t.path(), &["build", "--no-order-check"]);
    assert!(o.status.success(), "{all}");
    assert_eq!(page(t.path(), "x"), "[]");
    let t = site(config, &[("x.njk", "[{{ 'a' | its_own }}]")]);
    let (o, all) = run(t.path(), &["build", "--no-order-check"]);
    assert!(!o.status.success(), "{all}");
    assert!(all.contains("JSON.stringify is not a function"), "{all}");
}

#[test]
fn a_call_that_replaces_json_stringify_stops_a_build_that_relies_on_it() {
    if !has_node() {
        return;
    }
    let config = r#"module.exports = (c) => {
  c.addFilter("json", (v) => JSON.stringify(v));
  c.addFilter("replace_it", (v) => { const own = JSON.stringify; JSON.stringify = (x) => "mine" + own.call(JSON, x); return v; });
};
"#;
    let t = site(
        config,
        &[(
            "x.njk",
            "{{ 'a' | json | safe }}{{ 'b' | replace_it }}{{ 'c' | json | safe }}",
        )],
    );
    let (o, all) = run(t.path(), &["build", "--no-order-check"]);
    assert!(!o.status.success(), "{all}");
    assert!(all.contains("replaces `JSON.stringify`"), "{all}");
}
