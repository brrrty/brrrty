//! The order check runs a site's transforms again while the build's own still run (#1211). It may
//! reach a page before the build does, so it must leave everything the build reads as it is.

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

/// Enough that the transforms of most are run ahead.
const PAGES: usize = 90;

const AHEAD: &str = "transforms while the build's own run";
const AFRESH: &str = "the order check starts afresh";

/// Pages that show their number `n` in a layout, with `config` as the config's body.
fn site(config: &str) -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    let write = |rel: &str, body: &str| {
        let p = t.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    };
    write("package.json", r#"{"type":"module"}"#);
    write("brrrty.config.rhai", "config.set_js_config(\"node\");\n");
    write(
        "eleventy.config.js",
        &format!(
            "import fs from \"node:fs\";\nconst kept = new Map();\nexport default function (eleventyConfig) {{\n{config}\n  return {{ dir: {{ input: \"src\" }} }};\n}}\n"
        ),
    );
    write(
        "src/_includes/l.njk",
        "{% mark %}<p>{{ n }}</p>{{ content | safe }}",
    );
    for n in 0..PAGES {
        write(
            &format!("src/p{n:02}.njk"),
            &format!("---\nlayout: l.njk\nn: {n}\n---\nx"),
        );
    }
    t
}

fn build(dir: &Path) -> Output {
    brrrty(dir, "build")
}

fn brrrty(dir: &Path, command: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(dir)
        .args([command])
        .env_remove("BRRRTY_NODE")
        .env("BRRRTY_JS_TRACE", "1")
        .output()
        .expect("run brrrty")
}

fn text(o: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

/// Builds the site, and checks that each page is `want` of its number.
fn check(t: &tempfile::TempDir, want: impl Fn(usize) -> String) -> String {
    let o = build(t.path());
    let all = text(&o);
    assert!(o.status.success(), "{all}");
    for n in 0..PAGES {
        let page = fs::read_to_string(t.path().join(format!("_site/p{n:02}/index.html"))).unwrap();
        assert_eq!(page, want(n), "page {n}\n{all}");
    }
    all
}

/// The transform keeps state, so it has to be run again; its results don't follow the order.
#[test]
fn transforms_are_checked_while_the_builds_own_run() {
    if !has_node() {
        return;
    }
    let t = site(
        r#"  eleventyConfig.addShortcode("mark", () => "");
  eleventyConfig.addTransform("up", (content) => {
    if (!kept.has(content)) kept.set(content, content.toUpperCase());
    return kept.get(content);
  });"#,
    );
    let all = check(&t, |n| format!("<P>{n}</P>X"));
    assert!(all.contains(AHEAD), "{all}");
    assert!(!all.contains(AFRESH), "{all}");
}

/// A template that gives `undefined` writes no page, and has no transforms to run.
#[test]
fn a_page_that_writes_nothing_does_not_hold_the_transforms_back() {
    if !has_node() {
        return;
    }
    let t = site(
        r#"  eleventyConfig.addShortcode("mark", () => "");
  eleventyConfig.addTransform("keep", (content) => {
    kept.set(content, true);
    return content + "!";
  });"#,
    );
    fs::write(
        t.path().join("src/zz.11ty.js"),
        "export function render() {}\n",
    )
    .unwrap();
    let all = check(&t, |n| format!("<p>{n}</p>x!"));
    assert!(!t.path().join("_site/zz/index.html").exists(), "{all}");
    assert!(all.contains(AHEAD), "{all}");
}

/// A shortcode of the layout that writes files, as one that makes icons does, holds nothing back:
/// written again they'd be the same.
#[test]
fn a_layout_that_writes_files_does_not_hold_the_transforms_back() {
    if !has_node() {
        return;
    }
    let t = site(
        r#"  eleventyConfig.addAsyncShortcode("mark", async () => {
    if (!kept.has("icon")) {
      await fs.promises.mkdir("_site", { recursive: true });
      await fs.promises.copyFile("package.json", "_site/icon.json");
      await fs.promises.writeFile("_site/icon.txt", "icon");
      kept.set("icon", true);
    }
    return "";
  });
  eleventyConfig.addTransform("up", (content) => {
    kept.set(content, true);
    return content + fs.readFileSync("_site/icon.txt", "utf8") + fs.readFileSync("_site/icon.json", "utf8").length;
  });"#,
    );
    let all = check(&t, |n| format!("<p>{n}</p>xicon17"));
    assert!(all.contains(AHEAD), "{all}");
    assert!(!all.contains(AFRESH), "{all}");
}

