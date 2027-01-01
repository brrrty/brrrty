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

const WRITES: &str = r#"module.exports = function (c) {
  c.addFilter("sets", function () { const had = "mine" in this; this.mine = 1; return String(had); });
  c.addFilter("reads", function () { return String(this.mine); });
  c.addFilter("lists", function () { return Object.keys(this).includes("mine") + "" + ("mine" in { ...this }); });
  c.addFilter("drops", function () { return String(delete this.mine); });
  c.addFilter("count", function () { this.n = (this.n || 0) + 1; return this.n; });
  c.addFilter("ifNot", function (v) { if (!this.fmt) this.fmt = new Intl.NumberFormat("en-US"); return this.fmt.format(v); });
  c.addFilter("or", function (v) { this.opts = this.opts || { seen: [] }; this.opts.seen.push(v); return this.opts.seen.join("+"); });
  c.addFilter("nullish", function (v) { this.sum ??= new Map(); this.sum.set(v, 1); return this.sum.size; });
  c.addFilter("created", function (v) {
    const o = Object.create(this);
    o.label = v;
    return [Object.keys(o).join(), "label" in this].join("/");
  });
  c.addFilter("vars", function () { return [this.ctx.who, this.getVariables().who, this.page.url].join(); });
  c.addFilter("contents", function (items) { return items.map((i) => i.content.trim()).join(); });
  c.addNunjucksAsyncFilter("later", function (v, cb) {
    setTimeout(() => { this.late = (this.late || 0) + v; cb(null, this.late); }, 1);
  });
  c.addNunjucksShortcode("setsS", function () { const had = "mine" in this; this.mine = 1; return String(had); });
  return { dir: { input: "src" } };
};
"#;

/// Build `files` with [`WRITES`], and check what each page is.
fn writes(files: &[(&str, &str)], pages: &[(&str, &str)]) {
    let mut all = vec![(".eleventy.js", WRITES)];
    all.extend_from_slice(files);
    let (t, ok, said) = build("3.1.8", &all);
    assert!(ok, "{files:?}\n{said}");
    for (page, text) in pages {
        let wrote = std::fs::read_to_string(t.path().join(format!("_site/{page}/index.html")));
        assert_eq!(wrote.unwrap().trim(), *text, "{page}: {files:?}\n{said}");
    }
}

/// 11ty gives every filter call of a Nunjucks `Context` the same `this`, so a property one sets
/// there is for the next (brrrty#1700).
#[test]
fn a_property_a_filter_sets_on_this_is_there_for_the_next() {
    if !has_node() {
        return;
    }
    for (template, text) in [
        ("{{ 1 | sets }} {{ 1 | sets }}", "false true"),
        (
            "{{ 1 | reads }} {{ 1 | sets }} {{ 1 | reads }}",
            "undefined false 1",
        ),
        (
            "{{ 1 | lists }} {{ 1 | sets }} {{ 1 | lists }}",
            "falsefalse false truetrue",
        ),
        (
            "{{ 1 | sets }} {{ 1 | drops }} {{ 1 | sets }}",
            "false true false",
        ),
        ("{% for i in [1, 2, 3] %}{{ i | count }}{% endfor %}", "123"),
        ("{{ 2 | later }} {{ 3 | later }}", "2 5"),
        // A macro has the `Context` of the file it is written in, and so has a block.
        (
            "{% macro m() %}{{ 1 | count }}{% endmacro %}{{ m() }}{{ 1 | count }}{{ m() }}",
            "123",
        ),
        (
            "{% block b %}{{ 1 | count }}{% endblock %}{{ 1 | count }}",
            "12",
        ),
        // The template's variables are those of each call.
        (
            "{% set who = 'a' %}{{ 1 | sets }} {{ 1 | vars }}{% set who = 'b' %} {{ 1 | vars }}",
            "false a,a,/a/ b,b,/a/",
        ),
        // A shortcode's `this` is its own.
        (
            "{{ 1 | sets }} {% setsS %} {% setsS %}",
            "false false false",
        ),
    ] {
        writes(&[("src/a.njk", template)], &[("a", text)]);
    }
    writes(
        &[(
            "src/a.njk",
            "---\npermalink: \"/{{ 1 | sets }}{{ 1 | sets }}/\"\n---\nx",
        )],
        &[("falsetrue", "x")],
    );
}

