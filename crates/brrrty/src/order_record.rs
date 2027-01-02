//! What the last order check of a project held for, kept in the user's cache folder: a build where
//! only content changed since goes without the check (see [`brrrty_js::order_check`]).
//!
//! Content is Markdown, plain data files and files that are copied as they are. Everything else
//! in the project is compared by what it holds, and so is what the site's code loaded from
//! elsewhere. A file that is in none of these kinds counts as code: at worst a check runs that
//! wasn't needed. So does a lockfile, `package.json` or `.env*` file, even one that is copied.

use std::collections::hash_map::{DefaultHasher, RandomState};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ffi::OsStr;
use std::hash::{BuildHasher, Hash, Hasher};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime};

use brrrty_core::options::normalize;
use brrrty_core::passthrough::Copies;
use brrrty_core::{BuildOptions, BuildReport};
use brrrty_js::order_check;
use brrrty_node::{LOCKFILES, NodeInfo};
use rayon::prelude::*;
use serde_json::{Value, json};

use crate::options::Flags;

/// What a build says that left the check out because of a record.
pub const SKIPPED: &str = "The order check was skipped: only content changed since the order check last passed (`--order-check` runs it).";

/// A file's time may be this much behind the clock that says when the build started.
const TICK: Duration = Duration::from_millis(20);

/// Files by path, with a hash of what each holds; `None` for one that isn't there.
type Hashes = BTreeMap<PathBuf, Option<u64>>;

/// A build of a project, from its start until its record is kept.
pub struct Watch {
    root: PathBuf,
    /// Where the record is.
    file: PathBuf,
    /// The settings of the build ([`settings`]).
    settings: u64,
    started: SystemTime,
    /// The project's files when it started.
    before: BTreeSet<PathBuf>,
    /// What those held that the build may write again (see [`may_be_made`] and [`cached`]).
    held: Hashes,
    kept: Option<Record>,
    holds: bool,
    /// Nothing but content changed, but a build without the check failed where one with it passed.
    needs_check: bool,
    /// The [`Record::id`] of the record this build makes.
    id: u64,
}

impl Watch {
    /// A build of `root` that began at `started` is about to run the site's JavaScript. `None` where
    /// there is no folder to keep a record in.
    pub fn new(root: &Path, flags: &Flags, started: SystemTime) -> Option<Watch> {
        let root = root.canonicalize().ok()?;
        let file = file(&root, flags.serve)?;
        let settings = settings(flags);
        let before = files_in(&root);
        let kept = Record::read(&file);
        let changed = match &kept {
            None => Some("no check of it is on record".to_string()),
            Some(r) if r.settings != settings => {
                Some("Brrrty, Node, a flag or the environment changed".to_string())
            }
            Some(r) => r.changed(&root, &before),
        };
        let needs_check = kept.as_ref().is_some_and(|r| r.needs_check);
        let needs_check = needs_check && changed.is_none();
        let changed = changed.or_else(|| {
            needs_check.then(|| "a build without it failed, and passed with it".to_string())
        });
        if let Some(why) = &changed
            && std::env::var_os("BRRRTY_JS_TRACE").is_some()
        {
            crate::say_err!("note: the order check can't be skipped: {why}");
        }
        let holds = changed.is_none();
        let held = if holds {
            Hashes::new()
        } else {
            let output = flags.output.as_deref().unwrap_or(Path::new("_site"));
            let made = before.iter().filter(|f| !f.starts_with(output));
            let mut made: BTreeSet<_> = made.filter(|f| may_be_made(f)).cloned().collect();
            made.extend(cached(&root));
            hashes(&root, &made)
        };
        Some(Watch {
            root,
            file,
            settings,
            started: started.checked_sub(TICK).unwrap_or(started),
            before,
            held,
            kept,
            holds,
            needs_check,
            // (Keys that are random in each of them.)
            id: RandomState::new().build_hasher().finish(),
        })
    }

    /// Let the build keep what the site's functions gave. What is there is used only if the build leaves
    /// the check out, so for after [`Watch::skip_check`].
    pub fn keep_calls(&self) {
        let (Some(folder), Some(name)) = (
            brrrty_node::cache_folder(&self.root, "kept-calls"),
            self.file.file_name(),
        ) else {
            return;
        };
        prune(&folder);
        let keeps = order_check::Keeps {
            file: folder.join(name),
            new: self.id,
            old: self.kept.as_ref().filter(|_| self.holds).map(|r| r.id),
            write: brrrty_node::write_whole,
        };
        order_check::keep_calls(&self.root, keeps);
    }

