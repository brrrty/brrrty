//! A config filter that is a short pure function is called once per distinct input, not once per
//! use: a layout that runs `url` on every link of every page made one Node round trip each. A
//! filter that keeps state is still called every time, in order.

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

fn has_node() -> bool {
    let ok = Command::new("node").arg("--version").output().is_ok();
    if !ok {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node");
        eprintln!("skipped: no node on PATH");
    }
    ok
}

fn site(config: &str, pages: &[(String, String)]) -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    let mut files = vec![
        ("eleventy.config.js".to_string(), config.to_string()),
        (
            "package.json".to_string(),
            r#"{"type":"module"}"#.to_string(),
        ),
        (
            "brrrty.config.rhai".to_string(),
            "config.set_js_config(\"node\");\n".to_string(),
        ),
    ];
    files.extend_from_slice(pages);
    for (rel, body) in files {
        let p = t.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }
    t
}

/// A build that proves a filter as soon as a call of it is made again.
fn build(dir: &Path) -> Output {
    command(dir)
        .env("BRRRTY_JS_PROOF_MS", "0")
        .output()
        .expect("run brrrty")
}

fn command(dir: &Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_brrrty"));
    c.current_dir(dir)
        .args(["build"])
        .env("BRRRTY_JS_TRACE", "1")
        .env_remove("BRRRTY_JS_PROOF_MS")
        .env_remove("BRRRTY_NODE");
    c
}

fn text(o: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

/// The calls the trace counts for function `#n`.
fn calls_of(out: &str, n: u32) -> u64 {
    let head = format!("function #{n}: ");
    out.lines()
        .filter_map(|l| l.split(&head).nth(1))
        .filter_map(|rest| rest.split(" calls").next()?.parse().ok())
        .max()
        .unwrap_or_else(|| panic!("no calls of function #{n} in the trace:\n{out}"))
}

const URL: &str = r#"export default function (eleventyConfig) {
  eleventyConfig.addFilter("lnk", (u) => (!u ? "/" : typeof u !== "string" ? u : /^(https?:)?\/\//.test(u) ? u : u.startsWith("/") ? u : "/" + u));
  return { dir: { input: "src" } };
}
"#;

fn many_pages(pages: usize, body: &str) -> Vec<(String, String)> {
    (0..pages)
        .map(|i| (format!("src/p{i}.njk"), body.replace("{i}", &i.to_string())))
        .collect()
}

#[test]
fn a_pure_filter_is_called_once_per_distinct_input() {
    if !has_node() {
        return;
    }
    let body =
        "{{ \"a\" | lnk }}{{ \"/b/\" | lnk }}{{ \"https://x.test/\" | lnk }}{{ \"a\" | lnk }}p{i}";
    let t = site(URL, &many_pages(120, body));
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    let page = fs::read_to_string(t.path().join("_site/p7/index.html")).unwrap();
    assert_eq!(page.trim(), "/a/b/https://x.test//ap7");
    // 120 pages x 4 uses = 480 calls of 3 inputs.
    let calls = calls_of(&text(&o), 0);
    assert!(calls < 40, "{calls} calls of a pure filter\n{}", text(&o));
}

const COUNTER: &str = r#"let count = 0;
export default function (eleventyConfig) {
  eleventyConfig.addFilter("tick", (u) => { count++; return u; });
  eleventyConfig.addFilter("total", (u) => u + count);
  return { dir: { input: "src" } };
}
"#;

/// The functions of a data file are often methods of the object it gives. One that only uses its
/// arguments is called once for each text; one that reads something else isn't taken for one.
#[test]
fn a_pure_method_is_called_once_per_distinct_input() {
    if !has_node() {
        return;
    }
    let config = r#"export default function (eleventyConfig) {
  eleventyConfig.addFilter("lnk", { lnk(u) { return "/" + u; } }.lnk);
  return { dir: { input: "src" } };
}
"#;
    let helpers = r#"let n = 0;
export default {
  made: 0,
  words(text, least = 1) {
    const words = text.split(/\s/g).filter((w) => w.length >= least);
    return Math.ceil(words.length / 2);
  },
  delete({ length }) { return "-" + length; },
  made_by(text) { return text + this.made; },
  count(text) { return text + ++n; },
};
"#;
    let body = "{{ \"a\" | lnk }} {{ helpers.words(\"one two three\") }} {{ helpers.words(\"one two three\", 4) }} {{ helpers.delete(\"four\") }}";
    let mut pages = many_pages(120, body);
    pages.push(("src/_data/helpers.js".into(), helpers.into()));
    let t = site(config, &pages);
    let o = build(t.path());
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    for i in 0..120 {
        let page = fs::read_to_string(t.path().join(format!("_site/p{i}/index.html"))).unwrap();
        assert_eq!(page.trim(), "/a 2 1 -4", "p{i}");
    }
    let most = out
        .lines()
        .filter_map(|l| l.split_once("function #")?.1.split_once(": "))
        .filter_map(|(f, rest)| Some((f, rest.split_once(" calls")?.0.parse::<u64>().ok()?)))
        .max_by_key(|(_, calls)| *calls);
    assert!(most.is_some_and(|(_, calls)| calls < 60), "{most:?}\n{out}");

    let body = "{% for n in range(0, 20) %}{{ helpers.made_by(\"a\") }}{{ helpers.count(\"b\") }};{% endfor %}";
    let t = site(
        config,
        &[
            ("src/p.njk".into(), body.into()),
            ("src/_data/helpers.js".into(), helpers.into()),
        ],
    );
    let o = command(t.path())
        .env("BRRRTY_JS_PROOF_MS", "0")
        .arg("--no-order-check")
        .output()
        .expect("run brrrty");
    assert!(o.status.success(), "{}", text(&o));
    let html = fs::read_to_string(t.path().join("_site/p/index.html")).unwrap();
    let all: String = (1..=20).map(|n| format!("a0b{n};")).collect();
    assert_eq!(html, all);
}

#[test]
fn a_filter_that_keeps_state_runs_once_per_call() {
    if !has_node() {
        return;
    }
    let mut pages = many_pages(6, "{{ \"a\" | tick }}{{ \"a\" | tick }}");
    pages.push(("src/zz.njk".into(), "n={{ \"\" | total }}".into()));
    let t = site(COUNTER, &pages);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    let zz = fs::read_to_string(t.path().join("_site/zz/index.html")).unwrap();
    assert_eq!(zz.trim(), "n=12", "{}", text(&o));
    assert_eq!(calls_of(&text(&o), 0), 12, "{}", text(&o));
}

const TAGS: &str = r#"let count = 0;
export default function (eleventyConfig) {
  eleventyConfig.addFilter("displayTags", (tags) => { if (!Array.isArray(tags)) return []; return [...new Set(tags)].filter((t) => t !== "post"); });
  eleventyConfig.addFilter("tickTags", (tags) => { count++; return tags.map((t) => t + count); });
  return { dir: { input: "src" } };
}
"#;

#[test]
fn a_pure_filter_given_an_array_is_called_once_per_distinct_input() {
    if !has_node() {
        return;
    }
    let body = "{% for n in range(0, 5) %}{{ [\"post\", \"a\", \"a\"] | displayTags | join(\",\") }};{% endfor %}p{i}";
    let t = site(TAGS, &many_pages(60, body));
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    let page = fs::read_to_string(t.path().join("_site/p7/index.html")).unwrap();
    assert_eq!(page.trim(), "a;a;a;a;a;p7");
    let calls = calls_of(&text(&o), 0);
    assert!(calls < 10, "{calls} calls of a pure filter\n{}", text(&o));
}

#[test]
fn a_filter_that_keeps_state_given_an_array_runs_once_per_call() {
    if !has_node() {
        return;
    }
    let body = "{{ [\"a\"] | tickTags | join(\",\") }}";
    let t = site(TAGS, &many_pages(6, body));
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    let page = fs::read_to_string(t.path().join("_site/p5/index.html")).unwrap();
    assert_eq!(page.trim(), "a6", "{}", text(&o));
    assert_eq!(calls_of(&text(&o), 1), 6, "{}", text(&o));
}

/// A filter that counts on its own name keeps state: each use is a call (#988).
#[test]
fn a_filter_that_keeps_state_on_itself_runs_once_per_call() {
    if !has_node() {
        return;
    }
    let config = r#"export default function (eleventyConfig) {
  eleventyConfig.addFilter("n", function count(v) { count.n = (count.n || 0) + 1; return v + count.n; });
  return { dir: { input: "src" } };
}
"#;
    let pages: Vec<(String, String)> = ["a", "b", "c"]
        .iter()
        .map(|p| (format!("src/{p}.njk"), format!("{p}{{{{ \"k\" | n }}}}")))
        .collect();
    let t = site(config, &pages);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    for (page, want) in [("a", "ak1"), ("b", "bk2"), ("c", "ck3")] {
        let got = fs::read_to_string(t.path().join(format!("_site/{page}/index.html"))).unwrap();
        assert_eq!(got.trim(), want, "{}", text(&o));
    }
}

