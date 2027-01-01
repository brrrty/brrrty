use super::*;

fn plugin() -> SyntaxHighlight {
    SyntaxHighlight::new(Options::default()).unwrap()
}

fn s(v: &str) -> Value {
    Value::String(v.into())
}

#[test]
fn aliases_normalize_as_the_plugin_does() {
    assert_eq!(normalize("js"), "javascript");
    assert_eq!(normalize("sh"), "bash");
    assert_eq!(normalize("shell"), "bash");
    assert_eq!(normalize("html"), "markup");
    assert_eq!(normalize("njk"), "django");
    assert_eq!(normalize("nunjucks"), "django");
    assert_eq!(normalize("ts"), "typescript");
    assert_eq!(normalize("conf"), "conf");
    assert_eq!(normalize("JS"), "JS");
}

#[test]
fn attributes_follow_javascript_key_order() {
    let none: Attributes = None;
    assert_eq!(
        attributes(&none, "js", true).unwrap(),
        r#" class="language-js""#
    );
    assert_eq!(attributes(&none, "", true).unwrap(), "");
    assert_eq!(attributes(&Some(vec![]), "", true).unwrap(), "");
    let attrs = Some(vec![
        ("tabindex".into(), Value::Number(0.0)),
        ("data-x".into(), s("a & b")),
        ("10".into(), s("ten")),
        ("2".into(), Value::Number(1.5)),
    ]);
    assert_eq!(
        attributes(&attrs, "js", true).unwrap(),
        r#" 2="1.5" 10="ten" class="language-js" tabindex="0" data-x="a & b""#
    );
    let class = Some(vec![("id".into(), s("x")), ("class".into(), s("c"))]);
    assert_eq!(
        attributes(&class, "js", true).unwrap(),
        r#" id="x" class="c""#
    );
    let bad = Some(vec![("x".into(), Value::Bool(true))]);
    assert_eq!(
        attributes(&bad, "js", true),
        Err(Error::Thrown(
            "Attribute \"x\" must have, or evaluate to, a value of type string or number, not \"boolean\".".into()
        ))
    );
}

#[test]
fn unknown_languages_and_text_are_written_as_they_are() {
    let p = plugin();
    let mut page = p.page();
    assert_eq!(
        page.markdown("<b>&</b>\n", "nope").unwrap(),
        r#"<pre class="language-nope"><code class="language-nope"><b>&</b></code></pre>"#
    );
    assert_eq!(
        page.markdown("<b>\n", "text").unwrap(),
        r#"<pre class="language-text"><code class="language-text"><b></code></pre>"#
    );
    assert_eq!(
        page.markdown("", "js").unwrap(),
        r#"<pre class="language-js"><code class="language-js"></code></pre>"#
    );
}

#[test]
fn languages_brrrty_lacks_and_object_keys_are_refused() {
    let p = plugin();
    let mut page = p.page();
    for lang in ["haskell", "meta", "constructor", "diff-haskell"] {
        assert!(
            matches!(page.markdown("x", lang), Err(Error::Unsupported(_))),
            "{lang}"
        );
    }
}

#[test]
fn lookups_that_depend_on_other_pages_are_refused() {
    let p = plugin();
    let mut page = p.page();
    // `ts` is there once diff-ts loads TypeScript.
    assert!(page.markdown("+ let a: number;\n", "diff-ts").is_ok());
    // diff-<x> highlights the changed lines as <x> when Prism has it, which
    // for `yml` depends on whether another page loaded YAML.
    let mut fresh = p.page();
    assert!(fresh.markdown("+ a: 1\n", "diff-yml").is_ok());
    let mut fresh = p.page();
    fresh.state.keys.retain(|k| k != "yml");
    let mut st = fresh.state.clone();
    assert!(st.get("yml").is_err());
    assert_eq!(st.get("nope").unwrap(), None);
    st.set("diff-x", grammars().language("diff").unwrap());
    assert!(st.get("diff-x").unwrap().is_some());
    assert!(st.get("diff-y").is_err());
}

