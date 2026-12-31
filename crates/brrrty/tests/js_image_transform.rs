//! eleventy-img's transform keeps only caches, so the order check has nothing to learn from
//! running it again, and running it again encodes every image again (#751). It is left out only
//! where the worker can tell: the published package's own function, and nothing else in the
//! build touching what it reads or changes.

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

#[path = "support/node_version.rs"]
mod node_version;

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
        .env("BRRRTY_JS_EXPORTS", "freeze")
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

/// Without the order check, which refuses what follows the pages' order.
fn build_unchecked(dir: &Path) {
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(dir)
        .args(["build", "--no-order-check"])
        .env_remove("BRRRTY_NODE")
        .output()
        .expect("run brrrty");
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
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

/// The pass's own lookups don't hide its images from a later function once it is left out (#1275).
#[test]
fn a_later_transform_finds_the_images_of_a_pass_left_out() {
    if !has_node() {
        return;
    }
    for (read, want) in [
        ("fs.statSync('_site' + m[1]).size", "10"),
        ("fs.existsSync('_site' + m[1])", "true"),
    ] {
        let t = site(
            "",
            "",
            &format!(
                "c.addTransform('z', function (s) {{ return s + 'z:' + [...s.matchAll(/src=\"([^\"]+)\"/g)].map((m) => {read}).join(); }});"
            ),
        );
        let (o, all) = build(t.path(), false);
        assert!(o.status.success(), "{read}\n{all}");
        assert_eq!(left_out(&all), PAGES, "{read}\n{all}");
        for i in 0..PAGES {
            let html = fs::read_to_string(t.path().join(format!("_site/p{i}/index.html"))).unwrap();
            assert!(html.ends_with(&format!("z:{want}")), "{read}\n{html}");
        }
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

const BY_NAME: &str = "filenameFormat: (id, src, width, format) => `${require(\"path\").parse(src).name}-${width}.${format}`";

fn warnings(all: &str) -> Vec<&str> {
    all.lines()
        .filter(|l| l.starts_with("warning: two different images"))
        .collect()
}

/// Two images with one file name, and a `filenameFormat` of name and width: both write one
/// output, and which stays follows the encoder, in 11ty too (brrrty#999).
#[test]
fn two_images_that_write_one_output_are_warned_about() {
    if !has_node() {
        return;
    }
    let shortcode = "c.addAsyncShortcode(\"s2\", async (src) => { await Image(src, { formats: [\"jpeg\"], widths: [40], filenameFormat: options.filenameFormat, outputDir: \"_site/img\" }); return \"\"; });";
    let pages = [
        (
            "the transform",
            "",
            "<img src=\"/one/photo.jpeg\" alt=\"\">",
            "<img src=\"/two/photo.jpeg\" alt=\"\">",
        ),
        (
            "a shortcode",
            shortcode,
            "{% s2 \"src/one/photo.jpeg\" %}",
            "{% s2 \"src/two/photo.jpeg\" %}",
        ),
    ];
    for (what, inside, a, b) in pages {
        for walk in [false, true] {
            let t = site("", BY_NAME, inside);
            write(t.path(), "src/one/photo.jpeg", "80x60 jpeg");
            write(t.path(), "src/two/photo.jpeg", "80x61 jpeg");
            write(t.path(), "src/a.njk", a);
            write(t.path(), "src/b.njk", b);
            let (o, all) = build(t.path(), walk);
            assert!(o.status.success(), "{what}: {all}");
            let found = warnings(&all);
            let line = found
                .iter()
                .find(|l| l.contains("_site/img/photo-40.jpeg"))
                .unwrap_or_else(|| panic!("{what}, walk: {walk}\n{all}"));
            assert!(
                line.contains("src/one/photo.jpeg") && line.contains("src/two/photo.jpeg"),
                "{what}: {line}"
            );
            // Once for each shared output.
            assert_eq!(
                found.iter().filter(|l| l.contains("photo-40.jpeg")).count(),
                1,
                "{what}: {all}"
            );
        }
    }
}

/// The same picture twice, under one name or one path: whichever stays, the output is the same.
#[test]
fn images_that_cannot_differ_are_not_warned_about() {
    if !has_node() {
        return;
    }
    let t = site("", BY_NAME, "");
    write(t.path(), "src/one/photo.jpeg", "80x60 jpeg");
    write(t.path(), "src/two/photo.jpeg", "80x60 jpeg");
    write(
        t.path(),
        "src/a.njk",
        "<img src=\"/one/photo.jpeg\" alt=\"\">",
    );
    write(
        t.path(),
        "src/b.njk",
        "<img src=\"/two/photo.jpeg\" alt=\"\">",
    );
    write(
        t.path(),
        "src/c.njk",
        "<img src=\"one/photo.jpeg\" alt=\"\">",
    );
    let (o, all) = build(t.path(), false);
    assert!(o.status.success(), "{all}");
    assert!(warnings(&all).is_empty(), "{all}");
}

/// eleventy-img 7 is an ES module, which Node compiles by another road: a stand-in with its
/// `src/image.js` shape.
#[test]
fn two_images_that_write_one_output_are_warned_about_from_an_es_module() {
    if !has_node() {
        return;
    }
    if node_version::older_than(
        22,
        15,
        "eleventy-img imported from an ES module is only seen by a module load hook",
    ) {
        return;
    }
    let t = tempfile::tempdir().unwrap();
    let root = t.path();
    let package = "node_modules/@11ty/eleventy-img";
    write(
        root,
        &format!("{package}/package.json"),
        r#"{"name":"@11ty/eleventy-img","version":"7.1.1","type":"module","main":"img.js"}"#,
    );
    write(
        root,
        &format!("{package}/img.js"),
        r#"import Image from "./src/image.js";
export default (src) => new Image(src, { outputDir: "_site/img" }).resize();
"#,
    );
    write(
        root,
        &format!("{package}/src/image.js"),
        r#"import fs from "node:fs";
export default class Image {
  constructor(src, options) { this.src = src; this.options = options; }
  get rawInput() { return this.src; }
  async resize(input) {
    // As version 7 does: called with nothing, it finds its input itself.
    input ||= await this.rawInput;
    const outputPath = `${this.options.outputDir}/photo-40.jpeg`;
    fs.mkdirSync(this.options.outputDir, { recursive: true });
    fs.copyFileSync(input, outputPath);
    return { jpeg: [{ outputPath }] };
  }
}
"#,
    );
    write(root, "package.json", r#"{"type":"module"}"#);
    write(
        root,
        "brrrty.config.rhai",
        "config.set_js_config(\"node\");\n",
    );
    write(
        root,
        "eleventy.config.js",
        r#"import Image from "@11ty/eleventy-img";
export default (c) => {
  c.addAsyncShortcode("s", async (src) => { await Image(src); return ""; });
};
"#,
    );
    write(root, "one/photo.jpeg", "one");
    write(root, "two/photo.jpeg", "two");
    write(root, "a.njk", "{% s \"one/photo.jpeg\" %}");
    write(root, "b.njk", "{% s \"two/photo.jpeg\" %}");
    for walk in [false, true] {
        let (o, all) = build(root, walk);
        assert!(o.status.success(), "{all}");
        let found = warnings(&all);
        assert_eq!(found.len(), 1, "walk: {walk}\n{all}");
        assert!(
            found[0].contains("one/photo.jpeg") && found[0].contains("two/photo.jpeg"),
            "{}",
            found[0]
        );
    }
}

/// Every page shows `/logo.jpeg` too, and a feed runs the transforms on each page's content.
fn site_with_repeats(options: &str, inside: &str) -> tempfile::TempDir {
    let t = site("", options, inside);
    let root = t.path();
    write(root, "src/logo.jpeg", "80x99 jpeg");
    for i in 0..PAGES {
        write(
            root,
            &format!("src/p{i}.njk"),
            format!(
                "---\ntags: post\nlayout: l.njk\n---\n<img src=\"/i{i}.jpeg\" alt=\"{i}\"><img src=\"/logo.jpeg\" alt=\"logo {i}\">"
            ),
        );
    }
    write(
        root,
        "src/z.njk",
        "---\npermalink: feed.xml\n---\n{% for p in collections.post %}{{ p.content | renderTransforms(p.data.page, \"https://example.com\") | safe }}\n{% endfor %}",
    );
    t
}

/// The package names what it made by its options, and writes the last image's `src` into those. So
/// it encodes a picture again each time it is shown, to the same file (#1268).
#[test]
fn a_picture_shown_again_is_not_encoded_again() {
    if !has_node() {
        return;
    }
    // With `imgAttributes` of the site's own, and with the package's.
    for (options, widths) in [("", 2), ("widths: [80], htmlOptions: undefined", 1)] {
        for walk in [false, true] {
            let t = site_with_repeats(options, "");
            let (o, all) = build(t.path(), walk);
            assert!(o.status.success(), "{all}");
            assert_eq!(
                encoded(t.path()),
                (PAGES + 1) * widths,
                "{options}, walk: {walk}\n{all}"
            );
            assert_eq!(left_out(&all), PAGES * 2, "{options}\n{all}");
            // Each still has what its own tag says.
            let feed = fs::read_to_string(t.path().join("_site/feed.xml")).unwrap();
            for i in 0..PAGES {
                let html =
                    fs::read_to_string(t.path().join(format!("_site/p{i}/index.html"))).unwrap();
                let img = &html[html.find("<img").unwrap()..];
                assert!(img.contains(&format!("alt=\"{i}\"")), "{html}");
                assert!(img.contains(&format!("alt=\"logo {i}\"")), "{html}");
                assert!(img.contains("height=\"99\""), "{html}");
                assert!(feed.contains(img.trim()), "{feed}\n{img}");
            }
        }
    }
}

/// What the package would make anew, it still does: another width, a source or a made file that
/// changed since, and any picture where the package or its options aren't as published.
#[test]
fn a_picture_that_may_differ_is_encoded_again() {
    if !has_node() {
        return;
    }
    let once = (PAGES + 1) * 2;
    let after_p0 = |code: &str| {
        format!(
            "c.addTransform(\"t\", function (html) {{ if (this.page.url === \"/p0/\") {{ {code} }} return html; }});"
        )
    };
    for (what, options, inside) in [
        (
            "a made file that changed",
            "",
            after_p0(
                "for (const f of fs.readdirSync(\"_site/img\")) fs.appendFileSync(`_site/img/${f}`, \" \");",
            ),
        ),
        (
            "an option that is a function",
            "filenameFormat: (id, src, width, format) => `${id}-${width}.${format}`",
            String::new(),
        ),
    ] {
        let t = site_with_repeats(options, &inside);
        let (_, all) = build(t.path(), false);
        // The feed's entries come one after another: the first changes what the others show.
        assert!(
            encoded(t.path()) > once,
            "{what}: {}\n{all}",
            encoded(t.path())
        );
    }
    // The replays encode too, so for a source it is the feed that tells: its entries after the first
    // show the new picture's height.
    let t = site_with_repeats(
        "",
        &after_p0("fs.writeFileSync(\"src/logo.jpeg\", \"80x98 jpeg\");"),
    );
    build_unchecked(t.path());
    let feed = fs::read_to_string(t.path().join("_site/feed.xml")).unwrap();
    assert!(feed.contains("height=\"98\""), "{feed}");
    // One page asks for a width of its own.
    let t = site_with_repeats("", "");
    write(
        t.path(),
        "src/w.njk",
        "<img src=\"/logo.jpeg\" alt=\"\" width=\"20\">",
    );
    let (o, all) = build(t.path(), false);
    assert!(o.status.success(), "{all}");
    assert_eq!(encoded(t.path()), once + 1, "{all}");
    let html = fs::read_to_string(t.path().join("_site/w/index.html")).unwrap();
    assert!(html.contains("width=\"20\""), "{html}");
}
