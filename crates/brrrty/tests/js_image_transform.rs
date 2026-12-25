//! eleventy-img's transform keeps only caches, so the order check has nothing to learn from
//! running it again, and running it again encodes every image again (#751). It is left out only
//! where the worker can tell: the published package's own function, and nothing else in the
//! build touching what it reads or changes.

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

/// Stand-ins for what the package depends on: an "image" is a text like `80x60 jpeg`, and each
/// one encoded adds a line to `encoded.log`.
const PACKAGES: &[(&str, &str)] = &[
    (
        "sharp/lib/index.js",
        r#"const fs = require("fs");
function Sharp(input) {
  if (!(this instanceof Sharp)) return new Sharp(input);
  this.input = input;
  this.options = { input: {} };
}
Object.assign(Sharp.prototype, {
  async metadata() {
    const [, w, h, format] = /^(\d+)x(\d+) (\w+)/.exec(String(this.input));
    return { width: Number(w), height: Number(h), format };
  },
  clone() { return new Sharp(this.input); },
  keepIccProfile() { return this; },
  rotate() { return this; },
  resize() { return this; },
  toFormat() { return this; },
  async toFile(to) {
    fs.appendFileSync("encoded.log", `${to}\n`);
    fs.writeFileSync(to, this.input);
    return { size: this.input.length };
  },
});
module.exports = Sharp;
"#,
    ),
    (
        "posthtml/lib/index.js",
        r#"class PostHTML {
  constructor() { this.plugins = []; }
  use(p) { this.plugins.push(p); return this; }
  async process(html) {
    let tree = html.split(/(<img [^>]*>)/).map((part) => {
      const img = /^<img ([^>]*)>$/.exec(part);
      if (!img) return part;
      return { tag: "img", attrs: Object.fromEntries([...img[1].matchAll(/([\w:]+)="([^"]*)"/g)].map((m) => [m[1], m[2]])) };
    });
    tree.match = function (want, fn) { this.forEach((n, i) => { if (n.tag === want.tag) this[i] = fn(n); }); return this; };
    for (const p of this.plugins) tree = (await p(tree)) || tree;
    const print = (n) => typeof n === "string" ? n : `<${n.tag}${Object.entries(n.attrs || {}).map(([k, v]) => ` ${k}="${v}"`).join("")}>`;
    return { html: tree.map(print).join("") };
  }
}
module.exports = () => new PostHTML();
"#,
    ),
    (
        "p-queue/index.js",
        r#"exports.default = class {
  constructor({ concurrency }) { this.concurrency = concurrency; this.size = 0; this.pending = 0; this.waiting = []; }
  on() {}
  next() {
    Date.now(); // as version 6 does, though it has no use for it here
    if (this.pending >= this.concurrency || !this.waiting.length) return;
    this.pending++;
    this.waiting.shift()().finally(() => { this.pending--; this.next(); });
  }
  add(fn) { return new Promise((yes, no) => { this.waiting.push(() => fn().then(yes, no)); this.next(); }); }
};
"#,
    ),
    ("debug/index.js", "module.exports = () => () => {};\n"),
    (
        "entities/index.js",
        "exports.escapeAttribute = (s) => String(s);\n",
    ),
    // npm puts it inside the package when the site has another version of it.
    (
        "@11ty/eleventy-img/node_modules/image-size/index.js",
        "module.exports = () => ({});\n",
    ),
    ("brotli-size/index.js", "exports.sync = () => 0;\n"),
    (
        "@11ty/eleventy-fetch/index.js",
        "exports.Fetch = () => ({});\n",
    ),
    (
        "@11ty/eleventy-utils/index.js",
        r#"exports.createHashSync = (...parts) => { const h = require("crypto").createHash("sha256"); for (const p of parts) h.update(p); return h.digest("base64url"); };
exports.TemplatePath = { addLeadingDotSlash: (p) => `./${p}` };
"#,
    ),
];

fn write(root: &Path, rel: &str, body: impl AsRef<[u8]>) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, body).unwrap();
}

fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for e in fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let to = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy(&e.path(), &to);
        } else {
            fs::copy(e.path(), to).unwrap();
        }
    }
}

const PAGES: usize = 6;

