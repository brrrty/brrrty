//! Copying passthrough files and folders into the output folder.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};

use rayon::prelude::*;

use crate::minimatch;
use crate::options::{BuildOptions, custom_entry, root_relative};
use crate::problem::{Problem, codes};

/// The outcome of copying passthrough entries next to rendered pages.
pub(crate) struct PassthroughResult {
    pub copied: usize,
    pub unchanged: usize,
    /// Each file now in place: its source relative to the project folder, and its
    /// destination relative to the folder written to.
    pub files: Vec<(PathBuf, PathBuf)>,
    pub problems: Vec<Problem>,
}

/// Which files a site's passthrough entries copy.
pub struct Copies {
    /// Files and folders.
    paths: Vec<PathBuf>,
    globs: Vec<Matcher>,
}

impl Copies {
    /// `from` are the entries as [`crate::PassthroughEntry::from`] has them, for the project at
    /// `root`. One that isn't valid copies nothing.
    pub fn new<'a>(root: &Path, from: impl IntoIterator<Item = &'a str>) -> Copies {
        let mut copies = Copies {
            paths: Vec::new(),
            globs: Vec::new(),
        };
        let roots = [root.to_path_buf()];
        for entry in from {
            let absolute = absolute_inside(&roots, Path::new(entry));
            let rel = absolute.as_ref().map(|a| a.rel.to_string_lossy());
            let entry = rel.as_deref().unwrap_or(entry);
            if is_glob(entry) {
                if !is_negated(entry) {
                    let entry = entry.replace('\\', "/");
                    copies
                        .globs
                        .extend(Matcher::new(entry.trim_start_matches("./")).ok());
                }
                continue;
            }
            let path = crate::options::normalize(Path::new(entry));
            // The project itself is never copied.
            if !path.as_os_str().is_empty() {
                copies.paths.push(path);
            }
        }
        copies
    }

    /// Whether the file at `rel`, relative to the project folder, is one of them.
    pub fn has(&self, rel: &Path) -> bool {
        self.paths.iter().any(|p| rel.starts_with(p)) || self.globs.iter().any(|g| g.is_match(rel))
    }
}

/// A passthrough path written as an absolute path inside the project, as configs do with
/// `path.join(__dirname, …)`.
struct Absolute {
    /// The same path relative to the project.
    rel: PathBuf,
    /// Where it goes in the output folder with no target: 11ty puts the whole path there.
    nested: PathBuf,
}

/// `entry` as a path in the project, which `roots` spell, when it is absolute and inside it.
/// It is matched as text, so this comes before reading glob characters: the project folder's
/// own name can have them.
fn absolute_inside(roots: &[PathBuf], entry: &Path) -> Option<Absolute> {
    if !entry.is_absolute() {
        return None;
    }
    let entry = crate::options::normalize(entry);
    let rel = roots.iter().find_map(|r| entry.strip_prefix(r).ok())?;
    Some(Absolute {
        rel: rel.to_path_buf(),
        nested: entry
            .components()
            .filter(|c| matches!(c, Component::Normal(_)))
            .collect(),
    })
}

/// The ways an absolute path can name the project folder `root`, which is resolved: that, and
/// the way `opts` was given it, through any symlinks.
fn root_spellings(opts: &BuildOptions, root: &Path) -> [PathBuf; 2] {
    let cwd = std::env::current_dir().unwrap_or_default();
    [
        root.to_path_buf(),
        crate::options::normalize(&cwd.join(&opts.root)),
    ]
}

/// Running state while walking passthrough entries.
struct Copier<'a> {
    root: &'a Path,
    /// Where files are written.
    out: &'a Path,
    /// The output folder, which is `out` unless the build writes elsewhere.
    output: &'a Path,
    pages: &'a HashMap<PathBuf, PathBuf>,
    /// Page destinations the copy wins (see [`copy_wins`]).
    yields: HashSet<PathBuf>,
    /// Destinations of files found inside a copied folder.
    nested: HashSet<PathBuf>,
    /// Every `(source file, destination)` pair found while walking, in walk order.
    plan: Vec<(PathBuf, PathBuf)>,
    copied: usize,
    unchanged: usize,
    files: Vec<(PathBuf, PathBuf)>,
    problems: Vec<Problem>,
}

