//! Builds that are being run again.
//!
//! The runtime may ask for a build to run again (walking the data files' values, or one page at a
//! time), after the site's JavaScript has written files. 11ty builds once, so the later runs, and
//! the replay checks of every run, must not find those files: eleventy-img reports an image it
//! finds on disk without its `transform`. The build marks when its first run began; the runtime
//! hides from the site's JavaScript what was written from then until its own worker started.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

fn roots() -> MutexGuard<'static, HashMap<PathBuf, u128>> {
    static ROOTS: std::sync::LazyLock<Mutex<HashMap<PathBuf, u128>>> =
        std::sync::LazyLock::new(Default::default);
    ROOTS.lock().unwrap_or_else(|e| e.into_inner())
}

/// A build of `root` is being run again, until this is dropped.
#[must_use]
pub struct Rerun(PathBuf);

impl Rerun {
    /// `began_ms` is when the build's first run began, in milliseconds since the Unix epoch.
    pub fn new(root: &Path, began_ms: u128) -> Rerun {
        roots().insert(root.to_path_buf(), began_ms);
        Rerun(root.to_path_buf())
    }
}

impl Drop for Rerun {
    fn drop(&mut self) {
        roots().remove(&self.0);
    }
}

/// When the build of `root` that is being run again first began.
pub fn first_began(root: &Path) -> Option<u128> {
    roots().get(root).copied()
}
