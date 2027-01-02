//! 11ty's `RenderPlugin` in the texts that render before any page does: `eleventyComputed` and
//! `permalink`. Expected output is 11ty 3.1.8's, from a probe run of these files.

use std::fs;
use std::process::{Command, Output};

const INCLUDES: &[(&str, &str)] = &[
    ("src/_includes/f.liquid", "f{{ 1 | plus: 1 }}"),
    (
        "src/_includes/g.njk",
        "[{{ page.url }}|{{ page.fileSlug }}|{{ v }}]",
    ),
    ("src/_includes/s.liquid", "slug-{{ page.fileSlug }}"),
];

fn build_site(files: &[(&str, &str)]) -> (tempfile::TempDir, Output) {
    let t = tempfile::tempdir().unwrap();
    let config = ("brrrty.config.rhai", "config.add_plugin(\"render\");\n");
    for (name, text) in INCLUDES.iter().chain(files).chain([&config]) {
        let file = t.path().join(name);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    }
    let out = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .args(["build", "--input", "src"])
        .output()
        .expect("run brrrty");
    (t, out)
}

/// Build a site with `files`, and check what each of `pages` holds.
#[track_caller]
fn writes(files: &[(&str, &str)], pages: &[(&str, &str)]) {
    let (t, out) = build_site(files);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    for (page, text) in pages {
        let file = t.path().join("_site").join(page).join("index.html");
        assert_eq!(fs::read_to_string(file).unwrap(), *text, "{page}");
    }
}

#[test]
fn render_file_in_a_computed_text() {
    writes(
        &[(
            "src/a.njk",
            "---\neleventyComputed:\n  k: \"{% renderFile './src/_includes/f.liquid' %}\"\n---\n{{ k | safe }}",
        )],
        &[("a", "f2")],
    );
}

/// The file gets the data passed to it, a computed value included, and the page's `page`.
#[test]
fn the_rendered_files_data() {
    writes(
        &[(
            "src/b.njk",
            "---\neleventyComputed:\n  k: \"{% renderFile './src/_includes/g.njk', {v: z} %}\"\n  z: \"late\"\n---\n{{ k | safe }}",
        )],
        &[("b", "[/b/|b|late]")],
    );
}

#[test]
fn render_file_in_a_permalink() {
    writes(
        &[
            (
                "src/a.njk",
                "---\npermalink: \"/{% renderFile './src/_includes/s.liquid' %}/\"\n---\nA",
            ),
            (
                "src/b.njk",
                "---\neleventyComputed:\n  permalink: \"/c-{% renderFile './src/_includes/s.liquid' %}/\"\n---\nB",
            ),
        ],
        &[("slug-a", "A"), ("c-slug-b", "B")],
    );
}

#[test]
fn liquid_computed_texts() {
    writes(
        &[
            (
                "src/b.liquid",
                "---\neleventyComputed:\n  k: '{% renderTemplate \"liquid\" %}r{{ 1 | plus: 2 }}{% endrenderTemplate %}'\n---\n{{ k }}",
            ),
            (
                "src/c.liquid",
                "---\neleventyComputed:\n  k: '{{ \"{{ 1 | plus: 4 }}\" | renderContent: \"liquid\" }}'\n---\n{{ k }}",
            ),
        ],
        &[("b", "r3"), ("c", "5")],
    );
}

/// 11ty doesn't know the paired tag where it reads what a Nunjucks computed text uses.
#[test]
fn render_template_in_a_nunjucks_computed_text_stops_the_build() {
    let (_t, out) = build_site(&[(
        "src/a.njk",
        "---\neleventyComputed:\n  k: \"{% renderTemplate 'liquid' %}x{% endrenderTemplate %}\"\n---\n{{ k | safe }}",
    )]);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "{err}");
    assert!(err.contains("unknown block tag: renderTemplate"), "{err}");
}
