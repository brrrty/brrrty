//! 11ty's order of the names in `collections` changes from build to build when two JavaScript data
//! files cover different templates. A page that comes out the same in any order builds; one that
//! shows the order is refused.

use std::fs;
use std::process::{Command, Output, Stdio};
use std::time::Duration;

fn has_node() -> bool {
    let ok = Command::new("node").arg("--version").output().is_ok();
    if !ok {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node");
        eprintln!("skipped: no node on PATH");
    }
    ok
}

const CONFIG: &str = r#"function eleventyRenderPlugin(c) {
  let opts = { tagName: "renderTemplate", tagNameFile: "renderFile" };
  async function _renderStringShortcodeFn() {}
  c.addNunjucksTag(opts.tagName, () => ({}));
}
eleventyRenderPlugin.eleventyPackage = "@11ty/eleventy/render-plugin";
module.exports = function (config) {
  config.addPlugin(eleventyRenderPlugin);
  config.addFilter("getKeys", (o) => Object.keys(o));
  config.addFilter("urls", (list) => list.map((p) => p.url).join(" "));
  config.addFilter("sortedUrls", (list) => list.map((p) => p.url).sort().join(" "));
  config.addFilter("allUrls", (c) => c.all.map((p) => p.url).join(" "));
  config.addFilter("numberAt", (list, url) => list.find((p) => p.url === url).data.pagination.pageNumber);
  config.addFilter("sorted", (list) => [...list].sort());
  config.addFilter("middle", (list) => list[Math.floor(list.length / 2)]);
  config.addFilter("allUrlsIn", (o) => (o.x || o[0]).all.map((p) => p.url).join(" "));
  config.addFilter("urlsIn", (o) => o.x.map((p) => p.url).join(" "));
  config.addShortcode("kw", (o) => o.x.all.map((p) => p.url).join(" "));
  config.addShortcode("fromCtx", function () {
    return this.ctx.collections.all.map((p) => p.url).join(" ");
  });
  config.addShortcode("builtAt", () => new Date().toISOString());
  const seen = new Set();
  config.addFilter("once", (list, key) => (seen.has(key) ? "again" : (seen.add(key), "first")));
  return { dir: { input: "src" } };
};
"#;

/// A site whose order isn't known (posts/ and notes/), with `files` added.
fn site(files: &[(&str, &str)]) -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    let base = [
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        ("eleventy.config.js", CONFIG),
        (
            "src/posts/posts.11tydata.js",
            "module.exports = { tags: ['post'] };",
        ),
        (
            "src/notes/notes.11tydata.js",
            "module.exports = { tags: ['note'] };",
        ),
        (
            "src/posts/a.md",
            "---\ndate: 2024-01-01\ntags: [red]\n---\na",
        ),
        (
            "src/posts/b.md",
            "---\ndate: 2024-01-02\ntags: [blue]\n---\nb",
        ),
        (
            "src/notes/n.md",
            "---\ndate: 2024-01-03\ntags: [green]\n---\nn",
        ),
    ];
    for (rel, body) in base.iter().chain(files) {
        let p = t.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }
    t
}

fn build(t: &tempfile::TempDir) -> (Output, String) {
    build_with(t, "build", &[])
}

/// `brrrty <command>`, stopped if it takes minutes: a filter that waits on the clock must not hang it.
fn build_with(t: &tempfile::TempDir, command: &str, env: &[(&str, &str)]) -> (Output, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .arg(command)
        .env_remove("BRRRTY_NODE")
        .envs(env.iter().copied())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("run brrrty");
    let pid = child.id();
    let (done, finished) = std::sync::mpsc::channel::<()>();
    let watchdog = std::thread::spawn(move || {
        if finished.recv_timeout(Duration::from_secs(120)).is_err() {
            let _ = Command::new("kill").arg(pid.to_string()).status();
        }
    });
    drop(child.stdin.take());
    let o = child.wait_with_output().expect("run brrrty");
    let _ = done.send(());
    let _ = watchdog.join();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    (o, text)
}

fn written(t: &tempfile::TempDir, rel: &str) -> Option<String> {
    fs::read_to_string(t.path().join("_site").join(rel)).ok()
}

/// Front matter of a template with one page per name, `more` added to its keys.
fn tag_pages(more: &str, body: &str) -> String {
    format!(
        "---\npagination:\n  data: collections\n  size: 1\n  alias: tag\n  filter: [all]\npermalink: /tags/{{{{ tag }}}}/\n{more}---\n{body}"
    )
}

const EXCLUDED: &str = "eleventyExcludeFromCollections: true\n";

#[test]
fn a_page_that_sorts_the_names_builds() {
    if !has_node() {
        return;
    }
    let t = site(&[
        (
            "src/js.njk",
            "{{ collections | getKeys | sorted | join(' ') }}",
        ),
        (
            "src/_includes/nav.njk",
            "{{ collections | getKeys | sorted | join(' ') }}|{{ content | safe }}",
        ),
        ("src/wrapped.njk", "---\nlayout: nav.njk\n---\nx"),
        ("src/count.njk", "{{ collections | getKeys | length }}"),
    ]);
    let (o, out) = build(&t);
    assert!(o.status.success(), "{out}");
    let names = "all blue green note post red";
    assert_eq!(written(&t, "js/index.html").as_deref(), Some(names));
    assert_eq!(
        written(&t, "wrapped/index.html"),
        Some(format!("{names}|x"))
    );
    assert_eq!(written(&t, "count/index.html").as_deref(), Some("6"));
}

