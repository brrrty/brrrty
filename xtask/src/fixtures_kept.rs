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

/// What git prints for `args`.
fn git(root: &Path, args: &[&str]) -> Result<String, String> {
    let out = Command::new("git")
        .current_dir(root)
        .args(args)
        .output()
        .map_err(|e| format!("running git: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "git {} failed (does the checkout have the base's history?): {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The pages under `[refused]` in a fixture's `fixture.toml` at `commit`.
fn refused(root: &Path, commit: &str, fixture: &str) -> Result<BTreeSet<String>, String> {
    let file = format!("{commit}:{FIXTURES}{fixture}/fixture.toml");
    let table: toml::Table = git(root, &["show", &file])?
        .parse()
        .map_err(|e| format!("bad {file}: {e}"))?;
    Ok(table
        .get("refused")
        .and_then(|r| r.as_table())
        .map(|r| r.keys().cloned().collect())
        .unwrap_or_default())
}

/// The fixtures at `commit`: the folders the fixture test builds.
fn fixtures(root: &Path, commit: &str) -> Result<BTreeSet<String>, String> {
    let files = git(
        root,
        &["ls-tree", "-r", "-z", "--name-only", commit, "--", FIXTURES],
    )?;
    Ok(files
        .split('\0')
        .filter_map(|f| f.strip_prefix(FIXTURES)?.strip_suffix("/fixture.toml"))
        .filter(|name| !name.contains('/'))
        .map(str::to_string)
        .collect())
}

/// The fixtures that a commit message gives a reason for.
fn explained(messages: &str) -> BTreeSet<&str> {
    messages
        .lines()
        .filter_map(|l| l.strip_prefix("Fixture-Changed:")?.split_once(':'))
        .filter(|(_, why)| !why.trim().is_empty())
        .map(|(fixture, _)| fixture.trim())
        .collect()
}

/// Compare the fixtures at `HEAD` with those where it left `base`.
fn check(root: &Path, base: &str) -> Result<Findings, String> {
    let start = git(root, &["merge-base", base, "HEAD"])?;
    let start = start.trim();
    let before = fixtures(root, start)?;
    let now = fixtures(root, "HEAD")?;
    let mut found: BTreeMap<String, Vec<String>> = BTreeMap::new();

    for fixture in before.difference(&now) {
        found.insert(fixture.clone(), vec!["the fixture is gone".to_string()]);
    }
    // `<status>\0<path>\0`, again and again. A rename is a removal and an addition.
    let changes = git(
        root,
        &[
            "diff",
            "--no-renames",
            "--no-ext-diff",
            "--name-status",
            "-z",
            start,
            "HEAD",
            "--",
            FIXTURES,
        ],
    )?;
    let mut fields = changes.split('\0');
    while let (Some(status), Some(path)) = (fields.next(), fields.next()) {
        let Some((fixture, file)) = path
            .strip_prefix(FIXTURES)
            .and_then(|rest| rest.split_once('/'))
            .filter(|(fixture, _)| before.contains(*fixture) && now.contains(*fixture))
        else {
            continue;
        };
        let mut flag = |what: String| found.entry(fixture.to_string()).or_default().push(what);
        if file == "fixture.toml" {
            let old = refused(root, start, fixture)?;
            for page in refused(root, "HEAD", fixture)?.difference(&old) {
                flag(format!("`{page}` built and is now refused"));
            }
        } else if status == "D" && (file.starts_with("site/") || file.starts_with("expected/")) {
            flag(format!("`{file}` was removed"));
        } else if status != "A" && file.starts_with("site/") {
            flag(format!("`{file}` was changed"));
        }
    }

    let messages = git(root, &["log", "--format=%B", &format!("{start}..HEAD")])?;
    let explained = explained(&messages);
    found.retain(|fixture, _| !explained.contains(fixture.as_str()));
    Ok(Findings(found))
}

/// `Ok(true)` when nothing is flagged.
pub fn run(root: &Path, base: &str) -> Result<bool, String> {
    let Findings(found) = check(root, base)?;
    for (fixture, changes) in &found {
        for change in changes {
            eprintln!("{FIXTURES}{fixture}: {change}");
        }
    }
    if found.is_empty() {
        println!("every fixture that built is kept, or a commit says why not");
    } else {
        eprintln!(
            "\nWhat one release built, the next one builds (site/docs/stability.md). If this is meant, say why in a commit message, one line per fixture:\nFixture-Changed: <fixture>: <why>"
        );
    }
    Ok(found.is_empty())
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
