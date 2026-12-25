//! Stopping `brrrty doctor --verify` on Ctrl-C or SIGTERM, and what to undo when it ends.
//! Every stop also kills the JavaScript data worker (see [`brrrty_node::stop_all`]).
//!
//! The work is split so no order of events can leak anything:
//!
//! - The signal thread only marks the process as stopping and kills the child's process
//!   group, if one is running, both under one lock. It never prints, removes files or exits.
//! - A child is spawned under the same lock, and only when no stop is in progress, so a
//!   signal either finds the child registered and kills it, or comes first and the child is
//!   never started.
//! - The main thread owns everything else. It asks [`stopping`] between its steps and, when
//!   a signal came, drops its [`TempFolder`]s (which removes them), says so and exits.
//!
//! The panic handler calls [`run`], which kills the child and removes the folders, since a
//! panic ends the process before any destructor runs.

use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::Mutex;

/// Whether a stop is in progress, and the child process group that is running.
#[derive(Default)]
struct State {
    /// The first signal received, or 0.
    stopping: i32,
    child: Option<u32>,
}

static STATE: Mutex<State> = Mutex::new(State {
    stopping: 0,
    child: None,
});
static FOLDERS: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// A temporary folder that is removed when it is dropped, and by [`run`] after a panic.
pub struct TempFolder(Option<tempfile::TempDir>);

impl TempFolder {
    /// A new folder in the system temp folder whose name starts with `prefix`.
    pub fn new(prefix: &str) -> io::Result<TempFolder> {
        let dir = tempfile::Builder::new().prefix(prefix).tempdir()?;
        lock(&FOLDERS).push(dir.path().to_path_buf());
        Ok(TempFolder(Some(dir)))
    }

    pub fn path(&self) -> &Path {
        self.0.as_ref().map_or(Path::new(""), |d| d.path())
    }
}

impl Drop for TempFolder {
    fn drop(&mut self) {
        if let Some(dir) = self.0.take() {
            let path = dir.path().to_path_buf();
            drop(dir);
            lock(&FOLDERS).retain(|p| *p != path);
        }
    }
}

/// Removes, when dropped, what a run added that can only be the run's own, and nothing else:
///
/// - a folder that was not there before, at any depth, with what is in it;
/// - a new file directly in one of the `file_dirs` (`.cache`, the output folder).
///
/// A new file anywhere else is never removed, since a person may have saved it while the run
/// went on. Neither is anything in a folder that could not be listed at the start (its
/// contents were unknown, not empty), or at or under `keep`. `node_modules` and `.git` are
/// never looked into.
pub struct NewFilesGuard {
    dir: PathBuf,
    keep: Option<PathBuf>,
    file_dirs: Vec<PathBuf>,
    before: Option<Listed>,
}

/// What was there at the start: every path, and the folders whose listing was complete.
struct Listed {
    paths: std::collections::HashSet<PathBuf>,
    complete: std::collections::HashSet<PathBuf>,
}

/// Folders that are neither walked nor swept.
fn is_skipped(name: &std::ffi::OsStr) -> bool {
    name == "node_modules" || name == ".git" || brrrty_js::rerun::is_folder(name)
}

/// Every path under `dir`, relative to it. A folder whose listing fails in any way is left
/// out of `complete`, so it is never swept.
fn tree(dir: &Path) -> Option<Listed> {
    fn walk(base: &Path, at: &Path, out: &mut Listed) {
        let Ok(entries) = std::fs::read_dir(at) else {
            return;
        };
        let mut whole = true;
        let mut subs = Vec::new();
        for e in entries {
            let Ok(e) = e else {
                whole = false;
                continue;
            };
            let p = e.path();
            if is_skipped(&e.file_name()) {
                continue;
            }
            if let Ok(rel) = p.strip_prefix(base) {
                out.paths.insert(rel.to_path_buf());
            }
            match e.file_type() {
                Ok(t) if t.is_dir() => subs.push(p),
                Ok(_) => {}
                Err(_) => whole = false,
            }
        }
        if whole && let Ok(rel) = at.strip_prefix(base) {
            out.complete.insert(rel.to_path_buf());
        }
        for p in subs {
            walk(base, &p, out);
        }
    }
    if !dir.is_dir() {
        return None;
    }
    let mut out = Listed {
        paths: Default::default(),
        complete: Default::default(),
    };
    walk(dir, dir, &mut out);
    Some(out)
}

impl NewFilesGuard {
    /// `file_dirs` are the folders where a new file is the run's own.
    pub fn new(dir: PathBuf, keep: Option<PathBuf>, file_dirs: Vec<PathBuf>) -> NewFilesGuard {
        let before = tree(&dir);
        NewFilesGuard {
            dir,
            keep,
            file_dirs,
            before,
        }
    }

    /// Also remove new files directly in `dir`.
    pub fn also_files_in(&mut self, dir: PathBuf) {
        self.file_dirs.push(dir);
    }
}