#[test]
fn a_page_that_prints_the_build_time_builds() {
    if !has_node() {
        return;
    }
    // Milliseconds: two renders of a page never print the same time on a running clock.
    let t = site(&[
        (
            "src/_includes/built.njk",
            "{{ content | safe }}<!-- {% builtAt %} -->",
        ),
        (
            "src/list.njk",
            "---\nlayout: built.njk\n---\n{{ collections | getKeys | sorted | length }} {% builtAt %}",
        ),
        (
            "src/tag-pages.njk",
            &tag_pages(&format!("{EXCLUDED}layout: built.njk\n"), "{{ tag }}"),
        ),
    ]);
    let (o, out) = build(&t);
    assert!(o.status.success(), "{out}");
    for page in ["list", "tags/post"] {
        let html = written(&t, &format!("{page}/index.html")).unwrap();
        assert!(html.contains("<!-- 20"), "{html}");
    }
}

#[test]
fn a_page_that_shows_the_order_is_refused_and_the_rest_builds() {
    if !has_node() {
        return;
    }
    let t = site(&[
        ("src/js.njk", "{{ collections | getKeys | join(' ') }}"),
        (
            "src/loop.njk",
            "{% for k, v in collections %}{{ k }} {% endfor %}",
        ),
        // The one in the middle is the same in an order and its reverse.
        (
            "src/middle.njk",
            "---\ntags: [odd]\n---\n{{ collections | getKeys | middle }}",
        ),
        (
            "src/sorted.njk",
            "{{ collections | getKeys | sorted | length }}",
        ),
    ]);
    let (o, out) = build(&t);
    assert_eq!(o.status.code(), Some(1), "{out}");
    for page in ["js", "loop", "middle"] {
        assert_eq!(written(&t, &format!("{page}/index.html")), None, "{page}");
        assert!(out.contains(&format!("src/{page}.njk")), "{out}");
    }
    assert!(out.contains("whose order 11ty decides"), "{out}");
    assert_eq!(written(&t, "sorted/index.html").as_deref(), Some("7"));
}

#[test]
fn a_filter_that_keeps_state_never_passes_for_the_same_in_any_order() {
    if !has_node() {
        return;
    }
    // Every render after the first says "again", so the tries agree with each other, not with 11ty.
    let t = site(&[(
        "src/state.njk",
        "{{ [] | once('k') }}{{ collections | getKeys | sorted | length }}",
    )]);
    let (_, out) = build(&t);
    let page = written(&t, "state/index.html");
    assert!(
        page.is_none() || page.as_deref() == Some("first6"),
        "{page:?} {out}"
    );
}

#[test]
fn one_page_per_name_builds_when_no_page_shows_its_neighbours() {
    if !has_node() {
        return;
    }
    let body = "{{ tag }}: {% for p in collections[tag] %}{{ p.url }} {% endfor %}of {{ pagination.pages.length }}";
    let t = site(&[("src/tag-pages.njk", &tag_pages(EXCLUDED, body))]);
    let (o, out) = build(&t);
    assert!(o.status.success(), "{out}");
    assert_eq!(
        written(&t, "tags/post/index.html").as_deref(),
        Some("post: /posts/a/ /posts/b/ of 5")
    );
    assert_eq!(
        written(&t, "tags/green/index.html").as_deref(),
        Some("green: /notes/n/ of 5")
    );
}

#[test]
fn one_page_per_name_is_refused_when_a_page_shows_its_place() {
    if !has_node() {
        return;
    }
    for body in [
        "{{ pagination.pageNumber }}",
        "{{ pagination.href.next }}",
        "{% for h in pagination.hrefs %}{{ h }}{% endfor %}",
    ] {
        let t = site(&[
            ("src/tag-pages.njk", &tag_pages(EXCLUDED, body)),
            ("src/fine.njk", "{{ collections.post.length }}"),
        ]);
        let (o, out) = build(&t);
        assert_eq!(o.status.code(), Some(1), "{body}: {out}");
        assert_eq!(written(&t, "tags/post/index.html"), None, "{body}: {out}");
        assert!(out.contains("whose order 11ty decides"), "{body}: {out}");
        assert_eq!(
            written(&t, "fine/index.html").as_deref(),
            Some("2"),
            "{out}"
        );
    }
    // In a layout, in computed data, and in the path.
    let layout = site(&[
        (
            "src/_includes/l.njk",
            "{{ pagination.pageNumber }}{{ content | safe }}",
        ),
        (
            "src/tag-pages.njk",
            &tag_pages(&format!("{EXCLUDED}layout: l.njk\n"), "x"),
        ),
    ]);
    let computed = site(&[(
        "src/tag-pages.njk",
        &tag_pages(
            &format!("{EXCLUDED}eleventyComputed:\n  title: \"{{{{ pagination.pageNumber }}}}\"\n"),
            "{{ title }}",
        ),
    )]);
    let path = site(&[(
        "src/tag-pages.njk",
        &tag_pages(EXCLUDED, "x")
            .replace("/tags/{{ tag }}/", "/tags/post{{ pagination.pageNumber }}/"),
    )]);
    for t in [&layout, &computed, &path] {
        let (o, out) = build(t);
        assert_eq!(o.status.code(), Some(1), "{out}");
        assert!(out.contains("whose order 11ty decides"), "{out}");
        assert!(!t.path().join("_site/tags").exists(), "{out}");
    }
}

