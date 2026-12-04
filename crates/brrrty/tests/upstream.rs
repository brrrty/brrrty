//! Builds recorded from 11ty's own test suite (`cargo xtask upstream-import`
//! writes `tests/fixtures/upstream-*`): each fixture is an input folder and
//! the exact files 11ty wrote for it. A fixture Brrrty doesn't match yet is
//! in `tests/fixtures/upstream-known-failures.txt`, `name | reason`; one that
//! starts matching fails the test until it is removed from the list.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn fixtures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures")
}

fn files(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fn go(root: &Path, dir: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                go(root, &p, out);
            } else {
                let rel = p.strip_prefix(root).unwrap().to_path_buf();
                out.insert(rel, fs::read(&p).expect("read"));
            }
        }
    }
    let mut out = BTreeMap::new();
    go(root, root, &mut out);
    out
}

/// Why this fixture differs, or None when Brrrty writes exactly what 11ty did.
fn difference(fixture: &Path) -> Option<String> {
    let meta: toml::Table = fs::read_to_string(fixture.join("upstream.toml"))
        .expect("upstream.toml")
        .parse()
        .expect("valid upstream.toml");
    let input = meta["input"].as_str().expect("input");
    let out = tempfile::tempdir().expect("tempdir");
    let result = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(fixture.join("site"))
        .env_remove("SOURCE_DATE_EPOCH")
        .args(["build", "--quiet", "--input", input, "--output"])
        .arg(out.path())
        .output()
        .expect("run brrrty");
    if !result.status.success() {
        let err = String::from_utf8_lossy(&result.stderr);
        let first = err.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
        return Some(format!("brrrty failed: {}", first.trim()));
    }
    let (want, got) = (files(&fixture.join("expected")), files(out.path()));
    for (rel, bytes) in &want {
        match got.get(rel) {
            None => return Some(format!("{} is missing", rel.display())),
            Some(b) if b != bytes => return Some(format!("{} differs", rel.display())),
            _ => {}
        }
    }
    got.keys()
        .find(|rel| !want.contains_key(*rel))
        .map(|rel| format!("{} is extra", rel.display()))
}

#[test]
fn upstream_builds_match_11ty_or_are_known_failures() {
    let listed =
        fs::read_to_string(fixtures_dir().join("upstream-known-failures.txt")).unwrap_or_default();
    let known: BTreeSet<&str> = listed
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .map(|l| l.split(" | ").next().unwrap().trim())
        .collect();

    let mut names: Vec<PathBuf> = fs::read_dir(fixtures_dir())
        .expect("fixtures dir")
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.join("upstream.toml").is_file())
        .collect();
    names.sort();
    assert!(!names.is_empty(), "no upstream fixtures found");

    let mut problems = Vec::new();
    let mut seen = BTreeSet::new();
    for fixture in &names {
        let name = fixture.file_name().unwrap().to_string_lossy().into_owned();
        match (difference(fixture), known.contains(name.as_str())) {
            (Some(why), false) => problems.push(format!("{name}: {why}")),
            (None, true) => problems.push(format!(
                "{name} now matches 11ty: remove it from upstream-known-failures.txt"
            )),
            _ => {}
        }
        seen.insert(name);
    }
    for k in &known {
        if !seen.contains(*k) {
            problems.push(format!(
                "{k} is in upstream-known-failures.txt but has no fixture"
            ));
        }
    }
    assert!(problems.is_empty(), "\n{}", problems.join("\n"));
}
