//! Which project folders' builds walk the data files' values after each call rather than freeze
//! them (see the worker's "Freezing"): a build there starts that way. Kept in the user's cache
//! folder, beside Node's compile cache, so that the next build doesn't find it out again: by
//! looking through the files the config loads, or by being sent back.
//!
//! Starting a build that walks is always right, so nothing here changes what a build writes: an
//! entry that is out of date costs time and no more.

use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::ffi::{OsStr, OsString};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde_json::Value as Json;

use crate::RunMode;

/// The names of the package managers' lockfiles: what is installed follows them.
pub const LOCKFILES: [&str; 6] = [
    "package-lock.json",
    "npm-shrinkwrap.json",
    "yarn.lock",
    "pnpm-lock.yaml",
    "bun.lock",
    "bun.lockb",
];

/// What an entry holds for: it ends when the config, a lockfile, Node or Brrrty changes.
pub(crate) fn key(node: &Path, root: &Path, run_mode: RunMode, config: Option<&Path>) -> u64 {
    let mut h = DefaultHasher::new();
    env!("CARGO_PKG_VERSION").hash(&mut h);
    // Two builds of one version, while Brrrty is worked on.
    hash_stamp(std::env::current_exe().ok(), &mut h);
    hash_stamp(program(node), &mut h);
    std::env::var_os("NODE_OPTIONS").hash(&mut h);
    run_mode.as_str().hash(&mut h);
    if let Some(config) = config {
        config.hash(&mut h);
        std::fs::read(config).ok().hash(&mut h);
    }
    // A workspace's lockfile is above the project.
    for dir in root.ancestors() {
        let mut found = false;
        for name in LOCKFILES {
            if let Ok(bytes) = std::fs::read(dir.join(name)) {
                (name, bytes).hash(&mut h);
                found = true;
            }
        }
        if found {
            break;
        }
    }
    h.finish()
}

/// The file `node` runs, found on `PATH` when it is a bare name.
fn program(node: &Path) -> Option<PathBuf> {
    if node.components().count() > 1 {
        return Some(node.to_path_buf());
    }
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|dir| {
            let at = dir.join(node);
            if cfg!(windows) {
                at.with_extension("exe")
            } else {
                at
            }
        })
        .find(|p| p.is_file())
}

/// Which Brrrty this is, and which file `node` runs, without reading them: another version, or
/// another build of one, has another stamp.
pub fn stamp(node: &Path) -> u64 {
    let mut h = DefaultHasher::new();
    env!("CARGO_PKG_VERSION").hash(&mut h);
    hash_stamp(std::env::current_exe().ok(), &mut h);
    hash_stamp(program(node), &mut h);
    h.finish()
}

/// [`stamp`] without the files' times, for what is kept from one CI run to the next: each installs
/// Brrrty and Node again, the same files with other times.
pub fn identity(node: &Path) -> u64 {
    let mut h = DefaultHasher::new();
    env!("CARGO_PKG_VERSION").hash(&mut h);
    for file in [std::env::current_exe().ok(), program(node)] {
        let file = file.map(|f| f.canonicalize().unwrap_or(f));
        file.hash(&mut h);
        file.and_then(|f| f.metadata().ok())
            .map(|m| m.len())
            .hash(&mut h);
    }
    h.finish()
}

/// Which file a program is, without reading it.
fn hash_stamp(file: Option<PathBuf>, h: &mut DefaultHasher) {
    let file = file.map(|f| f.canonicalize().unwrap_or(f));
    file.hash(h);
    let meta = file.and_then(|f| f.metadata().ok());
    meta.as_ref().map(|m| m.len()).hash(h);
    meta.and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
        .hash(h);
}

/// The folder the entries are kept in (see [`cache_folder`]).
pub(crate) fn folder(root: &Path) -> Option<PathBuf> {
    cache_folder(root, "walk-memo")
}

