//! `.webc` templates and layouts: static WebC constructs only (`brrrty-webc`).

use brrrty_core::{BuildOptions, ConfigOptions, build};
use brrrty_markdown::MarkdownIt;
use std::fs;
use std::path::{Path, PathBuf};

fn write(root: &Path, rel: &str, body: &str) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, body).unwrap();
}

fn run(root: &Path, config: ConfigOptions) -> brrrty_core::BuildReport {
    let opts = BuildOptions {
        write_to: None,
        run_mode: Default::default(),
        root: root.to_path_buf(),
        input: PathBuf::from("src"),
        output: PathBuf::from("_site"),
        passthrough: Vec::new(),
        strict: false,
        config,
        js: Default::default(),
    };
    build(&opts, &MarkdownIt::new())
}

fn webc_formats() -> ConfigOptions {
    let mut config = ConfigOptions {
        template_formats: Some(vec!["webc".to_string(), "md".to_string()]),
        ..Default::default()
    };
    config
        .layout_aliases
        .insert("default".to_string(), "layouts/default.webc".to_string());
    config
}

const LAYOUT: &str = "<!doctype html>\n<html lang=\"en\"><head><title>T</title></head><body><main><slot></slot></main></body></html>\n";

#[test]
fn a_webc_page_in_a_webc_layout() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path();
    write(root, "src/_includes/layouts/default.webc", LAYOUT);
    write(
        root,
        "src/index.webc",
        "---\nlayout: default\n---\n<p>Hello <b>world</b></p>\n",
    );
    let r = run(root, webc_formats());
    assert!(!r.has_errors(), "{:?}", r.problems);
    assert_eq!(
        fs::read_to_string(root.join("_site/index.html")).unwrap(),
        "<!doctype html>\n<html lang=\"en\"><head><title>T</title></head><body><main><p>Hello <b>world</b></p>\n</main></body></html>"
    );
}

#[test]
fn a_markdown_page_in_a_webc_layout() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path();
    write(root, "src/_includes/layouts/default.webc", LAYOUT);
    write(
        root,
        "src/post.md",
        "---\nlayout: default\n---\n# Hi\n\n<br />\n",
    );
    let r = run(root, webc_formats());
    assert!(!r.has_errors(), "{:?}", r.problems);
    let out = fs::read_to_string(root.join("_site/post/index.html")).unwrap();
    assert!(out.contains("<main><h1>Hi</h1>\n<br />\n</main>"), "{out}");
}

#[test]
fn webc_files_are_skipped_without_the_format() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path();
    write(root, "src/index.webc", "<p>x</p>\n");
    let r = run(root, ConfigOptions::default());
    assert!(!root.join("_site/index.html").exists());
    assert!(r.problems.iter().any(|p| p.message.contains(".webc")));
}
