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
//! Files are renamed, so they keep their contents, times and identity. They go outside the
//! project, where neither Brrrty, the site's code nor a tool comes across them ([`places`]). Only
//! where no such place can be written to, or none is on the project's filesystem, do they stay in
//! the project, in [`FOLDER`], which Brrrty's own walks leave out ([`is_folder`]). A process that
//! is killed leaves them there; the next build looks in each place and puts them back.

use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::OsStr;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, MutexGuard};

/// The folder that holds the files moved out of the way, where it is next to the project or in it.
const FOLDER: &str = ".brrrty-rerun";

/// Inside [`FOLDER`]: most tools look for a site's files everywhere but here.
const INNER: &str = "node_modules";

/// Whether `name` is the folder that can hold a first run's files in the project. Every walk of
/// Brrrty's that can start at the project's folder leaves it out.
pub fn is_folder(name: &OsStr) -> bool {
    name == FOLDER
}

/// The file in a process's folder that it holds locked while it runs.
const LOCK: &str = "lock";

/// Neither listed nor moved, wherever they are: packages, git's files, what a library keeps
/// between builds (eleventy-fetch's `.cache`), and Brrrty's own folders.
fn skipped(name: &OsStr) -> bool {
    is_folder(name)
        || [INNER, ".git", ".cache", ".brrrty-serve"]
            .iter()
            .any(|n| name == *n)
}

/// A folder for the files of one project's builds.
#[derive(Clone)]
struct Place {
    dir: PathBuf,
    /// How many folders, from `dir` up, are Brrrty's to remove once they are empty.
    own: usize,
}

/// Where the files of the project in `root` can go, the best first: the user's folder for what
/// programs keep, next to the project, and in the project.
fn places(root: &Path) -> Vec<Place> {
    let real = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let key: String = Sha256::digest(real.as_os_str().as_encoded_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let in_folder = |dir: &Path| Place {
        dir: dir.join(FOLDER).join(INNER).join(&key),
        own: 3,
    };
    let mut places = Vec::new();
    // The project may hold the home folder, in a container or in CI.
    if let Some(dir) = state_folder().filter(|d| !resolved(d).starts_with(&real)) {
        places.push(Place {
            dir: dir.join("brrrty").join("rerun").join(&key),
            own: 1,
        });
    }
    if let Some(parent) = real.parent().filter(|p| !anyone_writes(p)) {
        places.push(in_folder(parent));
    }
    places.push(in_folder(&real));
    places
}

/// A folder of this process's for files on their way into the project in `root`, outside it, so
/// that neither the site's code nor a tool sees them there. Removed when dropped; one a killed
/// process left is removed by the project's next build ([`begin`]).
pub struct Spare(Aside);

impl Spare {
    /// `wanted` says whether a folder will do: a file can only be renamed within its filesystem.
    pub fn new(root: &Path, wanted: impl Fn(&Path) -> bool) -> Option<Spare> {
        let real = fs::canonicalize(root).ok()?;
        places(root)
            .into_iter()
            .filter(|p| !p.dir.starts_with(&real))
            .filter_map(|p| Aside::named(p, &format!("{}-spare", std::process::id())))
            .map(Spare)
            .find(|s| wanted(s.dir()))
    }

    pub fn dir(&self) -> &Path {
        &self.0.dir
    }
}

impl Drop for Spare {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0.dir);
        remove_empty(&self.0.place);
    }
}

/// The user's folder for what programs keep between runs. Not the one for caches: these may be
/// the only copies of files that someone just saved.
fn state_folder() -> Option<PathBuf> {
    let var = |name: &str| std::env::var_os(name).map(PathBuf::from);
    let absolute = |p: &PathBuf| p.is_absolute();
    if let Some(dir) = var("XDG_STATE_HOME").filter(absolute) {
        return Some(dir);
    }
    if cfg!(windows) {
        return var("LOCALAPPDATA").filter(absolute);
    }
    let home = std::env::home_dir().filter(absolute)?;
    Some(home.join(if cfg!(target_os = "macos") {
        "Library/Application Support"
    } else {
        ".local/state"
    }))
}

/// `path` without symbolic links. The part that isn't made yet has none.
fn resolved(path: &Path) -> PathBuf {
    for a in path.ancestors() {
        if let Ok(real) = fs::canonicalize(a) {
            return match path.strip_prefix(a) {
                Ok(rest) if !rest.as_os_str().is_empty() => real.join(rest),
                _ => real,
            };
        }
    }
    path.to_path_buf()
}

/// Whether every user can write to `dir`, as to `/tmp`: one could leave files there for the next
/// build to put into the project.
fn anyone_writes(dir: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(dir).is_ok_and(|m| m.permissions().mode() & 0o002 != 0)
    }
    #[cfg(not(unix))]
    {
        let _ = dir;
        false
    }
}