/// What a filter keeps on `this` to make it once.
#[test]
fn a_cache_on_this_is_kept() {
    if !has_node() {
        return;
    }
    for (template, text) in [
        ("{{ 1000 | ifNot }} {{ 2000 | ifNot }}", "1,000 2,000"),
        ("{{ 1 | or }} {{ 2 | or }}", "1 1+2"),
        ("{{ 1 | nullish }} {{ 2 | nullish }}", "1 2"),
    ] {
        writes(&[("src/a.njk", template)], &[("a", text)]);
    }
}

/// An object made from `this` gets what is set on it, and `this` doesn't.
#[test]
fn an_object_made_from_this_keeps_its_own_properties() {
    if !has_node() {
        return;
    }
    writes(
        &[("src/a.njk", "{{ 'x' | created }} {{ 'y' | created }}")],
        &[("a", "label/false label/false")],
    );
}

/// Each render, included or imported file, layout and computed string has a `Context` of its own.
#[test]
fn another_context_has_another_this() {
    if !has_node() {
        return;
    }
    let sets = ("src/_includes/c.njk", "{{ 1 | sets }}");
    writes(
        &[
            sets,
            (
                "src/a.njk",
                "{{ 1 | sets }}{% for i in [1, 2, 3] %}{% include 'c.njk' %}{% endfor %}{{ 1 | sets }}",
            ),
        ],
        &[("a", "falsefalsefalsefalsetrue")],
    );
    // A macro's is that of its file, each time it is called, and each import runs the file again.
    writes(
        &[
            (
                "src/_includes/m.njk",
                "{% macro m() %}{{ 1 | count }}{% endmacro %}",
            ),
            (
                "src/a.njk",
                "{% import 'm.njk' as x %}{% import 'm.njk' as y %}{{ x.m() }}{{ x.m() }}{{ y.m() }}{{ 1 | count }}",
            ),
        ],
        &[("a", "1211")],
    );
    // `extends` keeps the page's.
    writes(
        &[
            (
                "src/_includes/b.njk",
                "{{ 1 | count }}{% block b %}{% endblock %}{{ 1 | count }}",
            ),
            (
                "src/a.njk",
                "{% extends 'b.njk' %}{% block b %}{{ 1 | count }}{% endblock %}",
            ),
        ],
        &[("a", "123")],
    );
    writes(
        &[
            (
                "src/_includes/outer.njk",
                "{{ 1 | sets }}|{{ content | safe }}",
            ),
            (
                "src/_includes/inner.njk",
                "---\nlayout: outer.njk\n---\n{{ 1 | sets }}|{{ content | safe }}",
            ),
            ("src/a.njk", "---\nlayout: inner.njk\n---\n{{ 1 | sets }}"),
            ("src/b.njk", "{{ 1 | sets }}"),
        ],
        &[("a", "false|false|false"), ("b", "false")],
    );
    writes(
        &[(
            "src/a.njk",
            "---\neleventyComputed:\n  one: \"{{ 1 | sets }}\"\n  two: \"{{ 1 | sets }}\"\n---\n{{ one }}{{ two }}{{ 1 | sets }}",
        )],
        &[("a", "falsefalsefalse")],
    );
}

/// A layout that runs a second time, as it read content that wasn't there yet, starts over.
#[test]
fn a_layout_that_runs_again_has_a_new_this() {
    if !has_node() {
        return;
    }
    let layout = "{{ 1 | count }} {{ collections.p | contents }} {{ content | safe }}";
    writes(
        &[
            ("src/_includes/l.njk", layout),
            ("src/a.njk", "---\nlayout: l.njk\ntags: p\n---\na"),
            ("src/b.njk", "---\nlayout: l.njk\ntags: p\n---\nb"),
        ],
        &[("a", "1 a,b a"), ("b", "1 a,b b")],
    );
}

/// The order check makes a page's calls again, and keeps the page's `this` however many files it
/// includes in between.
#[test]
fn a_page_with_many_includes_keeps_its_this() {
    if !has_node() {
        return;
    }
    writes(
        &[
            (
                "src/_includes/c.njk",
                "{% if 1 | count != 1 %}wrong{% endif %}",
            ),
            (
                "src/a.njk",
                "{{ 1 | count }}{% for i in range(1100) %}{% include 'c.njk' %}{% endfor %}{{ 1 | count }}",
            ),
            ("src/b.njk", "{{ 1 | count }}"),
        ],
        &[("a", "12"), ("b", "1")],
    );
}

