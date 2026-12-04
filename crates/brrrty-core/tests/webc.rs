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

const LAYOUT: &str = "<!doctype html>\n<html lang=\"en\"><head><title>T</title></head><body><main><slot>fallback</slot></main></body></html>\n";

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
        "<!doctype html>\n<html lang=\"en\">\n<head><title>T</title></head><body><main>fallback</main>\n</body>\n</html>"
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
    assert!(out.contains("<main>fallback</main>"), "{out}");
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

#[test]
fn html_template_engine_webc_runs_html_pages_and_layouts() {
    use brrrty_core::{TemplateEngines, TemplateLanguage};
    let t = tempfile::tempdir().unwrap();
    let root = t.path();
    write(root, "src/_includes/layouts/default.webc", LAYOUT);
    write(
        root,
        "src/index.html",
        "---\nlayout: default\n---\n<p>{{ not liquid }}</p>\n",
    );
    let mut config = webc_formats();
    config.template_formats = None;
    config.template_engines = TemplateEngines {
        markdown: None,
        html: Some(TemplateLanguage::Webc),
    };
    let r = run(root, config);
    assert!(!r.has_errors(), "{:?}", r.problems);
    let out = fs::read_to_string(root.join("_site/index.html")).unwrap();
    assert!(out.contains("<main>fallback</main>"), "{out}");
}

#[test]
fn a_dynamic_construct_is_refused_naming_it() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path();
    write(root, "src/index.webc", "<p @text=\"title\"></p>\n");
    let r = run(root, webc_formats());
    let p = r.problems.iter().find(|p| p.code == "webc-unsupported");
    let p = p.unwrap_or_else(|| panic!("{:?}", r.problems));
    assert!(p.message.contains("@text"), "{}", p.message);
    assert_eq!(p.path.as_deref(), Some(Path::new("src/index.webc")));
}

#[test]
fn a_layout_slot_shows_its_fallback_not_the_page() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path();
    write(root, "src/_includes/layouts/default.webc", LAYOUT);
    write(
        root,
        "src/index.webc",
        "---\nlayout: default\n---\n<p>page</p>\n",
    );
    let r = run(root, webc_formats());
    assert!(!r.has_errors(), "{:?}", r.problems);
    let out = fs::read_to_string(root.join("_site/index.html")).unwrap();
    assert!(out.contains("<main>fallback</main>"), "{out}");
    assert!(!out.contains("page"), "{out}");
}

#[test]
fn the_components_folder_is_registered_not_written() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path();
    write(
        root,
        "_components/my-card.webc",
        "<div class=\"card\"><slot></slot></div>\n",
    );
    write(root, "index.webc", "<my-card>hi</my-card>\n");
    let opts = BuildOptions {
        write_to: None,
        run_mode: Default::default(),
        root: root.to_path_buf(),
        input: PathBuf::from("."),
        output: PathBuf::from("_site"),
        passthrough: Vec::new(),
        strict: false,
        config: webc_formats(),
        js: Default::default(),
    };
    let r = build(&opts, &MarkdownIt::new());
    assert!(!r.has_errors(), "{:?}", r.problems);
    assert!(!root.join("_site/_components").exists());
    let out = fs::read_to_string(root.join("_site/index.html")).unwrap();
    assert!(out.contains("<div class=\"card\">hi</div>"), "{out}");
}
