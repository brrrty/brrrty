//! Which sites' workers note what the site's code writes, and where (`brrrty serve`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

static LOGS: LazyLock<Mutex<HashMap<PathBuf, PathBuf>>> = LazyLock::new(Default::default);

fn key(root: &Path) -> PathBuf {
    root.canonicalize().unwrap_or_else(|_| root.to_path_buf())
}

/// Have every worker started for the project folder `root` from now on note the files the
/// site's code writes in `log`; `None` to stop.
pub fn log_writes(root: &Path, log: Option<&Path>) {
    let mut logs = LOGS.lock().unwrap_or_else(|e| e.into_inner());
    match log {
        Some(log) => logs.insert(key(root), log.to_path_buf()),
        None => logs.remove(&key(root)),
    };
}

pub(crate) fn of(root: &Path) -> Option<PathBuf> {
    let logs = LOGS.lock().unwrap_or_else(|e| e.into_inner());
    logs.get(&key(root)).cloned()
}
