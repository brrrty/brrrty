//! An `eleventy.after` handler that reads what the pages' renders noted sees it as 11ty's order
//! leaves it, or isn't run (brrrty#1269).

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

/// Eight pages of a custom extension, whose render is `render`, with `setup` in the config.
fn build(setup: &str, render: &str, extra: &[(&str, &str)]) -> (tempfile::TempDir, Output) {
    let t = tempfile::tempdir().unwrap();
    let config = format!(
        "const fs = require(\"fs\");\nmodule.exports = (c) => {{\n  c.addTemplateFormats(\"tt\");\n  c.addExtension(\"tt\", {{ compile: () => (d) => {{ {render} return \"x\"; }} }});\n  {setup}\n  return {{ dir: {{ input: \"src\" }} }};\n}};\n"
    );
    let mut files = vec![
        ("package.json", r#"{"type":"commonjs"}"#),
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        ("eleventy.config.js", config.as_str()),
    ];
    let pages: Vec<String> = ('a'..='h').map(|p| format!("src/{p}.tt")).collect();
    files.extend(pages.iter().map(|p| (p.as_str(), "text")));
    files.extend_from_slice(extra);
    for (rel, body) in files {
        let p = t.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .arg("build")
        .env("BRRRTY_JS_TRACE", "1")
        .env_remove("BRRRTY_NODE")
        .output()
        .expect("run brrrty");
    (t, o)
}

fn text(o: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

fn refused(o: &Output, name: &str) {
    let out = text(o);
    assert!(!o.status.success(), "{out}");
    assert!(
        out.contains("eleventy.after handler (eleventy.config.js:")
            && out.contains(&format!("reads `{name}`, which the pages' renders change")),
        "{out}"
    );
}

/// The build passes and the handler wrote `want` to `n`.
fn wrote(t: &tempfile::TempDir, o: &Output, want: &str) {
    assert!(o.status.success(), "{}", text(o));
    let got = fs::read_to_string(t.path().join("n")).unwrap();
    assert_eq!(got, want, "{}", text(o));
}

/// The handler ran, and one warning names what it reads.
fn warned(o: &Output, name: &str) {
    let out = text(o);
    assert!(o.status.success(), "{out}");
    let warnings: Vec<_> = (out.lines())
        .filter(|l| l.contains("Brrrty can't tell whether"))
        .collect();
    assert_eq!(warnings.len(), 1, "{out}");
    assert!(warnings[0].contains(&format!("reads `{name}`")), "{out}");
}

const WRITES_LOG: &str = r#"c.on("eleventy.after", () => fs.writeFileSync("n", log.join("|")));"#;
const URLS: &str = "/a/|/b/|/c/|/d/|/e/|/f/|/g/|/h/";

#[test]
fn a_log_of_the_pages_urls_is_in_11tys_order() {
    if !has_node() {
        return;
    }
    let setup = format!("const log = [];\n  {WRITES_LOG}");
    let (t, o) = build(&setup, "log.push(d.page.url);", &[]);
    wrote(&t, &o, URLS);
}

#[test]
fn a_log_of_pages_that_read_content_is_in_11tys_order_or_refused() {
    if !has_node() {
        return;
    }
    let setup = format!("const log = [];\n  {WRITES_LOG}");
    let render =
        "log.push(d.page.url); for (const p of d.collections.posts || []) p.templateContent;";
    let post = "---\ntags: posts\n---\nhi\n";
    let (t, o) = build(&setup, render, &[("src/p.md", post), ("src/q.md", post)]);
    if o.status.success() {
        wrote(&t, &o, URLS);
    } else {
        refused(&o, "log");
        assert!(!t.path().join("n").exists());
    }
}

#[test]
fn state_reached_by_another_way_is_in_11tys_order() {
    if !has_node() {
        return;
    }
    // Behind a helper, on the global object, in a module, bound, behind a getter, on a prototype,
    // and in what `console` is given.
    let push = "log.push(d.page.url);";
    for (setup, render) in [
        (
            r#"const dump = () => log.join("|"); c.on("eleventy.after", () => fs.writeFileSync("n", dump()));"#,
            push,
        ),
        (
            r#"global.log = []; c.on("eleventy.after", () => fs.writeFileSync("n", global.log.join("|")));"#,
            "global.log.push(d.page.url);",
        ),
        (
            r#"global.log = []; c.on("eleventy.after", () => fs.writeFileSync("n", global["log"].join("|")));"#,
            "global.log.push(d.page.url);",
        ),
        (
            r#"const store = require("./store.js"); c.on("eleventy.after", () => fs.writeFileSync("n", store.all()));"#,
            "require(\"./store.js\").add(d.page.url);",
        ),
        (
            r#"c.on("eleventy.after", function () { fs.writeFileSync("n", this.log.join("|")); }.bind({ log }));"#,
            push,
        ),
        (
            r#"const o = { get all() { return log.join("|"); } }; c.on("eleventy.after", () => fs.writeFileSync("n", o.all));"#,
            push,
        ),
        (
            r#"class Dump { all() { return log.join("|"); } } const o = new Dump(); c.on("eleventy.after", () => fs.writeFileSync("n", o.all()));"#,
            push,
        ),
        (
            r#"c.on("eleventy.after", () => console.log((fs.writeFileSync("n", log.join("|")), 1)));"#,
            push,
        ),
    ] {
        let setup = format!("const log = [];\n  {setup}");
        let store = "const seen = new Set();\nexports.add = (u) => seen.add(u);\nexports.all = () => [...seen].join(\"|\");\n";
        let (t, o) = build(&setup, render, &[("store.js", store)]);
        wrote(&t, &o, URLS);
    }
}

#[test]
fn state_that_no_order_changes_is_built_side_by_side() {
    if !has_node() {
        return;
    }
    for (setup, render, want) in [
        (
            r#"c.on("eleventy.after", () => fs.writeFileSync("n", String(count)));"#,
            "count++;",
            "8",
        ),
        // It never reads what the renders left.
        (
            r#"c.on("eleventy.after", () => { log.clear(); count = 0; fs.writeFileSync("n", "done"); });"#,
            "log.add(d.page.url); count = d.page.url;",
            "done",
        ),
        // Only `console` is given it.
        (
            r#"c.on("eleventy.after", ({ results }) => { console.log(log.size, [...log].join()); fs.writeFileSync("n", String(results.length)); });"#,
            "log.add(d.page.url);",
            "8",
        ),
    ] {
        let setup = format!("let count = 0; const log = new Set();\n  {setup}");
        let (t, o) = build(&setup, render, &[]);
        wrote(&t, &o, want);
        assert!(!text(&o).contains("one page at a time"), "{}", text(&o));
    }
}

#[test]
fn a_registry_a_filter_fills_is_built() {
    if !has_node() {
        return;
    }
    let setup = r#"const cards = new Map();
  c.addFilter("card", (u) => { cards.set(u, u.length); return u; });
  c.on("eleventy.after", () => fs.writeFileSync("n", [...cards.keys()].sort().join("|")));"#;
    let page = "{{ page.url | card }}";
    let (t, o) = build(setup, "", &[("src/y.njk", page), ("src/z.njk", page)]);
    wrote(&t, &o, "/y/|/z/");
}

/// 11ty renders the layouts of all pages side by side, so one page's outer layout may come after
/// another's inner one.
#[test]
fn a_log_that_two_layouts_of_a_page_write_is_refused() {
    if !has_node() {
        return;
    }
    let setup = format!(
        "const log = []; c.addFilter(\"note\", (u, at) => {{ log.push(at + u); return u; }});\n  {WRITES_LOG}"
    );
    let page = "---\nlayout: in.njk\n---\nx";
    let (t, o) = build(
        &setup,
        "",
        &[
            ("src/y.njk", page),
            ("src/z.njk", page),
            (
                "src/_includes/in.njk",
                "---\nlayout: out.njk\n---\n{{ page.url | note('in') }}{{ content | safe }}",
            ),
            (
                "src/_includes/out.njk",
                "{{ page.url | note('out') }}{{ content | safe }}",
            ),
        ],
    );
    refused(&o, "log");
    assert!(!t.path().join("n").exists());
}

#[test]
fn what_a_collection_notes_is_as_11ty_would() {
    if !has_node() {
        return;
    }
    let setup = r#"const tags = [];
  c.addCollection("every", (api) => { tags.push("made"); return api.getAll(); });
  c.on("eleventy.after", () => fs.writeFileSync("n", tags.join()));"#;
    let (t, o) = build(setup, "", &[]);
    wrote(&t, &o, "made");
}

/// Two layouts of a page fill a `Map`, so the order of its entries isn't known. A handler that does
/// the same for each entry, and lets no other see it, can't show that; the others are refused.
#[test]
fn a_registry_whose_order_does_not_show_is_built() {
    if !has_node() {
        return;
    }
    let page = "---\nlayout: in.njk\n---\nx";
    let files = [
        ("src/y.njk", page),
        ("src/z.njk", page),
        (
            "src/_includes/in.njk",
            "---\nlayout: out.njk\n---\n{{ page.url | card('in') }}{{ content | safe }}",
        ),
        (
            "src/_includes/out.njk",
            "{{ page.url | card('out') }}{{ content | safe }}",
        ),
        (
            "node_modules/@11ty/eleventy-img/package.json",
            r#"{"name":"@11ty/eleventy-img","version":"6.0.0","main":"img.js"}"#,
        ),
        (
            "node_modules/@11ty/eleventy-img/img.js",
            "module.exports = async (text, o) => require('fs').writeFileSync(o.filenameFormat(), text);\n",
        ),
        (
            "cards.js",
            r#"const fs = require("fs"); const path = require("path"); const Image = require("@11ty/eleventy-img");
const WIDTH = 9;
const clean = (v) => String(v).replace(/&/g, "+").replace(/</g, "(");
exports.create = () => {
  const jobs = new Map();
  const lines = (t) => { const out = []; for (const w of t.split("/")) if (w) out.push(w); return out; };
  const cut = (l, most) => { if (l.length > most) { const kept = l.slice(0, most); kept[most - 1] = kept[most - 1].replace(/.$/, "") + "~"; return kept; } return l; };
  const all_of = []; const add = (x) => all_of.push(x);
  const svg = ({ at, u }) => { let s = cut([], 4).map((x, i) => `${i}${clean(x)}`).join(""); for (const l of lines(u)) s += l; return `${at}${WIDTH}${s}`; };
  const all = (run) => Promise.all([...jobs].map(run));
  return {
    register: (u, at) => { jobs.set(at + u.replace(/\//g, ""), { u, at }); return at; },
    image: async (dir) => { const d = path.join(dir, "."); await Promise.all([...jobs].map(([name, job]) => Image(Buffer.from(svg(job)), { filenameFormat: () => path.join(d, `${name}.card`) }))); },
    write: async () => { for (const [name, job] of jobs) { fs.writeFileSync(`${name}.card`, svg(job)); } },
    sorted: () => { for (const name of [...jobs.keys()].sort()) fs.appendFileSync("n", name); },
    looked: () => { if (jobs.has("iny") && jobs.size === 4) fs.writeFileSync("iny.card", svg(jobs.get("iny"))); },
    values: () => fs.writeFileSync("n", [...jobs.values()].sort().map((j) => j.at + j.u).join()),
    joined: () => fs.writeFileSync("n", [...jobs.keys()].join()),
    appended: () => { for (const [name] of jobs) fs.appendFileSync("n", name); },
    last: () => { for (const [name] of jobs) fs.writeFileSync("n", name); },
    named: () => { for (const [name] of jobs) [name].map(add); fs.writeFileSync("n", all_of.join()); },
    pushed: () => { const out = []; const add = (x) => out.push(x); for (const [name] of jobs) add(name); fs.writeFileSync("n", out.join()); },
    counted: () => { let i = 0; for (const [name] of jobs) fs.writeFileSync(name + ".card", String(i++)); },
    given: () => all(([name]) => fs.appendFileSync("n", name)),
    placed: () => { for (const [i, [name]] of [...jobs].entries()) fs.writeFileSync(`${name}.card`, String(i)); },
    shortened: () => { for (const [name] of jobs) fs.writeFileSync("n" + name.length, name); },
    helped: () => { const fsn = (k, j) => fs.writeFileSync("n" + j.at.length, k); for (const [name, job] of jobs) fsn(name, job); },
    valued: () => { for (const job of jobs.values()) fs.writeFileSync(`${job.u.length}.card`, job.at); },
  };
};
"#,
        ),
    ];
    let run = |does: &str| {
        let setup = format!(
            "const {{ register, {does} }} = require(\"./cards.js\").create(); c.addFilter(\"card\", register);\n  c.on(\"eleventy.after\", () => {does}(\".\"));"
        );
        build(&setup, "", &files)
    };
    for does in ["image", "write", "sorted", "looked"] {
        let (t, o) = run(does);
        assert!(o.status.success(), "{does}: {}", text(&o));
        // The order isn't even asked about.
        assert!(!text(&o).contains("one page at a time"), "{}", text(&o));
        if does == "sorted" {
            wrote(&t, &o, "inyinzoutyoutz");
        } else {
            let card = fs::read_to_string(t.path().join("iny.card")).unwrap();
            assert_eq!(card, "in9y", "{does}");
        }
    }
    // Each of these builds three times over: a few side by side.
    let refuse = &|some: &[&str]| {
        for does in some {
            let (_t, o) = run(does);
            refused(&o, does);
        }
    };
    std::thread::scope(|s| {
        for some in [
            ["values", "joined", "appended"],
            ["last", "named", "pushed"],
            ["counted", "given", "placed"],
            ["shortened", "helped", "valued"],
        ] {
            s.spawn(move || refuse(&some));
        }
    });
}

/// Brrrty stands in for a method of eleventy-img's class, in the build's worker only. A handler that
/// can reach the class sees no other state for that.
#[test]
fn what_brrrty_changes_in_eleventy_img_is_no_state() {
    if !has_node() {
        return;
    }
    let setup = r#"const Image = require("@11ty/eleventy-img"); const seen = new Map();
  const cards = { add: (u) => { seen.set(u, u.length); return u; }, write: () => Image("n", [...seen.keys()].sort().join("|")) };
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
    wrote(&t, &o, "/y/|/z/");
    assert!(!text(&o).contains("one page at a time"), "{}", text(&o));
}

/// The same in ES modules, whose imports V8 keeps in a scope of their own.
#[test]
fn a_registry_in_an_es_module_is_built() {
    if !has_node() {
        return;
    }
    let page = "---\nlayout: in.njk\n---\nx";
    let t = tempfile::tempdir().unwrap();
    for (rel, body) in [
        ("package.json", r#"{"type":"module"}"#),
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        (
            "eleventy.config.js",
            r#"import { create } from "./cards.js";
export default (c) => {
  const cards = create({ host: "example.com" });
  c.on("eleventy.before", () => cards.reset());
  c.on("eleventy.after", ({ directories, dir }) => cards.render((directories || dir).output));
  c.addFilter("card", (u, at) => cards.register(u, at));
  return { dir: { input: "src" } };
};
"#,
        ),
        (
            "cards.js",
            r#"import path from "node:path";
import crypto from "node:crypto";
import Image from "@11ty/eleventy-img";
const SIZE = 9;
const escape = (v) => String(v).replace(/&/g, "&amp;");
export function create({ host }) {
  const jobs = new Map();
  const draw = ({ at, u }) => `${at}${SIZE}${escape(host)}${u.split("/").filter(Boolean).map((w) => escape(w)).join()}`;
  const register = (u, at) => {
    const job = { u: String(u || ""), at };
    const hash = crypto.createHash("sha256").update(draw(job)).digest("hex").slice(0, 4);
    jobs.set(`${at}${u.replace(/[^a-z]/g, "")}`, job);
    return hash;
  };
  const render = async (out) => {
    const dir = path.join(out, "/cards/");
    await Promise.all(
      [...jobs].map(([name, job]) => Image(Buffer.from(draw(job)), { widths: [SIZE], outputDir: dir, filenameFormat: () => `${name}.png` })),
    );
  };
  return { register, render, reset: () => jobs.clear(), width: SIZE };
}
"#,
        ),
        (
            "node_modules/@11ty/eleventy-img/package.json",
            r#"{"name":"@11ty/eleventy-img","version":"6.0.0","type":"module","main":"img.js"}"#,
        ),
        (
            "node_modules/@11ty/eleventy-img/img.js",
            "import fs from 'node:fs';\nimport Image from './src/image.js';\nexport default async function make(text, o) { fs.mkdirSync(o.outputDir, { recursive: true }); fs.writeFileSync(o.outputDir + o.filenameFormat(), text); }\nmake.Image = Image;\n",
        ),
        (
            "node_modules/@11ty/eleventy-img/src/image.js",
            "export default class Image {\n  async resize() {}\n}\n",
        ),
        ("src/y.njk", page),
        ("src/z.njk", page),
        (
            "src/_includes/in.njk",
            "---\nlayout: out.njk\n---\n{{ page.url | card('in') }}{{ content | safe }}",
        ),
        (
            "src/_includes/out.njk",
            "{{ page.url | card('out') }}{{ content | safe }}",
        ),
    ] {
        let p = t.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .arg("build")
        .env("BRRRTY_JS_TRACE", "1")
        .env_remove("BRRRTY_NODE")
        .output()
        .expect("run brrrty");
    assert!(o.status.success(), "{}", text(&o));
    let card = fs::read_to_string(t.path().join("_site/cards/outz.png")).unwrap();
    assert_eq!(card, "out9example.comz");
}

/// What a call gives follows how the layouts take turns, but no page shows it, and the handler reads
/// something else: that is still compared.
#[test]
fn another_functions_state_does_not_refuse_the_handler() {
    if !has_node() {
        return;
    }
    let setup = format!(
        "const log = []; let n = 0; c.addFilter(\"nth\", () => n++); c.addFilter(\"note\", (u) => {{ log.push(u); return u; }});\n  {WRITES_LOG}"
    );
    let page = "---\nlayout: in.njk\n---\n{{ page.url | note }}";
    let files = [
        ("src/y.njk", page),
        ("src/z.njk", page),
        (
            "src/_includes/in.njk",
            "---\nlayout: out.njk\n---\n{% set a = '' | nth %}{{ content | safe }}",
        ),
        (
            "src/_includes/out.njk",
            "{% set b = '' | nth %}{{ content | safe }}",
        ),
    ];
    let (t, o) = build(&setup, "", &files);
    wrote(&t, &o, "/y/|/z/");
}

/// 11ty renders every page's content before the first layout.
#[test]
fn a_log_of_contents_and_layouts_is_in_11tys_order() {
    if !has_node() {
        return;
    }
    let setup = format!(
        "const log = []; c.addFilter(\"note\", (u, at) => {{ log.push(at + u); return u; }});\n  {WRITES_LOG}"
    );
    let page = "---\nlayout: in.njk\n---\n{{ page.url | note('c') }}";
    let layout = "{{ page.url | note('in') }}{{ content | safe }}";
    let files = [
        ("src/y.njk", page),
        ("src/z.njk", page),
        ("src/_includes/in.njk", layout),
    ];
    let (t, o) = build(&setup, "", &files);
    wrote(&t, &o, "c/y/|c/z/|in/y/|in/z/");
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
            "for (let i = 0; i < {collections}; i++) c.addCollection(\"c\" + i, (api) => api.getAll());\n  c.on(\"eleventy.after\", () => fs.writeFileSync(\"n\", \"done\"));"
        );
        let (t, o) = build(&setup, "", &[]);
        wrote(&t, &o, "done");
        let out = text(&o);
        let notes: Vec<String> = (out.lines())
            .filter(|l| l.contains("what the after handlers read"))
            .map(str::to_string)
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

/// Its state wasn't looked at before the pages rendered, as it wasn't there.
#[test]
fn a_handler_that_a_page_adds_sees_the_log_in_11tys_order() {
    if !has_node() {
        return;
    }
    let render = format!("if (!added) {{ added = true; {WRITES_LOG} }} log.push(d.page.url);");
    let (t, o) = build("let added = false; const log = [];", &render, &[]);
    wrote(&t, &o, URLS);
}

/// 11ty adds the pages of folders with JavaScript data files in an order that changes from build to
/// build, so rendering one page at a time tells nothing of the handler, and it would lose what the
/// computed function adds to other pages. The pages are as without the handler.
#[test]
fn where_the_order_changes_in_11ty_the_handler_is_refused_and_the_pages_stay() {
    if !has_node() {
        return;
    }
    let page =
        "---\ndate: 2020-01-01\n---\n{{ links | sort | join(' ') if links }}{{ page.url | note }}";
    let data = "module.exports = { tags: 'post' };";
    let files = [
        ("src/k/k.11tydata.js", data),
        ("src/m/m.11tydata.js", data),
        ("src/k/k1.njk", page),
        ("src/m/m1.njk", page),
    ];
    let adds = r#"const log = []; c.addFilter("note", (u) => { log.push(u); return u; });
  c.addGlobalData("eleventyComputed.adds", () => async (d) => {
    const all = d.collections.all;
    if (!all.length || d.page.fileSlug !== "k1") return 0;
    const to = all.find((p) => p.fileSlug === "m1").data;
    to.links = ["k1"];
    return 1;
  });"#;
    let m1 = |t: &tempfile::TempDir| fs::read_to_string(t.path().join("_site/m/m1/index.html"));
    let (t, o) = build(adds, "", &files);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(m1(&t).unwrap(), "k1/m/m1/");
    let (t, o) = build(&format!("{adds}\n  {WRITES_LOG}"), "", &files);
    refused(&o, "log");
    assert!(!text(&o).contains("one page at a time"), "{}", text(&o));
    assert_eq!(m1(&t).unwrap(), "k1/m/m1/");
}

/// The interlinker plugin's handler prints the dead links it found, or writes them to a file.
#[test]
fn the_interlinkers_handler_is_compared_only_where_it_writes() {
    if !has_node() {
        return;
    }
    let plugin = r#"const fs = require("fs");
module.exports = (c, options) => {
  const opts = Object.assign({ deadLinkReport: "console" }, options);
  const links = { dead: [], report(to) { if (to === "console") for (const l of this.dead) console.warn(l); else fs.writeFileSync("n", this.dead.join("|")); } };
  c.on("eleventy.after", () => { if (opts.deadLinkReport !== "none") links.report(opts.deadLinkReport); });
  c.addFilter("find", (u) => { links.dead.push(u); return u; });
};
"#;
    for (options, compared) in [
        ("{}", false),
        ("{ deadLinkReport: 'none' }", false),
        ("{ deadLinkReport: 'json' }", true),
    ] {
        let setup = format!(
            "c.addPlugin(require(\"@photogabble/eleventy-plugin-interlinker\"), {options});"
        );
        let page = "---\nlayout: in.njk\n---\nx";
        let files = [
            (
                "node_modules/@photogabble/eleventy-plugin-interlinker/package.json",
                r#"{"name":"@photogabble/eleventy-plugin-interlinker","version":"1.1.0","main":"index.js"}"#,
            ),
            (
                "node_modules/@photogabble/eleventy-plugin-interlinker/index.js",
                plugin,
            ),
            ("src/y.njk", page),
            ("src/z.njk", page),
            (
                "src/_includes/in.njk",
                "---\nlayout: out.njk\n---\n{{ page.url | find }}{{ content | safe }}",
            ),
            (
                "src/_includes/out.njk",
                "{{ page.url | find }}{{ content | safe }}",
            ),
        ];
        let (_t, o) = build(&setup, "", &files);
        let out = text(&o);
        assert_eq!(
            out.contains("one page at a time"),
            compared,
            "{options}: {out}"
        );
        assert_eq!(o.status.success(), !compared, "{options}: {out}");
    }
}

/// Two entries can give one file, and then the last one wins, which is the order.
#[test]
fn a_file_name_that_only_mentions_the_entry_follows_the_order() {
    if !has_node() {
        return;
    }
    for (kind, add, body) in [
        (
            "Set",
            "s.add(d.page.url);",
            r#"for (const u of s) fs.writeFileSync("n" + u.length, u);"#,
        ),
        (
            "Map",
            "s.set(d.page.url, 1);",
            r#"for (const [u] of s) fs.writeFileSync("n" + u.length, u);"#,
        ),
        (
            "Set",
            "s.add(d.page.url);",
            r#"for (const u of s) write(u, "n" + u.length);"#,
        ),
        (
            "Set",
            "s.add(d.page.url);",
            r#"s.forEach((u) => { const to = `n${u.length}`; fs.writeFileSync(to, u); });"#,
        ),
    ] {
        let setup = format!(
            "const s = new {kind}(); const write = (u, to) => fs.writeFileSync(to, u);\n  c.on(\"eleventy.after\", () => {{ {body} }});"
        );
        let (t, o) = build(&setup, add, &[]);
        assert!(o.status.success(), "{}", text(&o));
        let got = fs::read_to_string(t.path().join("n3")).unwrap();
        assert_eq!(got, "/h/", "{body}: {}", text(&o));
    }
}

/// What belongs to the process (a child, a folder's random name, a timer, a pid) is another in
/// every replay, whatever the order, so it says nothing of the order.
#[test]
fn what_belongs_to_the_process_does_not_refuse_the_handler() {
    if !has_node() {
        return;
    }
    let browser = r#"const { spawn } = require("child_process");
class Browser { constructor() { this.child = spawn("sleep", ["20"]); this.pages = []; } open(u) { this.pages.push(u + this.child.pid); } close() { this.child.kill(); } }
exports.launch = () => new Browser();
"#;
    for (render, after) in [
        (
            r#"p ??= require("child_process").spawn("sleep", ["20"]);"#,
            "p.kill();",
        ),
        (
            r#"class Shared { constructor() { this.child = require("child_process").spawn("sleep", ["20"]); } close() { this.child.kill(); } } p ??= new Shared();"#,
            "p.close();",
        ),
        (
            r#"p ??= require("browser").launch(); p.open(d.page.url);"#,
            "p.close();",
        ),
        (
            r#"p ??= fs.mkdtempSync(require("path").join(require("os").tmpdir(), "noted-"));"#,
            "fs.rmSync(p, { recursive: true });",
        ),
        ("p ??= setTimeout(() => {}, 100000);", "clearTimeout(p);"),
        ("p ??= process.pid;", "if (!p) throw 1;"),
        (
            "p = Math.max(p ?? 0, process.memoryUsage().rss);",
            "if (!p) throw 1;",
        ),
    ] {
        let setup = format!(
            "let p;\n  c.on(\"eleventy.after\", () => {{ {after} fs.writeFileSync(\"n\", \"closed\"); }});"
        );
        let files = [
            (
                "node_modules/browser/package.json",
                r#"{"name":"browser","version":"1.0.0","main":"index.js"}"#,
            ),
            ("node_modules/browser/index.js", browser),
        ];
        let (t, o) = build(&setup, render, &files);
        wrote(&t, &o, "closed");
        assert!(!text(&o).contains("one page at a time"), "{}", text(&o));
    }
}

/// Texts that hold what is the process's differ in every replay: that proves nothing of the order, so
/// the handler runs, with a warning, in every build alike.
#[test]
fn what_may_be_the_processs_is_run_with_a_warning() {
    if !has_node() {
        return;
    }
    for (state, render, after) in [
        (
            "const v = [];",
            "v.push(d.page.url + process.pid);",
            "v.join();",
        ),
        // A temporary folder for each page, whose names have any shape.
        (
            "const v = {};",
            r#"v[d.page.url] = fs.mkdtempSync(require("path").join(require("os").tmpdir(), "nt-"));"#,
            "for (const k in v) fs.rmSync(v[k], { recursive: true });",
        ),
        (
            "const v = new Map();",
            r#"v.set(d.page.url, fs.mkdtempSync(require("path").join(require("os").tmpdir(), "nt-")));"#,
            "for (const f of v.values()) fs.rmSync(f, { recursive: true });",
        ),
        // The order of its keys is lost, and its values are the process's.
        (
            "const v = {};",
            "v[d.page.url] = process.pid;",
            "Object.keys(v).join();",
        ),
        ("let v;", "v ??= process.pid;", "if (!v) throw 1;"),
    ] {
        let setup = format!(
            "{state}\n  c.on(\"eleventy.after\", () => {{ {after} fs.writeFileSync(\"n\", \"ran\"); }});"
        );
        let (t, o) = build(&setup, render, &[]);
        wrote(&t, &o, "ran");
        warned(&o, "v");
        assert!(!text(&o).contains("one page at a time"), "{}", text(&o));
    }
}

/// The same values under the same keys: one page at a time gives the keys 11ty's order.
#[test]
fn the_keys_of_an_object_are_in_11tys_order() {
    if !has_node() {
        return;
    }
    let setup = r#"const by = {};
  c.on("eleventy.after", () => fs.writeFileSync("n", Object.keys(by).join("|")));"#;
    let (t, o) = build(setup, "by[d.page.url] = 1;", &[]);
    wrote(&t, &o, URLS);
}

/// Instances of one class share a prototype, which is no part of what tells them apart.
#[test]
fn a_log_of_instances_is_in_11tys_order() {
    if !has_node() {
        return;
    }
    let setup = r#"class Note { constructor(u) { this.u = u; } toString() { return this.u; } }
  const log = []; c.on("eleventy.after", () => fs.writeFileSync("n", log.join("|")));"#;
    let (t, o) = build(setup, "log.push(new Note(d.page.url));", &[]);
    wrote(&t, &o, URLS);
}

/// The handler loads the state itself.
#[test]
fn a_log_the_handler_requires_is_in_11tys_order() {
    if !has_node() {
        return;
    }
    let setup =
        r#"c.on("eleventy.after", () => fs.writeFileSync("n", require("./log.js").join("|")));"#;
    let (t, o) = build(
        setup,
        r#"require("./log.js").push(d.page.url);"#,
        &[("log.js", "module.exports = [];\n")],
    );
    wrote(&t, &o, URLS);
}

/// A list beside or under what is the process's: a key with a pid, a package's object with a child.
#[test]
fn a_log_held_by_what_is_the_processs_still_counts() {
    if !has_node() {
        return;
    }
    let setup = r#"const by = {};
  c.on("eleventy.after", () => fs.writeFileSync("n", Object.values(by)[0].join("|")));"#;
    let render = "(by[process.pid] ??= []).push(d.page.url);";
    let (t, o) = build(setup, render, &[]);
    wrote(&t, &o, URLS);

    let setup = r#"const store = require("store").open(); c.addFilter("note", (u, at) => { store.start(); store.urls.push(at + u); return u; });
  c.on("eleventy.after", () => { store.child.kill(); fs.writeFileSync("n", store.urls.join("|")); });"#;
    let page = "---\nlayout: in.njk\n---\nx";
    let files = [
        (
            "node_modules/store/package.json",
            r#"{"name":"store","version":"1.0.0","main":"index.js"}"#,
        ),
        (
            "node_modules/store/index.js",
            r#"class Store { constructor() { this.urls = []; } start() { this.child ??= require("child_process").spawn("sleep", ["5"]); this.pid = this.child.pid; } }
exports.open = () => new Store();
"#,
        ),
        ("src/y.njk", page),
        ("src/z.njk", page),
        (
            "src/_includes/in.njk",
            "---\nlayout: out.njk\n---\n{{ page.url | note('in') }}{{ content | safe }}",
        ),
        (
            "src/_includes/out.njk",
            "{{ page.url | note('out') }}{{ content | safe }}",
        ),
    ];
    // The store starts a child, which ends in its own time: what follows that is no proof.
    let (_t, o) = build(setup, "", &files);
    warned(&o, "store");
}

/// Two layouts of a page write a log, which is refused where they write it at once. What a call only
/// writes when a child process, a timer or a file is done comes in an order of its own in each build:
/// the handler runs in all of them.
#[test]
fn a_log_that_waits_is_no_proof() {
    if !has_node() {
        return;
    }
    let page = "---\nlayout: in.njk\n---\nx";
    let files = [
        ("src/y.njk", page),
        ("src/z.njk", page),
        (
            "src/_includes/in.njk",
            "---\nlayout: out.njk\n---\n{{ page.url | note('in') }}{{ content | safe }}",
        ),
        (
            "src/_includes/out.njk",
            "{{ page.url | note('out') }}{{ content | safe }}",
        ),
    ];
    for (starts, waits) in [
        ("add();", false),
        (
            r#"jobs.push(new Promise((r) => require("child_process").execFile("true", () => { add(); r(); })));"#,
            true,
        ),
        (
            "add(); jobs.push(new Promise((r) => setTimeout(r, 1)));",
            true,
        ),
        ("add(); jobs.push(fs.promises.stat(\".\"));", true),
    ] {
        let setup = format!(
            "const log = [], jobs = []; c.addFilter(\"note\", (u, at) => {{ const add = () => log.push(at + u); {starts} return u; }});\n  c.on(\"eleventy.after\", async () => {{ await Promise.all(jobs); fs.writeFileSync(\"n\", String(log.length)); }});"
        );
        let (t, o) = build(&setup, "", &files);
        if waits {
            wrote(&t, &o, "4");
        } else {
            refused(&o, "log");
        }
    }
}