#[test]
fn markdown_front_matter_needs_yaml_loaded() {
    let p = plugin();
    let code = "---\na: 1\n---\n# T\n";
    assert!(matches!(
        p.page().markdown(code, "md"),
        Err(Error::Unsupported(_))
    ));
    let mut page = p.page();
    page.markdown("a: 1\n", "yaml").unwrap();
    assert!(page.markdown(code, "md").is_ok());
    let preloaded = SyntaxHighlight::new(Options {
        languages: vec!["yml".into()],
        ..Options::default()
    })
    .unwrap();
    assert!(preloaded.page().markdown(code, "md").is_ok());
}

/// What a tag or filter loads counts for the site's markdown-it too, in order.
#[test]
fn what_a_tag_loads_is_recorded_in_order() {
    let p = plugin();
    let steps = |languages: &[&str]| -> Vec<String> {
        let recording = Recording::start(YamlBefore::Yes);
        for language in languages {
            p.liquid_tag(language, "a").unwrap();
        }
        let steps = recording.finish().steps.into_iter();
        let ids = steps.filter_map(|s| match s {
            PrismStep::Load(id, PrismLoad::Once) => Some(id),
            _ => None,
        });
        ids.filter(|id| id == "markdown" || id == "yaml").collect()
    };
    assert_eq!(steps(&["md"]), ["markdown"]);
    assert_eq!(steps(&["markdown", "yaml"]), ["markdown", "yaml"]);
    assert_eq!(steps(&["yaml", "md"]), ["yaml", "markdown"]);
    assert!(steps(&["js"]).is_empty());
}

/// Which pages' code blocks may have their class twice, by what was loaded before them.
#[test]
fn a_code_block_has_its_class_twice_after_markdown_is_loaded_again() {
    use PrismLoad::{Always, Maybe, Once};
    let list = |ids: &[&str]| ids.iter().map(|id| id.to_string()).collect::<Vec<_>>();
    let reloads = |first: &[&str]| MarkdownReloads {
        after: [
            ("markdown", list(&[])),
            ("yaml", list(&["markdown"])),
            ("js-extras", list(&["markdown"])),
            ("java", list(&["javadoc"])),
            ("javadoc", list(&["markdown"])),
        ]
        .map(|(id, after)| (id.to_string(), after))
        .into(),
        first: list(first),
        times: 1,
    };
    let load = |id: &str, how| PrismStep::Load(id.to_string(), how);
    let md = || vec![load("markdown", Once), PrismStep::Block];
    let twice = |first: &[&str], pages: &[(Vec<PrismStep>, bool)], apart: Apart| {
        let pages: Vec<_> = pages.iter().map(|(s, late)| (&**s, *late)).collect();
        class_twice(&pages, &apart, &reloads(first))
    };
    let none = Apart::default;
    let between = |id, how| [(md(), false), (vec![load(id, how)], false), (md(), false)];
    for (id, how, found) in [
        ("yaml", Once, vec![2]),
        ("yaml", Maybe, vec![2]),
        ("markdown", Always, vec![2]),
        ("markdown", Once, vec![]),
        // Only loads Markdown again when `javadoc` is there.
        ("java", Once, vec![]),
        ("bash", Once, vec![]),
    ] {
        assert_eq!(twice(&[], &between(id, how), none()), found, "{id} {how:?}");
    }
    assert_eq!(twice(&["javadoc"], &between("java", Once), none()), [2]);
    // There before Markdown.
    for (id, how, found) in [
        ("yaml", Once, vec![]),
        ("yaml", Maybe, vec![3]),
        ("js-extras", Always, vec![3]),
    ] {
        let first = (vec![load(id, how)], false);
        let pages = [&[first][..], &between(id, how)].concat();
        assert_eq!(twice(&[], &pages, none()), found, "{id} {how:?}");
    }
    assert!(twice(&["yaml"], &between("yaml", Once), none()).is_empty());
    // A JavaScript template may come anywhere.
    let js = [(md(), false), (vec![load("yaml", Once)], true)];
    assert_eq!(twice(&[], &js, none()), [0]);
    let js = [(md(), true), (vec![load("yaml", Once)], false)];
    assert_eq!(twice(&[], &js, none()), [0]);
    // Outside the pages' content.
    let yaml = vec![load("yaml", Once)];
    let (before, during) = (yaml.clone(), vec![]);
    assert!(twice(&[], &[(md(), false)], Apart { before, during }).is_empty());
    let (before, during) = (vec![], yaml);
    assert_eq!(twice(&[], &[(md(), false)], Apart { before, during }), [0]);
    let before = vec![load("yaml", Once), load("markdown", Once)];
    let apart = Apart {
        before,
        during: vec![],
    };
    assert_eq!(twice(&[], &[(md(), false)], apart), [0]);
}

