//! JavaScript templates (`.11ty.js`, `.11ty.cjs`, `.11ty.mjs`) through the
//! `brrrty` binary: off and on, what they render, what is refused, and the
//! checks they share with JavaScript data.

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

#[path = "support/watch.rs"]
mod watch;

fn has_node() -> bool {
    watch::started();
    let ok = Command::new("node").arg("--version").output().is_ok();
    if !ok {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node");
        eprintln!("skipped: no node on PATH");
    }
    ok
}

fn site(files: &[(&str, &str)]) -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    for (rel, body) in files {
        let p = t.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }
    t
}

fn build(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(dir)
        .args(["build", "--input", "src"])
        .args(args)
        .env_remove("BRRRTY_NODE")
        .env_remove("SOURCE_DATE_EPOCH")
        .output()
        .expect("run brrrty")
}

fn text(o: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

fn read(dir: &Path, rel: &str) -> String {
    fs::read_to_string(dir.join("_site").join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

const ON: &str = "config.set_js_data(\"node\");\n";

#[test]
fn off_refuses_javascript_templates_and_names_the_switch() {
    let t = site(&[
        ("src/a.11ty.js", "module.exports = () => 'a';\n"),
        ("src/b.njk", "b"),
    ]);
    let o = build(t.path(), &[]);
    assert_eq!(o.status.code(), Some(1), "{}", text(&o));
    let out = text(&o);
    assert!(out.contains("src/a.11ty.js"), "{out}");
    assert!(
        out.contains("config.set_js_data(\\\"node\\\")")
            || out.contains("config.set_js_data(\"node\")"),
        "{out}"
    );
    assert!(out.contains("--js-data=node"), "{out}");
    assert_eq!(read(t.path(), "b/index.html"), "b");
    // The flag turns it off for one run.
    let t = site(&[
        ("brrrty.config.rhai", ON),
        ("src/a.11ty.js", "module.exports = () => 'a';\n"),
    ]);
    let o = build(t.path(), &["--js-data=off"]);
    assert_eq!(o.status.code(), Some(1), "{}", text(&o));
    assert!(!t.path().join("_site/a/index.html").exists());
}

#[test]
fn a_function_a_class_and_an_object_build() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/fn.11ty.js",
            "module.exports = function (d) { return `${d.title}|${this.page.url}|${d.page.fileSlug}`; };\nmodule.exports.data = { title: 'Fn' };\n",
        ),
        (
            "src/cls.11ty.cjs",
            "module.exports = class { data() { return { title: 'Cls', permalink: '/c-{{ x }}/' }; } render(d) { return d.title + ' ' + d.page.url; } };\n",
        ),
        (
            "src/obj.11ty.mjs",
            "export default { data: { title: 'Obj' }, async render(d) { return d.title; } };\n",
        ),
    ]);
    let o = build(t.path(), &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(read(t.path(), "fn/index.html"), "Fn|/fn/|fn");
    assert_eq!(read(t.path(), "c-{{ x }}/index.html"), "Cls /c-{{ x }}/");
    assert_eq!(read(t.path(), "obj/index.html"), "Obj");
}

#[test]
fn a_render_that_sorts_its_data_in_place_is_refused() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/_data/list.js",
            "module.exports = { items: [3, 1, 2] };\n",
        ),
        (
            "src/sorted.11ty.js",
            "module.exports = ({ list }) => list.items.sort().join(',');\n",
        ),
        ("src/other.njk", "{{ list.items | join(',') }}"),
    ]);
    let o = build(t.path(), &[]);
    assert_eq!(o.status.code(), Some(1), "{}", text(&o));
    let out = text(&o);
    assert!(out.contains("changes the data it is given"), "{out}");
    assert!(out.contains("src/sorted.11ty.js"), "{out}");
    assert!(!t.path().join("_site/sorted/index.html").exists());
}

#[test]
fn state_kept_between_renders_follows_11tys_page_order() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/count.11ty.js",
            "let n = 0;\nmodule.exports = class { data() { return { pagination: { data: 'items', size: 1 }, items: [1, 2, 3, 4], permalink: (d) => `/c/${d.pagination.pageNumber}/` }; } render() { n += 1; return String(n); } };\n",
        ),
    ]);
    // Built one page at a time in 11ty's order, the counter gives 1 to 4.
    let o = build(t.path(), &[]);
    let out = text(&o);
    assert_eq!(o.status.code(), Some(0), "{out}");
    for i in 0..4 {
        let page = fs::read_to_string(t.path().join(format!("_site/c/{i}/index.html")));
        assert_eq!(page.as_deref().ok(), Some(&*(i + 1).to_string()), "{out}");
    }
}

#[test]
fn a_cache_that_gives_the_same_result_builds() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/cached.11ty.js",
            "const cache = new Map();\nconst slow = (x) => { if (!cache.has(x)) cache.set(x, x.toUpperCase()); return cache.get(x); };\nmodule.exports = class { data() { return { pagination: { data: 'items', size: 1 }, items: ['a', 'b', 'a'], permalink: (d) => `/k/${d.pagination.pageNumber}/` }; } render(d) { return slow(d.pagination.items[0]); } };\n",
        ),
    ]);
    let o = build(t.path(), &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(read(t.path(), "k/2/index.html"), "A");
}

#[test]
fn undefined_writes_nothing_and_warns() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        ("src/none.11ty.js", "module.exports = () => undefined;\n"),
        (
            "src/wrapped.11ty.js",
            "module.exports = { data: { layout: 'w.njk' }, render: () => undefined };\n",
        ),
        ("src/_includes/w.njk", "[{{ content }}]"),
    ]);
    let o = build(t.path(), &[]);
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    assert!(out.contains("js-template-empty"), "{out}");
    assert!(!t.path().join("_site/none/index.html").exists());
    // A layout prints it as 11ty's does.
    assert_eq!(read(t.path(), "wrapped/index.html"), "[]");
}

#[test]
fn a_number_is_refused_alone_and_printed_by_a_layout() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        ("src/n.11ty.js", "module.exports = () => 42;\n"),
        (
            "src/w.11ty.js",
            "module.exports = { data: { layout: 'w.njk' }, render: () => [1, 'b'] };\n",
        ),
        ("src/_includes/w.njk", "[{{ content }}]"),
    ]);
    let o = build(t.path(), &[]);
    let out = text(&o);
    assert_eq!(o.status.code(), Some(1), "{out}");
    assert!(out.contains("js-template-value"), "{out}");
    assert!(out.contains("a number (42)"), "{out}");
    assert_eq!(read(t.path(), "w/index.html"), "[1,b]");
}

#[test]
fn errors_name_the_file_and_line() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/boom.11ty.js",
            "module.exports = function (d) {\n  return d.missing.value;\n};\n",
        ),
        ("src/empty.11ty.js", "module.exports = {};\n"),
        (
            "src/str.11ty.js",
            "module.exports = { data: () => 'x', render: () => 'y' };\n",
        ),
        ("src/ok.njk", "ok"),
    ]);
    let o = build(t.path(), &[]);
    let out = text(&o);
    assert_eq!(o.status.code(), Some(1), "{out}");
    assert!(out.contains("src/boom.11ty.js:2:"), "{out}");
    assert!(out.contains("TypeError"), "{out}");
    assert!(
        out.contains("No JavaScript template returned from src/empty.11ty.js"),
        "{out}"
    );
    assert!(
        out.contains("Invalid data format returned from src/str.11ty.js: typeof string"),
        "{out}"
    );
    assert!(out.contains("js-template-invalid"), "{out}");
    assert_eq!(read(t.path(), "ok/index.html"), "ok");
}

#[test]
fn what_brrrty_cannot_follow_is_refused_by_page() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/slug.11ty.js",
            "module.exports = function () { return this.getBundle('css'); };\n",
        ),
        ("src/raw.njk", "{{ collections.all | length }}"),
        (
            "src/reads-raw.njk",
            "{% for p in collections.all %}{{ p.rawInput }}{% endfor %}",
        ),
        (
            "src/_includes/l.11ty.js",
            "module.exports = { render(d) { return this.page.url + d.content; } };\n",
        ),
        ("src/uses.njk", "---\nlayout: l.11ty.js\n---\nx"),
        ("src/ok.11ty.js", "module.exports = () => 'ok';\n"),
    ]);
    let o = build(t.path(), &[]);
    let out = text(&o);
    assert_eq!(o.status.code(), Some(1), "{out}");
    assert!(out.contains("calls `this.getBundle`"), "{out}");
    assert!(out.contains("`rawInput`"), "{out}");
    assert!(
        out.contains("reads `this.page` in a JavaScript layout"),
        "{out}"
    );
    assert_eq!(read(t.path(), "ok/index.html"), "ok");
    assert_eq!(read(t.path(), "raw/index.html"), "5");
    for gone in ["slug", "reads-raw", "uses"] {
        assert!(
            !t.path().join(format!("_site/{gone}/index.html")).exists(),
            "{gone}: {out}"
        );
    }
}

#[test]
fn layouts_go_both_ways() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/_includes/js.11ty.js",
            "module.exports = class { data() { return { layout: 'outer.njk', from: 'js' }; } render({ content, from, title }) { return `<js ${from} ${title}>${content}</js>`; } };\n",
        ),
        ("src/_includes/outer.njk", "<o>{{ content | safe }}</o>"),
        ("src/a.md", "---\ntitle: A\nlayout: js\n---\n*{{ from }}*"),
        (
            "src/b.11ty.js",
            "module.exports = { data: { title: 'B', layout: 'outer.njk' }, render: (d) => d.title };\n",
        ),
    ]);
    let o = build(t.path(), &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        read(t.path(), "a/index.html"),
        "<o><js js A><p><em>js</em></p>\n</js></o>"
    );
    assert_eq!(read(t.path(), "b/index.html"), "<o>B</o>");
}

#[test]
fn the_clock_in_a_render_is_read_once_and_replayed() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/now.11ty.js",
            "module.exports = () => String(new Date().getFullYear() > 2000);\n",
        ),
    ]);
    for _ in 0..3 {
        let o = build(t.path(), &[]);
        assert!(o.status.success(), "{}", text(&o));
        assert_eq!(read(t.path(), "now/index.html"), "true");
    }
}

fn clock_site() -> tempfile::TempDir {
    site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/now.11ty.js",
            "module.exports = () => `${new Date().toISOString()} ${Date.now()} ${new Date(0).getTime()}`;\n",
        ),
    ])
}

fn clock_build(t: &std::path::Path, freeze: bool) -> String {
    let mut c = Command::new(env!("CARGO_BIN_EXE_brrrty"));
    c.current_dir(t)
        .args(["build", "--input", "src"])
        .env_remove("BRRRTY_NODE")
        .env_remove("BRRRTY_JS_FREEZE_CLOCK")
        .env("SOURCE_DATE_EPOCH", "1767268800");
    if freeze {
        c.env("BRRRTY_JS_FREEZE_CLOCK", "1");
    }
    let o = c.output().expect("run brrrty");
    assert!(o.status.success(), "{}", text(&o));
    read(t, "now/index.html")
}

#[test]
fn the_harness_switch_freezes_the_clock_of_the_node_worker() {
    if !has_node() {
        return;
    }
    let t = clock_site();
    assert_eq!(
        clock_build(t.path(), true),
        "2026-01-01T12:00:00.000Z 1767268800000 0"
    );
}

#[test]
fn source_date_epoch_alone_leaves_the_clock_of_the_node_worker_live() {
    if !has_node() {
        return;
    }
    let t = clock_site();
    let page = clock_build(t.path(), false);
    assert!(!page.starts_with("2026-01-01T12:00:00.000Z"), "{page}");
}