    /// Leave the check out of this build if nothing but content changed.
    pub fn skip_check(&self) {
        if let Some(r) = self.kept.as_ref().filter(|_| self.holds) {
            let unsure = r.unsure_after.clone();
            order_check::skip(&self.root, r.serial, unsure, r.called.clone());
        }
    }

    /// The build runs in `node`: it needs the check if the last one ran in another. Whether it had
    /// been left out.
    pub fn runs_in(&self, node: &NodeInfo) -> bool {
        self.kept.as_ref().is_some_and(|r| r.node != name_of(node))
            && order_check::needed(&self.root)
    }

    /// [`Watch::finish`], saying so if the check was left out.
    pub fn say_and_finish(self, opts: &BuildOptions, report: &BuildReport, quiet: bool) {
        if !quiet && order_check::skipped(&self.root) {
            crate::say_err!("{SKIPPED}");
        }
        self.finish(opts, report);
    }

    /// The build is over: keep what its check held for, if it passed.
    pub fn finish(self, opts: &BuildOptions, report: &BuildReport) {
        if order_check::skipped(&self.root) {
            let mut kept = self.kept;
            // What the content made the site's code load wasn't there when the check ran.
            let known = kept.as_ref().zip(report.js_loaded.as_ref());
            if !report.has_errors() && !known.is_some_and(|(r, loaded)| r.knows(&self.root, loaded))
            {
                remove(&self.file);
            } else if kept
                .as_ref()
                .is_some_and(|r| !report.has_errors() && !r.made.is_empty())
            {
                // This build wrote them again, and the next compares with that.
                let again = |r: &mut Record| r.made_again(&self.root);
                let holds = kept.as_mut().is_some_and(again);
                let kept = kept.as_ref().filter(|_| holds);
                if kept.and_then(|r| r.save(&self.file)).is_none() {
                    remove(&self.file);
                }
            } else if let Ok(f) = std::fs::File::options().append(true).open(&self.file) {
                // It is in use (see `prune`).
                let _ = f.set_modified(SystemTime::now());
            }
            return;
        }
        let record =
            if report.has_errors() || !report.complete || order_check::was_decided(&self.root) {
                None
            } else {
                self.record(opts, report)
            };
        match record {
            // Whole or not at all: another build may be reading.
            Some(r) => {
                if r.save(&self.file).is_none() {
                    remove(&self.file);
                }
            }
            // What an earlier check held for, this one may have refused.
            None => remove(&self.file),
        }
    }

    fn record(&self, opts: &BuildOptions, report: &BuildReport) -> Option<Record> {
        let node = brrrty_node::find_node(std::env::var_os("BRRRTY_NODE").as_deref()).ok()?;
        let loaded = report.js_loaded.as_ref()?;
        let mut rules = Rules::new(&self.root, opts, report)?;
        let mut elsewhere = BTreeSet::new();
        let mut packages = HashMap::new();
        for f in loaded {
            match place(&self.root, f, &mut packages) {
                Place::Project(rel) => drop(rules.loaded.insert(rel)),
                Place::Package(json) | Place::Elsewhere(json) => drop(elsewhere.insert(json)),
            }
        }
        for f in &report.reads {
            // Of the project's own files, those that aren't content count anyway.
            match place(&self.root, &self.root.join(f), &mut packages) {
                Place::Project(_) => {}
                Place::Package(json) => drop(elsewhere.insert(json)),
                Place::Elsewhere(f) => {
                    if !f.is_dir() && !passing(&f) {
                        elsewhere.insert(f);
                    }
                }
            }
        }
        // A workspace's lockfile is above the project.
        for dir in self.root.ancestors().skip(1) {
            let files = LOCKFILES.map(|name| dir.join(name));
            let found = files.iter().any(|f| f.is_file());
            elsewhere.extend(files);
            if found {
                break;
            }
        }
        let now = files_in(&self.root);
        let code = rules.code(&self.root, &now);
        // One removed while the build ran may have been in it.
        if rules
            .code(&self.root, &self.before)
            .iter()
            .any(|f| !now.contains(f) && f.is_relative())
        {
            return None;
        }
        let elsewhere = elsewhere.into_iter().collect();
        let files = hashes(&self.root, &code);
        let elsewhere = hashes(&self.root, &elsewhere);
        // A file changed since the build began may have been read as it was before. One the site's
        // code writes in each build holds what it held at the start, or at the end of the last one.
        let same = |f: &PathBuf, hash: &Option<u64>| {
            let mut then = vec![&self.held];
            if let Some(r) = &self.kept {
                then.extend([&r.files, &r.elsewhere]);
            }
            hash.is_some() && then.iter().any(|t| t.get(f) == Some(hash))
        };
        // After the hashes: what something else writes from here on is no longer as it was left.
        let made: BTreeSet<PathBuf> = (made_in(&self.root).into_iter())
            .filter(|f| self.before.contains(f) && files.contains_key(f) && rules.may_follow(f))
            .collect();
        let unsettled = files.iter().chain(&elsewhere).find(|(f, hash)| {
            changed_since(&self.root.join(f), self.started) && !same(f, hash) && !made.contains(*f)
        });
        let unsettled = unsettled.map(|(f, _)| f.display().to_string());
        Some(Record {
            id: self.id,
            settings: self.settings,
            node: name_of(&node),
            serial: brrrty_js::serial::requested(&self.root),
            unsettled,
            needs_check: self.needs_check || order_check::failed_without(&self.root),
            unsure_after: order_check::unsure_after(&self.root),
            called: order_check::called(&self.root),
            rules,
            files,
            made,
            elsewhere,
        })
    }
}

