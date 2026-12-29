//! The one way a test compares a build with a fixture's `expected/` files.

use std::path::{Path, PathBuf};

use brrrty_compat::{AllowList, Outcome, compare_dirs};

/// Panics unless `actual` holds the files of `expected` and no others, byte for
/// byte. Only the outputs of `refused` pages may be missing.
///
/// `brrrty_compat` also knows files that are equivalent, differing only in
/// whitespace. Here they fail: `site/docs/stability.md` promises identical bytes.
pub fn assert_identical(name: &str, expected: &Path, actual: &Path, refused: &[PathBuf]) {
    let report = compare_dirs(expected, actual, &AllowList::empty())
        .unwrap_or_else(|e| panic!("{name}: {e:?}"));
    let failing: Vec<String> = report
        .results
        .iter()
        .filter_map(|r| {
            let path = r.path.display();
            match &r.outcome {
                Outcome::Identical => None,
                Outcome::Missing if refused.contains(&r.path) => None,
                Outcome::Equivalent => {
                    let text = |dir: &Path| {
                        let bytes = std::fs::read(dir.join(&r.path)).unwrap_or_default();
                        String::from_utf8_lossy(&bytes).into_owned()
                    };
                    let (want, got) = (text(expected), text(actual));
                    let line = want
                        .split('\n')
                        .zip(got.split('\n'))
                        .position(|(w, g)| w != g)
                        .unwrap_or(0);
                    Some(format!(
                        "{path}: only whitespace differs, first on line {}:\n  expected {:?}\n  actual   {:?}",
                        line + 1,
                        want.split('\n').nth(line).unwrap_or_default(),
                        got.split('\n').nth(line).unwrap_or_default(),
                    ))
                }
                _ => Some(format!("{path}: not identical")),
            }
        })
        .collect();
    assert!(
        failing.is_empty(),
        "{name} differs:\n{}\n{}",
        failing.join("\n"),
        report.to_markdown(80)
    );
}