/// A transform that makes a file unless it is there: the check must not make it before the build.
#[test]
fn a_file_a_transform_makes_is_never_made_by_the_check_first() {
    if !has_node() {
        return;
    }
    let ways = [
        "fs.writeFileSync(f, \"x\")",
        "fs.closeSync(fs.openSync(f, \"w\"))",
        "fs.copyFileSync(\"package.json\", f)",
        "(fs.writeFileSync(`t${n}`, \"x\"), fs.renameSync(`t${n}`, f))",
        "fs.createWriteStream(f).end(\"x\")",
        "await fs.promises.writeFile(f, \"x\")",
        "execFileSync(process.execPath, [\"-e\", `fs.writeFileSync('${f}', 'x')`])",
    ];
    std::thread::scope(|s| {
        for way in ways {
            s.spawn(move || {
                // Only the last few, so the build finds nothing amiss in the first.
                let t = site(&format!(
                    r#"  eleventyConfig.addShortcode("mark", () => "");
  eleventyConfig.addTransform("make", async (content) => {{
    const {{ execFileSync }} = await import("node:child_process");
    const n = Number(content.match(/\d+/)[0]);
    const f = `made${{n}}`;
    if (n < 84) return content;
    if (fs.existsSync(f)) return content + "found";
    try {{ {way}; }} catch (e) {{ return content + e.message; }}
    return content + "made";
  }});"#
                ));
                let all = check(&t, |n| {
                    format!("<p>{n}</p>x{}", if n < 84 { "" } else { "made" })
                });
                assert!(all.contains(AHEAD), "{way}\n{all}");
                assert!(all.contains(AFRESH), "{way}\n{all}");
            });
        }
    });
}

/// Where the replays could tell nothing ahead, the check goes as it does for any other site: none is
/// begun that is then thrown away.
#[test]
fn a_site_that_shows_it_cannot_be_checked_ahead_is_not() {
    if !has_node() {
        return;
    }
    let sites = [
        // Every transform writes.
        r#"  eleventyConfig.addTransform("log", (content) => {
    fs.appendFileSync("log.txt", content);
    return content;
  });"#,
        // A program that may write runs beside.
        r#"  eleventyConfig.addTransform("keep", (content) => {
    kept.set(content, true);
    return content;
  });
  const { spawn } = await import("node:child_process");
  spawn(process.execPath, ["-e", "setTimeout(() => {}, 100)"], { stdio: "ignore" }).unref();"#,
    ];
    for config in sites {
        let t = site(&format!(
            "  eleventyConfig.addShortcode(\"mark\", () => \"\");\n{config}"
        ));
        let file = t.path().join("eleventy.config.js");
        let text = fs::read_to_string(&file).unwrap();
        fs::write(
            &file,
            text.replace("default function", "default async function"),
        )
        .unwrap();
        let all = check(&t, |n| format!("<p>{n}</p>x"));
        assert!(!all.contains(AHEAD), "{all}");
        assert!(!all.contains(AFRESH), "{all}");
    }
}

/// Where a transform is one the check leaves out, none can be told ahead: then no page's transforms
/// wait for the last layout, which may take long to make its images (#1433).
#[test]
fn transforms_that_cannot_be_told_ahead_do_not_wait_for_the_last_layout() {
    if !has_node() {
        return;
    }
    let t = site(
        r#"  eleventyConfig.addAsyncShortcode("mark", async function () {
    if (this.page.fileSlug !== "p89") return "";
    await new Promise((done) => setTimeout(done, 3000));
    process.stderr.write("the last layout is over\n");
    return "";
  });
  eleventyConfig.addTransform("same", (content) => content);
  eleventyConfig.addTransform("told", (content) => {
    process.stderr.write("a transform ran\n");
    kept.set(content, true);
    return content;
  });"#,
    );
    let all = check(&t, |n| format!("<p>{n}</p>x"));
    let (before, _) = all.split_once("the last layout is over").expect(&all);
    let ran = before.matches("a transform ran").count();
    assert!(ran > 60, "{ran} ran before\n{all}");
}