/// The files of the project that this build made from its others ([`order_check::made`]).
fn made_in(root: &Path) -> BTreeSet<PathBuf> {
    let mut packages = HashMap::new();
    (order_check::made(root).into_iter())
        .filter_map(|f| match place(root, &f, &mut packages) {
            Place::Project(rel) => Some(rel),
            _ => None,
        })
        .collect()
}

/// Forget what is known of `root`: the check was run some other way, and found something.
pub fn forget(root: &Path) {
    let Ok(root) = root.canonicalize() else {
        return;
    };
    for serve in [false, true] {
        if let Some(f) = file(&root, serve) {
            remove(&f);
        }
    }
}

/// How long a record that no build goes by is kept.
const UNUSED: Duration = Duration::from_secs(60 * 24 * 60 * 60);

/// Remove the records in `folder`, or what is kept for them, of projects that weren't built for a while.
fn prune(folder: &Path) {
    for e in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let age = e.metadata().and_then(|m| m.modified()).map(|t| t.elapsed());
        if age.is_ok_and(|a| a.is_ok_and(|a| a > UNUSED)) {
            remove(&e.path());
        }
    }
}

fn remove(file: &Path) {
    let _ = std::fs::remove_file(file);
}

/// Where the record of `root` is: one for its builds, and one for those of `brrrty serve`.
fn file(root: &Path, serve: bool) -> Option<PathBuf> {
    let folder = brrrty_node::cache_folder(root, "order-check")?;
    let mut h = DefaultHasher::new();
    AsRef::<OsStr>::as_ref(root).hash(&mut h);
    let mode = if serve { "serve" } else { "build" };
    Some(folder.join(format!("{:016x}-{mode}", h.finish())))
}

/// What a build is told apart by besides files: Brrrty, the Node program, the flags and the
/// environment.
fn settings(flags: &Flags) -> u64 {
    let mut h = DefaultHasher::new();
    let node = std::env::var_os("BRRRTY_NODE").filter(|n| !n.is_empty());
    brrrty_node::identity(Path::new(&node.unwrap_or_else(|| "node".into()))).hash(&mut h);
    let flags = Flags {
        // Whether the check runs isn't what it holds for.
        order_check: None,
        ..flags.clone()
    };
    format!("{flags:?}").hash(&mut h);
    let mut vars: Vec<_> = std::env::vars_os()
        .filter(|(name, _)| {
            let name = name.to_string_lossy();
            matches!(&*name, "NODE_ENV" | "NODE_OPTIONS" | "NODE_PATH" | "TZ")
                || name.starts_with("ELEVENTY_")
                || name.starts_with("BRRRTY_")
                    && !name.contains("TRACE")
                    // The npm launcher's process id, new in every build.
                    && name != crate::serve::signals::LAUNCHER_PID_VAR
        })
        .collect();
    vars.sort();
    vars.hash(&mut h);
    h.finish()
}

fn name_of(node: &NodeInfo) -> String {
    format!("{} {} {}", node.version_text(), node.tz, node.icu)
}

/// Where a file is, as far as a record goes.
enum Place {
    /// In the project, where [`files_in`] finds it.
    Project(PathBuf),
    /// In an installed package: its `package.json`, which has its version.
    Package(PathBuf),
    Elsewhere(PathBuf),
}