const KEEPS: &str = r#"module.exports = function (c) {
  class Helper { constructor(t) { this.t = t; } who() { return this.t.ctx.who + this.t.getVariables().who; } }
  const json = (v) => JSON.stringify(v);
  const fns = {
    ctx() { this.v = this.v || this.ctx; return String(this.v.who); },
    variables() { this.v ??= this.getVariables(); return this.v.who; },
    copy() { this.v = this.v || { ...this }; return this.v.ctx.who; },
    closure() { this.get = this.get || ((k) => this.ctx[k]); return this.get("who"); },
    helper() { this.h = this.h || new Helper(this); return this.h.who(); },
    same() { const r = this.c === this.ctx; this.c = this.ctx; return String(r) + (this.ctx === this.getVariables()); },
    init() { this.v = this.ctx; this.h = new Helper(this); return ""; },
    reads() { return this.v.who + Object.keys(this.v).includes("zed") + ("zed" in this.v); },
    asks() { return this.h.who(); },
    first(v) { this.first = this.first || v; return json(this.first); },
    second(v, w) { this.w = this.w || w; return json(this.w); },
    inside(v) { this.it = this.it || { list: v }; return this.it.list.map((x) => x * 2).join("+"); },
    isLast(v) { const r = this.last === v; this.last = v; return String(r); },
    fromCtx() { this.l = this.l || this.ctx.a; return json(this.l); },
    size() { return this.l.length; },
    length2(v) { return v.length; },
    index(v) { this.loop = this.loop || v; return this.loop.index; },
    both(v) { this.l = this.l || v; return [this.ctx.a === v, this.l === this.ctx.a, this.l.length].join(); },
    gives(v) { this.l = this.l || v; return this.l; },
    counts(v) { this.n = (this.n || 0) + 1; return this.n + ":" + v.length; },
  };
  for (const [n, f] of Object.entries(fns)) c.addFilter(n, f);
  c.addNunjucksAsyncFilter("later", function (v, cb) {
    this.l = this.l || v;
    this.c = this.c || this.ctx;
    setTimeout(() => cb(null, this.l.length + this.c.who), 2);
  });
  return { dir: { input: "src" } };
};
"#;

/// Build each template with [`KEEPS`] as a page of one site, and check what it is.
fn keeps(pages: &[(&str, &str)]) {
    if !has_node() {
        return;
    }
    let files: Vec<(String, &str)> = (pages.iter().enumerate())
        .map(|(i, (template, _))| (format!("src/p{i}.njk"), *template))
        .collect();
    let mut all = vec![(".eleventy.js", KEEPS)];
    all.extend(files.iter().map(|(name, body)| (name.as_str(), *body)));
    let (t, ok, said) = build("3.1.8", &all);
    assert!(ok, "{said}");
    let wrote: Vec<String> = (0..pages.len())
        .map(|i| std::fs::read_to_string(t.path().join(format!("_site/p{i}/index.html"))).unwrap())
        .collect();
    for (wrote, (template, text)) in wrote.iter().zip(pages) {
        assert_eq!(wrote.trim(), *text, "{template}\n{said}");
    }
}

/// `this.ctx` is one object for each `Context`, so what a filter keeps of it, by any way, has the
/// variables as they are when it is read.
#[test]
fn a_kept_ctx_follows_the_variables() {
    let twice = |f: &str| {
        format!("{{% set who = 'a' %}}{{{{ 1 | {f} }}}} {{% set who = 'b' %}}{{{{ 1 | {f} }}}}")
    };
    let of = ["ctx", "variables", "copy", "closure"].map(twice);
    let mut pages: Vec<(&str, &str)> = of.iter().map(|t| (t.as_str(), "a b")).collect();
    let helper = twice("helper");
    pages.push((&helper, "aa bb"));
    pages.push((
        "{{ 1 | ctx }} {% set who = 'b' %}{{ 1 | ctx }}",
        "undefined b",
    ));
    pages.push((
        "{{ 1 | same }} {% set a = 1 %}{{ 1 | same }}",
        "falsetrue truetrue",
    ));
    keeps(&pages);
}

