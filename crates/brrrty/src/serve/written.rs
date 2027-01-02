//! What the site's own JavaScript wrote during the last build, and whether that changed anything.
//! A rebuild writes it again, so taking every such write for an edit rebuilds without end.

use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// The log's name in the staging folder.
pub const LOG: &str = "writes.jsonl";

/// How the build left a path it wrote.
#[derive(Debug)]
struct Left {
    state: State,
    /// Whether that is something else than before the build, which the build may have missed: it
    /// may have read the file, or listed its folder, before the write.
    changed: bool,
}

#[derive(Debug, PartialEq)]
enum State {
    /// A file, with its modification time (nanoseconds since 1970) and size just after.
    File(u128, u64),
    Folder,
    Gone,
}

/// What a path was before the build's first write to it.
#[derive(Debug, PartialEq)]
enum Before {
    Missing,
    Folder,
    /// A file's size and SHA-256.
    File(u64, String),
    Unknown,
}

/// See the module.
#[derive(Debug, Default)]
pub struct Written(HashMap<PathBuf, Left>);

impl Written {
    /// Read the log the build's workers wrote (see `noteWrites` in the worker).
    pub fn read(log: &Path) -> Written {
        let mut paths: HashMap<PathBuf, (Before, Option<State>)> = HashMap::new();
        for line in fs::read_to_string(log).unwrap_or_default().lines() {
            let Ok(line) = serde_json::from_str::<Vec<String>>(line) else {
                continue;
            };
            let [what, path, rest @ ..] = line.as_slice() else {
                continue;
            };
            let path = real(Path::new(path));
            let state = match (what.as_str(), rest) {
                // Only the first counts: later ones are of what the build itself wrote.
                ("before", rest) => {
                    paths.entry(path).or_insert_with(|| {
                        let before = match rest {
                            [] => Before::Folder,
                            [len, hash] => len
                                .parse()
                                .map_or(Before::Unknown, |len| Before::File(len, hash.clone())),
                            _ => Before::Unknown,
                        };
                        (before, None)
                    });
                    continue;
                }
                ("file", [time, len]) => match (time.parse(), len.parse()) {
                    (Ok(time), Ok(len)) => State::File(time, len),
                    _ => continue,
                },
                ("folder", []) => State::Folder,
                ("gone", []) => State::Gone,
                _ => continue,
            };
            // What was there is noted first, so nothing was.
            paths.entry(path).or_insert((Before::Missing, None)).1 = Some(state);
        }
        let left = paths.into_iter().filter_map(|(path, (before, state))| {
            let state = state?;
            let changed = match (&before, &state) {
                (Before::Missing, State::Gone) | (Before::Folder, State::Folder) => false,
                // What is in it says so: see `changed`.
                (Before::Missing, State::Folder) => false,
                (Before::File(was, hash), State::File(_, len)) => {
                    was != len || hash_of(&path).as_ref() != Some(hash)
                }
                _ => true,
            };
            Some((path, Left { state, changed }))
        });
        Written(left.collect())
    }

    /// Add what the build before this one wrote and this one didn't. This one started after
    /// those writes, so it saw them, and events for them that come late mean nothing new.
    pub fn after(mut self, last: Written) -> Written {
        for (path, left) in last.0 {
            self.0.entry(path).or_insert(Left {
                changed: false,
                ..left
            });
        }
        self
    }

    /// Whether the build changed `p`, or anything in it; `None` when `p` isn't as the build left
    /// it, or the build never wrote it, so the change is someone else's.
    pub fn changed(&self, p: &Path) -> Option<bool> {
        let left = self.0.get(p)?;
        let now = match fs::metadata(p) {
            Ok(m) if m.is_dir() => State::Folder,
            Ok(m) => {
                let time = m.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
                State::File(time.as_nanos(), m.len())
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => State::Gone,
            Err(_) => return None,
        };
        if now != left.state {
            return None;
        }
        let mut changed = left.changed;
        if now == State::Folder {
            for entry in fs::read_dir(p).ok()? {
                changed |= self.changed(&entry.ok()?.path())?;
            }
        }
        Some(changed)
    }
}

/// The SHA-256 of a file; `None` for what isn't one by now, as reading a pipe may wait forever.
fn hash_of(file: &Path) -> Option<String> {
    if !fs::metadata(file).ok()?.is_file() {
        return None;
    }
    let mut hasher = Sha256::new();
    let mut file = io::BufReader::with_capacity(1 << 16, fs::File::open(file).ok()?);
    loop {
        let bytes = io::BufRead::fill_buf(&mut file).ok()?;
        if bytes.is_empty() {
            break;
        }
        hasher.update(bytes);
        let n = bytes.len();
        io::BufRead::consume(&mut file, n);
    }
    let mut hex = String::new();
    for byte in hasher.finalize() {
        let _ = write!(hex, "{byte:02x}");
    }
    Some(hex)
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