/// `packages`: which `package.json` were there, kept from one file to the next, as a site loads
/// hundreds of files from a few packages.
fn place(root: &Path, file: &Path, packages: &mut HashMap<PathBuf, bool>) -> Place {
    let parts: Vec<Component> = file.components().collect();
    if let Some(at) = parts.iter().rposition(|c| c.as_os_str() == "node_modules") {
        let scoped =
            (parts.get(at + 1)).is_some_and(|c| c.as_os_str().to_string_lossy().starts_with('@'));
        let package: PathBuf = parts.iter().take(at + 2 + usize::from(scoped)).collect();
        let json = package.join("package.json");
        let there = match packages.get(&json) {
            Some(there) => *there,
            None => *packages.entry(json.clone()).or_insert(json.is_file()),
        };
        if there {
            return Place::Package(json);
        }
        return Place::Elsewhere(file.to_path_buf());
    }
    match file.strip_prefix(root) {
        Ok(rel) if !rel.components().any(|c| left_out(c.as_os_str())) => {
            Place::Project(rel.to_path_buf())
        }
        _ => Place::Elsewhere(file.to_path_buf()),
    }
}

/// Folders of the system's whose files change by themselves, and the one for temporary files.
fn passing(file: &Path) -> bool {
    ["/proc", "/sys", "/dev"]
        .iter()
        .any(|d| file.starts_with(d))
        || file.starts_with(std::env::temp_dir())
}

/// Names that are no part of a site's source: packages (which count by their versions), git's
/// files, what libraries and Brrrty keep between builds, and what editors and systems leave.
fn left_out(name: &OsStr) -> bool {
    let name = name.to_string_lossy();
    matches!(
        &*name,
        "node_modules" | ".git" | ".cache" | ".DS_Store" | "4913"
    ) || name == brrrty_core::options::SERVE_STAGING_DIR
        || brrrty_js::rerun::is_folder(OsStr::new(&*name))
        || name.ends_with('~')
        || name.starts_with('.') && [".swp", ".swo", ".swx"].iter().any(|e| name.ends_with(e))
}

/// Whether a build may write this file again as it was: not pages, and not images and the like,
/// which take long to read and are made once.
fn may_be_made(file: &Path) -> bool {
    const NOT: &[&str] = &[
        "md", "png", "jpg", "jpeg", "gif", "webp", "avif", "ico", "tif", "tiff", "psd", "mp4",
        "webm", "mov", "mp3", "wav", "ogg", "pdf", "zip", "gz", "woff", "woff2", "ttf", "otf",
    ];
    let ext = file.extension().map(|e| e.to_string_lossy().to_lowercase());
    !ext.is_some_and(|e| NOT.contains(&&*e))
}

/// The small files in the project's `.cache`, by their whole paths, as [`place`] gives them: the
/// site's code may write one again in each build, and read it. The first [`MAX_CACHED`] of them,
/// since one that isn't known here only costs a check.
fn cached(root: &Path) -> Vec<PathBuf> {
    let mut files = BTreeSet::new();
    list(root, PathBuf::from(".cache"), &mut Vec::new(), &mut files);
    (files.iter())
        // Not the records themselves, where the cache folder is in the project.
        .filter(|f| !f.starts_with(".cache/brrrty"))
        .map(|f| root.join(f))
        .filter(|f| may_be_made(f) && f.metadata().is_ok_and(|m| m.len() <= MAX_CACHED_SIZE))
        .take(MAX_CACHED)
        .collect()
}

const MAX_CACHED: usize = 1000;
const MAX_CACHED_SIZE: u64 = 256 * 1024;

/// Every file in the project, relative to it, links followed.
fn files_in(root: &Path) -> BTreeSet<PathBuf> {
    let mut out = BTreeSet::new();
    list(root, PathBuf::new(), &mut Vec::new(), &mut out);
    out
}

/// Add the files in `rel` to `out`. `above`: the real folders it is in, so a link to one of them
/// isn't followed round and round.
fn list(root: &Path, rel: PathBuf, above: &mut Vec<PathBuf>, out: &mut BTreeSet<PathBuf>) {
    let dir = root.join(&rel);
    let Ok(real) = dir.canonicalize() else {
        return;
    };
    if above.contains(&real) {
        return;
    }
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return;
    };
    above.push(real);
    for e in entries.flatten() {
        if left_out(&e.file_name()) {
            continue;
        }
        let path = rel.join(e.file_name());
        let is_dir = match e.file_type() {
            Ok(t) if t.is_symlink() => root.join(&path).is_dir(),
            Ok(t) => t.is_dir(),
            Err(_) => false,
        };
        if is_dir {
            list(root, path, above, out);
        } else {
            out.insert(path);
        }
    }
    above.pop();
}

