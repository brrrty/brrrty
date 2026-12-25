//! A page with no date reads its file's times: 11ty 3 does that asynchronously, so the page
//! is added to the template map after every dated one; 4.x reads them synchronously, so it
//! keeps its place. Both orders are what real 11ty 3.1.8 and 4.0.0-alpha.12 build.

use std::fs;
use std::process::Command;

fn tag_pages(version: &str) -> Vec<String> {
    let t = tempfile::tempdir().unwrap();
    let pkg = format!(r#"{{"name":"@11ty/eleventy","version":"{version}"}}"#);
    let files = [
        ("node_modules/@11ty/eleventy/package.json", pkg.as_str()),
        (
            "src/members/members.json",
            r#"{"permalink":false,"tags":["members"]}"#,
        ),
        ("src/members/a.md", "---\nname: a\n---\n"),
        ("src/posts/posts.json", r#"{"layout":"post"}"#),
        ("src/_includes/post.njk", "<x>{{ content | safe }}</x>\n"),
        (
            "src/posts/p1.md",
            "---\ndate: 2020-01-01\ntags: [webring]\n---\none\n",
        ),
        (
            "src/posts/p2.md",
            "---\ndate: 2020-01-02\ntags: [resources]\n---\ntwo\n",
        ),
        (
            "src/pages/tags.njk",
            "---\npagination:\n  data: collections\n  size: 1\n  alias: tag\n  filter: [all]\n  addAllPagesToCollections: true\npermalink: /tags/{{ tag }}/\n---\n{{ tag }}\n",
        ),
        (
            "src/pages/sitemap.xml.njk",
            "---\npermalink: /sitemap.xml\neleventyExcludeFromCollections: true\n---\n{% for p in collections.all %}{{ p.url }}\n{% endfor %}\n",
        ),
    ];
    for (rel, body) in files {
        let p = t.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .args(["build", "--input", "src"])
        .env_remove("BRRRTY_NODE")
        .output()
        .expect("run brrrty");
    assert!(
        o.status.success(),
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    fs::read_to_string(t.path().join("_site/sitemap.xml"))
        .unwrap()
        .lines()
        .filter_map(|l| l.strip_prefix("/tags/"))
        .map(|l| l.trim_end_matches('/').to_string())
        .collect()
}

#[test]
fn eleventy_3_adds_an_undated_page_last() {
    assert_eq!(tag_pages("3.1.8"), ["webring", "resources", "members"]);
}

#[test]
fn eleventy_4_keeps_an_undated_pages_place() {
    assert_eq!(
        tag_pages("4.0.0-alpha.12"),
        ["members", "webring", "resources"]
    );
}