/// The folders Brrrty keeps in the user's cache folder, in `brrrty/`. A build may write any of
/// them, so `serve` takes no change in one for an edit. `cache_tests` in `serve.rs` lists each of them.
pub const CACHE_FOLDERS: &[&str] = &[
    "node-compile-cache",
    "parse-memo",
    "walk-memo",
    "output-folders",
    "order-check",
    "kept-calls",
];

/// Brrrty's folder `name` (one of [`CACHE_FOLDERS`]) in the user's cache folder, or `None` where there is none or it is in
/// the project but not in its `.cache` as `XDG_CACHE_HOME` sets it (elsewhere there a build writes
/// only its output). The worker finds the folder of its compile
/// cache like this too.
pub fn cache_folder(root: &Path, name: &str) -> Option<PathBuf> {
    debug_assert!(CACHE_FOLDERS.contains(&name), "add {name} to CACHE_FOLDERS");
    let var = |name| std::env::var_os(name).filter(|v: &OsString| !v.is_empty());
    let cache = var("XDG_CACHE_HOME").map(PathBuf::from).or_else(|| {
        if cfg!(windows) {
            return var("LOCALAPPDATA").map(PathBuf::from);
        }
        let home = PathBuf::from(var("HOME")?);
        Some(home.join(if cfg!(target_os = "macos") {
            "Library/Caches"
        } else {
            ".cache"
        }))
    })?;
    if !cache.is_absolute() {
        return None;
    }
    // Vercel and Cloudflare Pages keep only folders of the project between builds. `.cache` is no
    // part of a site's source (`serve` takes no change in Brrrty's folders there either), so the
    // user's cache folder may be set to be in it.
    let dot_cache = var("XDG_CACHE_HOME").is_some();
    allowed(&cache.join("brrrty").join(name), root, dot_cache)
}

/// `folder` as it resolves, or `None` where that is in `root`, other than in its `.cache` with
/// `dot_cache`. The part of it that isn't made yet has no links to follow.
fn allowed(folder: &Path, root: &Path, dot_cache: bool) -> Option<PathBuf> {
    let (at, real) = folder
        .ancestors()
        .find_map(|at| Some((at, at.canonicalize().ok()?)))?;
    let real = real.join(folder.strip_prefix(at).ok()?);
    let root = root.canonicalize().ok()?;
    (!real.starts_with(&root) || dot_cache && real.starts_with(root.join(".cache"))).then_some(real)
}

/// A build that walks.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Walk {
    pub why: String,
    /// Every render of a custom engine is given the same lists: one kept a list, so a render
    /// can't have its own (see `RenderScope` in the worker).
    pub shared_lists: bool,
    /// A property a call sets on a collection item is refused: something else looks at it (see
    /// `itemDrops` in the worker).
    pub refuse_item_writes: bool,
    /// What a page was given is compared after each of its calls: a change couldn't be told from
    /// another page's (see `changedGiven` in the worker).
    pub each_call: bool,
    /// A tag wrote to an object in a page's data: the next build follows such writes (see
    /// [`brrrty_js::follow`]). That alone is no reason to walk.
    pub follow_writes: bool,
}

impl Walk {
    /// Whether all it asks is that what tags write is followed.
    pub(crate) fn only_follows_writes(&self) -> bool {
        self.follow_writes && !self.shared_lists && !self.refuse_item_writes && !self.each_call
    }

    /// Why the build is made again for it.
    pub(crate) fn again(&self) -> String {
        if self.only_follows_writes() {
            self.why.clone()
        } else {
            format!(
                "the JavaScript worker has to check the data files' values after every call ({})",
                self.why
            )
        }
    }

    pub(crate) fn because(why: &str) -> Walk {
        Walk {
            why: why.to_string(),
            shared_lists: false,
            refuse_item_writes: false,
            each_call: false,
            follow_writes: false,
        }
    }

    /// What a worker's reply asks for, whose `again` is `why`.
    pub(crate) fn asked(why: &Json, reply: &Json) -> Walk {
        Walk {
            why: why.as_str().unwrap_or("").to_string(),
            shared_lists: reply.get("shared").is_some(),
            refuse_item_writes: reply.get("noDrops").is_some(),
            each_call: reply.get("eachCall").is_some(),
            follow_writes: reply.get("followWrites").is_some(),
        }
    }
}