#[test]
fn a_link_to_the_template_of_the_name_pages_is_refused() {
    if !has_node() {
        return;
    }
    // `inputPathToUrl` gives a template's first page, and which that is follows the order.
    let t = site(&[
        ("src/tag-pages.njk", &tag_pages(EXCLUDED, "{{ tag }}")),
        ("src/link.njk", "{{ '/tag-pages.njk' | inputPathToUrl }}"),
    ]);
    let (o, out) = build(&t);
    assert_eq!(o.status.code(), Some(1), "{out}");
    assert_eq!(written(&t, "link/index.html"), None, "{out}");
    assert_eq!(written(&t, "tags/post/index.html").as_deref(), Some("post"));
}

#[test]
fn a_javascript_template_with_one_page_per_name_builds_unless_it_reads_its_first_page() {
    if !has_node() {
        return;
    }
    let template = |read: &str| {
        format!(
            "module.exports = class {{\n  data() {{\n    return {{ pagination: {{ data: 'collections', size: 1, alias: 'tag', filter: ['all'] }}, eleventyExcludeFromCollections: true, permalink: (d) => `/tags/${{d.tag}}/` }};\n  }}\n  render(data) {{ return data.tag + {read}; }}\n}};\n"
        )
    };
    let t = site(&[(
        "src/tag-pages.11ty.js",
        &template("data.collections[data.tag].length"),
    )]);
    let (o, out) = build(&t);
    assert!(o.status.success(), "{out}");
    assert_eq!(
        written(&t, "tags/post/index.html").as_deref(),
        Some("post2")
    );
    // 11ty keeps the first page's `page` as `this.page` for every page.
    let t = site(&[("src/tag-pages.11ty.js", &template("this.page.url"))]);
    let (o, out) = build(&t);
    assert_eq!(o.status.code(), Some(1), "{out}");
    assert_eq!(written(&t, "tags/post/index.html"), None, "{out}");
}

/// Front matter of a template whose `pagination` has the lines `paging`.
fn paged(paging: &str, permalink: &str, body: &str) -> String {
    format!(
        "---js\n{{\n  pagination: {{ data: 'collections', size: 1, alias: 'tag', {paging} }},\n  permalink: '{permalink}',\n  eleventyExcludeFromCollections: true\n}}\n---\n{body}"
    )
}

#[test]
fn names_that_before_or_resolve_changes_are_refused_when_a_page_shows_the_order() {
    if !has_node() {
        return;
    }
    let upper = "before: (n) => n.filter((x) => x != 'all').map((x) => x.toUpperCase())";
    let objects = "before: (n) => n.filter((x) => x != 'all').map((x) => ({ name: x }))";
    let slice = "before: (n) => n.filter((x) => x != 'all').slice(0, 2)";
    let counts = "before: (n, d) => Object.keys(d.collections).map((k) => ({ name: k, c: d.collections[k].length }))";
    let by_name = "/tags/{{ tag.name }}/";
    let by_number = "/tags/{{ pagination.pageNumber }}/";
    let t = site(&[
        (
            "src/upper.njk",
            &paged(
                upper,
                "/tags/{{ tag }}/",
                "{{ tag }} {{ pagination.pageNumber }} next={{ pagination.href.next }}",
            )
            .replace("/tags/", "/upper/"),
        ),
        (
            "src/objects.njk",
            &paged(
                objects,
                by_name,
                "{{ tag.name }} {{ pagination.pageNumber }}",
            )
            .replace("/tags/", "/objects/"),
        ),
        (
            "src/numbered.njk",
            &paged(objects, by_number, "{{ tag.name }}").replace("/tags/", "/numbered/"),
        ),
        (
            "src/slice.njk",
            &paged(slice, "/tags/{{ tag }}/", "{{ tag }}").replace("/tags/", "/slice/"),
        ),
        (
            "src/values.njk",
            &paged(
                "resolve: 'values'",
                by_number,
                "{{ tag.length }} {{ tag[0].url }}",
            )
            .replace("/tags/", "/values/"),
        ),
        (
            "src/counts.njk",
            &paged(counts, by_name, "{{ tag.c }} {{ pagination.pageNumber }}")
                .replace("/tags/", "/counts/"),
        ),
    ]);
    let (o, out) = build(&t);
    assert_eq!(o.status.code(), Some(1), "{out}");
    for page in ["upper", "objects", "numbered", "slice", "values", "counts"] {
        assert!(!t.path().join("_site").join(page).exists(), "{page}: {out}");
        assert!(out.contains(&format!("src/{page}.njk")), "{page}: {out}");
    }
    assert!(out.contains("whose order 11ty decides"), "{out}");
}