/// Copies every `opts.passthrough` entry into the output folder. A passthrough file whose
/// destination is in `pages` (absolute output path -> template input path) is not copied: the
/// rendered template stays and a `passthrough-overrides-page` warning is reported. The
/// exception is [`copy_wins`], where the file is copied over the page, with the same warning.
///
/// `copies` are the files `templateFormats` copies by extension, relative to the input folder
/// as discovery found them; each goes to the same path in the output.
///
/// With `dry_run`, the entries are checked and walked, and the files that would be copied are
/// counted, but nothing is copied.
pub(crate) fn copy_passthrough_avoiding(
    opts: &BuildOptions,
    copies: &[PathBuf],
    pages: &HashMap<PathBuf, PathBuf>,
    dry_run: bool,
) -> PassthroughResult {
    let dirs = (|| {
        Ok::<_, Problem>((
            opts.root_dir()?,
            opts.input_dir()?,
            opts.write_dir()?,
            opts.output_dir()?,
        ))
    })();
    let (root, input, out, output) = match dirs {
        Ok(d) => d,
        Err(p) => {
            return PassthroughResult {
                copied: 0,
                unchanged: 0,
                files: Vec::new(),
                problems: vec![p],
            };
        }
    };
    let mut c = Copier {
        root: &root,
        out: &out,
        output: &output,
        pages,
        yields: HashSet::new(),
        nested: HashSet::new(),
        plan: Vec::new(),
        copied: 0,
        unchanged: 0,
        files: Vec::new(),
        problems: Vec::new(),
    };

    let entries = opts
        .config
        .passthrough
        .iter()
        .map(|e| {
            (
                e.from.as_str().into(),
                e.to.as_deref(),
                e.filter.as_deref(),
                true,
            )
        })
        .chain(
            opts.passthrough
                .iter()
                .map(|p| (p.clone(), None, None, false)),
        );
    let roots = root_spellings(opts, &root);
    for (entry, to, filter, from_config) in entries {
        let entry: PathBuf = entry;
        let filter = match filter.map(Filter::new).transpose() {
            Ok(f) => f,
            Err(e) => {
                c.problems.push(
                    Problem::error(
                        codes::PASSTHROUGH_UNSUPPORTED,
                        format!(
                            "the filter of passthrough path {} {e}, so Brrrty can't tell which files 11ty copies",
                            entry.display()
                        ),
                    )
                    .with_path(config_path(opts, &entry))
                    .with_help(
                        "use `*`, `?`, `**`, `[...]`, `{a,b}` and a leading `!` in the filter",
                    ),
                );
                continue;
            }
        };
        let absolute = from_config
            .then(|| absolute_inside(&roots, &entry))
            .flatten();
        let path = absolute.as_ref().map_or(entry.as_path(), |a| &a.rel);
        // An absolute glob that leads outside the project is refused below, like any path.
        if from_config && !path.is_absolute() && is_glob(&path.to_string_lossy()) {
            if !is_negated(&path.to_string_lossy()) {
                let to = to.filter(|t| !t.is_empty());
                collect_glob(path, to, filter.as_ref(), &input, &mut c, opts);
                continue;
            }
            c.problems.push(
                Problem::error(
                    codes::PASSTHROUGH_UNSUPPORTED,
                    format!(
                        "passthrough path {} is a negated glob, which Brrrty doesn't copy",
                        entry.display()
                    ),
                )
                .with_path(config_path(opts, &entry))
                .with_help("name the files or folders to copy, one entry each"),
            );
            continue;
        }
        let escapes = path.is_absolute()
            || path.components().any(|c| {
                matches!(
                    c,
                    Component::ParentDir | Component::Prefix(_) | Component::RootDir
                )
            });
        if escapes {
            c.problems.push(
                Problem::error(
                    codes::PASSTHROUGH_ESCAPES,
                    format!(
                        "passthrough path {} must be relative to the project and stay inside it",
                        entry.display()
                    ),
                )
                .with_path(&entry)
                .with_help("keep passthrough entries inside the project, without `..` segments"),
            );
            continue;
        }
        let clean: PathBuf = path
            .components()
            .filter(|c| !matches!(c, Component::CurDir))
            .collect();
        let source = root.join(&clean);
        if !source.exists() {
            c.problems.push(
                Problem::warning(
                    codes::PASSTHROUGH_MISSING,
                    format!("passthrough path {} does not exist", entry.display()),
                )
                .with_path(&clean),
            );
            continue;
        }
        // 11ty treats an empty target like no target.
        let mapped = to.filter(|t| !t.is_empty());
        let nested = absolute.as_ref().map(|a| a.nested.as_path());
        let dest = destination(&source, &clean, nested, mapped, &input, &out);
        if dest == out && (mapped.is_none() || !source.is_dir()) {
            let p = if mapped.is_none() {
                Problem::error(
                    codes::PASSTHROUGH_IS_INPUT,
                    format!(
                        "passthrough path {} is the input or project folder itself",
                        entry.display()
                    ),
                )
                .with_help("Pass through specific folders inside it instead (like src/images).")
            } else {
                Problem::error(
                    codes::PASSTHROUGH_UNSUPPORTED,
                    format!(
                        "passthrough file {} would be copied onto the output folder itself",
                        entry.display()
                    ),
                )
                .with_help("give the file a name in the output folder, like `favicon.ico`")
            };
            c.problems.push(p.with_path(&clean));
            continue;
        }
        if dest != out && !crate::build::is_inside(&out, &dest) {
            c.problems.push(
                Problem::error(
                    codes::OUTPUT_ESCAPES,
                    format!(
                        "{} would be written outside the output folder",
                        dest.display()
                    ),
                )
                .with_path(&clean),
            );
            continue;
        }
        if source.is_dir() && output != source && output.starts_with(&source) {
            c.problems.push(
                Problem::warning(
                    codes::PASSTHROUGH_HOLDS_OUTPUT,
                    format!(
                        "passthrough path {} holds the output folder {}, which is left out of the copy",
                        entry.display(),
                        root_relative(&root, &output).display()
                    ),
                )
                .with_path(config_path(opts, &entry))
                .with_help(
                    "11ty also copies the pages it has written there so far. Pass through the folders you need, one entry each.",
                ),
            );
        }
        collect_entry(&source, &dest, Path::new(""), filter.as_ref(), &mut c);
    }
    for rel in copies {
        collect_entry(
            &input.join(rel),
            &out.join(rel),
            Path::new(""),
            None,
            &mut c,
        );
    }
    // 11ty 3.1.6 and later write a static page before a folder's copy is done. Older ones and the
    // 4.0 alpha keep the template on a site of ordinary size (corpus probe runs 53086898304 for
    // 3.1.6, 53086898292 for 3.1.5, 53075417776 for 2.0.1 and 53075547251 for 4.0.0-alpha.6).
    if brrrty_js::eleventy_version(&root).copies_win_over_static_pages() {
        c.yields = c
            .plan
            .iter()
            .filter(|(source, dest)| {
                c.nested.contains(dest) && copy_wins(opts, c.root, source, c.pages.get(dest))
            })
            .map(|(_, dest)| dest.clone())
            .collect();
    }
    if dry_run {
        // A file that would land on a page's path is not copied, unless it wins.
        let dests: HashSet<&PathBuf> = c
            .plan
            .iter()
            .map(|(_, d)| d)
            .filter(|d| !c.pages.contains_key(*d) || c.yields.contains(*d))
            .collect();
        c.copied = dests.len();
    } else {
        copy_planned(&mut c);
    }
    PassthroughResult {
        copied: c.copied,
        unchanged: c.unchanged,
        files: c.files,
        problems: c.problems,
    }
}

