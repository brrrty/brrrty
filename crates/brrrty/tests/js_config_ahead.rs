//! The order check's Nodes load the config while the build's own does, not after it (#1322). What
//! they get is used only when nothing about the load could be otherwise the second time, and
//! meanwhile they must leave alone everything the build's own load meets.

#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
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

const AHEAD: &str = "the order check loaded the config beside the build";
const AGAIN: &str = "the order check loads the config again";

/// Two pages that show what the filter `show` gives, with `top` at the top of the config's file and
/// `config` in its function.
fn site(top: &str, config: &str) -> tempfile::TempDir {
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
            "import fs from \"node:fs\";\nimport net from \"node:net\";\nconst kept = new Map();\n{top}\nexport default async function (eleventyConfig) {{\n{config}\n  return {{ dir: {{ input: \"src\" }} }};\n}}\n"
        ),
    );
    write("src/a.njk", "{{ 'a' | show }}");
    write("src/b.njk", "{{ 'b' | show }}");
    t
}

/// Whether the site builds, and what the build said.
fn build(dir: &Path) -> (bool, String) {
    // The worker takes `BRRRTY_ROLE` from the site's code: some of the sites here tell by its copy
    // which of the build's Nodes they run in.
    let node = dir.join("node.sh");
    fs::write(
        &node,
        "#!/bin/sh\nTEST_ROLE=\"$BRRRTY_ROLE\" exec node \"$@\"\n",
    )
    .unwrap();
    fs::set_permissions(&node, fs::Permissions::from_mode(0o755)).unwrap();
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(dir)
        .args(["build", "--order-check"])
        .env("BRRRTY_NODE", &node)
        .env("BRRRTY_JS_TRACE", "1")
        .output()
        .expect("run brrrty");
    let all = format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    (o.status.success(), all)
}

/// Builds the site, checks what its pages show, and gives what the build said.
fn check(dir: &Path, a: &str, b: &str) -> String {
    let (ok, all) = build(dir);
    assert!(ok, "{all}");
    for (page, want) in [("a", a), ("b", b)] {
        let got = fs::read_to_string(dir.join(format!("_site/{page}/index.html"))).unwrap();
        assert_eq!(got, want, "page {page}\n{all}");
    }
    all
}

/// The filter keeps state, so it has to be run again.
const SHOW: &str = r#"  eleventyConfig.addFilter("show", (v) => {
    if (!kept.has(v)) kept.set(v, v + word);
    return kept.get(v);
  });"#;

#[test]
fn the_config_is_loaded_beside_the_build() {
    if !has_node() {
        return;
    }
    let t = site("const word = '!';", SHOW);
    let all = check(t.path(), "a!", "b!");
    assert_eq!(all.matches(AHEAD).count(), 2, "{all}");
    assert!(!all.contains(AGAIN), "{all}");
}

/// Each replay is handed the time the build's load read, so that a value made from it is the same.
#[test]
fn a_config_that_reads_the_clock_is_loaded_again() {
    if !has_node() {
        return;
    }
    for read in [
        "Date.now()",
        "Math.random()",
        "Math.floor(performance.now() * 1e6)",
    ] {
        let t = site(
            &format!("const word = '!';\nconst at = {read};"),
            r#"  eleventyConfig.addFilter("show", (v) => {
    kept.set(v, at);
    fs.appendFileSync("seen.txt", `${at}\n`);
    return v + word;
  });"#,
        );
        let all = check(t.path(), "a!", "b!");
        assert!(all.contains(AGAIN), "{read}\n{all}");
        let seen = fs::read_to_string(t.path().join("seen.txt")).unwrap();
        let first = seen.lines().next().unwrap();
        assert!(seen.lines().all(|l| l == first), "{read}: {seen}\n{all}");
    }
}