#[test]
fn a_site_builds_the_same_bytes_every_time() {
    if !has_node() {
        return;
    }
    let mut files: Vec<(String, String)> = vec![
        ("brrrty.config.rhai".into(), ON.into()),
        ("src/_includes/base.njk".into(), "<main>{{ content | safe }}</main>".into()),
        (
            "src/list.11ty.js".into(),
            "module.exports = class { data() { return { layout: 'base.njk', pagination: { data: 'collections.post', size: 3 }, permalink: (d) => `/list/${d.pagination.pageNumber}/` }; } render({ pagination }) { return pagination.items.map((p) => `${p.data.title}@${p.url}`).join(';'); } };\n".into(),
        ),
        (
            "src/all.11ty.js".into(),
            "module.exports = ({ collections }) => collections.all.map((p) => p.url).join('\\n');\n".into(),
        ),
    ];
    for i in 0..40 {
        files.push((
            format!("src/posts/p{i:02}.md"),
            format!(
                "---\ntitle: P{i}\ntags: post\ndate: 2024-01-{:02}\n---\nBody {i}\n",
                i % 28 + 1
            ),
        ));
    }
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let t = site(&refs);
    let mut first: Option<Vec<(String, String)>> = None;
    for _ in 0..5 {
        let o = build(t.path(), &[]);
        assert!(o.status.success(), "{}", text(&o));
        let mut pages = Vec::new();
        for dir in ["list/0", "list/5", "list/13", "all"] {
            pages.push((
                dir.to_string(),
                read(t.path(), &format!("{dir}/index.html")),
            ));
        }
        match &first {
            None => first = Some(pages),
            Some(f) => assert_eq!(f, &pages),
        }
    }
}

/// Real 11ty stops on each of these, or writes the template's instance object where only its text
/// can be known (corpus `probes/override-*`). What it builds is in the `js-engine-override` fixture.
#[test]
fn an_engine_override_that_11ty_cannot_run_is_refused() {
    if !has_node() {
        return;
    }
    let js = |over: &str, rest: &str| {
        format!(
            "module.exports = {{ data: {{ templateEngineOverride: {over} }}, render: () => {rest} }};\n"
        )
    };
    let (njk, md, html, array, printed) = (
        js("'njk'", "'x'"),
        js("'md'", "'x'"),
        js("false", "'x'"),
        js("'11ty.js,md'", "['x']"),
        js("'liquid'", "'x', toString: () => 'mine'"),
    );
    let cases: [(&str, &str, &str); 8] = [
        (
            "njk.11ty.js",
            &njk,
            "gives Nunjucks the template's instance object",
        ),
        (
            "md.11ty.js",
            &md,
            "gives Markdown the template's instance object",
        ),
        (
            "html.11ty.js",
            &html,
            "writes the template's instance object",
        ),
        ("array.11ty.js", &array, "Markdown can only render text"),
        ("printed.11ty.js", &printed, "its own `toString`"),
        (
            "empty.md",
            "---\ntemplateEngineOverride: 11ty.js,md\n---\n",
            "has no text, so 11ty imports the file as JavaScript",
        ),
        (
            "computed.md",
            "---\ntemplateEngineOverride: 11ty.js\neleventyComputed:\n  x: \"\"\n---\nx",
            "an empty computed value",
        ),
        (
            "two.md",
            "---\ntemplateEngineOverride: 11ty.js,njk\n---\nx",
            "mixes template languages",
        ),
    ];
    std::thread::scope(|s| {
        for (name, source, why) in cases {
            s.spawn(move || {
                let page = format!("src/{name}");
                let t = site(&[("brrrty.config.rhai", ON), (&page, source)]);
                let o = build(t.path(), &[]);
                let out = text(&o);
                assert_eq!(o.status.code(), Some(1), "{name}: {out}");
                assert!(out.contains(why) && out.contains(name), "{name}: {out}");
            });
        }
    });
}

#[test]
fn collections_build_and_only_their_order_is_refused() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/job.11ty.js",
            "module.exports = { data: { tags: 'job', date: '2024-02-01', title: 'Js' }, render: () => 'js job' };\n",
        ),
        (
            "src/a.md",
            "---\ntags: job\ndate: 2024-01-01\ntitle: A\n---\na\n",
        ),
        (
            "src/sitemap.njk",
            "---\neleventyExcludeFromCollections: true\n---\n{% for p in collections.all %}{{ p.url }};{% endfor %}",
        ),
        (
            "src/keys.njk",
            "---\neleventyExcludeFromCollections: true\n---\n{% for k, v in collections %}{{ k }};{% endfor %}",
        ),
        (
            "src/keys-js.11ty.js",
            "module.exports = { data: { eleventyExcludeFromCollections: true }, render: ({ collections }) => Object.keys(collections).join(';') };\n",
        ),
        (
            "src/jobs-js.11ty.js",
            "module.exports = { data: { eleventyExcludeFromCollections: true }, render: ({ collections }) => collections.job.map((p) => p.data.title).join(';') };\n",
        ),
        (
            "src/paged.njk",
            "---\neleventyExcludeFromCollections: true\npagination:\n  data: collections.job\n  size: 1\npermalink: \"/paged/{{ pagination.pageNumber }}/\"\n---\n{{ pagination.items[0].url }}",
        ),
    ]);
    let o = build(t.path(), &[]);
    let out = text(&o);
    assert_eq!(o.status.code(), Some(1), "{out}");
    assert_eq!(read(t.path(), "sitemap/index.html"), "/a/;/job/;");
    assert_eq!(read(t.path(), "jobs-js/index.html"), "A;Js");
    assert!(out.contains("src/keys.njk: this page lists the names in `collections`, whose order 11ty decides by file-read timing"), "{out}");
    assert!(out.contains("src/keys-js.11ty.js"), "{out}");
    assert_eq!(read(t.path(), "paged/1/index.html"), "/job/");
    for gone in ["keys/index.html", "keys-js/index.html"] {
        assert!(!t.path().join("_site").join(gone).exists(), "{gone}: {out}");
    }
}

#[test]
fn a_config_collection_in_added_order_is_refused_with_javascript_templates() {
    if !has_node() {
        return;
    }
    let t = site(&[
        (
            "brrrty.config.rhai",
            "config.set_js_data(\"node\");\nconfig.add_collection(\"added\", |api| api.get_all());\nconfig.add_collection(\"sorted\", |api| api.get_all_sorted());\n",
        ),
        (
            "src/j.11ty.js",
            "module.exports = { data: { date: '2024-01-02' }, render: () => 'j' };\n",
        ),
        ("src/a.md", "---\ndate: 2024-01-01\n---\na\n"),
        (
            "src/added.njk",
            "---\neleventyExcludeFromCollections: true\n---\n{{ collections.added | length }}",
        ),
        (
            "src/sorted.njk",
            "---\neleventyExcludeFromCollections: true\n---\n{% for p in collections.sorted %}{{ p.url }};{% endfor %}",
        ),
    ]);
    let o = build(t.path(), &[]);
    let out = text(&o);
    assert_eq!(o.status.code(), Some(1), "{out}");
    assert!(
        out.contains("`get_all()` gives pages in the order 11ty added them"),
        "{out}"
    );
    assert_eq!(read(t.path(), "sorted/index.html"), "/a/;/j/;");
    assert!(!t.path().join("_site/added/index.html").exists(), "{out}");
}

#[test]
fn local_javascript_data_that_ran_keeps_collections_readable() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/posts/posts.11tydata.js",
            "module.exports = () => ({ tags: ['post'] });\n",
        ),
        (
            "src/notes/notes.11tydata.js",
            "module.exports = () => ({ tags: ['note'] });\n",
        ),
        ("src/notes/n.md", "---\ndate: 2024-01-03\n---\nn\n"),
        ("src/posts/a.md", "---\ndate: 2024-01-01\n---\na\n"),
        ("src/posts/b.md", "---\ndate: 2024-01-02\n---\nb\n"),
        (
            "src/list.njk",
            "{% for p in collections.post %}{{ p.url }};{% endfor %}",
        ),
        (
            "src/keys.njk",
            "{% for k, v in collections %}{{ k }};{% endfor %}",
        ),
    ]);
    let o = build(t.path(), &[]);
    let out = text(&o);
    assert_eq!(o.status.code(), Some(1), "{out}");
    assert_eq!(read(t.path(), "list/index.html"), "/posts/a/;/posts/b/;");
    assert!(
        out.contains("src/notes/notes.11tydata.js and src/posts/posts.11tydata.js"),
        "{out}"
    );
    assert!(!t.path().join("_site/keys/index.html").exists(), "{out}");
}

#[test]
fn filters_on_this_are_brrrtys_own() {
    if !has_node() {
        return;
    }
    let t = site(&[
        (
            "brrrty.config.rhai",
            "config.set_js_data(\"node\");\nconfig.add_filter(\"shout\", |s| s.to_upper() + \"!\");\n",
        ),
        (
            "src/f.11ty.js",
            "module.exports = function () { return [this.slugify('A B'), this.url('/x/'), this.shout('hi')].join(' '); };\n",
        ),
    ]);
    let o = build(t.path(), &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(read(t.path(), "f/index.html"), "a-b /x/ HI!");
}

/// 11ty's HtmlBasePlugin puts `htmlBaseUrl` and `addPathPrefixToFullUrl` on a
/// JavaScript template's `this`, with or without the RSS plugin.
#[test]
fn html_base_filters_are_on_this_without_rss() {
    if !has_node() {
        return;
    }
    let t = site(&[
        (
            "brrrty.config.rhai",
            "config.set_js_data(\"node\");\nconfig.add_plugin(\"htmlbase\");\n",
        ),
        (
            "src/h.11ty.js",
            "module.exports = function () { return [this.htmlBaseUrl('/a/'), this.addPathPrefixToFullUrl('https://x.org/')].join(' '); };\n",
        ),
    ]);
    let o = build(t.path(), &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(read(t.path(), "h/index.html"), "/a/ https://x.org/");
}

/// A random filter called from a JavaScript template's `render` and its
/// permalink function runs, notes its pages, and passes the replay check:
/// the replays get the first run's answers.
#[test]
fn a_random_filter_on_this_runs_and_is_replayed() {
    if !has_node() {
        return;
    }
    let t = site(&[
        (
            "brrrty.config.rhai",
            "config.set_js_data(\"node\");\nconfig.add_random_filter(\"pick\", |a| a[(random() * a.len()).floor().to_int()]);\n",
        ),
        (
            "src/r.11ty.js",
            "module.exports = function () { return [1, 2, 3, 4, 5, 6].map(() => this.pick(['x', 'y', 'z'])).join(''); };\n",
        ),
        (
            "src/p.11ty.js",
            "module.exports = { data: { permalink() { return `/p-${this.pick(['a', 'b'])}/`; } }, render() { return 'p'; } };\n",
        ),
    ]);
    let run = |seed: &str| {
        let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
            .current_dir(t.path())
            .args(["build", "--input", "src"])
            .env_remove("BRRRTY_NODE")
            .env_remove("SOURCE_DATE_EPOCH")
            .env("BRRRTY_RANDOM_SEED", seed)
            .output()
            .expect("run brrrty");
        assert!(o.status.success(), "{}", text(&o));
        let out = text(&o);
        assert!(out.contains("0 errors, 0 warnings, 2 notes"), "{out}");
        assert!(out.contains("src/r.11ty.js"), "{out}");
        assert!(out.contains("src/p.11ty.js"), "{out}");
        let r = read(t.path(), "r/index.html");
        assert!(r.len() == 6 && r.chars().all(|c| "xyz".contains(c)), "{r}");
        let p = if t.path().join("_site/p-a/index.html").exists() {
            "a"
        } else {
            "b"
        };
        assert_eq!(read(t.path(), &format!("p-{p}/index.html")), "p");
        let _ = fs::remove_dir_all(t.path().join("_site"));
        format!("{r}|{p}")
    };
    assert_eq!(run("1"), run("1"));
}

/// When the collections can't be built, a JavaScript template or layout
/// that reads them is refused with why, never handed `undefined`.
#[test]
fn a_javascript_read_of_collections_under_a_gap_is_refused() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        // Refused by Brrrty, so the collections would lack its page.
        (
            "src/pk.njk",
            "---\npagination:\n  data: collections[tagvar]\n  size: 1\n---\nx",
        ),
        (
            "src/read.11ty.js",
            "module.exports = (d) => `n=${d.collections ? d.collections.all.length : 'none'}`;\n",
        ),
        (
            "src/keys.11ty.js",
            "module.exports = (d) => Object.keys(d).join(',');\n",
        ),
        (
            "src/_includes/l.11ty.js",
            "module.exports = (d) => `${d.content}${d.collections ? 'yes' : 'no'}`;\n",
        ),
        ("src/in-layout.njk", "---\nlayout: l.11ty.js\n---\nx"),
    ]);
    let o = build(t.path(), &[]);
    let out = text(&o);
    assert_eq!(o.status.code(), Some(1), "{out}");
    assert!(out.contains("src/read.11ty.js"), "{out}");
    assert!(
        out.contains("reads `collections`, but 1 template could not be built"),
        "{out}"
    );
    assert!(
        !out.contains("11ty stops the whole build here. Fix the template."),
        "{out}"
    );
    assert!(!t.path().join("_site/read/index.html").exists(), "{out}");
    assert!(
        !t.path().join("_site/in-layout/index.html").exists(),
        "{out}"
    );
    // Listing the data's names lists `collections` where 11ty has it.
    assert_eq!(
        read(t.path(), "keys/index.html"),
        "eleventy,pkg,page,collections"
    );
}

