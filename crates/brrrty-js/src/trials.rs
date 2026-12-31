//! The config collections whose result a build took because it came out the same in every order it
//! was tried in, and those of them the replay check proved wrong.
//!
//! A function the callback calls may remember its first answer and give it for every order after, so
//! the tries all agree. The replay check makes the calls in another order, and finds it. The build is
//! then made again with that collection refused, not all of it.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

#[derive(Default)]
struct Trials {
    /// In this pass of the build.
    taken: BTreeSet<String>,
    /// In any pass.
    wrong: BTreeSet<String>,
}

fn roots() -> MutexGuard<'static, HashMap<PathBuf, Trials>> {
    static ROOTS: std::sync::LazyLock<Mutex<HashMap<PathBuf, Trials>>> =
        std::sync::LazyLock::new(Default::default);
    ROOTS.lock().unwrap_or_else(|e| e.into_inner())
}

fn key(root: &Path) -> PathBuf {
    root.canonicalize().unwrap_or_else(|_| root.to_path_buf())
}

/// A build of `root` starts: what an earlier one found may not hold any more.
pub fn begin(root: &Path) {
    roots().remove(&key(root));
}

/// This pass took the results of the collections `names`.
pub fn taken(root: &Path, names: BTreeSet<String>) {
    roots().entry(key(root)).or_default().taken = names;
}

/// Whether the result of the collection `name` is known to follow the order.
pub fn wrong(root: &Path, name: &str) -> bool {
    let roots = roots();
    roots
        .get(&key(root))
        .is_some_and(|t| t.wrong.contains(name))
}

/// The replay check found that `function`, as the worker describes it, gives another result in
/// another order. Whether it is a collection whose result this pass took: the build is to be made
/// again without it. Each collection is so only once.
pub fn blame(root: &Path, function: &str) -> bool {
    let mut roots = roots();
    let Some(trials) = roots.get_mut(&key(root)) else {
        return false;
    };
    let is = |name: &&String| function.starts_with(&format!("the callback of collection `{name}`"));
    match trials.taken.iter().find(is) {
        Some(name) => trials.wrong.insert(name.clone()),
        None => false,
    }
}

/// The replay check fails the build for a function of the pages. Those that read a result this pass
/// took are built only for that, so it may be one of theirs: none of the results is taken in the
/// next pass. Whether there were any: the build is to be made again.
pub fn distrust(root: &Path) -> bool {
    let mut roots = roots();
    let Some(trials) = roots.get_mut(&key(root)) else {
        return false;
    };
    let before = trials.wrong.len();
    trials.wrong.append(&mut trials.taken);
    trials.wrong.len() > before
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_collection_whose_result_was_taken_is_blamed_and_once() {
        let root = Path::new("/trials-test-root");
        let tags = "the callback of collection `tags` (eleventy.config.js:2:1)";
        assert!(!blame(root, tags));
        taken(root, BTreeSet::from(["tags".to_string()]));
        assert!(!blame(root, "the callback of collection `tagsToo`"));
        assert!(blame(root, tags) && !blame(root, tags));
        assert!(wrong(root, "tags") && !wrong(root, "tagsToo"));
        taken(root, BTreeSet::from(["names".to_string()]));
        assert!(distrust(root) && wrong(root, "names") && !distrust(root));
        begin(root);
        assert!(!wrong(root, "tags"));
    }
}
