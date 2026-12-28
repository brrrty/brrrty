//! Templates of an engine that reads the page's data through `with (locals)`, as
//! `@11ty/eleventy-plugin-ejs` does: V8 looks up every name in them the slow way, so a loop over the
//! posts can take most of a build. Brrrty compiles them without the `with` where that changes nothing.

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

/// An engine that makes its functions the way ejs 3 does, from `<%` code `%>` and `<%=` values `%>`.
const CONFIG: &str = r#"const copy = (data) => {
  const to = Object.create(null);
  for (const k of Object.keys(data)) to[k] = data[k];
  return to;
};
module.exports = (eleventyConfig) => {
  eleventyConfig.addTemplateFormats("tpl");
  eleventyConfig.addExtension("tpl", {
    compile(content) {
      const code = content.split(/<%|%>/).map((part, i) =>
        i % 2 === 0 ? `; __append(${JSON.stringify(part)})` : part[0] === "=" ? `; __append(escapeFn(${part.slice(1)}))` : `; ${part}`).join("\n");
      const text = `var __line = 1
  , __lines = ${JSON.stringify(content)}
  , __filename = undefined;
try {
  var __output = "";
  function __append(s) { if (s !== undefined && s !== null) __output += s }
  with (locals || {}) {
${code}
  }
  return __output;
} catch (e) {
 rethrow(e, __lines, __filename, __line, escapeFn);
}
`;
      const fn = new Function("locals, escapeFn, include, rethrow", text);
      return (data) => fn.apply(undefined, [copy(data), String, () => "", (e) => { throw e; }]);
    },
  });
};
"#;

fn build(dir: &Path, walk: bool) -> (Output, String) {
    let mut c = Command::new(env!("CARGO_BIN_EXE_brrrty"));
    c.current_dir(dir)
        .args(["build", "--input", "src"])
        .env("XDG_CACHE_HOME", dir.join("../cache"))
        .env("BRRRTY_JS_TRACE", "1")
        .env_remove("BRRRTY_NODE")
        .env_remove("SOURCE_DATE_EPOCH");
    if walk {
        c.env("BRRRTY_JS_EXPORTS", "walk");
    }
    let o = c.output().expect("run brrrty");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    (o, text)
}

#[test]
fn a_template_that_loops_over_the_posts_runs_without_its_with() {
    if !has_node() {
        return;
    }
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("site");
    for (rel, body) in [
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        ("eleventy.config.js", CONFIG),
        ("src/a.md", "---\ntags: post\ntitle: A\n---\na\n"),
        ("src/b.md", "---\ntags: post\ntitle: B\n---\nb\n"),
        (
            "src/count.tpl",
            "---\ntitle: Count\n---\n<% rows = []; for (entry of collections.post) { rows.push({ name: entry.data.title }); at = rows.findIndex((r) => r.name === entry.data.title); %>[<%= at %> <%= entry.data.title %>]<% } %> <%= title %> <%= typeof nothing %>",
        ),
    ] {
        let p = root.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }
    for walk in [false, true] {
        let (o, text) = build(&root, walk);
        assert!(o.status.success(), "{text}");
        assert_eq!(
            fs::read_to_string(root.join("_site/count/index.html")).unwrap(),
            "[0 A][1 B] Count undefined",
            "{text}"
        );
        assert!(
            text.contains("note: a template function runs without its `with`"),
            "walk {walk}: {text}"
        );
    }
}
