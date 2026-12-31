//! The order check runs the build's calls again, and a shortcode that makes images would encode
//! each of them once more in every replay (#1142). sharp's encoder keeps nothing: what it writes
//! follows its options and the source. So a replay is handed what the build's encoder said, where
//! the source and the file written are still as they were, and encodes again everywhere else.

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

/// Runs a `.node` file as JavaScript, with the file functions as Node made them: an addon's own
/// writes aren't seen by the worker.
const PRELOAD: &str = r#"const fs = { ...require("fs") };
process.dlopen = (module, file) => {
  new Function("module", "fs", fs.readFileSync(file, "utf8"))(module, fs);
};
"#;

/// Stands in for sharp's addon: "encodes" by copying, and adds a line to `encoded.log`.
const ADDON: &str = r#"module.exports = {
  concurrency: () => 1, simd: () => true, block: () => {},
  pipeline(given, done) {
    // Read as it is called, as the addon does.
    const options = { ...given };
    const bytes = options.input.buffer ?? fs.readFileSync(options.input.file);
    if (options.warns) options.debuglog("a warning");
    setTimeout(() => {
      // The first to ask fails.
      if (options.fails && !fs.existsSync(options.fails)) {
        fs.writeFileSync(options.fails, "");
        return done(new Error("failed"));
      }
      fs.appendFileSync("encoded.log", options.fileOut + "\n");
      const out = Buffer.concat([Buffer.from(String(options.width)), bytes]);
      fs.writeFileSync(options.fileOut, out);
      done(null, { format: "webp", width: options.width, size: out.length });
    }, 5);
  },
};
"#;

const SHARP: &str = r#"const addon = require("@img/sharp-test/sharp.node");
module.exports = (input, more) => ({
  toFile: (fileOut) => new Promise((yes, no) => addon.pipeline({
    input: ArrayBuffer.isView(input) ? { buffer: input } : { file: input },
    fileOut, width: 40, composite: [], withIccProfile: "", tileId: "https://example.com/iiif",
    debuglog: () => {}, queueListener: () => {}, ...more,
  }, (e, info) => (e ? no(e) : yes(info)))),
});
module.exports.simd = addon.simd;
"#;

fn write(root: &Path, rel: &str, body: impl AsRef<[u8]>) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, body).unwrap();
}

const PAGES: usize = 6;

/// Pages that each call the shortcode `image` with their number; `body` is its code.
fn site(body: &str) -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    let root = t.path();
    write(root, "preload.cjs", PRELOAD);
    write(root, "node_modules/@img/sharp-test/sharp.node", ADDON);
    write(root, "node_modules/sharp/index.js", SHARP);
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
const sharp = require("sharp");
let total = 0;
module.exports = function (c) {{
  c.addAsyncShortcode("image", async function (n) {{
    fs.mkdirSync("_site/img", {{ recursive: true }});
    const src = `src/i${{n}}.png`, out = `_site/img/${{n}}.webp`;
    {body}
  }});
  return {{ dir: {{ input: "src" }} }};
}};
"#
        ),
    );
    for i in 0..PAGES {
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        png.extend(vec![b'x'; 10 * (i + 1)]);
        write(root, &format!("src/i{i}.png"), png);
        write(root, &format!("src/p{i}.njk"), format!("{{% image {i} %}}"));
    }
    t
}

/// What the build said, and how many images it encoded, replays and all.
fn build(dir: &Path) -> (bool, String, usize) {
    build_with(dir, &[])
}

fn build_with(dir: &Path, args: &[&str]) -> (bool, String, usize) {
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(dir)
        .arg("build")
        .args(args)
        .env("BRRRTY_JS_TRACE", "1")
        .env("NODE_OPTIONS", "--require ./preload.cjs")
        .env_remove("BRRRTY_NODE")
        .output()
        .expect("run brrrty");
    let all = format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    let encoded = fs::read_to_string(dir.join("encoded.log")).unwrap_or_default();
    (o.status.success(), all, encoded.lines().count())
}

fn page(dir: &Path, i: usize) -> String {
    fs::read_to_string(dir.join(format!("_site/p{i}/index.html"))).unwrap()
}

#[test]
fn the_order_check_encodes_no_image_again() {
    if !has_node() {
        return;
    }
    // The last is what `clone()` makes of the bytes.
    for src in [
        "src",
        "fs.readFileSync(src)",
        "structuredClone(fs.readFileSync(src))",
    ] {
        let t = site(&format!(
            "const info = await sharp({src}).toFile(out); return `${{info.width}} ${{info.size}}`;"
        ));
        let (ok, all, encoded) = build(t.path());
        assert!(ok, "{all}");
        assert!(all.contains("the replay check took"), "{all}");
        assert_eq!(encoded, PAGES, "{src}: {all}");
        for i in 0..PAGES {
            let size = 2 + 8 + 10 * (i + 1);
            assert_eq!(page(t.path(), i), format!("40 {size}"));
            let made = fs::read(t.path().join(format!("_site/img/{i}.webp"))).unwrap();
            assert_eq!(made.len(), size);
        }
    }
}

