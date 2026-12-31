//! What a Nunjucks filter's and shortcode's `this` holds, by the installed 11ty (brrrty#1084).
//! The expected texts are what real 11ty wrote for the same config and template (corpus
//! `probes/1084-copy`).

use std::process::Command;

fn has_node() -> bool {
    Command::new("node").arg("--version").output().is_ok()
}

const CONFIG: &str = r#"module.exports = function (c) {
  const url = (t) => t.page.url;
  const forIn = (t) => { const k = []; for (const x in t) k.push(x); return k.join(); };
  const fns = {
    keys() { return Object.keys(this).join(); },
    forin() { return forIn(this); },
    spread() { return Object.keys({ ...this }).join(); },
    copy() { return "page" in this ? url({ ...this }) : "none"; },
    assign() { const o = Object.assign({}, this); return Object.keys(o).join() + (o.page ? o.page.url : ""); },
    types() { return ["env", "ctx", "blocks", "exported", "page", "eleventy"].map((k) => typeof this[k] + (k in this)).join(); },
    truthy() { return [!!this.env, this.env === this.env, Array.isArray(this.exported)].join(); },
    useEnv() { return this.env.getFilter("upper")("x"); },
    useCopy() { const { env } = { ...this }; return Object.keys(env).join(); },
    giveEnv() { return this.env; },
    useBlocks() { return Object.keys(this.blocks).join(); },
    useExported() { return this.exported.length; },
  };
  for (const [n, f] of Object.entries(fns)) {
    c.addNunjucksFilter(n, f);
    c.addNunjucksShortcode(n + "S", f);
    c.addPairedNunjucksShortcode(n + "P", f);
  }
  c.addNunjucksAsyncFilter("keysA", function (v, cb) { cb(null, Object.keys(this).join()); });
  c.addNunjucksAsyncShortcode("keysAS", async function () { return Object.keys(this).join(); });
  return { dir: { input: "src" } };
};
"#;

const FILTERS: &str = "{{ 1 | keys }}\n{{ 1 | forin }}\n{{ 1 | spread }}\n{{ 1 | copy }}\n{{ 1 | assign }}\n{{ 1 | types }}\n{{ 1 | truthy }}\n{{ 1 | keysA }}";
const SHORTCODES: &str = "{% keysS %}\n{% forinS %}\n{% spreadS %}\n{% copyS %}\n{% assignS %}\n{% typesS %}\n{% truthyS %}\n{% keysP %}x{% endkeysP %}\n{% spreadP %}x{% endspreadP %}\n{% copyP %}x{% endcopyP %}\n{% keysAS %}";

fn build(version: &str, files: &[(&str, &str)]) -> (tempfile::TempDir, bool, String) {
    let t = tempfile::tempdir().unwrap();
    let package = format!(r#"{{"name":"@11ty/eleventy","version":"{version}"}}"#);
    let base = [
        ("node_modules/@11ty/eleventy/package.json", package.as_str()),
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        (".eleventy.js", CONFIG),
    ];
    for (rel, body) in base.iter().chain(files) {
        let p = t.path().join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, body).unwrap();
    }
    let out = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .arg("build")
        .current_dir(t.path())
        .output()
        .unwrap();
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    (t, out.status.success(), said)
}

/// What `typeof this[k]` and `k in this` say of `env`, `ctx`, `blocks`, `exported`, `page` and
/// `eleventy`.
fn types(keys: &str) -> String {
    ["env", "ctx", "blocks", "exported", "page", "eleventy"]
        .map(|k| match keys.split(',').any(|x| x == k) {
            true => "objecttrue",
            false => "undefinedfalse",
        })
        .join(",")
}