/// 11ty keeps one write flag per template: a permalink function giving
/// `false` (or `{ build: false }`) for any page writes none of them.
#[test]
fn a_permalink_function_false_for_one_page_writes_none() {
    if !has_node() {
        return;
    }
    let paged = |n: usize, other: &str| {
        format!(
            "module.exports = {{ data: {{ pagination: {{ data: 'list', size: 1 }}, list: [1, 2, 3], permalink: (d) => d.pagination.pageNumber === {n} ? {other} : `/p{n}/${{d.pagination.pageNumber}}/` }}, render: () => 'x' }};\n"
        )
    };
    let f0 = paged(0, "false");
    let f2 = paged(2, "false");
    let t = site(&[
        ("brrrty.config.rhai", ON),
        ("src/f0.11ty.js", &f0),
        ("src/f2.11ty.js", &f2),
        (
            "src/dd/dd.11tydata.js",
            "module.exports = { permalink: (d) => d.pagination.pageNumber === 1 ? false : `/dd/${d.pagination.pageNumber}/` };\n",
        ),
        (
            "src/dd/p.njk",
            "---\npagination:\n  data: list\n  size: 1\nlist: [1, 2, 3]\n---\nx",
        ),
        (
            "src/ctl.11ty.js",
            "module.exports = { data: { pagination: { data: 'list', size: 1 }, list: [1, 2], permalink: (d) => `/ctl/${d.pagination.pageNumber}/` }, render: () => 'c' };\n",
        ),
    ]);
    let o = build(t.path(), &[]);
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    assert!(out.contains("permalink-false-page"), "{out}");
    let mut written: Vec<String> = Vec::new();
    let mut stack = vec![t.path().join("_site")];
    while let Some(d) = stack.pop() {
        for e in fs::read_dir(&d).unwrap().flatten() {
            if e.path().is_dir() {
                stack.push(e.path());
            } else {
                written.push(
                    e.path()
                        .strip_prefix(t.path().join("_site"))
                        .unwrap()
                        .display()
                        .to_string(),
                );
            }
        }
    }
    written.sort();
    assert_eq!(written, ["ctl/0/index.html", "ctl/1/index.html"], "{out}");
}

/// A computed permalink giving `false` for some pages makes 11ty write
/// `false` as a path and stop.
#[test]
fn a_computed_permalink_false_for_one_page_is_refused() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/cf.11ty.js",
            "module.exports = { data: { pagination: { data: 'list', size: 1 }, list: [1, 2], eleventyComputed: { permalink: (d) => d.pagination.pageNumber === 1 ? false : '/cf/' } }, render: () => 'x' };\n",
        ),
    ]);
    let o = build(t.path(), &[]);
    let out = text(&o);
    assert_eq!(o.status.code(), Some(1), "{out}");
    assert!(
        out.contains("the computed `permalink` gives `false` for some pages"),
        "{out}"
    );
    assert!(!t.path().join("_site/cf/index.html").exists(), "{out}");
}

/// A paginated page's data lists `pagination` first, as 11ty's
/// `DeepCopy({ pagination }, data)` does; a JavaScript layout sees
/// `content` then the same (expected text from 11ty 3.1.8).
#[test]
fn a_paginated_pages_data_keys_are_in_11tys_order() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        ("src/_data/list.json", "[1, 2, 3]"),
        (
            "src/k3.11ty.js",
            "module.exports = { data: { pagination: { data: 'list', size: 1, alias: 'it' }, permalink: (d) => `/k3/${d.pagination.pageNumber}/` }, render: (d) => Object.keys(d).join(',') };\n",
        ),
        (
            "src/_includes/jl.11ty.js",
            "module.exports = { data: { a: 1 }, render(d) { return Object.keys(d).join(',') + '\\n' + d.content; } };\n",
        ),
        (
            "src/k4.njk",
            "---\nlayout: jl.11ty.js\npagination:\n  data: list\n  size: 1\npermalink: /k4/{{ pagination.pageNumber }}/\n---\nx\n",
        ),
    ]);
    let o = build(t.path(), &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        read(t.path(), "k3/1/index.html"),
        "pagination,list,eleventy,pkg,permalink,page,collections,it"
    );
    assert_eq!(
        read(t.path(), "k4/2/index.html"),
        "content,pagination,list,eleventy,pkg,a,layout,permalink,page,collections\nx\n"
    );
}

/// 11ty imports the layout a template's data names first (front matter,
/// then template and directory data, then global data): a JavaScript
/// layout lower in that order, overridden on every page, never runs.
#[test]
fn an_overridden_javascript_layout_never_runs() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/posts/posts.11tydata.json",
            "{\"layout\": \"post.11ty.js\"}",
        ),
        ("src/posts/a.md", "---\nlayout: plain.njk\n---\na"),
        (
            "src/_includes/post.11ty.js",
            "globalThis.__ran = true;\nmodule.exports = (d) => d.content;\n",
        ),
        ("src/_includes/plain.njk", "[{{ content | safe }}]"),
        (
            "src/probe.11ty.js",
            "module.exports = () => `unused=${globalThis.__ran ? 'ran' : 'no'}`;\n",
        ),
    ]);
    let o = build(t.path(), &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(read(t.path(), "probe/index.html"), "unused=no");
    assert_eq!(read(t.path(), "posts/a/index.html"), "[<p>a</p>\n]");
}

/// 11ty imports a JavaScript layout only when a page uses it: one in the
/// layouts folder that nothing names never runs, whatever it does.
#[test]
fn an_unused_javascript_layout_never_runs() {
    if !has_node() {
        return;
    }
    for body in [
        "globalThis.__unusedRan = true;\nmodule.exports = (d) => d.content;\n",
        "process.exit(0);\n",
        "while (true) {}\n",
        "await new Promise(() => {});\nexport default (d) => d.content;\n",
    ] {
        let name = if body.contains("await") {
            "src/_includes/unused.11ty.mjs"
        } else {
            "src/_includes/unused.11ty.js"
        };
        let t = site(&[
            ("brrrty.config.rhai", ON),
            (name, body),
            (
                "src/_includes/used.11ty.js",
                "module.exports = { data: { layout: 'outer.njk' }, render: (d) => `[${d.content}]` };\n",
            ),
            ("src/_includes/outer.njk", "<{{ content | safe }}>"),
            ("src/a.njk", "---\nlayout: used.11ty.js\n---\na"),
            (
                "src/probe.11ty.js",
                "module.exports = () => `unused=${globalThis.__unusedRan ? 'ran' : 'no'}`;\n",
            ),
        ]);
        let o = build(t.path(), &[]);
        assert!(o.status.success(), "{body}: {}", text(&o));
        assert_eq!(read(t.path(), "a/index.html"), "<[a]>", "{body}");
        assert_eq!(read(t.path(), "probe/index.html"), "unused=no", "{body}");
    }
}

/// 11ty runs each template's module code as its file finishes loading, in
/// an order of its own: state the modules share (a counter in a helper)
/// follows it, and Brrrty refuses rather than guess.
#[test]
fn module_state_shared_at_load_is_refused() {
    if !has_node() {
        return;
    }
    let counter = (
        "src/lib/counter.js",
        "let n = 0;\nmodule.exports = () => ++n;\n",
    );
    // In module code, printed by render.
    let t = site(&[
        ("brrrty.config.rhai", ON),
        counter,
        (
            "src/a.11ty.js",
            "const id = require('./lib/counter.js')();\nmodule.exports = () => `a${id}`;\n",
        ),
        (
            "src/b.11ty.js",
            "const id = require('./lib/counter.js')();\nmodule.exports = () => `b${id}`;\n",
        ),
    ]);
    let o = build(t.path(), &[]);
    let out = text(&o);
    assert_eq!(o.status.code(), Some(1), "{out}");
    assert!(out.contains("js-data-impure"), "{out}");
    assert!(!t.path().join("_site/a/index.html").exists(), "{out}");
    // In `data()`.
    let t = site(&[
        ("brrrty.config.rhai", ON),
        counter,
        (
            "src/a.11ty.js",
            "const next = require('./lib/counter.js');\nmodule.exports = { data: () => ({ id: next() }), render: (d) => `a${d.id}` };\n",
        ),
        (
            "src/b.11ty.js",
            "const next = require('./lib/counter.js');\nmodule.exports = { data: () => ({ id: next() }), render: (d) => `b${d.id}` };\n",
        ),
    ]);
    let o = build(t.path(), &[]);
    let out = text(&o);
    assert_eq!(o.status.code(), Some(1), "{out}");
    assert!(out.contains("in another order"), "{out}");
    // In directory data, read by a page with no function in sight.
    let t = site(&[
        ("brrrty.config.rhai", ON),
        counter,
        (
            "src/x/x.11tydata.js",
            "module.exports = { id: require('../lib/counter.js')() };\n",
        ),
        (
            "src/y/y.11tydata.js",
            "module.exports = { id: require('../lib/counter.js')() };\n",
        ),
        ("src/x/p.njk", "{{ id }}"),
        ("src/y/p.njk", "{{ id }}"),
    ]);
    let o = build(t.path(), &[]);
    let out = text(&o);
    assert_eq!(o.status.code(), Some(1), "{out}");
    assert!(out.contains("in another order"), "{out}");
    // Only the middle one shows its place, which the reverse keeps: the
    // rotation moves it.
    let t = site(&[
        ("brrrty.config.rhai", ON),
        counter,
        (
            "src/a.11ty.js",
            "require('./lib/counter.js')();\nmodule.exports = () => 'a';\n",
        ),
        (
            "src/b.11ty.js",
            "const id = require('./lib/counter.js')();\nmodule.exports = () => `b id=${id}`;\n",
        ),
        (
            "src/c.11ty.js",
            "require('./lib/counter.js')();\nmodule.exports = () => 'c';\n",
        ),
    ]);
    let o = build(t.path(), &[]);
    let out = text(&o);
    assert_eq!(o.status.code(), Some(1), "{out}");
    assert!(out.contains("js-data-impure"), "{out}");
    assert!(!t.path().join("_site/b/index.html").exists(), "{out}");
    // Module code that shares nothing builds.
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/a.11ty.js",
            "const when = new Date().getFullYear() > 2000;\nmodule.exports = () => `a${when}`;\n",
        ),
        (
            "src/b.11ty.js",
            "const r = Math.random() < 2;\nmodule.exports = () => `b${r}`;\n",
        ),
    ]);
    let o = build(t.path(), &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(read(t.path(), "b/index.html"), "btrue");
}

/// A permalink or computed function's `this` is 11ty's filters
/// (`_renderFunction`), which run Brrrty's own.
#[test]
fn permalink_and_computed_functions_call_filters_on_this() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/p.11ty.js",
            "module.exports = { data: { title: 'Hello World', permalink(d) { return `/${this.slugify(d.title)}/`; }, eleventyComputed: { s: function (d) { return this.slug(d.title) + '|' + typeof this.page + '|' + Object.keys(this).join(','); } } }, render: (d) => d.s };\n",
        ),
        (
            "src/plain.11ty.js",
            "module.exports = { data: { permalink() { return '/' + ('tmpl' in this ? 'has-tmpl' : 'no-tmpl') + '/'; } }, render: () => 'p' };\n",
        ),
        (
            "src/t.11ty.js",
            "module.exports = { data: { eleventyComputed: { s: function () { return typeof this.tmpl; } } }, render: (d) => d.s };\n",
        ),
    ]);
    let o = build(t.path(), &[]);
    let out = text(&o);
    assert_eq!(o.status.code(), Some(1), "{out}");
    // Text from 11ty 3.1.8: a computed function's `this` ends with `tmpl`.
    assert_eq!(
        read(t.path(), "hello-world/index.html"),
        "hello-world|undefined|getBundle,getBundleFileUrl,inputPathToUrl,slug,slugify,url,log,getCollectionItemIndex,getCollectionItem,getPreviousCollectionItem,getNextCollectionItem,renderTransforms,tmpl"
    );
    assert!(out.contains("reads `this.tmpl`"), "{out}");
    // A plain permalink function's `this` has no `tmpl` in 11ty.
    assert_eq!(read(t.path(), "no-tmpl/index.html"), "p");
}

