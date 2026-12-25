//! Builds that are run again.
//!
//! The runtime may ask for a build to run again (walking the data files' values, or one page at a
//! time) after the site's JavaScript, or a tool it started, has written files. 11ty builds once,
//! so the later run must not find them: eleventy-img reports an image it finds on disk without its
//! `transform`, and Tailwind's CLI leaves a file alone that it wouldn't change. No list of who
//! wrote what can be had (image libraries and tools write by themselves), so a run again starts
//! from the files the first run began with: [`begin`] lists the project's files, [`again`] moves
//! what is new since out of the way, and [`settle`] (or [`end`], for a build that stops early) puts
//! back, as it was, each file that no later run made.
//!
//! What was there when the first run began is never touched, and outside the output folder
//! nothing is deleted that isn't there again: a file someone saves while the first run goes on is
//! only away for the later run.
//! Files are renamed within the project (into [`FOLDER`]), so they keep their contents, times and
//! identity. A process that is killed leaves that folder; the next build puts its files back.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, MutexGuard};

/// The folder in the project that holds the files moved out of the way, while a build runs again.
pub const FOLDER: &str = ".brrrty-rerun";

/// Inside [`FOLDER`]: tools, Brrrty and 11ty look for a site's files everywhere but here.
const INNER: &str = "node_modules";

/// The file in a process's folder that it holds locked while it runs.
const LOCK: &str = "lock";

/// Neither listed nor moved, wherever they are: packages, git's files, what a library keeps
/// between builds (eleventy-fetch's `.cache`), and Brrrty's own folders.
fn skipped(name: &std::ffi::OsStr) -> bool {
    [INNER, ".git", ".cache", ".brrrty-serve", FOLDER]
        .iter()
        .any(|n| name == *n)
}

/// A build's files.
struct Files {
    root: PathBuf,
    /// Every path when the first run began.
    before: HashSet<PathBuf>,
    /// The folders whose listing was complete: in any other, what is new isn't known.
    complete: HashSet<PathBuf>,
    aside: Option<Aside>,
}

/// The files moved out of the way.
struct Aside {
    dir: PathBuf,
    /// How many times files were moved: each time has a numbered folder in `dir`.
    times: usize,
    _lock: File,
}

static BUILDS: LazyLock<Mutex<HashMap<PathBuf, Files>>> = LazyLock::new(Default::default);

fn builds() -> MutexGuard<'static, HashMap<PathBuf, Files>> {
    BUILDS.lock().unwrap_or_else(|e| e.into_inner())
}

/// A build of `root` is about to run the site's JavaScript for the first time.
pub fn begin(root: &Path) {
    let mut builds = builds();
    if let Some(mut old) = builds.remove(root) {
        old.put_back();
    }
    recover(root);
    builds.insert(root.to_path_buf(), Files::list(root));
}

/// [`begin`], unless this build began already (its config ran).
pub fn begin_once(root: &Path) {
    if !builds().contains_key(root) {
        begin(root);
    }
}

/// The build of `root` is about to run again.
pub fn again(root: &Path) {
    if let Some(files) = builds().get_mut(root) {
        files.move_aside();
    }
}

/// Put back what was moved. The build may still run again.
pub fn put_back(root: &Path) {
    if let Some(files) = builds().get_mut(root) {
        files.put_back();
    }
}

/// The last run of the build of `root` has made its files, and only the `eleventy.after` handlers
/// are left: put back what it didn't make again, so what they remove stays removed. Except in
/// `outputs`, the folders the build writes to: what only an earlier run wrote there isn't part of
/// the site, and is deleted.
pub fn settle(root: &Path, outputs: &[&Path]) {
    if let Some(files) = builds().get_mut(root) {
        if let Some(aside) = &files.aside {
            for rel in outputs.iter().filter_map(|o| o.strip_prefix(root).ok()) {
                // The project itself is never an output folder.
                if rel.as_os_str().is_empty() {
                    continue;
                }
                for n in 1..=aside.times {
                    let _ = fs::remove_dir_all(aside.dir.join(n.to_string()).join(rel));
                }
            }
        }
        files.put_back();
    }
}

/// The build of `root` is over.
pub fn end(root: &Path) {
    if let Some(mut files) = builds().remove(root) {
        files.put_back();
    }
}

/// The process is about to end: put back the files of every build. For a signal or a panic, so it
/// waits no longer than a second for files being moved: the thread that panicked may be the one
/// moving them. (The next build then puts them back.)
pub fn end_all() {
    for _ in 0..100 {
        match BUILDS.try_lock() {
            Ok(mut builds) => {
                for (_, mut files) in builds.drain() {
                    files.put_back();
                }
                return;
            }
            Err(_) => std::thread::sleep(std::time::Duration::from_millis(10)),
        }
    }
}

impl Files {
    fn list(root: &Path) -> Files {
        let mut files = Files {
            root: root.to_path_buf(),
            before: HashSet::new(),
            complete: HashSet::new(),
            aside: None,
        };
        files.list_folder(root);
        files
    }

