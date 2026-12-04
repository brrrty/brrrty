//! Every folder in `tests/fixtures` is a WebC page (`input.webc`), its
//! `components/` and the HTML real `@11ty/webc` 0.11.3 writes for it
//! (`expected.html`, made by `tools/render.mjs` in CI: see
//! `.github/workflows/webc-expected.yml`).

use std::fs;
use std::path::{Path, PathBuf};

use brrrty_webc::{Components, Webc, WebcError};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn render(dir: &Path) -> Result<String, WebcError> {
    let mut components = Components::new();
    let folder = dir.join("components");
    if folder.is_dir() {
        components.add_dir(&folder)?;
    }
    let input = dir.join("input.webc");
    let source = fs::read_to_string(&input).unwrap();
    Webc::new(dir, components).render(&source, Some(&input))
}

#[test]
fn fixtures_match_webc() {
    let mut names: Vec<_> = fs::read_dir(fixtures())
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.is_dir())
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
    Webc::new("/", Components::new()).render(source, None)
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
        ("<p webc:elseif=\"x\"></p>", "`webc:elseif`"),
        ("<p webc:else></p>", "`webc:else`"),
        ("<p webc:for=\"x of y\"></p>", "`webc:for`"),
        ("<script webc:setup>let a = 1</script>", "`webc:setup`"),
        ("<template webc:type=\"md\">x</template>", "`webc:type`"),
        ("<style webc:scoped>p{}</style>", "`webc:scoped`"),
        ("<style>p{}</style>", "`<style>` bundling"),
        ("<script>1</script>", "`<script>` bundling"),
        (
            "<link rel=\"stylesheet\" href=\"a.css\">",
            "`<link rel=\"stylesheet\">` bundling",
        ),
    ];
    for (source, construct) in cases {
        match render_str(source) {
            Err(WebcError::Unsupported { construct: got, .. }) => {
                assert!(got.contains(construct), "{source}: named {got:?}");
            }
            other => panic!("{source}: expected a refusal, got {other:?}"),
        }
    }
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
        .render("<my-x></my-x>", None)
        .unwrap_err();
    let message = err.to_string();
    assert!(message.contains("`@text`"), "{message}");
    assert!(message.contains("my-x.webc"), "{message}");
}

#[test]
fn recursive_component_has_an_end_condition_error() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = (dir.path().join("a-x.webc"), dir.path().join("b-x.webc"));
    // b-x passes a-x as slotted content, which isn't a dependency: it never ends.
    fs::write(&a, "<b-x><a-x></a-x></b-x>").unwrap();
    fs::write(&b, "<slot></slot>").unwrap();
    let mut components = Components::new();
    components.add("a-x", a);
    components.add("b-x", b);
    let err = Webc::new(dir.path(), components)
        .render("<a-x></a-x>", None)
        .unwrap_err();
    assert!(
        err.to_string().contains("Maximum component depth (512)"),
        "{err}"
    );
}

#[test]
fn import_cannot_leave_the_project() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("page.webc");
    let err = Webc::new(dir.path(), Components::new())
        .render("<div webc:import=\"../x.webc\"></div>", Some(&input))
        .unwrap_err();
    assert!(
        err.to_string().contains("must be in the project root"),
        "{err}"
    );
}