/// This filter can't be proven to use only its arguments (it calls a helper that a `let` holds, which
/// could be set again): `brrrtyPure` is the site's word that only its arguments count (#533).
const NICE_DATE: &str = r#"let format = (d) => d.toISOString().slice(0, 10);
export default function (eleventyConfig) {
  eleventyConfig.addFilter("niceDate", (d) => format(d) OPT);
  return { dir: { input: "src" } };
}
"#;

#[test]
fn a_filter_registered_pure_is_called_once_per_distinct_date() {
    if !has_node() {
        return;
    }
    let mut pages = many_pages(
        120,
        "---\ndate: 2024-01-02\n---\n{{ page.date | niceDate }} {{ page.date | niceDate }} p{i}",
    );
    pages.push((
        "src/other.njk".into(),
        "---\ndate: 2024-01-03\n---\n{{ page.date | niceDate }}".into(),
    ));
    for (opt, declared) in [(", { brrrtyPure: true }", true), ("", false)] {
        let t = site(&NICE_DATE.replace(" OPT", opt), &pages);
        let o = build(t.path());
        assert!(o.status.success(), "{}", text(&o));
        let read = |p: &str| fs::read_to_string(t.path().join("_site").join(p)).unwrap();
        assert_eq!(read("p7/index.html").trim(), "2024-01-02 2024-01-02 p7");
        assert_eq!(read("other/index.html").trim(), "2024-01-03");
        let calls = calls_of(&text(&o), 0);
        if declared {
            // 241 uses of 2 dates; pages rendering at once may each ask before the first answer.
            assert!(calls < 60, "{calls} calls\n{}", text(&o));
        } else {
            assert_eq!(calls, 241, "{}", text(&o));
        }
    }
}

/// `this` holds the page, which isn't one of the arguments: such a filter is called every time,
/// whatever the site declared.
#[test]
fn a_filter_registered_pure_that_reads_this_is_called_for_every_page() {
    if !has_node() {
        return;
    }
    let config = r#"export default function (eleventyConfig) {
  eleventyConfig.addFilter("here", function (v) { return v + this.page.url; }, { brrrtyPure: true });
  return { dir: { input: "src" } };
}
"#;
    let t = site(config, &many_pages(6, "{{ \"at \" | here }}"));
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    for i in 0..6 {
        let page = fs::read_to_string(t.path().join(format!("_site/p{i}/index.html"))).unwrap();
        assert_eq!(page.trim(), format!("at /p{i}/"));
    }
}

/// A filter that only builds dates from its argument and formats them needs no promise (#533).
const PROVEN_DATE: &str = r#"export default function (eleventyConfig) {
  eleventyConfig.addFilter("niceDate", function (when) {
    const day = new Date(new Date(when).toISOString());
    return new Intl.DateTimeFormat("en-GB", { year: "numeric", month: "long", day: "numeric", timeZone: "UTC" }).format(day);
  });
  eleventyConfig.addFilter("bump", (d) => { d.setUTCDate(d.getUTCDate() + 1); return d.toISOString().slice(0, 10); });
  return { dir: { input: "src" } };
}
"#;

#[test]
fn a_filter_that_only_formats_dates_is_called_once_per_distinct_date() {
    if !has_node() {
        return;
    }
    let mut pages = many_pages(
        120,
        "---\ndate: 2024-01-02\n---\n{{ page.date | niceDate }}, {{ \"2024-01-02\" | niceDate }} p{i}",
    );
    pages.push((
        "src/other.njk".into(),
        "---\ndate: 2024-01-03\n---\n{{ page.date | niceDate }}".into(),
    ));
    let t = site(PROVEN_DATE, &pages);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    let read = |p: &str| fs::read_to_string(t.path().join("_site").join(p)).unwrap();
    assert_eq!(
        read("p7/index.html").trim(),
        "2 January 2024, 2 January 2024 p7"
    );
    assert_eq!(read("other/index.html").trim(), "3 January 2024");
    // 241 uses of 3 values; pages rendering at once may each ask before the first answer.
    let calls = calls_of(&text(&o), 0);
    assert!(calls < 60, "{calls} calls\n{}", text(&o));
}

