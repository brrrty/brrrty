//! A site's transforms run in Nodes of their own, beside the pages' other calls, where the order
//! check found that they give the same there (#1211).

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::process::Command;

/// Whether what the site loads can be told, as the order check's record needs.
fn has_node() -> bool {
    let has = Command::new("node")
        .args([
            "-p",
            "typeof require('node:module').registerHooks === 'function'",
        ])
        .output()
        .is_ok_and(|o| o.stdout.starts_with(b"true"));
    if !has {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node 22.15");
        eprintln!("skipped: no Node with module hooks on PATH");
    }
    has
}

const PAGES: usize = 90;

const SKIPPED: &str = "only content changed since the order check last passed";
/// What a build says of the transforms it ran in other Nodes.
const APART: &str = "transforms ran in other Nodes";
const ONE_NODE: &str = "made again with the transforms in the build's own Node";

struct Site {
    dir: tempfile::TempDir,
}

fn write(dir: &Path, rel: &str, body: &str) {
    let p = dir.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, body).unwrap();
}

impl Site {
    /// Pages that show their number in a layout, with `config` as the config's body. Each Node that
    /// calls `ran(kind)` says so once.
    fn new(config: &str) -> Site {
        let dir = tempfile::tempdir().unwrap();
        let w = |rel: &str, body: &str| write(dir.path(), &format!("proj/{rel}"), body);
        w("package.json", r#"{"type":"module"}"#);
        w("brrrty.config.rhai", "config.set_js_config(\"node\");\n");
        w(
            "eleventy.config.js",
            &format!(
                "import fs from \"node:fs\";\nconst kept = new Map();\nconst said = new Set();\nconst ran = (kind) => {{\n  if (!said.has(kind)) console.log(`ran ${{kind}} in ${{process.pid}}.`);\n  said.add(kind);\n}};\nexport default function (eleventyConfig) {{\n{config}\n  return {{ dir: {{ input: \"src\" }} }};\n}}\n"
            ),
        );
        w(
            "src/_includes/l.njk",
            "<p>{{ n | mark }}</p>{{ content | safe }}",
        );
        let s = Site { dir };
        for n in 0..PAGES {
            s.page(n, "x");
        }
        s.settle();
        s
    }

    fn page(&self, n: usize, text: &str) {
        write(
            self.dir.path(),
            &format!("proj/src/p{n:02}.md"),
            &format!("---\nlayout: l.njk\nn: {n}\n---\n{text}{{{{ n | seen }}}}"),
        );
    }

    /// A file written just before a build starts may be one written while it ran.
    fn settle(&self) {
        std::thread::sleep(std::time::Duration::from_millis(40));
    }

    fn build(&self) -> String {
        let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
            .current_dir(self.dir.path().join("proj"))
            .arg("build")
            .env("XDG_CACHE_HOME", self.dir.path().join("cache"))
            .env("BRRRTY_JS_TRACE", "1")
            // However little time the transforms take.
            .env("BRRRTY_JS_APART_MS", "0")
            .env_remove("BRRRTY_NODE")
            .env_remove("NODE_ENV")
            .env_remove("NODE_OPTIONS")
            .output()
            .expect("run brrrty");
        let all = format!(
            "{}{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        );
        assert!(o.status.success(), "{all}");
        all
    }

    fn read(&self, rel: &str) -> String {
        fs::read_to_string(self.dir.path().join("proj").join(rel)).unwrap()
    }

    /// Builds the site, and checks that page `n` is `want(n)` but for its text.
    fn check(&self, want: impl Fn(usize) -> String) -> String {
        let all = self.build();
        for n in 0..PAGES {
            let page = self.read(&format!("_site/p{n:02}/index.html"));
            let page = page.replace("edited", "x").replace("EDITED", "X");
            assert_eq!(page.trim_end(), want(n), "page {n}\n{all}");
        }
        all
    }
}

/// The Nodes that said they ran `kind`.
fn nodes(all: &str, kind: &str) -> BTreeSet<String> {
    all.lines()
        .filter_map(|l| l.strip_prefix(&format!("ran {kind} in ")))
        .map(str::to_string)
        .collect()
}

const FILTERS: &str = r#"  eleventyConfig.addFilter("mark", (n) => { ran("filter"); return n; });
  eleventyConfig.addFilter("seen", (n) => { kept.set(`seen${n}`, true); return ""; });
"#;

/// Two of them, which cross as one request, and one alone.
#[test]
fn transforms_run_in_other_nodes_after_a_content_edit() {
    if !has_node() {
        return;
    }
    let up = r#"  eleventyConfig.addTransform("up", (content) => {
    ran("transform");
    if (!kept.has(content)) kept.set(content, content.toUpperCase());
    return kept.get(content);
  });
"#;
    let more = r#"  eleventyConfig.addTransform("more", function (content) {
    kept.set(content, true);
    return content + this.page.url;
  });
