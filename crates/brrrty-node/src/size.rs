//! Whether a site is small, by the files that may be its pages or data.
//!
//! That is asked before the config has loaded, so before it is known which folder the build writes
//! to. What a build wrote must not count, or a site would grow by being built: each build says
//! where it writes ([`note_output`]) before it does, and the next one leaves that folder out. Kept in the user's cache folder. An entry that is out of date costs time and no more.

use std::path::{Path, PathBuf};

use crate::walk_memo::{LOCKFILES, cache_folder, file_of, write_whole};

/// Up to how many files a small site has that may be pages or data, and how many bytes in them.
///
/// Frozen lists are read faster, and a menu made on every page is remembered, which counts by pages
/// times pages: on a site made of that alone, freezing wins from about 150 pages on.
const SMALL_FILES: usize = 100;
const SMALL_BYTES: u64 = 2 << 20;
/// How many files and folders of any kind are looked at to tell.
const SMALL_SEEN: usize = 5000;

/// How many output folders are remembered: a site may be built to several in turn.
const MOST_OUTPUTS: usize = 4;

/// Where the output folders of `root`'s builds are kept.
fn kept(root: &Path) -> Option<PathBuf> {
    file_of(cache_folder(root, "output-folders").as_deref(), root)
}

/// The folders in `file`, relative to the project, the last one written to first.
fn read(file: &Path) -> Vec<PathBuf> {
    std::fs::read(file)
        .ok()
        .and_then(|text| serde_json::from_slice(&text).ok())
        .unwrap_or_default()
}

/// A build of `root` is about to write to `output`, and reads its pages and data from `sources`:
/// absolute paths, or relative to `root`, with no `.` or `..` in them.
pub fn note_output(root: &Path, output: &Path, sources: &[PathBuf]) {
    if let Some(file) = kept(root) {
        note_in(&file, root, output, sources);
    }
}

/// [`note_output`], kept in `file`.
fn note_in(file: &Path, root: &Path, output: &Path, sources: &[PathBuf]) {
    let before = read(file);
    let mut now: Vec<PathBuf> = Vec::new();
    let written = root
        .join(output)
        .strip_prefix(root)
        .ok()
        .map(Path::to_path_buf);
    let earlier = before.iter().filter(|o| root.join(o).is_dir()).cloned();
    for o in written.into_iter().chain(earlier) {
        // One that holds the source is refused, or was written to before it did.
        let holds_source = sources
            .iter()
            .any(|s| root.join(s).starts_with(root.join(&o)));
        if !holds_source && !now.contains(&o) {
            now.push(o);
        }
    }
    now.truncate(MOST_OUTPUTS);
    if now != before
        && let Ok(text) = serde_json::to_vec(&now)
    {
        write_whole(file, &text);
    }
}

/// Whether the project in `root` is so small that freezing the data files' values can't pay: finding
/// out whether they can be frozen means a thread, the inspector and a look through each file the
/// config loads (0.1 to 0.6 s), while going through the values after a call takes as long as they are
/// large, and a fifth of the calls' time at most.
///
/// Stops at the limit, so a large project isn't read through to learn that it is one.
pub(crate) fn small_site(root: &Path) -> bool {
    is_small(root, &kept(root).map(|f| read(&f)).unwrap_or_default())
}

/// [`small_site`], where builds write to `outputs`.
fn is_small(root: &Path, outputs: &[PathBuf]) -> bool {
    let (mut files, mut bytes, mut seen) = (0, 0, 0);
    let mut folders = vec![PathBuf::new()];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(root.join(&folder)) else {
            continue;
        };
        for entry in entries.flatten() {
            seen += 1;
            if seen > SMALL_SEEN {
                return false;
            }
            let name = entry.file_name();
            let path = folder.join(&name);
            let name = name.to_string_lossy();
            // Links aren't followed, so this ends. What is behind one is as good as unknown.
            let Ok(kind) = entry.file_type() else {
                return false;
            };
            let left_out = || {
                name.starts_with('.')
                    || name == "node_modules"
                    || name == "_site"
                    || outputs.contains(&path)
            };
            if kind.is_symlink() {
                if entry.path().is_dir() && !left_out() {
                    return false;
                }
                continue;
            }
            if kind.is_dir() {
                if !left_out() {
                    folders.push(path);
                }
                continue;
            }
            if LOCKFILES.contains(&&*name) || !may_be_content(&name) {
                continue;
            }
            files += 1;
            bytes += entry.metadata().map_or(0, |m| m.len());
            if files > SMALL_FILES || bytes > SMALL_BYTES {
                return false;
            }
        }
    }
    true
}

/// Whether a file of this name is likely a page or data, not an image or a font.
fn may_be_content(name: &str) -> bool {
    !matches!(
        name.rsplit_once('.')
            .map(|(_, e)| e.to_ascii_lowercase())
            .as_deref(),
        Some(
            "png"
                | "jpg"
                | "jpeg"
                | "gif"
                | "webp"
                | "avif"
                | "svg"
                | "ico"
                | "woff"
                | "woff2"
                | "ttf"
                | "otf"
                | "eot"
                | "mp3"
                | "mp4"
                | "webm"
                | "ogg"
                | "pdf"
                | "zip"
                | "gz"
                | "map"
                | "css"
                | "scss"
        )
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_builds_wrote_is_left_out() {
        let t = tempfile::tempdir().unwrap();
        for folder in ["src", "out/www"] {
            std::fs::create_dir_all(t.path().join(folder)).unwrap();
            for i in 0..60 {
                std::fs::write(t.path().join(folder).join(format!("{i}.md")), "a").unwrap();
            }
        }
        let small = |output: &str| is_small(t.path(), &[PathBuf::from(output)]);
        assert!(small("out/www"));
        assert!(!small("www"), "only that folder, not each of its name");
        assert!(!is_small(t.path(), &[]));
    }

    #[test]
    fn output_folders_are_remembered_while_they_are_only_that() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().canonicalize().unwrap();
        let cache = tempfile::tempdir().unwrap();
        let file = cache.path().join("kept");
        let note = |output: &str, input: &str| {
            if Path::new(output).is_relative() {
                std::fs::create_dir_all(root.join(output)).unwrap();
            }
            let sources = [PathBuf::from(input), Path::new(input).join("_data")];
            note_in(&file, &root, Path::new(output), &sources);
            read(&file)
        };
        assert_eq!(note("a", "src"), [Path::new("a")]);
        assert_eq!(note("b", "src"), [Path::new("b"), Path::new("a")]);
        std::fs::remove_dir(root.join("b")).unwrap();
        assert_eq!(note("a", "src"), [Path::new("a")], "b is gone");
        assert_eq!(note("src", "src"), [Path::new("a")], "refused");
        assert_eq!(note("", "src"), [Path::new("a")], "refused");
        assert_eq!(note("c", "a"), [Path::new("c")], "a is the source now");
        assert_eq!(
            note(cache.path().to_str().unwrap(), "src"),
            [Path::new("c")],
            "not in it"
        );
        for o in ["d", "e", "f", "g"] {
            note(o, "src");
        }
        assert_eq!(read(&file).len(), MOST_OUTPUTS);
    }
}