/// The images aren't made again, but what the function does with them still is.
#[test]
fn a_function_that_adds_up_its_images_is_still_found() {
    if !has_node() {
        return;
    }
    let t = site("total += (await sharp(src).toFile(out)).size; return String(total);");
    let (_, all, _) = build(t.path());
    assert!(all.contains("the replay check found"), "{all}");
}

#[test]
fn an_image_that_may_come_out_another_way_is_encoded_again() {
    if !has_node() {
        return;
    }
    for (what, body) in [
        (
            "a source that can name other files",
            "await sharp(Buffer.from('<svg/>' + n)).toFile(out);",
        ),
        (
            "a second image laid over it",
            "await sharp(src, { composite: [{ input: { file: 'src/i0.png' } }] }).toFile(out);",
        ),
        (
            "a colour profile read from a file",
            "await sharp(src, { withIccProfile: 'a.icc' }).toFile(out);",
        ),
        (
            "a warning someone may listen to",
            "await sharp(src, { warns: true }).toFile(out);",
        ),
        (
            "a source the build wrote",
            "fs.copyFileSync(src, `_site/${n}.png`); await sharp(`_site/${n}.png`).toFile(out);",
        ),
        (
            "a file changed after it was encoded",
            "await sharp(src).toFile(out); fs.appendFileSync(out, 'more');",
        ),
        (
            "an option Brrrty can't read",
            "await sharp(src, { odd: new Map() }).toFile(out);",
        ),
        (
            "another way to encode for the whole process",
            "sharp.simd(n % 2 === 0); await sharp(src).toFile(out);",
        ),
    ] {
        let t = site(&format!("{body} return 'made';"));
        let (ok, all, encoded) = build(t.path());
        assert!(ok, "{what}: {all}");
        assert!(encoded > PAGES, "{what}: {encoded} encoded\n{all}");
        assert_eq!(page(t.path(), 1), "made");
    }
}

/// 11ty encodes a picture each time a site asks for it, over the file it wrote before. The build does
/// so once: with the same source, options and file, it would write the same bytes (#1433).
#[test]
fn a_picture_made_again_is_encoded_once() {
    if !has_node() {
        return;
    }
    for (what, body) in [
        (
            "one after another",
            "const all = [await one(), await one()];",
        ),
        (
            "at the same time",
            "const all = await Promise.all([one(), one(), one()]);",
        ),
    ] {
        let t = site(&format!(
            "const one = () => sharp('src/i0.png').toFile('_site/img/one.webp');
            {body}
            return all.map((i) => `${{i.width}} ${{i.size}}`).join();"
        ));
        let (ok, all, encoded) = build(t.path());
        assert!(ok, "{what}: {all}");
        assert_eq!(encoded, 1, "{what}: {all}");
        let times = if body.contains("Promise.all") { 3 } else { 2 };
        for i in 0..PAGES {
            assert_eq!(page(t.path(), i), vec!["40 20"; times].join(","), "{what}");
        }
    }
}

/// Built without the order check, whose replays may encode too.
#[test]
fn a_picture_that_may_differ_the_second_time_is_encoded_twice() {
    if !has_node() {
        return;
    }
    for (what, body) in [
        (
            "the file was changed",
            "await sharp(src).toFile(out); fs.appendFileSync(out, 'more'); await sharp(src).toFile(out);",
        ),
        (
            "the file is gone",
            "await sharp(src).toFile(out); fs.rmSync(out); await sharp(src).toFile(out);",
        ),
        (
            "another picture was written there",
            "await sharp(src).toFile(out); await sharp('src/i5.png', { width: 7 }).toFile(out); await sharp(src).toFile(out);",
        ),
        (
            "the source was changed",
            "const own = `_site/${n}.png`; fs.copyFileSync(src, own); await sharp(own).toFile(out);
            fs.appendFileSync(own, 'more'); await sharp(own).toFile(out);",
        ),
        (
            "sharp warned, and may again",
            "const w = () => sharp(src, { warns: true }).toFile(out); await Promise.all([w(), w()]);",
        ),
    ] {
        let t = site(&format!(
            "{body} return String(fs.readFileSync(out).length);"
        ));
        let (ok, all, encoded) = build_with(t.path(), &["--no-order-check"]);
        assert!(ok, "{what}: {all}");
        let times = if what.starts_with("another") { 3 } else { 2 };
        assert_eq!(encoded, times * PAGES, "{what}: {all}");
        let more = if what == "the source was changed" {
            4
        } else {
            0
        };
        for i in 0..PAGES {
            let size = 2 + 8 + 10 * (i + 1) + more;
            assert_eq!(page(t.path(), i), size.to_string(), "{what}");
        }
    }
}