/// Whether 11ty 3.1.6 and later end with the copy of `source`, a file of a copied folder, where `page` is
/// the template that writes the same path: when `source` is that template, an `.html` file with
/// nothing to render it through. 11ty writes both at once, and such a page is written first.
/// With front matter, a single file copied or a custom extension, the template is left to win:
/// there 11ty's winner varies more, or is the template.
fn copy_wins(opts: &BuildOptions, root: &Path, source: &Path, page: Option<&PathBuf>) -> bool {
    let Some(page) = page else { return false };
    let html = source
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("html"));
    let custom = source.file_name().is_some_and(|n| {
        custom_entry(&n.to_string_lossy(), &opts.config.custom_extensions).is_some()
    });
    html && !custom
        && root_relative(root, source) == *page
        && fs::read(source).is_ok_and(|b| {
            let text = b.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&b);
            !text.starts_with(b"---")
        })
}

/// Where the entry at `source`, `clean` relative to the project, is copied to.
/// `nested` is [`Absolute::nested`] for an entry written as an absolute path.
fn destination(
    source: &Path,
    clean: &Path,
    nested: Option<&Path>,
    to: Option<&str>,
    input: &Path,
    out: &Path,
) -> PathBuf {
    match to {
        // A target is relative to the output folder, with any leading
        // slash dropped; `/` is the output folder itself.
        Some(t) => crate::options::normalize(&out.join(t.trim_start_matches('/'))),
        None => match (nested, source.strip_prefix(input)) {
            (Some(path), _) => out.join(path),
            (None, Ok(rel)) => out.join(rel),
            (None, Err(_)) => out.join(clean),
        },
    }
}

