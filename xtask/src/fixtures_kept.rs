//! `cargo xtask check-fixtures-kept`: fail a diff after which a fixture that
//! Brrrty built is refused, gone or changed, unless a commit says why.
//!
//! `site/docs/stability.md` promises that what one release built the next one
//! builds, as far as the fixtures cover it. The fixture test alone can't hold
//! that: it compares Brrrty with the fixtures as the same diff left them. The
//! reason is a line in a commit message, `Fixture-Changed: <fixture>: <why>`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Command;

const FIXTURES: &str = "tests/fixtures/";

/// What changed for each fixture that built before, and has no reason.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Findings(BTreeMap<String, Vec<String>>);

/// Compare the fixtures at `HEAD` with those where it left `base`.
fn check(_root: &Path, _base: &str) -> Result<Findings, String> {
    Ok(Findings::default())
}

/// `Ok(true)` when nothing is flagged.
pub fn run(root: &Path, base: &str) -> Result<bool, String> {
    Ok(check(root, base)?.0.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// A repository with one fixture, `a`, that builds two pages and has a
    /// third refused, on `main`, and a branch checked out for the change.
    struct Repo(tempfile::TempDir);

    impl Repo {
        fn new() -> Repo {
            let repo = Repo(tempfile::tempdir().expect("tempdir"));
            repo.git(&["init", "-q", "-b", "main"]);
            repo.write(
                "a/fixture.toml",
                "[refused]\n\"old.md\" = \"old/index.html\"\n",
            );
            repo.write("a/site/one.md", "one\n");
            repo.write("a/site/two.md", "two\n");
            repo.write("a/site/old.md", "old\n");
            repo.write("a/expected/one/index.html", "one\n");
            repo.write("a/expected/two/index.html", "two\n");
            repo.write("a/expected/old/index.html", "old\n");
            repo.commit("first");
            repo.git(&["checkout", "-q", "-b", "change"]);
            repo
        }

        fn git(&self, args: &[&str]) {
            let out = Command::new("git")
                .current_dir(self.0.path())
                .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
                .args(["-c", "commit.gpgsign=false"])
                .args(args)
                .output()
                .expect("run git");
            assert!(out.status.success(), "{args:?}: {out:?}");
        }

        fn path(&self, file: &str) -> std::path::PathBuf {
            self.0.path().join(FIXTURES).join(file)
        }

        fn write(&self, file: &str, text: &str) {
            let path = self.path(file);
            fs::create_dir_all(path.parent().expect("a folder")).expect("folder");
            fs::write(path, text).expect("write");
        }

        fn commit(&self, message: &str) {
            self.git(&["add", "-A"]);
            self.git(&["commit", "-q", "--allow-empty", "-m", message]);
        }

        /// The findings for `a`.
        fn found(&self) -> Vec<String> {
            let mut all = check(self.0.path(), "main").expect("check").0;
            let a = all.remove("a").unwrap_or_default();
            assert!(all.is_empty(), "{all:?}");
            a
        }
    }

    const REFUSE_ONE: &str =
        "[refused]\n\"old.md\" = \"old/index.html\"\n\"one.md\" = \"one/index.html\"\n";

    #[test]
    fn a_page_that_becomes_refused_is_flagged() {
        let repo = Repo::new();
        repo.write("a/fixture.toml", REFUSE_ONE);
        repo.commit("fix: refuse it");
        assert_eq!(repo.found(), ["`one.md` built and is now refused"]);
    }

    #[test]
    fn a_fixture_that_is_gone_is_flagged() {
        let repo = Repo::new();
        fs::remove_dir_all(repo.path("a")).expect("remove");
        repo.commit("test: drop it");
        assert_eq!(repo.found(), ["the fixture is gone"]);

        // Without its fixture.toml the test skips the folder.
        let repo = Repo::new();
        fs::remove_file(repo.path("a/fixture.toml")).expect("remove");
        repo.commit("test: park it");
        assert_eq!(repo.found(), ["the fixture is gone"]);
    }

    #[test]
    fn changed_sources_and_removed_output_are_flagged() {
        let repo = Repo::new();
        repo.write("a/site/one.md", "easier\n");
        fs::remove_file(repo.path("a/site/two.md")).expect("remove");
        fs::remove_file(repo.path("a/expected/two/index.html")).expect("remove");
        repo.commit("test: make it easier");
        assert_eq!(
            repo.found(),
            [
                "`expected/two/index.html` was removed",
                "`site/one.md` was changed",
                "`site/two.md` was removed",
            ]
        );
    }

    #[test]
    fn a_stated_reason_lets_it_through() {
        let repo = Repo::new();
        repo.write("a/fixture.toml", REFUSE_ONE);
        repo.commit("fix: refuse it\n\nFixture-Changed: a: the page was wrong\n");
        assert_eq!(repo.found(), [""; 0]);
    }

    #[test]
    fn an_empty_reason_or_another_fixtures_is_none() {
        let repo = Repo::new();
        repo.write("a/fixture.toml", REFUSE_ONE);
        repo.commit("fix: refuse it\n\nFixture-Changed: a:\nFixture-Changed: ab: why\n");
        assert_eq!(repo.found().len(), 1);
    }

    #[test]
    fn new_fixtures_new_pages_and_corrected_output_are_fine() {
        let repo = Repo::new();
        // No longer refused, a new source, and output that 11ty corrected.
        repo.write("a/fixture.toml", "# a comment\n");
        repo.write("a/site/three.md", "three\n");
        repo.write("a/expected/one/index.html", "ONE\n");
        repo.write("b/fixture.toml", REFUSE_ONE);
        repo.write("b/site/one.md", "one\n");
        repo.commit("feat: more");
        assert_eq!(repo.found(), [""; 0]);
    }

    /// Only this branch's changes count, not what `main` did since.
    #[test]
    fn what_main_changed_since_is_not_this_diffs() {
        let repo = Repo::new();
        repo.commit("docs: nothing");
        repo.git(&["checkout", "-q", "main"]);
        repo.write("a/site/one.md", "changed on main\n");
        repo.commit("test: on main");
        repo.git(&["checkout", "-q", "change"]);
        assert_eq!(repo.found(), [""; 0]);
    }
}
