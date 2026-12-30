//! Projects where a Liquid tag has written to an object in a page's data.
//!
//! Following such a write means noting what every render reads, which costs time on every read
//! (brrrty#1398). So a build doesn't, until a tag writes: then the runtime asks for the build to be
//! run again and records the project here.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

fn roots() -> MutexGuard<'static, HashSet<PathBuf>> {
    static ROOTS: std::sync::LazyLock<Mutex<HashSet<PathBuf>>> =
        std::sync::LazyLock::new(Default::default);
    ROOTS.lock().unwrap_or_else(|e| e.into_inner())
}

/// The project's next builds follow what tags write.
pub fn request(root: &Path) {
    roots().insert(root.to_path_buf());
}

/// Whether the project's builds follow what tags write.
pub fn requested(root: &Path) -> bool {
    roots().contains(root)
}
