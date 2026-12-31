//! A shortcode or filter that reads a file the first time a key is asked for and keeps it in a `Map`
//! (#1644): it is called once for each key, and the order check leaves it out, but only where what it
//! keeps follows from the key and from a file the build doesn't change.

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

const SVG: &str = "<svg viewBox=\"0 0 1 1\"></svg>\n";

/// `pages` pages in a layout, whose body is `layout`.
fn site(kind: &str, config: &str, layout: &str, pages: usize) -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    let mut files = vec![
        ("eleventy.config.js".to_string(), config.to_string()),
        (
            "package.json".to_string(),
            format!("{{\"type\":\"{kind}\"}}"),
        ),
        (
            "brrrty.config.rhai".to_string(),
            "config.set_js_config(\"node\");\n".to_string(),
        ),
        ("site/_includes/icons/dot.svg".to_string(), SVG.to_string()),
        (
            "site/_includes/icons/bar.svg".to_string(),
            SVG.replace("1 1", "2 2"),
        ),
        ("site/_includes/base.njk".to_string(), layout.to_string()),
    ];
    for i in 1..=pages {
        let page = format!("---\nlayout: base.njk\nn: {i}\n---\nbody {i}\n");
        files.push((format!("site/p{i:02}.md"), page));
    }
    for (rel, body) in files {
        let p = t.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }
    t
}

/// A build that proves a function at its first call.
fn build(dir: &Path) -> String {
    let o = command(dir).output().expect("run brrrty");
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    out
}