#[test]
fn a_code_block_s_class_is_kept_as_often_as_before_any_page() {
    let html = |n: usize| {
        let class = " language-js".repeat(n);
        format!("<p class=\"a a\"><span class=\"token code-block{class}\">x</span>")
    };
    assert_eq!(class_times(&html(3), 1), html(1));
    assert_eq!(class_times(&html(3), 2), html(2));
    assert_eq!(class_times(&html(1), 2), html(1));
}

/// Every YAML load is recorded: in the page whose content loads it, else with the stage.
#[test]
fn yaml_loaded_outside_a_page_s_content_is_kept_with_its_stage() {
    let load = |p: &SyntaxHighlight| p.liquid_tag("yaml", "a: 1").map(drop).unwrap();
    for (stage, before) in [(Stage::Data, Some(YamlBefore::Yes)), (Stage::Layouts, None)] {
        let p = plugin().with_mutations(&[]);
        p.yaml_loads().enter(stage);
        assert_eq!(p.yaml_loads().before_content(), None);
        // A clone, as the engines hold one.
        load(&p.clone());
        assert_eq!(p.yaml_loads().before_content(), before, "{stage:?}");
    }
    let p = plugin().with_mutations(&[]);
    p.yaml_loads().enter(Stage::Content);
    let recording = Recording::start(YamlBefore::Yes);
    load(&p);
    assert!(recording.finish().loaded_yaml);
    assert_eq!(p.yaml_loads().before_content(), None);
    // No page's record is open: when 11ty loads it isn't known.
    load(&p);
    assert!(matches!(
        p.yaml_loads().before_content(),
        Some(YamlBefore::Unknown(_))
    ));
}

#[test]
fn the_liquid_tag_splits_on_single_spaces() {
    let p = plugin();
    assert_eq!(
        p.liquid_tag("text 0", "\n a \r\nb\n").unwrap(),
        r#"<pre class="language-text"><code class="language-text"><mark class="highlight-line highlight-line-active">a </mark>
<span class="highlight-line">b</span></code></pre>"#
    );
    assert_eq!(p.liquid_tag("", "x").unwrap(), "<pre><code>x</code></pre>");
}

#[test]
fn the_nunjucks_tag_splits_its_first_argument_as_the_liquid_tag_does() {
    use brrrty_js::Value;
    let p = plugin();
    let s = |v: &str| Value::String(v.into());
    assert_eq!(
        p.nunjucks_tag(&[s("text 0"), s("1")], "a\nb").unwrap(),
        p.liquid_tag("text 0", "a\nb").unwrap()
    );
    // Not trimmed, unlike Liquid's tag (the plugin's `trim` option does that).
    assert!(matches!(p.nunjucks_tag(&[], "x"), Err(Error::Thrown(_))));
    assert!(matches!(
        p.nunjucks_tag(&[Value::Number(1.0)], "x"),
        Err(Error::Thrown(_))
    ));
    let Err(Error::Thrown(why)) = p.nunjucks_tag(&[Value::Null], "x") else {
        panic!("null should throw")
    };
    assert_eq!(
        why,
        "TypeError: Cannot read properties of null (reading 'split')"
    );
}

