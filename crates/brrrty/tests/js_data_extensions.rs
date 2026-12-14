//! `addDataExtension` in the JS config: a data file with the extension is parsed by the
//! config's function, in Node, and its result is global data.

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

fn has_node() -> bool {
    let ok = Command::new("node").arg("--version").output().is_ok();
    if !ok {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node");
        eprintln!("skipped: no node on PATH");
    }
    ok
}

fn site(files: &[(&str, &str)]) -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    let rhai = "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n";
    let mut all = vec![("brrrty.config.rhai", rhai)];
    all.extend_from_slice(files);
    for (rel, body) in all {
        let p = t.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }
    t
}

fn build(dir: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(dir)
        .args(["build", "--input", "src"])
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

const PAGE: &str = "<p>{{ site.name }}</p>\n";

#[test]
fn a_parser_for_yaml_reads_a_yaml_data_file() {
    if !has_node() {
        return;
    }
    let t = site(&[
        (
            "eleventy.config.js",
            r#"module.exports = function (eleventyConfig) {
  eleventyConfig.addDataExtension("yaml", (contents, filePath) => ({ name: contents.trim().split(": ")[1] + "@" + require("node:path").basename(filePath) }));
};
"#,
        ),
        ("src/_data/site.yaml", "name: Hi\n"),
        ("src/index.njk", PAGE),
    ]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "<p>Hi@site.yaml</p>\n"
    );
}

#[test]
fn several_extensions_in_one_call_and_an_async_parser() {
    if !has_node() {
        return;
    }
    let t = site(&[
        (
            "eleventy.config.js",
            r#"module.exports = function (eleventyConfig) {
  eleventyConfig.addDataExtension("ini, cfg", { parser: async (contents) => ({ name: contents.trim().toUpperCase() }) });
};
"#,
        ),
        ("src/_data/site.cfg", "abc\n"),
        ("src/index.njk", PAGE),
    ]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "<p>ABC</p>\n"
    );
}

#[test]
fn read_false_gives_the_parser_the_path_not_the_contents() {
    if !has_node() {
        return;
    }
    let t = site(&[
        (
            "eleventy.config.js",
            r#"module.exports = function (eleventyConfig) {
  eleventyConfig.addDataExtension("png", { read: false, parser: async (filePath) => ({ name: require("node:path").basename(filePath) }) });
};
"#,
        ),
        ("src/_data/site.png", "not really a png"),
        ("src/index.njk", PAGE),
    ]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/index.html")).unwrap(),
        "<p>site.png</p>\n"
    );
}

#[test]
fn a_file_of_an_extension_nobody_added_is_not_data() {
    if !has_node() {
        return;
    }
    let t = site(&[
        (
            "eleventy.config.js",
            "module.exports = function (c) { c.addDataExtension('yaml', () => ({})); };\n",
        ),
        ("src/_data/site.toml", "name = 'x'\n"),
        ("src/index.njk", PAGE),
    ]);
    let o = build(t.path());
    // `.toml` is not in 11ty's data glob at all: the file is not read, the build goes on.
    assert!(o.status.success(), "{}", text(&o));
}

#[test]
fn a_parser_that_throws_is_a_problem_naming_the_file() {
    if !has_node() {
        return;
    }
    let t = site(&[
        (
            "eleventy.config.js",
            "module.exports = function (c) { c.addDataExtension('yaml', () => { throw new Error('bad yaml here'); }); };\n",
        ),
        ("src/_data/site.yaml", "x"),
        ("src/index.njk", PAGE),
    ]);
    let o = build(t.path());
    assert!(!o.status.success(), "{}", text(&o));
    let all = text(&o);
    assert!(
        all.contains("bad yaml here") && all.contains("site.yaml"),
        "{all}"
    );
}

#[test]
fn directory_and_template_data_files_of_the_extension_are_read() {
    if !has_node() {
        return;
    }
    let t = site(&[
        (
            "eleventy.config.js",
            "module.exports = function (c) { c.addDataExtension('yaml', s => ({ note: s.split(':')[1].trim() })); };\n",
        ),
        ("src/post/post.11tydata.yaml", "x: dir"),
        ("src/post/index.11tydata.yaml", "x: tmpl"),
        ("src/post/index.njk", "note={{ note }}\n"),
        ("src/post/other.njk", "note={{ note }}\n"),
    ]);
    let o = build(t.path());
    let all = text(&o);
    assert!(o.status.success(), "{all}");
    // `index.11tydata.yaml` is the template's own file and wins over the directory's.
    assert_eq!(
        fs::read_to_string(t.path().join("_site/post/index.html")).unwrap(),
        "note=tmpl\n"
    );
    assert_eq!(
        fs::read_to_string(t.path().join("_site/post/other/index.html")).unwrap(),
        "note=dir\n"
    );
}

/// 11ty's `_addBaseToPaths`: `index.11tydata.yaml` beats `index.json`, and with two added
/// formats `a.11tydata.toml` beats `a.yaml`.
#[test]
fn added_formats_take_11tys_priority_over_json_and_each_other() {
    if !has_node() {
        return;
    }
    let t = site(&[
        (
            "eleventy.config.js",
            "module.exports = function (c) { c.addDataExtension('yaml', s => ({ note: s.split(':')[1].trim() })); c.addDataExtension('toml', s => ({ note: s.split(':')[1].trim() })); };\n",
        ),
        ("src/post/index.11tydata.yaml", "note: yaml"),
        ("src/post/index.json", "{\"note\":\"json\"}"),
        ("src/post/index.njk", "note={{ note }}\n"),
        ("src/two/a.yaml", "note: yaml"),
        ("src/two/a.11tydata.toml", "note: toml"),
        ("src/two/a.njk", "note={{ note }}\n"),
    ]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/post/index.html")).unwrap(),
        "note=yaml\n"
    );
    assert_eq!(
        fs::read_to_string(t.path().join("_site/two/a/index.html")).unwrap(),
        "note=toml\n"
    );
}