/// What tells a site's content from its code. As the last checked build had it: the config, which
/// says it, is code itself.
struct Rules {
    input: PathBuf,
    /// The includes and layouts folders.
    templates: Vec<PathBuf>,
    data: PathBuf,
    output: PathBuf,
    /// The output folder without a flag that names another, unless the site is in it or it is in
    /// the site's data or templates.
    own_output: Option<PathBuf>,
    /// The passthrough entries.
    copies: Vec<String>,
    /// Files that were copied for another reason.
    copied: BTreeSet<PathBuf>,
    /// The extensions of the site's own template languages.
    extensions: Vec<String>,
    /// What opens front matter.
    fence: String,
    /// Files of the project that Node loaded.
    loaded: BTreeSet<PathBuf>,
}

/// The extensions of files that hold code or templates, wherever they are.
const CODE: &[&str] = &[
    "11ty.js",
    "11ty.cjs",
    "11ty.mjs",
    "11ty.ts",
    "11ty.cts",
    "11ty.mts",
    "11ty.jsx",
    "11ty.tsx",
    "11tydata.js",
    "11tydata.cjs",
    "11tydata.mjs",
    "11tydata.ts",
    "11tydata.cts",
    "11tydata.mts",
    "njk",
    "liquid",
    "html",
    "webc",
    "hbs",
    "mustache",
    "ejs",
    "haml",
    "pug",
    "vto",
    "mdx",
    "rhai",
];

/// The extensions of plain data files.
const DATA: &[&str] = &["json", "yaml", "yml", "toml", "csv"];

impl Rules {
    fn new(root: &Path, opts: &BuildOptions, report: &BuildReport) -> Option<Rules> {
        let config = &opts.config;
        let input = opts.input_rel().ok()?;
        let output = opts.output_dir().ok()?;
        let copies: Vec<String> = (config.passthrough.iter())
            // Which files a filter lets through is known of those that were copied.
            .filter(|e| e.filter.is_none())
            .map(|e| e.from.clone())
            .chain(opts.passthrough.iter().map(|p| p.display().to_string()))
            .collect();
        let known = Copies::new(root, copies.iter().map(String::as_str));
        let templates: Vec<PathBuf> = [config.includes_dir(), config.layouts_dir()]
            .map(|d| normalize(&input.join(d)))
            .into();
        let data = normalize(&input.join(config.data_dir()));
        // This build doesn't write there, so what it has in common with the site's folders is
        // source. In the input only some of it is (see `Rules::is_made`).
        let apart = |own: &PathBuf| {
            !input.starts_with(own)
                && (templates.iter().chain([&data]))
                    .all(|dir| !own.starts_with(dir) && !dir.starts_with(own))
        };
        let own_output = (opts.configured_output.as_deref())
            .or(Some(Path::new("_site")))
            .map(|own| normalize(&root.join(own)))
            .and_then(|own| Some(own.strip_prefix(root).ok()?.to_path_buf()))
            .filter(apart);
        Some(Rules {
            templates,
            data,
            own_output,
            output: (output.strip_prefix(root)).map_or(output.clone(), Path::to_path_buf),
            copied: (report.passthrough.iter())
                .map(|(from, _)| from.clone())
                .filter(|from| !known.has(from))
                .collect(),
            copies,
            extensions: (config.custom_extensions.iter())
                .map(|e| e.name.clone())
                .collect(),
            fence: config.front_matter_delimiters.open.clone(),
            loaded: BTreeSet::new(),
            input,
        })
    }

    /// Those of the project's `files` that aren't content, and the files of the site's folders
    /// that are outside the project.
    fn code(&self, root: &Path, files: &BTreeSet<PathBuf>) -> BTreeSet<PathBuf> {
        let copies = Copies::new(root, self.copies.iter().map(String::as_str));
        let mut outside = BTreeSet::new();
        for dir in self.templates.iter().chain([&self.data, &self.input]) {
            if root.join(dir).strip_prefix(root).is_err() || dir.starts_with("..") {
                list(root, dir.clone(), &mut Vec::new(), &mut outside);
            }
        }
        let all: Vec<&PathBuf> = files.iter().chain(&outside).collect();
        all.into_par_iter()
            .filter(|f| !self.is_made(f) && !self.is_content(root, f, &copies))
            .cloned()
            .collect()
    }

    /// Whether a file is what a build makes: it is in the output folder, or in the config's own,
    /// where plugins write whatever `--output` says. Not one there that the site's code loads, nor
    /// one that this build may read as a template or data because the folder is in the input.
    fn is_made(&self, file: &Path) -> bool {
        file.starts_with(&self.output)
            || (self.own_output.as_ref()).is_some_and(|own| {
                file.starts_with(own)
                    && !self.loaded.contains(file)
                    && !(own.starts_with(&self.input) && self.may_be_read(file))
            })
    }