/// A filter a render calls from a timer that outlives it is named where
/// it comes from, never counted against another page.
#[test]
fn a_filter_called_after_its_render_names_its_template() {
    if !has_node() {
        return;
    }
    let mut files: Vec<(String, String)> = vec![
        ("brrrty.config.rhai".into(), ON.into()),
        (
            "src/timer.11ty.js".into(),
            "module.exports = function () { setTimeout(() => this.inputPathToUrl('late'), 0); return 'timer'; };\n".into(),
        ),
    ];
    for i in 0..30 {
        files.push((
            format!("src/p{i}.11ty.js"),
            "module.exports = async function () { await new Promise((r) => setTimeout(r, 2)); return this.slugify('A B'); };\n".into(),
        ));
    }
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let t = site(&refs);
    let o = build(t.path(), &[]);
    let out = text(&o);
    assert_eq!(o.status.code(), Some(1), "{out}");
    assert!(
        out.contains("in src/timer.11ty.js after its render ended"),
        "{out}"
    );
}

/// `undefined` from a render reaches a JavaScript layout as `content`, as
/// in 11ty, which prints it as JavaScript does.
#[test]
fn undefined_content_reaches_a_javascript_layout() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/_includes/l.11ty.js",
            "module.exports = (d) => `[${d.content}]`;\n",
        ),
        (
            "src/u.11ty.js",
            "module.exports = { data: { layout: 'l.11ty.js' }, render: () => undefined };\n",
        ),
    ]);
    let o = build(t.path(), &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(read(t.path(), "u/index.html"), "[undefined]");
}

/// 11ty stops computing a page's data at the function that throws: the
/// ones after it never run (here the third logs when it does). Brrrty
/// sends a page's functions together, and the worker stops at the same
/// place. The only runs left are the look each worker takes at what the
/// functions read, as 11ty takes one.
#[test]
fn computed_functions_after_one_that_throws_do_not_run() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        (
            "src/a.11ty.js",
            "module.exports = class {\n  data() { return { title: 't', eleventyComputed: {\n    one: (d) => `${d.title}1`,\n    two: (d) => { if (d.one === 't1') throw new Error('boom two'); return 'x'; },\n    three: (d) => { console.error('THREE RAN with two=' + JSON.stringify(d.two)); return `${d.two}3`; },\n    four: (d) => d.three + '4',\n  } }; }\n  render(d) { return d.four; }\n};\n",
        ),
        ("src/b.njk", "b"),
    ]);
    let o = build(t.path(), &[]);
    let out = text(&o);
    assert_eq!(o.status.code(), Some(1), "{out}");
    assert!(out.contains("boom two"), "{out}");
    // With the real value of `two` it never runs.
    assert!(!out.contains("THREE RAN with two=\"x\""), "{out}");
    let looks = out.matches("THREE RAN with two=\"").count();
    assert_eq!(looks, 3, "{out}");
    assert_eq!(read(t.path(), "b/index.html"), "b");
}