impl Drop for NewFilesGuard {
    fn drop(&mut self) {
        // A root that could not be listed at the start is unknown, not new: remove nothing.
        let Some(before) = &self.before else {
            return;
        };
        fn sweep(g: &NewFilesGuard, before: &Listed, at: &Path) {
            let Ok(rel_at) = at.strip_prefix(&g.dir) else {
                return;
            };
            // A folder that was not listed whole at the start is not ours to sweep.
            if !before.complete.contains(rel_at) {
                return;
            }
            let Ok(entries) = std::fs::read_dir(at) else {
                return;
            };
            let files_ours = g.file_dirs.iter().any(|d| d == at);
            for e in entries.flatten() {
                let p = e.path();
                let Ok(rel) = p.strip_prefix(&g.dir) else {
                    continue;
                };
                if is_skipped(&e.file_name()) || g.keep.as_ref().is_some_and(|k| p.starts_with(k)) {
                    continue;
                }
                let is_dir = e.file_type().is_ok_and(|t| t.is_dir());
                if before.paths.contains(rel) {
                    if is_dir {
                        sweep(g, before, &p);
                    }
                } else if is_dir {
                    let _ = std::fs::remove_dir_all(&p);
                } else if files_ours {
                    let _ = std::fs::remove_file(&p);
                }
            }
        }
        sweep(self, before, &self.dir);
    }
}

#[cfg(unix)]
fn kill_group(pid: u32) {
    if let Ok(pid) = i32::try_from(pid) {
        // SAFETY: killpg only sends a signal; the group is the child's own.
        unsafe {
            libc::killpg(pid, libc::SIGKILL);
        }
    }
}

#[cfg(not(unix))]
fn kill_group(_pid: u32) {}

/// What the signal thread does on Ctrl-C or SIGTERM: mark the process as stopping and kill
/// the running child's process group.
pub fn signal(sig: i32) {
    brrrty_node::stop_all();
    let mut s = lock(&STATE);
    if s.stopping == 0 {
        s.stopping = sig;
    }
    if let Some(pid) = s.child {
        kill_group(pid);
    }
}

/// The signal stopping the process, if one came.
pub fn stopping() -> Option<i32> {
    match lock(&STATE).stopping {
        0 => None,
        sig => Some(sig),
    }
}

/// Catch Ctrl-C and SIGTERM for the rest of the run, calling [`signal`] for each. Does
/// nothing outside Unix.
pub fn install_signals() -> io::Result<()> {
    #[cfg(unix)]
    {
        use signal_hook::consts::{SIGINT, SIGTERM};
        let mut signals = signal_hook::iterator::Signals::new([SIGINT, SIGTERM])?;
        std::thread::Builder::new()
            .name("brrrty-signals".into())
            .spawn(move || {
                for sig in signals.forever() {
                    signal(sig);
                }
            })?;
    }
    Ok(())
}

/// For a build: on Ctrl-C, SIGTERM, SIGHUP or SIGQUIT, stop the JavaScript data worker,
/// then end as the signal would. The worker leads a process group of its own, which a
/// terminal's signals don't reach. Does nothing outside Unix.
pub fn stop_workers_on_signals() -> io::Result<()> {
    #[cfg(unix)]
    {
        use signal_hook::consts::{SIGHUP, SIGINT, SIGQUIT, SIGTERM};
        stop_workers_on(&[SIGINT, SIGTERM, SIGHUP, SIGQUIT])?;
    }
    Ok(())
}

/// [`stop_workers_on_signals`] for SIGHUP and SIGQUIT only, where Ctrl-C and SIGTERM have
/// a handler of their own (`serve`, `doctor --verify`) that stops the worker too.
pub fn stop_workers_on_hangup() -> io::Result<()> {
    #[cfg(unix)]
    {
        use signal_hook::consts::{SIGHUP, SIGQUIT};
        stop_workers_on(&[SIGHUP, SIGQUIT])?;
    }
    Ok(())
}

#[cfg(unix)]
fn stop_workers_on(signals: &[i32]) -> io::Result<()> {
    // A signal the process was started ignoring (`brrrty build &` in a script) stays
    // ignored.
    let caught: Vec<i32> = signals.iter().copied().filter(|s| !ignored(*s)).collect();
    if caught.is_empty() {
        return Ok(());
    }
    let mut signals = signal_hook::iterator::Signals::new(caught)?;
    std::thread::Builder::new()
        .name("brrrty-signals".into())
        .spawn(move || {
            if let Some(sig) = signals.forever().next() {
                brrrty_node::stop_all();
                let _ = signal_hook::low_level::emulate_default_handler(sig);
                std::process::exit(128 + sig);
            }
        })?;
    Ok(())
}

/// Whether `sig` is ignored now, as a shell leaves SIGINT for a background job.
#[cfg(unix)]
pub fn ignored(sig: i32) -> bool {
    // SAFETY: a null new action only reads the current one into `old`.
    unsafe {
        let mut old: libc::sigaction = std::mem::zeroed();
        libc::sigaction(sig, std::ptr::null(), &mut old) == 0 && old.sa_sigaction == libc::SIG_IGN
    }
}

/// Start `cmd` as the child a signal kills, unless a stop is in progress: then `Ok(None)`,
/// and nothing is started. Call [`child_done`] once it has ended.
pub fn spawn(cmd: &mut Command) -> io::Result<Option<Child>> {
    let mut s = lock(&STATE);
    if s.stopping != 0 {
        return Ok(None);
    }
    let child = cmd.spawn()?;
    s.child = Some(child.id());
    Ok(Some(child))
}

/// The child started by [`spawn`] has ended.
pub fn child_done() {
    lock(&STATE).child = None;
}

/// Kill the child and remove the temporary folders: for the panic handler, which ends the
/// process before destructors run.
pub fn run() {
    brrrty_node::stop_all();
    if let Some(pid) = lock(&STATE).child.take() {
        kill_group(pid);
    }
    for path in lock(&FOLDERS).drain(..) {
        let _ = std::fs::remove_dir_all(path);
    }
}
