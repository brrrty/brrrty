use brrrty_core::codes;
use std::process::Command;

#[test]
fn version_flag_prints_name_and_version() {
    let out = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .arg("--version")
        .output()
        .unwrap();
    assert!(out.status.success());
    assert_eq!(
        String::from_utf8(out.stdout).unwrap().trim(),
        concat!("brrrty ", env!("CARGO_PKG_VERSION"))
    );
}

#[test]
fn unknown_subcommand_is_usage_error() {
    let out = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .arg("frobnicate")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
}

fn site(files: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (rel, body) in files {
        let p = dir.path().join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, body).unwrap();
    }
    dir
}

#[path = "support/watch.rs"]
mod watch;

fn run_in(root: &std::path::Path, args: &[&str]) -> std::process::Output {
    watch::started();
    Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .args(args)
        .current_dir(root)
        .output()
        .unwrap()
}

fn stdout(o: &std::process::Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn stderr(o: &std::process::Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

#[test]
fn builds_and_prints_summary() {
    let dir = site(&[("src/index.md", "# Hi\n")]);
    let out = run_in(dir.path(), &["build", "--input", "src"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(stdout(&out).starts_with("Wrote 1 file, copied 0 files in "));
    assert!(dir.path().join("_site/index.html").exists());
}

#[test]
fn quiet_suppresses_summary() {
    let dir = site(&[("src/index.md", "# Hi\n")]);
    let out = run_in(dir.path(), &["--input", "src", "--quiet"]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(stdout(&out), "");
}

#[test]
fn bare_command_means_build() {
    let dir = site(&[("src/index.md", "# Hi\n")]);
    let out = run_in(dir.path(), &["--input", "src"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(dir.path().join("_site/index.html").exists());
}

#[test]
fn errors_exit_1_and_show_location_and_issue_link() {
    let dir = site(&[
        ("src/bad.md", "---\ntitle: [oops\n---\nbody\n"),
        ("src/c.11ty.js", "module.exports = '{{ secret }}';\n"),
    ]);
    let out = run_in(dir.path(), &["--input", "src"]);
    assert_eq!(out.status.code(), Some(1));
    let err = stderr(&out);
    assert!(
        err.contains(codes::FRONT_MATTER_INVALID) && err.contains("bad.md"),
        "{err}"
    );
    assert!(err.contains("title: [oops"), "{err}");
    assert!(!err.contains("{{ secret }}"), "{err}");
    assert!(
        err.contains("https://github.com/brrrty/brrrty/issues/new?title=Unsupported"),
        "{err}"
    );
    assert!(err.contains("errors"), "{err}");
}

#[test]
fn refuses_output_over_source() {
    let dir = site(&[("src/index.md", "# Hi\n")]);
    let out = run_in(dir.path(), &["--input", "src", "--output", "src"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr(&out).contains(codes::OUTPUT_OVERLAPS_SOURCE));
}

#[test]
fn issue_url_is_encoded() {
    assert_eq!(
        brrrty::issue_url("a b", "c&d"),
        "https://github.com/brrrty/brrrty/issues/new?title=a%20b&body=c%26d"
    );
}

#[test]
fn top_level_args_with_subcommand_is_usage_error() {
    let dir = site(&[("src/index.md", "# Hi\n")]);
    let out = run_in(dir.path(), &["--input", "src", "build"]);
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn problem_location_appears_once_and_counts_are_singular() {
    let dir = site(&[("src/bad.md", "---\ntitle: [oops\n---\nbody\n")]);
    let out = run_in(dir.path(), &["--input", "src"]);
    let err = stderr(&out);
    assert_eq!(err.matches("bad.md:3:1").count(), 1, "{err}");
    assert!(err.contains("1 error, 0 warnings"), "{err}");
}

#[test]
fn unsupported_without_snippet_keeps_path_in_message() {
    let dir = site(&[("src/c.11ty.js", "x\n")]);
    let err = stderr(&run_in(dir.path(), &["--input", "src"]));
    assert!(err.contains("c.11ty.js: "), "{err}");
}

#[test]
fn missing_input_names_the_path_once() {
    let dir = site(&[("other/index.md", "x\n")]);
    let out = run_in(dir.path(), &["--input", "nope"]);
    assert_eq!(out.status.code(), Some(1));
    let err = stderr(&out);
    assert!(err.contains(codes::INPUT_MISSING), "{err}");
    assert_eq!(err.matches("nope").count(), 1, "{err}");
}

#[test]
fn file_as_input_names_the_path() {
    let dir = site(&[("page.md", "x\n")]);
    let out = run_in(dir.path(), &["--input", "page.md"]);
    assert_eq!(out.status.code(), Some(1));
    let err = stderr(&out);
    assert!(err.contains(codes::INPUT_NOT_A_DIRECTORY), "{err}");
    assert!(err.contains("page.md"), "{err}");
    assert!(!err.contains("× :"), "{err}");
}

#[test]
fn issue_link_for_11ty_js_templates_names_the_full_extension() {
    let dir = site(&[("src/a.11ty.js", "x\n"), ("src/b.11ty.cjs", "x\n")]);
    let err = stderr(&run_in(dir.path(), &["--input", "src"]));
    assert!(err.contains("%20.11ty.js%20templates"), "{err}");
    assert!(err.contains("%20.11ty.cjs%20templates"), "{err}");
    assert!(!err.contains("Unsupported%3A%20.js%20"), "{err}");
}

#[test]
fn strict_stops_at_the_first_error_but_not_for_warnings() {
    let dir = site(&[
        ("src/bad1.md", "---\ntitle: [oops\n---\nx\n"),
        ("src/bad2.md", "---\ntitle: [oops\n---\nx\n"),
    ]);
    let out = run_in(dir.path(), &["--input", "src", "--strict"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stderr(&out).contains("1 error, 0 warnings"),
        "{}",
        stderr(&out)
    );

    let ok = site(&[("src/index.md", "# Hi\n")]);
    let out = run_in(
        ok.path(),
        &["--input", "src", "--strict", "--passthrough", "src/missing"],
    );
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(
        stderr(&out).contains(codes::PASSTHROUGH_MISSING),
        "{}",
        stderr(&out)
    );
}

#[test]
fn strict_help_describes_stopping_at_the_first_error() {
    let out = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .args(["build", "--help"])
        .output()
        .unwrap();
    assert!(stdout(&out).contains("Stop at the first error (for CI)"));
}

#[test]
fn error_snippet_uses_root_relative_path() {
    let dir = site(&[
        ("src/bad.md", "---\ntitle: [unclosed\n---\nbody\n"),
        ("src/posts/raw.md", "{{ x }}\n"),
    ]);
    let out = run_in(dir.path(), &["build", "--input", "src"]);
    let err = stderr(&out);
    assert!(err.contains("src/bad.md:"), "{err}");
    assert!(err.contains("title: [unclosed"), "{err}");
}

#[test]
fn plugin_only_extensions_exit_zero() {
    let dir = site(&[
        ("src/a.webc", "x"),
        ("src/b.pug", "x"),
        ("src/i.md", "hi\n"),
    ]);
    let out = run_in(dir.path(), &["build", "--input", "src"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
}

#[cfg(unix)]
#[test]
fn dangling_symlink_exits_zero() {
    let dir = site(&[("src/i.md", "hi\n")]);
    std::os::unix::fs::symlink("nowhere.md", dir.path().join("src/dangling.md")).unwrap();
    let out = run_in(dir.path(), &["build", "--input", "src"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
}

#[test]
fn input_outside_the_root_builds_without_crashing() {
    let dir = site(&[
        ("site/.gitignore", "drafts\n"),
        ("real/index.md", "# Hi\n"),
        ("real/drafts/a.md", "draft\n"),
        ("real/.eleventyignore", "drafts\n"),
    ]);
    let root = dir.path().join("site");
    let out = run_in(&root, &["build", "--input", "../real"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(root.join("_site/index.html").exists());
    assert!(!root.join("_site/drafts").exists());
}

/// 11ty reads `.gitignore` by default: a file it lists is not built, with or
/// without a Rhai config that doesn't call `set_use_gitignore`.
#[test]
fn gitignore_ignores_files_by_default() {
    for config in [None, Some("#{ dir: #{ input: \"src\" } }")] {
        let mut files = vec![
            (".gitignore", "src/ignored.md\n"),
            ("src/index.md", "hi\n"),
            ("src/ignored.md", "there\n"),
        ];
        if let Some(c) = config {
            files.push(("brrrty.config.rhai", c));
        }
        let dir = site(&files);
        let out = run_in(dir.path(), &["build", "--input", "src"]);
        assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
        assert!(dir.path().join("_site/index.html").exists());
        assert!(!dir.path().join("_site/ignored/index.html").exists());
    }
}

/// Eleventy's `slug` and `slugify` stringify a `Date` as JavaScript does,
/// in the local zone and with the zone's name, and `url` throws on one.
/// node with `@11ty/eleventy/src/Filters/{Slug,Slugify,Url}.js` on
/// `new Date(Date.UTC(2026, 2, 4))`, the `page.date` of `date: 2026-03-04`.
#[test]
fn slug_of_a_date_prints_it_in_the_local_zone() {
    let cases = [
        (
            "UTC",
            "wed-mar-04-2026-00:00:00-gmt+0000-(coordinated-universal-time)",
            "wed-mar-04-2026-00-00-00-gmt-0000-coordinated-universal-time",
        ),
        (
            "America/New_York",
            "tue-mar-03-2026-19:00:00-gmt-0500-(eastern-standard-time)",
            "tue-mar-03-2026-19-00-00-gmt-0500-eastern-standard-time",
        ),
    ];
    for (tz, slug, slugify) in cases {
        let dir = site(&[
            (
                "src/index.liquid",
                "---\ndate: 2026-03-04\n---\n{{ page.date | slug }}|{{ page.date | slugify }}",
            ),
            (
                "src/url.liquid",
                "---\ndate: 2026-03-04\n---\n{{ page.date | url }}",
            ),
        ]);
        let out = Command::new(env!("CARGO_BIN_EXE_brrrty"))
            .args(["--input", "src"])
            .env("TZ", tz)
            .current_dir(dir.path())
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "{tz}: {}", stderr(&out));
        assert!(
            stderr(&out).contains("url.startsWith is not a function"),
            "{tz}: {}",
            stderr(&out)
        );
        let html = std::fs::read_to_string(dir.path().join("_site/index.html")).unwrap();
        assert_eq!(html, format!("{slug}|{slugify}"), "{tz}");
    }
}

#[test]
fn the_config_sets_the_folders_and_flags_win() {
    let d = site(&[
        (
            "brrrty.config.rhai",
            "#{ dir: #{ input: \"src\", output: \"dist\" } }\n",
        ),
        ("src/a.md", "a\n"),
        ("other/b.md", "b\n"),
    ]);
    let o = run_in(d.path(), &["build", "--quiet"]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(d.path().join("dist/a/index.html").is_file());
    // 11ty's command line overrides its config's `dir`.
    let o = run_in(
        d.path(),
        &["build", "--quiet", "--input", "other", "--output", "out"],
    );
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(d.path().join("out/b/index.html").is_file());
    assert!(!d.path().join("out/a").exists());
}

#[test]
fn a_config_error_stops_before_building() {
    let d = site(&[
        ("brrrty.config.rhai", "let a = 1;\nlet b = ;\n"),
        ("a.md", "a\n"),
    ]);
    let o = run_in(d.path(), &["build"]);
    assert_eq!(o.status.code(), Some(1));
    let err = stderr(&o);
    assert!(err.contains(codes::CONFIG_SYNTAX), "{err}");
    assert!(err.contains("brrrty.config.rhai:2:9"), "{err}");
    assert!(!d.path().join("_site").exists());
}

/// A `TZ` that names no zone in the bundled tz data stops the build: Node
/// would quietly use UTC or the system zone, so local dates could differ.
#[test]
fn a_tz_that_names_no_zone_is_an_error() {
    let d = site(&[("a.md", "a\n")]);
    for tz in ["America/Chigaco", "EST5EDT,M3.2.0,M11.1.0"] {
        let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
            .current_dir(d.path())
            .env("TZ", tz)
            .output()
            .unwrap();
        assert_eq!(o.status.code(), Some(1));
        let err = stderr(&o);
        assert!(err.contains(codes::TZ_INVALID), "{err}");
        assert!(err.contains(&format!("TZ is `{tz}`")), "{err}");
        assert!(!d.path().join("_site").exists());
    }
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(d.path())
        .env("TZ", "asia/tokyo")
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
}

#[test]
fn a_bad_source_date_epoch_is_an_error() {
    let d = site(&[("a.md", "a\n")]);
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(d.path())
        .env("SOURCE_DATE_EPOCH", "soon")
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(1));
    assert!(
        stderr(&o).contains(codes::SOURCE_DATE_EPOCH_INVALID),
        "{}",
        stderr(&o)
    );
}

#[test]
fn rhai_data_files_work_without_a_config_and_follow_source_date_epoch() {
    // 2023-11-14T12:00:00Z
    let d = site(&[
        ("src/_data/ms.rhai", "get_time(now())"),
        ("src/_data/site.rhai", "#{ name: \"Mine\" }"),
        ("src/_data/site.js", "module.exports = () => ({});"),
        ("src/index.liquid", "{{ site.name }} {{ ms }}"),
    ]);
    let out = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .args(["--input", "src"])
        .env("SOURCE_DATE_EPOCH", "1699963200")
        .current_dir(d.path())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let html = std::fs::read_to_string(d.path().join("_site/index.html")).unwrap();
    assert_eq!(html, "Mine 1699963200000");
    // The shadowed JavaScript file is a note, not a warning or an error.
    assert!(stderr(&out).contains("site.rhai supplies this key"));
    assert!(
        stderr(&out).contains("0 errors, 0 warnings, 1 note"),
        "{}",
        stderr(&out)
    );
}

/// A strikethrough across a CRLF inside a list item used to overflow an integer in the
/// markdown-it port (a panic in debug builds). It renders as markdown-it 14 does (printed by
/// Node) in every build, on many pages at once across the Rayon workers. Panic containment for
/// a page is covered by `script_panics_are_problems_not_crashes` here and by brrrty-core's
/// `renderer_panics_refuse_their_pages_on_every_thread`.
#[test]
fn a_strikethrough_across_crlf_in_a_list_renders() {
    let mut files = vec![("src/ok.md".to_string(), "# fine\n".to_string())];
    for i in 0..24 {
        files.push((format!("src/bad{i}.md"), "2) `~~中\r\n---~~(![i](u)".into()));
    }
    let files: Vec<(&str, &str)> = files
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let t = site(&files);
    let out = run_in(t.path(), &[]);
    let err = stderr(&out);
    assert_eq!(out.status.code(), Some(0), "{err}");
    assert_eq!(
        std::fs::read_to_string(t.path().join("_site/src/ok/index.html")).unwrap(),
        "<h1>fine</h1>\n"
    );
    for i in 0..24 {
        assert_eq!(
            std::fs::read_to_string(t.path().join(format!("_site/src/bad{i}/index.html"))).unwrap(),
            "<ol start=\"2\">\n<li>`<s>中\n---</s>(<img src=\"u\" alt=\"i\"></li>\n</ol>\n"
        );
    }
}

/// Outside containment the hook still reports the bug and exits 101.
#[cfg(debug_assertions)]
#[test]
fn an_uncontained_panic_is_a_bug_report_and_101() {
    let t = site(&[]);
    let out = run_in(t.path(), &["--__panic"]);
    assert_eq!(out.status.code(), Some(101));
    let err = stderr(&out);
    assert!(err.contains("Brrrty hit an internal bug"), "{err}");
    assert!(err.contains("deliberate test panic"), "{err}");
    assert!(err.contains("issues/new?"), "{err}");
}

/// A panic while a script runs is a Problem through the real binary, panic hook and all: at the
/// config's top level it stops the build (exit 1), in a data file it refuses the pages that use
/// its data, and in a filter or collection it refuses its pages. Debug builds only, where
/// scripts can call `__brrrty_test_panic()`.
#[cfg(debug_assertions)]
#[test]
fn script_panics_are_problems_not_crashes() {
    let top = site(&[
        ("brrrty.config.rhai", "__brrrty_test_panic();\n"),
        ("a.md", "a\n"),
    ]);
    let o = run_in(top.path(), &[]);
    let err = stderr(&o);
    assert_eq!(o.status.code(), Some(1), "{err}");
    assert!(err.contains(codes::CONFIG_ERROR), "{err}");
    assert!(err.contains("deliberate test panic from a script"), "{err}");
    assert!(!err.contains("internal bug"), "{err}");

    let data = site(&[
        ("_data/boom.rhai", "__brrrty_test_panic()"),
        ("uses.liquid", "{{ boom }}"),
        ("ok.md", "ok\n"),
    ]);
    let o = run_in(data.path(), &[]);
    let err = stderr(&o);
    assert_eq!(o.status.code(), Some(1), "{err}");
    assert!(err.contains(codes::DATA_RHAI_ERROR), "{err}");
    assert!(err.contains("deliberate test panic from a script"), "{err}");
    assert!(!err.contains("internal bug"), "{err}");

    let filter = site(&[
        (
            "brrrty.config.rhai",
            "config.add_filter(\"boom\", |v| __brrrty_test_panic());\n\
             config.add_collection(\"bad\", |api| __brrrty_test_panic());\n",
        ),
        ("f.liquid", "{{ 1 | boom }}"),
        ("c.liquid", "{{ collections.bad }}"),
        ("ok.md", "ok\n"),
    ]);
    let o = run_in(filter.path(), &[]);
    let err = stderr(&o);
    assert_eq!(o.status.code(), Some(1), "{err}");
    assert!(
        err.contains("filter `boom` failed: deliberate test panic"),
        "{err}"
    );
    assert_eq!(err.matches("deliberate test panic").count(), 3, "{err}");
    assert!(!err.contains("internal bug"), "{err}");
    assert!(filter.path().join("_site/ok/index.html").is_file());
    assert!(!filter.path().join("_site/f/index.html").exists());
    assert!(!filter.path().join("_site/c/index.html").exists());
}

/// A feed post nested 100,000 elements deep used to overflow the stack and abort (exit 134).
/// Its feed is now refused with `feed-failed` (11ty's posthtml runs out of stack and stops the
/// build), and every other page is written.
#[test]
fn a_deeply_nested_feed_post_refuses_the_feed_not_the_build() {
    let deep = format!(
        "---\ntags: posts\ntitle: Deep\n---\n{}x{}\n",
        "<div>".repeat(100_000),
        "</div>".repeat(100_000)
    );
    let t = site(&[
        (
            "brrrty.config.rhai",
            "config.add_plugin(\"rss\", #{ type: \"atom\", output_path: \"/feed.xml\", \
             collection: #{ name: \"posts\" }, metadata: #{ title: \"T\", base: \"https://example.com/\" } });\n",
        ),
        ("posts/deep.html", deep.as_str()),
        ("posts/ok.md", "---\ntags: posts\ntitle: Ok\n---\nok\n"),
        ("index.md", "home\n"),
    ]);
    let out = run_in(t.path(), &[]);
    let err = stderr(&out);
    assert_eq!(out.status.code(), Some(1), "{err}");
    assert!(err.contains("feed-failed"), "{err}");
    assert!(err.contains("more than 2000 deep"), "{err}");
    assert!(!t.path().join("_site/feed.xml").exists());
    assert!(t.path().join("_site/index.html").is_file());
    assert!(t.path().join("_site/posts/ok/index.html").is_file());
}

/// Runs `brrrty args` in `root` with stdout and stderr connected to pipes
/// whose read ends are already closed, as in `brrrty build 2>&1 | head -1`
/// once `head` exits: every write fails with a broken pipe.
fn run_with_closed_pipes(root: &std::path::Path, args: &[&str]) -> std::process::ExitStatus {
    let mut child = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .args(args)
        .current_dir(root)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    drop(child.stdout.take());
    drop(child.stderr.take());
    child.wait().unwrap()
}

/// A closed stdout or stderr doesn't abort (exit 134) or panic: the build
/// runs, and the exit code is the build's own.
#[test]
fn a_closed_output_pipe_keeps_the_builds_exit_code() {
    let mut files: Vec<(String, String)> = (0..30)
        .map(|i| (format!("bad{i}.njk"), "{{ nope | nofilter }}\n".to_string()))
        .collect();
    files.push(("ok.md".to_string(), "ok\n".to_string()));
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let t = site(&refs);
    let status = run_with_closed_pipes(t.path(), &[]);
    assert_eq!(status.code(), Some(1), "{status:?}");
    assert!(t.path().join("_site/ok/index.html").exists());

    let clean = site(&[("a.md", "a\n")]);
    let status = run_with_closed_pipes(clean.path(), &[]);
    assert_eq!(status.code(), Some(0), "{status:?}");

    let logs = site(&[
        ("brrrty.config.rhai", "print(\"hi\");\ndebug(\"there\");\n"),
        ("a.njk", "{{ \"x\" | log }}\n"),
    ]);
    let status = run_with_closed_pipes(logs.path(), &[]);
    assert_eq!(status.code(), Some(0), "{status:?}");
    assert_eq!(
        std::fs::read_to_string(logs.path().join("_site/a/index.html")).unwrap(),
        "x\n"
    );
}

/// The panic hook itself doesn't panic on a closed stderr: still 101.
#[cfg(debug_assertions)]
#[test]
fn a_closed_stderr_keeps_the_bug_reports_exit_code() {
    let t = site(&[]);
    let status = run_with_closed_pipes(t.path(), &["--__panic"]);
    assert_eq!(status.code(), Some(101), "{status:?}");
}

/// A Rhai port of a Fisher-Yates `shuffle` filter, and a page that lists
/// twelve items through it.
const RANDOM_SITE: &[(&str, &str)] = &[
    (
        "brrrty.config.rhai",
        r#"config.add_random_filter("shuffle", |arr| {
    let a = if truthy(arr) { arr } else { [] };
    let i = a.len() - 1;
    while i > 0 {
        let j = (random() * (i + 1)).floor().to_int();
        let t = a[i];
        a[i] = a[j];
        a[j] = t;
        i -= 1;
    }
    a
});
"#,
    ),
    (
        "src/index.njk",
        "{{ [1,2,3,4,5,6,7,8,9,10,11,12] | shuffle | join(',') }}",
    ),
    (
        "src/list.njk",
        "---\npagination:\n  data: items\n  size: 1\nitems: [a, b]\n---\n{{ [1,2,3,4,5,6,7,8,9,10,11,12] | shuffle | join(',') }}",
    ),
];

fn random_build(root: &std::path::Path, seed: Option<&str>) -> (std::process::Output, String) {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_brrrty"));
    cmd.args(["build", "--input", "src"]).current_dir(root);
    match seed {
        Some(s) => cmd.env("BRRRTY_RANDOM_SEED", s),
        None => cmd.env_remove("BRRRTY_RANDOM_SEED"),
    };
    let out = cmd.output().unwrap();
    let page = |rel: &str| std::fs::read_to_string(root.join("_site").join(rel)).unwrap();
    let pages = format!(
        "{}|{}|{}",
        page("index.html"),
        page("list/index.html"),
        page("list/1/index.html")
    );
    (out, pages)
}

#[test]
fn a_random_filter_builds_with_a_note_and_a_seed_repeats_it() {
    let dir = site(RANDOM_SITE);
    let (out, first) = random_build(dir.path(), None);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let err = stderr(&out);
    assert!(err.contains("random-output"), "{err}");
    assert!(err.contains("src/index.njk"), "{err}");
    assert!(err.ends_with("0 errors, 0 warnings, 2 notes\n"), "{err}");
    // Unseeded, the pages differ from build to build, as 11ty's do: twelve
    // items have 479,001,600 orders, three pages of them.
    let (_, second) = random_build(dir.path(), None);
    assert_ne!(first, second);
    assert!(err.contains("set BRRRTY_RANDOM_SEED"), "{err}");
    // Seeded, every build writes the same pages, and another seed others.
    let (seeded, a) = random_build(dir.path(), Some("tortoise"));
    let err = stderr(&seeded);
    assert!(err.contains("BRRRTY_RANDOM_SEED is set"), "{err}");
    assert!(!err.contains("set BRRRTY_RANDOM_SEED"), "{err}");
    let (_, b) = random_build(dir.path(), Some("tortoise"));
    assert_eq!(a, b);
    let (_, c) = random_build(dir.path(), Some("other"));
    assert_ne!(a, c);
    // Each page draws its own: the pages aren't all in one order.
    let orders: std::collections::BTreeSet<&str> = a.split('|').collect();
    assert_eq!(orders.len(), 3, "{a}");
    for order in a.split('|') {
        let mut n: Vec<u32> = order.split(',').map(|x| x.parse().unwrap()).collect();
        n.sort();
        assert_eq!(n, (1..=12).collect::<Vec<_>>());
    }
}

/// 11ty reads `dir.data` for global data, whatever the folder is called.
#[test]
fn the_config_can_name_the_data_folder() {
    let d = site(&[
        (
            "brrrty.config.rhai",
            "#{ dir: #{ input: \"src\", output: \"dist\", data: \"data\" } }\n",
        ),
        ("src/data/site.json", "{\"greeting\":\"hello\"}"),
        ("src/data/nested/deep.json", "{\"word\":\"deep\"}"),
        (
            "src/index.njk",
            "---\npermalink: /index.html\n---\n{{ site.greeting }} {{ nested.deep.word }}",
        ),
    ]);
    let o = run_in(d.path(), &["build", "--quiet"]);
    assert!(o.status.success(), "{}", stderr(&o));
    let html = std::fs::read_to_string(d.path().join("dist/index.html")).unwrap();
    assert_eq!(html, "hello deep");
    // The data folder is not built as pages.
    assert!(!d.path().join("dist/data").exists());
}

/// `eleventy.directories.data` follows `dir.data`, and a data folder can sit
/// below the input folder's top level.
#[test]
fn a_nested_data_folder_is_read_and_reported() {
    let d = site(&[
        (
            "brrrty.config.rhai",
            "#{ dir: #{ input: \"src\", output: \"dist\", data: \"content/data\" } }\n",
        ),
        ("src/content/data/site.json", "{\"greeting\":\"hello\"}"),
        (
            "src/index.njk",
            "---\npermalink: /index.html\n---\n{{ site.greeting }} {{ eleventy.directories.data }}",
        ),
    ]);
    let o = run_in(d.path(), &["build", "--quiet"]);
    assert!(o.status.success(), "{}", stderr(&o));
    let html = std::fs::read_to_string(d.path().join("dist/index.html")).unwrap();
    assert_eq!(html, "hello ./src/content/data/");
    assert!(!d.path().join("dist/content").exists());
}

fn formats_site(config: &str) -> tempfile::TempDir {
    site(&[
        ("brrrty.config.rhai", config),
        ("src/index.njk", "---\npermalink: /index.html\n---\nhi"),
        ("src/raw.html", "---\npermalink: /raw.html\n---\nx"),
        ("src/note.md", "---\npermalink: /note.html\n---\nm"),
        ("src/l.liquid", "---\npermalink: /l.html\n---\nl"),
    ])
}

/// `templateFormats` picks which templates 11ty builds; a file in another
/// format is neither rendered nor copied.
#[test]
fn the_config_can_limit_the_template_formats() {
    let d = formats_site(
        "#{ dir: #{ input: \"src\", output: \"dist\" }, templateFormats: [\"njk\", \"md\"] }\n",
    );
    let o = run_in(d.path(), &["build", "--quiet"]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(d.path().join("dist/index.html").exists());
    assert!(d.path().join("dist/note.html").exists());
    assert!(!d.path().join("dist/raw.html").exists());
    assert!(!d.path().join("dist/l.html").exists());
}

/// A list that has `html` builds `.html` files too.
#[test]
fn template_formats_with_html_build_html_files() {
    let d = formats_site(
        "#{ dir: #{ input: \"src\", output: \"dist\" }, templateFormats: [\"njk\", \"html\"] }\n",
    );
    let o = run_in(d.path(), &["build", "--quiet"]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert_eq!(
        std::fs::read_to_string(d.path().join("dist/raw.html")).unwrap(),
        "x"
    );
    assert!(!d.path().join("dist/note.html").exists());
}

/// An extension in `templateFormats` that is no template language is copied through as is.
#[test]
fn a_non_template_extension_in_template_formats_is_copied() {
    let d = formats_site(
        "config.set_template_formats([\"md\", \"jpg\"]);\n#{ dir: #{ input: \"src\", output: \"dist\" } }\n",
    );
    std::fs::write(d.path().join("src/pic.jpg"), "JPGDATA").unwrap();
    std::fs::create_dir_all(d.path().join("src/img")).unwrap();
    std::fs::write(d.path().join("src/img/B.JPG"), "UP").unwrap();
    let o = run_in(d.path(), &["build", "--quiet"]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(d.path().join("dist/note.html").exists());
    assert_eq!(
        std::fs::read(d.path().join("dist/pic.jpg")).unwrap(),
        b"JPGDATA"
    );
    assert_eq!(
        std::fs::read(d.path().join("dist/img/B.JPG")).unwrap(),
        b"UP"
    );
    assert!(!d.path().join("dist/index.html").exists());
}

/// A plugin-only extension listed in `templateFormats` (no `addExtension`) is copied as is, as
/// 11ty does; an unlisted one still gets the plugin-only warning.
#[test]
fn a_listed_plugin_only_extension_is_copied_and_an_unlisted_one_warned() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    std::fs::write(
        root.join("brrrty.config.rhai"),
        "config.set_template_formats([\"md\", \"pug\"]);\n",
    )
    .unwrap();
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(root.join("src/index.md"), "# hi").unwrap();
    std::fs::write(root.join("src/a.pug"), "PUGDATA").unwrap();
    std::fs::write(root.join("src/b.hbs"), "x").unwrap();
    let o = run_in(root, &["build", "--input", "src"]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert_eq!(std::fs::read(root.join("_site/a.pug")).unwrap(), b"PUGDATA");
    let err = stderr(&o);
    assert!(!err.contains("`.pug`"), "{err}");
    assert!(err.contains("`.hbs`"), "{err}");
}

/// The copy lands at the input-relative path when the input folder lies outside the project.
#[test]
fn a_copied_extension_works_with_an_input_outside_the_project() {
    let d = tempfile::tempdir().unwrap();
    let proj = d.path().join("proj");
    let real = d.path().join("real");
    std::fs::create_dir_all(&proj).unwrap();
    std::fs::create_dir_all(&real).unwrap();
    std::fs::write(
        proj.join("brrrty.config.rhai"),
        "config.set_template_formats([\"md\", \"jpg\"]);\n",
    )
    .unwrap();
    std::fs::write(real.join("index.md"), "# hi").unwrap();
    std::fs::write(real.join("pic.jpg"), "JPGDATA").unwrap();
    let o = run_in(&proj, &["build", "--quiet", "--input", "../real"]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert_eq!(
        std::fs::read(proj.join("_site/pic.jpg")).unwrap(),
        b"JPGDATA"
    );
}

/// The copy lands at the input-relative path when the input folder is a symlink.
#[cfg(unix)]
#[test]
fn a_copied_extension_works_with_a_symlinked_input() {
    let d = tempfile::tempdir().unwrap();
    let proj = d.path().join("proj");
    let real = d.path().join("real");
    std::fs::create_dir_all(&proj).unwrap();
    std::fs::create_dir_all(&real).unwrap();
    std::os::unix::fs::symlink("../real", proj.join("src")).unwrap();
    std::fs::write(
        proj.join("brrrty.config.rhai"),
        "config.set_template_formats([\"md\", \"jpg\"]);\n",
    )
    .unwrap();
    std::fs::write(real.join("index.md"), "# hi").unwrap();
    std::fs::write(real.join("pic.jpg"), "JPGDATA").unwrap();
    let o = run_in(&proj, &["build", "--quiet", "--input", "src"]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(proj.join("_site/index.html").exists());
    assert_eq!(
        std::fs::read(proj.join("_site/pic.jpg")).unwrap(),
        b"JPGDATA"
    );
    assert!(!proj.join("_site/src").exists());
}

/// `set_template_formats` replaces the list; `add_template_formats` adds to it.
#[test]
fn add_template_formats_is_additive() {
    let d = formats_site(
        "config.set_template_formats([\"njk\"]);\nconfig.add_template_formats(\"liquid\");\n#{ dir: #{ input: \"src\", output: \"dist\" } }\n",
    );
    let o = run_in(d.path(), &["build", "--quiet"]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(d.path().join("dist/index.html").exists());
    assert!(d.path().join("dist/l.html").exists());
    assert!(!d.path().join("dist/note.html").exists());
    assert!(!d.path().join("dist/raw.html").exists());
}

/// Adding a format to the defaults changes nothing that was already built.
#[test]
fn add_template_formats_keeps_the_defaults() {
    let d = formats_site(
        "config.add_template_formats(\"liquid\");\n#{ dir: #{ input: \"src\", output: \"dist\" } }\n",
    );
    let o = run_in(d.path(), &["build", "--quiet"]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(d.path().join("dist/raw.html").exists());
    assert!(d.path().join("dist/note.html").exists());
}

/// 11ty: the `setTemplateFormats` call wins over the returned `templateFormats`.
#[test]
fn set_template_formats_wins_over_the_returned_key() {
    let d = formats_site(
        "config.set_template_formats([\"njk\"]);\n#{ dir: #{ input: \"src\", output: \"dist\" }, templateFormats: [\"md\"] }\n",
    );
    let o = run_in(d.path(), &["build", "--quiet"]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(d.path().join("dist/index.html").exists());
    assert!(!d.path().join("dist/note.html").exists());
}

/// 11ty: an empty string is falsy, so the defaults build.
#[test]
fn an_empty_returned_template_formats_string_builds_the_defaults() {
    let d =
        formats_site("#{ dir: #{ input: \"src\", output: \"dist\" }, templateFormats: \"\" }\n");
    let o = run_in(d.path(), &["build", "--quiet"]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(d.path().join("dist/index.html").exists());
    assert!(d.path().join("dist/raw.html").exists());
}

#[test]
fn an_empty_set_template_formats_string_builds_the_defaults() {
    let d = formats_site(
        "config.set_template_formats(\"\");\n#{ dir: #{ input: \"src\", output: \"dist\" } }\n",
    );
    let o = run_in(d.path(), &["build", "--quiet"]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(d.path().join("dist/index.html").exists());
    assert!(d.path().join("dist/raw.html").exists());
}

/// An empty list is truthy in 11ty: it builds nothing.
#[test]
fn an_empty_template_formats_list_builds_nothing() {
    let d = formats_site("#{ dir: #{ input: \"src\", output: \"dist\" }, templateFormats: [] }\n");
    let o = run_in(d.path(), &["build", "--quiet"]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(!d.path().join("dist/index.html").exists());
}

/// 11ty trims and lowercases names: `NJK` builds `.njk` files.
#[test]
fn template_format_names_are_lowercased() {
    let d = formats_site(
        "#{ dir: #{ input: \"src\", output: \"dist\" }, templateFormats: [\" NJK \", \"md\"] }\n",
    );
    let o = run_in(d.path(), &["build", "--quiet"]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(d.path().join("dist/index.html").exists());
    assert!(d.path().join("dist/note.html").exists());
    assert!(!d.path().join("dist/raw.html").exists());
}

/// 11ty treats `.njk` as a passthrough key that matches nothing, so refuse it.
#[test]
fn a_template_format_with_a_dot_is_refused() {
    let d = formats_site(
        "#{ dir: #{ input: \"src\", output: \"dist\" }, templateFormats: [\".njk\"] }\n",
    );
    let o = run_in(d.path(), &["build", "--quiet"]);
    assert!(!o.status.success());
    assert!(stderr(&o).contains("`.njk`"), "{}", stderr(&o));
}

fn layout_site(config: &str, layouts: &[&str]) -> tempfile::TempDir {
    let mut files: Vec<(String, String)> = vec![
        ("brrrty.config.rhai".into(), config.into()),
        (
            "src/index.md".into(),
            "---\nlayout: base\npermalink: /index.html\n---\nhi".into(),
        ),
        (
            "src/other.md".into(),
            "---\nlayout: base.liquid\npermalink: /other.html\n---\nhi".into(),
        ),
    ];
    for l in layouts {
        let tag = l.rsplit('.').next().unwrap().to_uppercase();
        files.push((
            format!("src/_includes/{l}"),
            format!("{tag} {{{{ content }}}}"),
        ));
    }
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    site(&refs)
}

/// 11ty's extensionless layout lookup tries the listed formats in the listed order.
#[test]
fn an_extensionless_layout_follows_the_template_formats_order() {
    let d = layout_site(
        "#{ dir: #{ input: \"src\", output: \"dist\" }, templateFormats: [\"njk\", \"md\", \"liquid\"] }\n",
        &["base.liquid", "base.njk"],
    );
    let o = run_in(d.path(), &["build", "--quiet"]);
    assert!(o.status.success(), "{}", stderr(&o));
    let out = std::fs::read_to_string(d.path().join("dist/index.html")).unwrap();
    assert!(out.starts_with("NJK"), "{out}");
}

/// A layout whose format is not listed is not found by name, but is by its extension.
#[test]
fn an_extensionless_layout_needs_its_format_in_the_list() {
    let d = layout_site(
        "#{ dir: #{ input: \"src\", output: \"dist\" }, templateFormats: [\"md\"] }\n",
        &["base.liquid"],
    );
    let o = run_in(d.path(), &["build", "--quiet"]);
    assert!(!o.status.success());
    let e = stderr(&o);
    assert!(e.contains("templateFormats"), "{e}");
    // The page naming the extension still resolves.
    let out = std::fs::read_to_string(d.path().join("dist/other.html")).unwrap();
    assert!(out.starts_with("LIQUID"), "{out}");
}

/// `dir.includes` and `dir.layouts` may lead out of the input folder, as
/// they do in 11ty (they resolve against the input folder).
#[test]
fn includes_and_layouts_outside_the_input_folder_build() {
    let dir = site(&[
        (
            "pages/index.md",
            "---\nlayout: base.njk\n---\nhi {% include \"part.njk\" %}\n",
        ),
        ("pages/two.md", "---\nlayout: other.njk\n---\ntwo\n"),
        ("shared/base.njk", "<html>{{ content | safe }}</html>"),
        ("src/_includes/part.njk", "[part]"),
        ("shared/other.njk", "<main>{{ content | safe }}</main>"),
        (
            "brrrty.config.rhai",
            r#"#{ dir: #{ input: "pages", output: "_site", includes: "../src/_includes", layouts: "../shared" } }"#,
        ),
    ]);
    let out = run_in(dir.path(), &["build"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let index = std::fs::read_to_string(dir.path().join("_site/index.html")).unwrap();
    assert_eq!(index, "<html><p>hi [part]</p>\n</html>");
    let two = std::fs::read_to_string(dir.path().join("_site/two/index.html")).unwrap();
    assert_eq!(two, "<main><p>two</p>\n</main>");
}

/// `dir.data` may lead out of the input folder (`../_data`), as in 11ty.
#[test]
fn data_folder_outside_the_input_folder_builds() {
    let dir = site(&[
        ("_data/site.json", "{\"x\":\"hello\"}"),
        ("content/index.njk", "<p>{{ site.x }}</p>\n"),
        (
            "brrrty.config.rhai",
            r#"#{ dir: #{ input: "content", data: "../_data", output: "_site" } }"#,
        ),
    ]);
    let out = run_in(dir.path(), &["build"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let index = std::fs::read_to_string(dir.path().join("_site/index.html")).unwrap();
    assert_eq!(index, "<p>hello</p>\n");
    assert!(!dir.path().join("_site/site.json").exists());
}

/// A leading `/` in `dir.data` / `dir.includes` is input-relative, as 11ty
/// joins them onto the input folder.
#[test]
fn leading_slash_data_and_includes_are_input_relative() {
    let dir = site(&[
        ("src/_data/x.json", "{\"a\":\"hello\"}"),
        ("src/_includes/p.njk", "[inc]"),
        ("src/index.njk", "{{ x.a }}{% include \"p.njk\" %}\n"),
        (
            "brrrty.config.rhai",
            r#"#{ dir: #{ input: "src", data: "/_data", includes: "/_includes", output: "_site" } }"#,
        ),
    ]);
    let out = run_in(dir.path(), &["build"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let index = std::fs::read_to_string(dir.path().join("_site/index.html")).unwrap();
    assert_eq!(index, "hello[inc]\n");
}

/// A data folder that contains the input folder is still refused.
#[test]
fn data_folder_containing_the_input_folder_is_refused() {
    let dir = site(&[
        ("content/index.njk", "x"),
        (
            "brrrty.config.rhai",
            r#"#{ dir: #{ input: "content", data: "..", output: "_site" } }"#,
        ),
    ]);
    let out = run_in(dir.path(), &["build"]);
    assert!(!out.status.success());
    let e = stderr(&out);
    assert!(
        e.contains("dir.data") && e.contains("contains the input folder"),
        "{e}"
    );
}

/// A `..` path that leads back into the input folder names the same folder as
/// the plain one: it is never read as pages (11ty normalizes its directories).
#[test]
fn includes_and_layouts_leading_back_into_the_input_are_not_pages() {
    let dir = site(&[
        ("pages/index.md", "---\nlayout: base.njk\n---\nhi\n"),
        ("pages/_layouts/base.njk", "BASE {{ content | safe }}"),
        ("pages/_includes/x.md", "should-not-be-page"),
        ("pages/_layouts/y.md", "should-not-be-page"),
        (
            "brrrty.config.rhai",
            r#"#{ dir: #{ input: "pages", output: "_site", includes: "../pages/_includes", layouts: "../pages/_layouts" } }"#,
        ),
    ]);
    let out = run_in(dir.path(), &["build"]);
    let s = stderr(&out);
    assert!(!dir.path().join("_site/_includes").exists(), "{s}");
    assert!(!dir.path().join("_site/_layouts").exists(), "{s}");
    assert!(dir.path().join("_site/index.html").exists(), "{s}");
}

/// gray-matter's excerpts through `setFrontMatterParsingOptions`: the text before the
/// separator is `data.<alias>` (untrimmed), and the page's content loses the separator
/// and the line break after it (11ty's TemplateContent).
#[test]
fn front_matter_excerpt_sets_alias_and_strips_separator() {
    let dir = site(&[
        (
            "brrrty.config.rhai",
            "config.set_front_matter_excerpt(#{ separator: \"<!-- excerpt -->\", alias: \"excerpt\" });\n",
        ),
        (
            "src/a.md",
            "---\ntitle: A\n---\nIntro text\n<!-- excerpt -->\nBody\n",
        ),
        ("src/b.md", "---\ntitle: B\n---\nNo separator here\n"),
        (
            "src/index.njk",
            "{% for i in collections.all %}{% if i.data.excerpt %}[{{ i.data.excerpt }}]{% endif %}{% endfor %}\n",
        ),
    ]);
    let out = run_in(dir.path(), &["build", "--input", "src"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let a = std::fs::read_to_string(dir.path().join("_site/a/index.html")).unwrap();
    assert_eq!(a, "<p>Intro text\nBody</p>\n");
    let idx = std::fs::read_to_string(dir.path().join("_site/index.html")).unwrap();
    assert_eq!(idx, "[Intro text\n]\n");
}

/// 11ty's TemplateLayout is a TemplateContent: a layout's separator line leaves its body
/// too, and its own excerpt is layout data, so a page without one sees the layout's.
#[test]
fn front_matter_excerpt_applies_to_layouts() {
    let dir = site(&[
        (
            "brrrty.config.rhai",
            "config.set_front_matter_excerpt(#{});\n",
        ),
        (
            "src/_includes/base.njk",
            "---\nx: 1\n---\nlayout pre\n---\n[{{ page.excerpt }}]{{ content | safe }}",
        ),
        (
            "src/l.md",
            "---\nlayout: base.njk\n---\nL intro\n---\nL body\n",
        ),
        ("src/m.md", "---\nlayout: base.njk\n---\nno separator\n"),
    ]);
    let out = run_in(dir.path(), &["build", "--input", "src"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let l = std::fs::read_to_string(dir.path().join("_site/l/index.html")).unwrap();
    assert_eq!(l, "layout pre\n[L intro\n]<p>L intro\nL body</p>\n");
    let m = std::fs::read_to_string(dir.path().join("_site/m/index.html")).unwrap();
    assert_eq!(m, "layout pre\n[layout pre\n]<p>no separator</p>\n");
}

/// The alias is a lodash path here too, and one that can't be set refuses its file: a page, or
/// the pages of a layout.
#[test]
fn front_matter_excerpt_alias_is_a_lodash_path() {
    let config = "config.set_front_matter_excerpt(#{ alias: \"a[0].b\" });\n";
    let dir = site(&[
        ("brrrty.config.rhai", config),
        ("src/p.md", "In\n---\n[{{ a[0].b }}]\n"),
    ]);
    let out = run_in(dir.path(), &["build", "--input", "src"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let p = std::fs::read_to_string(dir.path().join("_site/p/index.html")).unwrap();
    assert_eq!(p, "<p>In\n[In\n]</p>\n");

    let front = "---\na: 2026-01-02\n---\nIn\n---\nrest\n";
    for (file, files) in [
        ("p.md", vec![("src/p.md", front)]),
        (
            "base.njk",
            vec![
                ("src/_includes/base.njk", front),
                ("src/p.md", "---\nlayout: base.njk\n---\nhi\n"),
            ],
        ),
    ] {
        let mut all = vec![("brrrty.config.rhai", config)];
        all.extend(files);
        let dir = site(&all);
        let out = run_in(dir.path(), &["build", "--input", "src"]);
        let err = stderr(&out);
        assert_eq!(out.status.code(), Some(1), "{err}");
        assert!(err.contains(file), "{err}");
        assert!(
            err.contains(
                "`excerpt_alias` `a[0].b` can't be set: `a` is not a plain object or a list"
            ),
            "{err}"
        );
    }
}

/// `webc` is a template format: `add_template_formats("webc")` turns WebC on.
#[test]
fn rhai_template_formats_accept_webc() {
    for cfg in [
        "config.add_template_formats(\"webc\");\n",
        "config.set_template_formats([\"webc\", \"md\"]);\n",
    ] {
        let d = tempfile::tempdir().unwrap();
        for (rel, body) in [
            ("brrrty.config.rhai", cfg),
            ("_components/my-card.webc", "<b><slot></slot></b>"),
            ("index.webc", "<my-card>hi</my-card>"),
        ] {
            let p = d.path().join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, body).unwrap();
        }
        let o = run_in(d.path(), &["build", "--quiet"]);
        assert!(o.status.success(), "{cfg}: {}", stderr(&o));
        assert_eq!(
            std::fs::read_to_string(d.path().join("_site/index.html")).unwrap(),
            "<b>hi</b>"
        );
        assert!(!d.path().join("_site/_components").exists());
    }
}

/// WebC expressions run in the build's Node even when the site has no JS config or data file:
/// `--js-data node` alone is enough (#311). With JS data off they are refused, naming the
/// expression kind and the component.
#[test]
fn webc_expressions_run_with_js_data_on_and_no_js_files() {
    let d = site(&[
        (
            "brrrty.config.rhai",
            "config.add_template_formats(\"webc\");\n",
        ),
        ("_components/x-h.webc", "<h1 @text=\"$data.title\"></h1>"),
        ("index.webc", "---\ntitle: Hi\n---\n<x-h></x-h>"),
    ]);
    let o = run_in(d.path(), &["build", "--quiet", "--js-data", "node"]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert_eq!(
        std::fs::read_to_string(d.path().join("_site/index.html")).unwrap(),
        "<h1>Hi</h1>"
    );
    let o = run_in(d.path(), &["build", "--quiet", "--js-data", "off"]);
    assert!(!o.status.success());
    let text = format!("{}{}", stdout(&o), stderr(&o));
    assert!(
        text.contains("x-h.webc") && text.contains("--js-data node"),
        "{text}"
    );
}

/// A WebC layout with expressions runs with `--js-data node` too, though no page or component
/// is WebC: the runtime starts for any build where WebC is on (#311).
#[test]
fn webc_layout_expressions_run_with_js_data_on() {
    let d = site(&[
        (
            "brrrty.config.rhai",
            "config.add_template_formats(\"webc\");\n",
        ),
        (
            "_includes/base.webc",
            "<html><title @text=\"title\"></title><body @html=\"content\"></body></html>",
        ),
        ("index.md", "---\nlayout: base.webc\ntitle: Hi\n---\nbody"),
    ]);
    let o = run_in(d.path(), &["build", "--quiet", "--js-data", "node"]);
    assert!(o.status.success(), "{}", stderr(&o));
    let html = std::fs::read_to_string(d.path().join("_site/index.html")).unwrap();
    assert!(html.contains("<title>Hi</title>"), "{html}");
}

/// With JS data on but no Node, the refusal says Node is missing, not to turn the flag on.
#[test]
fn webc_expressions_without_node_say_node_is_missing() {
    let d = site(&[
        (
            "brrrty.config.rhai",
            "config.add_template_formats(\"webc\");\n",
        ),
        ("_components/x-h.webc", "<h1 @text=\"$data.title\"></h1>"),
        ("index.webc", "---\ntitle: Hi\n---\n<x-h></x-h>"),
    ]);
    watch::started();
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .args(["build", "--quiet", "--js-data", "node"])
        .current_dir(d.path())
        .env("PATH", d.path())
        .env_remove("BRRRTY_NODE")
        .output()
        .unwrap();
    assert!(!o.status.success());
    let text = format!("{}{}", stdout(&o), stderr(&o));
    assert!(text.contains("Node not found"), "{text}");
    assert!(!text.contains("or `config.set_js_data"), "{text}");
}

/// A `.webc` layout renders with no `webc` in the template formats, and its expressions run
/// with `--js-data node`: the runtime does not depend on a list of what renders WebC (#311).
#[test]
fn webc_layout_expressions_run_without_webc_in_the_formats() {
    let d = site(&[
        (
            "_includes/base.webc",
            "<html><title @text=\"title\"></title><body @html=\"content\"></body></html>",
        ),
        ("index.md", "---\nlayout: base.webc\ntitle: Hi\n---\nbody"),
    ]);
    let o = run_in(d.path(), &["build", "--quiet", "--js-data", "node"]);
    assert!(o.status.success(), "{}", stderr(&o));
    let html = std::fs::read_to_string(d.path().join("_site/index.html")).unwrap();
    assert!(html.contains("<title>Hi</title>"), "{html}");
}

/// Refusals that aren't about a missing runtime don't tell you to turn JS data on, which it is.
#[test]
fn webc_other_refusals_do_not_ask_for_js_data() {
    for (name, files) in [
        (
            "scoped",
            [
                (
                    "_components/x-s.webc",
                    "<p>x</p><style webc:scoped>p{}</style>",
                ),
                ("index.webc", "<x-s></x-s>"),
            ],
        ),
        (
            "bundled text",
            [
                ("_components/x-s.webc", "<p>x</p>"),
                (
                    "index.webc",
                    "---\ntitle: Hi\n---\n<style @text=\"title\"></style>",
                ),
            ],
        ),
    ] {
        let mut all = vec![(
            "brrrty.config.rhai",
            "config.add_template_formats(\"webc\");\n",
        )];
        all.extend(files);
        let d = site(&all);
        let o = run_in(d.path(), &["build", "--quiet", "--js-data", "node"]);
        assert!(!o.status.success(), "{name}");
        let text = format!("{}{}", stdout(&o), stderr(&o));
        assert!(text.contains("not supported yet"), "{name}: {text}");
        assert!(!text.contains("--js-data"), "{name}: {text}");
    }
}

// 11ty's own `renderTransforms` filter (defaultConfig.js) is there for every template, not only
// inside the RSS plugin's feeds: a site's own feed template calls it on each entry (#330).
#[test]
fn a_feed_template_of_the_sites_own_can_call_render_transforms() {
    let dir = site(&[
        (
            "brrrty.config.rhai",
            "config.add_plugin(\"rss\", #{ feed: false });\n#{ dir: #{ input: \"src\" } }\n",
        ),
        (
            "src/posts/a.md",
            "---\ntags: post\ndate: 2024-01-15\n---\nSee [about](/about/).\n",
        ),
        (
            "src/feed.njk",
            "---\npermalink: /feed.xml\neleventyExcludeFromCollections: true\n---\n{%- for post in collections.post %}{{ post.content | renderTransforms(post.data.page, 'https://example.com/blog/') }}{% endfor %}",
        ),
        (
            "src/feed.liquid",
            "---\npermalink: /liquid.xml\neleventyExcludeFromCollections: true\n---\n{%- for post in collections.post %}{{ post.content | renderTransforms: post.data.page, 'https://example.com/blog/' }}{% endfor %}",
        ),
    ]);
    let out = run_in(dir.path(), &["build", "--input", "src"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    for name in ["feed.xml", "liquid.xml"] {
        // Nunjucks escapes a filter's output; Liquid doesn't.
        let feed = std::fs::read_to_string(dir.path().join("_site").join(name))
            .unwrap()
            .replace("&quot;", "\"");
        assert!(
            feed.contains("href=\"https://example.com/about/\""),
            "{name}: {feed}"
        );
    }
}

/// 11ty's `TemplateFileSlug` means to drop a leading `./` with `^.\/`, so the dot takes any one
/// UTF-16 unit: a top folder with such a name is not in `filePathStem` or an index's `fileSlug`.
#[test]
fn a_one_character_top_folder_is_not_in_file_path_stem_or_file_slug() {
    let shown = "{{ page.filePathStem }} {{ page.fileSlug }}|\n";
    let cases = [
        ("p/a", "/a a|"),
        ("p/index", "/index |"),
        ("p/deep/b", "/deep/b b|"),
        ("posts/p/c", "/posts/p/c c|"),
        ("pp/index", "/pp/index pp|"),
        ("é/e", "/e e|"),
        // Two UTF-16 units, so the folder stays.
        ("𝕏/d", "/𝕏/d d|"),
    ];
    let files: Vec<(String, &str)> = cases
        .iter()
        .map(|(name, _)| (format!("src/{name}.njk"), shown))
        .collect();
    let files: Vec<(&str, &str)> = files.iter().map(|(f, b)| (f.as_str(), *b)).collect();
    let dir = site(&files);
    let out = run_in(dir.path(), &["build", "--input", "src"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    for (name, expected) in cases {
        let page = match name.strip_suffix("/index") {
            Some(folder) => format!("_site/{folder}/index.html"),
            None => format!("_site/{name}/index.html"),
        };
        let text = std::fs::read_to_string(dir.path().join(page)).unwrap();
        assert_eq!(text.trim(), expected, "{name}");
    }
}