/// The zone dates are shown in is no argument: a call that changes it while pages render would
/// change what a remembered result should have been.
#[test]
fn a_filter_that_changes_the_time_zone_stops_a_build_that_remembers_dates() {
    if !has_node() {
        return;
    }
    let config = r#"export default function (eleventyConfig) {
  eleventyConfig.addFilter("hour", (d) => new Date(d).getHours());
  eleventyConfig.addFilter("zone", (z) => { process.env.TZ = z; return z; });
  return { dir: { input: "src" } };
}
"#;
    let page = "{{ \"2024-01-02T12:00:00Z\" | hour }}{{ \"Asia/Tokyo\" | zone }}{{ \"2024-01-02T12:00:00Z\" | hour }}";
    let t = site(config, &[("src/a.njk".into(), page.into())]);
    let o = build(t.path());
    assert!(!o.status.success(), "{}", text(&o));
    assert!(text(&o).contains("process.env.TZ"), "{}", text(&o));
    // Set by the config, it's the same for every call.
    let config = config.replace(
        "export default",
        "process.env.TZ = \"Asia/Tokyo\";\nexport default",
    );
    let page = "{{ \"2024-01-02T12:00:00Z\" | hour }}";
    let t = site(&config, &[("src/a.njk".into(), page.into())]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    let got = fs::read_to_string(t.path().join("_site/a/index.html")).unwrap();
    assert_eq!(got.trim(), "21");
}

/// A proven filter that never sees a date doesn't depend on the time zone (#533).
#[test]
fn a_filter_that_changes_the_time_zone_is_fine_where_no_date_is_remembered() {
    if !has_node() {
        return;
    }
    let config = r#"export default function (eleventyConfig) {
  eleventyConfig.addFilter("up", (s) => s.toUpperCase());
  eleventyConfig.addFilter("same", (a, b) => (a === b ? "same" : "other"));
  eleventyConfig.addFilter("zone", (z) => { process.env.TZ = z; return z; });
  return { dir: { input: "src" } };
}
"#;
    // `same` is given two dates, so it isn't remembered either.
    let page = "---\ndate: 2024-01-02\n---\n{{ \"a\" | up }} {{ page.date | same(page.date) }} {{ \"Asia/Tokyo\" | zone }} {{ \"b\" | up }}";
    let t = site(config, &[("src/a.njk".into(), page.into())]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    let got = fs::read_to_string(t.path().join("_site/a/index.html")).unwrap();
    assert!(
        got.starts_with("A ") && got.trim().ends_with(" Asia/Tokyo B"),
        "{got}"
    );
}

/// A filter that names no `Date` shows the zone too once it is given one, alone or in an object,
/// before the zone changes or after.
#[test]
fn a_filter_that_changes_the_time_zone_stops_a_build_that_remembers_a_given_date() {
    if !has_node() {
        return;
    }
    let config = r#"export default function (eleventyConfig) {
  eleventyConfig.addFilter("hour", (d) => typeof d === "string" ? d : d.getHours());
  eleventyConfig.addFilter("hourOf", (o) => o.at.getHours());
  eleventyConfig.addFilter("zone", (z) => { process.env.TZ = z; return z; });
  return { dir: { input: "src" } };
}
"#;
    for uses in [
        "{{ page.date | hour }}{{ \"Asia/Tokyo\" | zone }}",
        "{{ \"a\" | hour }}{{ \"Asia/Tokyo\" | zone }}{{ page.date | hour }}",
        "{{ { at: page.date } | hourOf }}{{ \"Asia/Tokyo\" | zone }}",
    ] {
        let page = format!("---\ndate: 2024-01-02\n---\n{uses}");
        let t = site(config, &[("src/a.njk".into(), page)]);
        let o = build(t.path());
        assert!(!o.status.success(), "{uses}\n{}", text(&o));
        assert!(text(&o).contains("process.env.TZ"), "{uses}\n{}", text(&o));
    }
}

/// Two `Date`s of the same time can be one object or two, which `===` tells apart and a remembered
/// call wouldn't.
#[test]
fn a_filter_given_two_dates_runs_once_per_call() {
    if !has_node() {
        return;
    }
    let config = r#"export default function (eleventyConfig) {
  eleventyConfig.addFilter("same", (a, b) => (a === b ? "same" : "other"));
  return { dir: { input: "src" } };
}
"#;
    let body = "---\ndate: 2024-01-02\n---\n{{ page.date | same(page.date) }}";
    let t = site(config, &many_pages(12, body));
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(calls_of(&text(&o), 0), 12, "{}", text(&o));
}