/// A filter that reads a kept `ctx` says nothing of it in its own source.
#[test]
fn a_kept_ctx_has_the_variables_in_a_filter_that_does_not_name_it() {
    keeps(&[
        (
            "{% set who = 'a' %}{{ 1 | init }}{{ 1 | reads }} {% set who = 'b' %}{% set zed = 1 %}{{ 1 | reads }}",
            "afalsefalse btruetrue",
        ),
        (
            "{% set who = 'a' %}{{ 1 | init }}{{ 1 | asks }} {% set who = 'b' %}{{ 1 | asks }}",
            "aa bb",
        ),
    ]);
}

/// A list the template made and changes later changes where a filter keeps it, too.
#[test]
fn a_kept_list_follows_what_the_template_does_to_it() {
    keeps(&[
        (
            "{% set a = [1] %}{{ a | first }} {% set x = a.push(2) %}{{ a | first }}",
            "[1] [1,2]",
        ),
        (
            "{% set a = [1] %}{{ 1 | second(a) }} {% set x = a.push(2) %}{{ 1 | second }} {% set x = a.reverse() %}{{ 1 | second }} {% set x = a.shift() %}{{ 1 | second }} {% set x = a.unshift(8, 9) %}{{ 1 | second }} {% set x = a.pop() %}{{ 1 | second }}",
            "[1] [1,2] [2,1] [1] [8,9,1] [8,9]",
        ),
        (
            "{% set o = { l: [1], m: { n: [5] } } %}{{ o | first | safe }} {% set x = o.l.push(2) %}{% set y = o.m.n.push(6) %}{{ 1 | first | safe }}",
            r#"{"l":[1],"m":{"n":[5]}} {"l":[1,2],"m":{"n":[5,6]}}"#,
        ),
        (
            "{% set a = [1] %}{% set o = [a, a] %}{{ o | first }} {% set x = a.push(2) %}{{ o | first }} {% set y = o.push(a) %}{% set x = a.push(3) %}{{ 1 | first }}",
            "[[1],[1]] [[1,2],[1,2]] [[1,2,3],[1,2,3],[1,2,3]]",
        ),
        // A list put into a kept one is followed from then on.
        (
            "{% set a = [] %}{% set b = [7] %}{{ a | first }} {% set x = a.push(b) %}{{ 1 | first }} {% set y = b.push(8) %}{{ 1 | first }}",
            "[] [[7]] [[7,8]]",
        ),
        (
            "{% set a = [1] %}{{ a | inside }} {% set x = a.push(3) %}{{ a | inside }}",
            "2 2+6",
        ),
        (
            "{% set a = [1] %}{{ 1 | fromCtx }} {% set x = a.push(2) %}{{ 1 | fromCtx }} {% set x = a.push(3) %}{{ 1 | size }}",
            "[1] [1,2] 3",
        ),
        (
            "{% set a = [1] %}{{ a | both }} {% set x = a.push(2) %}{{ a | both }}",
            "true,true,1 true,true,2",
        ),
        (
            "{% set a = [1] %}{{ a | isLast }} {{ a | isLast }} {% set x = a.push(2) %}{{ a | isLast }} {{ [1] | isLast }}",
            "false true true false",
        ),
        (
            "{% set a = [1] %}{{ a | gives }} {% set x = a.push(3) %}{{ a | gives }} {{ 1 | gives | join('-') }}",
            "1 1,3 1-3",
        ),
        (
            "{% macro m(l) %}{{ l | first }}{% endmacro %}{% set a = [1] %}{{ m(a) }} {% set x = a.push(2) %}{{ m([3]) }}",
            "[1] [1,2]",
        ),
        (
            "{% set a = [1] %}{% set who = 'a' %}{{ a | later }} {% set who = 'b' %}{% set x = a.push(2) %}{{ a | later }}",
            "1a 2b",
        ),
        // What is told of a change isn't lost on a filter that keeps nothing.
        (
            "{% set a = [1] %}{{ a | first }} {% set x = a.push(2) %}{{ a | length2 }} {{ [5] | length2 }} {{ 1 | first }}",
            "[1] 2 1 [1,2]",
        ),
        // `loop` is one object that Nunjucks changes.
        (
            "{% for x in [1, 2, 3] %}{{ loop | index }} {% endfor %}",
            "1 2 3",
        ),
        // Another list under the same name, and a list that isn't kept.
        (
            "{% set a = [1] %}{{ a | first }} {% set a = [1, 2] %}{{ a | first }}",
            "[1] [1]",
        ),
        (
            "{% set a = [1] %}{{ a | counts }} {% set x = a.push(2) %}{{ a | counts }}",
            "1:1 2:2",
        ),
    ]);
}