    fn list_folder(&mut self, dir: &Path) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        let mut complete = true;
        for e in entries {
            let Ok(e) = e else {
                complete = false;
                continue;
            };
            if skipped(&e.file_name()) {
                continue;
            }
            let path = e.path();
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                self.list_folder(&path);
            }
            self.before.insert(path);
        }
        if complete {
            self.complete.insert(dir.to_path_buf());
        }
    }

    fn move_aside(&mut self) {
        let mut new = Vec::new();
        self.find_new(&self.root, &mut new);
        if new.is_empty() {
            return;
        }
        if self.aside.is_none() {
            self.aside = Aside::new(&self.root);
        }
        // With nowhere to move them, the files stay, as they do where one can't be moved.
        let Some(aside) = &mut self.aside else {
            return;
        };
        aside.times += 1;
        let to = aside.dir.join(aside.times.to_string());
        for path in new {
            if let Ok(rel) = path.strip_prefix(&self.root) {
                move_new(&path, &to.join(rel));
            }
        }
    }

    /// What wasn't there when the first run began; of a new folder, only the folder.
    fn find_new(&self, dir: &Path, new: &mut Vec<PathBuf>) {
        if !self.complete.contains(dir) {
            return;
        }
        for e in fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = e.path();
            if skipped(&e.file_name()) {
                continue;
            }
            if !self.before.contains(&path) {
                new.push(path);
            } else if e.file_type().is_ok_and(|t| t.is_dir()) {
                self.find_new(&path, new);
            }
        }
    }

    fn put_back(&mut self) {
        if let Some(aside) = self.aside.take() {
            restore(&aside.dir, &self.root);
            remove_folder(&self.root);
        }
    }
}

impl Aside {
    fn new(root: &Path) -> Option<Aside> {
        let base = root.join(FOLDER).join(INNER);
        let dir = base.join(std::process::id().to_string());
        // A folder with this name is of a process that ended: `begin` emptied it, or couldn't.
        fs::create_dir_all(&base).ok()?;
        fs::create_dir(&dir).ok()?;
        let lock = File::create(dir.join(LOCK)).ok()?;
        lock.try_lock().ok()?;
        Some(Aside {
            dir,
            times: 0,
            _lock: lock,
        })
    }
}

/// Move `from`, which is new, to `to`. A folder is moved file by file: what is skipped in it
/// stays, and so then does the folder.
fn move_new(from: &Path, to: &Path) {
    if !fs::symlink_metadata(from).is_ok_and(|m| m.is_dir()) {
        if to.parent().is_some_and(|p| fs::create_dir_all(p).is_ok()) {
            let _ = fs::rename(from, to);
        }
        return;
    }
    if fs::create_dir_all(to).is_err() {
        return;
    }
    for e in fs::read_dir(from).into_iter().flatten().flatten() {
        if !skipped(&e.file_name()) {
            move_new(&e.path(), &to.join(e.file_name()));
        }
    }
    let _ = fs::remove_dir(from);
}

/// Put the files in `dir` back into `root` where nothing has taken their place, the ones moved
/// last first, and remove `dir`.
fn restore(dir: &Path, root: &Path) {
    let mut times: Vec<usize> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.parse().ok())
        .collect();
    times.sort_unstable_by(|a, b| b.cmp(a));
    let mut whole = true;
    for n in times {
        whole &= move_back(&dir.join(n.to_string()), root);
    }
    // A file that couldn't be moved back is kept where it is, for the next build to try.
    if whole {
        let _ = fs::remove_dir_all(dir);
    }
}

/// Whether everything in `from` is back, or something is in its place.
fn move_back(from: &Path, to: &Path) -> bool {
    let is_dir = |p: &Path| fs::symlink_metadata(p).is_ok_and(|m| m.is_dir());
    if !is_dir(from) {
        return fs::symlink_metadata(to).is_ok() || fs::rename(from, to).is_ok();
    }
    if fs::symlink_metadata(to).is_err() {
        // Nothing of it was made again: the folder as a whole.
        return fs::rename(from, to).is_ok();
    }
    if !to.is_dir() {
        return false;
    }
    let Ok(entries) = fs::read_dir(from) else {
        return false;
    };
    let mut whole = true;
    for e in entries.flatten() {
        whole &= move_back(&e.path(), &to.join(e.file_name()));
    }
    whole
}

/// Put back what a process that was killed left moved.
fn recover(root: &Path) {
    let base = root.join(FOLDER).join(INNER);
    let Ok(entries) = fs::read_dir(&base) else {
        return;
    };
    for dir in entries.flatten().map(|e| e.path()) {
        // Another build of the project that is still running has its folder locked.
        let held = File::open(dir.join(LOCK)).is_ok_and(|f| f.try_lock().is_err());
        if !held {
            restore(&dir, root);
        }
    }
    remove_folder(root);
}