/// The clock's values of the build's calls aren't known yet when they are run ahead.
#[test]
fn a_transform_that_reads_the_clock_is_checked_afresh() {
    if !has_node() {
        return;
    }
    let t = site(
        r#"  eleventyConfig.addShortcode("mark", () => "");
  eleventyConfig.addTransform("late", (content) => {
    kept.set(content, true);
    if (content.includes(">87<")) kept.set("at", Date.now() + Math.random());
    return content;
  });"#,
    );
    let all = check(&t, |n| format!("<p>{n}</p>x"));
    assert!(all.contains(AHEAD), "{all}");
    assert!(all.contains(AFRESH), "{all}");
}

/// Results that follow the order of the calls are still found, and come out in 11ty's order.
#[test]
fn transforms_that_follow_the_order_are_found_ahead() {
    if !has_node() {
        return;
    }
    let t = site(
        r#"  eleventyConfig.addShortcode("mark", () => "");
  eleventyConfig.addTransform("count", (content) => {
    if (!/>8[5-9]</.test(content)) return content;
    kept.set(content, true);
    return content + kept.size;
  });"#,
    );
    let all = check(&t, |n| {
        let count = if n < 85 {
            String::new()
        } else {
            (n - 84).to_string()
        };
        format!("<p>{n}</p>x{count}")
    });
    assert!(all.contains(AHEAD), "{all}");
    assert!(all.contains("made again, one page at a time"), "{all}");
}

/// `brrrty doctor` times each function in a call of its own. It calls a transform once a page, as
/// the build does, and finds nothing the build doesn't: the pages would show a second call.
#[test]
fn doctor_calls_each_transform_as_often_as_the_build() {
    if !has_node() {
        return;
    }
    let t = site(&format!(
        r#"  eleventyConfig.addShortcode("mark", () => "");
  let n = 0;
  eleventyConfig.addTransform("count", (content) => content + (++n > {PAGES} ? "TWICE" : ""));
  eleventyConfig.addTransform("keep", (content) => {{
    kept.set(content, true);
    return content;
  }});"#
    ));
    let o = brrrty(t.path(), "doctor");
    let doctor = text(&o);
    let built = check(&t, |n| format!("<p>{n}</p>x"));
    // An older Node runs them as the pages render: slower, and the counts below hold all the same.
    if !node_version::older_than(22, 15, "transforms aren't run ahead there") {
        assert!(built.contains(AHEAD), "{built}");
    }
    for all in [&built, &doctor] {
        assert!(!all.contains("one page at a time"), "{all}");
        assert!(!all.contains("TWICE"), "{all}");
    }
    assert!(o.status.success(), "{doctor}");
    for name in ["count", "keep"] {
        let calls = format!("transform {name}: {PAGES} calls");
        assert!(doctor.contains(&calls), "{calls}\n{doctor}");
    }
}

/// The most memory `brrrty build` with `args` had, in MB, on 400 pages of 200 KB that the config's
/// last transform `t` makes short: 80 MB of text in all.
#[cfg(target_os = "linux")]
fn peak(t: &str, args: &[&str]) -> (u64, String) {
    let command = [&["build"], args].concat();
    peak_of(
        &command,
        r#"eleventyConfig.addShortcode("mark", () => "");"#,
        t,
        400,
    )
}

