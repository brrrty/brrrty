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
        node_major: None,
        write_to: None,
        configured_output: None,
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
        markdown: brrrty_core::FormatEngine::Off,
        html: brrrty_core::FormatEngine::Lang(TemplateLanguage::Webc),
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
        node_major: None,
        write_to: None,
        configured_output: None,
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

fn run_in_root(root: &Path, config: ConfigOptions) -> brrrty_core::BuildReport {
    let opts = BuildOptions {
        node_major: None,
        write_to: None,
        configured_output: None,
        run_mode: Default::default(),
        root: root.to_path_buf(),
        input: PathBuf::from("."),
        output: PathBuf::from("_site"),
        passthrough: Vec::new(),
        strict: false,
        config,
        js: Default::default(),
    };
    build(&opts, &MarkdownIt::new())
}

#[test]
fn a_site_without_webc_keeps_its_components_folder_as_pages() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path();
    write(root, "_components/card.md", "# Card\n");
    write(root, "index.md", "# Home\n");
    let r = run_in_root(root, ConfigOptions::default());
    assert!(!r.has_errors(), "{:?}", r.problems);
    assert!(root.join("_site/_components/card/index.html").is_file());
}

#[test]
fn only_webc_files_in_the_components_folder_are_kept_out_of_the_pages() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path();
    write(root, "_components/my-card.webc", "<b><slot></slot></b>\n");
    write(root, "_components/note.md", "# Note\n");
    write(root, "index.webc", "<my-card>hi</my-card>\n");
    let r = run_in_root(root, webc_formats());
    assert!(!r.has_errors(), "{:?}", r.problems);
    assert!(root.join("_site/_components/note/index.html").is_file());
    assert!(!root.join("_site/_components/my-card").exists());
    let out = fs::read_to_string(root.join("_site/index.html")).unwrap();
    assert!(out.contains("<b>hi</b>"), "{out}");
}

#[cfg(unix)]
#[test]
fn an_unreadable_components_folder_is_a_problem_not_silence() {
    use std::os::unix::fs::PermissionsExt;
    let t = tempfile::tempdir().unwrap();
    let root = t.path();
    write(root, "_components/deep/my-card.webc", "<b></b>\n");
    write(root, "index.webc", "<my-card></my-card>\n");
    let deep = root.join("_components/deep");
    fs::set_permissions(&deep, fs::Permissions::from_mode(0o000)).unwrap();
    let r = run_in_root(root, webc_formats());
    fs::set_permissions(&deep, fs::Permissions::from_mode(0o755)).unwrap();
    if r.problems.iter().any(|p| p.code == "discover-failed") {
        return; // running as a user that can read it anyway is not this case
    }
    assert!(
        r.problems.iter().any(|p| p.code == "webc-render"),
        "{:?}",
        r.problems
    );
}

#[test]
fn component_css_is_refused_not_dropped() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path();
    write(
        root,
        "src/_components/my-a.webc",
        "<p>a</p><style>.a{}</style>",
    );
    write(
        root,
        "src/index.webc",
        "<my-a webc:import=\"_components/my-a.webc\"></my-a>\n",
    );
    let r = run(root, webc_formats());
    let p = r.problems.iter().find(|p| p.code == "webc-unsupported");
    let p = p.unwrap_or_else(|| panic!("{:?}", r.problems));
    assert!(p.message.contains("<style>"), "{}", p.message);
}

#[test]
fn component_asset_refusal_names_the_component() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path();
    write(
        root,
        "src/_includes/components/my-a.webc",
        "<p>a</p><style>.a{}</style>",
    );
    write(
        root,
        "src/index.webc",
        "<my-a webc:import=\"_includes/components/my-a.webc\"></my-a>\n",
    );
    let r = run(root, webc_formats());
    let p = r.problems.iter().find(|p| p.code == "webc-unsupported");
    let p = p.unwrap_or_else(|| panic!("{:?}", r.problems));
    assert!(p.message.contains("my-a.webc"), "{}", p.message);
}

#[test]
fn markdown_template_engine_webc_runs_components_before_markdown() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path();
    write(root, "_components/x-hi.webc", "<b>hello</b>\n");
    write(root, "src/a.md", "# Hi\n\n<x-hi></x-hi>\n");
    write(root, "src/b.md", "# Plain\n\ntext\n");
    let config = ConfigOptions {
        template_engines: brrrty_core::TemplateEngines {
            markdown: brrrty_core::FormatEngine::Lang(brrrty_core::TemplateLanguage::Webc),
            ..Default::default()
        },
        ..Default::default()
    };
    let r = run(root, config);
    assert!(!r.has_errors(), "{:?}", r.problems);
    let a = fs::read_to_string(root.join("_site/a/index.html")).unwrap();
    assert_eq!(a, "<h1>Hi</h1>\n<p><b>hello</b></p>\n");
    let b = fs::read_to_string(root.join("_site/b/index.html")).unwrap();
    assert_eq!(b, "<h1>Plain</h1>\n<p>text</p>\n");
}
