//! What the site's own JavaScript wrote during the last build, so the events for it start no
//! rebuild: that build would write it again, without end.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// The log's name in the staging folder.
pub const LOG: &str = "writes.jsonl";

/// See the module.
#[derive(Debug, Default)]
pub struct Written {
    /// Each file written, with its modification time (nanoseconds since 1970) and size just
    /// after.
    files: HashMap<PathBuf, (u128, u64)>,
    /// The folders made, or moved or copied into place.
    folders: HashSet<PathBuf>,
    removed: HashSet<PathBuf>,
}

impl Written {
    /// Read the log the build's workers wrote.
    pub fn read(log: &Path) -> Written {
        let mut written = Written::default();
        for line in fs::read_to_string(log).unwrap_or_default().lines() {
            let Ok(line) = serde_json::from_str::<Vec<String>>(line) else {
                continue;
            };
            let [what, path, rest @ ..] = line.as_slice() else {
                continue;
            };
            let path = real(Path::new(path));
            match (what.as_str(), rest) {
                ("w", [time, len]) => {
                    if let (Ok(time), Ok(len)) = (time.parse(), len.parse()) {
                        written.removed.remove(&path);
                        written.files.insert(path, (time, len));
                    }
                }
                ("d", []) => {
                    written.removed.remove(&path);
                    written.folders.insert(path);
                }
                ("r", []) => {
                    written.files.remove(&path);
                    written.folders.remove(&path);
                    written.removed.insert(path);
                }
                _ => {}
            }
        }
        written
    }

    /// Whether `p` is still as the build left it: a file not saved since, a folder holding
    /// only such files, or something the build removed that is still gone.
    pub fn left_as_is(&self, p: &Path) -> bool {
        let m = match fs::metadata(p) {
            Ok(m) => m,
            Err(e) => return e.kind() == io::ErrorKind::NotFound && self.removed.contains(p),
        };
        if m.is_dir() {
            return self.folders.contains(p)
                && fs::read_dir(p)
                    .is_ok_and(|mut all| all.all(|e| e.is_ok_and(|e| self.left_as_is(&e.path()))));
        }
        let time = m
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok());
        time.is_some_and(|t| self.files.get(p) == Some(&(t.as_nanos(), m.len())))
    }
}

/// `p` as the watcher names it: its folder resolved, as far as that is there.
fn real(p: &Path) -> PathBuf {
    let (Some(parent), Some(name)) = (p.parent(), p.file_name()) else {
        return p.to_path_buf();
    };
    match parent.canonicalize() {
        Ok(parent) => parent.join(name),
        Err(_) => real(parent).join(name),
    }
}
