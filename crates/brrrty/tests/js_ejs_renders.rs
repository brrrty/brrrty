//! An `.ejs` template often sets variables it never declares, which are globals every other
//! template can read. The order check runs such a render again, and on a site of 6,800 posts two
//! of them took most of its time (#1175). One that sets each global before it reads it gives the
//! same page in any order: only what it leaves behind matters, and the check watches for a read
//! of that instead.

use std::fs;
use std::path::Path;
use std::process::Command;

fn has_node() -> bool {
    let ok = Command::new("node").arg("--version").output().is_ok();
    if !ok {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node");
        eprintln!("skipped: no node on PATH");
    }
    ok
}

fn write(root: &Path, rel: &str, body: &str) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, body).unwrap();
}

/// A site with the published ejs and its plugin, two tagged posts and `files`. `before` runs
/// before the config function, `inside` in it.
fn site(before: &str, inside: &str, files: &[(&str, &str)]) -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    let root = t.path();
    for (package, from, names) in [
        ("ejs", "ejs-3.1.10", &["lib/ejs.js", "lib/utils.js"][..]),
        (
            "@11ty/eleventy-plugin-ejs",
            "eleventy-plugin-ejs-1.0.0",
            &["ejsConfig.js"][..],
        ),
    ] {
        let data = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/data")
            .join(from);
        for name in names {
            let text = fs::read_to_string(data.join(name)).unwrap();
            write(root, &format!("node_modules/{package}/{name}"), &text);
        }
        let json = format!(
            r#"{{"name":"{package}","version":"1.0.0","main":"{}"}}"#,
            names[0]
        );
        write(root, &format!("node_modules/{package}/package.json"), &json);
    }
    write(root, "package.json", r#"{"type":"commonjs"}"#);
    write(
        root,
        "brrrty.config.rhai",
        "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
    );
    write(
        root,
        "eleventy.config.js",
        &format!(
            "const ejs = require(\"@11ty/eleventy-plugin-ejs\");\n{before}\nmodule.exports = (c) => {{\n  c.addPlugin(ejs);\n  {inside}\n  return {{ dir: {{ input: \"src\" }} }};\n}};\n"
        ),
    );
    for (name, date, cats) in [("a", "2024-01-05", "x, y"), ("b", "2024-02-07", "y")] {
        write(
            root,
            &format!("src/{name}.md"),
            &format!("---\ntags: post\ndate: {date}\ncats: [{cats}]\n---\n{name}\n"),
        );
    }
    for (name, body) in files {
        write(root, name, body);
    }
    t
}

/// What `BRRRTY_JS_TRACE` says of a build that must work.
fn traced(dir: &Path) -> String {
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(dir)
        .arg("build")
        .env_remove("BRRRTY_NODE")
        .env("BRRRTY_JS_TRACE", "1")
        .output()
        .expect("run brrrty");
    let out = format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    assert!(o.status.success(), "{out}");
    out
}

fn read(dir: &Path, rel: &str) -> String {
    fs::read_to_string(dir.join("_site").join(rel)).unwrap()
}

/// The templates whose renders the replays left out, sorted.
fn left_out(out: &str) -> Vec<&str> {
    let mut names: Vec<&str> = out
        .lines()
        .filter_map(|l| l.strip_prefix("note: the replays may leave out the render of ./src/"))
        .collect();
    names.sort_unstable();
    names.dedup();
    names
}

const AGAIN: &str = "the build is made again";

/// Counts posts by month and category, in globals.
const BUCKETS: &str = "<%
/* a comment */
cats = new Map();
for(post of collections.post) {
	for(cat of post.data.cats) cats.set(cat,0);
}
bucket = [];
for(post of collections.post) {
	date = post.date.toISOString().split('T')[0];
	date = new Date(date);
	date.setDate(1);
	year = date.getFullYear();
	month = date.getMonth();
	existing = bucket.findIndex(b => {
		return b.year === year && b.month === month;
	});
	if(existing === -1) {
		cats.forEach((v,c) => {
			bucket.push({ year, month, name:c, value:0 });
		});
	}
	for(let cat of post.data.cats) {
		existing = bucket.findIndex(b => b.year === year && b.month === month && b.name === cat);
		bucket[existing].value++;
	}
}
%><%- JSON.stringify(bucket) %>";