/// What Brrrty sends together comes back right: a page's data too large
/// for one write of the pipe (whose render also asks Brrrty for a filter),
/// a function that waits behind a quick one (its reply held, then sent by
/// the timer), and a page whose function
/// changes its data, after which the workers are sent the shared values
/// again and the replay check steps through the calls one at a time.
#[test]
fn requests_sent_together_come_back_in_order() {
    if !has_node() {
        return;
    }
    let big = "x".repeat(300_000);
    let page = format!(
        "exports.data = {{ big: '{big}', eleventyComputed: {{\n  a: (d) => d.big.length,\n  b: async (d) => {{ await new Promise((r) => setTimeout(r, 150)); return d.a + 1; }},\n  c: (d) => d.b + 1,\n}} }};\nexports.render = function (d) {{ return [d.a, d.b, d.c].join() + '/' + this.slugify('A b'); }};\n"
    );
    let mut files: Vec<(String, String)> = vec![
        ("brrrty.config.rhai".into(), ON.into()),
        ("src/_data/site.json".into(), r#"{"list":[{"n":1},{"n":2}],"o":{"k":1}}"#.into()),
        (
            "src/_data/h.js".into(),
            "module.exports = { poke(o) { o.k = 2; return ''; }, count(l) { return l.length; }, key(o) { return o.k; } };".into(),
        ),
        ("src/big.11ty.js".into(), page),
        ("src/poke.njk".into(), "{{ h.poke(site.o) }}".into()),
    ];
    for i in 0..8 {
        files.push((
            format!("src/p{i}.njk"),
            "{{ h.count(site.list) }}/{{ h.key(site.o) }}".into(),
        ));
    }
    let files: Vec<(&str, &str)> = files
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let t = site(&files);
    let o = build(t.path(), &[]);
    let out = text(&o);
    // Only the page that changes its data is refused.
    assert_eq!(o.status.code(), Some(1), "{out}");
    assert!(out.contains("src/poke.njk"), "{out}");
    assert!(out.contains("changes the data it is given"), "{out}");
    assert!(!out.contains("different result"), "{out}");
    assert_eq!(read(t.path(), "big/index.html"), "300000,300001,300002/a-b");
    for i in 0..8 {
        assert_eq!(read(t.path(), &format!("p{i}/index.html")), "2/1");
    }
}

/// 11ty adds every `addFilter` to a JavaScript template's `this` (called with
/// the template as `this`, so `this.page` is the page); one added for a
/// single engine (`addLiquidFilter`) stays off it. An async one hands the
/// template a promise.
#[test]
fn config_filters_run_on_this_of_a_javascript_template() {
    if !has_node() {
        return;
    }
    let t = site(&[
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        (
            "eleventy.config.js",
            "module.exports = (c) => {\n  c.addFilter('shout', (x) => String(x).toUpperCase() + '!');\n  c.addFilter('where', function () { return this.page.url; });\n  c.addAsyncFilter('later', async (x) => x + '?');\n  c.addLiquidFilter('only', (x) => x);\n};\n",
        ),
        (
            "src/h.11ty.js",
            "module.exports = async function () { return this.shout('a') + this.where() + (await this.later('b')); };\n",
        ),
        (
            "src/o.11ty.js",
            "module.exports = function () { return typeof this.only; };\n",
        ),
    ]);
    let o = build(t.path(), &[]);
    let out = text(&o);
    assert_eq!(o.status.code(), Some(0), "{out}");
    assert_eq!(read(t.path(), "h/index.html"), "A!/h/b?");
    assert_eq!(read(t.path(), "o/index.html"), "undefined");
}

/// 11ty's HtmlBasePlugin adds `transformWithHtmlBase`; with the default base
/// `/` it returns its content unchanged.
#[test]
fn transform_with_html_base_is_a_no_op_for_the_default_base() {
    let t = site(&[
        ("brrrty.config.rhai", "config.add_plugin(\"htmlbase\");\n"),
        (
            "src/t.liquid",
            "{{ '<a href=\"x\">y</a>' | transformWithHtmlBase }}",
        ),
    ]);
    let o = build(t.path(), &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(read(t.path(), "t/index.html"), "<a href=\"x\">y</a>");
}

/// With a full-URL base, `transformWithHtmlBase` rewrites the URLs in the
/// HTML it is given (the stock base-blog feed templates do this; Nunjucks
/// autoescapes the result, hence `&quot;`).
#[test]
fn transform_with_html_base_rewrites_urls_against_a_full_url_base() {
    let t = site(&[
        (
            "brrrty.config.rhai",
            "config.add_plugin(\"rss\", #{ feed: false });\n",
        ),
        (
            "src/post.md",
            "---\ntitle: Hello\ntags: posts\ndate: 2026-01-02\n---\nSee [the about page](/about/) and ![pic](/img/a.png).\n",
        ),
        (
            "src/feed.njk",
            "---\npermalink: /feed.xml\n---\n{%- for post in collections.posts %}{% set u %}{{ post.url | htmlBaseUrl(\"https://example.com\") }}{% endset %}{{ post.templateContent | transformWithHtmlBase(u, post.url) }}{%- endfor %}",
        ),
    ]);
    let o = build(t.path(), &[]);
    assert!(o.status.success(), "{}", text(&o));
    let out = read(t.path(), "feed.xml");
    assert!(
        out.contains("href=&quot;https://example.com/about/&quot;"),
        "{out}"
    );
    assert!(
        out.contains("src=&quot;https://example.com/img/a.png&quot;"),
        "{out}"
    );
}

/// `htmlBaseUrl` and `transformWithHtmlBase` of a relative URL resolve it
/// against the calling page's url (11ty's `this.page.url`) when no page url
/// argument is given.
#[test]
fn html_base_filters_use_the_current_page_url_for_relative_urls() {
    let t = site(&[
        (
            "brrrty.config.rhai",
            "config.add_plugin(\"rss\", #{ feed: false });\n",
        ),
        (
            "src/sub/f.njk",
            "---\npermalink: /sub/feed.xml\n---\n{{ \"b/\" | htmlBaseUrl(\"https://ex.org/\") }}|{{ '<a href=\"c/\">x</a>' | transformWithHtmlBase(\"https://ex.org/\") | safe }}",
        ),
        (
            "src/sub/l.liquid",
            "---\npermalink: /sub/l.txt\n---\n{{ \"b/\" | htmlBaseUrl: \"https://ex.org/\" }}",
        ),
    ]);
    let o = build(t.path(), &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(read(t.path(), "sub/l.txt"), "https://ex.org/sub/b/");
    assert_eq!(
        read(t.path(), "sub/feed.xml"),
        "https://ex.org/sub/b/|<a href=\"https://ex.org/sub/c/\">x</a>"
    );
}

/// 11ty adds the `inputPathToUrl` filter to every site: a source file's
/// path becomes that template's URL, with its `?query` and `#hash` kept,
/// found from the input folder or relative to the page calling it.
#[test]
fn input_path_to_url_filter_maps_a_source_file_to_its_url() {
    let t = site(&[
        (
            "src/a.liquid",
            "{{ 'b.md' | inputPathToUrl }}|{{ './src/b.md#x' | inputPathToUrl }}|{{ 'https://e.com/z' | inputPathToUrl }}",
        ),
        ("src/n.njk", "{{ 'b.md?q=1' | inputPathToUrl }}"),
        ("src/sub/c.liquid", "{{ 'd.md' | inputPathToUrl }}"),
        ("src/sub/d.md", "d"),
        ("src/b.md", "b"),
    ]);
    let o = build(t.path(), &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(read(t.path(), "a/index.html"), "/b/|/b/#x|https://e.com/z");
    assert_eq!(read(t.path(), "n/index.html"), "/b/?q=1");
    assert_eq!(read(t.path(), "sub/c/index.html"), "/sub/d/");
}

/// A path that is no template's source file is an error in the filter (the
/// transform leaves such links alone).
#[test]
fn input_path_to_url_filter_refuses_an_unknown_file() {
    let t = site(&[("src/a.liquid", "{{ 'nope.md' | inputPathToUrl }}")]);
    let o = build(t.path(), &[]);
    assert_eq!(o.status.code(), Some(1), "{}", text(&o));
    assert!(
        text(&o).contains("could not find a matching target for nope.md"),
        "{}",
        text(&o)
    );
}

/// `this.inputPathToUrl` on a JavaScript template is 11ty's own filter.
#[test]
fn input_path_to_url_is_on_this_of_a_javascript_template() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", "config.set_js_data(\"node\");\n"),
        (
            "src/j.11ty.js",
            "module.exports = function () { return this.inputPathToUrl('b.md'); };\n",
        ),
        ("src/b.md", "b"),
    ]);
    let o = build(t.path(), &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(read(t.path(), "j/index.html"), "/b/");
}

fn input_path_to_url_override_site(config: &[(&str, &str)]) -> tempfile::TempDir {
    let mut files = vec![
        ("src/a.liquid", "{{ 'b.md' | inputPathToUrl }}"),
        ("src/n.njk", "{{ 'b.md' | inputPathToUrl }}"),
        (
            "src/j.11ty.js",
            "module.exports = function () { return this.inputPathToUrl('b.md'); };\n",
        ),
        ("src/b.md", "b"),
    ];
    files.extend_from_slice(config);
    site(&files)
}

/// 11ty adds its `inputPathToUrl` before the user's config runs, so a
/// filter of that name in the config replaces it in every template language.
#[test]
fn a_config_filter_named_input_path_to_url_wins() {
    if !has_node() {
        return;
    }
    let t = input_path_to_url_override_site(&[(
        "brrrty.config.rhai",
        "config.set_js_data(\"node\");\nconfig.add_filter(\"inputPathToUrl\", |s| `mine ${s}`);\n",
    )]);
    let o = build(t.path(), &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(read(t.path(), "a/index.html"), "mine b.md");
    assert_eq!(read(t.path(), "n/index.html"), "mine b.md");
    assert_eq!(read(t.path(), "j/index.html"), "mine b.md");
}

/// The same for a JS config's filter: it wins in Liquid, Nunjucks and on a
/// JavaScript template's `this`.
#[test]
fn a_js_config_filter_named_input_path_to_url_wins() {
    if !has_node() {
        return;
    }
    let t = input_path_to_url_override_site(&[
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        (
            "eleventy.config.js",
            "module.exports = (c) => { c.addFilter('inputPathToUrl', (s) => 'js ' + s); };\n",
        ),
    ]);
    let o = build(t.path(), &[]);
    let out = text(&o);
    assert_eq!(o.status.code(), Some(0), "{out}");
    assert_eq!(read(t.path(), "a/index.html"), "js b.md");
    assert_eq!(read(t.path(), "n/index.html"), "js b.md");
    assert_eq!(read(t.path(), "j/index.html"), "js b.md");
}

/// A plugin's filter (here HtmlBasePlugin's `htmlBaseUrl`) wins over a JS
/// config's of the same name in every language, `this` included.
#[test]
fn a_plugin_filter_wins_over_a_js_config_filter_on_this() {
    if !has_node() {
        return;
    }
    let t = site(&[
        (
            "brrrty.config.rhai",
            "config.add_plugin(\"htmlbase\");\nconfig.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        (
            "eleventy.config.js",
            "module.exports = (c) => { c.addFilter('htmlBaseUrl', (s) => 'js ' + s); };\n",
        ),
        ("src/a.liquid", "{{ 'x' | htmlBaseUrl }}"),
        ("src/n.njk", "{{ 'x' | htmlBaseUrl }}"),
        (
            "src/j.11ty.js",
            "module.exports = function () { return this.htmlBaseUrl('x'); };\n",
        ),
    ]);
    let o = build(t.path(), &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(read(t.path(), "a/index.html"), "x");
    assert_eq!(read(t.path(), "n/index.html"), "x");
    assert_eq!(read(t.path(), "j/index.html"), "x");
}

/// 11ty calls each `this` function with `this || {}` (`augmentFunction`),
/// so a filter taken off `this` and called detached still sees `this.page`.
#[test]
fn a_detached_config_filter_call_sees_page() {
    if !has_node() {
        return;
    }
    let t = site(&[
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        (
            "eleventy.config.js",
            "module.exports = (c) => { c.addFilter('pg', function () { return this.page.url; }); };\n",
        ),
        (
            "src/d.11ty.js",
            "module.exports = function () { const { pg } = this; return pg(); };\n",
        ),
    ]);
    let o = build(t.path(), &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(read(t.path(), "d/index.html"), "/d/");
}

/// A config filter that throws fails the build with its own error, not
/// as an order-dependent render.
#[test]
fn a_throwing_config_filter_on_this_reports_its_error() {
    if !has_node() {
        return;
    }
    let t = site(&[
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        (
            "eleventy.config.js",
            "module.exports = (c) => { c.addFilter('boom', function () { throw new Error('kaboom'); }); };\n",
        ),
        (
            "src/d.11ty.js",
            "module.exports = function () { return this.boom(); };\n",
        ),
    ]);
    let o = build(t.path(), &[]);
    let out = text(&o);
    assert!(!o.status.success(), "{out}");
    assert!(out.contains("kaboom"), "{out}");
    assert!(!out.contains("js-data-impure"), "{out}");
    assert!(out.contains("js-data-error"), "{out}");
}

/// Paginating the whole `collections` object makes a page per key, and the
/// key order sets each page's number and neighbours: with the order unknown,
/// a page that shows one is refused, and one that doesn't builds.
#[test]
fn paginating_all_collections_is_refused_where_the_order_shows() {
    if !has_node() {
        return;
    }
    for (body, builds) in [("{{ tag }}", true), ("{{ pagination.pageNumber }}", false)] {
        let t = site(&[
            ("brrrty.config.rhai", ON),
            (
                "src/job.11ty.js",
                "module.exports = { data: { tags: 'job', date: '2024-02-01', title: 'Js' }, render: () => 'js job' };\n",
            ),
            (
                "src/tags.njk",
                &format!(
                    "---\npagination:\n  data: collections\n  size: 1\n  alias: tag\npermalink: \"tags/{{{{ tag }}}}/\"\n---\n{body}"
                ),
            ),
        ]);
        let o = build(t.path(), &[]);
        let out = text(&o);
        assert_eq!(o.status.success(), builds, "{body}: {out}");
        assert_eq!(t.path().join("_site/tags/job").exists(), builds, "{out}");
        if !builds {
            assert!(out.contains("whose order 11ty decides"), "{out}");
        }
    }
}

/// A refused template that paginates the names in `collections` but is
/// excluded from the collections adds nothing to them: the pages that read
/// `collections` still build.
#[test]
fn an_excluded_refused_pagination_does_not_block_pages_that_read_collections() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        ("src/a/a.11tydata.js", "module.exports = { tags: 'x' };\n"),
        ("src/b/b.11tydata.js", "module.exports = { tags: 'y' };\n"),
        ("src/a/p.md", "---\ntitle: P\n---\np"),
        ("src/b/q.md", "---\ntitle: Q\n---\nq"),
        (
            "src/tags.njk",
            "---\npagination:\n  data: collections\n  size: 1\n  alias: tag\neleventyExcludeFromCollections: true\npermalink: \"tags/{{ pagination.pageNumber }}/\"\n---\n{{ tag }}",
        ),
        (
            "src/index.njk",
            "{% for p in collections.all %}{{ p.url }} {% endfor %}",
        ),
    ]);
    let o = build(t.path(), &[]);
    let out = text(&o);
    // The tag pages, whose paths follow the order, are refused; the others are written.
    assert!(
        out.contains("this page paginates the names in `collections`"),
        "{out}"
    );
    assert!(
        !out.contains("a template that paginates a collection failed"),
        "{out}"
    );
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "/a/p/ /b/q/ / ",
        "{out}"
    );
}

/// 11ty's `getPreviousCollectionItem` / `getNextCollectionItem` /
/// `getCollectionItem` / `getCollectionItemIndex` filters, built in: the
/// current page is found in the collection, `undefined` (empty) at the ends.
#[test]
fn collection_item_filters_find_the_neighbours_of_the_current_page() {
    let fm = |d: &str| format!("---\ntags: post\ndate: {d}\n---\n");
    let liquid = |d: &str| {
        format!(
            "{}{{% assign p = collections.post | getPreviousCollectionItem %}}{{% assign n = collections.post | getNextCollectionItem %}}{{% assign c = collections.post | getCollectionItem %}}[{{{{ p.url }}}}|{{{{ n.url }}}}|{{{{ c.url }}}}|{{{{ collections.post | getCollectionItemIndex }}}}]",
            fm(d)
        )
    };
    let njk = format!(
        "{}[{{{{ (collections.post | getPreviousCollectionItem).url }}}}|{{{{ (collections.post | getNextCollectionItem).url }}}}|{{{{ collections.post | getCollectionItemIndex }}}}|{{{{ (collections.post | getNextCollectionItem(collections.post[0])).url }}}}|{{{{ (collections.post | getNextCollectionItem(collections.post[1])).url }}}}|{{{{ collections.post | getCollectionItemIndex(collections.post[2]) }}}}]",
        fm("2024-01-02")
    );
    let t = site(&[
        ("src/a.liquid", &liquid("2024-01-01")),
        ("src/b.njk", &njk),
        ("src/c.liquid", &liquid("2024-01-03")),
        (
            "src/other.liquid",
            "[{{ collections.post | getNextCollectionItem }}|{{ collections.post | getCollectionItemIndex }}]",
        ),
    ]);
    let o = build(t.path(), &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(read(t.path(), "a/index.html"), "[|/b/|/a/|0]");
    assert_eq!(read(t.path(), "b/index.html"), "[/a/|/c/|1|/b/|/c/|2]");
    assert_eq!(read(t.path(), "c/index.html"), "[/b/||/c/|2]");
    assert_eq!(read(t.path(), "other/index.html"), "[|]");
}

/// The built-in collection-item filters, called from a JavaScript template
/// (`this.getNextCollectionItem(data.collections.post)`), need only an
/// item's `inputPath`, `outputPath` and `url`, so they run.
#[test]
fn collection_item_filters_work_from_a_javascript_template() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", ON),
        ("src/a.md", "---\ntags: post\ndate: 2024-01-01\n---\na\n"),
        (
            "src/b.11ty.js",
            "module.exports = { data: { tags: 'post', date: '2024-01-02' }, render(data) { const l = data.collections.post; const n = this.getNextCollectionItem(l); const p = this.getPreviousCollectionItem(l); return `[${p && p.url}|${n && n.url}|${this.getCollectionItemIndex(l)}]`; } };\n",
        ),
        ("src/c.md", "---\ntags: post\ndate: 2024-01-03\n---\nc\n"),
    ]);
    let o = build(t.path(), &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(read(t.path(), "b/index.html"), "[/a/|/c/|1]");
}

/// Two JavaScript data files that cover different templates leave the order
/// between their pages unknown, not the order among one file's pages (the
/// order Brrrty uses on a site with one). So a `getAll()` list of pages under
/// one set of files is the same on every build.
fn one_group_site(pick: &str) -> tempfile::TempDir {
    let page = |title: &str, nav: &str| format!("---\ntitle: {title}\nnav: {nav}\n---\n{title}\n");
    site(&[
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        (
            "eleventy.config.js",
            &format!(
                "module.exports = function (c) {{\n  c.addCollection(\"menu\", (api) => api.getAll().filter((i) => i.data.nav === \"{pick}\"));\n}};\n"
            ),
        ),
        ("src/a/a.11tydata.js", "module.exports = { a: 1 };\n"),
        ("src/b/b.11tydata.js", "module.exports = { b: 1 };\n"),
        ("src/a/one.md", &page("A1", "main")),
        ("src/a/two.md", &page("A2", "main")),
        ("src/a/three.md", &page("A3", "docs")),
        ("src/b/four.md", &page("B1", "docs")),
        (
            "src/index.njk",
            "{% for p in collections.menu %}{{ p.data.title }}\n{% endfor %}",
        ),
    ])
}

#[test]
fn get_all_is_allowed_when_every_page_it_keeps_shares_its_data_files() {
    if !has_node() {
        return;
    }
    let t = one_group_site("main");
    let o = build(t.path(), &[]);
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    let index = fs::read_to_string(t.path().join("_site/index.html")).unwrap();
    assert_eq!(index, "A1\nA2\n", "{out}");
}

#[test]
fn get_all_is_still_refused_when_it_mixes_pages_of_two_data_files() {
    if !has_node() {
        return;
    }
    let t = one_group_site("docs");
    let o = build(t.path(), &[]);
    let out = text(&o);
    assert!(!o.status.success(), "{out}");
    assert!(
        out.contains("getAll() gives pages in the order 11ty added them"),
        "{out}"
    );
}

