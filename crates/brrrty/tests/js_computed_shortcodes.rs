//! The config's shortcodes in `eleventyComputed` texts: they render, and 11ty reads which
//! variables a text uses from a call's arguments, not from a paired one's body.

use std::fs;
use std::process::Command;

/// Whether the machine has Node; CI must.
fn has_node() -> bool {
    let ok = Command::new("node").arg("--version").output().is_ok();
    if !ok {
        assert!(std::env::var_os("CI").is_none(), "CI needs Node");
        eprintln!("skipped: no node on PATH");
    }
    ok
}

/// Build a site with `files`, and return its page `a`.
#[track_caller]
fn build(files: &[(&str, &str)]) -> String {
    let t = build_site(files);
    fs::read_to_string(t.path().join("_site/a/index.html")).unwrap()
}

/// Build a site with `files`.
#[track_caller]
fn build_site(files: &[(&str, &str)]) -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    for (name, text) in files {
        let file = t.path().join(name);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    }
    let out = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .arg("build")
        .env_remove("BRRRTY_NODE")
        .output()
        .expect("run brrrty");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    t
}

/// 11ty 3.1.8's output, from a probe run of these files.
#[test]
fn a_shortcode_and_what_the_text_reads_through_it() {
    if !has_node() {
        return;
    }
    let out = build(&[
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        (
            "eleventy.config.js",
            r#"module.exports = (c) => {
  c.addShortcode("ok", () => "k");
  c.addShortcode("echo", (...a) => JSON.stringify(a));
  c.addPairedShortcode("wrap", (body, ...a) => "(" + body + "|" + JSON.stringify(a) + ")");
};
"#,
        ),
        (
            "a.njk",
            r#"---
w1: old
w2: old
w3: old
w4: old
w5: old
w6: old
w7: old
eleventyComputed:
  s: "{% ok %}"
  p: "{% echo w1 %}"
  q: "{% echo 'x', k=w2 %}"
  r: "{% wrap w3 %}[{{ w4 }}]{% endwrap %}"
  t: "{{ w5 }}{% ok %}"
  u: "{% echo deep.x %}"
  v: "{% echo w6 | upper, 2 %}"
  x: "{% wrap %}[{{ w7 }}]{% endwrap %}"
  w1: new
  w2: new
  w3: new
  w4: new
  w5: new
  w6: new
  w7: new
  deep:
    x: D
---
s={{ s }}
p={{ p | safe }}
q={{ q | safe }}
r={{ r | safe }}
t={{ t }}
u={{ u | safe }}
v={{ v | safe }}
x={{ x | safe }}
"#,
        ),
    ]);
    assert_eq!(
        out.trim(),
        r#"s=k
p=["new"]
q=["x",{"k":"new","__keywords":true}]
r=([old]|["new"])
t=newk
u=["D"]
v=["NEW",2]
x=([old]|[])"#
    );
}

#[test]
fn the_highlight_plugins_tag() {
    let out = build(&[
        (
            "brrrty.config.rhai",
            "config.add_plugin(\"syntaxhighlight\");\n",
        ),
        (
            "a.njk",
            "---\nw: old\neleventyComputed:\n  y: \"{% highlight 'yaml' %}a: {{ w }}{% endhighlight %}\"\n  w: new\n---\ny={{ y | safe }}\n",
        ),
    ]);
    assert_eq!(
        out.trim(),
        r#"y=<pre class="language-yaml"><code class="language-yaml"><span class="token key atrule">a</span><span class="token punctuation">:</span> old</code></pre>"#
    );
}

