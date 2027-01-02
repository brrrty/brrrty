//! Projects whose build leaves the order check out because only content changed since it last
//! passed.
//!
//! The command line decides that before a build starts (it keeps the record), and the build and the
//! runtime read it here, as they do [`crate::serial`]. What a build writes must be the same with
//! the check and without it, and some pages are written, or refused, by what the check finds:
//! a build that comes to one of those runs again with the check ([`needed`]), and one that ran it
//! says so ([`decided`]), so that no later build leaves it out.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::SystemTime;

/// What an `eleventy.after` handler reads that may follow the order of the pages.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unsure {
    /// The handler's number.
    pub handler: u64,
    /// The name it reads.
    pub name: String,
    /// Where the handler is written, as `file:line:column`; empty where Node can't say. `None` until
    /// it is looked up.
    pub place: Option<String>,
}

#[derive(Default)]
struct Build {
    /// It leaves the check out.
    skips: bool,
    /// It renders one page at a time from the start, for the check found that it has to.
    serial: bool,
    /// What the check found decided what the build writes.
    decided: bool,
    /// See [`refuse_late_reads`].
    late_refused: bool,
    /// It failed without the check, and is made again with it.
    failed: bool,
    /// See [`unsure_after`].
    unsure_after: Vec<Unsure>,
    /// See [`set_called`].
    called: Calls,
    /// Those of the last build that ran the check, where this one leaves it out.
    checked: Calls,
    /// See [`set_made`].
    made: BTreeSet<PathBuf>,
    /// See [`stamped`].
    stamps: HashSet<(PathBuf, Stamp)>,
    /// See [`keep_calls`].
    keeps: Option<Keeps>,
}

/// Where a build keeps what proven functions gave, for a later one that leaves the check out.
#[derive(Clone, Debug)]
pub struct Keeps {
    pub file: PathBuf,
    /// The record of the check that this build makes if it runs the check.
    pub new: u64,
    /// The record that says this build can leave the check out.
    pub old: Option<u64>,
    /// Writes the file whole or not at all; whether it did.
    pub write: fn(&Path, &[u8]) -> bool,
}

/// What [`kept_calls`] gives.
pub struct KeptCalls {
    pub file: PathBuf,
    /// The record that the answers belong to: those of another are not to be used.
    pub record: u64,
    /// The build may use the answers that are there. Else it only writes its own.
    pub reads: bool,
    pub write: fn(&Path, &[u8]) -> bool,
}

/// What a build's calls of the config's functions were.
#[derive(Clone, Default, PartialEq, Eq, Debug)]
pub struct Calls {
    /// The functions, by handle.
    pub functions: BTreeSet<u64>,
    /// What lists they gave, as the worker's fingerprints.
    pub lists: BTreeSet<String>,
}

/// What tells whether a file was written again: its time, in nanoseconds, and its size.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Stamp {
    pub modified: u128,
    pub size: u64,
}

impl Stamp {
    fn of(file: &Path) -> Option<Stamp> {
        let m = std::fs::symlink_metadata(file).ok()?;
        let since = m.modified().ok()?.duration_since(SystemTime::UNIX_EPOCH);
        Some(Stamp {
            modified: since.ok()?.as_nanos(),
            size: m.len(),
        })
    }
}

/// The files the site's code in the build's own Node wrote whole before anything it ran can have
/// read them, by their whole paths.
pub fn set_made(root: &Path, files: BTreeSet<PathBuf>) {
    builds().entry(key(root)).or_default().made = files;
}

/// How a Node of the build, its own or one of the check's, left files it wrote.
pub fn stamped(root: &Path, stamps: impl Iterator<Item = (PathBuf, Stamp)>) {
    let stamps: Vec<_> = stamps.collect();
    let mut builds = builds();
    builds.entry(key(root)).or_default().stamps.extend(stamps);
}

/// The files the build made from the site's others: written in this build before they were read
/// ([`set_made`]), by nothing outside it since ([`stamped`]), and not read by Brrrty.
pub fn made(root: &Path) -> BTreeSet<PathBuf> {
    let builds = builds();
    let Some(b) = builds.get(&key(root)) else {
        return BTreeSet::new();
    };
    let read = read_here();
    (b.made.iter())
        .filter(|f| {
            // Not by a path through a link.
            f.canonicalize().is_ok_and(|real| real == **f)
                && !read.contains(*f)
                && Stamp::of(f).is_some_and(|now| b.stamps.contains(&((*f).clone(), now)))
        })
        .cloned()
        .collect()
}

/// Files Brrrty read for a template or a script of its own, in any build of this process.
fn read_here() -> MutexGuard<'static, HashSet<PathBuf>> {
    static READ: std::sync::LazyLock<Mutex<HashSet<PathBuf>>> =
        std::sync::LazyLock::new(Default::default);
    READ.lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether a file's name is one [`made`] can give: the worker's `INDEX`.
fn may_be_index(file: &Path) -> bool {
    let ext = file.extension().map(|e| e.to_string_lossy().to_lowercase());
    ext.is_some_and(|e| matches!(&*e, "json" | "yaml" | "yml" | "toml" | "csv" | "txt"))
}