/// A file the load makes is there for the build's own load to make, not a replay's.
#[test]
fn a_config_that_makes_a_file_is_loaded_again() {
    if !has_node() {
        return;
    }
    for make in [
        "fs.writeFileSync('made', 'x');",
        "await fs.promises.writeFile('made', 'x');",
        "fs.closeSync(fs.openSync('made', 'w'));",
    ] {
        // Only the first to load finds nothing there.
        let t = site(
            &format!(
                "const first = !fs.existsSync('made');\nif (first) {{ {make} }}\nconst word = first ? ' first' : ' late';"
            ),
            SHOW,
        );
        let all = check(t.path(), "a first", "b first");
        assert!(all.contains(AGAIN), "{make}\n{all}");
    }
    let t = site(
        "if (!fs.existsSync('made')) fs.mkdirSync('made');\nconst word = '!';",
        SHOW,
    );
    let all = check(t.path(), "a!", "b!");
    assert!(all.contains(AGAIN), "{all}");
}

/// The replays come to the config's code only after the build's load changed something, and have
/// nothing left to change themselves.
#[test]
fn a_change_the_replays_come_too_late_for_is_noticed() {
    if !has_node() {
        return;
    }
    for change in [
        "fs.mkdirSync('made')",
        "await fs.promises.mkdir('made')",
        "fs.mkdtempSync('made-')",
        "fs.chmodSync('package.json', 0o600)",
        "fs.utimesSync('package.json', 1, 1)",
        "fs.unlinkSync('extra.txt')",
    ] {
        let t = site(
            &format!(
                "if (process.env.TEST_ROLE === 'replay') await new Promise((ok) => setTimeout(ok, 300));\nelse {change};\nconst word = '!';"
            ),
            SHOW,
        );
        fs::write(t.path().join("extra.txt"), "x").unwrap();
        let all = check(t.path(), "a!", "b!");
        assert!(
            all.contains(AGAIN) && !all.contains(AHEAD),
            "{change}\n{all}"
        );
    }
}

/// A port can be taken once: a replay that took it would fail the build's own load.
#[test]
fn a_config_that_uses_the_network_is_loaded_again() {
    if !has_node() {
        return;
    }
    let port = {
        let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        free.local_addr().unwrap().port()
    };
    let t = site(
        "const word = '!';",
        &format!(
            r#"  const server = net.createServer((s) => s.end("hi"));
  await new Promise((ok, no) => server.once("error", process.env.TEST_ROLE === "replay" ? ok : no).listen({port}, "127.0.0.1", ok));
  await new Promise((ok) => setTimeout(ok, 200));
  await new Promise((ok) => server.close(ok));
{SHOW}"#
        ),
    );
    let all = check(t.path(), "a!", "b!");
    assert!(all.contains(AGAIN), "{all}");
}

/// Nothing says what a program does, or what it needs for itself.
#[test]
fn a_config_that_runs_a_program_is_loaded_again() {
    if !has_node() {
        return;
    }
    let t = site(
        "import { execFileSync } from \"node:child_process\";\nconst word = execFileSync(process.execPath, ['-p', '1 + 1']).toString().trim();",
        SHOW,
    );
    let all = check(t.path(), "a2", "b2");
    assert!(all.contains(AGAIN), "{all}");
}

/// What the build's handlers change while a replay may still be loading the config: the config was
/// first loaded before that, so the replay's load counts only if it was too.
#[test]
fn a_file_changed_after_the_load_is_seen_as_it_was() {
    if !has_node() {
        return;
    }
    // The replays' loads are the slow ones: they end after the handler wrote.
    let slow = "if (process.env.TEST_ROLE === 'replay') await new Promise((ok) => setTimeout(ok, 700));\nconst word = fs.existsSync('made.txt') ? ' late' : ' first';";
    let t = site(
        slow,
        &format!(
            "  eleventyConfig.on(\"eleventy.before\", () => fs.writeFileSync('made.txt', 'x'));\n{SHOW}"
        ),
    );
    let all = check(t.path(), "a first", "b first");
    assert!(all.contains(AGAIN), "{all}");
}

/// What a function kept from the load's own state still follows the order of the calls.
#[test]
fn a_counter_is_still_found() {
    if !has_node() {
        return;
    }
    let t = site(
        "let n = 0;",
        r#"  eleventyConfig.addFilter("show", (v) => v + ++n);"#,
    );
    // Built again one page at a time, in 11ty's order.
    let all = check(t.path(), "a1", "b2");
    assert!(all.contains(AHEAD), "{all}");
    assert!(all.contains("the replay check found"), "{all}");
}