#[test]
fn names_that_before_maps_build_when_no_page_shows_the_order() {
    if !has_node() {
        return;
    }
    let t = site(&[
        (
            "src/objects.njk",
            &paged(
                "before: (n) => n.filter((x) => x != 'all').map((x) => ({ name: x }))",
                "/objects/{{ tag.name }}/",
                "{{ tag.name }}",
            ),
        ),
        // Sorted first, so each page's number is the same in any order.
        (
            "src/sorted.njk",
            &paged(
                "before: (n) => n.filter((x) => x != 'all').sort().map((x) => ({ name: x }))",
                "/sorted/{{ tag.name }}/",
                "{{ tag.name }} {{ pagination.pageNumber }}",
            ),
        ),
    ]);
    let (o, out) = build(&t);
    assert!(o.status.success(), "{out}");
    for (n, name) in ["blue", "green", "note", "post", "red"].iter().enumerate() {
        assert_eq!(
            written(&t, &format!("objects/{name}/index.html")).as_deref(),
            Some(*name)
        );
        assert_eq!(
            written(&t, &format!("sorted/{name}/index.html")),
            Some(format!("{name} {n}"))
        );
    }
}

/// The two ways a template with one page per name stays in the collections.
const KEPT: [&str; 2] = ["", "addAllPagesToCollections: true, "];

fn kept(add_all: &str, more: &str, body: &str) -> String {
    format!(
        "---\npagination: {{ data: collections, size: 1, alias: tag, filter: [all], {add_all}}}\npermalink: /tags/{{{{ tag }}}}/\n{more}---\n{body}"
    )
}

#[test]
fn name_pages_in_the_collections_build_where_the_order_does_not_show() {
    if !has_node() {
        return;
    }
    for add_all in KEPT {
        // With only the first page in the list, which one that is shows in a sorted one too.
        let sorted = if add_all.is_empty() {
            "{{ collections.all | length }}"
        } else {
            "{{ collections.all | sortedUrls }}"
        };
        let t = site(&[
            (
                "src/tag-pages.njk",
                &kept(add_all, "layout: nav.njk\n", "{{ tag }}"),
            ),
            (
                "src/_includes/nav.njk",
                "{{ collections.all | length }}|{{ content | safe }}",
            ),
            ("src/posts-only.njk", "{{ collections.post | urls }}"),
            ("src/inside.njk", "{{ {x: collections.post} | urlsIn }}"),
            (
                "src/nested.njk",
                "{% renderTemplate 'njk', collections %}{% for p in post %}{{ p.url }} {% endfor %}{% endrenderTemplate %}",
            ),
            ("src/sorted.njk", sorted),
        ]);
        let (o, out) = build(&t);
        assert!(o.status.success(), "{add_all}{out}");
        assert_eq!(
            written(&t, "posts-only/index.html").as_deref(),
            Some("/posts/a/ /posts/b/")
        );
        assert_eq!(
            written(&t, "inside/index.html").as_deref(),
            Some("/posts/a/ /posts/b/")
        );
        assert_eq!(
            written(&t, "nested/index.html").as_deref(),
            Some("/posts/a/ /posts/b/ ")
        );
        let tags = written(&t, "tags/post/index.html").unwrap();
        assert!(tags.ends_with("|post"), "{tags}");
        let sorted = written(&t, "sorted/index.html").unwrap();
        if !add_all.is_empty() {
            let listed = sorted.split(' ').filter(|u| u.starts_with("/tags/"));
            assert_eq!(listed.count(), 5, "{sorted}");
        }
    }
}

#[test]
fn a_page_that_shows_the_order_of_the_name_pages_in_a_collection_is_refused() {
    if !has_node() {
        return;
    }
    let bodies = [
        "{{ collections.all | urls }}",
        "{% for p in collections.all %}{{ p.url }} {% endfor %}",
        "{{ collections | allUrls }}",
        "{% fromCtx %}",
        // Handed to a function inside another value.
        "{% kw x=collections %}",
        "{{ {x: collections} | allUrlsIn }}",
        "{{ [collections] | allUrlsIn }}",
        "{% set c = collections %}{{ {x: c} | allUrlsIn }}",
        // The first call sends the object, the second refers to it.
        "{{ {x: collections} | allUrlsIn | length }}{{ {x: collections} | allUrlsIn }}",
        // The data of a nested template, which gets a copy.
        "{% renderTemplate 'njk', collections %}{% for p in all %}{{ p.url }} {% endfor %}{% endrenderTemplate %}",
        "{% renderTemplate 'liquid', collections %}{% for p in all %}{{ p.url }} {% endfor %}{% endrenderTemplate %}",
        "{% renderTemplate 'njk', {c: collections} %}{% for p in c.all %}{{ p.url }} {% endfor %}{% endrenderTemplate %}",
        "{% renderFile './src/_includes/all.njk', collections %}",
        "{{ '{% for p in all %}{{ p.url }} {% endfor %}' | renderContent('njk', collections) }}",
    ];
    let shows: Vec<(String, &str)> = bodies
        .iter()
        .enumerate()
        .map(|(n, body)| (format!("src/shows{n}.njk"), *body))
        .collect();
    for add_all in KEPT {
        let pages = kept(add_all, "", "{{ tag }}");
        let mut files = vec![
            (
                "src/_includes/all.njk",
                "{% for p in all %}{{ p.url }} {% endfor %}",
            ),
            ("src/tag-pages.njk", pages.as_str()),
            ("src/fine.njk", "{{ collections.post.length }}"),
        ];
        files.extend(shows.iter().map(|(path, body)| (path.as_str(), *body)));
        let t = site(&files);
        let (o, out) = build(&t);
        assert_eq!(o.status.code(), Some(1), "{add_all}{out}");
        for (n, (path, body)) in shows.iter().enumerate() {
            let page = written(&t, &format!("shows{n}/index.html"));
            assert_eq!(page, None, "{add_all}{body}");
            assert!(out.contains(path.as_str()), "{add_all}{body}: {out}");
        }
        assert_eq!(
            written(&t, "fine/index.html").as_deref(),
            Some("2"),
            "{out}"
        );
        assert_eq!(
            written(&t, "tags/post/index.html").as_deref(),
            Some("post"),
            "{out}"
        );
    }
}