/// Makes the folders 11ty's passthrough copy has made by the time pages render: it starts first,
/// and each entry that names a file or folder begins by making the folder its target is in. So
/// code that writes into the output folder finds it there. The target itself, what is inside it,
/// and what globs and `templateFormats` copy come while 11ty renders, in no fixed order: none of
/// those is made here. Nor is anything for a target that is the output folder.
///
/// An entry the copy will refuse or can't make a folder for is left to the copy to report.
pub(crate) fn make_target_parents(opts: &BuildOptions) {
    let (Ok(root), Ok(input), Ok(out)) = (opts.root_dir(), opts.input_dir(), opts.write_dir())
    else {
        return;
    };
    let entries = opts
        .config
        .passthrough
        .iter()
        .map(|e| (Path::new(&e.from), e.to.as_deref(), true))
        .chain(opts.passthrough.iter().map(|p| (p.as_path(), None, false)));
    let roots = root_spellings(opts, &root);
    for (entry, to, from_config) in entries {
        let absolute = from_config
            .then(|| absolute_inside(&roots, entry))
            .flatten();
        let path = absolute.as_ref().map_or(entry, |a| &a.rel);
        if from_config && is_glob(&path.to_string_lossy()) {
            continue;
        }
        if !path
            .components()
            .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
        {
            continue;
        }
        let clean: PathBuf = path
            .components()
            .filter(|c| !matches!(c, Component::CurDir))
            .collect();
        let source = root.join(&clean);
        if !source.exists() {
            continue;
        }
        let nested = absolute.as_ref().map(|a| a.nested.as_path());
        let to = to.filter(|t| !t.is_empty());
        let dest = destination(&source, &clean, nested, to, &input, &out);
        if crate::build::is_inside(&out, &dest)
            && let Some(parent) = dest.parent()
        {
            let _ = fs::create_dir_all(parent);
        }
    }
}

/// Expand a glob entry into files. With no target each is copied to the same
/// path minus the input folder, as a plain file entry would be; with one, each
/// goes into the target folder by its file name alone, as 11ty does. A glob
/// that matches nothing copies nothing. Matching ignores case and includes
/// dotfiles; `filter` then reads each file as an entry of its own.
fn collect_glob(
    entry: &Path,
    to: Option<&str>,
    filter: Option<&Filter>,
    input: &Path,
    c: &mut Copier,
    opts: &BuildOptions,
) {
    let target = to.map(|t| crate::options::normalize(&c.out.join(t.trim_start_matches('/'))));
    if let Some(dir) = &target
        && *dir != *c.out
        && !crate::build::is_inside(c.out, dir)
    {
        c.problems.push(
            Problem::error(
                codes::OUTPUT_ESCAPES,
                format!(
                    "{} would be written outside the output folder",
                    dir.display()
                ),
            )
            .with_path(entry),
        );
        return;
    }
    let pattern = entry.to_string_lossy().replace('\\', "/");
    let pattern = pattern.trim_start_matches("./");
    let matcher = match Matcher::new(pattern) {
        Ok(m) => m,
        Err(e) => {
            c.problems.push(
                Problem::error(
                    codes::PASSTHROUGH_UNSUPPORTED,
                    format!("passthrough glob {} is not valid: {e}", entry.display()),
                )
                .with_path(config_path(opts, entry)),
            );
            return;
        }
    };
    // Start the walk at the folder before the first glob segment.
    let mut base = PathBuf::new();
    for seg in pattern.split('/') {
        if is_glob(seg) {
            break;
        }
        base.push(seg);
    }
    if base.as_os_str() == pattern {
        base.pop();
    }
    let mut found = Vec::new();
    walk_glob(c.root, &c.root.join(&base), &matcher, c, &mut found);
    found.sort();
    for rel in found {
        let dest = match (&target, rel.file_name()) {
            (Some(dir), Some(name)) => dir.join(name),
            _ => match c.root.join(&rel).strip_prefix(input) {
                Ok(r) => c.out.join(r),
                Err(_) => c.out.join(&rel),
            },
        };
        collect_entry(&c.root.join(&rel), &dest, Path::new(""), filter, c);
    }
}