#[test]
fn template_formats_pick_what_is_highlighted() {
    let mut o = Options::default();
    assert!(o.has_format("md") && o.has_format("liquid"));
    o.template_formats = Some(vec!["md".into()]);
    assert!(o.has_format("md") && !o.has_format("liquid"));
    o.template_formats = Some(vec!["*".into()]);
    assert!(o.has_format("liquid"));
}

#[test]
fn an_upper_case_diff_prefix_is_an_unknown_language() {
    // What 11ty 3.1.8 writes, with or without a `diff-js` page before.
    let p = plugin();
    for first in [None, Some("diff-js")] {
        let mut page = p.page();
        if let Some(lang) = first {
            page.markdown("- x\n", lang).unwrap();
        }
        assert_eq!(
            page.markdown("- let a = 1;\n", "DIFF-js").unwrap(),
            r#"<pre class="language-DIFF-js"><code class="language-DIFF-js">- let a = 1;</code></pre>"#
        );
        assert_eq!(
            page.markdown("- x\n", "Diff-javascript").unwrap(),
            r#"<pre class="language-Diff-javascript"><code class="language-Diff-javascript">- x</code></pre>"#
        );
    }
}

/// Output of Prism 1.30.0 through the plugin (`tools/gen-grammars.cjs` pins it),
/// for languages added for brrrty#305.
#[test]
fn powershell_django_ignore_and_scss_match_prism() {
    let p = plugin();
    let cases: &[(&str, &str, &str)] = &[
        (
            "powershell",
            "# hi\nGet-ChildItem -Path \"C:\\x\" | Where-Object { $_.Length -gt 10 }\n",
            "<pre class=\"language-powershell\"><code class=\"language-powershell\"><span class=\"token comment\"># hi</span>\n<span class=\"token function\">Get-ChildItem</span> <span class=\"token operator\">-</span>Path <span class=\"token string\">\"C:\\x\"</span> <span class=\"token punctuation\">|</span> <span class=\"token function\">Where-Object</span> <span class=\"token punctuation\">{</span> <span class=\"token variable\">$_</span><span class=\"token punctuation\">.</span>Length <span class=\"token operator\">-gt</span> 10 <span class=\"token punctuation\">}</span></code></pre>",
        ),
        (
            "njk",
            "{% for p in posts %}{{ p.title | upper }}{% endfor %}\n",
            "<pre class=\"language-njk\"><code class=\"language-njk\"><span class=\"token delimiter punctuation\">{%</span> <span class=\"token tag keyword\">for</span> <span class=\"token variable\">p</span> <span class=\"token keyword\">in</span> <span class=\"token variable\">posts</span> <span class=\"token operator\">%</span><span class=\"token punctuation\">}</span><span class=\"token punctuation\">{</span><span class=\"token punctuation\">{</span> <span class=\"token variable\">p</span><span class=\"token punctuation\">.</span><span class=\"token variable\">title</span> <span class=\"token operator\">|</span> <span class=\"token variable\">upper</span> <span class=\"token punctuation\">}</span><span class=\"token punctuation\">}</span><span class=\"token punctuation\">{</span><span class=\"token operator\">%</span> <span class=\"token variable\">endfor</span> <span class=\"token operator\">%</span><span class=\"token punctuation\">}</span></code></pre>",
        ),
        (
            "gitignore",
            "# c\nnode_modules/\n!keep.txt\n",
            "<pre class=\"language-gitignore\"><code class=\"language-gitignore\"><span class=\"token comment\"># c</span>\n<span class=\"token entry string\">node_modules<span class=\"token punctuation\">/</span></span>\n<span class=\"token entry string\"><span class=\"token operator\">!</span>keep.txt</span></code></pre>",
        ),
        (
            "scss",
            "$c: #fff;\n.a { &:hover { color: darken($c, 10%); } }\n",
            "<pre class=\"language-scss\"><code class=\"language-scss\"><span class=\"token property\"><span class=\"token variable\">$c</span></span><span class=\"token punctuation\">:</span> #fff<span class=\"token punctuation\">;</span>\n<span class=\"token selector\">.a </span><span class=\"token punctuation\">{</span> <span class=\"token selector\"><span class=\"token parent important\">&amp;</span>:hover </span><span class=\"token punctuation\">{</span> <span class=\"token property\">color</span><span class=\"token punctuation\">:</span> <span class=\"token function\">darken</span><span class=\"token punctuation\">(</span><span class=\"token variable\">$c</span><span class=\"token punctuation\">,</span> 10%<span class=\"token punctuation\">)</span><span class=\"token punctuation\">;</span> <span class=\"token punctuation\">}</span> <span class=\"token punctuation\">}</span></code></pre>",
        ),
    ];
    for (lang, code, html) in cases {
        let mut page = p.page();
        assert_eq!(page.markdown(code, lang).as_deref(), Ok(*html), "{lang}");
    }
}