/// Which folders' builds walk, and for how long. A build that was sent back runs again walking,
/// and one that walked from the start says so; so do the ones after it, eight in all. Then one looks again (under `brrrty
/// serve` the code may have been fixed). A folder found to walk again and again does so for
/// twice as many builds each time, up to 64. One that looks again and is sent back costs a whole
/// start more, so the first builds after an edit mustn't be that one (#1765).
///
/// The walk that a build sent back runs again with is apart from the entries: without it the
/// build fails, so it is never read from a file, nor counted in one. Only that one has
/// [`Walk::shared_lists`] and [`Walk::refuse_item_writes`]: more is refused there, so an entry that is out of date would cost
/// more than time.
#[derive(Default)]
pub(crate) struct WalkMemo {
    /// The folders whose build was sent back and hasn't started again yet, and why.
    reruns: HashMap<PathBuf, Walk>,
    /// As this process has them. A file is read only for a folder that isn't here.
    roots: HashMap<PathBuf, Walks>,
    keys: HashMap<Asked, u64>,
}

/// What a [`key`] is asked for.
type Asked = (PathBuf, Option<PathBuf>, &'static str);

struct Walks {
    /// What the entry holds for (see [`key`]).
    key: u64,
    why: String,
    /// How many builds still start walking.
    left: u32,
    /// How many it was the last time the folder was found to walk.
    last: u32,
    /// Where it is kept between builds.
    file: Option<PathBuf>,
}

impl Walks {
    /// The entry in `file`, if it holds for `key`.
    fn read(file: PathBuf, key: u64) -> Option<Walks> {
        let text = std::fs::read_to_string(&file).ok()?;
        let mut lines = text.splitn(4, '\n');
        if u64::from_str_radix(lines.next()?, 16).ok()? != key {
            return None;
        }
        let left = lines.next()?.parse().ok()?;
        let last = lines.next()?.parse().ok()?;
        // It goes into an environment variable.
        let why = lines.next()?.replace('\0', "");
        Some(Walks {
            key,
            why,
            left,
            last,
            file: Some(file),
        })
    }

    /// Keep it for the next build; whether it could be.
    fn save(&self) -> bool {
        let Some(file) = &self.file else {
            return false;
        };
        let text = format!("{:x}\n{}\n{}\n{}", self.key, self.left, self.last, self.why);
        write_whole(file, text.as_bytes())
    }
}

/// Write `text` to `file` in the cache folder; whether it could be. Whole or not at all: another
/// build may be reading. Only time depends on it: a cache folder that can't be written costs that.
/// (The kept answers of the site's functions are written with it too: `Watch::keep_calls`.)
pub fn write_whole(file: &Path, text: &[u8]) -> bool {
    let Some(folder) = file.parent() else {
        return false;
    };
    std::fs::create_dir_all(folder)
        .and_then(|()| {
            let mut new = tempfile::NamedTempFile::new_in(folder)?;
            std::io::Write::write_all(&mut new, text)?;
            new.persist(file).map_err(|e| e.error)
        })
        .is_ok()
}

/// The file in `folder`, one of Brrrty's in the cache folder, that keeps what is known of `root`.
pub(crate) fn file_of(folder: Option<&Path>, root: &Path) -> Option<PathBuf> {
    let mut h = DefaultHasher::new();
    AsRef::<OsStr>::as_ref(root).hash(&mut h);
    Some(folder?.join(format!("{:016x}", h.finish())))
}

impl WalkMemo {
    /// How many builds walk the first time, and at most.
    const FIRST: u32 = 8;
    const MOST: u32 = 64;

    /// The [`key`] of a worker of `root`, as this process first took it: a build that is sent
    /// back runs again walking even where it, or the site's code, changed one of the files.
    pub(crate) fn key(
        &mut self,
        node: &Path,
        root: &Path,
        run_mode: RunMode,
        config: Option<&Path>,
    ) -> u64 {
        let asked = (
            root.to_path_buf(),
            config.map(Path::to_path_buf),
            run_mode.as_str(),
        );
        *self
            .keys
            .entry(asked)
            .or_insert_with(|| key(node, root, run_mode, config))
    }

    /// A build of `root` was sent back: it runs again as `walk` says, and that is the first of the
    /// builds that walk.
    pub(crate) fn sent_back(&mut self, root: &Path, key: u64, folder: Option<&Path>, walk: Walk) {
        // Several of one build's requests may say so.
        if let Some(said) = self.reruns.get_mut(root) {
            said.shared_lists |= walk.shared_lists;
            said.refuse_item_writes |= walk.refuse_item_writes;
            said.each_call |= walk.each_call;
            return;
        }
        let why = walk.why.clone();
        self.reruns.insert(root.to_path_buf(), walk);
        self.keep(root, key, folder, why, 1);
    }

    /// A build of `root` was found to walk, and did: the next ones walk from the start.
    /// `folder` is where that is kept (see [`folder`]).
    pub(crate) fn walked(&mut self, root: &Path, key: u64, folder: Option<&Path>, why: String) {
        // Said already.
        if (self.roots.get(root)).is_some_and(|w| w.left > 0 && w.key == key) {
            return;
        }
        self.keep(root, key, folder, why, 0);
    }

    /// Walk for twice as many builds as the last time, less those already `spoken_for`.
    fn keep(&mut self, root: &Path, key: u64, folder: Option<&Path>, why: String, spoken_for: u32) {
        let w = self.roots.entry(root.to_path_buf()).or_insert(Walks {
            key,
            why: String::new(),
            left: 0,
            last: 0,
            file: file_of(folder, root),
        });
        w.key = key;
        w.why = why;
        w.last = w.last.saturating_mul(2).clamp(Self::FIRST, Self::MOST);
        w.left = w.last - spoken_for;
        w.save();
    }

    /// A build of `root` starts: why it walks, if it does.
    pub(crate) fn starting(
        &mut self,
        root: &Path,
        key: u64,
        folder: Option<&Path>,
    ) -> Option<Walk> {
        if let Some(walk) = self.reruns.remove(root) {
            return Some(walk);
        }
        if self.roots.get(root).is_some_and(|w| w.key != key) {
            self.roots.remove(root);
        }
        let read = !self.roots.contains_key(root);
        if read {
            let w = Walks::read(file_of(folder, root)?, key)?;
            self.roots.insert(root.to_path_buf(), w);
        }
        let w = self.roots.get_mut(root)?;
        if w.left == 0 {
            return None;
        }
        w.left -= 1;
        if !w.save() && read {
            // It can't be counted down, so it would never end.
            w.left = 0;
            return None;
        }
        Some(Walk::because(&w.why))
    }

    /// A build of `root` froze and passed.
    pub(crate) fn froze(&mut self, root: &Path, folder: Option<&Path>) {
        self.roots.remove(root);
        if let Some(file) = file_of(folder, root) {
            let _ = std::fs::remove_file(file);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Walk, WalkMemo};
    use std::path::Path;

    /// A build sent back runs again walking, and the one after tries the
    /// freeze again; a folder sent back every time walks for longer and
    /// longer, and one that freezes is forgotten. The same whether the
    /// entries are kept between processes or not.
    #[test]
    fn a_folder_found_to_walk_does_for_a_while_not_for_good() {
        let root = Path::new("/site");
        let kept = tempfile::tempdir().unwrap();
        for folder in [None, Some(kept.path())] {
            let mut m = WalkMemo::default();
            // A new process each time, where the entries are kept, but for a rerun.
            let starting = |m: &mut WalkMemo| {
                if folder.is_some() && m.reruns.is_empty() {
                    *m = WalkMemo::default();
                }
                m.starting(root, 1, folder).map(|w| w.why)
            };
            let walks = |m: &mut WalkMemo, why: &str| {
                m.sent_back(root, 1, folder, Walk::because(why));
            };
            // How many builds walk from here on, and why the first does.
            let walking = |m: &mut WalkMemo| {
                let whys: Vec<_> = std::iter::from_fn(|| starting(m)).collect();
                (whys.first().cloned().unwrap_or_default(), whys.len())
            };
            assert_eq!(starting(&mut m), None);
            walks(&mut m, "why");
            // Several requests of the one build may say so.
            walks(&mut m, "another request");
            // The rerun and the seven after it; the next one tries again.
            assert_eq!(walking(&mut m), ("why".to_string(), 8));
            walks(&mut m, "again");
            assert_eq!(walking(&mut m), ("again".to_string(), 16));
            walks(&mut m, "third");
            assert_eq!(walking(&mut m).1, 32);
            for _ in 0..3 {
                walks(&mut m, "most");
                assert_eq!(walking(&mut m).1, 64);
            }
            // A build that froze and passed starts over.
            m.froze(root, folder);
            walks(&mut m, "new");
            assert_eq!(walking(&mut m), ("new".to_string(), 8));
            // One found to walk without being sent back has no rerun to count.
            m.froze(root, folder);
            m.walked(root, 1, folder, "walked".to_string());
            assert_eq!(walking(&mut m), ("walked".to_string(), 8));
            // Something the entry rests on changed.
            m.walked(root, 1, folder, "old".to_string());
            assert_eq!(m.starting(root, 2, folder), None);
        }
    }

    /// The walk a build that was sent back runs again with is this process's own: another
    /// build of the project, started in between, can't use it up.
    #[test]
    fn another_process_doesnt_take_the_reruns_walk() {
        let root = Path::new("/site");
        let kept = tempfile::tempdir().unwrap();
        let folder = Some(kept.path());
        let mut m = WalkMemo::default();
        assert_eq!(m.starting(root, 1, folder), None);
        m.sent_back(root, 1, folder, Walk::because("why"));
        while WalkMemo::default().starting(root, 1, folder).is_some() {}
        assert_eq!(m.starting(root, 1, folder), Some(Walk::because("why")));
    }

    /// Only the build that was sent back for a kept list gives every render the same lists: the next
    /// ones find out themselves, as the site may have let go of it.
    #[test]
    fn only_the_rerun_shares_its_lists() {
        let root = Path::new("/site");
        let kept = tempfile::tempdir().unwrap();
        let folder = Some(kept.path());
        let mut m = WalkMemo::default();
        let shared = Walk {
            shared_lists: true,
            refuse_item_writes: true,
            each_call: true,
            ..Walk::because("kept")
        };
        m.sent_back(root, 1, folder, Walk::because("why"));
        // Another request of the same build.
        m.sent_back(root, 1, folder, shared);
        let rerun = m.starting(root, 1, folder).unwrap();
        assert!(rerun.shared_lists && rerun.refuse_item_writes && rerun.each_call);
        let next = WalkMemo::default().starting(root, 1, folder);
        assert_eq!(next, Some(Walk::because("why")));
    }

    /// An entry that can't be counted down isn't followed: it would never end.
    #[cfg(unix)]
    #[test]
    fn an_entry_in_a_folder_that_cant_be_written_isnt_followed() {
        use std::os::unix::fs::PermissionsExt;
        let root = Path::new("/site");
        let kept = tempfile::tempdir().unwrap();
        let folder = Some(kept.path());
        WalkMemo::default().walked(root, 1, folder, "why".to_string());
        let mode = |m| {
            std::fs::set_permissions(kept.path(), std::fs::Permissions::from_mode(m)).unwrap();
        };
        mode(0o555);
        // Root writes anyway.
        let writable = tempfile::NamedTempFile::new_in(kept.path()).is_ok();
        let why = WalkMemo::default().starting(root, 1, folder);
        mode(0o755);
        assert_eq!(why.is_some(), writable);
    }
}
