//! Projects whose build leaves the order check out because only content changed since it last
//! passed.
//!
//! The command line decides that before a build starts (it keeps the record), and the build and the
//! runtime read it here, as they do [`crate::serial`]. What a build writes must be the same with
//! the check and without it, and some pages are written, or refused, by what the check finds:
//! a build that comes to one of those runs again with the check ([`needed`]), and one that ran it
//! says so ([`decided`]), so that no later build leaves it out.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

#[derive(Clone, Default)]
struct Build {
    /// It leaves the check out.
    skips: bool,
    /// It renders one page at a time from the start, for the check found that it has to.
    serial: bool,
    /// What the check found decided what the build writes.
    decided: bool,
    /// It failed without the check, and is made again with it.
    failed: bool,
    /// The transforms gave the same in a Node of their own, with none of the pages' other calls, for
    /// what they were given then.
    apart: Option<Arc<HashSet<u64>>>,
    /// They don't, or something else speaks against it: they run in one Node with the rest.
    one_node: bool,
}

fn builds() -> MutexGuard<'static, HashMap<PathBuf, Build>> {
    static BUILDS: std::sync::LazyLock<Mutex<HashMap<PathBuf, Build>>> =
        std::sync::LazyLock::new(Default::default);
    BUILDS.lock().unwrap_or_else(|e| e.into_inner())
}

fn key(root: &Path) -> PathBuf {
    root.canonicalize().unwrap_or_else(|_| root.to_path_buf())
}

/// A build of `root` starts. It runs the check unless [`skip`] follows.
pub fn begin(root: &Path) {
    builds().remove(&key(root));
}

/// The build leaves the check out. `serial`: the last check passed with the pages rendered one at a
/// time, so this build renders them so from the start. `apart`: [`ran_apart`] held for it.
pub fn skip(root: &Path, serial: bool, apart: Option<Arc<HashSet<u64>>>) {
    let key = key(root);
    if serial {
        crate::serial::request(root);
        crate::serial::request(&key);
    }
    let build = Build {
        skips: true,
        serial,
        apart,
        ..Build::default()
    };
    builds().insert(key, build);
}

/// Whether the build leaves the check out.
pub fn skipped(root: &Path) -> bool {
    builds().get(&key(root)).is_some_and(|b| b.skips)
}

/// The build needs the check after all: it has to run again, as if nothing was known of the
/// project. `false` when it runs the check already.
pub fn needed(root: &Path) -> bool {
    let key = key(root);
    let Some(build) = builds()
        .get_mut(&key)
        .filter(|b| b.skips)
        .map(std::mem::take)
    else {
        return false;
    };
    if build.serial {
        crate::serial::clear(root);
        crate::serial::clear(&key);
    }
    if build.one_node {
        keep_in_one_node(root);
    }
    true
}

/// The check held with the transforms run in a Node of their own. `given`: what they were given, as
/// numbers of the runtime's.
pub fn ran_apart(root: &Path, given: HashSet<u64>) {
    builds().entry(key(root)).or_default().apart = Some(Arc::new(given));
}

/// Given what the transforms may run in other Nodes: [`ran_apart`], for this build or the one whose
/// check it goes by, unless something spoke against it since.
pub fn runs_apart(root: &Path) -> Option<Arc<HashSet<u64>>> {
    let builds = builds();
    let build = builds.get(&key(root)).filter(|b| !b.one_node)?;
    build.apart.clone()
}

/// The build is made again with the transforms in one Node with the rest.
pub fn keep_in_one_node(root: &Path) {
    builds().entry(key(root)).or_default().one_node = true;
}

/// Whether [`keep_in_one_node`] was called for the build.
pub fn in_one_node(root: &Path) -> bool {
    builds().get(&key(root)).is_some_and(|b| b.one_node)
}

/// The build failed. [`needed`]: with the check it may not, as that calls functions more often and
/// may render the pages in another way.
pub fn failed(root: &Path) -> bool {
    let again = needed(root);
    if again {
        builds().entry(key(root)).or_default().failed = true;
    }
    again
}

/// Whether the build failed without the check and was made again with it.
pub fn failed_without(root: &Path) -> bool {
    builds().get(&key(root)).is_some_and(|b| b.failed)
}

/// What the check found decided more than whether the build passes.
pub fn decided(root: &Path) {
    builds().entry(key(root)).or_default().decided = true;
}

/// Whether [`decided`] was called for the build.
pub fn was_decided(root: &Path) -> bool {
    builds().get(&key(root)).is_some_and(|b| b.decided)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_build_that_needs_the_check_starts_over() {
        let root = Path::new("/order-check-test-root");
        assert!(!skipped(root) && !needed(root));
        skip(root, true, None);
        assert!(skipped(root));
        assert!(crate::serial::requested(root));
        assert!(needed(root));
        assert!(!skipped(root) && !crate::serial::requested(root));
        assert!(!needed(root));
        decided(root);
        assert!(was_decided(root));
        begin(root);
        assert!(!was_decided(root) && !failed(root) && !failed_without(root));
        skip(root, false, Some(Arc::new(HashSet::from([1]))));
        assert!(runs_apart(root).is_some_and(|given| given.contains(&1)));
        keep_in_one_node(root);
        assert!(runs_apart(root).is_none());
        assert!(failed(root) && !skipped(root) && failed_without(root) && in_one_node(root));
        begin(root);
        assert!(!failed_without(root) && !in_one_node(root));
    }
}