/// Three sets of JavaScript data files, `a`, `b` and `c`, with one page for each
/// `(file, topic)`, and a `result` collection that is what `body` returns from `api`.
fn three_sets_site(pages: &[(&str, &str)], body: &str) -> tempfile::TempDir {
    let config = format!(
        "module.exports = function (c) {{\n  c.addCollection(\"result\", (api) => {{ {body} }});\n}};\n"
    );
    let pages: Vec<(String, String)> = pages
        .iter()
        .map(|(file, topic)| {
            (
                format!("src/{file}.md"),
                format!("---\ntopic: {topic}\n---\n{topic}\n"),
            )
        })
        .collect();
    let mut files = vec![
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        ("eleventy.config.js", config.as_str()),
        ("src/a/a.11tydata.js", "module.exports = { a: 1 };\n"),
        ("src/b/b.11tydata.js", "module.exports = { b: 1 };\n"),
        ("src/c/c.11tydata.js", "module.exports = { c: 1 };\n"),
        ("src/index.njk", "{{ collections.result | join(\" \") }}"),
    ];
    files.extend(pages.iter().map(|(f, b)| (f.as_str(), b.as_str())));
    site(&files)
}

/// Asserts that the `result` collection is refused because it follows the add order.
fn assert_order_refused(t: &tempfile::TempDir) {
    let o = build(t.path(), &[]);
    let out = text(&o);
    let index = fs::read_to_string(t.path().join("_site/index.html"));
    assert!(!o.status.success(), "wrote {index:?}: {out}");
    assert!(
        out.contains("getAll() gives pages in the order 11ty added them"),
        "{out}"
    );
}

const TOPICS_SEEN: &str =
    "return [...new Set(api.getAll().map((i) => i.data.topic).filter(Boolean))];";

/// Real 11ty 3.1.8 writes `y x z` when `b`'s data file loads first. Neither the
/// usual order nor its opposite puts `b` first.
#[test]
fn get_all_is_refused_for_a_tag_list_that_follows_which_of_three_sets_is_first() {
    if !has_node() {
        return;
    }
    assert_order_refused(&three_sets_site(
        &[
            ("a/one", "x"),
            ("a/two", "z"),
            ("b/one", "y"),
            ("c/one", "x"),
            ("c/two", "z"),
        ],
        TOPICS_SEEN,
    ));
}

/// The same with one page in each set, where the usual order reads the same backwards.
#[test]
fn get_all_is_refused_for_a_tag_list_of_one_page_in_each_of_three_sets() {
    if !has_node() {
        return;
    }
    assert_order_refused(&three_sets_site(
        &[("a/one", "x"), ("b/one", "y"), ("c/one", "x")],
        TOPICS_SEEN,
    ));
}

/// A value each page overwrites is the last page's, so it follows which set is last.
#[test]
fn get_all_is_refused_for_a_value_that_follows_which_of_three_sets_is_last() {
    if !has_node() {
        return;
    }
    assert_order_refused(&three_sets_site(
        &[("a/one", "x"), ("b/one", "y"), ("c/one", "x")],
        "let last; for (const i of api.getAll()) if (i.data.topic) last = i.data.topic; return [last];",
    ));
}

/// The same with JavaScript templates, each added when its file has loaded: the usual order
/// (`a`, `b`, `c`) and its opposite both see `x` first, but `b` may load first.
#[test]
fn get_all_is_refused_for_a_tag_list_that_follows_which_javascript_template_is_first() {
    if !has_node() {
        return;
    }
    let t = three_sets_site(&[("a", "x")], TOPICS_SEEN);
    for set in ["a", "b", "c"] {
        fs::remove_dir_all(t.path().join("src").join(set)).unwrap();
    }
    for (file, topic) in [("b", "y"), ("c", "x")] {
        fs::write(
            t.path().join(format!("src/{file}.11ty.js")),
            format!(
                "module.exports = class {{ data() {{ return {{ topic: \"{topic}\" }}; }} render() {{ return \"\"; }} }};\n"
            ),
        )
        .unwrap();
    }
    assert_order_refused(&t);
}

/// An object's keys are listed in the order they were added, which here is the order
/// of the pages.
#[test]
fn get_all_is_refused_for_an_object_whose_key_order_follows_the_pages() {
    if !has_node() {
        return;
    }
    let t = three_sets_site(
        &[("a/one", "x"), ("b/one", "y")],
        "const by = {}; for (const i of api.getAll()) if (i.data.topic) by[i.data.topic] = 1; return by;",
    );
    fs::write(
        t.path().join("src/index.njk"),
        "{% for k, v in collections.result %}{{ k }} {% endfor %}",
    )
    .unwrap();
    assert_order_refused(&t);
}

/// All orders are tried in one call: a callback that keeps one list and fills it again
/// each time is compared by what the list held.
#[test]
fn get_all_is_refused_when_the_callback_refills_one_list_in_the_order_of_the_pages() {
    if !has_node() {
        return;
    }
    assert_order_refused(&three_sets_site(
        &[("a/one", "x"), ("b/one", "y")],
        "const kept = (globalThis.kept ??= []); kept.length = 0; for (const i of api.getAll()) if (i.data.topic) kept.push(i.data.topic); return kept;",
    ));
}

/// The usual sorted tag list is the same in any order of the sets.
#[test]
fn get_all_is_allowed_for_a_sorted_tag_list_of_three_sets() {
    if !has_node() {
        return;
    }
    let t = three_sets_site(
        &[("a/one", "x"), ("b/one", "y"), ("c/one", "x")],
        "return [...new Set(api.getAll().map((i) => i.data.topic).filter(Boolean))].sort();",
    );
    let o = build(t.path(), &[]);
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    let index = fs::read_to_string(t.path().join("_site/index.html")).unwrap();
    assert_eq!(index, "x y", "{out}");
}

/// Trying a callback in every order must not read the item list, or record the lists in the
/// result, again for each order: on a site with 1000 JavaScript templates that took longer than
/// the rest of the build. Counted, since a time limit would depend on the machine.
#[test]
fn get_all_tried_in_every_order_reads_the_items_and_records_the_result_once() {
    if !has_node() {
        return;
    }
    let t = three_sets_site(
        &[("a/one", "x"), ("b/one", "y"), ("c/one", "x")],
        "return [...new Set(api.getAll().map((i) => i.data.topic).filter(Boolean))].sort();",
    );
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .args(["build", "--input", "src"])
        .env_remove("BRRRTY_NODE")
        .env("BRRRTY_JS_TRACE", "1")
        .output()
        .expect("run brrrty");
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    let note = out
        .lines()
        .find(|l| l.starts_with("note: collection result tried in "))
        .unwrap_or_else(|| panic!("no trial: {out}"));
    // The three pages and the index, each a set of its own: the usual order twice, and eleven others
    // (see `set_orders`).
    assert_eq!(
        note,
        "note: collection result tried in 13 orders: 4 items, 4 item reads, 1 results recorded"
    );
}

/// 30 pages, each with a date of its own, over three sets of JavaScript data files, and a
/// `latest` collection that is what `body` returns from `api`.
fn latest_site(body: &str, day: impl Fn(usize) -> usize) -> tempfile::TempDir {
    let config = format!(
        "module.exports = function (c) {{\n  c.addCollection(\"latest\", (api) => {{ {body} }});\n}};\n"
    );
    let t = three_sets_site(&[], "return [];");
    fs::write(t.path().join("eleventy.config.js"), config).unwrap();
    for i in 0..30 {
        let set = ["a", "b", "c"][i % 3];
        fs::write(
            t.path().join(format!("src/{set}/p{i:02}.md")),
            format!("---\ndate: 2024-01-{:02}\n---\np{i}\n", day(i)),
        )
        .unwrap();
    }
    fs::write(
        t.path().join("src/index.njk"),
        "---\ndate: 2023-01-01\n---\n{% for p in collections.latest %}{{ p.fileSlug }} {% endfor %}",
    )
    .unwrap();
    t
}

/// How many orders the trace says `latest` was tried in, after a build that gives `want`.
fn latest_tried(t: &tempfile::TempDir, want: &str) -> usize {
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .args(["build", "--no-order-check", "--input", "src"])
        .env_remove("BRRRTY_NODE")
        .env("BRRRTY_JS_TRACE", "1")
        .output()
        .expect("run brrrty");
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    assert_eq!(read(t.path(), "index.html"), want, "{out}");
    let note = "note: collection latest tried in ";
    // Trying it must not look like the site changing a built-in, which builds everything again.
    assert_eq!(out.matches(note).count(), 1, "{out}");
    let rest = out
        .lines()
        .find_map(|l| l.strip_prefix(note))
        .unwrap_or_else(|| panic!("no trial: {out}"));
    rest.split(' ').next().unwrap().parse().unwrap()
}

const WORK_ON_EACH: &str = "const all = []; for (const item of api.getAll()) { let n = 0; for (let i = 0; i < 1000; i++) n += i; if (n > 0) all.push(item); } return all.sort((a, b) => b.date - a.date).slice(0, 5);";

/// A sort in which no two pages tie gives one list whatever order they come in, so a callback
/// that does its work on each page isn't run again for every order (brrrty#1184).
#[test]
fn a_callback_that_sorts_with_no_ties_is_not_run_in_every_order() {
    if !has_node() {
        return;
    }
    let tried = latest_tried(
        &latest_site(WORK_ON_EACH, |i| i + 1),
        "p29 p28 p27 p26 p25 ",
    );
    assert!(tried <= 3, "tried in {tried} orders");
    // Pages that tie after the ones it keeps change nothing.
    let tied = latest_site(WORK_ON_EACH, |i| if i < 20 { 1 } else { i });
    let tried = latest_tried(&tied, "p29 p28 p27 p26 p25 ");
    assert!(tried <= 3, "tried in {tried} orders");
}

/// Without that proof every order is tried still, and a result that follows it is refused.
#[test]
fn a_callback_whose_sort_does_not_settle_the_order_is_tried_in_every_order() {
    if !has_node() {
        return;
    }
    let refused = |t: tempfile::TempDir| {
        let out = text(&build(t.path(), &["--no-order-check"]));
        assert!(
            out.contains("getAll() gives pages in the order 11ty added them"),
            "{out}"
        );
        assert!(!t.path().join("_site/index.html").exists(), "{out}");
    };
    // The fifth and the sixth tie.
    refused(latest_site(
        WORK_ON_EACH,
        |i| if i == 25 { 25 } else { i + 1 },
    ));
    // What is sorted follows which page is first: only an order with a page of `b` first shows it.
    refused(latest_site(
        "return api.getAll().filter((p, i, all) => !all.find((q) => q.fileSlug).inputPath.includes(\"/b/\")).sort((a, b) => b.date - a.date).slice(0, 5);",
        |i| i + 1,
    ));
    // The keys don't say it all: the sort is by the month, which all but one page share.
    let same = latest_site(
        "return api.getAll().sort((a, b) => b.date.getMonth() - a.date.getMonth()).map((p) => p.date.getFullYear()).slice(0, 1).filter((y) => y < 0);",
        |i| i + 1,
    );
    assert!(latest_tried(&same, "") > 3);
}

/// 11ty never adds the pages of one folder the other way round, so a result (or an error) that only
/// that gives refuses nothing: every order it can add them in is tried instead.
#[test]
fn a_callback_that_differs_only_with_the_pages_reversed_is_tried_in_every_order() {
    if !has_node() {
        return;
    }
    for answer in ["return false", "throw new Error(\"reversed\")"] {
        let t = latest_site("", |i| i + 1);
        let config = format!(
            "let last;\nconst fine = (p) => {{ const was = last; last = p.fileSlug; if (was === \"p03\" && last === \"p00\") {answer}; return true; }};\nmodule.exports = function (c) {{\n  c.addCollection(\"latest\", (api) => api.getAll().filter((p) => fine(p)).sort((a, b) => a.date - b.date).slice(0, 5));\n}};\n"
        );
        fs::write(t.path().join("eleventy.config.js"), config).unwrap();
        let tried = latest_tried(&t, " p00 p01 p02 p03 ");
        assert!(tried > 3, "tried in {tried} orders");
    }
}