/// [`peak`] of `brrrty` with `command`. `config` adds the shortcode `mark`, and the transforms
/// before the last. It is of `pages` pages.
#[cfg(target_os = "linux")]
fn peak_of(command: &[&str], config: &str, t: &str, pages: usize) -> (u64, String) {
    let t = site(&format!(
        "  {config}\n  eleventyConfig.addTransform(\"short\", {t});"
    ));
    for n in 0..pages {
        let page = format!("---\nlayout: l.njk\nn: {n}\n---\nx");
        fs::write(t.path().join(format!("src/p{n:02}.njk")), page).unwrap();
    }
    let long = "<p>a line the last transform takes out</p>\n".repeat(200 * 1024 / 43);
    let layout = format!("{{% mark %}}<p>{{{{ n }}}}</p>{long}");
    fs::write(t.path().join("src/_includes/l.njk"), layout).unwrap();
    let log = fs::File::create(t.path().join("log")).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .args(command)
        .env_remove("BRRRTY_NODE")
        .env("BRRRTY_JS_TRACE", "1")
        .stdout(log.try_clone().unwrap())
        .stderr(log)
        .spawn()
        .expect("run brrrty");
    let mut most = 0;
    let status = loop {
        let now = fs::read_to_string(format!("/proc/{}/status", child.id())).unwrap_or_default();
        let kb = now.lines().find_map(|l| l.strip_prefix("VmHWM:"));
        let kb = kb.and_then(|l| l.trim().trim_end_matches(" kB").parse::<u64>().ok());
        most = most.max(kb.unwrap_or(0) / 1024);
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    };
    let all = fs::read_to_string(t.path().join("log")).unwrap();
    assert!(status.success(), "{all}");
    for n in (0..pages).filter(|_| command[0] == "build") {
        let page = fs::read_to_string(t.path().join(format!("_site/p{n:02}/index.html"))).unwrap();
        assert_eq!(page, format!("<p>{n}</p>"), "page {n}\n{all}");
    }
    (most, all)
}

/// Where the transforms aren't run ahead, no page waits for the others' layouts with its text (#1329).
#[cfg(target_os = "linux")]
#[test]
fn pages_the_check_leaves_out_are_not_all_in_memory_at_once() {
    if !has_node() {
        return;
    }
    let short = "(content) => content.slice(0, content.indexOf(\"</p>\") + 4)";
    let (without, _) = peak(short, &["--no-order-check"]);
    let (with, all) = peak(short, &[]);
    assert!(!all.contains(AHEAD), "{all}");
    assert!(
        with < without + 40,
        "{with} MB, {without} MB without the check\n{all}"
    );
}

/// Where they are, the replays aren't sent all the pages' texts at once, a copy for each (#1329).
#[cfg(target_os = "linux")]
#[test]
fn the_replays_are_not_sent_every_page_at_once() {
    if !has_node() {
        return;
    }
    let short = "(content) => {
    const short = content.slice(0, content.indexOf(\"</p>\") + 4);
    kept.set(short, true);
    return short;
  }";
    let (without, _) = peak(short, &["--no-order-check"]);
    let (with, all) = peak(short, &[]);
    assert!(all.contains(AHEAD), "{all}");
    assert!(!all.contains(AFRESH), "{all}");
    println!("{with} MB, {without} MB without the check");
    assert!(
        with < without + 240,
        "{with} MB, {without} MB without the check\n{all}"
    );
}

/// `brrrty doctor` calls each transform by itself, to time it. Where they give a page's text back as
/// it was, the order check keeps it once, not once for each call and each reply (#1329). `mark` is
/// what each page shows of the calls before its own. Gives the trace.
#[cfg(target_os = "linux")]
fn kept_once(mark: &str) -> String {
    let short = "(content) => content.slice(0, content.indexOf(\"</p>\") + 4)";
    let config = format!(
        r#"let made = 0;
  eleventyConfig.addShortcode("mark", () => {{
    kept.set("mark" + made++, true);
    return {mark};
  }});
  for (const name of ["a", "b", "c", "d"]) {{
    eleventyConfig.addTransform(name, (content) => {{
      kept.set(name, content.length);
      return content;
    }});
  }}"#
    );
    let (without, _) = peak(short, &["--no-order-check"]);
    let (with, all) = peak_of(&["doctor"], &config, short, 150);
    println!("{with} MB, {without} MB without the check");
    assert!(
        with < without + 120,
        "{with} MB, {without} MB without the check\n{all}"
    );
    all
}

#[cfg(target_os = "linux")]
#[test]
fn a_text_that_transforms_give_back_is_kept_once() {
    if !has_node() {
        return;
    }
    let all = kept_once("\"\"");
    assert!(!all.contains("the build is made again"), "{all}");
}

/// The same where a page shows the order: the build is made again one page at a time, with a log of
/// its own, while nothing holds the first one's.
#[cfg(target_os = "linux")]
#[test]
fn a_build_made_again_keeps_a_text_once() {
    if !has_node() {
        return;
    }
    let all = kept_once("`<!-- ${made} -->`");
    assert!(all.contains("the build is made again"), "{all}");
}