#[test]
fn what_takes_the_order_of_the_name_pages_before_the_pages_render_is_refused() {
    if !has_node() {
        return;
    }
    let add_all = KEPT[1];
    for (name, body) in [
        // The page's number in the list an item of it kept.
        ("number", "{{ collections.all | numberAt('/tags/post/') }}"),
        (
            "paged",
            "---\npagination: { data: collections.all, size: 1, alias: p }\npermalink: /paged/{{ pagination.pageNumber }}/\neleventyExcludeFromCollections: true\n---\n{{ p.url }}",
        ),
        (
            "computed",
            "---\neleventyComputed:\n  first: \"{{ collections.all | urls }}\"\n---\n{{ first }}",
        ),
        (
            "function",
            "---js\n{ eleventyComputed: { first: (data) => (data.collections.all || []).map((p) => p.url).join(' ') } }\n---\n{{ first }}",
        ),
    ] {
        let t = site(&[
            ("src/tag-pages.njk", &kept(add_all, "", "{{ tag }}")),
            (&format!("src/{name}.njk"), body),
        ]);
        let (o, out) = build(&t);
        assert_eq!(o.status.code(), Some(1), "{name}: {out}");
        assert!(out.contains(&format!("src/{name}.njk")), "{name}: {out}");
        assert_eq!(written(&t, &format!("{name}/index.html")), None, "{name}");
        assert_eq!(written(&t, "paged/0/index.html"), None, "{name}");
    }
}

/// [`CONFIG`] with `more` in it.
fn config_with(more: &str) -> String {
    CONFIG.replace("return { dir", &format!("{more}\n  return {{ dir"))
}

/// The callback 11ty calls again once the name pages are in the collections, `body` being what it does.
fn config_all(body: &str) -> String {
    config_with(&format!(
        "config.addCollection('all', (api) => {{ {body} }});"
    ))
}

