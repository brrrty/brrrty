//! Projects whose pages must render one after another, in input path order.
//!
//! 11ty renders pages one at a time in an order of its own, so a function in
//! the site's JavaScript that keeps state between calls (a memoizing filter)
//! gives the pages 11ty gives only if Brrrty's calls come in the same
//! order. Brrrty renders in parallel, so when the replay check finds a
//! call's result depends on the calls before it, the runtime asks for the
//! build to run again with the render threads reduced to one, and records
//! the project here; the build and the runtime both read it.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

fn roots() -> MutexGuard<'static, HashSet<PathBuf>> {
    static ROOTS: std::sync::LazyLock<Mutex<HashSet<PathBuf>>> =
        std::sync::LazyLock::new(Default::default);
    ROOTS.lock().unwrap_or_else(|e| e.into_inner())
}

/// The project's next build renders serially.
pub fn request(root: &Path) {
    roots().insert(root.to_path_buf());
}

/// Whether the project's builds render serially.
pub fn requested(root: &Path) -> bool {
    roots().contains(root)
}

/// The project goes back to rendering in parallel.
pub fn clear(root: &Path) {
    roots().remove(root);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_requested_root_stays_until_cleared() {
        let root = Path::new("/serial-test-root");
        assert!(!requested(root));
        request(root);
        assert!(requested(root));
        clear(root);
        assert!(!requested(root));
    }
}