    /// Whether a file of the input has a name that Brrrty reads as a template, data or settings.
    fn may_be_read(&self, file: &Path) -> bool {
        let Some(name) = file.file_name().map(|n| n.to_string_lossy().to_lowercase()) else {
            return true;
        };
        let own = self.extensions.iter().map(String::as_str);
        (CODE.iter().chain(DATA).chain(&["md"]).copied())
            .chain(own)
            .any(|e| name.ends_with(&format!(".{}", e.to_lowercase())))
            || name.starts_with(".env")
            || LOCKFILES.contains(&name.as_str())
    }

    /// Whether a file that isn't content can be one that only follows from the others when the site's
    /// code makes it: not one that Node loads, or that Brrrty reads as a template, data or settings.
    fn may_follow(&self, file: &Path) -> bool {
        let name = file.file_name().map(|n| n.to_string_lossy().to_lowercase());
        !self.loaded.contains(file)
            && !(self.templates.iter().chain([&self.data])).any(|d| file.starts_with(d))
            && name.is_some_and(|n| {
                n != "package.json"
                    && !n.starts_with(".env")
                    && !LOCKFILES.contains(&n.as_str())
                    && !(self.extensions.iter()).any(|e| n.ends_with(&format!(".{e}")))
            })
    }

    fn is_content(&self, root: &Path, file: &Path, copies: &Copies) -> bool {
        let Some(name) = file.file_name().map(|n| n.to_string_lossy().to_lowercase()) else {
            return false;
        };
        let ends = |ext: &str| {
            name.strip_suffix(ext)
                .is_some_and(|stem| stem.len() > 1 && stem.ends_with('.'))
        };
        // Copied or not, these say what the site's code gets.
        let settles = name == "package.json"
            || name.starts_with(".env")
            || LOCKFILES.contains(&name.as_str());
        if settles
            || self.loaded.contains(file)
            || self.templates.iter().any(|d| file.starts_with(d))
        {
            return false;
        }
        if ends("md") {
            return !self.has_code(&root.join(file));
        }
        if CODE.iter().any(|e| ends(e)) || self.extensions.iter().any(|e| ends(e)) {
            return false;
        }
        let in_data = file.starts_with(&self.data);
        // `posts/posts.json` is the data of a folder.
        let stem = file.file_stem();
        let of_folder = file.parent().and_then(Path::file_name).or(root.file_name()) == stem;
        if DATA.iter().any(|e| ends(e)) {
            let of_template = || {
                ["md", "njk", "liquid", "html"]
                    .iter()
                    .any(|e| root.join(file).with_extension(e).is_file())
            };
            if in_data
                || file.starts_with(&self.input)
                    && (of_folder || name.contains(".11tydata.") || of_template())
            {
                return true;
            }
        }
        !in_data && !of_folder && (copies.has(file) || self.copied.contains(file))
    }

    /// Whether a Markdown file's front matter is in a language that can hold code (`---js`).
    fn has_code(&self, file: &Path) -> bool {
        use std::io::{BufRead, Read};
        let Ok(f) = std::fs::File::open(file) else {
            return true;
        };
        let mut line = Vec::new();
        if std::io::BufReader::new(f.take(200))
            .read_until(b'\n', &mut line)
            .is_err()
        {
            return true;
        }
        let line = String::from_utf8_lossy(&line);
        line.trim_start_matches('\u{feff}')
            .strip_prefix(self.fence.as_str())
            .map(str::trim)
            .is_some_and(|lang| !matches!(lang, "" | "yaml" | "yml" | "json" | "toml"))
    }

    fn to_json(&self) -> Value {
        json!({
            "input": self.input,
            "templates": self.templates,
            "data": self.data,
            "output": self.output,
            "own_output": self.own_output,
            "copies": self.copies,
            "copied": self.copied,
            "extensions": self.extensions,
            "fence": self.fence,
            "loaded": self.loaded,
        })
    }

    fn from_json(v: &Value) -> Option<Rules> {
        let texts = |k: &str| -> Option<Vec<String>> {
            (v.get(k)?.as_array()?.iter())
                .map(|s| s.as_str().map(str::to_string))
                .collect()
        };
        let path = |k: &str| v.get(k)?.as_str().map(PathBuf::from);
        let paths = |k: &str| Some(texts(k)?.into_iter().map(PathBuf::from));
        Some(Rules {
            input: path("input")?,
            templates: paths("templates")?.collect(),
            data: path("data")?,
            output: path("output")?,
            own_output: match v.get("own_output")? {
                own if own.is_null() => None,
                own => Some(PathBuf::from(own.as_str()?)),
            },
            copies: texts("copies")?,
            copied: paths("copied")?.collect(),
            extensions: texts("extensions")?,
            fence: v.get("fence")?.as_str()?.to_string(),
            loaded: paths("loaded")?.collect(),
        })
    }
}