/// Build `dir` with no more than `most` MB: a build that takes more is stopped.
#[cfg(target_os = "linux")]
fn build_within(dir: &Path, most: u64) -> Output {
    use std::process::Stdio;
    let child = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(dir)
        .args(["build"])
        .env_remove("BRRRTY_NODE")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("run brrrty");
    let status = format!("/proc/{}/status", child.id());
    let watch = std::thread::spawn(move || child.wait_with_output().unwrap());
    while !watch.is_finished() {
        let text = fs::read_to_string(&status).unwrap_or_default();
        let kb = text.lines().find_map(|l| {
            let kb = l.strip_prefix("VmRSS:")?.trim().strip_suffix(" kB")?;
            kb.parse::<u64>().ok()
        });
        let pid = status.split('/').nth(2).unwrap();
        if kb.is_some_and(|kb| kb > most * 1024) {
            Command::new("kill").args(["-9", pid]).status().unwrap();
            panic!("the build took more than {most} MB");
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    watch.join().unwrap()
}

/// Each page of a list leads to all of the global data. That is there once, but following it from
/// every page is as much work as a copy for each (#1192): 200 pages with 100,000 values each here.
#[cfg(target_os = "linux")]
#[test]
fn a_filter_given_a_list_of_pages_does_not_copy_their_data() {
    if !has_node() {
        return;
    }
    let config = r#"let calls = 0;
export default function (eleventyConfig) {
  eleventyConfig.addFilter("count", (pages) => { calls++; return pages.length; });
  eleventyConfig.addFilter("size", (pages) => pages.length);
  eleventyConfig.addFilter("sizeOf", (pages) => pages.length, { brrrtyPure: true });
  return { dir: { input: "src" } };
}
"#;
    let mut pages: Vec<(String, String)> = (0..200)
        .map(|i| {
            let page = "---\ntags: post\ndate: 2024-01-02\n---\np";
            (format!("src/posts/{i}.md"), page.to_string())
        })
        .collect();
    pages.push((
        "src/_data/big.js".into(),
        "export default Array.from({ length: 50000 }, (_, i) => ({ id: i, name: \"n\" + i }));"
            .into(),
    ));
    let page = "{{ collections.post | count }} {{ collections.post | size }} {{ collections.post | sizeOf }}";
    pages.push(("src/a.njk".into(), page.into()));
    let t = site(config, &pages);
    let o = build_within(t.path(), 1000);
    assert!(o.status.success(), "{}", text(&o));
    let got = fs::read_to_string(t.path().join("_site/a/index.html")).unwrap();
    assert_eq!(got.trim(), "200 200 200");
}

/// Filters that follow one another in a chain (`x | a | b`).
const CHAIN: &str = r#"export default function (eleventyConfig) {
  eleventyConfig.addFilter("late", (s) => s + "?");
  eleventyConfig.addFilter("link", (u) => u.trim());
  eleventyConfig.addFilter("parts", (s) => s.split(","));
  eleventyConfig.addFilter("sorted", (l) => l.sort());
  eleventyConfig.addFilter("year", (d) => new Date(d).getUTCFullYear());
  return { dir: { input: "src" } };
}
"#;

/// Build pages with `chain` 50 times on each, all of which are to give `want`: what the trace says.
fn build_chain(chain: &str, want: &str) -> String {
    let body = format!("{{% for n in range(0, 50) %}}{{{{ {chain} }}}};{{% endfor %}}");
    let t = site(CHAIN, &many_pages(20, &body));
    let o = build(t.path());
    assert!(o.status.success(), "{chain}\n{}", text(&o));
    for i in 0..20 {
        let page = fs::read_to_string(t.path().join(format!("_site/p{i}/index.html"))).unwrap();
        assert_eq!(page.trim(), format!("{want};").repeat(50), "{chain}");
    }
    text(&o)
}

/// 20 pages x 50 uses = 1,000 calls of one input.
#[test]
fn a_pure_filter_after_a_built_in_one_is_called_once_per_distinct_input() {
    if !has_node() {
        return;
    }
    for (chain, f, want) in [
        ("'a b' | slug | late", 0, "a-b?"),
        ("'a b' | slug | link", 1, "a-b"),
    ] {
        let out = build_chain(chain, want);
        let calls = calls_of(&out, f);
        assert!(calls < 40, "{calls} calls in `{chain}`\n{out}");
    }
}

#[test]
fn pure_filters_in_a_chain_are_called_once_per_distinct_input() {
    if !has_node() {
        return;
    }
    let out = build_chain("'a' | late | link", "a?");
    for f in [0, 1] {
        let calls = calls_of(&out, f);
        assert!(calls < 40, "{calls} calls of #{f}\n{out}");
    }
    let out = build_chain("'2024-05-06' | year | late", "2024?");
    for f in [4, 0] {
        let calls = calls_of(&out, f);
        assert!(calls < 40, "{calls} calls of #{f}\n{out}");
    }
}

/// The list the first filter gives is the one the second sorts, not a remembered copy, also where
/// the same call was remembered outside a chain.
#[test]
fn a_list_a_pure_filter_gives_is_still_sorted_in_place_by_the_next() {
    if !has_node() {
        return;
    }
    let body = "{% set l = 'c,a,b' | parts %}{{ l | join }} {% for n in range(0, 50) %}\
                {{ 'c,a,b' | parts | sorted | join }};{% endfor %} {{ l | join }}";
    let t = site(CHAIN, &many_pages(20, body));
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    let page = fs::read_to_string(t.path().join("_site/p7/index.html")).unwrap();
    assert_eq!(page.trim(), format!("cab {} cab", "abc;".repeat(50)));
    let calls = calls_of(&text(&o), 3);
    assert!(calls >= 1000, "{calls} calls of a filter that sorts");
}

/// A filter that counts its calls is still called each time, whatever comes before or after it.
#[test]
fn a_filter_that_keeps_state_in_a_chain_runs_once_per_call() {
    if !has_node() {
        return;
    }
    let config = r#"let count = 0;
export default function (eleventyConfig) {
  eleventyConfig.addFilter("late", (s) => s + "?");
  eleventyConfig.addFilter("tick", (u) => { count++; return u; });
  eleventyConfig.addFilter("total", (u) => u + count);
  return { dir: { input: "src" } };
}
"#;
    let body = "{% for n in range(0, 5) %}{{ 'a' | late | tick | late }}{% endfor %}{{ '' | total | late }}";
    let t = site(config, &many_pages(1, body));
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    let page = fs::read_to_string(t.path().join("_site/p0/index.html")).unwrap();
    assert_eq!(page.trim(), format!("{}5?", "a??".repeat(5)));
}

/// To see whether a filter's helper is always the same, the worker reads the script's text, for which
/// it has to turn V8's debugger on. That goes over every script Node has loaded, so it is done once and
/// not once for each file with filters.
#[test]
fn the_debugger_is_turned_on_once_for_the_filters_of_many_files() {
    if !has_node() {
        return;
    }
    let files = 6;
    let imports: String = (0..files)
        .map(|i| format!("import f{i} from \"./filters/f{i}.js\";\n"))
        .collect();
    let calls: String = (0..files).map(|i| format!("  f{i}(c);\n")).collect();
    let config = format!(
        "{imports}export default function (c) {{\n{calls}  return {{ dir: {{ input: \"src\" }} }};\n}}\n"
    );
    let used: String = (0..files)
        .map(|i| format!("{{{{ \"x\" | f{i} }}}}"))
        .collect();
    let t = site(&config, &many_pages(200, &used));
    fs::create_dir(t.path().join("filters")).unwrap();
    for i in 0..files {
        fs::write(
            t.path().join(format!("filters/f{i}.js")),
            format!(
                "const mark = (s) => s + \"{i}\";\nexport default (c) => c.addFilter(\"f{i}\", (s) => mark(s));\n"
            ),
        )
        .unwrap();
    }
    let o = build(t.path());
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    // All of them were proven, each by its own script.
    for i in 0..files {
        // (Pages that render side by side make a few calls before the proof is there.)
        assert!(calls_of(&out, i) <= 50, "filter {i}\n{out}");
    }
    let times = out.matches("note: the debugger was turned on").count();
    assert_eq!(times, 1, "{out}");
}

const HELPERS: &str = r#"let n = 0;
const count = (s) => s + ++n;
const mark = (s) => s + "!";
export default function (eleventyConfig) {
  eleventyConfig.addFilter("mark", (s) => mark(s));
  eleventyConfig.addFilter("count", (s) => (s === "never" ? count(s) : s));
  return { dir: { input: "src" } };
}
"#;

/// Proving a filter that uses names from around it takes V8's debugger and a parse of its file: tens
/// of milliseconds, in the build's Node and in each of the order check's. A few calls cost less.
#[test]
fn a_filter_called_a_few_times_does_not_turn_the_debugger_on() {
    if !has_node() {
        return;
    }
    let t = site(
        HELPERS,
        &many_pages(4, "{{ \"x\" | mark }}{{ \"x\" | count }}"),
    );
    let o = command(t.path()).output().expect("run brrrty");
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    let times = out.matches("note: the debugger was turned on").count();
    assert_eq!(times, 0, "{out}");
}

/// Once the calls that were made before have taken as long as the proof does, it is made.
#[test]
fn a_filter_called_often_with_the_same_arguments_is_proven_after_a_while() {
    if !has_node() {
        return;
    }
    let body = "{% for n in range(0, 20000) %}{{ \"x\" | mark }}{% endfor %}";
    let t = site(HELPERS, &[("src/p.njk".to_string(), body.to_string())]);
    let o = command(t.path()).output().expect("run brrrty");
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    let calls = calls_of(&out, 0);
    assert!((2..10000).contains(&calls), "{calls} calls\n{out}");
    let html = fs::read_to_string(t.path().join("_site/p/index.html")).unwrap();
    assert_eq!(html, "x!".repeat(20000));
}

/// Without the order check a proven filter's call is answered at once, with nothing looked at around
/// it. That saves time on each call, also where no two have the same arguments (#1313), so the proof
/// is made while most pages are still to come.
#[test]
fn a_filter_given_something_else_each_time_is_proven_without_the_order_check() {
    if !has_node() {
        return;
    }
    let body = "{% for n in range(0, 40) %}{{ [\"{i}-\", n] | join | mark }}{% endfor %}";
    let t = site(HELPERS, &many_pages(300, body));
    let o = command(t.path())
        .arg("--no-order-check")
        .output()
        .expect("run brrrty");
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    let at_once: u32 = out
        .lines()
        .find_map(|l| {
            let l = l.strip_suffix(" calls of proven functions were answered at once")?;
            l.strip_prefix("note: ")?.parse().ok()
        })
        .unwrap_or(0);
    assert!(at_once >= 8000, "{at_once} of 12000 calls\n{out}");
    let html = fs::read_to_string(t.path().join("_site/p7/index.html")).unwrap();
    let all: String = (0..40).map(|n| format!("7-{n}!")).collect();
    assert_eq!(html, all);
}

/// A few such calls cost less than the proof.
#[test]
fn a_filter_called_a_few_times_is_not_proven_without_the_order_check() {
    if !has_node() {
        return;
    }
    let t = site(HELPERS, &many_pages(20, "{{ \"{i}\" | mark }}"));
    let o = command(t.path())
        .arg("--no-order-check")
        .output()
        .expect("run brrrty");
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    let times = out.matches("note: the debugger was turned on").count();
    assert_eq!(times, 0, "{out}");
}

/// The parts of Luxon that a date filter uses, in the shape of its own `build/node/luxon.js`. Like it,
/// it reads the clock for any text, whether it says the whole date or only the time of day.
const LUXON: &str = r#"let now = () => Date.now(), defaultZone = "system", defaultLocale = null;
class Settings {
  static get now() { return now; }
  static set now(n) { now = n; }
  static get defaultZone() { return defaultZone; }
  static set defaultZone(z) { defaultZone = z; }
  static get defaultLocale() { return defaultLocale; }
  static set defaultLocale(l) { defaultLocale = l; }
}
class DateTime {
  constructor(ts, zone) { this.ts = ts; this.zone = zone ?? Settings.defaultZone; }
  static now() { return new DateTime(Settings.now()); }
  static fromISO(text, { zone } = {}) { Settings.now(); return new DateTime(Date.parse(text), zone); }
  static fromJSDate(date, { zone } = {}) { return new DateTime(date.valueOf(), zone); }
  setZone(zone) { return new DateTime(this.ts, zone); }
  get isValid() { return !Number.isNaN(this.ts); }
  toFormat(format) { return `${format}:${new Date(this.ts).toISOString().slice(0, 10)}:${this.zone}:${Settings.defaultLocale}`; }
}
exports.DateTime = DateTime;
exports.Settings = Settings;
"#;

/// `day` gives a date it is handed, or the time now where there is none; `ago` reads the clock too.
/// `more` is put in the config's function, and `first` before it.
fn luxon_site(first: &str, more: &str, pages: &[(String, String)]) -> tempfile::TempDir {
    let config = r#"const { DateTime } = require("luxon");
FIRST
module.exports = function (eleventyConfig) {
  eleventyConfig.addFilter("day", (date, format = "dd LLL yyyy") => {
    if (!date || date === "now") return DateTime.now().setZone("Asia/Kolkata").toFormat(format).slice(0, 2) + "?";
    const dt = typeof date === "string" ? DateTime.fromISO(date, { zone: "Asia/Kolkata" }) : DateTime.fromJSDate(date, { zone: "Asia/Kolkata" });
    return (dt.isValid ? dt : DateTime.now().setZone("Asia/Kolkata")).toFormat(format);
  });
  eleventyConfig.addFilter("plain", (date) => DateTime.fromISO(date).toFormat("y"));
  MORE
  return { dir: { input: "src" } };
};
"#
    .replace("FIRST", first)
    .replace("MORE", more);
    let mut files = vec![
        (
            "package.json".to_string(),
            r#"{"type":"commonjs"}"#.to_string(),
        ),
        (
            "node_modules/luxon/package.json".to_string(),
            r#"{"name":"luxon","version":"3.7.2","main":"build/node/luxon.js"}"#.to_string(),
        ),
        (
            "node_modules/luxon/build/node/luxon.js".to_string(),
            LUXON.to_string(),
        ),
    ];
    files.extend_from_slice(pages);
    site(&config, &files)
}

const KOLKATA: &str = "dd LLL yyyy:2024-05-06:Asia/Kolkata:null";

/// Luxon gives the same for the same date, so a filter that only uses its `DateTime` is called once
/// for each. A call that reads the clock is made every time.
#[test]
fn a_luxon_date_filter_is_called_once_per_distinct_date() {
    if !has_node() {
        return;
    }
    let body = "---\ndate: 2024-05-06\n---\n{{ page.date | day }} {{ \"2024-05-06\" | day }} {{ \"2024-05-06\" | plain }} p{i}";
    let t = luxon_site("", "", &many_pages(120, body));
    let o = build(t.path());
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    for i in 0..120 {
        let page = fs::read_to_string(t.path().join(format!("_site/p{i}/index.html"))).unwrap();
        let want = format!("{KOLKATA} {KOLKATA} y:2024-05-06:system:null p{i}");
        assert_eq!(page.trim(), want, "p{i}");
    }
    for f in [0, 1] {
        let calls = calls_of(&out, f);
        assert!(calls < 60, "{calls} calls of #{f}\n{out}");
    }
}

/// What a proven filter gives for the time now isn't remembered, whichever way the call goes: for a few
/// milliseconds at most, and only where no order check has to see each call.
#[test]
fn a_luxon_date_filter_that_reads_the_clock_is_called_every_time() {
    if !has_node() {
        return;
    }
    let more = r#"eleventyConfig.addFilter("ms", (date) => {
    for (let i = 0; i < 30000; i++) String(i);
    return (date === "now" ? DateTime.now() : DateTime.fromISO(date)).ts;
  });
  eleventyConfig.addFilter("valid", (time) => DateTime.fromISO(time).isValid);"#;
    let body = "{% for n in range(0, 60) %}{{ \"now\" | ms }},{{ \"1970-01-01T00:00:01Z\" | ms }};{% endfor %}{% for n in range(0, 60) %}{% set t = \"T10:00\" | valid %}{% endfor %}";
    let t = luxon_site("", more, &[("src/p.njk".into(), body.into())]);
    for check in [true, false] {
        let mut c = command(t.path());
        c.env("BRRRTY_JS_PROOF_MS", "0");
        if !check {
            c.arg("--no-order-check");
        }
        let o = c.output().expect("run brrrty");
        let out = text(&o);
        assert!(o.status.success(), "{out}");
        let page = fs::read_to_string(t.path().join("_site/p/index.html")).unwrap();
        let times: Vec<u64> = page
            .split_terminator(';')
            .map(|both| {
                let (now, then) = both.split_once(',').unwrap();
                assert_eq!(then, "1000");
                now.parse().unwrap()
            })
            .collect();
        assert_eq!(times.len(), 60);
        assert!(times.is_sorted(), "{times:?}");
        assert!(times[59] - times[0] >= 30, "{times:?}");
        // (A time of day is one of today: that text is read anew too.)
        for (f, most) in [(2, 90), (3, 61)] {
            let calls = calls_of(&out, f);
            let least = if check { 60 } else { 1 };
            assert!(
                (least..most).contains(&calls),
                "{calls} calls of #{f}\n{out}"
            );
        }
    }
}

