//! What a build still holds in memory when it returns: all of its pages' data where the process
//! ends with it (`build_last`), and none of it where more builds may follow (`brrrty serve`).

use std::alloc::{GlobalAlloc, Layout, System};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicIsize, Ordering};

use brrrty_core::{BuildOptions, BuildReport, build, build_last};
use brrrty_markdown::{MarkdownIt, MarkdownRenderer};

/// The bytes that are allocated and not freed yet.
static LIVE: AtomicIsize = AtomicIsize::new(0);

struct Counting;

// SAFETY: every call goes to the system's allocator as it came.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        LIVE.fetch_add(l.size() as isize, Ordering::Relaxed);
        unsafe { System.alloc(l) }
    }

    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        LIVE.fetch_sub(l.size() as isize, Ordering::Relaxed);
        unsafe { System.dealloc(p, l) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

const PAGES: usize = 20;
/// The words in each page's own front matter, each a value of its own.
const WORDS: usize = 2_000;

type Build = fn(&BuildOptions, &dyn MarkdownRenderer) -> BuildReport;

/// The bytes that `how` leaves allocated.
fn left_by(how: Build, root: &Path) -> isize {
    let opts = BuildOptions {
        node_major: None,
        write_to: None,
        configured_output: None,
        run_mode: Default::default(),
        root: root.to_path_buf(),
        input: PathBuf::from("."),
        output: PathBuf::from("_site"),
        passthrough: Vec::new(),
        strict: false,
        config: Default::default(),
        js: Default::default(),
    };
    let before = LIVE.load(Ordering::Relaxed);
    let report = how(&opts, &MarkdownIt::new());
    assert!(!report.has_errors(), "{:?}", report.problems);
    assert_eq!(report.written, PAGES);
    drop(report);
    LIVE.load(Ordering::Relaxed) - before
}

#[test]
fn only_the_last_build_leaves_its_pages_data() {
    let t = tempfile::tempdir().unwrap();
    for i in 0..PAGES {
        let words: Vec<String> = (0..WORDS).map(|w| format!("page {i} word {w}")).collect();
        let body = format!("---\nwords: [{}]\n---\nPage\n", words.join(", "));
        fs::write(t.path().join(format!("p{i}.md")), body).unwrap();
    }
    // What is made once for all builds.
    left_by(build, t.path());
    // A word is at least its text.
    let data = (PAGES * WORDS * "page 1 word 1".len()) as isize;
    let freed = left_by(build, t.path());
    assert!(freed < data / 4, "a build leaves {freed} bytes of {data}");
    let kept = left_by(build_last, t.path());
    assert!(kept > data, "the last build leaves {kept} bytes of {data}");
}
