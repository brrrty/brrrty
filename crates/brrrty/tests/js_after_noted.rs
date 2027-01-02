//! An `eleventy.after` handler that reads what the pages' renders noted runs, with one warning where
//! the order of the renders may show in it (brrrty#1269).

use std::fs;
use std::process::{Command, Output};

fn has_node() -> bool {
    let ok = Command::new("node").arg("--version").output().is_ok();
    if !ok {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node");
        eprintln!("skipped: no node on PATH");
    }
    ok
}

fn write(t: &tempfile::TempDir, rel: &str, body: &str) {
    let p = t.path().join("proj").join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, body).unwrap();
}

fn run(t: &tempfile::TempDir) -> Output {
    Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path().join("proj"))
        .arg("build")
        .env("XDG_CACHE_HOME", t.path().join("cache"))
        .env("BRRRTY_JS_TRACE", "1")
        .env_remove("BRRRTY_NODE")
        .output()
        .expect("run brrrty")
}

/// Eight pages of a custom extension, whose render is `render`, with `setup` in the config.
fn build(setup: &str, render: &str, extra: &[(&str, &str)]) -> (tempfile::TempDir, Output) {
    let t = tempfile::tempdir().unwrap();
    let config = format!(
        "const fs = require(\"fs\");\nmodule.exports = (c) => {{\n  c.addTemplateFormats(\"tt\");\n  c.addExtension(\"tt\", {{ compile: () => (d) => {{ {render} return \"x\"; }} }});\n  {setup}\n  return {{ dir: {{ input: \"src\" }} }};\n}};\n"
    );
    write(&t, "package.json", r#"{"type":"commonjs"}"#);
    write(
        &t,
        "brrrty.config.rhai",
        "config.set_js_config(\"node\");\n",
    );
    write(&t, "eleventy.config.js", &config);
    for page in 'a'..='h' {
        write(&t, &format!("src/{page}.tt"), "text");
    }
    for (rel, body) in extra {
        write(&t, rel, body);
    }
    let o = run(&t);
    (t, o)
}

fn text(o: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

/// What the handler wrote: it ran, and the pages weren't rendered again for it.
fn wrote(t: &tempfile::TempDir, o: &Output) -> String {
    let out = text(o);
    assert!(o.status.success(), "{out}");
    assert!(!out.contains("one page at a time"), "{out}");
    fs::read_to_string(t.path().join("proj/_site/n")).unwrap()
}

fn warnings(o: &Output) -> Vec<String> {
    (text(o).lines())
        .filter(|l| l.contains("pages render in another order than in 11ty"))
        .map(str::to_string)
        .collect()
}

/// One warning names the handler and what it reads.
fn warned(o: &Output, name: &str) {
    let all = warnings(o);
    assert_eq!(all.len(), 1, "{}", text(o));
    assert!(
        all[0].contains("eleventy.after handler (eleventy.config.js:")
            && all[0].contains(&format!("reads `{name}`")),
        "{}",
        all[0]
    );
}

fn quiet(o: &Output) {
    assert!(warnings(o).is_empty(), "{}", text(o));
}

const WRITES_LOG: &str =
    r#"c.on("eleventy.after", () => fs.writeFileSync("_site/n", log.join("|")));"#;
const NOTES: &str = "log.push(d.page.url);";

/// The pages `y` and `z`, whose two layouts each call the filter `note`.
const TWO_LAYOUTS: &[(&str, &str)] = &[
    ("src/y.njk", "---\nlayout: in.njk\n---\nx"),
    ("src/z.njk", "---\nlayout: in.njk\n---\nx"),
    (
        "src/_includes/in.njk",
        "---\nlayout: out.njk\n---\n{{ page.url | note('in') }}{{ content | safe }}",
    ),
    (
        "src/_includes/out.njk",
        "{{ page.url | note('out') }}{{ content | safe }}",
    ),
];

#[test]
fn a_log_of_the_pages_urls_is_warned_about() {
    if !has_node() {
        return;
    }
    let setup = format!("const log = [];\n  {WRITES_LOG}");
    let (t, o) = build(&setup, NOTES, &[]);
    assert_eq!(wrote(&t, &o).split('|').count(), 8);
    warned(&o, "log");
}

#[test]
fn a_log_of_pages_that_read_content_is_warned_about() {
    if !has_node() {
        return;
    }
    let setup = format!("const log = [];\n  {WRITES_LOG}");
    let render = format!("{NOTES} for (const p of d.collections.posts || []) p.templateContent;");
    let post = "---\ntags: posts\n---\nhi\n";
    let (t, o) = build(&setup, &render, &[("src/p.md", post), ("src/q.md", post)]);
    assert!(wrote(&t, &o).contains("/h/"));
    warned(&o, "log");
}

#[test]
fn a_log_reached_by_another_way_is_warned_about() {
    if !has_node() {
        return;
    }
    // Behind a helper, on the global object, in a module, bound, behind a getter, on a prototype, in
    // what `console` is given, and one the handler loads itself.
    for (setup, render, name) in [
        (
            r#"const dump = () => log.join("|"); c.on("eleventy.after", () => fs.writeFileSync("_site/n", dump()));"#,
            NOTES,
            "dump",
        ),
        (
            r#"global.kept = []; c.on("eleventy.after", () => fs.writeFileSync("_site/n", global["kept"].join("|")));"#,
            "global.kept.push(d.page.url);",
            "kept",
        ),
        (
            r#"const store = require("./store.js"); c.on("eleventy.after", () => fs.writeFileSync("_site/n", store.all()));"#,
            "require(\"./store.js\").add(d.page.url);",
            "store",
        ),
        (
            r#"c.on("eleventy.after", () => fs.writeFileSync("_site/n", require("./store.js").all()));"#,
            "require(\"./store.js\").add(d.page.url);",
            "require(\"./store.js\")",
        ),
        (
            r#"c.on("eleventy.after", () => fs.writeFileSync("_site/n", require("./list.js").join("|")));"#,
            "require(\"./list.js\").push(d.page.url);",
            "require(\"./list.js\")",
        ),
        (
            r#"const o = { get all() { return log.join("|"); } }; c.on("eleventy.after", () => fs.writeFileSync("_site/n", o.all));"#,
            NOTES,
            "o",
        ),
        (
            r#"class Dump { all() { return log.join("|"); } } const o = new Dump(); c.on("eleventy.after", () => fs.writeFileSync("_site/n", o.all()));"#,
            NOTES,
            "o",
        ),
        (
            r#"c.on("eleventy.after", () => console.log((fs.writeFileSync("_site/n", log.join("|")), 1)));"#,
            NOTES,
            "log",
        ),
    ] {
        let setup = format!("const log = [];\n  {setup}");
        let store = "const seen = new Set();\nexports.add = (u) => seen.add(u);\nexports.all = () => [...seen].join(\"|\");\n";
        let (t, o) = build(
            &setup,
            render,
            &[("store.js", store), ("list.js", "module.exports = [];\n")],
        );
        assert_eq!(wrote(&t, &o).split('|').count(), 8, "{setup}");
        warned(&o, name);
    }
    let bound = r#"const log = []; c.on("eleventy.after", function () { fs.writeFileSync("_site/n", this.log.join("|")); }.bind({ log }));"#;
    let (t, o) = build(bound, NOTES, &[]);
    assert_eq!(wrote(&t, &o).split('|').count(), 8);
    assert_eq!(warnings(&o).len(), 1, "{}", text(&o));
}

#[test]
fn state_in_which_no_order_shows_gives_no_warning() {
    if !has_node() {
        return;
    }
    for (handler, render, want) in [
        // None from the renders.
        (r#"fs.writeFileSync("_site/n", "done");"#, "", "done"),
        (
            r#"fs.writeFileSync("_site/n", "done");"#,
            "log.add(d.page.url);",
            "done",
        ),
        (
            r#"fs.writeFileSync("_site/n", String(count));"#,
            "count++;",
            "8",
        ),
        // It never reads what the renders left.
        (
            r#"log.clear(); count = 0; fs.writeFileSync("_site/n", "done");"#,
            "log.add(d.page.url); count = d.page.url;",
            "done",
        ),
        // Only `console` is given it.
        (
            r#"console.log(log.size, [...log].join()); fs.writeFileSync("_site/n", "done");"#,
            "log.add(d.page.url);",
            "done",
        ),
        (
            r#"fs.writeFileSync("_site/n", [...log].sort().join("") + log.size + log.has("/a/"));"#,
            "log.add(d.page.url);",
            "/a//b//c//d//e//f//g//h/8true",
        ),
        // What Node keeps of a process or a timer isn't looked into.
        (
            r#"clearTimeout(count); fs.writeFileSync("_site/n", "done");"#,
            "count ||= setTimeout(() => {}, 20000);",
            "done",
        ),
    ] {
        let setup = format!(
            "let count = 0; const log = new Set();\n  c.on(\"eleventy.after\", () => {{ {handler} }});"
        );
        let (t, o) = build(&setup, render, &[]);
        assert_eq!(wrote(&t, &o), want, "{handler}");
        quiet(&o);
    }
}

/// The length of a list and a sorted copy of it are the same in any order.
#[test]
fn a_lists_length_or_sorted_copy_gives_no_warning() {
    if !has_node() {
        return;
    }
    for (gives, want) in [
        ("String(v.length)", "4"),
        (r#"[...v].sort().join("|")"#, "in/y/|in/z/|out/y/|out/z/"),
        (
            r#"Array.from(v).sort().join("|")"#,
            "in/y/|in/z/|out/y/|out/z/",
        ),
    ] {
        let setup = format!(
            "const v = []; c.addFilter(\"note\", (u, at) => {{ v.push(at + u); return u; }});\n  c.on(\"eleventy.after\", () => fs.writeFileSync(\"_site/n\", {gives}));"
        );
        let (t, o) = build(&setup, "", TWO_LAYOUTS);
        assert_eq!(wrote(&t, &o), want, "{gives}");
        quiet(&o);
    }
}

/// How long each call took differs from build to build, and so may the warning.
#[test]
fn a_handler_that_writes_timings_runs_in_every_build() {
    if !has_node() {
        return;
    }
    let setup = r#"const v = [];
  c.addFilter("note", (u) => {
    const t = Date.now();
    require("crypto").createHash("sha256").update(u.repeat(20000)).digest("hex");
    v.push(Date.now() - t);
    return u;
  });
  c.on("eleventy.after", () => fs.writeFileSync("_site/n", v.join("|")));"#;
    let (t, mut o) = build(setup, "", TWO_LAYOUTS);
    for _ in 0..4 {
        assert_eq!(wrote(&t, &o).split('|').count(), 4);
        assert!(warnings(&o).len() <= 1, "{}", text(&o));
        o = run(&t);
    }
}

/// A build that leaves the order check out has nothing to compare with, and says what the last check
/// found.
#[test]
fn a_build_without_the_order_check_warns_too() {
    if !has_node() {
        return;
    }
    let setup = format!(
        "const log = []; c.addFilter(\"note\", (u) => {{ log.push(u); return u; }});\n  {WRITES_LOG}"
    );
    let page = "{{ page.url | note }}";
    let pages = [
        ("src/w.md", page),
        ("src/x.md", page),
        ("src/y.md", page),
        ("src/z.md", page),
    ];
    let (t, o) = build(&setup, "", &pages);
    wrote(&t, &o);
    warned(&o, "log");
    let settle = || std::thread::sleep(std::time::Duration::from_millis(40));
    settle();
    // Its record holds from here on: the output folder is there.
    warned(&run(&t), "log");
    let skipped = "only content changed since the order check last passed";
    for _ in 0..2 {
        write(&t, "src/w.md", "{{ page.url | note }} changed");
        settle();
        let o = run(&t);
        assert!(text(&o).contains(skipped), "{}", text(&o));
        wrote(&t, &o);
        warned(&o, "log");
    }
}

/// Finding the handler's place takes Node's inspector a fifth of a second where much code is loaded.
/// The code is the same where the check is skipped, so the place is too.
#[test]
fn a_build_without_the_order_check_looks_no_handler_up() {
    if !has_node() {
        return;
    }
    const LOOKED_UP: &str = "note: the inspector was asked where a function is";
    let setup = format!(
        "const log = []; c.addFilter(\"note\", (u) => {{ log.push(u); return u; }});\n  {WRITES_LOG}"
    );
    let page = "{{ page.url | note }}";
    let pages = ["src/w.md", "src/x.md", "src/y.md", "src/z.md"].map(|p| (p, page));
    let (t, first) = build(&setup, "", &pages);
    warned(&first, "log");
    assert!(text(&first).contains(LOOKED_UP), "{}", text(&first));
    let settle = || std::thread::sleep(std::time::Duration::from_millis(40));
    settle();
    // Its record holds from here on: the output folder is there.
    run(&t);
    for body in ["other", "more"] {
        write(&t, "src/w.md", &format!("{page} {body}"));
        settle();
        let o = run(&t);
        assert!(
            text(&o).contains("The order check was skipped"),
            "{}",
            text(&o)
        );
        assert_eq!(warnings(&o), warnings(&first));
        assert!(!text(&o).contains(LOOKED_UP), "looked up: {}", text(&o));
    }
}

/// Brrrty puts a function of its own in eleventy-img, and only in the build's worker.
#[test]
fn what_brrrty_changes_in_eleventy_img_is_no_state() {
    if !has_node() {
        return;
    }
    let setup = r#"const Image = require("@11ty/eleventy-img"); const seen = new Map();
  const cards = { add: (u) => { seen.set(u, u.length); return u; }, write: () => Image("_site/n", [...seen.keys()].sort().join("|")) };
  c.addFilter("card", (u) => cards.add(u));
  c.on("eleventy.after", () => cards.write());"#;
    let page = "{{ page.url | card }}";
    let files = [
        ("src/y.njk", page),
        ("src/z.njk", page),
        (
            "node_modules/@11ty/eleventy-img/package.json",
            r#"{"name":"@11ty/eleventy-img","version":"6.0.0","main":"img.js"}"#,
        ),
        (
            "node_modules/@11ty/eleventy-img/img.js",
            "module.exports = async (to, text) => require('fs').writeFileSync(to, text);\nmodule.exports.Image = class Image { async resize() {} };\n",
        ),
    ];
    let (t, o) = build(setup, "", &files);
    assert_eq!(wrote(&t, &o), "/y/|/z/");
    quiet(&o);
}

/// The interlinker's handler prints the dead links it found, or writes them to a file if it is told.
#[test]
fn the_interlinkers_handler_is_warned_about_only_where_it_writes() {
    if !has_node() {
        return;
    }
    let plugin = r#"const fs = require("fs");
module.exports = (c, options) => {
  const opts = Object.assign({ deadLinkReport: "console" }, options);
  const links = { dead: [], report(to) { if (to === "console") for (const l of this.dead) console.warn(l); else fs.writeFileSync("_site/n", this.dead.join("|")); } };
  c.on("eleventy.after", () => { if (opts.deadLinkReport !== "none") links.report(opts.deadLinkReport); });
  c.addFilter("note", (u) => { links.dead.push(u); return u; });
};
"#;
    for (options, warns) in [
        ("{}", 0),
        ("{ deadLinkReport: 'none' }", 0),
        ("{ deadLinkReport: 'json' }", 1),
    ] {
        let setup = format!(
            "c.addPlugin(require(\"@photogabble/eleventy-plugin-interlinker\"), {options});"
        );
        let mut files = TWO_LAYOUTS.to_vec();
        files.push((
            "node_modules/@photogabble/eleventy-plugin-interlinker/package.json",
            r#"{"name":"@photogabble/eleventy-plugin-interlinker","version":"1.1.0","main":"index.js"}"#,
        ));
        files.push((
            "node_modules/@photogabble/eleventy-plugin-interlinker/index.js",
            plugin,
        ));
        let (_t, o) = build(&setup, "", &files);
        assert!(o.status.success(), "{options}: {}", text(&o));
        assert_eq!(warnings(&o).len(), warns, "{options}: {}", text(&o));
    }
}

/// Looking at the state costs the same however many collections there are, and Node's own modules
/// aren't looked into.
#[test]
fn the_state_is_looked_at_a_fixed_number_of_times() {
    if !has_node() {
        return;
    }
    let looks = |collections: usize| {
        let setup = format!(
            "for (let i = 0; i < {collections}; i++) c.addCollection(\"c\" + i, (api) => api.getAll());\n  c.on(\"eleventy.after\", () => fs.writeFileSync(\"_site/n\", \"done\"));"
        );
        let (t, o) = build(&setup, "", &[]);
        assert_eq!(wrote(&t, &o), "done");
        let out = text(&o);
        let notes: Vec<&str> = (out.lines())
            .filter(|l| l.contains("what the after handlers read"))
            .collect();
        assert!(!notes.is_empty(), "{out}");
        for n in &notes {
            let functions = n.split(", ").last().unwrap().split(' ').next().unwrap();
            assert!(functions.parse::<usize>().unwrap() <= 5, "{n}");
        }
        notes.len()
    };
    let few = looks(1);
    assert!(few <= 2, "{few}");
    assert_eq!(few, looks(10));
}