/// A build's files.
struct Files {
    root: PathBuf,
    /// Every path when the first run began.
    before: HashSet<PathBuf>,
    /// The folders whose listing was complete: in any other, what is new isn't known.
    complete: HashSet<PathBuf>,
    asides: Asides,
}

/// The files moved out of the way.
struct Asides {
    /// Where files are, the best place first.
    open: Vec<Aside>,
    /// The places not needed yet.
    left: VecDeque<Place>,
    /// How many times files were moved: each time has a numbered folder in each `open` one.
    times: usize,
}

/// This process's folder in a [`Place`].
struct Aside {
    dir: PathBuf,
    place: Place,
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
    let places = places(root);
    recover(root, &places);
    builds.insert(root.to_path_buf(), Files::list(root, places));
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
        for rel in outputs.iter().filter_map(|o| o.strip_prefix(root).ok()) {
            // The project itself is never an output folder.
            if rel.as_os_str().is_empty() {
                continue;
            }
            for aside in &files.asides.open {
                for n in 1..=files.asides.times {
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
    fn list(root: &Path, places: Vec<Place>) -> Files {
        let mut files = Files {
            root: root.to_path_buf(),
            before: HashSet::new(),
            complete: HashSet::new(),
            asides: Asides {
                open: Vec::new(),
                left: places.into(),
                times: 0,
            },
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
        self.asides.times += 1;
        for path in new {
            if let Ok(rel) = path.strip_prefix(&self.root) {
                self.asides.move_new(&path, rel);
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
        for aside in self.asides.open.drain(..).rev() {
            restore(&aside.dir, &self.root);
            remove_empty(&aside.place);
            // Another run may need it again.
            self.asides.left.push_front(aside.place);
        }
    }
}

impl Asides {
    /// Move `from`, which is new and is `rel` in the project. A folder is moved file by file:
    /// what is skipped in it stays, and so then does the folder.
    fn move_new(&mut self, from: &Path, rel: &Path) {
        if !fs::symlink_metadata(from).is_ok_and(|m| m.is_dir()) {
            // With nowhere to move it, the file stays.
            self.first(|to| {
                let to = to.join(rel);
                to.parent().is_some_and(|p| fs::create_dir_all(p).is_ok())
                    && fs::rename(from, &to).is_ok()
            });
            return;
        }
        if !self.first(|to| fs::create_dir_all(to.join(rel)).is_ok()) {
            return;
        }
        for e in fs::read_dir(from).into_iter().flatten().flatten() {
            if !skipped(&e.file_name()) {
                self.move_new(&e.path(), &rel.join(e.file_name()));
            }
        }
        let _ = fs::remove_dir(from);
    }

    /// Whether `f` worked with the folder for this time's files in one of the places, tried in
    /// order. A file can only be renamed within its filesystem, and the output folder may be on
    /// another one than the project, so each file takes the first place that will have it.
    fn first(&mut self, f: impl Fn(&Path) -> bool) -> bool {
        let time = self.times.to_string();
        if self.open.iter().any(|a| f(&a.dir.join(&time))) {
            return true;
        }
        while let Some(place) = self.left.pop_front() {
            if let Some(aside) = Aside::new(place) {
                let worked = f(&aside.dir.join(&time));
                self.open.push(aside);
                if worked {
                    return true;
                }
            }
        }
        false
    }
}

impl Aside {
    fn new(place: Place) -> Option<Aside> {
        Aside::named(place, &std::process::id().to_string())
    }

    fn named(place: Place, name: &str) -> Option<Aside> {
        let dir = place.dir.join(name);
        // Another build may be removing the folders above, which it found empty.
        for _ in 0..10 {
            let _ = fs::create_dir_all(&place.dir);
            // A folder with this name is of a process that ended: `begin` emptied it, or couldn't.
            match fs::create_dir(&dir) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(_) => break,
                Ok(()) => {}
            }
            let lock = File::create(dir.join(LOCK)).ok()?;
            lock.try_lock().ok()?;
            return Some(Aside {
                dir,
                place,
                _lock: lock,
            });
        }
        None
    }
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
        // Nothing of it was made again: the folder as a whole. One from another filesystem has
        // no files in it, only folders.
        if fs::rename(from, to).is_ok() {
            return true;
        }
        if fs::create_dir(to).is_err() {
            return false;
        }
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
fn recover(root: &Path, places: &[Place]) {
    for place in places {
        let Ok(entries) = fs::read_dir(&place.dir) else {
            continue;
        };
        for dir in entries.flatten().map(|e| e.path()) {
            // Another build of the project that is still running has its folder locked.
            let held = File::open(dir.join(LOCK)).is_ok_and(|f| f.try_lock().is_err());
            if !held {
                restore(&dir, root);
            }
        }
        remove_empty(place);
    }
}

/// Remove the folders of `place`, unless another build has files in them.
fn remove_empty(place: &Place) {
    for dir in place.dir.ancestors().take(place.own) {
        if fs::remove_dir(dir).is_err() {
            return;
        }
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

    /// A folder for files on their way in is outside the project, and the next build removes one
    /// that a killed process left.
    #[test]
    fn a_spare_folder_is_outside_the_project_and_goes() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("project");
        fs::create_dir(&root).unwrap();
        let spare = Spare::new(&root, |_| true).unwrap();
        let dir = spare.dir().to_path_buf();
        assert!(!dir.starts_with(fs::canonicalize(&root).unwrap()));
        write(&dir, "site/a.html", "a");
        // Two builds of one process don't share it.
        assert!(Spare::new(&root, |d| d == dir).is_none());
        drop(spare);
        assert!(!dir.exists());

        write(&dir, "site/a.html", "a");
        begin(&root);
        assert!(!dir.exists());
        assert!(!root.join("site").exists());
        end(&root);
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
        let root = &t.path().join("site");
        fs::create_dir(root).unwrap();
        for place in places(root) {
            write(&place.dir, "1/lock", "");
            write(&place.dir, "1/1/a/post.md", "x");
            write(&place.dir, "2/lock", "");
            write(&place.dir, "2/1/other.md", "x");
            let running = File::open(place.dir.join("2/lock")).unwrap();
            running.try_lock().unwrap();
            begin(root);
            assert_eq!(read(root, "a/post.md").as_deref(), Some("x"));
            assert_eq!(read(root, "other.md"), None);
            drop(running);
            begin(root);
            assert_eq!(read(root, "other.md").as_deref(), Some("x"));
            assert!(!place.dir.exists());
            end(root);
            fs::remove_dir_all(root.join("a")).unwrap();
            fs::remove_file(root.join("other.md")).unwrap();
        }
        assert_eq!(fs::read_dir(t.path()).unwrap().count(), 1);
        assert_eq!(fs::read_dir(root).unwrap().count(), 0);
    }

    /// Only the last place is in the project, and none is where every user can write.
    #[test]
    fn the_places_are_outside_the_project() {
        let t = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(t.path()).unwrap().join("site");
        fs::create_dir(&root).unwrap();
        let all = places(&root);
        let (last, others) = all.split_last().unwrap();
        assert!(last.dir.starts_with(&root));
        assert!(!others.is_empty());
        assert!(others.iter().all(|p| !p.dir.starts_with(&root)));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(t.path(), fs::Permissions::from_mode(0o1777)).unwrap();
            let shared = root.parent().unwrap().join(FOLDER);
            assert!(places(&root).iter().all(|p| !p.dir.starts_with(&shared)));
        }
    }

    /// A place that can't be written to is passed over, and one on another filesystem takes the
    /// folders but no files; either way all of it comes back.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_file_takes_the_first_place_that_will_have_it() {
        use std::os::unix::fs::MetadataExt;
        let t = tempfile::tempdir().unwrap();
        let root = &t.path().join("site");
        fs::create_dir(root).unwrap();
        write(t.path(), "file", "");
        let place = |dir: PathBuf| Place { dir, own: 1 };
        let mut all = vec![place(t.path().join("file/in"))];
        // `/dev/shm` is a filesystem of its own, where there is one.
        let other = tempfile::tempdir_in("/dev/shm").ok();
        let device = |p: &Path| fs::metadata(p).unwrap().dev();
        if let Some(o) = other.as_ref().filter(|o| device(o.path()) != device(root)) {
            all.push(place(o.path().join("key")));
        }
        all.push(place(t.path().join("near")));
        let mut files = Files::list(root, all);
        write(root, "gen/deep/a.css", "x");
        fs::create_dir(root.join("gen/empty")).unwrap();
        files.move_aside();
        assert_eq!(fs::read_dir(root).unwrap().count(), 0);
        let near = t.path().join("near").join(std::process::id().to_string());
        assert_eq!(read(&near, "1/gen/deep/a.css").as_deref(), Some("x"));
        files.put_back();
        assert_eq!(read(root, "gen/deep/a.css").as_deref(), Some("x"));
        assert!(root.join("gen/empty").is_dir());
        assert!(!t.path().join("near").exists());
        if let Some(o) = &other {
            assert_eq!(fs::read_dir(o.path()).unwrap().count(), 0);
        }
    }
}