/// Output of Prism 1.30.0 through the plugin, for brrrty#554.
#[test]
fn java_and_properties_match_prism() {
    let p = plugin();
    let cases: &[(&str, &str, &str)] = &[
        (
            "java",
            "public class A {\n  @Override\n  private static final int X = 1; // c\n  String s = \"hi\";\n}\n",
            "<pre class=\"language-java\"><code class=\"language-java\"><span class=\"token keyword\">public</span> <span class=\"token keyword\">class</span> <span class=\"token class-name\">A</span> <span class=\"token punctuation\">{</span>\n  <span class=\"token annotation punctuation\">@Override</span>\n  <span class=\"token keyword\">private</span> <span class=\"token keyword\">static</span> <span class=\"token keyword\">final</span> <span class=\"token keyword\">int</span> <span class=\"token class-name\">X</span> <span class=\"token operator\">=</span> <span class=\"token number\">1</span><span class=\"token punctuation\">;</span> <span class=\"token comment\">// c</span>\n  <span class=\"token class-name\">String</span> s <span class=\"token operator\">=</span> <span class=\"token string\">\"hi\"</span><span class=\"token punctuation\">;</span>\n<span class=\"token punctuation\">}</span></code></pre>",
        ),
        (
            "properties",
            "# c\na.b=c\nkey : value\n",
            "<pre class=\"language-properties\"><code class=\"language-properties\"><span class=\"token comment\"># c</span>\n<span class=\"token key attr-name\">a.b</span><span class=\"token punctuation\">=</span><span class=\"token value attr-value\">c</span>\n<span class=\"token key attr-name\">key</span> <span class=\"token punctuation\">:</span> <span class=\"token value attr-value\">value</span></code></pre>",
        ),
    ];
    for (lang, code, html) in cases {
        let mut page = p.page();
        assert_eq!(page.markdown(code, lang).as_deref(), Ok(*html), "{lang}");
    }
}