fn walk_glob(root: &Path, dir: &Path, matcher: &Matcher, c: &Copier, found: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let path = e.path();
        if path == c.out || path == c.output || brrrty_js::rerun::is_folder(&e.file_name()) {
            continue;
        }
        let Ok(t) = e.file_type() else { continue };
        if t.is_dir() {
            walk_glob(root, &path, matcher, c, found);
        } else if path.is_file()
            && let Ok(rel) = path.strip_prefix(root)
            && matcher.is_match(rel)
        {
            found.push(rel.to_path_buf());
        }
    }
}

/// A glob that skips files (`!src/x/*.png`), not one with `!(a|b)` in it.
fn is_negated(path: &str) -> bool {
    path.starts_with('!') && !path.starts_with("!(")
}

/// A passthrough glob: `globset` reads most, but not `!(a|b)`, which the
/// picomatch reader in [`crate::glob`] does (and which refuses every other
/// extglob rather than matching nothing).
enum Matcher {
    Plain(globset::GlobMatcher),
    Extglob(crate::glob::Glob),
}

impl Matcher {
    fn new(pattern: &str) -> Result<Matcher, String> {
        if pattern.contains(['(', ')']) {
            return crate::glob::Glob::new(pattern).map(Matcher::Extglob);
        }
        globset::GlobBuilder::new(pattern)
            .case_insensitive(true)
            .literal_separator(true)
            .build()
            .map(|g| Matcher::Plain(g.compile_matcher()))
            .map_err(|e| e.to_string())
    }

    fn is_match(&self, rel: &Path) -> bool {
        match self {
            Matcher::Plain(m) => m.is_match(rel),
            Matcher::Extglob(g) => g.matches(&rel.to_string_lossy().replace('\\', "/")),
        }
    }
}

/// A path 11ty would read as a glob rather than a file name.
fn is_glob(path: &str) -> bool {
    path.contains(['*', '?', '[', ']', '{', '}', '!']) || path.contains("@(") || path.contains("+(")
}

/// Where to point a problem with a config entry: the config file when there
/// is one.
fn config_path(opts: &BuildOptions, entry: &Path) -> PathBuf {
    opts.config
        .file
        .clone()
        .unwrap_or_else(|| entry.to_path_buf())
}

/// Plans the copy of `source`. `inside` is its path within the entry being
/// copied (empty for the entry itself), which is what `filter` reads.
fn collect_entry(
    source: &Path,
    dest: &Path,
    inside: &Path,
    filter: Option<&Filter>,
    c: &mut Copier,
) {
    // Never copy the output folder into itself.
    if source == c.out || source == c.output {
        return;
    }
    let meta = match fs::metadata(source) {
        Ok(m) => m,
        Err(e) => {
            c.problems.push(
                Problem::error(
                    codes::PASSTHROUGH_COPY_FAILED,
                    format!("cannot read passthrough source: {e}"),
                )
                .with_path(root_relative(c.root, source)),
            );
            return;
        }
    };
    if meta.is_dir() {
        let entries = match fs::read_dir(source) {
            Ok(e) => e,
            Err(e) => {
                c.problems.push(
                    Problem::error(
                        codes::PASSTHROUGH_COPY_FAILED,
                        format!("cannot read folder: {e}"),
                    )
                    .with_path(root_relative(c.root, source)),
                );
                return;
            }
        };
        let mut children = Vec::new();
        for entry in entries {
            match entry {
                Ok(c) => children.push(c),
                Err(e) => c.problems.push(
                    Problem::error(
                        codes::PASSTHROUGH_COPY_FAILED,
                        format!("cannot read folder entry: {e}"),
                    )
                    .with_path(root_relative(c.root, source)),
                ),
            }
        }
        children.sort_by_key(|c| c.file_name());
        for child in children {
            let path = child.path();
            // Skip symlinked folders to avoid cycles.
            if child.file_type().is_ok_and(|t| t.is_symlink()) && path.is_dir() {
                continue;
            }
            let name = child.file_name();
            if brrrty_js::rerun::is_folder(&name) {
                continue;
            }
            collect_entry(&path, &dest.join(&name), &inside.join(&name), filter, c);
        }
        return;
    }
    if filter.is_none_or(|f| f.allows(inside)) {
        if !inside.as_os_str().is_empty() {
            c.nested.insert(dest.to_path_buf());
        }
        c.plan.push((source.to_path_buf(), dest.to_path_buf()));
    }
}

