//! Every folder in `tests/fixtures` is a WebC page (`input.webc`), its
//! `components/` and the HTML real `@11ty/webc` 0.11.3 writes for it
//! (`expected.html`, made by `tools/render.mjs` in CI: see
//! `.github/workflows/webc-expected.yml`).

use std::fs;
use std::path::{Path, PathBuf};

use brrrty_js::Value;
use brrrty_webc::{
    Components, Evaluator, ExprScope, PageScope, Rendered, Session, Webc, WebcError,
};

/// Evaluates the only expressions the fixtures use: `a.b.c` paths and `!path`.
struct Paths;

impl Evaluator for Paths {
    fn session(&self, data: &Value) -> Result<Box<dyn Session + '_>, String> {
        Ok(Box::new(PathsSession(data.clone())))
    }
}

struct PathsSession(Value);

impl Session for PathsSession {
    fn eval(&self, code: &str, scope: &ExprScope<'_>) -> Result<Value, String> {
        let (page_data, local) = (scope.mode.page_data, scope.local);
        let mut vars = match (page_data, &self.0) {
            (true, Value::Object(o)) => (**o).clone(),
            // value-wildcard-ok: only an object has keys to read
            _ => Default::default(),
        };
        if let Value::Object(u) = scope.under {
            vars.extend(u.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
        if let Value::Object(l) = local {
            vars.extend(l.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
        vars.insert("$data".to_string(), self.0.clone());
        paths(code, &Value::Object(std::sync::Arc::new(vars)))
    }

    fn setup(&self, _key: &str, _file: &str, _code: &str) -> Result<(), String> {
        Err("the fixture evaluator runs no setup scripts".to_string())
    }
}

fn paths(code: &str, scope: &Value) -> Result<Value, String> {
    {
        let code = code.trim();
        if let Some(rest) = code.strip_prefix('!') {
            return Ok(Value::Bool(!paths(rest, scope)?.js_truthy()));
        }
        let mut parts = code.split('.');
        let first = parts.next().unwrap_or_default();
        let Value::Object(vars) = scope else {
            return Err("no scope".into());
        };
        // `@11ty/webc` reads a variable that isn't there as `undefined`.
        let mut cur = vars.get(first).cloned().unwrap_or(Value::Undefined);
        for part in parts {
            if matches!(cur, Value::Undefined | Value::Null) {
                return Err(format!(
                    "cannot read properties of {cur:?} (reading '{part}')"
                ));
            }
            cur = cur.get(part);
        }
        Ok(cur)
    }
}

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn render(dir: &Path) -> Result<String, WebcError> {
    render_assets(dir).map(|r| r.html)
}

fn render_assets(dir: &Path) -> Result<Rendered, WebcError> {
    let mut components = Components::new();
    let folder = dir.join("components");
    if folder.is_dir() {
        components.add_dir(&folder)?;
    }
    let input = dir.join("input.webc");
    let source = fs::read_to_string(&input).unwrap();
    // A fixture's `data.json` is the page's data.
    let data = fs::read_to_string(dir.join("data.json"))
        .map(|d| Value::from_json(&serde_json::from_str(&d).unwrap()))
        .ok();
    let page = data.as_ref().map(|data| PageScope {
        data,
        evaluator: &Paths,
    });
    Webc::new(dir, components).render(&source, Some(&input), page)
}

/// The bundles `@11ty/webc` returns next to the HTML, in `tools/render.mjs`'s
/// JSON shape.
fn assets_json(r: &Rendered) -> serde_json::Value {
    serde_json::json!({ "css": r.css, "js": r.js, "buckets": r.buckets })
}

#[test]
fn asset_fixtures_match_webc() {
    let mut count = 0;
    for entry in fs::read_dir(fixtures()).unwrap() {
        let dir = entry.unwrap().path();
        let Ok(expected) = fs::read_to_string(dir.join("expected.assets.json")) else {
            continue;
        };
        count += 1;
        let name = dir.file_name().unwrap().to_string_lossy().into_owned();
        let expected: serde_json::Value = serde_json::from_str(&expected).unwrap();
        let got = render_assets(&dir).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(assets_json(&got), expected, "{name}: bundles");
        let html = fs::read_to_string(dir.join("expected.html")).unwrap();
        assert_eq!(got.html, html, "{name}: html");
    }
    assert!(count >= 2, "asset fixtures went missing");
}

#[test]
fn fixtures_match_webc() {
    let mut names: Vec<_> = fs::read_dir(fixtures())
        .unwrap()
        .map(|e| e.unwrap().path())
        // A `needs-js` fixture runs in the worker: brrrty-node's `webc_setup` test.
        .filter(|p| p.is_dir() && !p.join("needs-js").exists())
        .collect();
    names.sort();
    assert!(names.len() >= 14, "fixtures went missing");
    let mut failures = Vec::new();
    for dir in names {
        let name = dir.file_name().unwrap().to_string_lossy().into_owned();
        let expected = fs::read_to_string(dir.join("expected.html"))
            .unwrap_or_else(|_| panic!("{name}: no expected.html"));
        match render(&dir) {
            Ok(got) if got == expected => {}
            Ok(got) => failures.push(format!("{name}:\n--- expected\n{expected}\n--- got\n{got}")),
            Err(e) => failures.push(format!("{name}: {e}")),
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

/// A page with no components and no file.
fn render_str(source: &str) -> Result<String, WebcError> {
    Webc::new("/", Components::new())
        .render(source, None, None)
        .map(|r| r.html)
}

#[test]
fn unsupported_constructs_name_themselves() {
    let cases = [
        ("<p @text=\"x\"></p>", "`@text`"),
        ("<p @html=\"x\"></p>", "`@html`"),
        ("<p @raw=\"x\"></p>", "`@raw`"),
        ("<p @attributes=\"x\"></p>", "`@attributes`"),
        ("<p :class=\"x\"></p>", "dynamic attribute `:class`"),
        (
            "<p webc:raw :class=\"x\"></p>",
            "dynamic attribute `:class`",
        ),
        ("<p webc:if=\"x\"></p>", "`webc:if`"),
        ("<p webc:for=\"x of y\"></p>", "`webc:for`"),
        (
            "<template webc:type=\"md\">x</template>",
            "`webc:type=\"md\"`",
        ),
        (
            "<template webc:type=\"render\">x</template>",
            "`webc:type=\"render\"`",
        ),
        (
            "<p webc:type=\"css:scoped\">x</p>",
            "`webc:type=\"css:scoped\"`",
        ),
        (
            "<link rel=\"stylesheet\" href=\"a.css\" webc:scoped>",
            "`webc:scoped`",
        ),
        ("<script webc:type='js'>1</script>", "`webc:type=\"js\"`"),
        ("<p webc:type='js'>1</p>", "`webc:type=\"js\"` on a <p>"),
        (
            "<script webc:type='js' webc:keep>1</script>",
            "`webc:keep` on a",
        ),
        ("<script webc:type='js' :a='1'>a</script>", "`:a` on a"),
        (
            "<script webc:type='js'>slots.text.default</script>",
            "`slots` in a",
        ),
        (
            "<script webc:type='js'>[...this.helpers]</script>",
            "`helpers` in a",
        ),
    ];
    for (source, construct) in cases {
        match render_str(source) {
            Err(WebcError::Unsupported { construct: got, .. })
            | Err(WebcError::NoRuntime { construct: got, .. }) => {
                assert!(got.contains(construct), "{source}: named {got:?}");
            }
            other => panic!("{source}: expected a refusal, got {other:?}"),
        }
    }
}

#[test]
fn bundled_assets_are_left_out_of_the_html() {
    let got = render_str("<p>x</p><style>p{}</style><script>1</script>");
    assert_eq!(got.unwrap(), "<p>x</p>");
}

#[test]
fn remote_and_escaping_asset_sources_fail_like_webc() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("page.webc");
    let render = |source: &str| {
        Webc::new(dir.path(), Components::new())
            .render(source, Some(&input), None)
            .unwrap_err()
            .to_string()
    };
    let remote = render("<script src=\"https://example.com/a.js\"></script>");
    assert!(remote.contains("without webc:keep"), "{remote}");
    let outside = render("<link rel=\"stylesheet\" href=\"../a.css\">");
    assert!(
        outside.contains("not in the working directory"),
        "{outside}"
    );
}

#[test]
fn raw_and_keep_leave_asset_tags_alone() {
    let got = render_str("<div webc:raw><style>p{}</style></div><style webc:keep>b{}</style>");
    assert_eq!(
        got.unwrap(),
        "<div><style>p{}</style></div><style>b{}</style>"
    );
}

#[test]
fn refusal_in_a_component_names_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let component = dir.path().join("my-x.webc");
    fs::write(&component, "<p @text=\"title\"></p>").unwrap();
    let mut components = Components::new();
    components.add("my-x", component.clone());
    let err = Webc::new(dir.path(), components)
        .render("<my-x></my-x>", None, None)
        .unwrap_err();
    let message = err.to_string();
    assert!(message.contains("`@text`"), "{message}");
    assert!(message.contains("my-x.webc"), "{message}");
}

#[test]
fn import_cannot_leave_the_project() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("page.webc");
    let err = Webc::new(dir.path(), Components::new())
        .render("<div webc:import=\"../x.webc\"></div>", Some(&input), None)
        .unwrap_err();
    assert!(
        err.to_string().contains("must be in the project root"),
        "{err}"
    );
}

#[test]
fn refused_scoped_declaration_does_not_claim_scoped_css_is_unsupported() {
    let err = render_str("<style webc:scoped>a{b:solid #fff}</style>").unwrap_err();
    let text = err.to_string();
    assert!(text.contains("b:solid #fff"), "{text}");
    assert!(!text.contains("or scoped CSS"), "{text}");
}

#[test]
fn bad_flow_control_and_props_fail_like_webc() {
    let data = Value::from_json(&serde_json::json!({ "a": "x", "b": "y" }));
    let page = PageScope {
        data: &data,
        evaluator: &Paths,
    };
    let render = |source: &str| {
        Webc::new("/", Components::new())
            .render(source, None, Some(page))
            .unwrap_err()
            .to_string()
    };
    assert!(render("<p webc:else>x</p>").contains("webc:else expected an webc:if"));
    assert!(
        render("<p webc:if=\"a\"></p><b></b><p webc:elseif=\"b\"></p>")
            .contains("webc:elseif expected")
    );
    let both = render("<p @text=\"a\" @html=\"b\"></p>");
    assert!(
        both.contains("cannot have more than one of: @html=\"b\", @text=\"a\""),
        "{both}"
    );
    let bad = render("<p webc:for=\"nonsense\"></p>");
    assert!(
        bad.contains("Invalid webc:for attribute value: nonsense"),
        "{bad}"
    );
    let not_array = render("<p webc:for=\"i of a\"></p>");
    assert!(
        not_array.contains("webc:for") && not_array.contains("not an array"),
        "{not_array}"
    );
}

/// Counts how often a page's data is handed to the evaluator.
struct CountingEvaluator(std::cell::Cell<usize>);

impl Evaluator for CountingEvaluator {
    fn session(&self, data: &Value) -> Result<Box<dyn Session + '_>, String> {
        self.0.set(self.0.get() + 1);
        Paths.session(data)
    }
}

/// A page's data crosses to the evaluator once per render, however many expressions it has
/// (it is the big part of an expression's cost: the collections ride along), and not at all
/// when it has none.
#[test]
fn the_pages_data_goes_to_the_evaluator_once_per_render() {
    let data = Value::from_json(&serde_json::json!({ "a": "x", "b": "y", "c": ["1", "2"] }));
    let counter = CountingEvaluator(Default::default());
    let page = PageScope {
        data: &data,
        evaluator: &counter,
    };
    let webc = Webc::new("/", Components::new());
    let many = "<p @text=\"a\"></p><p @text=\"b\"></p><p :x=\"a\" webc:if=\"b\"></p><i webc:for=\"i of c\" @text=\"i\"></i>";
    let html = webc.render(many, None, Some(page)).unwrap().html;
    assert!(html.contains("<p>x</p><p>y</p>"), "{html}");
    assert_eq!(counter.0.get(), 1);
    webc.render(many, None, Some(page)).unwrap();
    assert_eq!(counter.0.get(), 2);
    webc.render("<p>plain</p>", None, Some(page)).unwrap();
    assert_eq!(counter.0.get(), 2);
}

/// `for (k in "ab")` walks a string's indexes, so `webc:for="(i, c) in s"`
/// gives each character (the `@11ty/webc` loop is a JS `for ... in`).
#[test]
fn for_in_walks_a_string_like_webc() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("data.json"), "{\"word\":\"ab\"}").unwrap();
    fs::write(
        dir.path().join("input.webc"),
        "<b webc:for=\"(i, c) in word\" @text=\"c\" :data-i=\"i\"></b>",
    )
    .unwrap();
    let got = render(dir.path()).unwrap();
    assert_eq!(got, "<b data-i=\"0\">a</b>\n<b data-i=\"1\">b</b>");
}

fn render_with_my_t(page: &str) -> Result<String, WebcError> {
    let dir = tempfile::tempdir().unwrap();
    let component = dir.path().join("my-t.webc");
    fs::write(
        &component,
        "<style webc:scoped>.a{color:red}</style><p class=\"a\"><slot></slot></p>",
    )
    .unwrap();
    let mut components = Components::new();
    components.add("my-t", component);
    Webc::new(dir.path(), components)
        .render(page, None, None)
        .map(|r| r.html)
}

#[test]
fn slotted_css_scoped_without_a_page_style_names_the_page() {
    // webc looks the hash up in the file the template was written in (the
    // page), not in the component it is slotted into.
    let page = "<my-t><template webc:type=\"css:scoped\">.a{margin:0}</template>hi</my-t>";
    let err = render_with_my_t(page).unwrap_err().to_string();
    assert!(
        err.contains("Could not find any top level <style webc:scoped> in component"),
        "{err}"
    );
    assert!(!err.contains("my-t.webc"), "{err}");
}

#[test]
fn css_scoped_refusals_name_the_template() {
    let source = "<style webc:scoped>.a{color:red}</style>\
                  <template webc:type=\"css:scoped\">:host(.on){b:c}</template>";
    let err = render_str(source).unwrap_err().to_string();
    assert!(err.contains("<template webc:type=\"css:scoped\">"), "{err}");
    assert!(!err.contains("in `<style webc:scoped>`"), "{err}");
    let err = render_str("<style webc:scoped>:host(.on){b:c}</style>")
        .unwrap_err()
        .to_string();
    assert!(err.contains("in `<style webc:scoped>`"), "{err}");
}