#[test]
fn name_pages_in_the_collections_build_with_a_config_collection_that_does_not_list_them() {
    if !has_node() {
        return;
    }
    let posts = "const posts = api.getFilteredByGlob('**/posts/*.md');";
    let link = "posts.forEach((p, i) => { p.data.prevPost = posts[i - 1]; });";
    for add_all in KEPT {
        for config in [
            config_with("config.addCollection('mine', () => [1]);"),
            config_all(&format!("{posts} return posts.reverse();")),
            config_all(&format!("{posts} {link} return posts.reverse();")),
            config_all("return api.getFilteredByTag('post').reverse();"),
        ] {
            let listed = config.contains("reverse");
            let linked = config.contains("prevPost");
            let t = site(&[
                ("eleventy.config.js", &config),
                ("src/tag-pages.njk", &kept(add_all, "", "{{ tag }}")),
                ("src/posts/posts.json", r#"{"layout": "post.njk"}"#),
                (
                    "src/_includes/post.njk",
                    // Not the same twice: the page is made once, as no order shows in this list.
                    "{% builtAt %}|{{ collections.all.length }}|{{ prevPost.url }}|{{ content | safe }}",
                ),
                ("src/list.njk", "{{ collections.all | urls }}"),
            ]);
            let (o, out) = build(&t);
            assert_eq!(
                written(&t, "tags/post/index.html").as_deref(),
                Some("post"),
                "{config}: {out}"
            );
            if !listed {
                // 11ty's own `all`, which has the name pages.
                assert_eq!(written(&t, "list/index.html"), None, "{config}: {out}");
                continue;
            }
            assert!(o.status.success(), "{config}: {out}");
            assert_eq!(
                written(&t, "list/index.html").as_deref(),
                Some("/posts/b/ /posts/a/"),
                "{config}: {out}"
            );
            let b = written(&t, "posts/b/index.html").unwrap();
            let prev = if linked { "/posts/a/" } else { "" };
            assert!(b.contains(&format!("|2|{prev}|")), "{config}: {b}");
        }
    }
}

#[test]
fn a_config_collection_that_is_given_the_name_pages_is_refused() {
    if !has_node() {
        return;
    }
    for body in [
        // The first time, without the name pages, it gives one result in every order.
        "return api.getAll().map((p) => p.url).sort();",
        "return api.getAllSorted();",
        "return api.getSortedByDate();",
        "return api.getFilteredByGlob('src/*.njk');",
        "return api.getFilteredByTag('');",
        // It doesn't list them, but it saw their order.
        "return [api.getAllSorted().map((p) => p.url).join(' ')];",
        "globalThis.saw = api.getAllSorted().map((p) => p.url); return [];",
        // Catching the refusal doesn't hide that it asked.
        "try { return api.getAllSorted(); } catch { return []; }",
        "try { return api.getSortedByDate(); } catch { return []; }",
    ] {
        for add_all in KEPT {
            let t = site(&[
                ("eleventy.config.js", &config_all(body)),
                ("src/tag-pages.njk", &kept(add_all, "", "{{ tag }}")),
                (
                    "src/list.njk",
                    "---\neleventyExcludeFromCollections: true\n---\n{{ collections.all | length }}",
                ),
                (
                    "src/fine.njk",
                    "---\neleventyExcludeFromCollections: true\n---\n{{ collections.post.length }}",
                ),
            ]);
            let (o, out) = build(&t);
            assert_eq!(o.status.code(), Some(1), "{body}: {out}");
            assert!(
                out.contains("collection `all` failed: it is given the pages of src/tag-pages.njk"),
                "{body}: {out}"
            );
            assert!(!out.contains("couldn't build"), "{body}: {out}");
            assert_eq!(written(&t, "list/index.html"), None, "{body}: {out}");
            assert_eq!(
                written(&t, "fine/index.html").as_deref(),
                Some("2"),
                "{body}: {out}"
            );
        }
    }
}

#[test]
fn a_rhai_collection_that_is_given_the_name_pages_is_refused() {
    if !has_node() {
        return;
    }
    let pages = kept(KEPT[1], "", "{{ tag }}");
    let files = |call: &str| {
        site(&[
            (
                "brrrty.config.rhai",
                &format!(
                    "config.set_js_data(\"node\");\nconfig.add_collection(\"all\", |api| api.{call});\n#{{ dir: #{{ input: \"src\" }} }}\n"
                ),
            ),
            ("src/tag-pages.njk", &pages),
            (
                "src/list.njk",
                "{% for p in collections.all %}{{ p.url }} {% endfor %}",
            ),
        ])
    };
    let t = files("get_filtered_by_glob(\"**/posts/*.md\")");
    let (o, out) = build(&t);
    assert!(o.status.success(), "{out}");
    assert_eq!(
        written(&t, "list/index.html").as_deref(),
        Some("/posts/a/ /posts/b/ ")
    );
    let t = files("get_all_sorted()");
    let (o, out) = build(&t);
    assert_eq!(o.status.code(), Some(1), "{out}");
    assert!(
        out.contains("it is given the pages of src/tag-pages.njk"),
        "{out}"
    );
    assert_eq!(written(&t, "list/index.html"), None);
}

#[test]
fn a_name_template_whose_before_keeps_state_is_refused_with_a_config_collection() {
    if !has_node() {
        return;
    }
    // Brrrty makes the name pages in several orders, 11ty in one: the callback would show it.
    let config = config_all("return [globalThis.ran || 0];");
    let t = site(&[
        ("eleventy.config.js", &config),
        (
            "src/tag-pages.njk",
            "---js\n{ pagination: { data: 'collections', size: 1, alias: 'tag', filter: ['all'], addAllPagesToCollections: true, before: (names) => { globalThis.ran = (globalThis.ran || 0) + 1; return names; } }, permalink: '/tags/{{ tag }}/' }\n---\n{{ tag }}",
        ),
        ("src/count.njk", "{{ collections.all | first }}"),
    ]);
    let (o, out) = build(&t);
    assert_eq!(o.status.code(), Some(1), "{out}");
    assert!(out.contains("src/tag-pages.njk"), "{out}");
    assert_eq!(written(&t, "count/index.html"), None, "{out}");
}

#[test]
fn a_name_page_has_what_a_later_collection_writes_onto_the_items_it_paginates() {
    if !has_node() {
        return;
    }
    // Written the second time only, when the name pages are made.
    let config = config_all(
        "const posts = api.getFilteredByGlob('**/posts/*.md'); globalThis.runs = (globalThis.runs || 0) + 1; if (globalThis.runs > 1) posts.forEach((p, i) => { p.data.prevPost = posts[i - 1]; }); return posts;",
    );
    for add_all in KEPT {
        for more in ["", "eleventyExcludeFromCollections: true, "] {
            let t = site(&[
                ("eleventy.config.js", &config),
                (
                    "src/tag-pages.njk",
                    &format!(
                        "---js\n{{ {more}pagination: {{ data: 'collections', size: 1, alias: 'post', {add_all}before: (names, d) => [...d.collections.post] }}, permalink: '/by/{{{{ post.fileSlug }}}}/' }}\n---\n{{{{ post.data.prevPost.url }}}}|{{{{ pagination.items[0].data.prevPost.url }}}}"
                    ),
                ),
            ]);
            let (o, out) = build(&t);
            assert!(o.status.success(), "{add_all}{more}{out}");
            assert_eq!(
                written(&t, "by/b/index.html").as_deref(),
                Some("/posts/a/|/posts/a/"),
                "{add_all}{more}{out}"
            );
        }
    }
}

/// The corpus harness seeds `Math.random`, and then pages are rendered one at a time so that each
/// draws the number it does in 11ty. No function keeps anything between calls there, so pages are
/// tried in several orders as in any other build.
#[test]
fn name_pages_build_where_the_harness_seeds_the_random_numbers() {
    if !has_node() {
        return;
    }
    let site_with = |filter: &str, body: &str| {
        let config = config_with(&format!(
            "config.addCollection('all', (api) => api.getFilteredByGlob('**/posts/*.md'));\n  {filter}"
        ));
        site(&[
            ("eleventy.config.js", &config),
            ("src/tag-pages.njk", &kept(KEPT[1], "", body)),
            ("src/posts/posts.json", r#"{"layout": "post.njk"}"#),
            (
                "src/_includes/post.njk",
                "{{ collections.all.length }} {{ 'x' | draw }}",
            ),
        ])
    };
    let seeded = [("BRRRTY_JS_RANDOM_SEED", "1")];
    let t = site_with(
        "config.addFilter('draw', () => (Math.random() < 2 ? 'drawn' : ''));",
        "{{ tag }}",
    );
    // The second build goes by what the first one's order check found.
    for run in 1..=2 {
        let (o, out) = build_with(&t, "build", &seeded);
        assert!(o.status.success(), "{run}: {out}");
        assert_eq!(
            written(&t, "posts/a/index.html").as_deref(),
            Some("2 drawn"),
            "{run}: {out}"
        );
        assert_eq!(
            written(&t, "tags/post/index.html").as_deref(),
            Some("post"),
            "{run}: {out}"
        );
    }
    // A name page that shows what a function keeps is refused all the same.
    let t = site_with(
        "let n = 0; config.addFilter('count', () => n++); config.addFilter('draw', () => (Math.random() < 2 ? 'drawn' : ''));",
        "{{ tag }} {{ 'x' | count }}",
    );
    let (o, out) = build_with(&t, "build", &seeded);
    assert_eq!(o.status.code(), Some(1), "{out}");
    assert_eq!(written(&t, "tags/post/index.html"), None, "{out}");
}

/// A cache-busting filter: the first time of each URL is kept, a few milliseconds apart.
const BUST: &str = r#"module.exports = function (c) {
  const seen = {};
  c.addFilter("bust", (url) => {
    if (!seen[url]) {
      const t = Date.now();
      while (Date.now() < t + 5);
      seen[url] = Date.now();
    }
    return url + "?v=" + seen[url];
  });
  return { dir: { input: "src" } };
};
"#;

/// Ten builds in a row, none of them made again one page at a time.
fn builds_ten_times(t: &tempfile::TempDir, pages: &[&str]) {
    for n in 0..10 {
        let _ = fs::remove_dir_all(t.path().join("_site"));
        let (o, out) = build_with(t, "build", &[("BRRRTY_JS_TRACE", "1")]);
        assert!(o.status.success(), "run {n}: {out}");
        assert!(!out.contains("one page at a time"), "run {n}: {out}");
        for page in pages {
            assert!(written(t, page).is_some(), "run {n}: no {page}: {out}");
        }
    }
}

#[test]
fn a_time_remembered_for_each_url_is_not_taken_for_the_order_of_calls() {
    if !has_node() {
        return;
    }
    // The layout asks for `/b.css` after one page read the clock for `/a.css` and another for
    // `/b.css`: a replay that runs the layout first must still give it the time of `/b.css`.
    let t = site(&[
        ("eleventy.config.js", BUST),
        (
            "src/_includes/l.njk",
            "{{ '/b.css' | bust }}{{ content | safe }}",
        ),
        (
            "src/one.njk",
            "---\nlayout: l.njk\n---\n{{ '/a.css' | bust }}",
        ),
        ("src/two.njk", "{{ '/b.css' | bust }}"),
    ]);
    builds_ten_times(&t, &["one/index.html", "two/index.html"]);
}

#[test]
fn a_filter_that_remembers_the_time_builds_the_name_pages_on_every_run() {
    if !has_node() {
        return;
    }
    let data = |tag: &str| format!("module.exports = {{ tags: ['{tag}'], layout: 'l.njk' }};");
    let (posts, notes) = (data("post"), data("note"));
    let t = site(&[
        ("eleventy.config.js", BUST),
        ("src/posts/posts.11tydata.js", &posts),
        ("src/notes/notes.11tydata.js", &notes),
        (
            "src/_includes/l.njk",
            "{{ '/a.css' | bust }}{{ '/b.css' | bust }}{{ content | safe }}",
        ),
        (
            "src/tags.njk",
            &tag_pages(&format!("layout: l.njk\n{EXCLUDED}"), "{{ tag }}"),
        ),
    ]);
    builds_ten_times(&t, &["tags/post/index.html", "posts/a/index.html"]);
    let (_, out) = build_with(&t, "doctor", &[]);
    assert!(out.contains("All "), "{out}");
}

#[test]
fn a_filter_that_reads_the_clock_many_times_shows_each_order_the_same_times() {
    if !has_node() {
        return;
    }
    // More reads than a waiting call gets before its stopped clock moves: it must move the same
    // way in every order tried.
    let config = r#"module.exports = function (c) {
  c.addFilter("many", (n) => {
    let t;
    for (let i = 0; i < n; i++) {
      t = new Date().getTime();
      for (let k = 0, x = 0; k < 3000; k++) x += k;
    }
    return t;
  });
  return { dir: { input: "src" } };
};
"#;
    let t = site(&[
        ("eleventy.config.js", config),
        (
            "src/tags.njk",
            &tag_pages(EXCLUDED, "{{ tag }} {{ 1500 | many }}"),
        ),
    ]);
    let (o, out) = build(&t);
    assert!(o.status.success(), "{out}");
    assert!(written(&t, "tags/post/index.html").is_some(), "{out}");
}