/// Every kind of function 11ty gives a `this`: each says which page it is on.
const WHO: &str = r#"const who = (t) => (t.page ? [t.page.fileSlug, t.page.inputPath, t.page.url].join(" ") : "no page");
module.exports = (c) => {
  c.addShortcode("plain", function () { return who(this); });
  c.addPairedShortcode("pair", function (body) { return body + who(this); });
  c.addAsyncShortcode("later", async function () { await null; return who(this); });
  c.addFilter("filt", function (v) { return v + who(this); });
  c.addShortcode("slug", function () { return this.page ? this.page.fileSlug : "nopage"; });
  c.addFilter("slugf", function (v) { return v + (this.page ? this.page.fileSlug : "nopage"); });
  return { dir: { input: "src" }, markdownTemplateEngine: "njk" };
};
"#;

/// Build `src/{file}` with the config [`WHO`], and compare `pages`.
#[track_caller]
fn own_page(file: &str, text: &str, pages: &[(&str, &str)]) {
    let t = build_site(&[
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        ("eleventy.config.js", WHO),
        (&format!("src/{file}"), text),
    ]);
    for (url, expected) in pages {
        let at = t.path().join(format!("_site{url}index.html"));
        let out = fs::read_to_string(&at).unwrap_or_else(|e| panic!("{file} at {url}: {e}"));
        assert_eq!(out.trim(), *expected, "{file} at {url}");
    }
}

/// `this.page` in a page's computed texts, its `permalink` among them. 11ty 3.1.8's output, from a
/// probe run of these files.
#[test]
fn this_page_in_a_computed_text() {
    if !has_node() {
        return;
    }
    let texts = r#"  plain: "{% plain page.url %}"
  pair: "{% pair page.url %}[b]{% endpair %}"
  later: "{% later page.url %}"
  filt: "{{ page.url | filt }}"
  list: ["{% slug %}"]
---
plain={{ plain }}
pair={{ pair }}
later={{ later }}
filt={{ filt }}
list={{ list }}
url={{ page.url }}
"#;
    let one = format!(
        "---\neleventyComputed:\n  permalink: \"/x-{{% slug %}}-{{{{ 1 | slugf }}}}/\"\n{texts}"
    );
    let shown = |slug: &str, file: &str, url: &str| {
        let who = format!("{slug} ./src/{file} {url}");
        format!("plain={who}\npair=[b]{who}\nlater={who}\nfilt={url}{who}\nlist={slug}\nurl={url}")
    };
    own_page(
        "a.njk",
        &one,
        &[("/x-a-1a/", &shown("a", "a.njk", "/x-a-1a/"))],
    );
    // 11ty reads no variable from a Liquid tag, so `page.url` isn't there yet.
    own_page(
        "b.liquid",
        &one,
        &[(
            "/x-b-1b/",
            "plain=b ./src/b.liquid \npair=[b]b ./src/b.liquid \nlater=b ./src/b.liquid \n\
             filt=/x-b-1b/b ./src/b.liquid /x-b-1b/\nlist=b\nurl=/x-b-1b/",
        )],
    );
    own_page(
        "d.md",
        &one,
        &[(
            "/x-d-1d/",
            &format!("<p>{}</p>", shown("d", "d.md", "/x-d-1d/")),
        )],
    );
    let paged = format!(
        "---\npagination:\n  data: items\n  size: 1\nitems: [p, q]\neleventyComputed:\n  \
         permalink: \"/x-{{% slug %}}-{{{{ pagination.pageNumber }}}}/\"\n{texts}"
    );
    own_page(
        "c.njk",
        &paged,
        &[
            ("/x-c-0/", &shown("c", "c.njk", "/x-c-0/")),
            ("/x-c-1/", &shown("c", "c.njk", "/x-c-1/")),
        ],
    );
}

/// `this.page` in a `permalink` that isn't computed, from the same probe run.
#[test]
fn this_page_in_a_permalink() {
    if !has_node() {
        return;
    }
    let text = "---\npermalink: \"/x-{% slug %}-{{ 1 | slugf }}/\"\n---\nurl={{ page.url }}\n";
    own_page("e.njk", text, &[("/x-e-1e/", "url=/x-e-1e/")]);
    own_page("f.liquid", text, &[("/x-f-1f/", "url=/x-f-1f/")]);
}
