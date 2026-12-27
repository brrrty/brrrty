//! The output, written while the order check runs.
//!
//! Nothing may be in the output folder before the check has passed: a build it stops writes
//! nothing. Writing the pages and copying the passthrough files takes seconds on a large site, so
//! they go meanwhile into a folder outside the project, where neither the site's functions, which
//! the check runs again, nor a tool sees them, and that folder is renamed to the output folder
//! once the check has passed.
//!
//! That is only the same as writing there when there is no output folder yet, and when nothing
//! gives a file made in the project something one moved there lacks ([`moved_is_made`]). And the
//! check may write a file that is copied, so a copy counts only when its source is what it was
//! ([`Staged::place`]). In every other case the build writes the output after the check, as ever.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

use brrrty_js::rerun::Spare;
use rayon::prelude::*;

use crate::build::content_hash;
use crate::options::BuildOptions;
use crate::passthrough::{PassthroughResult, copy_passthrough_avoiding};

/// A page to write.
pub(crate) struct StagedPage<'a> {
    /// Its path in the output folder.
    pub rel: &'a Path,
    pub html: &'a str,
    /// Its template, for what is said of a file copied to the same path.
    pub template: PathBuf,
}

/// The whole output, in a folder of its own.
pub(crate) struct Staged<'a> {
    /// The build's options, writing to that folder.
    opts: BuildOptions,
    copies: &'a [PathBuf],
    /// The pages, by the path they were written to, with their templates.
    pages: HashMap<PathBuf, PathBuf>,
    /// The hash of each page, in the order they were given.
    hashes: Vec<u64>,
    passthrough: PassthroughResult,
    /// Just before the first copy.
    started: SystemTime,
    site: PathBuf,
    _spare: Spare,
}

/// How far a file's time may be behind the clock: Linux gives files the time of its last tick.
const TICK: Duration = Duration::from_millis(20);

impl<'a> Staged<'a> {
    /// Write `pages` and copy the passthrough files. `None` when the output has to be written in
    /// place, or something went wrong that writing it there will report, or `stop` was set.
    pub fn write(
        opts: &BuildOptions,
        root: &Path,
        out: &Path,
        pages: &[StagedPage<'_>],
        copies: &'a [PathBuf],
        stop: &AtomicBool,
    ) -> Option<Staged<'a>> {
        if fs::symlink_metadata(out).is_ok() {
            return None;
        }
        let parent = out.ancestors().skip(1).find(|p| p.exists())?;
        let spare = Spare::new(root, |dir| moved_is_made(dir, parent))?;
        let mut opts = opts.clone();
        opts.write_to = Some(spare.dir().join("site"));
        let site = opts.write_dir().ok()?;
        fs::create_dir(&site).ok()?;
        let hashes: Option<Vec<u64>> = crate::io_threads::install(|| {
            pages
                .par_iter()
                .map(|p| {
                    if stop.load(Ordering::Relaxed) {
                        return None;
                    }
                    let dest = site.join(p.rel);
                    fs::create_dir_all(dest.parent()?).ok()?;
                    fs::write(&dest, p.html).ok()?;
                    Some(content_hash(p.html.as_bytes()))
                })
                .collect()
        });
        let pages = pages
            .iter()
            .map(|p| (site.join(p.rel), p.template.clone()))
            .collect();
        let hashes = hashes?;
        let started = SystemTime::now();
        let passthrough = copy_passthrough_avoiding(&opts, copies, &pages, false);
        // Every problem is reported by the copy into the output folder itself, which it names.
        passthrough.problems.is_empty().then_some(Staged {
            opts,
            copies,
            pages,
            hashes,
            passthrough,
            started,
            site,
            _spare: spare,
        })
    }

    /// The check has passed: make this the output folder. `None`, with nothing changed, when it
    /// isn't what would be written now.
    pub fn place(self, out: &Path) -> Option<(Vec<u64>, PassthroughResult)> {
        // A file that wasn't there for a moment has no copy.
        let now = copy_passthrough_avoiding(&self.opts, self.copies, &self.pages, true);
        if now.planned != self.passthrough.planned || !now.problems.is_empty() {
            return None;
        }
        let since = self.started.checked_sub(TICK)?;
        if !now
            .planned
            .par_iter()
            .all(|(source, copy)| unchanged(source, copy, since))
        {
            return None;
        }
        if fs::symlink_metadata(out).is_ok() {
            return None;
        }
        fs::create_dir_all(out.parent()?).ok()?;
        fs::rename(&self.site, out).ok()?;
        Some((self.hashes, self.passthrough))
    }
}

/// Whether `source` is as it was when `copy`, which has its times, was made of it: not touched
/// since `since`, in any way.
#[cfg(target_os = "linux")]
fn unchanged(source: &Path, copy: &Path, since: SystemTime) -> bool {
    use std::os::unix::fs::MetadataExt;
    let (Ok(s), Ok(c)) = (fs::metadata(source), fs::metadata(copy)) else {
        return false;
    };
    let Ok(since) = since.duration_since(SystemTime::UNIX_EPOCH) else {
        return false;
    };
    let touched = (s.ctime(), s.ctime_nsec());
    let since = (since.as_secs() as i64, i64::from(since.subsec_nanos()));
    touched < since && s.len() == c.len() && s.modified().ok() == c.modified().ok()
}

/// Whether a folder made in `dir` and moved to `parent` is as one made there: on the same
/// filesystem, with no group, access list or security label that a new file takes from `parent`.
#[cfg(target_os = "linux")]
fn moved_is_made(dir: &Path, parent: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::MetadataExt;
    let (Ok(d), Ok(p)) = (fs::metadata(dir), fs::metadata(parent)) else {
        return false;
    };
    let hands_on = |m: &fs::Metadata| m.mode() & 0o2000 != 0;
    if d.dev() != p.dev() || hands_on(&d) || hands_on(&p) {
        return false;
    }
    if Path::new("/sys/fs/selinux/enforce").exists() {
        return false;
    }
    [dir, parent].iter().all(|folder| {
        let Ok(path) = std::ffi::CString::new(folder.as_os_str().as_bytes()) else {
            return false;
        };
        let name = c"system.posix_acl_default";
        // SAFETY: both strings end in NUL, and with a size of 0 nothing is written.
        let size = unsafe { libc::getxattr(path.as_ptr(), name.as_ptr(), std::ptr::null_mut(), 0) };
        size <= 0
    })
}

/// Windows and macOS give a new file access lists (and macOS a group) of the folder it is made
/// in, and the build doesn't look at them.
#[cfg(not(target_os = "linux"))]
fn moved_is_made(_: &Path, _: &Path) -> bool {
    false
}

#[cfg(not(target_os = "linux"))]
fn unchanged(_: &Path, _: &Path, _: SystemTime) -> bool {
    false
}
