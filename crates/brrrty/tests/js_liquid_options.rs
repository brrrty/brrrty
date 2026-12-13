//! `setLiquidOptions` in the JS config: options that match 11ty's defaults are accepted; any
//! other option is refused by name.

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

fn site(config: &str, page: &str) -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    let files = [
        (
            "brrrty.config.rhai",
            "config.set_js_config(\"node\");\nconfig.set_js_data(\"node\");\n",
        ),
        ("eleventy.config.js", config),
        ("src/_includes/part.liquid", "[part]"),
        ("src/a.liquid", page),
    ];
    for (rel, body) in files {
        let p = t.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }
    t
}

fn build(dir: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_brrrty"))
        .current_dir(dir)
        .args(["build", "--input", "src"])
        .env_remove("BRRRTY_NODE")
        .env_remove("SOURCE_DATE_EPOCH")
        .output()
        .expect("run brrrty")
}

fn text(o: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

#[test]
fn default_dynamic_partials_builds_with_an_unquoted_include() {
    if !has_node() {
        return;
    }
    let t = site(
        "module.exports = function (c) { c.setLiquidOptions({ dynamicPartials: true }); };\n",
        "{% assign n = 'part' %}{% include n %}\n",
    );
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/a/index.html")).unwrap(),
        "[part]\n"
    );
}

#[test]
fn an_unsupported_liquid_option_is_refused_by_name() {
    if !has_node() {
        return;
    }
    let t = site(
        "module.exports = function (c) { c.setLiquidOptions({ dynamicPartials: true, trimTagLeft: true }); };\n",
        "hi\n",
    );
    let o = build(t.path());
    assert!(!o.status.success());
    let out = text(&o);
    assert!(
        out.contains("setLiquidOptions (option `trimTagLeft`)"),
        "{out}"
    );
    assert!(!out.contains("`dynamicPartials`"), "{out}");
}

#[test]
fn dynamic_partials_false_is_refused() {
    if !has_node() {
        return;
    }
    let t = site(
        "module.exports = function (c) { c.setLiquidOptions({ dynamicPartials: false }); };\n",
        "hi\n",
    );
    let o = build(t.path());
    assert!(!o.status.success());
    assert!(
        text(&o).contains("setLiquidOptions (option `dynamicPartials`)"),
        "{}",
        text(&o)
    );
}

// LiquidJS: `timezoneOffset ?? opts.timezoneOffset`, so the option is the default for every date
// filter, and a filter's own argument still wins. Expected output read from LiquidJS 10.31's
// `parseDate` and `LiquidDate`.
#[test]
fn timezone_offset_is_the_default_for_the_date_filters() {
    if !has_node() {
        return;
    }
    let t = site(
        "module.exports = function (c) { c.setLiquidOptions({ timezoneOffset: 0 }); };\n",
        "---\ndate: 2024-01-02T23:30:00-06:00\n---\n{{ date | date: \"%Y-%m-%d %H:%M\" }}|{{ date | date: \"%H:%M\", 360 }}|{{ date | date_to_xmlschema }}\n",
    );
    let o = build(t.path());
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(
        fs::read_to_string(t.path().join("_site/a/index.html")).unwrap(),
        "2024-01-03 05:30|23:30|2024-01-03T05:30:00+00:00\n"
    );
}

#[test]
fn a_non_numeric_timezone_offset_is_still_refused() {
    if !has_node() {
        return;
    }
    let t = site(
        "module.exports = function (c) { c.setLiquidOptions({ timezoneOffset: 'Asia/Tokyo' }); };\n",
        "hi\n",
    );
    let o = build(t.path());
    assert!(!o.status.success());
    assert!(
        text(&o).contains("setLiquidOptions (option `timezoneOffset`)"),
        "{}",
        text(&o)
    );
}

#[test]
fn cache_option_is_an_accepted_no_op() {
    if !has_node() {
        return;
    }
    for v in ["true", "false"] {
        let t = site(
            &format!(
                "module.exports = function (c) {{ c.setLiquidOptions({{ cache: {v} }}); }};\n"
            ),
            "{{ 'a' | upcase }}\n",
        );
        let o = build(t.path());
        assert!(o.status.success(), "{}", text(&o));
        assert!(!text(&o).contains("config-todo"), "{}", text(&o));
        assert_eq!(
            fs::read_to_string(t.path().join("_site/a/index.html")).unwrap(),
            "A\n"
        );
    }
}