/// The `filter` of one passthrough entry, read as 11ty's recursive-copy does
/// (maximatch and minimatch 3 with `dot: true`): letters match in their own
/// case, the globs apply in order, and a leading `!` takes back what the
/// globs before it added.
struct Filter(Vec<FilterRule>);

struct FilterRule {
    negated: bool,
    glob: minimatch::Glob,
}

impl Filter {
    fn new(globs: &[String]) -> Result<Filter, String> {
        let mut rules = Vec::new();
        for text in globs {
            let (negated, rest) = match text.strip_prefix('!') {
                Some(rest) => (true, rest),
                None => (false, text.as_str()),
            };
            let glob = minimatch::Glob::new(rest).map_err(|why| {
                format!("has the glob `{text}`, which Brrrty doesn't read: it has {why}")
            })?;
            rules.push(FilterRule { negated, glob });
        }
        Ok(Filter(rules))
    }

    fn allows(&self, inside: &Path) -> bool {
        let names = minimatch::Names::new(inside);
        self.0.iter().fold(false, |matched, rule| {
            if rule.glob.matches(&names) {
                !rule.negated
            } else {
                matched
            }
        })
    }
}

/// Copy the collected files. Destinations claimed by two different sources are reported once
/// and skipped, so the result never depends on entry order; everything else is still copied.
fn copy_planned(c: &mut Copier) {
    let mut sources: HashMap<PathBuf, Vec<PathBuf>> = HashMap::new();
    for (source, dest) in &c.plan {
        let list = sources.entry(dest.clone()).or_default();
        if !list.contains(source) {
            list.push(source.clone());
        }
    }
    let plan = std::mem::take(&mut c.plan);
    let mut done: HashSet<PathBuf> = HashSet::new();
    let mut jobs: Vec<(PathBuf, PathBuf)> = Vec::new();
    for (source, dest) in plan {
        if !done.insert(dest.clone()) {
            continue;
        }
        let srcs = &sources[&dest];
        if srcs.len() > 1 {
            let names: Vec<String> = srcs
                .iter()
                .map(|s| root_relative(c.root, s).display().to_string())
                .collect();
            c.problems.push(
                Problem::error(
                    codes::PASSTHROUGH_COLLISION,
                    format!(
                        "passthrough files {} both write to {}",
                        names.join(" and "),
                        root_relative(c.root, &dest).display()
                    ),
                )
                .with_path(root_relative(c.root, &srcs[0]))
                .with_help("remove one of the passthrough entries, or rename one of the files"),
            );
            continue;
        }
        jobs.push((source, dest));
    }
    // Jobs whose destinations touch (one inside another, or the same file to
    // the file system) depend on which runs first: they run one at a time, in
    // walk order, as every job once did. The rest run in parallel. Results are
    // folded in walk order to keep the report stable.
    let (root, out, pages, yields) = (c.root, c.out, c.pages, &c.yields);
    let tangled = tangled_jobs(&jobs);
    let mut outcomes: Vec<Option<Copied>> = jobs
        .iter()
        .zip(&tangled)
        .map(|((source, dest), &t)| t.then(|| copy_file(source, dest, root, out, pages, yields)))
        .collect();
    let free: Vec<(usize, Copied)> = crate::io_threads::install(|| {
        jobs.par_iter()
            .enumerate()
            .filter(|&(i, _)| !tangled[i])
            .map(|(i, (source, dest))| (i, copy_file(source, dest, root, out, pages, yields)))
            .collect()
    });
    for (i, outcome) in free {
        outcomes[i] = Some(outcome);
    }
    let outcomes = outcomes.into_iter().flatten();
    for outcome in outcomes {
        c.problems.extend(outcome.problems);
        match outcome.placed {
            Some((placed, true)) => {
                c.copied += 1;
                c.files.push(placed);
            }
            Some((placed, false)) => {
                c.unchanged += 1;
                c.files.push(placed);
            }
            None => {}
        }
    }
}

