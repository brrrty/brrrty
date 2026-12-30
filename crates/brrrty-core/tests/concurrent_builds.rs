//! A library user may build two projects at once, as parallel tests do: neither may see what
//! the other's build noted.

use brrrty_core::{BuildOptions, BuildReport, Severity, build};
use brrrty_markdown::MarkdownIt;
use std::fs;
use std::path::PathBuf;

fn site(files: &[(&str, &str)]) -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    for (rel, body) in files {
        let p = t.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }
    t
}

fn run(t: &tempfile::TempDir) -> BuildReport {
    build(
        &BuildOptions {
            node_major: None,
            write_to: None,
            configured_output: None,
            run_mode: Default::default(),
            root: t.path().to_path_buf(),
            input: PathBuf::from("src"),
            output: PathBuf::from("_site"),
            passthrough: Vec::new(),
            strict: false,
            config: Default::default(),
            js: Default::default(),
        },
        &MarkdownIt::new(),
    )
}

fn errors(r: &BuildReport) -> usize {
    r.problems
        .iter()
        .filter(|p| matches!(p.severity, Severity::Error))
        .count()
}

#[test]
fn builds_at_the_same_time_do_not_share_what_they_note() {
    let data = ("src/_data/items.json", r#"["a","b"]"#);
    let reverse = "{% set l = items.reverse() %}{{ l }}";
    std::thread::scope(|s| {
        for pages in [1, 1, 8, 8] {
            s.spawn(move || {
                let names: Vec<String> = (0..pages).map(|i| format!("src/p{i}.njk")).collect();
                let mut files = vec![data];
                files.extend(names.iter().map(|n| (n.as_str(), reverse)));
                let t = site(&files);
                for _ in 0..50 {
                    let r = run(&t);
                    assert_eq!(errors(&r), pages, "{:#?}", r.problems);
                }
            });
        }
    });
}