/// A site with two JavaScript data files that cover different templates, where only the pages in
/// posts/ have tags: whichever file loads first, 11ty comes to the names in one order. `files` are
/// added, or replace its own.
fn one_tagged_set(files: &[(&str, &str)]) -> tempfile::TempDir {
    let tags = tag_pages("date: 2024-02-01\n", "{{ tag }}").replace(
        "  filter: [all]\n",
        "  filter: [all]\n  addAllPagesToCollections: true\n",
    );
    let base = [
        (
            "src/notes/notes.11tydata.js",
            "module.exports = { kind: 'note' };",
        ),
        (
            "src/posts/a.md",
            "---\ndate: 2024-01-02\ntags: [red, blue]\n---\na",
        ),
        (
            "src/posts/b.md",
            "---\ndate: 2024-01-01\ntags: [green]\n---\nb",
        ),
        ("src/notes/n.md", "---\ndate: 2024-01-03\n---\nn"),
        ("src/about.md", "about"),
        ("src/tags.njk", tags.as_str()),
        (
            "src/list.njk",
            "---\npagination:\n  data: collections.post\n  size: 1\n  alias: one\npermalink: /list/{{ pagination.pageNumber }}/\neleventyExcludeFromCollections: true\n---\n{{ one.url }}",
        ),
        (
            "src/keys.njk",
            "---\npermalink: /keys.txt\neleventyExcludeFromCollections: true\n---\n{{ collections | getKeys | join(' ') }}",
        ),
        (
            "src/sitemap.njk",
            "---\npermalink: /sitemap.txt\neleventyExcludeFromCollections: true\n---\n{% for p in collections.all %}{% if p.url != '/about/' %}{{ p.url }} {% endif %}{% endfor %}",
        ),
    ];
    let all: Vec<(&str, &str)> = base.into_iter().chain(files.iter().copied()).collect();
    site(&all)
}