fn command(dir: &Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_brrrty"));
    c.current_dir(dir)
        .args(["build"])
        .env("BRRRTY_JS_TRACE", "1")
        .env("BRRRTY_JS_PROOF_MS", "0")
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

fn page(dir: &Path, n: usize) -> String {
    fs::read_to_string(dir.join(format!("_site/p{n:02}/index.html"))).unwrap()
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

/// Whether a replay of the order check ran a call of function `#n`.
fn replays(out: &str, n: u32) -> bool {
    out.contains(&format!("call of function #{n}"))
}

const MARK: &str = r#"const { readFileSync } = require("node:fs");
const cache = new Map();
module.exports = function (c) {
  c.addShortcode("mark", function (name) {
    if (!cache.has(name)) cache.set(name, readFileSync(`site/_includes/icons/${name}.svg`, "utf8").trim());
    return cache.get(name).replace("<svg ", '<svg class="m" ');
  });
  return { dir: { input: "site" } };
};
"#;

const LAYOUT: &str = "<p>{% mark \"dot\" %}{% mark \"dot\" %}</p>{{ content | safe }}";

#[test]
fn a_shortcode_that_keeps_a_file_it_reads_is_called_once_and_not_replayed() {
    if !has_node() {
        return;
    }
    let t = site("commonjs", MARK, LAYOUT, 50);
    let out = build(t.path());
    let mark = "<svg class=\"m\" viewBox=\"0 0 1 1\"></svg>";
    for n in 1..=50 {
        let want = format!("<p>{mark}{mark}</p><p>body {n}</p>");
        assert_eq!(page(t.path(), n).trim(), want);
    }
    assert_eq!(calls_of(&out, 0), 1, "{out}");
    assert!(!replays(&out, 0), "{out}");
}

/// The two functions of a site that made this worth it: a helper of the file reads the first of two
/// files that is there, and another keeps a file's hash.
#[test]
fn helpers_that_keep_a_file_or_its_hash_are_called_once_for_each_key() {
    if !has_node() {
        return;
    }
    let config = r#"import { createHash } from "node:crypto";
import { readFileSync, existsSync } from "node:fs";
const OWN = "site/_includes/own";
const DIR = "site/_includes/icons";
const icons = new Map();
function icon(name, label = "") {
  if (!icons.has(name)) {
    const own = `${OWN}/${name}.svg`;
    const other = `${DIR}/${name}.svg`;
    const file = existsSync(own) ? own : existsSync(other) ? other : null;
    if (!file) throw new Error(`no icon "${name}"`);
    const svg = readFileSync(file, "utf8")
      .trim()
      .replace(/<title>.*?<\/title>/, "");
    icons.set(name, svg);
  }
  const extra = label ? `aria-label="${label}"` : `aria-hidden="true"`;
  return icons.get(name).replace("<svg ", `<svg ${extra} `);
}
const hashes = new Map();
function hashed(path) {
  if (!hashes.has(path)) {
    const file = `site${path}`;
    const digest = createHash("sha256").update(readFileSync(file)).digest("hex").slice(0, 10);
    hashes.set(path, digest);
  }
  return `${path}?v=${hashes.get(path)}`;
}
export default function (c) {
  c.addShortcode("icon", (name, label) => icon(name, label));
  c.addFilter("hashed", hashed);
  return { dir: { input: "site" } };
}
"#;
    let layout = "{% icon \"dot\" %}{% icon \"dot\", \"D\" %}{% icon \"bar\" %}{{ \"/_includes/icons/dot.svg\" | hashed }}";
    let t = site("module", config, layout, 50);
    let out = build(t.path());
    let got = page(t.path(), 9);
    assert!(
        got.starts_with(
            "<svg aria-hidden=\"true\" viewBox=\"0 0 1 1\"></svg><svg aria-label=\"D\" viewBox=\"0 0 1 1\"></svg><svg aria-hidden=\"true\" viewBox=\"0 0 2 2\"></svg>/_includes/icons/dot.svg?v="
        ),
        "{got}"
    );
    for n in 1..=50 {
        assert_eq!(page(t.path(), n), got);
    }
    assert_eq!(calls_of(&out, 0), 3, "{out}");
    assert_eq!(calls_of(&out, 1), 1, "{out}");
    assert!(!replays(&out, 0) && !replays(&out, 1), "{out}");
}

/// What it keeps doesn't follow from the key: each use is a call, which the check runs again.
#[test]
fn a_shortcode_that_keeps_more_than_the_key_says_is_still_replayed() {
    if !has_node() {
        return;
    }
    let config = |keep: &str| {
        MARK.replace("const cache", "let n = 0;\nconst cache")
            .replace("function (name)", "function (name, more)")
            .replace(".trim())", &format!(".trim(){keep})"))
    };
    for keep in [" + more", " + n++"] {
        let t = site("commonjs", &config(keep), LAYOUT, 12);
        let out = build(t.path());
        assert!(calls_of(&out, 0) >= 24, "{keep}\n{out}");
        assert!(replays(&out, 0), "{keep}\n{out}");
    }
}

/// `mark` beside a shortcode that writes `file`, the text of which has the page's number.
fn writes(file: &str) -> String {
    MARK.replace("{ readFileSync }", "{ readFileSync, mkdirSync, writeFileSync }").replace(
        "  return {",
        &format!(
            "  c.addShortcode(\"write\", (n) => {{ mkdirSync(\"site/_includes/icons\", {{ recursive: true }}); writeFileSync(\"site/_includes/icons/{file}.svg\", `<svg n=\"${{n}}\"></svg>`); return \"\"; }});\n  return {{"
        ),
    )
}

/// The first page, in 11ty's order, writes the file that all then read.
#[test]
fn a_shortcode_that_reads_a_file_the_build_writes_is_still_replayed() {
    if !has_node() {
        return;
    }
    let layout = "{% if n == 1 %}{% write n %}{% endif %}{% mark \"made\" %}";
    let t = site("commonjs", &writes("made"), layout, 12);
    // From the build before this one: a page that comes too early finds it.
    fs::write(t.path().join("site/_includes/icons/made.svg"), SVG).unwrap();
    let out = build(t.path());
    for n in 1..=12 {
        assert_eq!(
            page(t.path(), n),
            "<svg class=\"m\" n=\"1\"></svg>",
            "{out}"
        );
    }
    assert!(replays(&out, 0), "{out}");
}

/// The same where the file changes only once it was read and kept: another order of the pages would
/// have kept the other text.
#[test]
fn a_file_that_changes_after_it_was_kept_brings_11tys_order_back() {
    if !has_node() {
        return;
    }
    let layout = "{% mark \"made\" %}{% if n == 1 %}{% write n %}{% endif %}";
    let t = site("commonjs", &writes("made"), layout, 12);
    fs::write(t.path().join("site/_includes/icons/made.svg"), SVG).unwrap();
    let out = build(t.path());
    // (That build starts with the file as the first left it, as a second build of 11ty's does.)
    for n in 2..=12 {
        assert_eq!(page(t.path(), n), page(t.path(), 1), "{out}");
    }
    assert!(out.contains("one page at a time"), "{out}");
}

/// A file in the output folder is the build's to write.
#[test]
fn a_shortcode_that_reads_a_file_of_the_output_is_still_replayed() {
    if !has_node() {
        return;
    }
    let config = MARK.replace("site/_includes/icons/${name}.svg", "_site/${name}.svg");
    let t = site("commonjs", &config, LAYOUT, 12);
    fs::create_dir(t.path().join("_site")).unwrap();
    fs::write(t.path().join("_site/dot.svg"), SVG).unwrap();
    let out = build(t.path());
    assert!(replays(&out, 0), "{out}");
}

/// A key whose file isn't there throws in every call, and keeps nothing.
#[test]
fn a_call_that_throws_keeps_nothing() {
    if !has_node() {
        return;
    }
    let t = site("commonjs", MARK, "{% mark \"none\" %}", 3);
    let o = command(t.path()).output().expect("run brrrty");
    let out = text(&o);
    assert!(!o.status.success(), "{out}");
    assert!(out.contains("ENOENT"), "{out}");
}