/// Remove [`FOLDER`], unless another build has files in it.
fn remove_folder(root: &Path) {
    let folder = root.join(FOLDER);
    if fs::remove_dir(folder.join(INNER)).is_ok() {
        let _ = fs::remove_dir(folder);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(root: &Path, rel: &str, text: &str) {
        let p = root.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }

    fn read(root: &Path, rel: &str) -> Option<String> {
        fs::read_to_string(root.join(rel)).ok()
    }

    #[test]
    fn a_run_again_starts_from_the_first_ones_files() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path();
        write(root, "old/page.md", "1");
        begin(root);
        write(root, "old/page.md", "2");
        write(root, "old/new.md", "saved");
        write(root, "_site/img/a.jpg", "first");
        write(root, "_site/img/b.jpg", "first");
        write(root, ".cache/x", "kept");
        write(root, "gen/.cache/y", "kept");
        let time = |rel: &str| fs::metadata(root.join(rel)).unwrap().modified().unwrap();
        let (page, new) = (time("old/page.md"), time("old/new.md"));

        again(root);
        assert_eq!(read(root, "old/page.md").as_deref(), Some("2"));
        assert_eq!(read(root, "old/new.md"), None);
        assert!(!root.join("_site").exists());
        assert_eq!(read(root, ".cache/x").as_deref(), Some("kept"));
        assert_eq!(read(root, "gen/.cache/y").as_deref(), Some("kept"));

        write(root, "_site/img/a.jpg", "second");
        write(root, "only-second", "second");
        again(root);
        assert!(!root.join("_site").exists());
        write(root, "_site/img/c.jpg", "third");

        end(root);
        for (rel, text) in [
            ("old/new.md", "saved"),
            ("_site/img/a.jpg", "second"),
            ("_site/img/b.jpg", "first"),
            ("_site/img/c.jpg", "third"),
            ("only-second", "second"),
        ] {
            assert_eq!(read(root, rel).as_deref(), Some(text), "{rel}");
        }
        assert_eq!((page, new), (time("old/page.md"), time("old/new.md")));
        assert!(!root.join(FOLDER).exists());
    }

    /// A file saved once more while its first version was away is the one that stays.
    #[test]
    fn a_later_file_wins() {
        let t = tempfile::tempdir().unwrap();
        begin(t.path());
        write(t.path(), "post.md", "draft");
        again(t.path());
        write(t.path(), "post.md", "final");
        end(t.path());
        assert_eq!(read(t.path(), "post.md").as_deref(), Some("final"));
    }

    /// Once the last run has made its files, what only an earlier run made is put back, but not
    /// in the output folder. What is removed after that stays removed.
    #[test]
    fn a_settled_build_keeps_what_was_saved_and_no_old_output() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path();
        write(root, "_site/before.txt", "there before");
        begin(root);
        write(root, "_site/1.txt", "first");
        write(root, "_site/both.txt", "first");
        write(root, "_sites/saved.txt", "saved");
        write(root, "gen/s.css", "first");
        write(root, "posts/new.md", "saved");
        again(root);
        write(root, "_site/2.txt", "second");
        write(root, "_site/both.txt", "second");
        write(root, "gen/s.css", "second");
        again(root);
        write(root, "_site/both.txt", "third");
        write(root, "gen/s.css", "third");

        settle(root, &[&root.join("_site")]);
        assert_eq!(
            read(root, "_site/before.txt").as_deref(),
            Some("there before")
        );
        assert_eq!(read(root, "_site/both.txt").as_deref(), Some("third"));
        assert_eq!(read(root, "_site/1.txt"), None);
        assert_eq!(read(root, "_site/2.txt"), None);
        assert_eq!(read(root, "_sites/saved.txt").as_deref(), Some("saved"));
        assert_eq!(read(root, "posts/new.md").as_deref(), Some("saved"));
        assert!(!root.join(FOLDER).exists());

        fs::remove_dir_all(root.join("gen")).unwrap();
        end(root);
        assert!(!root.join("gen").exists());
    }

    #[test]
    fn the_next_build_puts_back_what_a_killed_one_left() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path();
        write(root, ".brrrty-rerun/node_modules/1/lock", "");
        write(root, ".brrrty-rerun/node_modules/1/1/a/post.md", "x");
        write(root, ".brrrty-rerun/node_modules/2/lock", "");
        write(root, ".brrrty-rerun/node_modules/2/1/other.md", "x");
        let running = File::open(root.join(".brrrty-rerun/node_modules/2/lock")).unwrap();
        running.try_lock().unwrap();
        begin(root);
        assert_eq!(read(root, "a/post.md").as_deref(), Some("x"));
        assert_eq!(read(root, "other.md"), None);
        drop(running);
        begin(root);
        assert_eq!(read(root, "other.md").as_deref(), Some("x"));
        assert!(!root.join(FOLDER).exists());
        end(root);
    }
}