#[test]
fn a_directory_data_file_of_the_extension_that_throws_names_the_file() {
    if !has_node() {
        return;
    }
    let t = site(&[
        (
            "eleventy.config.js",
            "module.exports = function (c) { c.addDataExtension('yaml', () => { throw new Error('boom'); }); };\n",
        ),
        ("src/posts/posts.11tydata.yaml", "x"),
        ("src/posts/a.njk", PAGE),
    ]);
    let o = build(t.path());
    let all = text(&o);
    assert!(!o.status.success(), "{all}");
    assert!(
        all.contains("posts.11tydata.yaml") && all.contains("boom"),
        "{all}"
    );
}

#[test]
fn the_same_key_in_two_formats_is_refused_until_the_priority_is_checked() {
    if !has_node() {
        return;
    }
    let t = site(&[
        (
            "eleventy.config.js",
            "module.exports = function (c) { c.addDataExtension('yaml', () => ({ name: 'y' })); };\n",
        ),
        ("src/_data/site.yaml", "x"),
        ("src/_data/site.json", "{\"name\": \"j\"}"),
        ("src/index.njk", PAGE),
    ]);
    let o = build(t.path());
    let all = text(&o);
    assert!(!o.status.success(), "{all}");
    assert!(
        all.contains("site.yaml") && all.contains("site.json"),
        "{all}"
    );
}

fn page_of(t: &tempfile::TempDir) -> String {
    fs::read_to_string(t.path().join("_site/index.html")).unwrap()
}

#[test]
fn the_parser_gets_trimmed_text_and_an_empty_file_is_an_empty_object() {
    if !has_node() {
        return;
    }
    let t = site(&[
        (
            "eleventy.config.js",
            "module.exports = function (c) { c.addDataExtension('txt', (s) => ({ body: JSON.stringify(s) })); };\n",
        ),
        ("src/_data/note.txt", "\n  hello\n\n"),
        ("src/_data/empty.txt", "\n \n"),
        (
            "src/index.njk",
            "<p>{{ note.body }}|{{ empty | dump | safe }}</p>\n",
        ),
    ]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(page_of(&t), "<p>&quot;hello&quot;|{}</p>\n");
}

#[test]
fn read_is_true_only_when_absent_or_true() {
    if !has_node() {
        return;
    }
    let t = site(&[
        (
            "eleventy.config.js",
            "module.exports = function (c) { c.addDataExtension('txt', { read: undefined, parser: (a, b) => ({ same: a === b }) }); };\n",
        ),
        ("src/_data/x.txt", "hi"),
        ("src/index.njk", "<p>{{ x.same }}</p>\n"),
    ]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(page_of(&t), "<p>true</p>\n");
}

#[test]
fn an_added_format_loads_before_json_so_json_files_in_its_folder_are_kept() {
    if !has_node() {
        return;
    }
    let t = site(&[
        (
            "eleventy.config.js",
            "module.exports = function (c) { c.addDataExtension('yaml', () => ({ a: 'yaml' })); };\n",
        ),
        ("src/_data/site.yaml", "x"),
        ("src/_data/site/b.json", "{\"v\": 1}"),
        ("src/index.njk", "<p>{{ site.a }}{{ site.b.v }}</p>\n"),
    ]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(page_of(&t), "<p>yaml1</p>\n");
}

#[test]
fn extension_names_keep_their_case() {
    if !has_node() {
        return;
    }
    let t = site(&[
        (
            "eleventy.config.js",
            "module.exports = function (c) { c.addDataExtension('YAML', () => ({ name: 'up' })); };\n",
        ),
        ("src/_data/site.YAML", "x"),
        ("src/index.njk", PAGE),
    ]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(page_of(&t), "<p>up</p>\n");
}

#[test]
fn the_format_added_last_loads_first() {
    if !has_node() {
        return;
    }
    // 11ty's priorities are the added formats in reverse order of adding, then the built-ins:
    // yaml (added last) loads before toml. So `site/x.toml` is set inside `site.yaml`'s object,
    // and `other.toml` replaces the object `other/y.yaml` was set in.
    let t = site(&[
        (
            "eleventy.config.js",
            "module.exports = function (c) { c.addDataExtension('toml', (s) => ({ from: 'toml:' + s })); c.addDataExtension('yaml', (s) => ({ from: 'yaml:' + s })); };\n",
        ),
        ("src/_data/site.yaml", "a"),
        ("src/_data/site/x.toml", "b"),
        ("src/_data/other.toml", "c"),
        ("src/_data/other/y.yaml", "d"),
        (
            "src/index.njk",
            "<p>{{ site | dump | safe }}|{{ other | dump | safe }}</p>\n",
        ),
    ]);
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        page_of(&t),
        "<p>{\"from\":\"yaml:a\",\"x\":{\"from\":\"toml:b\"}}|{\"from\":\"toml:c\"}</p>\n"
    );
}
