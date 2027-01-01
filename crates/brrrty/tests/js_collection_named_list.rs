//! Collections as the site writes them: a glob with one name in braces (literal text to 11ty's
//! picomatch), and a callback that returns an array with other properties.
//!
//! The expected bytes are what 11ty 3.1.8 wrote for these files
//! (https://github.com/brrrty/corpus/actions/runs/53082329965).

use std::fs;
use std::process::Command;

const FILES: &[(&str, &str)] = &[
    (
        "eleventy.config.js",
        r##"export default function (c) {
  for (const [name, glob] of Object.entries({
    one: "posts/{eats}/*.md",
    mid: "posts/x{a}y/*.md",
    mixed: "posts/{a}/{f,g}.md",
    star: "posts/{ea*}/*.md",
    after: "posts/{b,zz}/{eats}*.md",
    upper: "posts/{EATS}/*.md",
  })) c.addCollection(name, (a) => a.getFilteredByGlob(glob));
  c.addCollection("reads", (a) => {
    const list = a.getFilteredByGlob("posts/eats/*.md").map((p) => ({ name: p.fileSlug, posts: [p] }));
    list.want = [];
    list.started = [];
    list.reduce((acc, x, i) => (acc[i ? "want" : "started"].push(x), acc), list);
    list.total = 2;
    list.none = [];
    return list;
  });
}
"##,
    ),
    (
        "globs.liquid",
        r##"---
permalink: /globs.txt
---
{% for n in collections.one %}one {{ n.inputPath }};{% endfor %}
{% for n in collections.mid %}mid {{ n.inputPath }};{% endfor %}
{% for n in collections.mixed %}mixed {{ n.inputPath }};{% endfor %}
{% for n in collections.star %}star {{ n.inputPath }};{% endfor %}
{% for n in collections.after %}after {{ n.inputPath }};{% endfor %}
{% for n in collections.upper %}upper {{ n.inputPath }};{% endfor %}
"##,
    ),
    (
        "list.liquid",
        r##"---
permalink: /liquid.txt
---
size={{ collections.reads.size }} length={{ collections.reads.length }} total={{ collections.reads.total }}
loop={% for r in collections.reads %}{{ r.name }}{{ forloop.index }}/{{ forloop.length }},{% endfor %}
started={{ collections.reads.started.size }}:{% for r in collections.reads.started %}{{ r.name }}{{ r.posts[0].content | strip }}{% endfor %}
want={% for r in collections.reads.want %}{{ r.name }}{% endfor %}
zero={{ collections.reads[0].name }} neg={{ collections.reads[-1].name }} first={{ collections.reads.first.name }} last={{ collections.reads.last.name }}
none={{ collections.reads.none.size }} missing=[{{ collections.reads.nothing }}]
if={% if collections.reads %}y{% endif %} empty={% if collections.reads == empty %}y{% else %}n{% endif %}
"##,
    ),
    (
        "list2.njk",
        r##"---
permalink: /njk.txt
---
length={{ collections.reads.length }} filter={{ collections.reads | length }} total={{ collections.reads.total }}
loop={% for r in collections.reads %}{{ r.name }}{{ loop.index }}/{{ loop.length }},{% endfor %}
started={{ collections.reads.started.length }}:{% for r in collections.reads.started %}{{ r.name }}{{ r.posts[0].content | trim | safe }}{% endfor %}
want={% for r in collections.reads.want %}{{ r.name }}{% endfor %}
zero={{ collections.reads[0].name }} first={{ (collections.reads | first).name }} last={{ (collections.reads | last).name }}
missing=[{{ collections.reads.nothing }}]
if={% if collections.reads %}y{% endif %} in={% if "started" in collections.reads %}y{% endif %}
"##,
    ),
    (
        "list3.liquid",
        r##"---
permalink: /filters.txt
---
size={{ collections.reads | size }} first={% assign f = collections.reads | first %}{{ f.name }} last={% assign l = collections.reads | last %}{{ l.name }}
limit={% for r in collections.reads limit: 1 %}{{ r.name }}{% endfor %} rev={% for r in collections.reads reversed %}{{ r.name }}{% endfor %} offset={% for r in collections.reads offset: 1 %}{{ r.name }}{% endfor %}
contains={% if collections.reads contains "started" %}y{% else %}n{% endif %}
"##,
    ),
    (
        "list4.njk",
        r##"---
permalink: /njk2.txt
---
{% set f = collections.reads | first %}{% set l = collections.reads | last %}{{ f.name }}{{ l.name }} {{ collections.reads | length }} {{ collections.reads["total"] }} {{ collections.reads["1"].name }}
{% for r in collections.reads %}{{ loop.revindex }}{{ loop.last }};{% else %}none{% endfor %}
{% for r in collections.reads["none"] %}x{% else %}none{% endfor %}
"##,
    ),
    (
        "list5.njk",
        r##"---
permalink: /items.txt
---
[{{ (collections.reads | getNextCollectionItem).name }}] [{{ (collections.reads | getPreviousCollectionItem).name }}] [{{ (collections.reads | getCollectionItem).name }}] [{{ collections.reads | getCollectionItemIndex }}]
"##,
    ),
    (
        "list6.liquid",
        r##"---
permalink: /items2.txt
---
{% assign n = collections.reads | getNextCollectionItem %}{% assign p = collections.reads | getPreviousCollectionItem %}[{{ n.name }}] [{{ p }}] [{{ collections.reads | getCollectionItemIndex }}]
"##,
    ),
    (
        "package.json",
        r##"{"type":"module"}
"##,
    ),
    (
        "posts/b/eats2.md",
        r##"x
"##,
    ),
    (
        "posts/b/{eats}1.md",
        r##"x
"##,
    ),
    (
        "posts/eats/a.md",
        r##"---
title: One
---
body one
"##,
    ),
    (
        "posts/eats/b.md",
        r##"---
title: Two
---
body two
"##,
    ),
    (
        "posts/x{a}y/m.md",
        r##"x
"##,
    ),
    (
        "posts/{a}/f.md",
        r##"x
"##,
    ),
    (
        "posts/{eats}/lit.md",
        r##"x
"##,
    ),
];