const COUNTED: &str = r#"[{"year":2024,"month":0,"name":"x","value":1},{"year":2024,"month":0,"name":"y","value":1},{"year":2024,"month":1,"name":"x","value":0},{"year":2024,"month":1,"name":"y","value":1}]"#;

#[test]
fn a_render_that_sets_its_globals_first_is_not_run_again() {
    if !has_node() {
        return;
    }
    let t = site(
        "",
        "",
        &[("src/one.ejs", BUCKETS), ("src/two.ejs", BUCKETS)],
    );
    let out = traced(t.path());
    assert_eq!(left_out(&out), ["one.ejs", "two.ejs"], "{out}");
    assert!(!out.contains(AGAIN), "{out}");
    for page in ["one", "two"] {
        assert_eq!(read(t.path(), &format!("{page}/index.html")), COUNTED);
    }
}

/// As above, with a config that is an ES module and loads a file strict mode would change: such a
/// build isn't started again without the worker's own stack trace formatter.
#[test]
fn a_config_that_loads_sloppy_code_changes_nothing() {
    if !has_node() {
        return;
    }
    let t = site("", "", &[("src/one.ejs", BUCKETS)]);
    write(t.path(), "package.json", r#"{"type":"module"}"#);
    write(
        t.path(),
        "eleventy.config.js",
        "import ejs from \"@11ty/eleventy-plugin-ejs\";\nimport \"./sloppy.cjs\";\nexport default (c) => {\n  c.addPlugin(ejs);\n  return { dir: { input: \"src\" } };\n};\n",
    );
    write(
        t.path(),
        "sloppy.cjs",
        "module.exports = function (a) { arguments[0] = 1; return a; };\n",
    );
    let out = traced(t.path());
    assert_eq!(left_out(&out), ["one.ejs"], "{out}");
    assert_eq!(read(t.path(), "one/index.html"), COUNTED);
}

/// Another page reads the global: what it finds follows the order, as it did before.
#[test]
fn a_page_that_reads_a_global_a_render_left_is_found() {
    if !has_node() {
        return;
    }
    for reader in [
        ("src/z.ejs", "<%= typeof bucket %>"),
        (
            "src/z.11ty.js",
            "module.exports = () => String(typeof bucket);\n",
        ),
        (
            "src/z.11ty.js",
            "module.exports = () => { let n; try { n = bucket.length; } catch { n = 'none'; } return `${n}`; };\n",
        ),
    ] {
        let t = site("", "", &[("src/one.ejs", BUCKETS), reader]);
        let out = traced_any(t.path());
        assert!(out.contains(AGAIN), "{reader:?}: {out}");
    }
}

/// As [`traced`], of a build that may be refused.
fn traced_any(dir: &Path) -> String {
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(dir)
        .arg("build")
        .env_remove("BRRRTY_NODE")
        .env("BRRRTY_JS_TRACE", "1")
        .output()
        .expect("run brrrty");
    String::from_utf8_lossy(&o.stderr).into_owned()
}

/// A global that a page sets itself before it reads it is its own, whoever set it before.
#[test]
fn a_page_may_set_a_global_a_render_left() {
    if !has_node() {
        return;
    }
    let t = site(
        "",
        "",
        &[
            ("src/one.ejs", BUCKETS),
            (
                "src/z.ejs",
                "<% bucket = { n: 1 }; key = 'k'; bucket[key] = 2; %><%- JSON.stringify(bucket) %>",
            ),
        ],
    );
    let out = traced(t.path());
    assert_eq!(left_out(&out), ["one.ejs"], "{out}");
    assert!(!out.contains(AGAIN), "{out}");
    assert_eq!(read(t.path(), "z/index.html"), r#"{"n":1,"k":2}"#);
}

/// Which templates are proven, by their text.
#[test]
fn only_a_render_that_is_proven_is_left_out() {
    if !has_node() {
        return;
    }
    let proven = [
        "<% n = 1; if (n > 0) { m = 2; } else { m = 3; } %><%= m %>",
        "<% let n = 1; for (let i = 0; i < 3; i++) { n += i; } %><%= n %>",
        "<% list = []; for (const p of collections.post) { list.push(p.url); } %><%= list.join() %>",
        "<%= page.url.toUpperCase() %>",
        "<% s = collections.post.map((p) => p.url).join(); %><%= s ? s : 'none' %>",
        "<% t = 1; page.nope?.includes(u = 1); %><%= t %><%= page.url?.toUpperCase() %>",
        "<% e = new Map(); e.set('a', 1); for (f of e.keys()) { g = f; } %><%= e.size %>",
    ];
    let not = [
        // Set only on one way through.
        "<% if (page.url) { m0 = 1; } %><%= m0 %>",
        "<% for (q1 of collections.post) { m1 = 1; } %><%= m1 %>",
        "<% for (;;) { if (page.url) break; m2 = 1; } m3 = 1; %><%= typeof m2 %>",
        "<% collections.post.forEach(() => { m4 = 1; }); %><%= m4 %>",
        // Read before it is set.
        "<% x5 = typeof m5; m5 = 1; %><%= x5 && 1 %>",
        "<% globalThis.m6 = 1; %>1",
        // What it changes may be a built-in's, or shared.
        "<% o7 = {}; k7 = page.fileSlug; o7[k7] = 1; %>1",
        "<% Math.m10 = 1; %>1",
        "<% x11 = []; for (const p of [1]) { x11.push(p); x11 = JSON; } %>1",
        // The clock, random numbers, and other code.
        "<%= new Date() ? 1 : 2 %>",
        "<%= Math.random() ? 1 : 2 %>",
        "<%= new Function('return 1')() %>",
        "<%- include('_includes/part') %>",
        "<% x15 = /1/.test('1'); %><%= x15 %>",
        "<% try { m16 = 1; } catch { } %>1",
        "<% var m17 = 1; %><%= m17 %>",
        "<% x18 = this; %>1",
        "<%= [1, 2].map(String).join() %>",
        // What comes after a `?.` runs only when there is something before it.
        "<% page.nope?.includes(m19 = 1); %><%= typeof m19 %>",
        "<% page.nope?.[(m20 = 1)]; %><%= typeof m20 %>",
        "<% page.nope?.a.b.includes(m21 = 1); %><%= typeof m21 %>",
        "<% page.nope?.a[(m22 = 1)].b; %><%= typeof m22 %>",
        "<% page.url.nope?.(m23 = 1); %><%= typeof m23 %>",
        "<% page.url.includes('a', page.nope?.at(m24 = 1)); %><%= typeof m24 %>",
        // A function the page's data has of Brrrty's own.
        "<% l25 = [collections.post[0].template.read]; l25[0].count = 1; %>1",
        // One of JavaScript's own, as a value.
        "<% x26 = page.url.split; %>1",
        "<% x27 = { at: [].push }; %>1",
        "<% x28 = page[page.fileSlug]; %>1",
        // A callback that runs when what it is given to is walked, or never.
        "<% x29 = new Map(); x30 = x29.keys().map(() => 1); %>1",
    ];
    let mut files: Vec<(String, &str)> = Vec::new();
    for (i, body) in proven.iter().enumerate() {
        files.push((format!("src/yes{i}.ejs"), body));
    }
    for (i, body) in not.iter().enumerate() {
        files.push((format!("src/no{i:02}.ejs"), body));
    }
    files.push(("src/_includes/part.ejs".into(), "1"));
    let files: Vec<(&str, &str)> = files.iter().map(|(n, b)| (n.as_str(), *b)).collect();
    let t = site("", "", &files);
    let out = traced(t.path());
    let want: Vec<String> = (0..proven.len()).map(|i| format!("yes{i}.ejs")).collect();
    assert_eq!(left_out(&out), want, "{out}");
}

/// The proof is of a template's text: something else that changes what the text does rules it out.
#[test]
fn a_render_is_run_again_where_its_text_does_not_say_what_it_does() {
    if !has_node() {
        return;
    }
    let page = "<% n = [3]; %><%= n.join() %>|<%= page.url.trim() %>";
    let data = "---\nn: 1\n---\n<% n = [3]; %><%= typeof n %>";
    let cases = [
        // The site's own version of a method it calls.
        (
            "const join = Array.prototype.join; Array.prototype.join = function (...a) { return join.apply(this, a); };",
            "",
            page,
        ),
        // Another library, or one that was changed.
        (
            "const lib = require(\"ejs\"); const own = lib.compile; lib.compile = (...a) => own(...a);",
            "",
            page,
        ),
        (
            "",
            "c.addPlugin(ejs, { eleventyLibraryOverride: { compile: (...a) => require(\"ejs\").compile(...a) } });",
            page,
        ),
        // Options that give the page's text to the site's code.
        ("", "c.addPlugin(ejs, { escape: (s) => String(s) });", page),
        // The name is the page's data, not a global.
        ("", "", data),
        // The data holds a function of that name.
        ("", "c.addGlobalData(\"o\", { trim: () => 1 });", page),
    ];
    for (before, inside, body) in cases {
        let t = site(before, inside, &[("src/one.ejs", body)]);
        let out = traced_any(t.path());
        assert!(left_out(&out).is_empty(), "{before} {inside} {body}: {out}");
    }
    // Only those: the page alone is proven.
    let t = site("", "", &[("src/one.ejs", page)]);
    let out = traced(t.path());
    assert_eq!(left_out(&out), ["one.ejs"], "{out}");
}

/// Renders that follow the order of the calls through something their text doesn't show: none may
/// be left out, and each page is what it is in 11ty's order. What is wrong, if anything is.
fn order_missed(
    what: &str,
    before: &str,
    files: &[(&str, &str)],
    want: &[(&str, &str)],
) -> Option<String> {
    let t = site(before, "", files);
    let out = traced(t.path());
    let left = left_out(&out);
    let wrong: Vec<String> = want
        .iter()
        .map(|(page, text)| (page, text, read(t.path(), &format!("{page}/index.html"))))
        .filter(|(_, text, got)| got != *text)
        .map(|(page, text, got)| format!("{page} is {got}, not {text}"))
        .collect();
    (!left.is_empty() || !wrong.is_empty())
        .then(|| format!("{what}: left out {left:?}; wrong {wrong:?}"))
}

/// A function in the page's data is the site's code, whatever it is called through.
#[test]
fn a_render_whose_data_holds_a_function_is_run_again() {
    if !has_node() {
        return;
    }
    let cases = [
        (
            "a function's own method",
            "const h = () => 0; h.get = () => ++n; module.exports = { h };",
            "<%= o.h.get('x') %>",
        ),
        (
            "a function in a list",
            "const h = () => 0; h.get = () => ++n; module.exports = { l: [h] };",
            "<%= o.l[0].get('x') %>",
        ),
        (
            "a class",
            "module.exports = { h: class { static get() { return ++n; } } };",
            "<%= o.h.get('x') %>",
        ),
        (
            "a function's text",
            "const h = () => 0; h.toString = () => `${++n}`; module.exports = { h };",
            "<%= o.h %>",
        ),
    ];
    let mut missed = Vec::new();
    for (what, data, body) in cases {
        let data = format!("let n = 0;\n{data}\n");
        missed.extend(order_missed(
            what,
            "",
            &[
                ("src/_data/o.js", &data),
                ("src/one.ejs", body),
                ("src/two.ejs", body),
            ],
            &[("one", "1"), ("two", "2")],
        ));
    }
    missed.extend(order_missed(
        "a write to a function",
        "",
        &[
            ("src/_data/o.js", "module.exports = { h: () => 0 };\n"),
            ("src/one.ejs", "<% l = [o.h]; l[0].count = 1; %>1"),
            ("src/two.ejs", "<%= typeof o.h.count %>"),
        ],
        &[("one", "1"), ("two", "number")],
    ));
    assert!(missed.is_empty(), "{missed:#?}");
}

/// ejs runs functions of its own, and of JavaScript, that no template names.
#[test]
fn a_render_is_run_again_where_the_site_changed_what_ejs_runs() {
    if !has_node() {
        return;
    }
    let page = "<%= 'x' %>";
    let cases = [
        (
            "ejs's escape function",
            "let n = 0; require(\"ejs/lib/utils\").escapeXML = (s) => s + ++n;",
        ),
        (
            "`replace`",
            "let n = 0; const own = String.prototype.replace; String.prototype.replace = function (a, b) { return this == 'x' ? `x${++n}` : own.call(this, a, b); };",
        ),
        (
            "`Symbol.replace`",
            "let n = 0; const own = RegExp.prototype[Symbol.replace]; RegExp.prototype[Symbol.replace] = function (s, b) { return s === 'x' ? `x${++n}` : own.call(this, s, b); };",
        ),
        (
            "`exec`",
            "let n = 0; const own = RegExp.prototype.exec; RegExp.prototype.exec = function (s) { n++; return own.call(this, s); };",
        ),
    ];
    let mut missed = Vec::new();
    for (what, before) in cases {
        let want: &[(&str, &str)] = if what == "`exec`" {
            &[]
        } else {
            &[("one", "x1"), ("two", "x2")]
        };
        missed.extend(order_missed(
            what,
            before,
            &[("src/one.ejs", page), ("src/two.ejs", page)],
            want,
        ));
    }
    assert!(missed.is_empty(), "{missed:#?}");
}

/// The same, before the site loads ejs itself.
#[test]
fn a_render_is_run_again_where_ejs_was_changed_before_it_was_loaded() {
    if !has_node() {
        return;
    }
    let page = "<%= 'x' %>";
    let t = site("", "", &[("src/one.ejs", page), ("src/two.ejs", page)]);
    let config = fs::read_to_string(t.path().join("eleventy.config.js")).unwrap();
    write(
        t.path(),
        "eleventy.config.js",
        &format!("let n = 0; require(\"ejs/lib/utils\").escapeXML = (s) => s + ++n;\n{config}"),
    );
    let out = traced(t.path());
    assert!(left_out(&out).is_empty(), "{out}");
    assert_eq!(read(t.path(), "one/index.html"), "x1");
    assert_eq!(read(t.path(), "two/index.html"), "x2");
}

/// The same, only while the template was compiled: it keeps the function it found.
#[test]
fn a_render_is_run_again_where_ejs_was_changed_while_it_compiled() {
    if !has_node() {
        return;
    }
    let missed = order_missed(
        "put back after the first page",
        "let n = 0; const utils = require(\"ejs/lib/utils\"); const own = utils.escapeXML; utils.escapeXML = (s) => { utils.escapeXML = own; return s + ++n; };",
        &[(
            "src/one.ejs",
            "---\npagination: { data: list, size: 1 }\nlist: [a, b]\npermalink: \"/<%- pagination.pageNumber %>/index.html\"\n---\n<%= 'x' %>",
        )],
        &[("0", "x1"), ("1", "x2")],
    );
    assert_eq!(missed, None);
}

/// What comes after a `?.` may not have run.
#[test]
fn a_global_set_after_an_optional_chain_is_not_taken_for_set() {
    if !has_node() {
        return;
    }
    let t = site(
        "",
        "",
        &[
            (
                "src/one.ejs",
                "<% page.nope?.includes(q = 1); %><%= typeof q %>",
            ),
            ("src/two.ejs", "<% q = 1; %><%= q %>"),
        ],
    );
    let out = traced(t.path());
    assert_eq!(left_out(&out), ["two.ejs"], "{out}");
    assert_eq!(read(t.path(), "one/index.html"), "undefined");
    assert_eq!(read(t.path(), "two/index.html"), "1");
}

/// A getter the site adds to a built-in prototype runs wherever a value of that kind is read.
#[test]
fn a_render_is_run_again_where_the_site_added_to_a_built_in_prototype() {
    if !has_node() {
        return;
    }
    let getter = "{ configurable: true, get() { return ++n; } }";
    let cases = [
        (
            "a text's getter",
            format!("Object.defineProperty(String.prototype, \"nth\", {getter});"),
            "<%= page.url.nth %>",
        ),
        (
            "a number's getter",
            format!("Object.defineProperty(Number.prototype, \"nth\", {getter});"),
            "<% x = [1]; %><%= x.length.nth %>",
        ),
        (
            "a boolean's getter",
            format!("Object.defineProperty(Boolean.prototype, \"nth\", {getter});"),
            "<%= true.nth %>",
        ),
        (
            "a prototype put before a text's",
            format!(
                "Object.setPrototypeOf(String.prototype, Object.create(Object.prototype, {{ nth: {getter} }}));"
            ),
            "<%= page.url.nth %>",
        ),
    ];
    let mut missed = Vec::new();
    for (what, before, body) in cases {
        missed.extend(order_missed(
            what,
            &format!("let n = 0; {before}"),
            &[("src/one.ejs", body), ("src/two.ejs", body)],
            &[("one", "1"), ("two", "2")],
        ));
    }
    assert!(missed.is_empty(), "{missed:#?}");
}

/// What a render writes to is its own only while no value in it can be a function.
#[test]
fn a_render_that_can_write_to_a_built_in_is_run_again() {
    if !has_node() {
        return;
    }
    let mut missed = Vec::new();
    for (what, body, reader) in [
        (
            "the `length` of its own object",
            "<% o3 = { length: o.k }; l3 = [[][o3.length]]; l3[0].foo = page.url; %>x",
            "<%= Array.foo %>",
        ),
        (
            "a `length` it sets later",
            "<% o3 = {}; o3.length = o.k; l3 = [[][o3.length]]; l3[0].foo = page.url; %>x",
            "<%= Array.foo %>",
        ),
        (
            "a callback that runs later",
            "<% m = new Map(); m.set(1, 1); x = []; it = m.keys().map(() => { x = ''.split; }); x = []; for (y of it) { } x.foo = page.url; %>x",
            "<%= ''.split.foo %>",
        ),
    ] {
        missed.extend(order_missed(
            what,
            "",
            &[
                ("src/_data/o.json", r#"{ "k": "constructor" }"#),
                ("src/one.ejs", body),
                ("src/two.ejs", body),
                ("src/z.ejs", reader),
            ],
            &[("z", "/two/")],
        ));
    }
    assert!(missed.is_empty(), "{missed:#?}");
}

/// The order check says it runs everything after all.
const WHOLE: &str = "the order check runs every call again";

/// A read of a global that a render left says only that the render can't be left out, not that
/// anything follows the order: here every page's transform reads what the contents left.
#[test]
fn a_read_of_a_global_a_render_left_that_changes_nothing_builds() {
    if !has_node() {
        return;
    }
    let t = site(
        "",
        "c.addTransform(\"t\", (h) => h + (typeof q === \"undefined\" ? \"\" : q));",
        &[("src/one.ejs", "<% q = 1; %>x"), ("src/z.ejs", "z")],
    );
    let out = traced(t.path());
    assert_eq!(left_out(&out), ["one.ejs", "z.ejs"], "{out}");
    assert!(out.contains(WHOLE), "{out}");
    assert!(!out.contains(AGAIN), "{out}");
    assert_eq!(read(t.path(), "one/index.html"), "x1");
    assert_eq!(read(t.path(), "z/index.html"), "z1");

    // The replays of the contents, which ran while the layouts rendered, are run again too.
    let t = site(
        "",
        "",
        &[
            ("src/one.ejs", BUCKETS),
            (
                "src/z.11ty.js",
                "module.exports = (data) => { const seen = typeof bucket; return seen && `${data.collections.post.length}`; };\n",
            ),
        ],
    );
    let out = traced(t.path());
    assert_eq!(left_out(&out), ["one.ejs"], "{out}");
    assert!(out.contains(WHOLE), "{out}");
    assert!(!out.contains(AGAIN), "{out}");
    assert_eq!(read(t.path(), "one/index.html"), COUNTED);
    assert_eq!(read(t.path(), "z/index.html"), "2");
}

/// A look at how such a global is defined reads it too.
#[test]
fn a_look_at_how_a_global_a_render_left_is_defined_is_found() {
    if !has_node() {
        return;
    }
    let looks = [
        "Object.getOwnPropertyDescriptor(globalThis, 'q')?.value",
        "Reflect.getOwnPropertyDescriptor(globalThis, 'q')?.value",
        "(globalThis.__lookupGetter__('q') ? 'a getter' : globalThis.q)",
        "(Object.defineProperty(globalThis, 'q', { enumerable: true }), globalThis.q)",
    ];
    // A build with such a handler starts without the worker's stand-ins for these functions.
    for inside in ["", "c.on(\"eleventy.before\", () => {});"] {
        for look in looks {
            let reader = format!("module.exports = () => String({look});\n");
            let page = "<% q = page.url; %>x";
            let t = site(
                "",
                inside,
                &[
                    ("src/one.ejs", page),
                    ("src/two.ejs", page),
                    ("src/z.11ty.js", &reader),
                ],
            );
            let out = traced(t.path());
            assert_eq!(left_out(&out), ["one.ejs", "two.ejs"], "{look}: {out}");
            assert!(out.contains(AGAIN), "{look}: {out}");
            assert_eq!(read(t.path(), "z/index.html"), "/two/", "{look}: {out}");
        }
    }
}

/// The pages that aren't what they are in 11ty's order.
fn wrong_pages(what: &str, files: &[(&str, &str)], want: &[(&str, &str)]) -> Vec<String> {
    let t = site("", "", files);
    let out = traced(t.path());
    let pages = want.iter().map(|(page, text)| {
        let got = read(t.path(), &format!("{page}/index.html"));
        (got != *text).then(|| format!("{what}: {page} is {got}, not {text}; {:?}", left_out(&out)))
    });
    pages.flatten().collect()
}

/// Nothing sees a change of a `Map` in the page's data.
#[test]
fn a_render_whose_data_holds_a_map_is_run_again() {
    if !has_node() {
        return;
    }
    let writes = |code: &str| format!("module.exports = (data) => {{ {code}; return 'x'; }};\n");
    let set = writes("data.o.m.set('a', data.page.url)");
    let count = writes("data.o.m.set('a', data.o.m.get('a') + 1)");
    let own = writes("data.o.m.foo = data.page.url");
    let inside = writes("data.o.m.get('in').foo = data.page.url");
    let mut wrong = Vec::new();
    for (what, write, body) in [
        ("an entry", &set, "<%= o.m.get('a') %>"),
        ("a counter", &count, "<%= o.m.get('a') %>"),
        ("a property", &own, "<%= o.m.foo %>"),
        ("an object in it", &inside, "<%= o.m.get('in').foo %>"),
    ] {
        let files = [
            (
                "src/_data/o.js",
                "module.exports = { m: new Map([[\"a\", 0], [\"in\", {}]]) };\n",
            ),
            ("src/one.11ty.js", write.as_str()),
            ("src/two.11ty.js", write.as_str()),
            ("src/a0.ejs", body),
            ("src/z.ejs", body),
        ];
        let t = site("", "", &files);
        let out = traced_any(t.path());
        if !left_out(&out).is_empty() {
            wrong.push(format!("{what}: left out {:?}", left_out(&out)));
        }
    }
    // As 11ty 3.1.8 gives them.
    wrong.extend(wrong_pages(
        "an entry",
        &[
            (
                "src/_data/o.js",
                "module.exports = { m: new Map([[\"a\", 0]]) };\n",
            ),
            ("src/one.11ty.js", &set),
            ("src/two.11ty.js", &set),
            ("src/a0.ejs", "<%= o.m.get('a') %>"),
            ("src/z.ejs", "<%= o.m.get('a') %>"),
        ],
        &[("a0", "0"), ("z", "0")],
    ));
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Nor of a date, beyond its time: the check looks at the dates once all calls have ended.
#[test]
fn a_change_of_a_date_in_the_data_is_found() {
    if !has_node() {
        return;
    }
    let data = ("src/_data/o.js", "module.exports = { d: new Date(0) };\n");
    let mut wrong = Vec::new();
    let body = "<% l = [o.d]; l[0].foo = page.url; %>x";
    wrong.extend(wrong_pages(
        "a property",
        &[
            data,
            ("src/one.ejs", body),
            ("src/two.ejs", body),
            ("src/z.ejs", "<%= o.d.foo %>"),
        ],
        &[("z", "/two/")],
    ));
    for (what, writer) in [
        (
            "an item's date",
            "data.collections.post[0].date.foo = data.page.url",
        ),
        (
            "a hidden property",
            "Object.defineProperty(data.collections.post[0].date, 'foo', { value: data.page.url, configurable: true })",
        ),
        (
            "a prototype",
            "Object.setPrototypeOf(data.collections.post[0].date, Object.create(Date.prototype, { foo: { value: data.page.url } }))",
        ),
    ] {
        let writer = format!("module.exports = (data) => {{ {writer}; return 'x'; }};\n");
        let files = [
            ("src/one.11ty.js", writer.as_str()),
            ("src/two.11ty.js", writer.as_str()),
            ("src/z.ejs", "<%= collections.post[0].date.foo %>"),
        ];
        wrong.extend(wrong_pages(what, &files, &[("z", "")]));
    }
    assert!(wrong.is_empty(), "{wrong:#?}");

    // Dates that nothing changes leave the proof as it is.
    let t = site(
        "",
        "",
        &[
            data,
            ("src/one.ejs", "<%= o.d.getTime() %>|<%= page.date.foo %>"),
        ],
    );
    let out = traced(t.path());
    assert_eq!(left_out(&out), ["one.ejs"], "{out}");
    assert!(!out.contains(WHOLE), "{out}");
    assert_eq!(read(t.path(), "one/index.html"), "0|");
}

/// A date that a page keeps and another changes, and one that is put back as it was.
#[test]
fn a_change_of_a_date_that_does_not_last_is_found() {
    if !has_node() {
        return;
    }
    let data = ("src/_data/o.js", "module.exports = { d: new Date(0) };\n");
    for (what, one, two, body) in [
        (
            "a property",
            "data.o.d.foo = 1",
            "delete data.o.d.foo",
            "<%= o.d.foo %>",
        ),
        (
            "a kept date's time",
            "globalThis.kept = data.o.d",
            "globalThis.kept?.setTime(5)",
            "<%= o.d.getTime() %>",
        ),
    ] {
        let page = |code| format!("module.exports = (data) => {{ {code}; return 'x'; }};\n");
        let t = site(
            "",
            "",
            &[
                data,
                ("src/one.11ty.js", &page(one)),
                ("src/two.11ty.js", &page(two)),
                ("src/z.ejs", body),
            ],
        );
        let out = traced_any(t.path());
        assert!(
            left_out(&out).is_empty() || out.contains(WHOLE) || out.contains(AGAIN),
            "{what}: {out}"
        );
    }
}
