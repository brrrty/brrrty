//! What LiquidJS's `*_exp` filters take as true depends on the installed version (#1451).
//! Before 10.21.0 `where_exp` and `find_exp` take what JavaScript does. From 10.21.0 to 10.31.0
//! `where_exp` and `reject_exp` want exactly `true` or `false`. From 10.31.1 they all follow
//! Liquid's truthiness, `jsTruthy` included. Expected pages are what real 11ty 3.1.8 wrote for
//! the same expressions with each LiquidJS (10.20.3, 10.21.0, 10.31.0, 10.31.1 and 10.31.2).

use std::fs;
use std::process::Command;

const DATA: &str = r#"{"each":[[{"v":""}],[{"v":0}],[{"v":"x"}],[{"v":[]}],[{}],[{"v":true}],[{"v":false}],[{"v":null}],[{"v":"true"}]]}"#;

const ALL: [&str; 5] = [
    "where_exp",
    "reject_exp",
    "find_exp",
    "find_index_exp",
    "has_exp",
];

/// One line for each list: the size `where_exp` and `reject_exp` keep, and what the others give.
fn page(filters: &[&str]) -> String {
    let mut p = "{% for l in d.each %}{{ forloop.index0 }} ".to_owned();
    for f in filters {
        if matches!(*f, "where_exp" | "reject_exp") {
            p += &format!("{f}={{% assign r = l | {f}: 'i', 'i.v' %}}{{{{ r | size }}}};");
        } else {
            p += &format!("{f}={{{{ l | {f}: 'i', 'i.v' | json }}}};");
        }
    }
    p + "\n{% endfor %}"
}

/// What a site with these 11ty and LiquidJS versions installed writes for [`page`].
fn build(eleventy: &str, liquidjs: &str, filters: &[&str]) -> String {
    let t = tempfile::tempdir().unwrap();
    for (rel, body) in [
        (
            "node_modules/@11ty/eleventy/package.json",
            format!(r#"{{"version":"{eleventy}"}}"#),
        ),
        (
            "node_modules/liquidjs/package.json",
            format!(r#"{{"version":"{liquidjs}"}}"#),
        ),
        ("_data/d.json", DATA.to_owned()),
        ("index.liquid", page(filters)),
    ] {
        let p = t.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }
    let o = Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(t.path())
        .arg("build")
        .env_remove("SOURCE_DATE_EPOCH")
        .output()
        .expect("run brrrty");
    assert!(o.status.success(), "{o:?}");
    fs::read_to_string(t.path().join("_site/index.html")).unwrap()
}

/// `where_exp`, `reject_exp`, `find_exp`, `find_index_exp` and `has_exp` for one list.
fn line(i: usize, kept: u8, rejected: u8, found: &str) -> String {
    let (index, has) = if found.is_empty() {
        ("", "false")
    } else {
        ("0", "true")
    };
    format!(
        "{i} where_exp={kept};reject_exp={rejected};find_exp={found};find_index_exp={index};has_exp={has};\n"
    )
}

fn pages(rows: [(u8, u8, &str); 9]) -> String {
    let lines = rows.iter().enumerate();
    lines.map(|(i, &(k, r, f))| line(i, k, r, f)).collect()
}

#[test]
fn from_liquidjs_10_31_1_they_take_what_liquid_takes_as_true() {
    let expected = pages([
        (1, 0, r#"{"v":""}"#),
        (1, 0, r#"{"v":0}"#),
        (1, 0, r#"{"v":"x"}"#),
        (1, 0, r#"{"v":[]}"#),
        (0, 1, ""),
        (1, 0, r#"{"v":true}"#),
        (0, 1, ""),
        (0, 1, ""),
        (1, 0, r#"{"v":"true"}"#),
    ]);
    for version in ["10.31.1", "10.31.2"] {
        assert_eq!(build("3.1.8", version, &ALL), expected, "{version}");
    }
}

#[test]
fn from_liquidjs_10_31_1_they_follow_js_truthy() {
    let expected = pages([
        (0, 1, ""),
        (0, 1, ""),
        (1, 0, r#"{"v":"x"}"#),
        (1, 0, r#"{"v":[]}"#),
        (0, 1, ""),
        (1, 0, r#"{"v":true}"#),
        (0, 1, ""),
        (0, 1, ""),
        (1, 0, r#"{"v":"true"}"#),
    ]);
    for version in ["10.31.1", "10.31.2"] {
        assert_eq!(
            build("4.0.0-alpha.10", version, &ALL),
            expected,
            "{version}"
        );
    }
}

#[test]
fn from_liquidjs_10_21_0_where_exp_wants_a_boolean() {
    let expected = pages([
        (0, 0, ""),
        (0, 0, ""),
        (0, 0, r#"{"v":"x"}"#),
        (0, 0, r#"{"v":[]}"#),
        (0, 0, ""),
        (1, 0, r#"{"v":true}"#),
        (0, 1, ""),
        (0, 0, ""),
        (0, 0, r#"{"v":"true"}"#),
    ]);
    // `jsTruthy` does not change these.
    for eleventy in ["3.1.8", "4.0.0-alpha.10"] {
        for version in ["10.21.0", "10.31.0"] {
            assert_eq!(
                build(eleventy, version, &ALL),
                expected,
                "{eleventy} {version}"
            );
        }
    }
}

#[test]
fn before_liquidjs_10_21_0_where_exp_takes_what_javascript_does() {
    let expected: String = [
        (0, ""),
        (0, ""),
        (1, r#"{"v":"x"}"#),
        (1, r#"{"v":[]}"#),
        (0, ""),
        (1, r#"{"v":true}"#),
        (0, ""),
        (0, ""),
        (1, r#"{"v":"true"}"#),
    ]
    .iter()
    .enumerate()
    .map(|(i, (k, f))| format!("{i} where_exp={k};find_exp={f};\n"))
    .collect();
    let built = build("3.1.8", "10.20.3", &["where_exp", "find_exp"]);
    assert_eq!(built, expected);
}