/// For each job, whether its destination is the same file as another job's
/// (to the file system) or lies inside or around another job's destination.
fn tangled_jobs(jobs: &[(PathBuf, PathBuf)]) -> Vec<bool> {
    let keys: Vec<Vec<String>> = jobs.iter().map(|(_, dest)| dest_key(dest)).collect();
    let mut by_key: HashMap<&[String], Vec<usize>> = HashMap::new();
    for (i, key) in keys.iter().enumerate() {
        by_key.entry(key.as_slice()).or_default().push(i);
    }
    let mut tangled = vec![false; jobs.len()];
    for same in by_key.values().filter(|v| v.len() > 1) {
        for &i in same {
            tangled[i] = true;
        }
    }
    for (i, key) in keys.iter().enumerate() {
        for end in 1..key.len() {
            if let Some(outer) = by_key.get(&key[..end]) {
                tangled[i] = true;
                for &j in outer {
                    tangled[j] = true;
                }
            }
        }
    }
    tangled
}

/// A destination as the file system compares it, one entry per component.
/// APFS, the macOS default, ignores case and Unicode normalization.
fn dest_key(dest: &Path) -> Vec<String> {
    dest.components()
        .map(|c| fold(&c.as_os_str().to_string_lossy()))
        .collect()
}

#[cfg(target_os = "macos")]
fn fold(name: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    let lower: String = name.nfd().collect::<String>().to_lowercase();
    lower.nfd().collect()
}

#[cfg(not(target_os = "macos"))]
fn fold(name: &str) -> String {
    name.to_string()
}

/// What happened to one passthrough file.
struct Copied {
    /// The file's `(source, destination)` as reported, and whether it was
    /// copied (rather than already up to date); `None` if it failed.
    placed: Option<((PathBuf, PathBuf), bool)>,
    problems: Vec<Problem>,
}

fn copy_file(
    source: &Path,
    dest: &Path,
    root: &Path,
    out: &Path,
    pages: &HashMap<PathBuf, PathBuf>,
    yields: &HashSet<PathBuf>,
) -> Copied {
    let mut done = Copied {
        placed: None,
        problems: Vec::new(),
    };
    let meta = match fs::metadata(source) {
        Ok(m) => m,
        Err(e) => {
            done.problems.push(
                Problem::error(
                    codes::PASSTHROUGH_COPY_FAILED,
                    format!("cannot read passthrough source: {e}"),
                )
                .with_path(root_relative(root, source)),
            );
            return done;
        }
    };
    // 11ty writes both at once and the last to finish wins, so the result varies by version and
    // timing. Brrrty keeps the rendered template, which is what 11ty gives when the template is
    // slower to render (layouts, transforms), except where [`copy_wins`].
    let wins = yields.contains(dest);
    if let Some(page) = pages.get(dest) {
        // The same bytes on the same path is not worth a warning.
        let identical = matches!(
            (fs::read(source), fs::read(dest)),
            (Ok(a), Ok(b)) if a == b
        );
        if !identical {
            let (source, page_name) = (root_relative(root, source), page.display());
            let source = source.display();
            let (message, help) = if wins {
                (
                    format!(
                        "passthrough file {source} is copied over the page template {page_name} renders"
                    ),
                    "11ty writes both and which one ends up in the output depends on timing. For an .html file with no front matter in a copied folder, 11ty 3.1.6 and later normally end with the copy, so Brrrty does too. Move the file out of the folder if you meant it to be rendered.",
                )
            } else {
                (
                    format!(
                        "passthrough file {source} is not copied: template {page_name} writes the same output path"
                    ),
                    "11ty writes both and which one ends up in the output depends on timing. Brrrty always keeps the rendered template, which is what 11ty gives when the template takes longer to render. Move the file out of the passthrough folder if you meant it to be copied as is.",
                )
            };
            done.problems.push(
                Problem::warning(codes::PASSTHROUGH_OVERRIDES_PAGE, message)
                    .with_path(page)
                    .with_help(help),
            );
        }
        if !wins {
            return done;
        }
    }
    let placed = (
        root_relative(root, source),
        dest.strip_prefix(out).unwrap_or(dest).to_path_buf(),
    );
    // A page just written there is replaced whatever its size and time say.
    if !wins && is_up_to_date(&meta, dest) {
        done.placed = Some((placed, false));
        return done;
    }
    let result = dest
        .parent()
        .map_or(Ok(()), fs::create_dir_all)
        .and_then(|()| fs::copy(source, dest).map(|_| ()));
    match result {
        Ok(()) => {
            keep_times(&meta, dest);
            done.placed = Some((placed, true));
        }
        Err(e) => done.problems.push(
            Problem::error(
                codes::PASSTHROUGH_COPY_FAILED,
                format!("cannot copy file: {e}"),
            )
            .with_path(root_relative(root, source)),
        ),
    }
    done
}

