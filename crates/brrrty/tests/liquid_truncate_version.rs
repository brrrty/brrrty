//! `truncate` and `truncatewords` follow the installed LiquidJS (#1695). `truncate` keeps an
//! emoji whole from 10.30.1; before, it counts UTF-16 units and may cut one in half.
//! `truncatewords` leaves leading whitespace out from 10.30.0, and from 10.31.0 keeps the
//! input as it is when it has no more words than the limit. Expected pages are what each
//! version's `src/filters/string.ts` gives.

use std::fs;
use std::process::Command;

const PAGE: &str = r#"---
permalink: /a.txt
emoji: "Sun 🌻🌻 and sea"
spaced: " one two three four"
---
[{{ emoji | truncate: 10 }}]
[{{ spaced | truncatewords: 3 }}]
"#;

/// Inputs with no more words than the limit, or only as many.
const SHORT: &str = r#"---
permalink: /a.txt
exact: "one  two three"
trailing: "one two three "
spaces: "  "
---
[{{ exact | truncatewords: 3 }}]
[{{ trailing | truncatewords: 3 }}]
[{{ exact | truncatewords: 5 }}]
[{{ spaces | truncatewords: 2 }}]
[{{ exact | truncatewords: 2 }}]
"#;

/// What a site with this LiquidJS installed, or none, writes for `page`.
fn build(liquidjs: Option<&str>, page: &str) -> String {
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
fn before_liquidjs_10_30_0_both_split_the_old_way() {
    for v in ["9.43.0", "10.29.0"] {
        assert_eq!(
            build(Some(v), PAGE),
            "[Sun 🌻\u{FFFD}...]\n[ one two...]\n",
            "{v}"
        );
    }
}

#[test]
fn liquidjs_10_30_0_trims_but_still_counts_utf16_units() {
    assert_eq!(
        build(Some("10.30.0"), PAGE),
        "[Sun 🌻\u{FFFD}...]\n[one two three...]\n"
    );
}

#[test]
fn from_liquidjs_10_30_1_or_with_none_an_emoji_stays_whole() {
    for v in [Some("10.30.1"), Some("10.31.2"), None] {
        assert_eq!(
            build(v, PAGE),
            "[Sun 🌻🌻 ...]\n[one two three...]\n",
            "{v:?}"
        );
    }
}

#[test]
fn from_liquidjs_10_31_0_or_with_none_a_short_input_is_kept() {
    for v in [Some("10.31.0"), Some("10.31.2"), None] {
        assert_eq!(
            build(v, SHORT),
            "[one  two three]\n[one two three...]\n[one  two three]\n[  ]\n[one two...]\n",
            "{v:?}"
        );
    }
}

#[test]
fn before_liquidjs_10_31_0_the_words_are_joined_again() {
    assert_eq!(
        build(Some("10.30.1"), SHORT),
        "[one two three...]\n[one two three...]\n[one two three]\n[]\n[one two...]\n"
    );
}
