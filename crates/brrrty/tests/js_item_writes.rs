//! A function that sets a property on the collection items it is given while a page renders
//! (brrrty#1233). In 11ty the pages after it see the property. Brrrty builds the page where nothing
//! else looks at it (fixture `js-item-writes`, built with real 11ty 3.1.8); these are the cases
//! where something does, or may, and the page must be refused rather than written without it.

use std::fs;
use std::process::Command;

fn has_node() -> bool {
    let found = Command::new("node").arg("--version").output().is_ok();
    assert!(found || std::env::var_os("CI").is_none(), "CI needs Node");
    found
}

/// Builds two posts, `b.liquid` (which marks them with `seen`) and `files`, with `config` in the
/// config function. Gives a page's text (or `None`), and what the build printed.
fn built(
    config: &str,
    files: &[(&str, &str)],
) -> (impl Fn(&str) -> Option<String> + use<>, String) {
    let t = tempfile::tempdir().unwrap();
    let write = |path: &str, text: &str| {
        let path = t.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    };
    write("package.json", "{\"type\":\"commonjs\"}");
    write("brrrty.config.rhai", "config.set_js_config(\"node\");\n");
    write(
        "eleventy.config.js",
        &format!(
            "const util = require(\"util\");
module.exports = function (c) {{
  c.addFilter(\"mark\", (l) => {{ let n = 0; for (const p of l) {{ p.seen = 1; n += p.seen; }} return n; }});
  {config}
  return {{ dir: {{ input: \"src\" }} }};
}};\n"
        ),
    );
    for title in ["one", "two"] {
        write(
            &format!("src/p/{title}.md"),
            &format!("---\ntitle: {title}\ndate: 2024-01-01\ntags: post\n---\nx\n"),
        );
    }
    // Liquid, which 11ty renders before Nunjucks here.
    write("src/b.liquid", "{{ collections.post | mark }}");
    for (path, text) in files {
        write(&format!("src/{path}"), text);
    }
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .arg("build")
        .env("BRRRTY_JS_RANDOM_SEED", "1")
        .current_dir(t.path())
        .output()
        .unwrap();
    let out = format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    let read = move |page: &str| {
        fs::read_to_string(t.path().join("_site").join(page).join("index.html")).ok()
    };
    (read, out)
}

#[test]
fn a_property_nothing_else_reads_is_followed() {
    if !has_node() {
        return;
    }
    let (page, out) = built(
        // What it prints holds no item.
        "c.addFilter(\"titles\", (l) => { util.inspect(new Error(\"x\")); util.inspect({ n: [1] }); return l.map((p) => p.data.title).join(); });",
        &[
            ("a.njk", "{{ collections.post | mark }}"),
            ("y.njk", "{{ collections.post | titles }}"),
            (
                "z.liquid",
                "{% for p in collections.post %}{{ p.url }}{% endfor %}",
            ),
        ],
    );
    assert_eq!(page("a").as_deref(), Some("2"), "{out}");
    assert_eq!(page("b").as_deref(), Some("2"), "{out}");
    assert_eq!(page("y").as_deref(), Some("one,two"), "{out}");
    assert_eq!(page("z").as_deref(), Some("/p/one//p/two/"), "{out}");
}

/// The page that sets it is refused, and so is `y`, which shows it.
fn refused(config: &str, name: &str, text: &str) {
    let (page, out) = built(config, &[(name, text)]);
    assert_eq!(page("b"), None, "{text} {config}: {out}");
    assert_eq!(page("y"), None, "{text} {config}: {out}");
    assert!(
        out.contains("changes the data it is given"),
        "{text}: {out}"
    );
}

#[test]
fn a_nunjucks_template_that_looks_at_the_property_is_refused() {
    if !has_node() {
        return;
    }
    for text in [
        "{{ collections.post[0].seen }}",
        "{% for p in collections.post %}{{ p['se' + 'en'] }}{% endfor %}",
        "{% for k, v in collections.post[0] %}{{ k }}{% endfor %}",
        "{{ collections.post[0] | length }}",
        "{{ 'seen' in collections.post[0] }}",
        "{{ collections.post | selectattr('seen') | length }}",
        "{% for k, v in collections.post | groupby('seen') %}{{ k }}{% endfor %}",
        "{{ (collections.post | sort(false, false, 'seen'))[0].url }}",
    ] {
        refused("", "y.njk", text);
    }
}

#[test]
fn a_liquid_template_that_looks_at_the_property_is_refused() {
    if !has_node() {
        return;
    }
    for text in [
        "{{ collections.post[0].seen }}",
        "{{ collections.post[0].size }}",
        "{% assign l = collections.post | where: 'seen', 1 %}{{ l.size }}",
        "{% assign l = collections.post | where_exp: 'p', 'p.seen == 1' %}{{ l.size }}",
        "{{ collections.post | map: 'seen' | join }}",
        "{{ collections.post | sum: 'seen' }}",
        "{% assign l = collections.post | sort: 'seen' %}{{ l[0].url }}",
        "{% assign l = collections.post | group_by: 'seen' %}{{ l[0].name }}",
        "{% for p in collections.post[0] %}{{ p[0] }}{% endfor %}",
    ] {
        refused("", "y.liquid", text);
    }
}

#[test]
fn a_function_that_looks_at_the_property_is_refused() {
    if !has_node() {
        return;
    }
    for look in [
        "(l) => String(l[0].seen)",
        "(l) => String(\"seen\" in l[0])",
        "(l) => String(Object.hasOwn(l[0], \"seen\"))",
        "(l) => Object.keys(l[0]).join()",
        "(l) => { const o = { ...l[0] }; return String(o.seen); }",
        "(l) => { let s = \"\"; for (const k in l[0]) s += k; return s; }",
        "(l) => util.inspect(l[0], { depth: 0 })",
        "(l) => util.inspect({ in: new Map([[1, l]]) }, { depth: 9 })",
        "(l) => String(Object.create(l[0]).seen)",
        // The function of its own that counts on what an earlier call left.
        "(l) => { for (const p of l) p.seen = (p.seen || 0) + 1; return l[0].seen; }",
        "(l) => { l[0].seen ??= 5; return l[0].seen; }",
        // What it reads after a wait, another call may have set.
        "async (l) => { await 1; return String(l[0].seen); }",
    ] {
        refused(
            &format!("c.addFilter(\"look\", {look});"),
            "y.njk",
            "{{ collections.post | look }}",
        );
    }
}

#[test]
fn a_property_of_an_item_the_function_gives_back_is_refused() {
    if !has_node() {
        return;
    }
    refused(
        "c.addFilter(\"marked\", (l) => { for (const p of l) p.seen = 1; return l; });",
        "y.njk",
        "{% for p in collections.post | marked %}{{ p.seen }}{% endfor %}",
    );
}

/// 11ty's own properties of an item, what is no plain value, a write in an item's data, and one
/// after a wait.
#[test]
fn any_other_change_of_an_item_is_refused() {
    if !has_node() {
        return;
    }
    for change in [
        "(l) => { l[0].url = \"/x/\"; return \"x\"; }",
        "(l) => { l[0].outputPath = \"x\"; return \"x\"; }",
        "(l) => { l[0].list = [1]; return \"x\"; }",
        "(l) => { l[0].data.seen = 1; return \"x\"; }",
        "(l) => { delete l[0].url; return \"x\"; }",
        "(l) => { Object.defineProperty(l[0], \"k\", { value: 1 }); return \"x\"; }",
        "async (l) => { await 1; l[0].k = 1; return \"x\"; }",
    ] {
        let (page, out) = built(
            &format!("c.addFilter(\"change\", {change});"),
            &[("y.njk", "{{ collections.post | change }}")],
        );
        assert_eq!(page("y"), None, "{change}: {out}");
    }
}

/// A layout, a transform and a handler that keep an item see the property, whenever they run.
#[test]
fn what_runs_after_the_pages_sees_the_property_too() {
    if !has_node() {
        return;
    }
    let (page, out) = built(
        "",
        &[
            (
                "_includes/l.njk",
                "{{ collections.post[0].seen }}{{ content | safe }}",
            ),
            ("y.njk", "---\nlayout: l.njk\n---\ny"),
        ],
    );
    assert_eq!(page("b"), None, "{out}");
    assert_eq!(page("y"), None, "{out}");
    let keeps = "let kept; c.addFilter(\"keep\", (l) => { kept = l[0]; return \"k\"; });";
    let (page, out) = built(
        &format!(
            "{keeps} c.addTransform(\"t\", (text) => text.replace(\"SEEN\", String(kept.seen)));"
        ),
        &[
            ("a.njk", "{{ collections.post | keep }}"),
            ("y.njk", "SEEN"),
        ],
    );
    assert_eq!(page("b"), None, "{out}");
    let (_, out) = built(
        &format!(
            "{keeps} c.on(\"eleventy.after\", () => {{ console.log(\"kept \" + kept.seen); }});"
        ),
        &[("a.njk", "{{ collections.post | keep }}")],
    );
    assert!(out.contains("changes the data it is given"), "{out}");
}