/// A "two days ago" is asked for on every page, and its answer can't be kept. Where no order check makes
/// the call again, it is answered at once like any other of a proven function, for a `Date` too.
#[test]
fn a_call_that_reads_the_clock_is_answered_at_once_without_the_check() {
    if !has_node() {
        return;
    }
    let more = r#"eleventyConfig.addFilter("ago", (date, n) => {
    const then = typeof date === "string" ? DateTime.fromISO(date) : DateTime.fromJSDate(date);
    return Math.floor((DateTime.now().ts - then.ts) / 1e14) + "!";
  });"#;
    let body = "---\ndate: 1970-01-02\n---\n{% for n in range(0, 60) %}{{ \"now\" | day }} {{ page.date | ago(n) }} {{ \"1970-01-02\" | ago(n) }}\n{% endfor %}";
    let t = luxon_site("", more, &[("src/p.njk".into(), body.into())]);
    for check in [true, false] {
        let mut c = command(t.path());
        c.env("BRRRTY_JS_PROOF_MS", "0");
        if !check {
            c.arg("--no-order-check");
        }
        let o = c.output().expect("run brrrty");
        let out = text(&o);
        assert!(o.status.success(), "{out}");
        let page = fs::read_to_string(t.path().join("_site/p/index.html")).unwrap();
        assert_eq!(page.trim(), ["dd? 0! 0!"; 60].join("\n"));
        let at_once = out.lines().find_map(|l| {
            let n = l.strip_prefix("note: ")?;
            let n = n.strip_suffix(" calls of proven functions were answered at once")?;
            n.parse::<u32>().ok()
        });
        // (The first few show that the function reads it.)
        let at_once = at_once.unwrap_or(0);
        assert!(check || at_once >= 90, "{at_once} at once\n{out}");
        for (f, least) in [(0, if check { 60 } else { 1 }), (2, 120)] {
            let calls = calls_of(&out, f);
            assert!(calls >= least, "{calls} calls of #{f}\n{out}");
        }
    }
}

