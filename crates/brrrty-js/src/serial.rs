//! Projects whose pages must render one after another, in input path order.
//!
//! 11ty renders pages one at a time in an order of its own, so a function in
//! the site's JavaScript that keeps state between calls (a memoizing filter)
//! gives the pages 11ty gives only if Brrrty's calls come in the same
//! order. Brrrty renders in parallel, so when the replay check finds a
//! call's result depends on the calls before it, the runtime asks for the
//! build to run again with the render threads reduced to one, and records
//! the project here; the build and the runtime both read it.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

/// Why a project's pages render one after another.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Why {
    /// A function's result depends on the calls before it: one more call would change what the later
    /// ones give.
    State,
    /// The corpus harness seeds the random numbers, and each call draws the next one. No function is
    /// known to keep anything, and the check of the serial build refuses one that does.
    SeededDraws,
}

fn roots() -> MutexGuard<'static, HashMap<PathBuf, Why>> {
    static ROOTS: std::sync::LazyLock<Mutex<HashMap<PathBuf, Why>>> =
        std::sync::LazyLock::new(Default::default);
    ROOTS.lock().unwrap_or_else(|e| e.into_inner())
}

/// The project's next build renders serially. Once that is for [`Why::State`], it stays so.
pub fn request(root: &Path, why: Why) {
    let mut roots = roots();
    let known = roots.entry(root.to_path_buf()).or_insert(why);
    if why == Why::State {
        *known = why;
    }
}

/// Whether the project's builds render serially.
pub fn requested(root: &Path) -> bool {
    roots().contains_key(root)
}

/// Whether a function of the project is known to keep state between calls.
pub fn keeps_state(root: &Path) -> bool {
    roots().get(root) == Some(&Why::State)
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
        request(root, Why::SeededDraws);
        assert!(requested(root) && !keeps_state(root));
        request(root, Why::State);
        request(root, Why::SeededDraws);
        assert!(requested(root) && keeps_state(root));
        clear(root);
        assert!(!requested(root) && !keeps_state(root));
    }
}
