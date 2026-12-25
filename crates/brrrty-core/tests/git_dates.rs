//! `date: git Last Modified` and `git Created` read the file's commit history
//! (11ty runs `git log -1 --format=%at -- file`), in whole seconds.

use brrrty_core::{BuildOptions, build};
use brrrty_markdown::MarkdownIt;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn git(root: &Path, when: &str, args: &[&str]) {
    let ok = Command::new("git")
        .current_dir(root)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .env("GIT_AUTHOR_DATE", when)
        .env("GIT_COMMITTER_DATE", when)
        .status()
        .unwrap()
        .success();
    assert!(ok, "git {args:?}");
}

#[test]
fn git_keywords_read_commit_dates() {
    let root = std::env::temp_dir().join(format!("brrrty-git-dates-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    let page = |k: &str| format!("---\ndate: {k}\n---\n{{{{ page.date | date: \"%Y-%m-%d\" }}}}");
    fs::write(root.join("src/last.md"), page("git Last Modified")).unwrap();
    fs::write(root.join("src/first.md"), page("git Created")).unwrap();
    git(&root, "2020-01-02T12:00:00Z", &["init", "-q"]);
    git(&root, "2020-01-02T12:00:00Z", &["add", "."]);
    git(
        &root,
        "2020-01-02T12:00:00Z",
        &["commit", "-q", "-m", "one"],
    );
    fs::write(root.join("src/last.md"), page("git Last Modified") + "\n").unwrap();
    git(
        &root,
        "2021-06-07T12:00:00Z",
        &["commit", "-q", "-am", "two"],
    );
    fs::write(root.join("src/last.md"), page("git Last Modified") + "\n\n").unwrap();

    let report = build(
        &BuildOptions {
            write_to: None,
            configured_output: None,
            run_mode: Default::default(),
            root: root.clone(),
            input: PathBuf::from("src"),
            output: PathBuf::from("_site"),
            passthrough: Vec::new(),
            strict: false,
            config: Default::default(),
            js: Default::default(),
            node_major: None,
        },
        &MarkdownIt::new(),
    );
    assert!(report.problems.is_empty(), "{:?}", report.problems);
    let read = |p: &str| fs::read_to_string(root.join("_site").join(p)).unwrap();
    assert_eq!(
        read("last/index.html")
            .trim()
            .trim_start_matches("<p>")
            .trim_end_matches("</p>"),
        "2021-06-07"
    );
    assert_eq!(
        read("first/index.html")
            .trim()
            .trim_start_matches("<p>")
            .trim_end_matches("</p>"),
        "2020-01-02"
    );
    let _ = fs::remove_dir_all(&root);
}
