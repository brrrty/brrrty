//! `size`, `.size`, `capitalize` and `replace` follow the installed LiquidJS (#233). From
//! 10.31.0 the `size` filter reads a value as `.size` does, and from 10.31.1 a string's size,
//! `capitalize` and `replace` with an empty pattern work on whole code points. Expected pages
//! are what each version's `src/filters` and `src/util/underscore.ts` give.
//!
//! `split` too (#1778): from 10.31.0 a single space splits on runs of ASCII whitespace and an
//! empty separator splits by code point.

use std::fs;
use std::process::Command;

const PAGE: &str = r#"---
permalink: /a.txt
o: {a: 1, b: 2}
s: {size: 5}
l: {length: 3}
t: {size: big}
n: 42
word: héllo
flower: "🌻"
flowers: ["🌻", ab]
letters: "𐐨X"
mixed: "a🌻"
empty: ""
---
{{ o | size }}|{{ s | size }}|{{ l | size }}|{{ t | size }}|{{ word | size }}|{{ n | size }}|{{ missing | size }}|{{ flowers | size }}
{{ flower | size }}|{{ flower.size }}|{{ flowers | map: "size" | join: "," }}
{{ letters | capitalize }}
[{{ mixed | replace: "", "-" }}][{{ empty | replace: "", "-" }}][{{ mixed | replace: "", "" }}]
"#;

const SPLIT: &str = r#"---
permalink: /a.txt
spaced: " a  b "
flower: "a🌻"
mixed: "\t a\n\u000b\f\rb\u00a0c  "
spaces: " \t "
---
{{ spaced | split: " " | join: "," }}
{{ flower | split: "" | join: "," }}
[{{ mixed | split: " " | join: "," }}][{{ spaces | split: " " | size }}][{{ spaced | split: "  " | join: "," }}]
"#;

fn build(liquidjs: Option<&str>) -> String {
    build_page(PAGE, liquidjs)
}

/// What a site with this LiquidJS installed, or none, writes for `page`.
fn build_page(page: &str, liquidjs: Option<&str>) -> String {
    let t = tempfile::tempdir().unwrap();
    let mut files = vec![("src/a.liquid", page.to_owned())];
    if let Some(v) = liquidjs {
        files.push((
            "node_modules/@11ty/eleventy/package.json",
            r#"{"version":"3.1.6"}"#.to_owned(),
        ));
        files.push((
            "node_modules/liquidjs/package.json",
            format!(r#"{{"version":"{v}"}}"#),
        ));
    }
    for (rel, body) in files {
        let p = t.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .args(["build", "--input=src"])
        .env_remove("SOURCE_DATE_EPOCH")
        .output()
        .expect("run brrrty");
    assert!(o.status.success(), "{o:?}");
    fs::read_to_string(t.path().join("_site/a.txt")).unwrap()
}

#[test]
fn before_liquidjs_10_31_0_the_size_filter_is_the_length() {
    for v in ["9.43.0", "10.30.1"] {
        assert_eq!(
            build(Some(v)),
            "0|0|3|0|5|0|0|2\n2|2|2,2\n𐐨x\n[a-\u{FFFD}-\u{FFFD}][][a🌻]\n",
            "{v}"
        );
    }
}

#[test]
fn liquidjs_10_31_0_reads_the_size_but_still_counts_utf16_units() {
    assert_eq!(
        build(Some("10.31.0")),
        "2|5|1|0|5|0|0|2\n2|2|2,2\n𐐨x\n[a-\u{FFFD}-\u{FFFD}][][a🌻]\n"
    );
}

#[test]
fn from_liquidjs_10_31_1_or_with_none_code_points_stay_whole() {
    for v in [Some("10.31.1"), Some("10.31.2"), None] {
        assert_eq!(
            build(v),
            "2|5|1|0|5|0|0|2\n1|1|1,2\n𐐀x\n[-a-🌻-][-][a🌻]\n",
            "{v:?}"
        );
    }
}

#[test]
fn before_liquidjs_10_31_0_split_is_javascripts() {
    for v in ["9.43.0", "10.30.1"] {
        assert_eq!(
            build_page(SPLIT, Some(v)),
            ",a,,b\na,\u{FFFD},\u{FFFD}\n[\t,a\n\u{b}\u{c}\rb\u{a0}c][2][ a,b ]\n",
            "{v}"
        );
    }
}

#[test]
fn from_liquidjs_10_31_0_or_with_none_split_follows_ruby() {
    for v in [Some("10.31.0"), Some("10.31.2"), None] {
        assert_eq!(
            build_page(SPLIT, v),
            "a,b\na,🌻\n[a,b\u{a0}c][0][ a,b ]\n",
            "{v:?}"
        );
    }
}