/// A header has today's date on every page. Without the order check, pages that ask for it within a few
/// milliseconds get one answer; later ones get a new one.
#[test]
fn the_time_now_is_asked_for_once_every_few_milliseconds_without_the_check() {
    if !has_node() {
        return;
    }
    let config = r#"export default function (eleventyConfig) {
  eleventyConfig.addFilter("today", (date) => (date === "now" ? new Date() : new Date(date)).getTime());
  eleventyConfig.addFilter("wait", (n) => { const end = Date.now() + 60; while (Date.now() < end); return n; });
  return { dir: { input: "src" } };
};
"#;
    let body = "{% for n in range(0, 300) %}{{ \"now\" | today }}\n{% endfor %}{{ 1 | wait }}\n{{ \"now\" | today }}";
    let t = site(config, &[("src/p.njk".into(), body.into())]);
    for check in [true, false] {
        let mut c = command(t.path());
        c.env("BRRRTY_JS_PROOF_MS", "0");
        if !check {
            c.arg("--no-order-check");
        }
        let o = c.output().expect("run brrrty");
        let out = text(&o);
        assert!(o.status.success(), "{out}");
        let page = fs::read_to_string(t.path().join("_site/p/index.html")).unwrap();
        let times: Vec<u64> = (page.lines())
            .filter(|l| l.len() > 1)
            .map(|l| l.parse().unwrap())
            .collect();
        assert_eq!(times.len(), 301);
        assert!(times.is_sorted(), "{times:?}");
        assert!(times[300] - times[299] >= 50, "{times:?}");
        let calls = calls_of(&out, 0);
        assert!(
            if check { calls >= 301 } else { calls < 150 },
            "{calls} calls\n{out}"
        );
    }
}