/// Output of Prism 1.30.0 through the plugin, for brrrty#1123.
#[test]
fn kotlin_groovy_zig_makefile_pug_cpp_and_docker_match_prism() {
    let p = plugin();
    let cases: &[(&str, &str, &str)] = &[
        (
            "kotlin",
            "data class A(val x: Int = 1) // c\nfun main() { println(\"v ${A().x}\") }\n",
            "<pre class=\"language-kotlin\"><code class=\"language-kotlin\"><span class=\"token keyword\">data</span> <span class=\"token keyword\">class</span> <span class=\"token function\">A</span><span class=\"token punctuation\">(</span><span class=\"token keyword\">val</span> x<span class=\"token operator\">:</span> Int <span class=\"token operator\">=</span> <span class=\"token number\">1</span><span class=\"token punctuation\">)</span> <span class=\"token comment\">// c</span>\n<span class=\"token keyword\">fun</span> <span class=\"token function\">main</span><span class=\"token punctuation\">(</span><span class=\"token punctuation\">)</span> <span class=\"token punctuation\">{</span> <span class=\"token function\">println</span><span class=\"token punctuation\">(</span><span class=\"token string-literal singleline\"><span class=\"token string\">\"v </span><span class=\"token interpolation\"><span class=\"token interpolation-punctuation punctuation\">${</span><span class=\"token expression\"><span class=\"token function\">A</span><span class=\"token punctuation\">(</span><span class=\"token punctuation\">)</span><span class=\"token punctuation\">.</span>x</span><span class=\"token interpolation-punctuation punctuation\">}</span></span><span class=\"token string\">\"</span></span><span class=\"token punctuation\">)</span> <span class=\"token punctuation\">}</span></code></pre>",
        ),
        (
            "kt",
            "@JvmStatic\nval s = \"\"\"raw $name\"\"\"\n",
            "<pre class=\"language-kt\"><code class=\"language-kt\"><span class=\"token annotation builtin\">@JvmStatic</span>\n<span class=\"token keyword\">val</span> s <span class=\"token operator\">=</span> <span class=\"token string-literal multiline\"><span class=\"token string\">\"\"\"raw </span><span class=\"token interpolation\"><span class=\"token interpolation-punctuation punctuation\">$</span><span class=\"token expression\">name</span></span><span class=\"token string\">\"\"\"</span></span></code></pre>",
        ),
        (
            "kts",
            "plugins { kotlin(\"jvm\") version \"1.9.0\" }\n",
            "<pre class=\"language-kts\"><code class=\"language-kts\">plugins <span class=\"token punctuation\">{</span> <span class=\"token function\">kotlin</span><span class=\"token punctuation\">(</span><span class=\"token string-literal singleline\"><span class=\"token string\">\"jvm\"</span></span><span class=\"token punctuation\">)</span> version <span class=\"token string-literal singleline\"><span class=\"token string\">\"1.9.0\"</span></span> <span class=\"token punctuation\">}</span></code></pre>",
        ),
        (
            "groovy",
            "@Grab(\"a:b:1\")\ndef x = \"n ${a.b} $c\"\ndef y = 's' // c\n",
            "<pre class=\"language-groovy\"><code class=\"language-groovy\"><span class=\"token annotation punctuation\">@Grab</span><span class=\"token punctuation\">(</span><span class=\"token interpolation-string\"><span class=\"token string\">\"a:b:1\"</span></span><span class=\"token punctuation\">)</span>\n<span class=\"token keyword\">def</span> x <span class=\"token operator\">=</span> <span class=\"token interpolation-string\"><span class=\"token string\">\"n </span><span class=\"token interpolation\"><span class=\"token interpolation-punctuation punctuation\">${</span><span class=\"token expression\">a<span class=\"token punctuation\">.</span>b</span><span class=\"token interpolation-punctuation punctuation\">}</span></span><span class=\"token string\"> </span><span class=\"token interpolation\"><span class=\"token interpolation-punctuation punctuation\">$</span><span class=\"token expression\">c</span></span><span class=\"token string\">\"</span></span>\n<span class=\"token keyword\">def</span> y <span class=\"token operator\">=</span> <span class=\"token string\">'s'</span> <span class=\"token comment\">// c</span></code></pre>",
        ),
        (
            "zig",
            "const std = @import(\"std\");\npub fn main() !void { var x: u8 = 0x1f; }\n",
            "<pre class=\"language-zig\"><code class=\"language-zig\"><span class=\"token keyword\">const</span> std <span class=\"token operator\">=</span> <span class=\"token builtin\">@import</span><span class=\"token punctuation\">(</span><span class=\"token string\">\"std\"</span><span class=\"token punctuation\">)</span><span class=\"token punctuation\">;</span>\n<span class=\"token keyword\">pub</span> <span class=\"token keyword\">fn</span> <span class=\"token function\">main</span><span class=\"token punctuation\">(</span><span class=\"token punctuation\">)</span> <span class=\"token class-name\"><span class=\"token operator\">!</span><span class=\"token builtin-type keyword\">void</span></span> <span class=\"token punctuation\">{</span> <span class=\"token keyword\">var</span> x<span class=\"token punctuation\">:</span> <span class=\"token class-name\"><span class=\"token builtin-type keyword\">u8</span></span> <span class=\"token operator\">=</span> <span class=\"token number\">0x1f</span><span class=\"token punctuation\">;</span> <span class=\"token punctuation\">}</span></code></pre>",
        ),
        (
            "makefile",
            "# c\nCC := gcc\n.PHONY: all\nall: main.o\n\t$(CC) -o $@ $^\n",
            "<pre class=\"language-makefile\"><code class=\"language-makefile\"><span class=\"token comment\"># c</span>\nCC <span class=\"token operator\">:=</span> gcc\n<span class=\"token builtin-target builtin\">.PHONY</span><span class=\"token punctuation\">:</span> all\n<span class=\"token target symbol\">all</span><span class=\"token punctuation\">:</span> main.o\n\t<span class=\"token variable\">$</span><span class=\"token punctuation\">(</span>CC<span class=\"token punctuation\">)</span> -o <span class=\"token variable\">$@</span> <span class=\"token variable\">$^</span></code></pre>",
        ),
        (
            "pug",
            "doctype html\nul#a.b\n  each v in list\n    li(data-x=v + 1)= v\n  script.\n    let a = 1;\n",
            "<pre class=\"language-pug\"><code class=\"language-pug\"><span class=\"token doctype\">doctype html</span>\n<span class=\"token tag\">ul<span class=\"token attr-id\">#a</span><span class=\"token attr-class\">.b</span></span>\n  <span class=\"token flow-control\"><span class=\"token each\"><span class=\"token keyword\">each</span> v <span class=\"token keyword\">in</span></span> list</span>\n    <span class=\"token tag\">li<span class=\"token attributes\"><span class=\"token punctuation\">(</span><span class=\"token attr-name\">data-x</span><span class=\"token punctuation\">=</span><span class=\"token attr-value\">v <span class=\"token operator\">+</span> <span class=\"token number\">1</span></span><span class=\"token punctuation\">)</span></span></span><span class=\"token punctuation\">=</span><span class=\"token code\"> v</span>\n  <span class=\"token tag\">script</span><span class=\"token punctuation\">.</span><span class=\"token multiline-script\">\n    <span class=\"token keyword\">let</span> a <span class=\"token operator\">=</span> <span class=\"token number\">1</span><span class=\"token punctuation\">;</span></span></code></pre>",
        ),
        (
            "cpp",
            "#include <vector>\ntemplate <typename T> class A : public B { std::vector<T> v{}; };\n",
            "<pre class=\"language-cpp\"><code class=\"language-cpp\"><span class=\"token macro property\"><span class=\"token directive-hash\">#</span><span class=\"token directive keyword\">include</span> <span class=\"token string\">&lt;vector></span></span>\n<span class=\"token keyword\">template</span> <span class=\"token operator\">&lt;</span><span class=\"token keyword\">typename</span> <span class=\"token class-name\">T</span><span class=\"token operator\">></span> <span class=\"token keyword\">class</span> <span class=\"token class-name\">A</span> <span class=\"token operator\">:</span> <span class=\"token base-clause\"><span class=\"token keyword\">public</span> <span class=\"token class-name\">B</span></span> <span class=\"token punctuation\">{</span> std<span class=\"token double-colon punctuation\">::</span>vector<span class=\"token operator\">&lt;</span>T<span class=\"token operator\">></span> v<span class=\"token punctuation\">{</span><span class=\"token punctuation\">}</span><span class=\"token punctuation\">;</span> <span class=\"token punctuation\">}</span><span class=\"token punctuation\">;</span></code></pre>",
        ),
        (
            "docker",
            "# c\nFROM node:20 AS build\nRUN npm ci && \\\n  npm run build\nCMD [\"node\", \"x.js\"]\n",
            "<pre class=\"language-docker\"><code class=\"language-docker\"><span class=\"token comment\"># c</span>\n<span class=\"token instruction\"><span class=\"token keyword\">FROM</span> node:20 <span class=\"token keyword\">AS</span> build</span>\n<span class=\"token instruction\"><span class=\"token keyword\">RUN</span> npm ci &amp;&amp; <span class=\"token operator\">\\</span>\n  npm run build</span>\n<span class=\"token instruction\"><span class=\"token keyword\">CMD</span> [<span class=\"token string\">\"node\"</span>, <span class=\"token string\">\"x.js\"</span>]</span></code></pre>",
        ),
        (
            "dockerfile",
            "FROM alpine\nENV A=\"b\"\n",
            "<pre class=\"language-dockerfile\"><code class=\"language-dockerfile\"><span class=\"token instruction\"><span class=\"token keyword\">FROM</span> alpine</span>\n<span class=\"token instruction\"><span class=\"token keyword\">ENV</span> A=<span class=\"token string\">\"b\"</span></span></code></pre>",
        ),
    ];
    for (lang, code, html) in cases {
        let mut page = p.page();
        assert_eq!(page.markdown(code, lang).as_deref(), Ok(*html), "{lang}");
    }
}

