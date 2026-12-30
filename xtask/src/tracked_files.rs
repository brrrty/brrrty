//! No file that `.gitignore` names is in the repository: one that is was added by hand or
//! before the rule, such as a script's compiled Python. Fixtures are sites with rules of their
//! own, and may hold such files.

use std::path::Path;
use std::process::Command;

/// The tracked files of the repository at `root` that its `.gitignore` files name.
fn ignored(root: &Path) -> Vec<String> {
    let out = Command::new("git")
        .current_dir(root)
        .args(["ls-files", "-z", "--cached", "--ignored"])
        .args(["--exclude-per-directory=.gitignore"])
        .args(["--", ".", ":(exclude)tests/fixtures"])
        .output()
        .expect("run git");
    assert!(out.status.success(), "{out:?}");
    let files = String::from_utf8_lossy(&out.stdout);
    let files = files.split_terminator('\0').map(str::to_string);
    files.collect()
}

#[test]
fn no_ignored_file_is_tracked() {
    let found = ignored(&crate::repo_root());
    assert!(found.is_empty(), "remove with `git rm --cached`: {found:?}");
}