/// What a check that passed held for.
struct Record {
    /// What tells this record from any other, of this project too: what functions gave is kept for it
    /// ([`order_check::kept_calls`]).
    id: u64,
    settings: u64,
    /// The Node it ran in ([`name_of`]).
    node: String,
    /// The pages were rendered one at a time, for a function's results follow the order.
    serial: bool,
    /// A file that changed while the build ran. The record is then only there for the next build to
    /// compare with.
    unsettled: Option<String>,
    /// A build that skipped the check failed, and passed when it was made again with it.
    needs_check: bool,
    /// See [`order_check::unsure_after`].
    unsure_after: Vec<order_check::Unsure>,
    /// See [`order_check::called`].
    called: order_check::Calls,
    rules: Rules,
    /// The project's files that aren't content.
    files: Hashes,
    /// Those of them that each build makes from the others, before anything reads them. They are
    /// compared with what the last build left, whether it ran the check or not.
    made: BTreeSet<PathBuf>,
    /// What else the site's code loaded or read.
    elsewhere: Hashes,
}

impl Record {
    /// What changed besides content, in a few words. `files` are the project's.
    fn changed(&self, root: &Path, files: &BTreeSet<PathBuf>) -> Option<String> {
        if let Some(f) = &self.unsettled {
            return Some(format!("{f} changed while the last check ran"));
        }
        let code = self.rules.code(root, files);
        let other = code.iter().find(|f| !self.files.contains_key(*f));
        let other = other.or_else(|| self.files.keys().find(|f| !code.contains(*f)));
        if let Some(f) = other {
            return Some(format!("{} was added or removed", f.display()));
        }
        [
            (hashes(root, &code), &self.files),
            (
                hashes(root, &self.elsewhere.keys().cloned().collect()),
                &self.elsewhere,
            ),
        ]
        .iter()
        .find_map(|(now, then)| now.iter().find(|(f, hash)| then.get(*f) != Some(*hash)))
        .map(|(f, _)| format!("{} changed", f.display()))
    }

    /// A build that skipped the check is over: take what it left in the files it makes. `false` if
    /// it didn't make one of them, and so may have read what no check saw.
    fn made_again(&mut self, root: &Path) -> bool {
        let now = hashes(root, &self.made);
        let made = made_in(root);
        if !self.made.is_subset(&made) {
            return false;
        }
        self.files.extend(now);
        true
    }

    /// Whether every file Node loaded is one the record has.
    fn knows(&self, root: &Path, loaded: &[PathBuf]) -> bool {
        let mut packages = HashMap::new();
        loaded.iter().all(|f| match place(root, f, &mut packages) {
            Place::Project(rel) => self.rules.loaded.contains(&rel),
            Place::Package(f) | Place::Elsewhere(f) => self.elsewhere.contains_key(&f),
        })
    }

    /// The record in `file`, if it is whole.
    fn read(file: &Path) -> Option<Record> {
        let text = std::fs::read_to_string(file).ok()?;
        let (sum, body) = text.split_once('\n')?;
        if u64::from_str_radix(sum, 16).ok()? != hash_of(body.as_bytes()) {
            return None;
        }
        let v: Value = serde_json::from_str(body).ok()?;
        let hashes = |k: &str| -> Option<Hashes> {
            (v.get(k)?.as_object()?.iter())
                .map(|(f, h)| {
                    let hash = if h.is_null() { None } else { Some(h.as_u64()?) };
                    Some((PathBuf::from(f), hash))
                })
                .collect()
        };
        Some(Record {
            id: v.get("id")?.as_u64()?,
            settings: v.get("settings")?.as_u64()?,
            node: v.get("node")?.as_str()?.to_string(),
            serial: v.get("serial")?.as_bool()?,
            unsettled: match v.get("unsettled")? {
                u if u.is_null() => None,
                u => Some(u.as_str()?.to_string()),
            },
            needs_check: v.get("needs_check")?.as_bool()?,
            unsure_after: (v.get("unsure_after")?.as_array()?.iter())
                .map(|n| {
                    Some(order_check::Unsure {
                        handler: n.get(0)?.as_u64()?,
                        name: n.get(1)?.as_str()?.to_string(),
                        place: n.get(2)?.as_str().map(str::to_string),
                    })
                })
                .collect::<Option<_>>()?,
            called: order_check::Calls {
                functions: (v.get("called")?.as_array()?.iter())
                    .map(Value::as_u64)
                    .collect::<Option<_>>()?,
                lists: (v.get("lists")?.as_array()?.iter())
                    .map(|s| s.as_str().map(str::to_string))
                    .collect::<Option<_>>()?,
            },
            rules: Rules::from_json(v.get("rules")?)?,
            files: hashes("files")?,
            made: (v.get("made")?.as_array()?.iter())
                .map(|f| f.as_str().map(PathBuf::from))
                .collect::<Option<_>>()?,
            elsewhere: hashes("elsewhere")?,
        })
    }