fn has_node() -> bool {
    let ok = Command::new("node").arg("--version").output().is_ok();
    if !ok {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node");
        eprintln!("skipped: no node on PATH");
    }
    ok
}

/// Build the site with `extra` files added or replacing those of [`FILES`].
fn build(extra: &[(&str, &str)]) -> (tempfile::TempDir, bool, String) {
    let t = tempfile::tempdir().unwrap();
    let config = ("brrrty.config.rhai", "config.set_js_config(\"node\");\n");
    for (rel, body) in FILES.iter().chain([&config]).chain(extra) {
        let p = t.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .arg("build")
        .env_remove("BRRRTY_NODE")
        .output()
        .expect("run brrrty");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    (t, o.status.success(), text)
}

#[test]
fn single_brace_globs_and_named_lists_match_11ty() {
    if !has_node() {
        return;
    }
    let (t, ok, log) = build(&[]);
    assert!(ok, "{log}");
    for (rel, want) in [
        (
            "globs.txt",
            r##"one ./posts/{eats}/lit.md;
mid ./posts/x{a}y/m.md;
mixed ./posts/{a}/f.md;
star ./posts/{eats}/lit.md;
after ./posts/b/{eats}1.md;
upper ./posts/{eats}/lit.md;
"##,
        ),
        (
            "liquid.txt",
            r##"size=2 length=2 total=2
loop=a1/2,b2/2,
started=1:a<p>body one</p>
want=b
zero=a neg=b first=a last=b
none=0 missing=[]
if=y empty=n
"##,
        ),
        (
            "njk.txt",
            r##"length=2 filter=2 total=2
loop=a1/2,b2/2,
started=1:a<p>body one</p>
want=b
zero=a first=a last=b
missing=[]
if=y in=
"##,
        ),
        (
            "filters.txt",
            r##"size=2 first=a last=b
limit=a rev=ba offset=b
contains=n
"##,
        ),
        (
            "njk2.txt",
            r##"ab 2 2 b
2false;1true;
none
"##,
        ),
        (
            "items.txt",
            r##"[] [] [] []
"##,
        ),
        (
            "items2.txt",
            r##"[] [] []
"##,
        ),
    ] {
        let got = fs::read_to_string(t.path().join("_site").join(rel)).unwrap();
        assert_eq!(got, want, "{rel}");
    }
}

/// What Brrrty doesn't do with such a list stops the build: it never writes something else.
#[test]
fn other_uses_of_a_named_list_are_refused() {
    if !has_node() {
        return;
    }
    for (file, source) in [
        ("x.liquid", "{{ collections.reads }}"),
        ("x.liquid", "{{ collections.reads | json }}"),
        ("x.liquid", "{{ collections.reads | join: ',' }}"),
        (
            "x.liquid",
            "{% assign r = collections.reads | reverse %}{{ r.size }}",
        ),
        ("x.njk", "{{ collections.reads }}"),
        ("x.njk", "{{ collections.reads | dump }}"),
        (
            "x.njk",
            "{% for r in collections.reads | reverse %}{{ r.name }}{% endfor %}",
        ),
        ("x.njk", "{{ collections.reads.slice(0, 1).length }}"),
    ] {
        let (_t, ok, log) = build(&[(file, source)]);
        assert!(!ok && log.contains("other properties"), "{source}: {log}");
    }
}