/// Give a copy its source's access and modification times, as 11ty's copy
/// does (`fs.utimes` after writing), so tools that compare times, like rsync,
/// see an unchanged file as unchanged. An APFS clone already has them.
/// Like 11ty, a failure here is ignored: the bytes are in place.
fn keep_times(source: &fs::Metadata, dest: &Path) {
    let (Ok(accessed), Ok(modified)) = (source.accessed(), source.modified()) else {
        return;
    };
    if cfg!(target_os = "macos")
        && fs::metadata(dest)
            .and_then(|d| d.modified())
            .is_ok_and(|m| m == modified)
    {
        return;
    }
    // Read-only is enough to set the times of a file one owns, and works for
    // a copy of a read-only source.
    if let Ok(f) = fs::File::open(dest) {
        let _ = f.set_times(
            fs::FileTimes::new()
                .set_accessed(accessed)
                .set_modified(modified),
        );
    }
}

fn is_up_to_date(source: &fs::Metadata, dest: &Path) -> bool {
    let Ok(d) = fs::metadata(dest) else {
        return false;
    };
    match (source.modified(), d.modified()) {
        (Ok(s), Ok(d_time)) => d.len() == source.len() && d_time >= s,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jobs(dests: &[&str]) -> Vec<(PathBuf, PathBuf)> {
        dests
            .iter()
            .map(|d| (PathBuf::from("src"), PathBuf::from("/out").join(d)))
            .collect()
    }

    #[test]
    fn a_file_and_what_lies_under_it_are_tangled() {
        let t = tangled_jobs(&jobs(&["x", "x/a", "x/b/c", "y/a", "xy"]));
        assert_eq!(t, [true, true, true, false, false]);
    }

    #[test]
    fn unrelated_destinations_are_free() {
        let t = tangled_jobs(&jobs(&["a/1", "a/2", "b/1"]));
        assert_eq!(t, [false; 3]);
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn names_apfs_treats_as_one_are_tangled_on_macos() {
        let t = tangled_jobs(&jobs(&[
            "y/Name.bin",
            "y/name.bin",
            "caf\u{e9}",
            "cafe\u{301}",
            "z",
        ]));
        assert_eq!(t, [true, true, true, true, false]);
        let t = tangled_jobs(&jobs(&["D", "d/f"]));
        assert_eq!(t, [true, true]);
    }

    #[test]
    #[cfg(not(target_os = "macos"))]
    fn names_differing_by_case_are_free_elsewhere() {
        let t = tangled_jobs(&jobs(&["y/Name.bin", "y/name.bin"]));
        assert_eq!(t, [false, false]);
    }
}

#[cfg(test)]
mod filter_tests {
    use super::Filter;
    use std::path::Path;

    fn allows(globs: &[&str], path: &str) -> bool {
        let globs: Vec<String> = globs.iter().map(|g| g.to_string()).collect();
        Filter::new(&globs).unwrap().allows(Path::new(path))
    }

    // recursive-copy passes `dot: true`; the real 11ty fixture can't hold these,
    // since the artifact upload drops dot files.
    #[test]
    fn matches_dot_files() {
        assert!(allows(&["**/*.txt"], ".a.txt"));
        assert!(allows(&["**/*.txt"], ".d/a.txt"));
        assert!(allows(&["*"], ".a"));
    }

    #[test]
    fn refuses_what_it_does_not_read() {
        for glob in [
            "@(a|b)",
            "a{1..3}",
            "{a}",
            "!!a",
            "#a",
            "a\\b",
            "[!]",
            "**/a/**/b/**",
            "[",
        ] {
            assert!(Filter::new(&[glob.to_string()]).is_err(), "{glob}");
        }
    }
}