/// One that waits for another's picture is made as it was asked for, where that one fails: sharp's
/// options are the caller's, who may have gone on to the next picture.
#[test]
fn a_picture_whose_twin_fails_is_encoded_as_it_was_asked_for() {
    if !has_node() {
        return;
    }
    let t = site(
        "const addon = require('@img/sharp-test/sharp.node');
        const ask = (o) => new Promise((yes) => addon.pipeline(o, (e, info) => yes(e ? 'failed' : info.width)));
        const o = { input: { file: src }, fileOut: out, width: 40, fails: `${n}.failed` };
        const first = ask({ ...o, input: { ...o.input } }), second = ask(o);
        o.width = 7;
        o.fileOut = '_site/img/other.webp';
        return `${await first} ${await second} ${fs.existsSync(o.fileOut)}`;",
    );
    let (ok, all, _) = build_with(t.path(), &["--no-order-check"]);
    assert!(ok, "{all}");
    for i in 0..PAGES {
        assert_eq!(page(t.path(), i), "failed 40 false", "{all}");
    }
}

/// One that waited for its twin would be written over another picture asked for since, to the same
/// file: the one asked for last is the one left there (#1565).
#[test]
fn a_picture_asked_for_last_is_written_after_those_that_wait() {
    if !has_node() {
        return;
    }
    for (what, last) in [
        ("another picture", "w(50)"),
        // No key is made for this one.
        (
            "one Brrrty can't read",
            "sharp(src, { width: 50, odd: new Map() }).toFile(out)",
        ),
    ] {
        let t = site(&format!(
            "const w = (width) => sharp(src, {{ width }}).toFile(out);
            await Promise.all([w(80), w(80), w(80), {last}]);
            return String(fs.readFileSync(out)).slice(0, 2);"
        ));
        let (ok, all, encoded) = build_with(t.path(), &["--no-order-check"]);
        assert!(ok, "{what}: {all}");
        assert_eq!(encoded, 4 * PAGES, "{what}: {all}");
        for i in 0..PAGES {
            assert_eq!(page(t.path(), i), "50", "{what}: {all}");
        }
    }
}

/// Which of the two is kept isn't known, so neither is taken as made.
#[test]
fn two_images_written_to_one_file_are_encoded_again() {
    if !has_node() {
        return;
    }
    let t = site("await sharp(src).toFile('_site/img/same.webp'); return 'made';");
    let (ok, all, encoded) = build(t.path());
    assert!(ok, "{all}");
    assert_eq!(encoded, 3 * PAGES, "{all}");
}

/// How many sources the build's own Node hashed.
fn hashed(all: &str) -> usize {
    all.lines()
        .filter_map(|l| l.strip_prefix("note: ")?.split_once(" sources of images"))
        .filter_map(|(n, _)| n.parse().ok())
        .next_back()
        .unwrap_or(0)
}

/// eleventy-img makes several files of one source, each from a copy of its bytes (#1268).
#[test]
fn a_source_is_hashed_once_for_all_its_images() {
    if !has_node() {
        return;
    }
    let t = site(
        "const bytes = fs.readFileSync(src);
        for (const f of ['a', 'b', 'c']) await sharp(structuredClone(bytes)).toFile(`_site/img/${n}${f}.webp`);
        return 'made';",
    );
    let (ok, all, encoded) = build(t.path());
    assert!(ok, "{all}");
    assert_eq!((encoded, hashed(&all)), (3 * PAGES, PAGES), "{all}");
}

/// Bytes that change between two images, or while one is encoded, are looked at again.
#[test]
fn a_source_changed_in_place_is_another_source() {
    if !has_node() {
        return;
    }
    // The second image is made from other bytes of the same length, in the same memory.
    let t = site(
        "const bytes = fs.readFileSync(src);
        const one = await sharp(bytes).toFile(`_site/img/${n}a.webp`);
        bytes[bytes.length - 1] = 0;
        const two = await sharp(bytes).toFile(`_site/img/${n}b.webp`);
        return 'made';",
    );
    let (ok, all, encoded) = build(t.path());
    assert!(ok, "{all}");
    assert_eq!((encoded, hashed(&all)), (2 * PAGES, 2 * PAGES), "{all}");
    // Changed while it is read: what was written isn't known to be of either.
    let t = site(
        "const bytes = fs.readFileSync(src);
        const made = sharp(bytes).toFile(out);
        bytes[bytes.length - 1] = 0;
        await made;
        return 'made';",
    );
    let (ok, all, encoded) = build(t.path());
    assert!(ok, "{all}");
    assert_eq!(encoded, 3 * PAGES, "{all}");
}