"#;
    for (config, two) in [
        (format!("{FILTERS}{up}{more}"), true),
        (format!("{FILTERS}{up}"), false),
    ] {
        let s = Site::new(&config);
        let want = |n: usize| {
            let url = if two {
                format!("\n/p{n:02}/")
            } else {
                String::new()
            };
            format!("<P>{n}</P><P>X</P>{url}")
        };
        let first = s.check(want);
        assert!(!first.contains(SKIPPED), "{first}");
        assert!(first.contains(APART), "{first}");
        s.page(3, "edited");
        s.page(PAGES, "added");
        s.settle();
        let edit = s.check(want);
        assert!(edit.contains(SKIPPED), "{edit}");
        assert!(edit.contains(APART), "{edit}");
        assert!(s.read("_site/p03/index.html").contains("EDITED"), "{edit}");
        assert!(
            s.read(&format!("_site/p{PAGES}/index.html"))
                .contains("ADDED"),
            "{edit}"
        );
        let own = nodes(&edit, "filter");
        assert_eq!(own.len(), 1, "{edit}");
        assert!(
            nodes(&edit, "transform").iter().any(|n| !own.contains(n)),
            "{edit}"
        );
    }
}

/// A transform that needs what the page's filters left finds none of it in another Node.
#[test]
fn a_transform_that_uses_what_the_pages_left_stays() {
    if !has_node() {
        return;
    }
    // On every page, which the first ones show; and on some that come later, which only the order
    // check finds.
    for from in [0, 70] {
        let s = Site::new(&format!(
            r#"{FILTERS}  eleventyConfig.addTransform("left", (content) => {{
    const n = Number(/<p>(\d+)</.exec(content)[1]);
    kept.set(content, true);
    return content.trim() + (n < {from} || kept.has(`seen${{n}}`) ? "" : "LOST");
  }});"#
        ));
        let want = |n: usize| format!("<p>{n}</p><p>x</p>");
        let first = s.check(want);
        assert_eq!(first.contains(ONE_NODE), from > 0, "{first}");
        s.page(3, "edited");
        s.settle();
        let edit = s.check(want);
        assert!(edit.contains(SKIPPED), "{edit}");
        assert!(!edit.contains(APART), "{edit}");
    }
}

/// Another function whose results follow the order of the calls has the pages rendered one at a time
/// at once, whatever the transforms do.
#[test]
fn only_a_transform_has_the_build_made_again_in_one_node() {
    if !has_node() {
        return;
    }
    let s = Site::new(
        r#"  let first = null;
  eleventyConfig.addFilter("mark", (n) => { first ??= n; return `${n}` + (first === n ? "!" : ""); });
  eleventyConfig.addFilter("seen", () => "");
  eleventyConfig.addTransform("keep", (content) => {
    kept.set(content, true);
    return content;
  });"#,
    );
    let all = s.build();
    assert!(all.contains("made again, one page at a time"), "{all}");
    assert!(all.contains(APART), "{all}");
    assert!(!all.contains(ONE_NODE), "{all}");
}

/// What the transforms collect is there for a handler that runs after the build.
#[test]
fn transforms_stay_where_a_handler_runs_after_them() {
    if !has_node() {
        return;
    }
    let s = Site::new(&format!(
        r#"{FILTERS}  eleventyConfig.addTransform("collect", (content) => {{
    kept.set(content, true);
    kept.set("count", (kept.get("count") ?? 0) + 1);
    return content;
  }});
  eleventyConfig.on("eleventy.after", () => fs.writeFileSync("count.txt", String(kept.get("count"))));"#
    ));
    for text in ["x", "edited"] {
        s.page(3, text);
        s.settle();
        let all = s.check(|n| format!("<p>{n}</p><p>x</p>"));
        assert!(!all.contains(APART), "{all}");
        assert_eq!(s.read("count.txt"), PAGES.to_string(), "{all}");
    }
}