/// Brrrty itself reads `file`, maybe before the site's code writes it.
pub fn reads(file: &Path) {
    if may_be_index(file) {
        read_here().insert(key(file));
    }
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
/// time, so this build renders them so from the start. `unsure_after`: what it found of the
/// `eleventy.after` handlers ([`unsure_after`]). `checked`: its calls of the config's functions
/// ([`called`]), with the lists those gave.
pub fn skip(root: &Path, serial: bool, unsure_after: Vec<Unsure>, checked: Calls) {
    let key = key(root);
    if serial {
        crate::serial::request(root, crate::serial::Why::State);
        crate::serial::request(&key, crate::serial::Why::State);
    }
    let build = Build {
        skips: true,
        serial,
        unsure_after,
        checked,
        ..Build::default()
    };
    builds().insert(key, build);
}

/// The build keeps what proven functions gave. For after [`skip`], if that is called.
pub fn keep_calls(root: &Path, keeps: Keeps) {
    builds().entry(key(root)).or_default().keeps = Some(keeps);
}

/// Where what proven functions gave is kept, if anywhere. An answer follows from the site's code and
/// all that code follows from, and the record of the order check is what says that none of it changed.
/// So an answer belongs to one record, and only a build that leaves the check out for it uses it.
pub fn kept_calls(root: &Path) -> Option<KeptCalls> {
    let builds = builds();
    let build = builds.get(&key(root))?;
    let keeps = build.keeps.clone()?;
    let old = keeps.old.filter(|_| build.skips);
    Some(KeptCalls {
        file: keeps.file,
        record: old.unwrap_or(keeps.new),
        reads: old.is_some(),
        write: keeps.write,
    })
}

/// Whether the build leaves the check out.
pub fn skipped(root: &Path) -> bool {
    builds().get(&key(root)).is_some_and(|b| b.skips)
}

/// The build needs the check after all: it has to run again, as if nothing was known of the
/// project. `false` when it runs the check already.
pub fn needed(root: &Path) -> bool {
    let key = key(root);
    let build = {
        let mut builds = builds();
        let Some(b) = builds.get_mut(&key).filter(|b| b.skips) else {
            return false;
        };
        let keeps = b.keeps.clone();
        std::mem::replace(
            b,
            Build {
                keeps,
                ..Build::default()
            },
        )
    };
    if build.serial {
        crate::serial::clear(root);
        crate::serial::clear(&key);
    }
    true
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

/// The check found that a computed function reads another page's key once that page's own function
/// may be done (see [`crate::traps::LateReads::Steps`]). The build runs again and refuses such reads
/// by name, each on its page.
pub fn refuse_late_reads(root: &Path) {
    builds().entry(key(root)).or_default().late_refused = true;
}

/// Whether [`refuse_late_reads`] was called for the build.
pub fn late_reads_refused(root: &Path) -> bool {
    builds().get(&key(root)).is_some_and(|b| b.late_refused)
}

/// The build made these calls of the config's functions.
pub fn set_called(root: &Path, called: Calls) {
    builds().entry(key(root)).or_default().called = called;
}

/// What the build that last ran the check called of the config's functions, where this one leaves it
/// out: what any other function changes, or a list that isn't among those, no check has seen.
pub fn checked(root: &Path) -> Option<Calls> {
    let builds = builds();
    let build = builds.get(&key(root)).filter(|b| b.skips)?;
    Some(build.checked.clone())
}

/// What [`set_called`] was given, or for a build that leaves the check out, what the build that ran
/// it called: a build that only renders some pages again doesn't make all of those calls.
pub fn called(root: &Path) -> Calls {
    let builds = builds();
    let build = builds.get(&key(root));
    build.map_or_else(Calls::default, |b| {
        if b.skips { &b.checked } else { &b.called }.clone()
    })
}

/// What `eleventy.after` handlers read that the check, in this build or the last that ran it, found
/// may follow the order of the pages.
pub fn unsure_after(root: &Path) -> Vec<Unsure> {
    let builds = builds();
    let build = builds.get(&key(root));
    build.map(|b| b.unsure_after.clone()).unwrap_or_default()
}

/// The check found this ([`unsure_after`]), with the places already looked up.
pub fn set_unsure_after(root: &Path, of: Vec<Unsure>) {
    builds().entry(key(root)).or_default().unsure_after = of;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_build_that_needs_the_check_starts_over() {
        let root = Path::new("/order-check-test-root");
        assert!(!skipped(root) && !needed(root));
        let log = vec![Unsure {
            handler: 0,
            name: "log".to_string(),
            place: Some("eleventy.config.js:2:3".to_string()),
        }];
        let calls = |of: u64| Calls {
            functions: BTreeSet::from([of]),
            lists: BTreeSet::new(),
        };
        skip(root, true, log.clone(), calls(1));
        let keeps = Keeps {
            file: "calls".into(),
            new: 2,
            old: Some(1),
            write: |_, _| false,
        };
        keep_calls(root, keeps);
        let kept = || kept_calls(root).map(|k| (k.record, k.reads));
        assert_eq!(kept(), Some((1, true)));
        set_called(root, calls(2));
        assert_eq!(checked(root), Some(calls(1)));
        assert_eq!(called(root), calls(1));
        assert_eq!(unsure_after(root), log);
        assert!(skipped(root));
        assert!(crate::serial::requested(root));
        assert!(needed(root));
        assert_eq!(kept(), Some((2, false)));
        assert!(!skipped(root) && !crate::serial::requested(root));
        assert!(!needed(root));
        decided(root);
        assert!(was_decided(root));
        assert_eq!(checked(root), None);
        set_called(root, calls(3));
        assert_eq!(called(root), calls(3));
        begin(root);
        assert!(!was_decided(root) && !failed(root) && !failed_without(root));
        assert!(unsure_after(root).is_empty());
        skip(root, false, Vec::new(), Calls::default());
        assert!(failed(root) && !skipped(root) && failed_without(root));
        begin(root);
        assert!(!failed_without(root));
    }
}