    /// `None` where it can't be written, or a path can't be put in it.
    fn save(&self, file: &Path) -> Option<()> {
        let hashes = |all: &Hashes| -> Option<Value> {
            let entries = all
                .iter()
                .map(|(f, h)| Some((f.to_str()?.to_string(), json!(h))));
            Some(Value::Object(entries.collect::<Option<_>>()?))
        };
        let rules = &self.rules;
        let named = (rules.templates.iter())
            .chain([&rules.input, &rules.data, &rules.output])
            .chain(&rules.own_output)
            .chain(&rules.copied)
            .chain(&rules.loaded);
        if named.into_iter().any(|p| p.to_str().is_none()) {
            return None;
        }
        let body = json!({
            "id": self.id,
            "settings": self.settings,
            "node": self.node,
            "serial": self.serial,
            "unsettled": self.unsettled,
            "needs_check": self.needs_check,
            "unsure_after": (self.unsure_after.iter())
                .map(|u| json!([u.handler, u.name, u.place]))
                .collect::<Vec<_>>(),
            "called": self.called.functions,
            "lists": self.called.lists,
            "rules": self.rules.to_json(),
            "files": hashes(&self.files)?,
            "made": self.made,
            "elsewhere": hashes(&self.elsewhere)?,
        })
        .to_string();
        let folder = file.parent()?;
        std::fs::create_dir_all(folder).ok()?;
        let mut new = tempfile::NamedTempFile::new_in(folder).ok()?;
        let text = format!("{:x}\n{body}", hash_of(body.as_bytes()));
        std::io::Write::write_all(&mut new, text.as_bytes()).ok()?;
        new.persist(file).ok()?;
        prune(folder);
        Some(())
    }
}

fn hash_of(bytes: &[u8]) -> u64 {
    let mut h = DefaultHasher::new();
    bytes.hash(&mut h);
    h.finish()
}

fn hashes(root: &Path, files: &BTreeSet<PathBuf>) -> Hashes {
    let all: Vec<&PathBuf> = files.iter().collect();
    all.into_par_iter()
        .map(|f| {
            (
                f.clone(),
                std::fs::read(root.join(f)).ok().map(|b| hash_of(&b)),
            )
        })
        .collect()
}

/// Whether the file, or what its name stands for, was written, moved or replaced after `then`.
fn changed_since(file: &Path, then: SystemTime) -> bool {
    [std::fs::metadata(file), std::fs::symlink_metadata(file)]
        .into_iter()
        .flatten()
        .any(|m| {
            #[cfg(unix)]
            let moved = {
                use std::os::unix::fs::MetadataExt;
                u64::try_from(m.ctime()).ok().map(|s| {
                    SystemTime::UNIX_EPOCH
                        + Duration::new(s, u32::try_from(m.ctime_nsec()).unwrap_or(0))
                })
            };
            #[cfg(not(unix))]
            let moved = m.created().ok();
            m.modified().map_or(true, |t| t >= then) || moved.is_some_and(|t| t >= then)
        })
}

#[cfg(test)]
mod place_tests {
    use super::*;

    #[test]
    fn a_package_is_looked_for_once_for_all_its_files() {
        let dir = tempfile::tempdir().unwrap();
        let package = dir.path().join("node_modules/@some/package");
        std::fs::create_dir_all(&package).unwrap();
        let json = package.join("package.json");
        std::fs::write(&json, "{}").unwrap();
        let mut packages = HashMap::new();
        let mut of = |f: &str| match place(dir.path(), &package.join(f), &mut packages) {
            Place::Package(json) => Some(json),
            Place::Project(_) | Place::Elsewhere(_) => None,
        };
        assert_eq!(of("one.js"), Some(json.clone()));
        // Gone, so a second look would find no package.
        std::fs::remove_file(&json).unwrap();
        assert_eq!(of("lib/two.js"), Some(json));
    }
}