/// `version`'s keys of a filter's `this`, and of a shortcode's.
fn check(version: &str, filter: &str, shortcode: &str) {
    if !has_node() {
        return;
    }
    let (t, ok, said) = build(
        version,
        &[("src/f.njk", FILTERS), ("src/s.njk", SHORTCODES)],
    );
    let read = |page: &str| {
        std::fs::read_to_string(t.path().join(format!("_site/{page}/index.html")))
            .unwrap_or_else(|e| panic!("{version} {page}: {e}\n{said}"))
    };
    let methods = "constructor,init,lookup,setVariable,getVariables,addBlock,getBlock,getSuper,addExport,getExported";
    let (url, copied) = match filter.contains("page") {
        true => ("/f/", "/f/"),
        false => ("none", ""),
    };
    assert_eq!(
        read("f"),
        format!(
            "{filter}\n{filter},{methods}\n{filter}\n{url}\n{filter}{copied}\n{}\ntrue,true,true\n{filter}",
            types(filter)
        ),
        "{version} filter\n{said}"
    );
    let env = shortcode.contains("env");
    let k = shortcode;
    assert_eq!(
        read("s"),
        format!(
            "{k}\n{k}\n{k}\n/s/\n{k}/s/\n{}\n{env},true,false\n{k}\n{k}\n/s/\n{k}",
            types(k)
        ),
        "{version} shortcode\n{said}"
    );
    assert!(ok, "{version}\n{said}");
}

const CONTEXT: &str = "env,ctx,blocks,exported";
const AUGMENTED: &str = "env,ctx,blocks,exported,page,eleventy";

#[test]
fn this_on_0x() {
    check("0.12.1", CONTEXT, "page");
}

#[test]
fn this_on_1x() {
    check("1.0.2", CONTEXT, "ctx,page");
}

#[test]
fn this_on_2x() {
    check("2.0.1", AUGMENTED, "ctx,page,eleventy");
}

#[test]
fn this_on_3x() {
    check("3.1.8", AUGMENTED, "ctx,env,page,eleventy");
}

/// The prereleases on each side of a change.
#[test]
fn this_changes_where_11tys_does() {
    for (version, filter, shortcode) in [
        ("1.0.0-beta.8", CONTEXT, "page"),
        ("1.0.0-beta.9", CONTEXT, "ctx,page"),
        ("2.0.0-canary.4", CONTEXT, "ctx,page"),
        ("2.0.0-canary.5", CONTEXT, "ctx,page,eleventy"),
        ("2.0.0-canary.18", CONTEXT, "ctx,page,eleventy"),
        ("2.0.0-canary.19", AUGMENTED, "ctx,page,eleventy"),
        ("3.0.0-alpha.14", AUGMENTED, "ctx,page,eleventy"),
        ("3.0.0-alpha.15", AUGMENTED, "ctx,env,page,eleventy"),
    ] {
        check(version, filter, shortcode);
    }
}

/// What Brrrty doesn't have is refused where it is used, not where it is copied.
#[test]
fn using_a_part_brrrty_lacks_refuses_naming_the_function() {
    if !has_node() {
        return;
    }
    for (template, part, function) in [
        ("{{ 1 | useEnv }}", "this.env", "filter `useEnv`"),
        ("{{ 1 | useCopy }}", "this.env", "filter `useCopy`"),
        ("{{ 1 | giveEnv }}", "this.env", "filter `giveEnv`"),
        ("{{ 1 | useBlocks }}", "this.blocks", "filter `useBlocks`"),
        (
            "{{ 1 | useExported }}",
            "this.exported",
            "filter `useExported`",
        ),
        ("{% useEnvS %}", "this.env", "shortcode `useEnvS`"),
        ("{% useCopyS %}", "this.env", "shortcode `useCopyS`"),
        ("{% giveEnvS %}", "this.env", "shortcode `giveEnvS`"),
    ] {
        let (t, ok, said) = build("3.1.8", &[("src/a.njk", template)]);
        assert!(!ok, "{template}\n{said}");
        assert!(said.contains(part), "{template}\n{said}");
        assert!(said.contains(function), "{template}\n{said}");
        assert!(!t.path().join("_site/a/index.html").exists(), "{template}");
    }
}