/// `probes/1616-one-set` in brrrty/corpus: what 11ty 3.1.8 writes.
#[test]
fn names_that_come_from_one_set_of_data_files_are_in_a_known_order() {
    if !has_node() {
        return;
    }
    let t = one_tagged_set(&[]);
    let (o, text) = build(&t);
    assert!(o.status.success(), "{text}");
    assert_eq!(
        written(&t, "keys.txt").as_deref(),
        Some("post red blue green all"),
        "{text}"
    );
    assert_eq!(
        written(&t, "sitemap.txt").as_deref(),
        Some("/posts/b/ /posts/a/ /notes/n/ /tags/post/ /tags/red/ /tags/blue/ /tags/green/ "),
        "{text}"
    );
}

/// Each of these can move a name, so the pages that show the order are refused.
#[test]
fn names_that_anything_else_can_move_are_still_refused() {
    if !has_node() {
        return;
    }
    let cases: &[(&str, &[(&str, &str)])] = &[
        (
            "the other set has a tag",
            &[(
                "src/notes/n.md",
                "---\ndate: 2024-01-03\ntags: [own]\n---\nn",
            )],
        ),
        (
            "a tagged page with no data file has a layout, which the posts may pass",
            &[
                ("src/_includes/one.njk", "{{ content | safe }}"),
                (
                    "src/about.md",
                    "---\ndate: 2024-01-03\ntags: [own]\nlayout: one.njk\n---\nabout",
                ),
            ],
        ),
        (
            "a tagged page waits for the disk",
            &[("src/posts/a.md", "---\ntags: [red, blue]\n---\na")],
        ),
        (
            "the other set may have loaded the layout of the second page",
            &[
                ("src/_includes/one.njk", "{{ content | safe }}"),
                ("src/_includes/two.njk", "{{ content | safe }}"),
                (
                    "src/posts/a.md",
                    "---\ndate: 2024-01-02\ntags: [red]\nlayout: one.njk\n---\na",
                ),
                (
                    "src/posts/b.md",
                    "---\ndate: 2024-01-01\ntags: [green]\nlayout: two.njk\n---\nb",
                ),
                (
                    "src/notes/n.md",
                    "---\ndate: 2024-01-03\nlayout: two.njk\n---\nn",
                ),
            ],
        ),
        (
            "a page imports `all`",
            &[(
                "src/about.md",
                "---\neleventyImport:\n  collections: [all]\n---\nabout",
            )],
        ),
        (
            "a page made from a collection has a tag",
            &[(
                "src/list.njk",
                "---\ntags: [listed]\npagination:\n  data: collections.post\n  size: 1\n  alias: one\npermalink: /list/{{ pagination.pageNumber }}/\n---\n{{ one.url }}",
            )],
        ),
    ];
    for (what, files) in cases {
        let t = one_tagged_set(files);
        let (o, text) = build(&t);
        assert!(!o.status.success(), "{what}: {text}");
        assert_eq!(written(&t, "keys.txt"), None, "{what}: {text}");
    }
}