/// Random numbers follow the order of the calls where they are seeded: a transform that draws one
/// does so in the build's own Node.
#[test]
fn a_transform_that_draws_a_random_number_does_so_in_the_builds_own_node() {
    if !has_node() {
        return;
    }
    let s = Site::new(&format!(
        r#"{FILTERS}  eleventyConfig.addTransform("draw", (content) => {{
    kept.set(content, true);
    if (!content.includes("<p>50<") || !fs.existsSync("src/_data/draw.json")) return content;
    ran("draw");
    return content.trim() + (Math.random() < 1 ? "" : "?");
  }});"#
    ));
    let want = |n: usize| format!("<p>{n}</p><p>x</p>");
    assert!(s.check(want).contains(APART));
    write(s.dir.path(), "proj/src/_data/draw.json", "{}");
    s.settle();
    let edit = s.check(want);
    assert!(edit.contains(SKIPPED), "{edit}");
    let own = nodes(&edit, "filter");
    assert!(nodes(&edit, "draw").is_superset(&own), "{edit}");
}

/// What a page's new text has a transform do, no check has seen: here it uses what the page's own
/// filter left, and would go on without it.
#[test]
fn a_page_with_new_text_has_its_transforms_in_the_builds_own_node() {
    if !has_node() {
        return;
    }
    let s = Site::new(&format!(
        r#"{FILTERS}  eleventyConfig.addTransform("some", (content) => {{
    kept.set(content, true);
    const n = Number(/<p>(\d+)</.exec(content)[1]);
    return content.includes("edited") && !kept.has(`seen${{n}}`) ? "LOST" : content;
  }});"#
    ));
    let want = |n: usize| format!("<p>{n}</p><p>x</p>");
    let first = s.check(want);
    assert!(first.contains(APART), "{first}");
    // Some come late enough that the other Nodes are there by then.
    for n in (0..PAGES).filter(|n| n % 3 > 0) {
        s.page(n, "edited");
    }
    s.settle();
    let edit = s.check(want);
    assert!(edit.contains(SKIPPED), "{edit}");
    assert!(edit.contains(APART), "{edit}");
}

/// Another Node changes no file: a transform that comes to write one runs in the build's own, also
/// one that would go on without the file.
#[test]
fn a_transform_that_writes_a_file_runs_in_the_builds_own_node() {
    if !has_node() {
        return;
    }
    let s = Site::new(&format!(
        r#"{FILTERS}  eleventyConfig.addTransform("save", (content) => {{
    kept.set(content, true);
    if (!content.includes("<p>50<") || !fs.existsSync("src/_data/save.json")) return content;
    try {{
      fs.appendFileSync("saved.txt", "saved");
      return content;
    }} catch {{
      return "NOT SAVED";
    }}
  }});"#
    ));
    let want = |n: usize| format!("<p>{n}</p><p>x</p>");
    let first = s.check(want);
    assert!(first.contains(APART), "{first}");
    write(s.dir.path(), "proj/src/_data/save.json", "{}");
    s.settle();
    let edit = s.check(want);
    assert!(edit.contains(SKIPPED), "{edit}");
    assert_eq!(s.read("saved.txt"), "saved", "{edit}");
}

/// A config that writes a file of its own each time it loads writes the same again: that changes
/// nothing, also in the folder where libraries keep their caches.
#[test]
fn a_config_that_writes_what_is_there_already_holds_nothing_back() {
    if !has_node() {
        return;
    }
    let s = Site::new(&format!(
        r#"  fs.mkdirSync(".cache", {{ recursive: true }});
  fs.writeFileSync(".cache/icon.svg", "<svg/>");
{FILTERS}  eleventyConfig.addTransform("keep", (content) => {{
    kept.set(content, true);
    return content;
  }});"#
    ));
    for text in ["x", "edited"] {
        s.page(3, text);
        s.settle();
        let all = s.check(|n| format!("<p>{n}</p><p>x</p>"));
        assert_eq!(all.contains(SKIPPED), text == "edited", "{all}");
        assert!(all.contains(APART), "{all}");
    }
}
