//! From 4.0.0-alpha.5 11ty runs LiquidJS with `jsTruthy`: `""`, `0` and `NaN` are as false as
//! `false` is. Before, only `false`, `null` and `undefined` are. The expected pages are what
//! real 11ty 4.0.0-alpha.10 and 3.1.8 write for these files.

use std::fs;
use std::process::Command;

const DATA: &str = r#"{"zero":0,"none":"","items":[{"n":"a","v":""},{"n":"b","v":0},{"n":"c","v":"x"},{"n":"d","v":[]},{"n":"e"}]}"#;

const PAGE: &str = r#"---
eleventyComputed:
  description: "{{ missing }}"
---
if-empty:{% if d.none %}T{% else %}F{% endif %}
if-zero:{% if d.zero %}T{% else %}F{% endif %}
if-computed:{% if description %}T{% else %}F{% endif %}
elsif:{% if false %}a{% elsif d.zero %}T{% else %}F{% endif %}
unless:{% unless d.none %}T{% else %}F{% endunless %}
unless-elsif:{% unless true %}a{% elsif d.zero %}T{% else %}F{% endunless %}
and:{% if d.zero and true %}T{% else %}F{% endif %}
or:{% if d.none or d.zero %}T{% else %}F{% endif %}
empty:{% if empty %}T{% else %}F{% endif %}
blank:{% if blank %}T{% else %}F{% endif %}
array:{% if d.items %}T{% else %}F{% endif %}
default:{{ d.zero | default: "D" }}
default-false:{{ false | default: "D", allow_false: true }}
where:{% assign w = d.items | where: "v" %}{% for i in w %}{{ i.n }}{% endfor %}
reject:{% assign w = d.items | reject: "v" %}{% for i in w %}{{ i.n }}{% endfor %}
find:{% assign f = d.items | find: "v" %}{{ f.n }}
has:{{ d.items | slice: 0, 2 | has: "v" }}
find_index:{{ d.items | find_index: "v" }}
case:{% case d.zero %}{% when 0 %}T{% else %}F{% endcase %}
"#;

const JS_TRUTHY: &str = "if-empty:F
if-zero:F
if-computed:F
elsif:F
unless:T
unless-elsif:F
and:F
or:F
empty:F
blank:F
array:T
default:D
default-false:false
where:cd
reject:abe
find:c
has:false
find_index:2
case:T
";

const LIQUID_TRUTHY: &str = "if-empty:T
if-zero:T
if-computed:T
elsif:T
unless:F
unless-elsif:T
and:T
or:T
empty:T
blank:T
array:T
default:0
default-false:false
where:abcd
reject:e
find:a
has:true
find_index:0
case:T
";

/// What a site with the 11ty `version` installed writes for [`PAGE`].
fn build(version: &str) -> String {
    let t = tempfile::tempdir().unwrap();
    for (rel, body) in [
        (
            "node_modules/@11ty/eleventy/package.json",
            format!(r#"{{"version":"{version}"}}"#),
        ),
        ("_data/d.json", DATA.to_owned()),
        ("index.liquid", PAGE.to_owned()),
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

#[test]
fn from_eleventy_4_alpha_5_liquid_takes_what_javascript_takes_as_true() {
    for version in ["4.0.0-alpha.5", "4.0.0-alpha.10", "4.0.0"] {
        assert_eq!(build(version), JS_TRUTHY, "{version}");
    }
}

#[test]
fn before_it_only_false_and_nil_are_false() {
    for version in ["3.1.8", "4.0.0-alpha.4"] {
        assert_eq!(build(version), LIQUID_TRUTHY, "{version}");
    }
}
