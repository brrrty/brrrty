//! A page with `permalink: false` is rendered by 11ty, so a site function that throws there stops
//! its build, whether or not another page reads the page's content.

#![cfg(unix)]

use std::fs;
use std::process::Command;

const CONFIG: &str = r#"module.exports = function (c) {
c.addFilter("bad", () => { throw new Error("bad filter"); });
c.addShortcode("boom", () => { throw new Error("bad shortcode"); });
c.addFilter("when", () => new Promise(() => {}).constructor);
};
"#;

/// Builds a site whose `src/b.<ext>` has no output and the body `body`; whether it succeeded, what
/// it said, and what `z` wrote. `None` without Node.
fn build(ext: &str, body: &str) -> Option<(bool, String, Option<String>)> {
    if Command::new("node").arg("--version").output().is_err() {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node");
        eprintln!("skipped: no node on PATH");
        return None;
    }
    let t = tempfile::tempdir().unwrap();
    let write = |rel: &str, body: &str| {
        let p = t.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    };
    write("brrrty.config.rhai", "config.set_js_config(\"node\");\n");
    write("eleventy.config.js", CONFIG);
    // A JavaScript template says `permalink: false` in its own data.
    let front = if ext == "11ty.js" {
        ""
    } else {
        "---\npermalink: false\n---\n"
    };
    write(&format!("src/b.{ext}"), &format!("{front}{body}"));
    write("src/z.liquid", "z");
    let out = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .args(["--input=src"])
        .current_dir(t.path())
        .output()
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let z = fs::read_to_string(t.path().join("_site/z/index.html")).ok();
    Some((out.status.success(), text, z))
}

#[test]
fn a_function_that_throws_on_a_page_without_output_fails_the_build() {
    for (ext, body, why) in [
        ("liquid", "{{ 1 | bad }}", "bad filter"),
        ("njk", "{{ 1 | bad }}", "bad filter"),
        ("md", "{{ 1 | bad }}", "bad filter"),
        ("liquid", "{% boom %}", "bad shortcode"),
        ("njk", "{% boom %}", "bad shortcode"),
        (
            "11ty.js",
            "module.exports = { data: { permalink: false }, render() { throw new Error(\"bad render\"); } };",
            "bad render",
        ),
    ] {
        let Some((ok, text, _)) = build(ext, body) else {
            return;
        };
        assert!(!ok, "{ext} {body}: {text}");
        assert!(text.contains(why), "{ext} {body}: {text}");
        assert!(text.contains(&format!("src/b.{ext}")), "{ext}: {text}");
    }
}

/// What only Brrrty can't render changes no page there, so the site still builds.
#[test]
fn a_page_without_output_that_only_brrrty_cannot_render_does_not_fail_the_build() {
    for ext in ["liquid", "njk"] {
        let body = "{{ 1 | when }}";
        let Some((ok, text, z)) = build(ext, body) else {
            return;
        };
        assert!(ok, "{ext} {body}: {text}");
        assert_eq!(z.as_deref(), Some("z"), "{ext} {body}: {text}");
    }
}