/// Pug's `:less`, `:markdown` and `:sass` filters are only in the grammar once 11ty has loaded
/// that language, which depends on the order pages render in.
#[test]
fn a_pug_filter_that_depends_on_other_pages_is_refused() {
    let p = plugin();
    for filter in ["less", "markdown", "sass"] {
        let code = format!("div\n  :{filter}\n    a\n");
        let refusal = format!("{:?}", p.page().markdown(&code, "pug").unwrap_err());
        assert!(refusal.contains("filter"), "{filter}: {refusal}");
    }
}

/// Which diff blocks each plugin version highlights with Prism's diff plugin, and what in the
/// rest of the site makes that depend on page order.
#[test]
fn the_diff_plugin_loads_as_each_version_does() {
    let ordered = |version: &str, language: &str, other: &str| {
        let p = SyntaxHighlight::new(Options::for_version(version).unwrap()).unwrap();
        let found: Vec<_> = scan::changes(other, p.options.diff_plugin, grammars())
            .into_iter()
            .map(|keys| scan::Found {
                at: scan::Place::Line("b.md".into(), 1),
                language: other.into(),
                keys,
            })
            .collect();
        let p = p.with_mutations(&found);
        let refused = p.page().diff_order(language).is_err();
        // The site's own markdown-it is checked by the same rule, and for changed grammars,
        // which a language from a template could be any of.
        let source = format!("```{language}/1\n-a\n```\n");
        let library = p.library_markdown(&source, Path::new("a.md"));
        assert_eq!(
            library.is_err(),
            refused || other.starts_with("{{"),
            "{version} {language} {other}"
        );
        refused
    };
    // (version, language, language elsewhere in the site, depends on the order)
    for (version, language, other, refused) in [
        ("4.2.0", "diff", "diff-js", true),
        ("4.2.0", "diff-js", "diff", true),
        ("4.2.0", "diff-js", "diff-css", false),
        ("4.2.0", "diff", "diff", false),
        // `diff-diff` loads `diff` first, so it never loads the plugin itself.
        ("4.2.0", "diff-diff", "diff", false),
        ("4.2.0", "diff-diff", "diff-js", true),
        ("4.2.0", "diff-js", "diff-diff", true),
        ("4.2.0", "diff", "{{ lang }}", true),
        ("4.2.0", "diff-js", "{{ lang }}", true),
        ("4.2.0", "js", "diff-js", false),
        ("2.0.3", "diff", "diff-js", false),
        ("2.0.3", "diff", "{{ lang }}", false),
        ("5.0.0", "diff", "diff-js/1", true),
        ("5.0.0", "diff", "diff-diff", true),
        ("5.0.0", "diff", "{{ lang }}", true),
        ("5.0.0", "diff-js", "diff", false),
        ("5.0.1", "diff", "diff-js", false),
        ("5.0.2", "diff", "diff-js", false),
        ("5.0.2", "diff-js", "diff", false),
    ] {
        assert_eq!(
            ordered(version, language, other),
            refused,
            "{version} {language} {other}"
        );
    }
    for version in [
        "4.1.0",
        "4.2.1",
        "5.0",
        "5.0.0-beta.1",
        "5.0.3",
        "5.1.0",
        "3.2.1",
        "2.0.2",
    ] {
        assert!(Options::for_version(version).is_none(), "{version}");
    }
}
