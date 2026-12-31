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
    let t = tempfile::tempdir().unwrap();
    for (name, text) in files {
        fs::write(t.path().join(name), text).unwrap();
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
    fs::read_to_string(t.path().join("_site/a/index.html")).unwrap()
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