/// The proof takes the site's own functions to answer alike for the same page, and the second order
/// checks that. This one answers by the page it saw before, and the first of the other orders the
/// data files allow is the usual one again here: only the pages the other way round tell.
#[test]
fn a_callback_that_sorts_what_a_function_with_a_memory_picks_is_refused() {
    if !has_node() {
        return;
    }
    let config = r#"let last;
const afterA = (p) => { const r = last === "a" && p.data.kind === "b"; last = p.data.kind || "none"; return r; };
module.exports = function (c) {
  c.addCollection("latest", (api) => api.getAll().filter((p) => afterA(p)).sort((a, b) => b.date - a.date));
};
"#;
    let mut files = vec![
        (
            "brrrty.config.rhai".to_string(),
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n".to_string(),
        ),
        ("eleventy.config.js".to_string(), config.to_string()),
        (
            "src/a/a.11tydata.js".to_string(),
            "module.exports = { kind: \"a\" };\n".to_string(),
        ),
        (
            "src/b/b.11tydata.js".to_string(),
            "module.exports = { kind: \"b\" };\n".to_string(),
        ),
        (
            "src/b/x/x.11tydata.js".to_string(),
            "module.exports = { more: 1 };\n".to_string(),
        ),
        (
            "src/index.njk".to_string(),
            "---\ndate: 2023-01-01\n---\n{% for p in collections.latest %}{{ p.fileSlug }} {% endfor %}"
                .to_string(),
        ),
    ];
    for i in 1..=6 {
        let dir = if i <= 3 { "a" } else { "b/x" };
        files.push((
            format!("src/{dir}/p{i}.md"),
            format!("---\ndate: 2024-01-0{i}\n---\np{i}\n"),
        ));
    }
    let files: Vec<(&str, &str)> = files
        .iter()
        .map(|(f, b)| (f.as_str(), b.as_str()))
        .collect();
    let t = site(&files);
    assert_order_refused(&t);
    let out = text(&build(t.path(), &["--no-order-check"]));
    assert!(
        out.contains("getAll() gives pages in the order 11ty added them"),
        "{out}"
    );
    assert!(!t.path().join("_site/index.html").exists(), "{out}");
}

/// A config collection may call `getAll()` when two JavaScript data files make
/// the add order unknown, as long as its result is the same under any order of
/// the pages: here a sort by date with no ties.
fn get_all_sorted_site(dates: [&str; 3]) -> tempfile::TempDir {
    let page =
        |title: &str, date: &str| format!("---\ntitle: {title}\ndate: {date}\n---\n{title}\n");
    site(&[
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        (
            "eleventy.config.js",
            "module.exports = function (c) {\n  c.addCollection(\"everything\", (api) => api.getAll().filter((i) => i.data.title).sort((x, y) => y.date - x.date));\n};\n",
        ),
        (
            "src/a/a.11tydata.js",
            "module.exports = { tags: [\"x\"] };\n",
        ),
        (
            "src/b/b.11tydata.js",
            "module.exports = { tags: [\"y\"] };\n",
        ),
        ("src/a/one.md", &page("A1", dates[0])),
        ("src/b/two.md", &page("B1", dates[1])),
        (
            "src/index.njk",
            &format!(
                "---\ntitle: Home\ndate: {}\n---\n{{% for p in collections.everything %}}{{{{ p.data.title }}}}\n{{% endfor %}}",
                dates[2]
            ),
        ),
    ])
}

#[test]
fn get_all_is_allowed_when_the_callback_sorts_to_one_order() {
    if !has_node() {
        return;
    }
    let t = get_all_sorted_site(["2024-01-01", "2024-02-01", "2024-03-01"]);
    let o = build(t.path(), &[]);
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    let index = fs::read_to_string(t.path().join("_site/index.html")).unwrap();
    assert_eq!(index, "Home\nB1\nA1\n", "{out}");
}

#[test]
fn get_all_is_still_refused_when_the_sort_has_tied_dates() {
    if !has_node() {
        return;
    }
    let t = get_all_sorted_site(["2024-01-01", "2024-01-01", "2024-03-01"]);
    let o = build(t.path(), &[]);
    let out = text(&o);
    assert!(!o.status.success(), "{out}");
    assert!(
        out.contains("getAll() gives pages in the order 11ty added them"),
        "{out}"
    );
}

#[test]
fn get_all_is_allowed_when_a_page_the_callback_drops_ties_a_date() {
    if !has_node() {
        return;
    }
    let t = get_all_sorted_site(["2024-01-01", "2024-02-01", "2024-03-01"]);
    fs::create_dir_all(t.path().join("src/c")).unwrap();
    fs::write(
        t.path().join("src/c/other.md"),
        "---\ndate: 2024-01-01\n---\nother\n",
    )
    .unwrap();
    let o = build(t.path(), &[]);
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    let index = fs::read_to_string(t.path().join("_site/index.html")).unwrap();
    assert_eq!(index, "Home\nB1\nA1\n", "{out}");
}

#[test]
fn get_all_is_allowed_when_one_paginated_template_has_pages_with_the_same_date() {
    if !has_node() {
        return;
    }
    let t = get_all_sorted_site(["2024-01-01", "2024-02-01", "2024-03-01"]);
    fs::create_dir_all(t.path().join("src/c")).unwrap();
    fs::write(
        t.path().join("src/c/pages.njk"),
        "---\npagination:\n  data: list\n  size: 1\n  alias: item\n  addAllPagesToCollections: true\npermalink: \"c/{{ item }}/\"\neleventyComputed:\n  title: \"P{{ item }}\"\ndate: 2024-02-15\nlist: [p1, p2]\n---\n{{ item }}\n",
    )
    .unwrap();
    let o = build(t.path(), &[]);
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    let index = fs::read_to_string(t.path().join("_site/index.html")).unwrap();
    assert_eq!(index, "Home\nPp1\nPp2\nB1\nA1\n", "{out}");
}