/// The same with JavaScript's own `Date`. One that gives the time now only for some calls is still called
/// once for each of the others.
#[test]
fn a_filter_that_reads_the_clock_without_luxon_is_answered_at_once_too() {
    if !has_node() {
        return;
    }
    let config = r#"export default function (eleventyConfig) {
  eleventyConfig.addFilter("old", (date, n) => Math.floor((Date.now() - new Date(date).getTime()) / 1e14) + "!" + n);
  eleventyConfig.addFilter("year", (date) => (date === "now" ? new Date() : new Date(date)).getFullYear());
  return { dir: { input: "src" } };
};
"#;
    let body = "---\ndate: 1970-01-02\n---\n{% for n in range(0, 200) %}{{ page.date | old(n) }} {{ \"1999-05-05\" | year }}\n{% endfor %}{{ \"now\" | year > 2000 }}";
    let t = site(config, &[("src/p.njk".into(), body.into())]);
    for check in [true, false] {
        let mut c = command(t.path());
        c.env("BRRRTY_JS_PROOF_MS", "0");
        if !check {
            c.arg("--no-order-check");
        }
        let o = c.output().expect("run brrrty");
        let out = text(&o);
        assert!(o.status.success(), "{out}");
        let page = fs::read_to_string(t.path().join("_site/p/index.html")).unwrap();
        let mut want: Vec<String> = (0..200).map(|n| format!("0!{n} 1999")).collect();
        want.push("true".into());
        assert_eq!(page.trim(), want.join("\n"));
        let at_once = out.lines().find_map(|l| {
            let n = l.strip_prefix("note: ")?;
            let n = n.strip_suffix(" calls of proven functions were answered at once")?;
            n.parse::<u32>().ok()
        });
        let at_once = at_once.unwrap_or(0);
        assert!(check || at_once >= 180, "{at_once} at once\n{out}");
        assert!(calls_of(&out, 0) >= 200, "{out}");
        assert!(calls_of(&out, 1) < 10, "{out}");
    }
}

/// Luxon's settings are no argument. Set before the pages they are the same for every call; where
/// the site's own code names them they may change, and nothing is remembered.
#[test]
fn a_luxon_date_filter_follows_luxons_settings() {
    if !has_node() {
        return;
    }
    let body = "{% for n in range(0, 40) %}{{ \"2024-05-06\" | plain }} {% endfor %}{{ \"fr\" | speak }}{{ \"2024-05-06\" | plain }}";
    let pages = [("src/p.njk".to_string(), body.to_string())];
    let more =
        "eleventyConfig.addFilter(\"speak\", (l) => { Settings.defaultLocale = l; return \"\"; });";
    let t = luxon_site("const { Settings } = require(\"luxon\");", more, &pages);
    let o = command(t.path())
        .env("BRRRTY_JS_PROOF_MS", "0")
        .arg("--no-order-check")
        .output()
        .expect("run brrrty");
    assert!(o.status.success(), "{}", text(&o));
    let page = fs::read_to_string(t.path().join("_site/p/index.html")).unwrap();
    assert!(page.contains("y:2024-05-06:system:null "), "{page}");
    assert!(page.trim().ends_with("y:2024-05-06:system:fr"), "{page}");

    // Out of sight, in a package: found after the call.
    let more = "eleventyConfig.addFilter(\"speak\", require(\"speaks\"));";
    let mut pages = pages.to_vec();
    pages.push((
        "node_modules/speaks/index.js".to_string(),
        "module.exports = (l) => { require(\"luxon\").Settings.defaultLocale = l; return \"\"; };"
            .to_string(),
    ));
    let t = luxon_site("", more, &pages);
    let o = build(t.path());
    let out = text(&o);
    assert!(!o.status.success(), "{out}");
    assert!(out.contains("changes Luxon's settings"), "{out}");
}

/// A method the site puts on Luxon's classes is its own code, and may keep count.
#[test]
fn a_luxon_date_filter_with_a_method_of_the_sites_runs_once_per_call() {
    if !has_node() {
        return;
    }
    let more = "let n = 0;\n  DateTime.prototype.toCount = function () { return ++n; };\n  eleventyConfig.addFilter(\"nth\", (d) => DateTime.fromISO(d).toCount());";
    let body = "{% for n in range(0, 30) %}{{ \"2024-05-06\" | nth }};{% endfor %}";
    let t = luxon_site("", more, &[("src/p.njk".into(), body.into())]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    let html = fs::read_to_string(t.path().join("_site/p/index.html")).unwrap();
    let all: String = (1..=30).map(|n| format!("{n};")).collect();
    assert_eq!(html, all);
}

/// A call that read the clock is made again by the order check, with the times it read then. Where it
/// waits for another call of its page, that goes the ordinary way, and has to read as many.
#[test]
fn a_luxon_date_filter_that_reads_the_clock_passes_the_order_check() {
    if !has_node() {
        return;
    }
    let more = r#"eleventyConfig.addFilter("since", (date) => `${DateTime.fromISO(date).ts} ${DateTime.now().ts}`);
  eleventyConfig.addAsyncFilter("slow", async (s) => { await new Promise((r) => setTimeout(r, 2)); return s + "!"; });"#;
    let body = "{{ \"x{i}\" | slow }} {{ \"1970-01-01T00:00:01Z\" | since }}";
    let t = luxon_site("", more, &many_pages(300, body));
    let o = build(t.path());
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    // (It would build again, one page after another.)
    assert!(!out.contains("the replay check found"), "{out}");
    let page = fs::read_to_string(t.path().join("_site/p7/index.html")).unwrap();
    assert!(page.starts_with("x7! 1000 1"), "{page}");
}

/// Nunjucks's own `SafeString`, as `nunjucks/src/runtime.js` defines it.
const NUNJUCKS: &str = r#"function SafeString(val) {
  if (typeof val !== "string") return val;
  this.val = val;
  this.length = val.length;
}
SafeString.prototype = Object.create(String.prototype, { length: { value: 0, writable: true, configurable: true } });
SafeString.prototype.valueOf = function () { return this.val; };
SafeString.prototype.toString = function () { return this.val; };
module.exports = { runtime: { SafeString } };
"#;

/// An escape filter for feeds, and a date filter that looks at its argument with a regex from around
/// it, as sites write them (#1766). `more` is code of the config.
fn escapes(more: &str, pages: &[(String, String)]) -> tempfile::TempDir {
    let config = format!(
        r#"const {{ runtime }} = require("nunjucks");
const DAY = /^\d{{4}}-\d{{2}}-\d{{2}}$/;
module.exports = function (eleventyConfig) {{
  eleventyConfig.addFilter("esc", (s) => {{
    if (!s) return new runtime.SafeString("");
    return new runtime.SafeString(String(s).replace(/&/g, "&amp;").replace(/</g, "&lt;"));
  }});
  eleventyConfig.addFilter("day", (d) => (DAY.test(d) ? new Date(`${{d}}T12:00:00Z`) : new Date(d)).toISOString());
  {more}
  return {{ dir: {{ input: "src" }} }};
}};
"#
    );
    let mut files = vec![
        ("package.json".to_string(), "{}".to_string()),
        (
            "node_modules/nunjucks/index.js".to_string(),
            NUNJUCKS.to_string(),
        ),
    ];
    files.extend_from_slice(pages);
    site(&config, &files)
}