/// Pages with one image each, and a layout that calls the filter `f` and the shortcode `s`.
/// `before` runs before the config function, `inside` in it.
fn site(before: &str, options: &str, inside: &str) -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    let root = t.path();
    let package = root.join("node_modules/@11ty/eleventy-img");
    copy(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/eleventy-img-6.0.4"),
        &package,
    );
    write(
        &package,
        "package.json",
        r#"{"name":"@11ty/eleventy-img","version":"6.0.4","main":"img.js"}"#,
    );
    for (file, body) in PACKAGES {
        let name = file.split("/lib/").next().unwrap();
        let name = name.strip_suffix("/index.js").unwrap_or(name);
        write(root, &format!("node_modules/{file}"), body);
        let main = file.strip_prefix(name).unwrap();
        write(
            root,
            &format!("node_modules/{name}/package.json"),
            format!(r#"{{"name":"{name}","main":".{main}"}}"#),
        );
    }
    write(root, "package.json", r#"{"type":"commonjs"}"#);
    write(
        root,
        "brrrty.config.rhai",
        "config.set_js_config(\"node\");\n",
    );
    write(
        root,
        "eleventy.config.js",
        format!(
            r#"const fs = require("fs");
const Image = require("@11ty/eleventy-img");
const attrs = {{ loading: "lazy", decoding: "async" }};
const options = {{ formats: ["jpeg"], widths: [40, 80], htmlOptions: {{ imgAttributes: attrs, pictureAttributes: {{}} }}, {options} }};
{before}
module.exports = function (c) {{
  c.addFilter("f", (v) => v);
  c.addShortcode("s", () => "");
  c.addPlugin(Image.eleventyImageTransformPlugin, options);
  {inside}
  return {{ dir: {{ input: "src" }} }};
}};
"#
        ),
    );
    write(
        root,
        "src/_includes/l.njk",
        "{{ page.url | f }}{% s %}|{{ content | safe }}",
    );
    for i in 0..PAGES {
        write(root, &format!("src/i{i}.jpeg"), format!("80x6{i} jpeg"));
        write(
            root,
            &format!("src/p{i}.njk"),
            format!("---\nlayout: l.njk\n---\n<img src=\"/i{i}.jpeg\" alt=\"{i}\">"),
        );
    }
    t
}

fn build(dir: &Path, walk: bool) -> (Output, String) {
    let mut c = Command::new(env!("CARGO_BIN_EXE_brrrty"));
    c.current_dir(dir)
        .arg("build")
        .env("BRRRTY_JS_TRACE", "1")
        .env_remove("BRRRTY_JS_EXPORTS")
        .env_remove("BRRRTY_NODE");
    if walk {
        c.env("BRRRTY_JS_EXPORTS", "walk");
    }
    let o = c.output().expect("run brrrty");
    let all = format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    (o, all)
}

/// How many image transforms the order check left out.
fn left_out(all: &str) -> usize {
    all.lines()
        .filter_map(|l| {
            l.strip_prefix("note: the order check leaves out ")?
                .strip_suffix(" passes of eleventy-img's own transform")?
                .parse()
                .ok()
        })
        .next_back()
        .unwrap_or(0)
}

fn encoded(dir: &Path) -> usize {
    fs::read_to_string(dir.join("encoded.log"))
        .unwrap_or_default()
        .lines()
        .count()
}

#[test]
fn the_image_transform_runs_once_a_page() {
    if !has_node() {
        return;
    }
    // Whether the worker freezes the data or walks it, it knows the package.
    for walk in [false, true] {
        let t = site("", "", "");
        let (o, all) = build(t.path(), walk);
        assert!(o.status.success(), "{all}");
        assert_eq!(left_out(&all), PAGES, "walk: {walk}\n{all}");
        // Two widths a page, and none of them encoded again.
        assert_eq!(encoded(t.path()), PAGES * 2, "walk: {walk}\n{all}");
        let html = fs::read_to_string(t.path().join("_site/p3/index.html")).unwrap();
        assert!(
            html.starts_with("/p3/|<img src=\"/img/")
                && html.contains(" alt=\"3\" loading=\"lazy\" decoding=\"async\" width=\"80\" height=\"63\" srcset=\"/img/"),
            "{html}"
        );
    }
}

/// Anything that could make the transform's result, or another function's, follow the order of
/// the pages: every pass is run again.
#[test]
fn a_transform_something_else_touches_is_run_again() {
    if !has_node() {
        return;
    }
    let cases: &[(&str, &str, &str, &str)] = &[
        (
            "an option that is a function",
            "",
            "filenameFormat: (id, src, width, format) => `${id}-${width}.${format}`",
            "",
        ),
        (
            "another posthtml plugin in the pass",
            "",
            "",
            "c.htmlTransformer.addPosthtmlPlugin(\"html\", () => (tree) => tree);",
        ),
        (
            "a shortcode that uses the package",
            "",
            "",
            "c.addAsyncShortcode(\"s\", async () => Object.keys(await Image(\"src/i0.jpeg\", { formats: [\"jpeg\"], widths: [40], outputDir: \"_site/x\" })).join());",
        ),
        (
            "a filter that reads the attributes the transform writes to",
            "",
            "",
            "c.addFilter(\"f\", () => { JSON.stringify(attrs); return \"\"; });",
        ),
        (
            "a filter that changes an option and puts it back in another call",
            "let n = 0;",
            "",
            "c.addFilter(\"f\", () => { if (n++ % 2) options.htmlOptions.pictureAttributes.a = 1; else delete options.htmlOptions.pictureAttributes.a; return \"\"; });",
        ),
        (
            "a method of the package replaced",
            "const own = Image.Image.prototype.getStat; Image.Image.prototype.getStat = function (...a) { return own.apply(this, a); };",
            "",
            "",
        ),
        (
            "a method of sharp replaced",
            "const sharp = require(\"sharp\"); const own = sharp.prototype.metadata; sharp.prototype.metadata = function () { return own.call(this); };",
            "",
            "",
        ),
        (
            "a method of the config's logger replaced",
            "",
            "",
            "c.logger.logWithOptions = () => {};",
        ),
        (
            "options the pages can read",
            "",
            "",
            "c.addGlobalData(\"imageOptions\", { attrs });",
        ),
        (
            "a file function replaced",
            "const own = fs.readFileSync; fs.readFileSync = (...a) => own(...a);",
            "",
            "",
        ),
        (
            "a built-in replaced",
            "const own = JSON.stringify; JSON.stringify = (...a) => own(...a);",
            "",
            "",
        ),
    ];
    std::thread::scope(|s| {
        for (what, before, options, inside) in cases {
            s.spawn(move || {
                let t = site(before, options, inside);
                let (_, all) = build(t.path(), false);
                assert!(all.contains("the replay check took"), "{what}\n{all}");
                assert_eq!(left_out(&all), 0, "{what}\n{all}");
                assert!(encoded(t.path()) > PAGES * 2, "{what}\n{all}");
            });
        }
    });
}

/// Watching the options changes nothing a page prints of them.
#[test]
fn options_the_pages_can_read_print_as_they_are() {
    if !has_node() {
        return;
    }
    for walk in [false, true] {
        let t = site(
            "",
            "",
            "c.addGlobalData(\"image\", { attrs: { ...attrs } }); c.addFilter(\"f\", () => JSON.stringify(options.formats));",
        );
        write(t.path(), "src/o.njk", "{{ image.attrs.loading }}");
        let (o, all) = build(t.path(), walk);
        assert!(o.status.success(), "{all}");
        assert_eq!(left_out(&all), PAGES + 1, "{all}");
        let html = fs::read_to_string(t.path().join("_site/o/index.html")).unwrap();
        assert_eq!(html, "lazy");
    }
}

/// A pass whose image the build writes, before or after it reads it, is run again. (The others
/// needn't be: a build that is run again finds the image its first run wrote.)
#[test]
fn an_image_the_build_writes_is_read_again() {
    if !has_node() {
        return;
    }
    for writes in [
        "c.addFilter(\"f\", (v) => { if (v === \"/p0/\") fs.writeFileSync(\"src/i0.jpeg\", \"80x60 jpeg\"); return v; });",
        "c.addTransform(\"t\", function (html) { if (this.page.url === \"/p0/\") fs.writeFileSync(\"src/i0.jpeg\", \"80x60 jpeg\"); return html; });",
    ] {
        let t = site("", "", writes);
        let (_, all) = build(t.path(), false);
        assert!(left_out(&all) < PAGES, "{writes}\n{all}");
    }
}

/// A package file that isn't a published one may keep state of its own.
#[test]
fn an_edited_package_is_run_again() {
    if !has_node() {
        return;
    }
    let t = site("", "", "");
    let file = t
        .path()
        .join("node_modules/@11ty/eleventy-img/src/generate-html.js");
    let edited = fs::read_to_string(&file).unwrap() + "\n// edited\n";
    fs::write(&file, edited).unwrap();
    let (o, all) = build(t.path(), false);
    assert!(o.status.success(), "{all}");
    assert_eq!(left_out(&all), 0, "{all}");
    assert!(encoded(t.path()) > PAGES * 2, "{all}");
}