/// A Buffer in a template's `data` stays in Node: only a page that reads it anywhere else is
/// refused, and the message names the key.
#[test]
fn a_buffer_in_data_refuses_only_the_page_that_reads_it_outside_node() {
    if !has_node() {
        return;
    }
    let page = |layout: &str| {
        format!(
            "module.exports = {{ data: {{ layout: '{layout}', css: Buffer.from('p{{}}') }}, render: ({{ css }}) => String(css) }};\n"
        )
    };
    let (quiet, loud) = (page("quiet.njk"), page("loud.njk"));
    let t = site(&[
        ("brrrty.config.rhai", ON),
        ("src/_includes/quiet.njk", "{{ content | safe }}"),
        ("src/_includes/loud.njk", "{{ css }}"),
        ("src/quiet.11ty.js", &quiet),
    ]);
    let o = build(t.path(), &[]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(read(t.path(), "quiet/index.html"), "p{}");

    fs::write(t.path().join("src/loud.11ty.js"), loud).unwrap();
    let o = build(t.path(), &[]);
    let said = text(&o);
    assert!(!o.status.success(), "{said}");
    assert!(said.contains("data.css"), "{said}");
    assert!(said.contains("Buffer"), "{said}");
    assert!(said.contains("loud.11ty.js"), "{said}");
    assert!(!said.contains("quiet.11ty.js"), "{said}");
}

/// 12 posts whose content is ready one after another, and what `extra` adds.
fn slow_posts_site(extra: &[(&str, &str)]) -> tempfile::TempDir {
    let posts: Vec<(String, String)> = (0..12)
        .map(|i| {
            (
                format!("src/posts/p{i:02}.njk"),
                format!(
                    "---\ntags: post\ndate: 2024-01-{:02}\n---\n{{% wait {} %}}p{i}",
                    i + 1,
                    i * 20
                ),
            )
        })
        .collect();
    let mut files: Vec<(&str, &str)> = vec![
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        (
            "eleventy.config.js",
            "module.exports = (c) => { c.addAsyncShortcode(\"wait\", (ms) => new Promise((r) => setTimeout(() => r(\"\"), ms))); };\n",
        ),
    ];
    files.extend(posts.iter().map(|(p, b)| (p.as_str(), b.as_str())));
    files.extend_from_slice(extra);
    site(&files)
}

/// How many `render` requests Node got, from a traced build that must work.
fn traced_renders(dir: &Path) -> usize {
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(dir)
        .args(["build", "--input", "src"])
        .env_remove("BRRRTY_NODE")
        .env("BRRRTY_JS_TRACE", "1")
        .output()
        .expect("run brrrty");
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    out.lines()
        .filter_map(|l| l.strip_prefix("note:   render: "))
        .filter_map(|l| l.split(' ').next()?.parse().ok())
        .max()
        .unwrap_or_else(|| panic!("no render count: {out}"))
}

const ALL_POSTS: &str = "data.collections.post.map((p) => p.templateContent.trim()).join(\",\")";

fn posts_joined() -> String {
    let all: Vec<String> = (0..12).map(|i| format!("p{i}")).collect();
    all.join(",")
}

/// A JavaScript template stops at the first post whose content isn't rendered yet, so it names one
/// post at a time. Rendering it again after each one took a render per post, and the replay check
/// ran them all again: 100 s on a site of 6,800 posts that 11ty builds in 14 s.
#[test]
fn a_javascript_template_that_reads_every_posts_content_is_not_rendered_once_per_post() {
    if !has_node() {
        return;
    }
    let body = format!("module.exports = (data) => {ALL_POSTS};\n");
    let t = slow_posts_site(&[("src/stats.11ty.js", &body)]);
    let renders = traced_renders(t.path());
    assert_eq!(read(t.path(), "stats/index.html"), posts_joined());
    assert!(renders <= 3, "{renders} renders of one template");
}

/// A page that waits for all the others still gives its content to a page that reads it, and two
/// such pages don't wait for each other.
#[test]
fn pages_that_wait_for_every_post_can_be_read_by_others() {
    if !has_node() {
        return;
    }
    let body = |tag: &str, more: &str| {
        format!(
            "module.exports = {{ data: {{ tags: \"{tag}\" }}, render: (data) => {ALL_POSTS}{more} }};\n"
        )
    };
    let a = body("a", "");
    let b = body("b", " + \"|\" + data.collections.a[0].templateContent");
    let t = slow_posts_site(&[
        ("src/a.11ty.js", &a),
        ("src/b.11ty.js", &b),
        (
            "src/c.njk",
            "{% for p in collections.b %}{{ p.templateContent | safe }}{% endfor %}!",
        ),
    ]);
    let renders = traced_renders(t.path());
    let all = posts_joined();
    assert_eq!(read(t.path(), "a/index.html"), all);
    assert_eq!(read(t.path(), "b/index.html"), format!("{all}|{all}"));
    assert_eq!(read(t.path(), "c/index.html"), format!("{all}|{all}!"));
    assert!(renders <= 7, "{renders} renders of two templates");
}

/// What `BRRRTY_JS_TRACE` says of a build that must work.
fn traced(dir: &Path) -> String {
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(dir)
        .args(["build", "--input", "src"])
        .env_remove("BRRRTY_NODE")
        .env("BRRRTY_JS_TRACE", "1")
        .output()
        .expect("run brrrty");
    let out = text(&o);
    assert!(o.status.success(), "{out}");
    out
}

/// A site whose pages call `inContent`, and their layout `inLayout`.
fn two_phase_site(functions: &str) -> tempfile::TempDir {
    let config = format!(
        "const fs = require(\"fs\");\n{functions}\nmodule.exports = (c) => {{ c.addFilter(\"inContent\", inContent); c.addFilter(\"inLayout\", inLayout); }};\n"
    );
    site(&[
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        ("eleventy.config.js", &config),
        (
            "src/_includes/l.njk",
            "{{ page.url | inLayout }}|{{ content | safe }}",
        ),
        (
            "src/a.njk",
            "---\nlayout: l.njk\n---\n{{ \"a\" | inContent }}",
        ),
        (
            "src/b.njk",
            "---\nlayout: l.njk\n---\n{{ \"b\" | inContent }}",
        ),
        (
            "src/c.njk",
            "---\nlayout: l.njk\n---\n{{ \"c\" | inContent }}",
        ),
    ])
}

const EARLY: &str = "calls while the layouts render";

/// 11ty renders every page's content before the first layout, so the order check need not wait
/// for the layouts to run the contents' calls again: on a site of 6,800 posts, whose `.ejs`
/// pages take seconds, that wait was a third of the build.
#[test]
fn the_order_check_runs_the_contents_calls_while_the_layouts_render() {
    if !has_node() {
        return;
    }
    let t = two_phase_site(
        "const seen = new Map();\nconst inContent = (n) => { seen.set(n, 1); return `[${n}]`; };\nconst memo = {};\nconst inLayout = (u) => (memo[u] ??= u + \"!\");",
    );
    let out = traced(t.path());
    let early = out.lines().find(|l| l.ends_with(EARLY));
    assert_eq!(
        early,
        Some("note: the order check runs 3 calls while the layouts render"),
        "{out}"
    );
    assert_eq!(read(t.path(), "a/index.html"), "/a/!|[a]");
}

/// What a layout reads of what the contents' calls left is the same in every order 11ty can take.
#[test]
fn a_layout_may_read_what_every_content_left() {
    if !has_node() {
        return;
    }
    let t = two_phase_site(
        "const seen = new Set();\nconst inContent = (n) => { seen.add(n); return n; };\nconst inLayout = () => [...seen].sort().join(\"\");",
    );
    let out = traced(t.path());
    assert!(!out.contains("the build is made again"), "{out}");
    for page in ["a", "b", "c"] {
        assert_eq!(
            read(t.path(), &format!("{page}/index.html")),
            format!("abc|{page}")
        );
    }
}

/// Two contents' calls that depend on each other are still found, though their replay ran early.
#[test]
fn contents_that_depend_on_each_other_are_found_while_the_layouts_render() {
    if !has_node() {
        return;
    }
    let t = two_phase_site(
        "let first;\nconst inContent = (n) => (first ??= n);\nconst inLayout = (u) => u;",
    );
    let out = traced(t.path());
    assert!(out.contains("the build is made again"), "{out}");
    assert_eq!(read(t.path(), "c/index.html"), "/c/|a");
}

/// A file the layouts make wasn't there for the contents, and isn't for their replay, which may
/// run after it was made.
#[test]
fn a_file_the_layouts_make_is_not_there_for_the_contents_replay() {
    if !has_node() {
        return;
    }
    let t = two_phase_site(
        "const log = [];\nconst inContent = (n) => { log.push(n); const t = Date.now(); while (Date.now() < t + 100); return String(fs.existsSync(\"made.txt\")); };\nconst inLayout = (u) => { log.push(u); fs.writeFileSync(\"made.txt\", \"x\"); return u; };",
    );
    let out = traced(t.path());
    assert!(out.contains(EARLY), "{out}");
    assert!(!out.contains("the build is made again"), "{out}");
    assert_eq!(read(t.path(), "a/index.html"), "/a/|false");
}

/// A filter may wait by asking for the time in a loop. That is millions of
/// reads of the clock, which the replay check is handed back.
#[test]
fn a_filter_that_waits_on_the_clock_does_not_hang_the_replay_check() {
    if !has_node() {
        return;
    }
    let config = r#"const fs = require("fs");
const seen = [];
const shout = (u) => { seen.push(u); const t = Date.now(); while (Date.now() < t + 150); fs.writeFileSync("src/assets/t.txt", "made"); return u; };
module.exports = (c) => { c.addFilter("shout", shout); c.addPassthroughCopy("src/assets"); };
"#;
    let page = "---\nlayout: l.njk\n---\npage";
    let t = site(&[
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        ("eleventy.config.js", config),
        (
            "src/_includes/l.njk",
            "{{ page.url | shout }}|{{ waited }}|{{ content | safe }}",
        ),
        ("src/a.njk", page),
        ("src/b.njk", page),
        ("src/c.njk", page),
        ("src/assets/t.txt", "there"),
        // A data file waits too, as it loads and when it is called.
        (
            "src/_data/waited.js",
            "const wait = () => { const t = Date.now(); while (Date.now() < t + 100); };\nwait();\nmodule.exports = () => { wait(); return \"waited\"; };\n",
        ),
    ]);
    let log = t.path().join("build.log");
    let out = fs::File::create(&log).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .args(["build", "--input", "src"])
        .env_remove("BRRRTY_NODE")
        .env_remove("SOURCE_DATE_EPOCH")
        .stdout(out.try_clone().unwrap())
        .stderr(out)
        .spawn()
        .expect("run brrrty");
    let start = std::time::Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if start.elapsed().as_secs() > 60 {
            let _ = child.kill();
            let _ = child.wait();
            panic!("still building: {}", fs::read_to_string(&log).unwrap());
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    assert!(status.success(), "{}", fs::read_to_string(&log).unwrap());
    assert_eq!(read(t.path(), "a/index.html"), "/a/|waited|page");
}

/// A replay would write the contents' files again while the layouts read them: it waits.
#[test]
fn contents_that_write_files_are_not_run_again_while_the_layouts_render() {
    if !has_node() {
        return;
    }
    let t = two_phase_site(
        "const log = [];\nconst inContent = (n) => { log.push(n); fs.writeFileSync(`${n}.txt`, n); return n; };\nconst inLayout = (u) => { log.push(u); return fs.readFileSync(`${u.slice(1, -1)}.txt`, \"utf8\"); };",
    );
    let out = traced(t.path());
    assert!(
        out.contains("runs no calls while the layouts render: one wrote a file"),
        "{out}"
    );
    assert_eq!(read(t.path(), "b/index.html"), "b|b");
}

/// esbuild's own library starts its program once and sends it requests: one to bundle says whether
/// the program writes the files (`write`). `eleventy-plugin-pack11ty` asks for the text only, which
/// need not hold the replay back until the layouts are done.
#[cfg(unix)]
#[test]
fn esbuild_asked_for_the_text_only_does_not_hold_the_replay_back() {
    use std::os::unix::fs::PermissionsExt;
    if !has_node() {
        return;
    }
    const HELD: &str = "runs no calls while the layouts render: one wrote a file";
    const PROGRAM: &str = "node_modules/@esbuild/here/bin/esbuild";
    let build = |program: &str, args: &str, request: &str| {
        // esbuild's way of writing a request: its length, its number, and each value after its kind.
        let functions = r#"const { spawn } = require("child_process");
const encode = (value) => {
  const out = [];
  const u32 = (n) => { const b = Buffer.alloc(4); b.writeUInt32LE(n); out.push(b); };
  const text = (t) => { const b = Buffer.from(t); u32(b.length); out.push(b); };
  const visit = (v) => {
    if (v === null) out.push(Buffer.from([0]));
    else if (typeof v === "boolean") out.push(Buffer.from([1, +v]));
    else if (typeof v === "number") { out.push(Buffer.from([2])); u32(v); }
    else if (typeof v === "string") { out.push(Buffer.from([3])); text(v); }
    else if (Buffer.isBuffer(v)) { out.push(Buffer.from([4])); text(v); }
    else if (Array.isArray(v)) { out.push(Buffer.from([5])); u32(v.length); v.forEach(visit); }
    else { out.push(Buffer.from([6])); u32(Object.keys(v).length); for (const k in v) { text(k); visit(v[k]); } }
  };
  u32(0);
  visit(value);
  const all = Buffer.concat([Buffer.alloc(4), ...out]);
  all.writeUInt32LE(all.length - 4, 0);
  return all;
};
let child;
const inContent = async (n) => await new Promise((done) => {
  child ??= spawn(require("path").resolve("PROGRAM"), ARGS, { stdio: ["pipe", "pipe", "inherit"] });
  child.stdout.once("data", () => done(n));
  child.stdin.write(REQUEST);
});
const inLayout = (u) => u;"#
            .replace("PROGRAM", program)
            .replace("ARGS", args)
            .replace("REQUEST", request);
        let t = two_phase_site(&functions);
        // It answers anything, and ends with its input.
        let file = t.path().join(program);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(
            &file,
            "#!/usr/bin/env node\nprocess.stdin.on(\"data\", () => process.stdout.write(\"ok\"));\n",
        )
        .unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
        let out = traced(t.path());
        assert_eq!(read(t.path(), "b/index.html"), "/b/|b", "{request}");
        out
    };
    const SERVICE: &str = r#"["--service=0.25.12", "--ping"]"#;
    let request = |command: &str, more: &str| {
        format!(
            "encode({{ command: \"{command}\", key: 0, entries: [[\"\", \"write\"]], stdinContents: Buffer.from(\"write\"), none: null{more} }})"
        )
    };
    for harmless in [
        request("build", ", write: false, context: false"),
        request("transform", ""),
    ] {
        let out = build(PROGRAM, SERVICE, &harmless);
        assert!(out.contains(EARLY), "{harmless}: {out}");
        assert!(!out.contains(HELD), "{harmless}: {out}");
    }
    let quiet = request("build", ", write: false");
    for (program, args, request) in [
        // It writes the files.
        (PROGRAM, SERVICE, request("build", ", write: true")),
        // So may a second go at it, whatever was asked in between.
        (
            PROGRAM,
            SERVICE,
            format!(
                "(child.stdin.write({}), {})",
                request("build", ", write: true"),
                request("rebuild", "")
            ),
        ),
        // Requests Brrrty doesn't know.
        (PROGRAM, SERVICE, request("build", "")),
        (PROGRAM, SERVICE, request("paint", ", write: false")),
        (PROGRAM, SERVICE, "\"write\"".to_string()),
        (PROGRAM, SERVICE, format!("{quiet}.subarray(0, 60)")),
        (
            PROGRAM,
            SERVICE,
            format!("Buffer.concat([{quiet}, Buffer.from([1])])"),
        ),
        // Not the library's own way to start it, or another program.
        (PROGRAM, r#"["src/a.js", "--outfile=a.js"]"#, quiet.clone()),
        ("tools/esbuild", SERVICE, quiet.clone()),
    ] {
        let out = build(program, args, &request);
        assert!(out.contains(HELD), "{program} {args} {request}: {out}");
    }
}

/// Node gives `exec` and `execFile` promisified forms of their own, which resolve with `stdout`
/// and `stderr`. The worker wraps both functions, to notice programs that may write files.
#[cfg(unix)]
#[test]
fn promisified_programs_give_what_node_gives() {
    if !has_node() {
        return;
    }
    let t = two_phase_site(
        r#"const { exec, execFile } = require("child_process");
const { promisify } = require("util");
const path = require("path");
const inContent = async (n) => {
  const ran = await promisify(exec)("pwd", { cwd: "src" });
  const file = await promisify(execFile)("echo", ["hi-" + n]);
  return `${path.basename(ran.stdout.trim())},${ran.stderr.length},${file.stdout.trim()}`;
};
const inLayout = async () => {
  const failed = (e) => `failed ${e.code}`;
  const ran = await promisify(exec)("exit 3").then(() => "worked", failed);
  const file = await promisify(execFile)("sh", ["-c", "exit 4"], { timeout: 20000 }).then(() => "worked", failed);
  return `${ran},${file}`;
};"#,
    );
    traced(t.path());
    for page in ["a", "b", "c"] {
        assert_eq!(
            read(t.path(), &format!("{page}/index.html")),
            format!("failed 3,failed 4|src,0,hi-{page}")
        );
    }
}

/// `util.promisify` marks the form it returns as its own promisified form. A module Node preloads
/// may have called it before the worker wraps the functions.
#[cfg(unix)]
#[test]
fn a_preload_that_promisified_functions_first_does_not_stop_the_build() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("brrrty.config.rhai", "config.set_js_config(\"node\");\n"),
        (
            "eleventy.config.js",
            "module.exports = (c) => { c.addFilter(\"same\", (n) => n); };\n",
        ),
        ("src/a.njk", "{{ \"a\" | same }}"),
        (
            "preload.cjs",
            r#"const { promisify } = require("util");
const { exec, execFile } = require("child_process");
for (const f of [exec, execFile, require("fs").exists]) promisify(f);
"#,
        ),
    ]);
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .args(["build", "--input", "src"])
        .env_remove("BRRRTY_NODE")
        .env("NODE_OPTIONS", "--require ./preload.cjs")
        .output()
        .expect("run brrrty");
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(read(t.path(), "a/index.html"), "a");
}

/// A promisified program counts as one that may have written a file, and
/// `util.promisify(fs.exists)` resolves with the answer.
#[cfg(unix)]
#[test]
fn promisified_functions_are_noticed_like_the_others() {
    if !has_node() {
        return;
    }
    let t = two_phase_site(
        r#"const { execFile } = require("child_process");
const { promisify } = require("util");
const inContent = async (n) => {
  const { stdout } = await promisify(execFile)("echo", [n]);
  return `${stdout.trim()},${await promisify(fs.exists)("src/a.njk")},${await promisify(fs.exists)("nope")}`;
};
const inLayout = (u) => u;"#,
    );
    let out = traced(t.path());
    assert!(
        out.contains("runs no calls while the layouts render: one wrote a file"),
        "{out}"
    );
    assert_eq!(read(t.path(), "b/index.html"), "/b/|b,true,false");
}