/// A filter that gives a `SafeString` is remembered as one: a Nunjucks page doesn't escape it again,
/// and a Liquid page, which has the same filter, gets its text.
#[test]
fn a_filter_that_gives_a_safestring_is_called_once_per_distinct_input() {
    if !has_node() {
        return;
    }
    let body = "{{ \"a<b&c\" | esc }} {{ \"<\" }} {{ \"2024-05-06\" | day }} {{ \"\" | esc }}p{i}";
    let mut pages = many_pages(120, body);
    for (i, (name, _)) in pages.iter_mut().enumerate() {
        if i % 2 == 1 {
            *name = name.replace(".njk", ".liquid");
        }
    }
    let t = escapes("", &pages);
    let o = build(t.path());
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    for i in 0..120 {
        let page = fs::read_to_string(t.path().join(format!("_site/p{i}/index.html"))).unwrap();
        let lt = if i % 2 == 1 { "<" } else { "&lt;" };
        let want = format!("a&lt;b&amp;c {lt} 2024-05-06T12:00:00.000Z p{i}");
        assert_eq!(page.trim(), want, "p{i}");
    }
    for f in [0, 1] {
        let calls = calls_of(&out, f);
        assert!(calls < 60, "{calls} calls of #{f}\n{out}");
    }
}

/// Without the order check, as after an edit, such calls are answered at once, in a chain or not.
#[test]
fn a_filter_that_gives_a_safestring_is_proven_without_the_order_check() {
    if !has_node() {
        return;
    }
    let body = "{% for n in range(0, 40) %}{{ [\"{i}<\", n] | join | esc }};{% endfor %}";
    let t = escapes("", &many_pages(300, body));
    let o = command(t.path())
        .arg("--no-order-check")
        .output()
        .expect("run brrrty");
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    let at_once: u32 = out
        .lines()
        .find_map(|l| {
            let l = l.strip_suffix(" calls of proven functions were answered at once")?;
            l.strip_prefix("note: ")?.parse().ok()
        })
        .unwrap_or(0);
    assert!(at_once >= 8000, "{at_once} of 12000 calls\n{out}");
    let html = fs::read_to_string(t.path().join("_site/p7/index.html")).unwrap();
    let all: String = (0..40).map(|n| format!("7&lt;{n};")).collect();
    assert_eq!(html, all);
}

/// A `SafeString` a filter is handed is an argument like its text, but not the same one.
#[test]
fn a_filter_given_a_safestring_is_called_once_per_distinct_input() {
    if !has_node() {
        return;
    }
    let more = "eleventyConfig.addFilter(\"kind\", (s) => typeof s);";
    let body = "{{ \"<&\" | esc | esc }} {{ \"<\" | safe | esc }} {{ \"<\" | esc }} {{ \"<\" | safe | kind }} {{ \"<\" | kind }}p{i}";
    let t = escapes(more, &many_pages(120, body));
    let o = build(t.path());
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    for i in 0..120 {
        let page = fs::read_to_string(t.path().join(format!("_site/p{i}/index.html"))).unwrap();
        let want = format!("&amp;lt;&amp;amp; &lt; &lt; object string p{i}").replace(" p", "p");
        assert_eq!(page.trim(), want, "p{i}");
    }
    for f in [0, 2] {
        let calls = calls_of(&out, f);
        assert!(calls < 80, "{calls} calls of #{f}\n{out}");
    }
}

/// A method the site puts on Nunjucks's `SafeString` is its own code, and may keep count.
#[test]
fn a_filter_given_a_safestring_with_a_method_of_the_sites_runs_once_per_call() {
    if !has_node() {
        return;
    }
    let more = "let n = 0;\n  runtime.SafeString.prototype.trim = function () { return this.val + ++n; };\n  eleventyConfig.addFilter(\"cut\", (s) => s.trim());";
    let body = "{% for n in range(0, 30) %}{{ \"a\" | safe | cut }};{% endfor %}";
    let t = escapes(more, &many_pages(1, body));
    let o = command(t.path())
        .env("BRRRTY_JS_PROOF_MS", "0")
        .arg("--no-order-check")
        .output()
        .expect("run brrrty");
    assert!(o.status.success(), "{}", text(&o));
    let html = fs::read_to_string(t.path().join("_site/p0/index.html")).unwrap();
    let all: String = (1..=30).map(|n| format!("a{n};")).collect();
    assert_eq!(html, all);
}

/// The class is Nunjucks's for good only while nothing puts another in its place.
#[test]
fn a_filter_that_replaces_safestring_stops_a_build_that_remembers_one() {
    if !has_node() {
        return;
    }
    let more = "eleventyConfig.addFilter(\"swap\", (s) => { runtime.SafeString = class extends runtime.SafeString {}; return s; });";
    // (On one page, so that the filter is proven by then.)
    let body = "{% for n in range(0, 40) %}{{ \"a<b\" | esc }}{% endfor %}{{ \"x\" | swap }}";
    let pages = many_pages(1, body);
    let t = escapes(more, &pages);
    let o = build(t.path());
    let out = text(&o);
    assert!(!o.status.success(), "{out}");
    assert!(out.contains("replaces Nunjucks's `SafeString`"), "{out}");
}

/// A call the order check makes again waits its turn where a page's call before it still runs, and is
/// then made the ordinary way. It has to say the same as the first one did, also of a filter whose
/// text has the word `this`, if only in a comment.
#[test]
fn a_proven_filter_says_the_same_whichever_way_it_is_called() {
    if !has_node() {
        return;
    }
    let more = r#"eleventyConfig.addFilter("plain", (s) => (s || "")
    .replaceAll("&", "+") // There may be a better way to do this.
    .replaceAll("<", "("));
  eleventyConfig.addAsyncFilter("slow", async (s) => { await new Promise((r) => setTimeout(r, 2)); return s + "!"; });"#;
    let body = "{{ \"x{i}\" | slow }} {{ \"a<{i}\" | safe | plain }}";
    let t = escapes(more, &many_pages(100, body));
    let o = build(t.path());
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    let page = fs::read_to_string(t.path().join("_site/p7/index.html")).unwrap();
    assert_eq!(page.trim(), "x7! a(7");
}
